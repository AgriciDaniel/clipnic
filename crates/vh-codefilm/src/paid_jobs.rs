//! Paid Veo jobs, kept in the project until their video is saved.
//!
//! Google answers a paid call with the name of an operation, not with a video. The video is made
//! afterwards and has to be asked for by that name. Field names and limits here are the ones in
//! Google's public Veo guide and API description, read on 2026-12-22. None of this has run against
//! the real service.

use crate::CodeFilmError;
use crate::flow::{below_deliverables, beside, publish_video, veo_get};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;
use vh_core::{ArtifactHash, ConfinedPath};

const FOLDER: &str = "flow/paid";
const MAX_RECORD_BYTES: u64 = 1024 * 1024;
const MAX_ANSWER_BYTES: u64 = 256 * 1024;
const MAX_REDIRECTS: usize = 5;
const POLL_TIMEOUT: Duration = Duration::from_secs(60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(930);
/// Longer than the paid call may run.
const CALL_CAN_LAST: SignedDuration = SignedDuration::from_mins(4);
/// How long Google keeps a finished video.
const KEPT_BY_GOOGLE: SignedDuration = SignedDuration::from_hours(48);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaidJobState {
    /// The call was started. No answer has been read yet.
    Sent,
    /// Google is making the video, or has made it and it is not saved here yet.
    NotFetched,
    /// The video is in the project, at `output`.
    Saved,
    /// Google reported that there will be no video.
    Failed,
}

/// One paid call, stored as `flow/paid/<id>.json` from before it is sent.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaidJob {
    pub id: String,
    pub state: PaidJobState,
    pub operation_name: Option<String>,
    pub shot_id: String,
    pub approval_id: String,
    /// The approved request hash.
    pub request_hash: String,
    /// Where the video goes, below the project.
    pub output: String,
    /// Where the answer to the call is written, below the project. It outlives a closed terminal.
    pub answer_file: String,
    pub sent_at: Timestamp,
    /// The last answer read, as Google sent it.
    pub answer: Option<serde_json::Value>,
    /// Written before the video moves to `output`, to know it again there.
    #[serde(default)]
    pub video_sha256: Option<String>,
}

/// What asking for the video came to.
#[derive(Debug, PartialEq, Eq)]
pub enum VeoFetch {
    /// Not here yet. Asking again later may help. Holds what went wrong, if anything did.
    Later(Option<String>),
    Saved,
    Failed,
}

/// The paid jobs of a project, oldest first, and the records that cannot be read. Those may stand
/// for money already spent.
#[derive(Debug, Default)]
pub struct PaidJobs {
    pub jobs: Vec<PaidJob>,
    pub unreadable: Vec<PathBuf>,
}

/// Enters a saved video in the ledger: its hash and `ffprobe` text.
pub type OnSaved<'a> = &'a mut dyn FnMut(ArtifactHash, &str) -> Result<(), String>;

fn failed(message: impl Into<String>) -> CodeFilmError {
    CodeFilmError::RenderFailed(message.into())
}

/// The records' folder. Created if missing.
pub(crate) fn folder(project_dir: &Path) -> Result<PathBuf, CodeFilmError> {
    // One level at a time: a confined path needs its parent.
    std::fs::create_dir_all(ConfinedPath::new(project_dir, Path::new("flow"))?.as_path())?;
    let folder = ConfinedPath::new(project_dir, Path::new(FOLDER))?;
    std::fs::create_dir_all(folder.as_path())?;
    Ok(folder.as_path().to_owned())
}

/// Opens a lock file in the records' folder. The lock ends with the returned file.
fn lock_file(project_dir: &Path, name: &str) -> Result<std::fs::File, CodeFilmError> {
    let mut options = std::fs::File::options();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    Ok(options.open(folder(project_dir)?.join(name))?)
}

fn read_record(path: &Path) -> Option<PaidJob> {
    // Opening a pipe or a device could wait for ever.
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut raw = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_RECORD_BYTES)
        .read_to_string(&mut raw)
        .ok()?;
    let job: PaidJob = serde_json::from_str(&raw).ok()?;
    let sound = path.file_stem()? == job.id.as_str()
        && is_our_file(&job.output, |name| !name.starts_with('.'))
        && is_our_file(&job.answer_file, |name| {
            name.starts_with(".vh-stage-veo-")
                || (name.rsplit('.').next() == Some("kept")
                    && format!("deliverables/{name}").starts_with(&format!("{}.", job.output)))
        });
    sound.then_some(job)
}

/// Whether a record names a plain file in `deliverables` that passes `allowed`. A record can be
/// edited, and Clipnic moves and deletes what it names.
fn is_our_file(path: &str, allowed: impl Fn(&str) -> bool) -> bool {
    path.strip_prefix("deliverables/").is_some_and(|name| {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
        !name.is_empty() && name.bytes().all(plain) && allowed(name)
    })
}

pub fn read_paid_jobs(project_dir: &Path) -> Result<PaidJobs, CodeFilmError> {
    let mut found = PaidJobs::default();
    let entries = match std::fs::read_dir(project_dir.join(FOLDER)) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(err) => return Err(err.into()),
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "json") {
            match read_record(&path) {
                Some(job) => found.jobs.push(job),
                None => found.unreadable.push(path),
            }
        }
    }
    found.jobs.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

/// Refuses to pay again for `output` while an earlier paid video for it can still be fetched.
pub(crate) fn check_not_already_paid(project_dir: &Path, output: &str) -> Result<(), CodeFilmError> {
    let found = read_paid_jobs(project_dir)?;
    if let Some(path) = found.unreadable.first() {
        return Err(failed(format!(
            "the paid call record {} cannot be read. It may stand for money already spent",
            path.display()
        )));
    }
    let open = |j: &&PaidJob| j.output == output && j.can_still_arrive();
    let Some(job) = found.jobs.iter().find(open) else {
        return Ok(());
    };
    Err(failed(format!(
        "an earlier paid call for shot {:?} saves to the same file and is still open. {} Fetching \
         costs nothing. If you know that no video will come, delete {}",
        job.shot_id,
        job.status_text(),
        job.record_path(project_dir).display()
    )))
}

impl PaidJob {
    pub fn record_path(&self, project_dir: &Path) -> PathBuf {
        project_dir.join(FOLDER).join(format!("{}.json", self.id))
    }

    /// Whether the job has no end yet.
    pub fn is_open(&self) -> bool {
        matches!(self.state, PaidJobState::Sent | PaidJobState::NotFetched)
    }

    fn can_still_arrive(&self) -> bool {
        self.is_open() && Timestamp::now().duration_since(self.sent_at) < KEPT_BY_GOOGLE
    }

    /// The state in words, for the approval card and the command line.
    pub fn status_text(&self) -> String {
        match self.state {
            PaidJobState::Sent => format!(
                "Sent at {}, but no answer was read. It may have been paid.",
                self.sent_at
            ),
            PaidJobState::NotFetched if self.can_still_arrive() => format!(
                "Paid, video not fetched yet. Google deletes it two days after it is made, so run \
                 clipnic flow fetch before {}.",
                self.sent_at.saturating_add(KEPT_BY_GOOGLE).unwrap_or(self.sent_at)
            ),
            PaidJobState::NotFetched => {
                "Paid, video never fetched. Google has probably deleted it by now.".to_owned()
            }
            PaidJobState::Saved => format!("Paid, video saved as {}.", self.output),
            PaidJobState::Failed => {
                "Google reported that it made no video. Check your Google bill.".to_owned()
            }
        }
    }

    fn save(&self, project_dir: &Path) -> Result<(), CodeFilmError> {
        folder(project_dir)?;
        let raw = serde_json::to_string_pretty(self)?;
        vh_core::fs::write_atomic(&self.record_path(project_dir), raw.as_bytes())?;
        Ok(())
    }

    /// Puts a new job on record, unless its output is already paid for. Hold the returned lock
    /// until the answer is dealt with.
    pub(crate) fn begin(&self, project_dir: &Path) -> Result<std::fs::File, CodeFilmError> {
        // Two calls started together must not both find the way free.
        let project = lock_file(project_dir, ".lock")?;
        project.lock()?;
        check_not_already_paid(project_dir, &self.output)?;
        let lock = lock_file(project_dir, &format!("{}.lock", self.id))?;
        lock.lock()?;
        self.save(project_dir)?;
        Ok(lock)
    }

    /// Takes the job off the record, for a call that cannot have been paid.
    pub(crate) fn forget(&self, project_dir: &Path) {
        let record = self.record_path(project_dir);
        let _ = std::fs::remove_file(record.with_extension("lock"));
        let _ = std::fs::remove_file(record);
    }

    /// Notes that the answer lies at `path`. Not an error when it cannot be written down: the
    /// caller has worse to report, and names the file.
    pub(crate) fn answer_is_at(&mut self, project_dir: &Path, path: &Path) {
        self.answer_file = below_deliverables(path);
        self.state = PaidJobState::NotFetched;
        let _ = self.save(project_dir);
    }

    /// Stores the operation named in the answer file, if it names one, and deletes the file.
    pub(crate) fn take_operation(&mut self, project_dir: &Path) -> Result<bool, CodeFilmError> {
        let path = project_dir.join(&self.answer_file);
        let Some((name, answer)) = crate::flow::read_operation(&path)? else {
            return Ok(false);
        };
        let text = format!("The paid operation is {name}, in {}", path.display());
        self.operation_name = Some(name);
        self.answer = Some(answer);
        self.state = PaidJobState::NotFetched;
        self.save(project_dir)
            .map_err(|err| failed(format!("{err}. {text}")))?;
        let _ = std::fs::remove_file(path);
        Ok(true)
    }

    /// Moves a received video to its output, then enters it in the ledger, then closes the record.
    /// A stop in between is made good by the next fetch, which knows the video by its hash.
    fn publish(
        &mut self,
        project_dir: &Path,
        staged: &Path,
        dest: &ConfinedPath,
        on_saved: OnSaved<'_>,
    ) -> Result<VeoFetch, CodeFilmError> {
        self.video_sha256 = Some(vh_media::sha256_file(staged)?.to_hex());
        self.save(project_dir)?;
        let kept = beside(dest, "kept");
        match publish_video(staged, dest, &kept) {
            Ok((sha256, probe)) => self.close(project_dir, sha256, &probe, on_saved),
            Err(err) => {
                self.answer_is_at(project_dir, if kept.is_file() { &kept } else { staged });
                Err(err)
            }
        }
    }

    fn close(
        &mut self,
        project_dir: &Path,
        sha256: ArtifactHash,
        probe: &str,
        on_saved: OnSaved<'_>,
    ) -> Result<VeoFetch, CodeFilmError> {
        on_saved(sha256, probe).map_err(|err| {
            failed(format!(
                "the video is saved as {}, but could not be entered in the ledger: {err}",
                self.output
            ))
        })?;
        self.state = PaidJobState::Saved;
        // Left open, the next fetch closes it.
        let _ = self.save(project_dir);
        Ok(VeoFetch::Saved)
    }
}

/// Asks Google once for the video of a paid job, and saves it when it is ready.
///
/// Contract: this never pays. It only reads the recorded operation, so it needs no approval and
/// can be repeated, also from two places at once. The video goes through the same checks as one
/// that arrives directly, to the output that was approved, and never replaces a file. `job` is
/// read again from its record, which says what happened. The record is closed after `on_saved`.
pub fn fetch_paid_video(
    project_dir: &Path,
    job: &mut PaidJob,
    on_saved: OnSaved<'_>,
) -> Result<VeoFetch, CodeFilmError> {
    let record = job.record_path(project_dir);
    let lock = lock_file(project_dir, &format!("{}.lock", job.id))?;
    if lock.try_lock().is_err() {
        let busy = "Clipnic is already working on this call";
        return Ok(VeoFetch::Later(Some(busy.to_owned())));
    }
    *job = read_record(&record)
        .ok_or_else(|| failed(format!("the record {} cannot be read", record.display())))?;
    match job.state {
        PaidJobState::Saved => return Ok(VeoFetch::Saved),
        PaidJobState::Failed => return Ok(VeoFetch::Failed),
        PaidJobState::Sent | PaidJobState::NotFetched => {}
    }
    let name = job.output.trim_start_matches("deliverables/");
    let dest = ConfinedPath::new(&project_dir.join("deliverables"), Path::new(name))?;
    let answer = project_dir.join(&job.answer_file);
    let answered = std::fs::metadata(&answer).is_ok_and(|m| m.is_file() && m.len() > 0);
    if dest.as_path().symlink_metadata().is_ok() {
        let there = vh_media::sha256_file(dest.as_path())?;
        if job.video_sha256 == Some(there.to_hex()) {
            let probe = vh_media::probe_json(dest.as_path())?;
            return job.close(project_dir, there, &probe, on_saved);
        }
        let kept = if answered { format!(" The paid video is kept at {}.", answer.display()) } else { String::new() };
        return Err(failed(format!(
            "{} already exists and is another file.{kept} Move it away and fetch again",
            job.output
        )));
    }
    if job.operation_name.is_none() {
        if !answered {
            if Timestamp::now().duration_since(job.sent_at) < CALL_CAN_LAST {
                let running = "the call may still be running. Try again in a few minutes";
                return Ok(VeoFetch::Later(Some(running.to_owned())));
            }
            return Err(failed("no answer was left to fetch the video by. Check your Google bill"));
        }
        if !job.take_operation(project_dir)? {
            return job.publish(project_dir, &answer, &dest, on_saved);
        }
    }
    let name = job.operation_name.clone().unwrap_or_default();
    if !is_operation_name(&name) {
        return Err(failed(format!("Google's operation name has an unknown form: {name:?}")));
    }
    let parent = dest.as_path().parent().unwrap_or(project_dir);
    crate::flow::check_free_space(parent)?;
    let staged = parent.join(format!(".vh-stage-veo-{}.mp4", ulid::Ulid::new()));
    match ask_and_download(project_dir, job, &name, &staged) {
        Ok(None) => job.publish(project_dir, &staged, &dest, on_saved),
        other => {
            let _ = std::fs::remove_file(&staged);
            other.map(|end| end.unwrap_or(VeoFetch::Later(None)))
        }
    }
}

/// `None` means that the video is in `staged`.
fn ask_and_download(
    project_dir: &Path,
    job: &mut PaidJob,
    name: &str,
    staged: &Path,
) -> Result<Option<VeoFetch>, CodeFilmError> {
    let url = format!("{}{name}", crate::flow::VEO_API_BASE);
    if let Some(trouble) = read_address(&url, staged, POLL_TIMEOUT)? {
        return Ok(Some(VeoFetch::Later(Some(trouble))));
    }
    let mut raw = String::new();
    std::fs::File::open(staged)?
        .take(MAX_ANSWER_BYTES)
        .read_to_string(&mut raw)?;
    std::fs::remove_file(staged)?;
    let answer: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|err| failed(format!("Google's answer could not be read: {err}")))?;
    // While the video is being made, `done` is false or missing.
    if answer.get("done").and_then(serde_json::Value::as_bool) != Some(true) {
        return Ok(Some(VeoFetch::Later(None)));
    }
    let video = video_address(&answer).map(str::to_owned);
    // `raiMedia...` is how Google reports a blocked video. It is not in the guide.
    let blocked = video.is_none() && raw.contains("\"raiMediaFiltered");
    let ended = answer.get("error").is_some() || blocked;
    job.answer = Some(answer);
    if ended {
        job.state = PaidJobState::Failed;
    }
    job.save(project_dir)?;
    if ended {
        return Ok(Some(VeoFetch::Failed));
    }
    let video = video.ok_or_else(|| {
        failed(format!(
            "Google says it is done, but its answer names no video. Read the answer in {0}. If no \
             video will come, delete that file to ask for the shot again",
            job.record_path(project_dir).display()
        ))
    })?;
    Ok(read_address(&video, staged, DOWNLOAD_TIMEOUT)?.map(|t| VeoFetch::Later(Some(t))))
}

/// `models/<model>/operations/<id>`, as documented. Shorter forms are let through, but nothing
/// that could lead to another address.
fn is_operation_name(name: &str) -> bool {
    name.len() <= 512
        && name.contains("operations/")
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
}

/// The documented place first, then the names used by Google's own client libraries.
fn video_address(answer: &serde_json::Value) -> Option<&str> {
    [
        "/response/generateVideoResponse/generatedSamples/0/video/uri",
        "/response/generatedSamples/0/video/uri",
        "/response/generatedVideos/0/video/uri",
    ]
    .iter()
    .find_map(|at| answer.pointer(at)?.as_str())
}

/// Whether the key may be sent to this address: only over HTTPS and only to Google's API hosts.
/// `None` when the address is not one to open at all.
fn may_send_key(url: &str) -> Option<bool> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let clean = url.bytes().all(|b| b.is_ascii_graphic() && !b"\\\"'<>`".contains(&b));
    if !clean || host.is_empty() || host.contains(['@', ':', '[']) {
        return None;
    }
    Some(host.to_ascii_lowercase().ends_with(".googleapis.com"))
}

/// Reads `url` into `staged`. Trouble that can pass by itself is returned as text. Redirects are
/// followed by hand, because `curl` would send the key along to whatever host they name.
fn read_address(
    url: &str,
    staged: &Path,
    timeout: Duration,
) -> Result<Option<String>, CodeFilmError> {
    let mut url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let with_key = may_send_key(&url)
            .ok_or_else(|| failed("Google named an address for the video that is not HTTPS"))?;
        match veo_get(&url, staged, with_key, timeout)? {
            None => {
                let text = "Google could not be reached, or its answer was cut short";
                return Ok(Some(text.to_owned()));
            }
            Some((200, _)) => return Ok(None),
            Some((300..=399, next)) if !next.is_empty() => url = next,
            Some((code @ (408 | 429 | 500..=599), _)) => {
                return Ok(Some(format!("Google answered {code}")));
            }
            Some((code, _)) => {
                let reason = crate::flow::google_reason(staged);
                return Err(failed(format!("Google answered {code}{reason}")));
            }
        }
    }
    Err(failed("the address of the video was redirected too often"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_operation_names_reach_the_address() {
        for good in ["models/veo-3.1-generate-preview/operations/op_1-a", "operations/x"] {
            assert!(is_operation_name(good), "{good}");
        }
        for bad in [
            "", "models/x", "operations/", "/operations/a", "models/../operations/a",
            "operations/a?key=b", "operations/a#b", "operations/a b", "https://evil/operations/a",
            "operations/\u{e9}",
        ] {
            assert!(!is_operation_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_key_goes_to_google_only() {
        let google = "https://generativelanguage.googleapis.com/v1beta/files/a:download?alt=media";
        assert_eq!(may_send_key(google), Some(true));
        for other in [
            "https://example.org/a", "https://googleapis.com.example.org/a",
            "https://evilgoogleapis.com/a", "https://example.org/.googleapis.com",
            "https://example.org?.googleapis.com", "https://example.org#.googleapis.com",
        ] {
            assert_eq!(may_send_key(other), Some(false), "{other}");
        }
        for never in [
            "http://generativelanguage.googleapis.com/a", "file:///etc/passwd", "",
            "https://a@b.googleapis.com/", "https://a.googleapis.com:8443/", "https:///a",
            "https://example.org\\.googleapis.com/", "https://a.googleapis.com/a b",
        ] {
            assert_eq!(may_send_key(never), None, "{never}");
        }
    }

    #[test]
    fn the_video_address_is_found_where_google_documents_it() {
        let documented = serde_json::json!({"response": {"generateVideoResponse":
            {"generatedSamples": [{"video": {"uri": "https://a"}}]}}});
        assert_eq!(video_address(&documented), Some("https://a"));
        assert_eq!(video_address(&serde_json::json!({"response": {}})), None);
    }
}
