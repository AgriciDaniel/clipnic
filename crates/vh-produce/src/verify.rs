//! Checks on agent output, which is untrusted: path confinement, decode, size, fps, duration.

use std::fs;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// Largest `result.json` or text input read from disk.
pub const MAX_SMALL_FILE_BYTES: u64 = 256 * 1024;

/// Allowed difference between the planned and the measured clip duration.
pub const DURATION_TOLERANCE_MS: u64 = 100;

/// Expected sound master sample rate in Hz.
pub const SOUND_EXPECTED_SAMPLE_RATE: u32 = 48_000;
/// Lowest sample rate the assembler can safely resample to 48 kHz.
pub const SOUND_MIN_SAMPLE_RATE: u32 = 44_100;
/// Highest sample rate accepted for resampling.
pub const SOUND_MAX_SAMPLE_RATE: u32 = 192_000;
/// Expected sound master channel count (stereo).
pub const SOUND_EXPECTED_CHANNELS: u32 = 2;
/// Difference between sound master and planned film length accepted without a note.
pub const SOUND_EXACT_TOLERANCE_MS: u64 = 250;

/// Measured facts about a checked clip.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipFacts {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_ms: u64,
}

/// Measured facts about a checked audio file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFacts {
    pub duration_ms: u64,
    pub sample_rate: u32,
    pub channels: u32,
}

/// Reads a regular, non-symlink file of at most `max_bytes` as UTF-8.
pub fn read_small_file(path: &Path, max_bytes: u64) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("{} is a symlink", path.display()));
    }
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > max_bytes {
        return Err(format!(
            "{} is {} bytes, over the {max_bytes} byte limit",
            path.display(),
            meta.len()
        ));
    }
    let mut buf = String::new();
    fs::File::open(path)
        .and_then(|f| f.take(max_bytes).read_to_string(&mut buf))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(buf)
}

/// Like [`read_small_file`], but a missing file is `Ok(None)`.
pub fn read_optional_small_file(path: &Path, max_bytes: u64) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => read_small_file(path, max_bytes).map(Some),
    }
}

pub use vh_core::fs::write_atomic;

/// SHA-256 of `bytes` as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// SHA-256 of a file's content as lowercase hex.
pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    vh_media::sha256_file(path)
        .map(vh_core::ArtifactHash::to_hex)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Refuses a symlink or non-directory at any component of `rel` below `root`, creating
/// missing folders. Returns the absolute folder path.
pub fn ensure_plain_dir(root: &Path, rel: &Path) -> Result<PathBuf, String> {
    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        let Component::Normal(seg) = comp else {
            return Err(format!(
                "folder '{}' must be a plain relative path",
                rel.display()
            ));
        };
        cur.push(seg);
        // Another shot can create a shared parent first. Validate either outcome.
        if let Err(e) = fs::create_dir(&cur)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(format!("{}: {e}", cur.display()));
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!("{} is a symlink", cur.display()));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(format!("{} is not a folder", cur.display()));
            }
            Ok(_) => {}
            Err(e) => return Err(format!("{}: {e}", cur.display())),
        }
    }
    Ok(cur)
}

/// Resolves an agent-reported project-relative path that must lie inside `unit_dir_rel`
/// (for example `work/shots/shot-01`), with no symlink anywhere along the way.
pub fn confine_agent_path(
    project_dir: &Path,
    unit_dir_rel: &str,
    reported: &str,
) -> Result<PathBuf, String> {
    let trimmed = reported.trim();
    vh_core::validate_storyboard_rel_path(trimmed)
        .map_err(|reason| format!("path '{trimmed}' rejected: {reason}"))?;
    let rel = Path::new(trimmed);
    let unit_rel = Path::new(unit_dir_rel);
    if !rel.starts_with(unit_rel) || rel == unit_rel {
        return Err(format!(
            "path '{trimmed}' is outside this unit's folder '{unit_dir_rel}/'"
        ));
    }
    let mut cur = project_dir.to_path_buf();
    let comps: Vec<Component<'_>> = rel.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        let Component::Normal(seg) = comp else {
            continue;
        };
        cur.push(seg);
        let meta = fs::symlink_metadata(&cur)
            .map_err(|e| format!("path '{trimmed}' does not exist ({e})"))?;
        if meta.file_type().is_symlink() {
            return Err(format!("path '{trimmed}' goes through a symlink"));
        }
        let is_leaf = idx + 1 == comps.len();
        if is_leaf && !meta.is_file() {
            return Err(format!("path '{trimmed}' is not a regular file"));
        }
    }
    let canon_unit = fs::canonicalize(project_dir.join(unit_rel))
        .map_err(|e| format!("unit folder '{unit_dir_rel}': {e}"))?;
    let canon = fs::canonicalize(&cur).map_err(|e| format!("path '{trimmed}': {e}"))?;
    if !canon.starts_with(&canon_unit) {
        return Err(format!(
            "path '{trimmed}' resolves outside '{unit_dir_rel}/'"
        ));
    }
    Ok(cur)
}

fn parse_rate(raw: &str) -> Option<f64> {
    let (num, den) = raw.split_once('/').unwrap_or((raw, "1"));
    let n: f64 = num.trim().parse().ok()?;
    let d: f64 = den.trim().parse().ok()?;
    (d > 0.0 && n > 0.0).then_some(n / d)
}

pub(crate) fn master_duration_ms(raw: &str) -> u64 {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|probe| duration_ms_of(&probe, &Value::Null))
        .unwrap_or_default()
}

fn duration_ms_of(probe: &Value, stream: &Value) -> Option<u64> {
    let secs = probe
        .pointer("/format/duration")
        .or_else(|| stream.get("duration"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())?;
    Some((secs.max(0.0) * 1000.0).round() as u64)
}

pub(crate) fn measure_clip_cancelable(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<ClipFacts, String> {
    let decoded = vh_media::verify_full_decode_cancelable(path, cancelled)
        .map_err(|e| format!("clip does not decode: {e}"))?;
    let probe: Value = serde_json::from_str(decoded.ffprobe_json())
        .map_err(|e| format!("ffprobe output unreadable: {e}"))?;
    let streams = probe
        .get("streams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let video = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("video"))
        .ok_or_else(|| "clip has no video stream".to_owned())?;
    let width = video.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
    let height = video.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
    let fps = video
        .get("avg_frame_rate")
        .and_then(Value::as_str)
        .and_then(parse_rate)
        .or_else(|| {
            video
                .get("r_frame_rate")
                .and_then(Value::as_str)
                .and_then(parse_rate)
        })
        .unwrap_or(0.0);
    let duration_ms =
        duration_ms_of(&probe, video).ok_or_else(|| "clip duration unknown".to_owned())?;
    Ok(ClipFacts {
        width,
        height,
        fps,
        duration_ms,
    })
}

/// Checks a measured clip against the planned size, fps and duration. The error names every
/// mismatch with the measured and the expected value.
pub fn check_clip_facts(
    facts: &ClipFacts,
    width: u32,
    height: u32,
    fps: u32,
    duration_ms: u64,
) -> Result<(), String> {
    let mut problems = Vec::new();
    if facts.width != width || facts.height != height {
        problems.push(format!(
            "size is {}x{}, expected {width}x{height}",
            facts.width, facts.height
        ));
    }
    if (facts.fps - f64::from(fps)).abs() > 0.01 {
        problems.push(format!("frame rate is {:.3}, expected {fps}", facts.fps));
    }
    if facts.duration_ms.abs_diff(duration_ms) > DURATION_TOLERANCE_MS {
        problems.push(format!(
            "duration is {} ms, expected {duration_ms} ms (within {DURATION_TOLERANCE_MS} ms)",
            facts.duration_ms
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

pub(crate) fn measure_audio_cancelable(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<AudioFacts, String> {
    let decoded = vh_media::verify_outside_media(path, cancelled)
        .map_err(|e| format!("audio does not decode: {e}"))?;
    let probe: Value = serde_json::from_str(decoded.ffprobe_json())
        .map_err(|e| format!("ffprobe output unreadable: {e}"))?;
    let streams = probe
        .get("streams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let audio = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("audio"))
        .ok_or_else(|| "file has no audio stream".to_owned())?;
    let sample_rate = audio
        .get("sample_rate")
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        })
        .unwrap_or(0) as u32;
    let channels = audio.get("channels").and_then(Value::as_u64).unwrap_or(0) as u32;
    let duration_ms = match duration_ms_of(&probe, audio) {
        Some(ms) => ms,
        None => {
            vh_media::probe_duration_ms(path).map_err(|e| format!("audio duration unknown: {e}"))?
        }
    };
    Ok(AudioFacts {
        duration_ms,
        sample_rate,
        channels,
    })
}

/// Checks a measured sound master against the planned film length, sample rate and channel count.
/// Returns notes for minor differences the assembler safely pads, trims or resamples, or an error
/// naming every problem that requires a retry.
pub fn check_audio_facts(
    facts: &AudioFacts,
    expected_duration_ms: u64,
) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    let mut notes = Vec::new();

    if expected_duration_ms > 0 {
        let max_short_ms = (expected_duration_ms / 20).clamp(SOUND_EXACT_TOLERANCE_MS, 1_500);
        let max_over_ms = (expected_duration_ms / 4).clamp(1_000, 5_000);
        if facts.duration_ms + max_short_ms < expected_duration_ms {
            let short_by = expected_duration_ms - facts.duration_ms;
            problems.push(format!(
                "duration is {} ms, expected {expected_duration_ms} ms (too short by {short_by} ms; max {max_short_ms} ms short)",
                facts.duration_ms
            ));
        } else if facts.duration_ms + SOUND_EXACT_TOLERANCE_MS < expected_duration_ms {
            let pad_ms = expected_duration_ms - facts.duration_ms;
            notes.push(format!(
                "sound master is {} ms for {expected_duration_ms} ms film; assembler will pad {pad_ms} ms of silence",
                facts.duration_ms
            ));
        } else if facts.duration_ms > expected_duration_ms + max_over_ms {
            let over_by = facts.duration_ms - expected_duration_ms;
            problems.push(format!(
                "duration is {} ms, expected {expected_duration_ms} ms (too long by {over_by} ms; max {max_over_ms} ms over)",
                facts.duration_ms
            ));
        } else if facts.duration_ms > expected_duration_ms + SOUND_EXACT_TOLERANCE_MS {
            let trim_ms = facts.duration_ms - expected_duration_ms;
            notes.push(format!(
                "sound master is {} ms for {expected_duration_ms} ms film; assembler will trim {trim_ms} ms",
                facts.duration_ms
            ));
        }
    }

    if facts.sample_rate < SOUND_MIN_SAMPLE_RATE || facts.sample_rate > SOUND_MAX_SAMPLE_RATE {
        problems.push(format!(
            "sample rate is {} Hz, expected {SOUND_EXPECTED_SAMPLE_RATE} Hz (minimum {SOUND_MIN_SAMPLE_RATE} Hz)",
            facts.sample_rate
        ));
    } else if facts.sample_rate != SOUND_EXPECTED_SAMPLE_RATE {
        notes.push(format!(
            "sound master is {} Hz (expected {SOUND_EXPECTED_SAMPLE_RATE} Hz); assembler will resample to {SOUND_EXPECTED_SAMPLE_RATE} Hz",
            facts.sample_rate
        ));
    }

    if facts.channels != SOUND_EXPECTED_CHANNELS {
        problems.push(format!(
            "channels is {}, expected {SOUND_EXPECTED_CHANNELS} (stereo)",
            facts.channels
        ));
    }

    if problems.is_empty() {
        Ok(notes)
    } else {
        Err(problems.join("; "))
    }
}

/// Runs a child command in its own process group, polling `is_cancelled` so cancellation kills
/// the child process group promptly instead of blocking until the command finishes.
pub fn run_command_cancelable(
    cmd: &mut std::process::Command,
    is_cancelled: impl Fn() -> bool,
) -> Result<std::process::Output, String> {
    run_bounded(cmd, is_cancelled, std::time::Duration::from_mins(5))
}

const PIPE_LIMIT: usize = 256 * 1024;

// Keep the tail because ebur128 prints the integrated summary last.
fn drain_tail(mut pipe: impl std::io::Read) -> Vec<u8> {
    let mut tail = std::collections::VecDeque::with_capacity(PIPE_LIMIT);
    let mut buf = [0; 8192];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                tail.drain(..(tail.len() + n).saturating_sub(PIPE_LIMIT));
                tail.extend(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    tail.into()
}

fn run_bounded(
    cmd: &mut std::process::Command,
    is_cancelled: impl Fn() -> bool,
    limit: std::time::Duration,
) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    use std::time::Duration;

    if is_cancelled() {
        return Err("cancelled".to_owned());
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = vh_media::spawn_media_child(cmd).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let pgid = i32::try_from(child.id()).ok();
    let started = std::time::Instant::now();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_worker = std::thread::spawn(move || stdout_pipe.map_or_else(Vec::new, drain_tail));
    let stderr_worker = std::thread::spawn(move || stderr_pipe.map_or_else(Vec::new, drain_tail));

    let stop = |child: &mut std::process::Child| {
        #[cfg(unix)]
        if let Some(pg) = pgid.filter(|&p| p > 1) {
            // SAFETY: our unreaped child leads this dedicated process group.
            unsafe {
                libc::kill(-pg, libc::SIGKILL);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    let status = loop {
        // A descendant may hold the pipes after the leader exits. Keep the
        // deadline and group identity until both readers are done.
        if stdout_worker.is_finished() && stderr_worker.is_finished() {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(e) => {
                    stop(&mut child);
                    return Err(e.to_string());
                }
            }
        }
        let cancelled = is_cancelled();
        if cancelled || started.elapsed() >= limit {
            stop(&mut child);
            return Err(if cancelled {
                "cancelled".to_owned()
            } else {
                format!("media command timed out after {limit:?}")
            });
        }
        std::thread::sleep(Duration::from_millis(20).min(limit.saturating_sub(started.elapsed())));
    };
    let stdout = stdout_worker.join().unwrap_or_default();
    let stderr = stderr_worker.join().unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

fn loudness_deadline(duration_ms: u64) -> std::time::Duration {
    std::time::Duration::from_millis(duration_ms).max(std::time::Duration::from_mins(5))
}

/// Integrated loudness (LUFS) and true peak (dBTP) from one `ebur128=peak=true` pass,
/// interruptible via `is_cancelled`. Returns `None` when cancelled.
pub fn measure_loudness_cancelable(
    path: &Path,
    is_cancelled: impl Fn() -> bool,
) -> Option<(Option<f64>, Option<f64>)> {
    measure_loudness_with_duration(path, None, is_cancelled)
}

pub(crate) fn measure_loudness_with_duration(
    path: &Path,
    duration_ms: Option<u64>,
    is_cancelled: impl Fn() -> bool,
) -> Option<(Option<f64>, Option<f64>)> {
    if vh_media::reject_url_or_symlink(path).is_err() {
        return Some((None, None));
    }
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-nostats",
        "-protocol_whitelist",
        "file",
        "-i",
    ])
    .arg(path)
    .args(["-vn", "-sn", "-dn", "-filter_complex", "ebur128=peak=true", "-f", "null", "-"]);
    let duration = duration_ms.unwrap_or_else(|| {
        vh_media::probe_duration_ms_cancelable(path, &is_cancelled).unwrap_or_default()
    });
    match run_bounded(&mut cmd, is_cancelled, loudness_deadline(duration)) {
        Ok(out) if out.status.success() => Some(parse_ebur128_summary(&String::from_utf8_lossy(&out.stderr))),
        Err(ref e) if e == "cancelled" => None,
        Ok(_) | Err(_) => Some((None, None)),
    }
}

/// Integrated loudness (LUFS) and true peak (dBTP) from one `ebur128=peak=true` pass.
/// Either is `None` when ffmpeg reports no finite value (silence or no audio stream).
pub fn measure_loudness(path: &Path) -> (Option<f64>, Option<f64>) {
    measure_loudness_cancelable(path, || false).unwrap_or((None, None))
}

fn parse_ebur128_summary(stderr: &str) -> (Option<f64>, Option<f64>) {
    let mut lufs = None;
    let mut peak = None;
    for line in stderr.lines().map(str::trim) {
        let value = |rest: &str| {
            rest.split_whitespace()
                .next()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        if let Some(rest) = line.strip_prefix("I:") {
            lufs = value(rest);
        } else if let Some(rest) = line.strip_prefix("Peak:") {
            peak = value(rest);
        }
    }
    (lufs, peak)
}

/// The runtime concatenates assistant deltas. Consume complete values so nested
/// objects and braces in strings cannot masquerade as separate reports.
pub fn extract_json_object<T: serde::de::DeserializeOwned>(mut text: &str) -> Option<T> {
    let mut previous = None;
    let mut last = None;
    while let Some(start) = text.find(['{', '[']) {
        text = &text[start..];
        let mut stream = serde_json::Deserializer::from_str(text).into_iter::<Value>();
        let Some(Ok(value)) = stream.next() else {
            text = &text[1..];
            continue;
        };
        let (raw, rest) = text.split_at(stream.byte_offset());
        text = rest;
        if value.is_object() {
            last = None;
            if value.get("verdict").is_some() {
                if previous.as_ref().is_some_and(|old| old != &value) {
                    return None;
                }
                // Decode the original bytes to preserve duplicate field errors.
                last = Some(serde_json::from_str(raw).ok()?);
                previous = Some(value);
            }
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Crew clips must be whole. Crew sound may be an ordinary tagged MP3.
    #[test]
    fn crew_clips_are_held_to_the_strict_decode_rule_and_sound_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let make = |name: &str, args: &[&str]| {
            let path = tmp.path().join(name);
            let status = std::process::Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
                .args(args)
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success());
            path
        };
        let clip = make("clip.mp4", &["testsrc2=size=320x180:rate=30:duration=2", "-c:v", "libx264"]);
        measure_clip_cancelable(&clip, &|| false).unwrap();
        let mut bytes = std::fs::read(&clip).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle..middle + 4096].fill(0x5a);
        std::fs::write(&clip, bytes).unwrap();
        assert!(measure_clip_cancelable(&clip, &|| false).is_err());

        let song = make("song.mp3", &["sine=duration=2", "-c:a", "libmp3lame"]);
        let mut bytes = std::fs::read(&song).unwrap();
        bytes.extend_from_slice(&[0; 32]);
        bytes.extend_from_slice(b"APETAGEX");
        for word in [2000_u32, 32, 1, 0, 0, 0] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        std::fs::write(&song, bytes).unwrap();
        measure_audio_cancelable(&song, &|| false).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn concurrent_plain_dir_creation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let mut errors = Vec::new();
                    for i in 0..32 {
                        let rel = PathBuf::from(format!("round-{i}/work/shots"));
                        barrier.wait();
                        if let Err(e) = ensure_plain_dir(root, &rel) {
                            errors.push(e);
                        }
                    }
                    assert!(errors.is_empty(), "{errors:?}");
                });
            }
        });
        fs::write(root.join("file"), "").unwrap();
        std::os::unix::fs::symlink(root, root.join("link")).unwrap();
        for rel in ["file", "link"] {
            assert!(ensure_plain_dir(root, Path::new(rel)).is_err());
        }
    }

    use crate::model::CheckReport;

    #[test]
    fn confine_agent_path_accepts_inside_and_rejects_escape_and_symlink() {
        let tmp = tempfile::tempdir().expect("tmp");
        let root = tmp.path();
        let shot = root.join("work/shots/shot-01");
        fs::create_dir_all(&shot).expect("mkdir");
        fs::write(shot.join("clip.mp4"), b"x").expect("write");
        fs::create_dir_all(root.join("work/shots/shot-02")).expect("mkdir");
        fs::write(root.join("work/shots/shot-02/clip.mp4"), b"x").expect("write");
        fs::write(root.join("secret.mp4"), b"x").expect("write");

        let ok = confine_agent_path(root, "work/shots/shot-01", "work/shots/shot-01/clip.mp4");
        assert!(ok.is_ok(), "{ok:?}");

        for bad in [
            "work/shots/shot-02/clip.mp4",
            "work/shots/shot-01/../shot-02/clip.mp4",
            "/etc/passwd",
            "secret.mp4",
            "work/shots/shot-01",
            "work/shots/shot-01/missing.mp4",
        ] {
            assert!(
                confine_agent_path(root, "work/shots/shot-01", bad).is_err(),
                "{bad} must be rejected"
            );
        }

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("secret.mp4"), shot.join("link.mp4"))
                .expect("symlink");
            let err = confine_agent_path(root, "work/shots/shot-01", "work/shots/shot-01/link.mp4")
                .expect_err("symlink leaf rejected");
            assert!(err.contains("symlink"), "{err}");

            fs::create_dir_all(root.join("elsewhere")).expect("mkdir");
            fs::write(root.join("elsewhere/clip.mp4"), b"x").expect("write");
            std::os::unix::fs::symlink(root.join("elsewhere"), shot.join("sub")).expect("symlink");
            let err = confine_agent_path(
                root,
                "work/shots/shot-01",
                "work/shots/shot-01/sub/clip.mp4",
            )
            .expect_err("symlinked folder rejected");
            assert!(err.contains("symlink"), "{err}");
        }
    }

    #[test]
    fn clip_fact_check_names_each_mismatch() {
        let good = ClipFacts {
            width: 320,
            height: 180,
            fps: 30.0,
            duration_ms: 1_040,
        };
        assert!(check_clip_facts(&good, 320, 180, 30, 1_000).is_ok());
        let bad = ClipFacts {
            width: 640,
            height: 360,
            fps: 25.0,
            duration_ms: 1_500,
        };
        let err = check_clip_facts(&bad, 320, 180, 30, 1_000).expect_err("mismatch");
        assert!(err.contains("size is 640x360"), "{err}");
        assert!(err.contains("frame rate is 25.000"), "{err}");
        assert!(err.contains("duration is 1500 ms"), "{err}");
    }

    #[test]
    fn audio_recovery_limits_and_corrections_for_ten_seconds() {
        let check = |duration_ms, sample_rate| {
            check_audio_facts(
                &AudioFacts {
                    duration_ms,
                    sample_rate,
                    channels: 2,
                },
                10_000,
            )
        };
        assert_eq!(
            check(9_499, 48_000),
            Err(
                "duration is 9499 ms, expected 10000 ms (too short by 501 ms; max 500 ms short)"
                    .into()
            )
        );
        assert_eq!(
            check(12_501, 48_000),
            Err(
                "duration is 12501 ms, expected 10000 ms (too long by 2501 ms; max 2500 ms over)"
                    .into()
            )
        );
        for (ms, action) in [
            (9_500, "pad 500 ms of silence"),
            (9_600, "pad 400 ms of silence"),
            (11_000, "trim 1000 ms"),
            (12_500, "trim 2500 ms"),
        ] {
            assert_eq!(
                check(ms, 48_000),
                Ok(vec![format!(
                    "sound master is {ms} ms for 10000 ms film; assembler will {action}"
                )])
            );
        }
        for ms in [9_750, 10_250] {
            assert_eq!(check(ms, 48_000), Ok(vec![]));
        }
        for hz in [44_100, 192_000] {
            assert_eq!(
                check(10_000, hz),
                Ok(vec![format!(
                    "sound master is {hz} Hz (expected 48000 Hz); assembler will resample to 48000 Hz"
                )])
            );
        }
        assert_eq!(
            check(10_000, 192_001),
            Err("sample rate is 192001 Hz, expected 48000 Hz (minimum 44100 Hz)".into())
        );
    }

    #[test]
    fn audio_fact_check_accepts_recoverable_with_notes_and_rejects_broken() {
        let exact = AudioFacts {
            duration_ms: 10_000,
            sample_rate: 48_000,
            channels: 2,
        };
        assert_eq!(check_audio_facts(&exact, 10_000), Ok(Vec::new()));

        let resample_and_trim = AudioFacts {
            duration_ms: 11_000,
            sample_rate: 44_100,
            channels: 2,
        };
        let notes = check_audio_facts(&resample_and_trim, 10_000).expect("recoverable");
        assert!(notes.iter().any(|n| n.contains("trim")), "{notes:?}");
        assert!(notes.iter().any(|n| n.contains("resample")), "{notes:?}");

        let pad = AudioFacts {
            duration_ms: 9_600,
            sample_rate: 48_000,
            channels: 2,
        };
        let notes = check_audio_facts(&pad, 10_000).expect("pad ok");
        assert!(notes.iter().any(|n| n.contains("pad")), "{notes:?}");

        let broken = AudioFacts {
            duration_ms: 100,
            sample_rate: 8_000,
            channels: 1,
        };
        let err = check_audio_facts(&broken, 2_000).expect_err("broken");
        assert!(err.contains("duration is 100 ms"), "{err}");
        assert!(err.contains("sample rate is 8000 Hz"), "{err}");
        assert!(err.contains("channels is 1"), "{err}");
    }

    #[test]
    fn stalled_media_is_reaped_and_noisy_output_keeps_the_tail() {
        use std::process::Command;
        use std::time::{Duration, Instant};
        let tmp = tempfile::tempdir().expect("tmp");
        let pid = tmp.path().join("pid");
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg("echo $$ > pid; exec sleep 30")
            .current_dir(tmp.path());
        let start = Instant::now();
        let err = run_bounded(&mut cmd, || false, Duration::from_millis(250)).expect_err("timeout");
        assert!(err.contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(3));
        let id = fs::read_to_string(pid).expect("pid");
        assert!(!Path::new("/proc").join(id.trim()).exists());

        let mut noisy = Command::new("sh");
        noisy.args([
            "-c",
            "head -c 1048576 /dev/zero; head -c 1048576 /dev/zero >&2; echo end >&2",
        ]);
        let out = run_bounded(&mut noisy, || false, Duration::from_secs(3)).expect("drained");
        assert_eq!(out.stdout.len(), PIPE_LIMIT);
        assert_eq!(out.stderr.len(), PIPE_LIMIT);
        assert!(out.stderr.ends_with(b"end\n"));
    }

    #[test]
    fn extracts_verdict_json_from_prose() {
        let text = "Here is my verdict:\n```json\n{\"verdict\":\"revise\",\"summary\":\"Shot two {too} dark\",\"shots\":[{\"shot_id\":\"shot-02\",\"fix\":\"lift exposure\"}]}\n```";
        let report: CheckReport = extract_json_object(text).expect("parsed");
        assert_eq!(report.verdict, "revise");
        assert_eq!(report.shots[0].shot_id, "shot-02");
        assert!(extract_json_object::<CheckReport>("no json here").is_none());
    }

    #[test]
    fn loudness_budget_scales_after_five_minutes() {
        assert_eq!(loudness_deadline(0).as_secs(), 300);
        assert_eq!(loudness_deadline(3_600_000).as_secs(), 3600);
    }

    #[test]
    fn ebur128_summary_gives_loudness_and_true_peak() {
        let stderr = "[Parsed_ebur128_0 @ 0x1] t: 0.1 TARGET:-23 LUFS M: -30.0 S:-120.7 I: -30.0 LUFS\n  Summary:\n\n  Integrated loudness:\n    I:         -14.2 LUFS\n    Threshold: -24.3 LUFS\n\n  True peak:\n    Peak:       -1.6 dBFS\n";
        assert_eq!(parse_ebur128_summary(stderr), (Some(-14.2), Some(-1.6)));
        let silent = "    I:         -70.0 LUFS\n    Peak:       -inf dBFS\n";
        assert_eq!(parse_ebur128_summary(silent), (Some(-70.0), None));
    }

    #[test]
    fn atomic_write_replaces_content() {
        let tmp = tempfile::tempdir().expect("tmp");
        let p = tmp.path().join("production.json");
        write_atomic(&p, b"one").expect("write");
        write_atomic(&p, b"two").expect("write");
        assert_eq!(fs::read(&p).expect("read"), b"two");
        let leftovers = fs::read_dir(tmp.path()).expect("ls").count();
        assert_eq!(leftovers, 1, "no temporary files left behind");
    }
}
