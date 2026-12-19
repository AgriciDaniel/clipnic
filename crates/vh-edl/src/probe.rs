//! Bounded subprocess guards, stderr tail preservation, and media stream probing.

use crate::EdlError;
use crate::paths::is_still_image_path;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use vh_media::reject_url_or_symlink;

/// Maximum wall-clock duration allowed for a single `FFmpeg` progress render before termination.
pub(crate) const MAX_FFMPEG_RENDER_SECS: u64 = 1_800;

/// Maximum wall-clock duration allowed for a single `ffprobe` metadata probe before termination.
const MAX_FFPROBE_SECS: u64 = 15;

/// Polling cadence used when waiting on a child process with a bounded wall-clock timeout.
const CHILD_WAIT_POLL_MS: u64 = 25;

/// Maximum number of stderr bytes retained in memory while draining a child stderr pipe to EOF.
pub(crate) const MAX_STDERR_BYTES: usize = 64 * 1024;

/// Maximum number of characters preserved from the tail of `FFmpeg` stderr in user-facing errors.
pub(crate) const MAX_ERROR_TAIL_CHARS: usize = 600;

/// RAII guard that kills and reaps a spawned child process on drop, early return, timeout, or
/// panic so no orphan or zombie process can leak.
pub(crate) struct ChildKillGuard<'a> {
    cancelled: &'a dyn Fn() -> bool,
    grouped: bool,
    child: Option<Child>,
}

impl<'a> ChildKillGuard<'a> {
    pub(crate) fn spawn(
        cmd: &mut Command,
        cancelled: &'a dyn Fn() -> bool,
    ) -> std::io::Result<Self> {
        if cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        Ok(Self {
            child: Some(vh_media::spawn_media_child(cmd)?),
            cancelled,
            grouped: true,
        })
    }

    #[cfg(test)]
    pub(crate) fn new(child: Child) -> Self {
        Self {
            child: Some(child),
            cancelled: &|| false,
            grouped: false,
        }
    }

    pub(crate) fn child_mut(&mut self) -> Option<&mut Child> {
        self.child.as_mut()
    }

    pub(crate) fn kill_and_reap(&mut self) {
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            if self.grouped
                && let Ok(pid) = i32::try_from(child.id())
                && pid > 1
            {
                // SAFETY: spawn made this unreaped child leader of its own group.
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub(crate) fn wait_with_timeout(&mut self, timeout: Duration) -> std::io::Result<ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if (self.cancelled)() {
                self.kill_and_reap();
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let Some(child) = self.child.as_mut() else {
                return Err(std::io::Error::other("child process already consumed"));
            };
            if let Some(status) = child.try_wait()? {
                self.child = None;
                return Ok(status);
            }
            let now = Instant::now();
            if now >= deadline {
                self.kill_and_reap();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "child process exceeded wall-clock timeout",
                ));
            }
            let remaining = deadline.saturating_duration_since(now);
            std::thread::sleep(remaining.min(Duration::from_millis(CHILD_WAIT_POLL_MS)));
        }
    }
}

impl Drop for ChildKillGuard<'_> {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

/// Drains all bytes from `pipe` until EOF so the child never blocks on a full pipe, while
/// retaining at most `max_bytes` in memory (keeping both the head and the trailing error tail
/// when output exceeds `max_bytes`) and decoding lossily so non-UTF-8 bytes never discard
/// diagnostic output.
pub(crate) fn drain_stderr_bounded<R: std::io::Read>(mut pipe: R, max_bytes: usize) -> String {
    const MARKER: &[u8] = b"\n...[truncated]...\n";
    let tail_budget = (max_bytes / 4).min(4096);
    let head_budget = max_bytes.saturating_sub(tail_budget + MARKER.len());

    let mut head = Vec::new();
    let mut tail: VecDeque<u8> = VecDeque::new();
    let mut truncated = false;
    let mut chunk = [0_u8; 4096];

    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let slice = &chunk[..n];
                if !truncated && head.len() + slice.len() <= max_bytes {
                    head.extend_from_slice(slice);
                } else {
                    if !truncated {
                        truncated = true;
                        if head.len() > head_budget {
                            let overflow = head.split_off(head_budget);
                            let keep_start = overflow.len().saturating_sub(tail_budget);
                            tail.extend(&overflow[keep_start..]);
                        }
                    }
                    if tail_budget > 0 {
                        if slice.len() >= tail_budget {
                            tail.clear();
                            tail.extend(&slice[slice.len() - tail_budget..]);
                        } else {
                            let needed = tail.len() + slice.len();
                            if needed > tail_budget {
                                let drop_n = needed - tail_budget;
                                tail.drain(..drop_n);
                            }
                            tail.extend(slice);
                        }
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }

    if !truncated {
        return String::from_utf8_lossy(&head).into_owned();
    }

    let mut combined = Vec::with_capacity(head.len() + MARKER.len() + tail.len());
    combined.extend_from_slice(&head);
    combined.extend_from_slice(MARKER);
    let (a, b) = tail.as_slices();
    combined.extend_from_slice(a);
    combined.extend_from_slice(b);
    String::from_utf8_lossy(&combined).into_owned()
}

/// Preserves the trailing `max_chars` characters of `stderr` on UTF-8 boundaries so the fatal
/// `FFmpeg` diagnostic at the end of stderr is never truncated away.
pub(crate) fn format_ffmpeg_error_tail(stderr: &str, max_chars: usize) -> String {
    let trimmed = stderr.trim();
    if trimmed.is_empty() {
        return "ffmpeg exited with a non-zero status and empty stderr".to_owned();
    }
    let total_chars = trimmed.chars().count();
    if total_chars <= max_chars {
        return trimmed.to_owned();
    }
    let keep = max_chars.saturating_sub(3);
    let skip = total_chars.saturating_sub(keep);
    let start_byte = trimmed
        .char_indices()
        .nth(skip)
        .map_or(trimmed.len(), |(idx, _)| idx);
    format!("...{}", &trimmed[start_byte..])
}

/// Streams stdout progress lines and drains stderr for a guarded child process under a strict
/// wall-clock timeout. Even if the child stalls without emitting any output, the deadline expires
/// and `ChildKillGuard` kills and reaps the child before returning `EdlError::RenderTimeout`.
pub(crate) fn run_progress_child<F: FnMut(&str)>(
    mut guard: ChildKillGuard<'_>,
    timeout: Duration,
    mut on_stdout_line: F,
) -> Result<(ExitStatus, String), EdlError> {
    let deadline = Instant::now() + timeout;
    let timeout_ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);

    let stderr_handle = guard
        .child_mut()
        .and_then(|child| child.stderr.take())
        .map(|err_pipe| std::thread::spawn(move || drain_stderr_bounded(err_pipe, MAX_STDERR_BYTES)));

    let (line_tx, line_rx) = std::sync::mpsc::channel::<String>();
    let mut stdout_handle = guard
        .child_mut()
        .and_then(|child| child.stdout.take())
        .map(|stdout| {
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if line_tx.send(line).is_err() {
                        break;
                    }
                }
            })
        });

    if stdout_handle.is_some() {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let stopped = (guard.cancelled)();
            if stopped || remaining.is_zero() {
                guard.kill_and_reap();
                if let Some(h) = stdout_handle.take() {
                    let _ = h.join();
                }
                let stderr_text = stderr_handle
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                if stopped {
                    return Err(EdlError::Io(std::io::ErrorKind::Interrupted.into()));
                }
                return Err(EdlError::RenderTimeout {
                    timeout_ms,
                    stderr: format_ffmpeg_error_tail(&stderr_text, MAX_ERROR_TAIL_CHARS),
                });
            }
            match line_rx.recv_timeout(remaining.min(Duration::from_millis(50))) {
                Ok(line) => on_stdout_line(&line),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    let remaining = deadline.saturating_duration_since(Instant::now());
    let wait_res = guard.wait_with_timeout(remaining);
    if wait_res.is_err() {
        guard.kill_and_reap();
    }
    if let Some(h) = stdout_handle.take() {
        let _ = h.join();
    }
    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let status = match wait_res {
        Ok(st) => st,
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            return Err(EdlError::RenderTimeout {
                timeout_ms,
                stderr: format_ffmpeg_error_tail(&stderr_text, MAX_ERROR_TAIL_CHARS),
            });
        }
        Err(e) => return Err(EdlError::Io(e)),
    };

    Ok((status, stderr_text))
}

/// Runs a short-lived command with bounded stdout/stderr draining and a hard wall-clock timeout.
pub(crate) fn run_command_bounded(
    cmd: &mut Command,
    timeout: Duration,
    max_stdout_bytes: usize,
) -> Result<(ExitStatus, String, String), EdlError> {
    run_command_cancelable(cmd, timeout, max_stdout_bytes, &|| false)
}

pub(crate) fn run_command_cancelable(
    cmd: &mut Command,
    timeout: Duration,
    max_stdout_bytes: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(ExitStatus, String, String), EdlError> {
    let timeout_ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut guard = ChildKillGuard::spawn(cmd, cancelled)?;

    let stdout_handle = guard
        .child_mut()
        .and_then(|c| c.stdout.take())
        .map(|out_pipe| std::thread::spawn(move || drain_stderr_bounded(out_pipe, max_stdout_bytes)));
    let stderr_handle = guard
        .child_mut()
        .and_then(|c| c.stderr.take())
        .map(|err_pipe| std::thread::spawn(move || drain_stderr_bounded(err_pipe, MAX_STDERR_BYTES)));

    let wait_res = guard.wait_with_timeout(timeout);
    if wait_res.is_err() {
        guard.kill_and_reap();
    }
    let stdout_text = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let status = match wait_res {
        Ok(st) => st,
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            return Err(EdlError::RenderTimeout {
                timeout_ms,
                stderr: format_ffmpeg_error_tail(&stderr_text, MAX_ERROR_TAIL_CHARS),
            });
        }
        Err(e) => return Err(EdlError::Io(e)),
    };
    Ok((status, stdout_text, stderr_text))
}

/// Probes whether `path` contains at least one audio stream using a bounded-timeout `ffprobe`
/// invocation. Returns `false` for still image extensions, missing files, symlinks, URLs, or
/// audio-less videos.
pub fn probe_has_audio_stream(path: &Path) -> bool {
    if is_still_image_path(path) || !path.is_file() || reject_url_or_symlink(path).is_err() {
        return false;
    }
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "a",
        "-show_entries",
        "stream=index",
        "-of",
        "csv=p=0",
        "-i",
    ])
    .arg(path);

    match run_command_bounded(&mut cmd, Duration::from_secs(MAX_FFPROBE_SECS), 4096) {
        Ok((status, stdout, _)) => status.success() && !stdout.trim().is_empty(),
        Err(_) => false,
    }
}

/// Probes the primary video stream dimensions `(width, height)` of `path` under a bounded timeout.
pub(crate) fn probe_video_dimensions(path: &Path) -> Option<(u32, u32)> {
    if !path.is_file() || reject_url_or_symlink(path).is_err() {
        return None;
    }
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height:stream_side_data=rotation",
        "-of",
        "json",
        "-i",
    ])
    .arg(path);

    let (status, stdout, _) = run_command_bounded(
        &mut cmd,
        Duration::from_secs(MAX_FFPROBE_SECS),
        64 * 1024,
    )
    .ok()?;
    if !status.success() {
        return None;
    }
    let probe: serde_json::Value = serde_json::from_str(&stdout).ok()?;
    let stream = &probe["streams"][0];
    let mut w = u32::try_from(stream["width"].as_u64()?).ok()?;
    let mut h = u32::try_from(stream["height"].as_u64()?).ok()?;
    // FFmpeg autorotates before our scale and pad filters.
    if stream["side_data_list"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            item["rotation"]
                .as_i64()
                .is_some_and(|deg| deg.rem_euclid(180) == 90)
        })
    }) {
        std::mem::swap(&mut w, &mut h);
    }
    if w >= 16 && h >= 16 {
        Some((w, h))
    } else {
        None
    }
}

/// What a render needs to know about one input file, from a single `ffprobe` run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct InputFacts {
    /// The file has at least one audio stream.
    pub(crate) has_audio: bool,
    /// Decoder to force for a VP8 or VP9 first video stream with an alpha channel
    /// (`alpha_mode=1`, tag name in any case). `FFmpeg`'s native VP8 and VP9 decoders drop that
    /// alpha; `libvpx` and `libvpx-vp9` keep it.
    pub(crate) alpha_decoder: Option<&'static str>,
}

/// Probes audio presence and VP9 alpha of `path` with one bounded-timeout `ffprobe` run.
/// Still images, missing files, symlinks and URLs report no audio and no alpha.
pub(crate) fn probe_input_facts(path: &Path, cancelled: &dyn Fn() -> bool) -> InputFacts {
    if is_still_image_path(path) || !path.is_file() || reject_url_or_symlink(path).is_err() {
        return InputFacts::default();
    }
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,codec_name:stream_tags",
        "-of",
        "json",
        "-i",
    ])
    .arg(path);
    let Ok((status, stdout, _)) = run_command_cancelable(
        &mut cmd,
        Duration::from_secs(MAX_FFPROBE_SECS),
        64 * 1024,
        cancelled,
    ) else {
        return InputFacts::default();
    };
    if !status.success() {
        return InputFacts::default();
    }
    parse_input_facts(&stdout)
}

fn parse_input_facts(json: &str) -> InputFacts {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(json) else {
        return InputFacts::default();
    };
    let Some(streams) = parsed["streams"].as_array() else {
        return InputFacts::default();
    };
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let alpha_decoder = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .and_then(|v| {
            let has_alpha = v["tags"].as_object().is_some_and(|tags| {
                tags.iter().any(|(k, val)| {
                    k.eq_ignore_ascii_case("alpha_mode")
                        && val.as_str().is_some_and(|m| m.trim() == "1")
                })
            });
            if !has_alpha {
                return None;
            }
            match v["codec_name"].as_str() {
                Some("vp9") => Some("libvpx-vp9"),
                Some("vp8") => Some("libvpx"),
                _ => None,
            }
        });
    InputFacts {
        has_audio,
        alpha_decoder,
    }
}

/// Most `ffprobe` children run at the same time by `probe_inputs_concurrently`.
const MAX_CONCURRENT_PROBES: usize = 8;

/// Probes every path with `probe_input_facts`, up to `MAX_CONCURRENT_PROBES` at once, and
/// returns the facts in the same order as `paths`.
pub(crate) fn probe_inputs_concurrently(
    paths: &[&Path],
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Vec<InputFacts> {
    let mut facts = Vec::with_capacity(paths.len());
    for chunk in paths.chunks(MAX_CONCURRENT_PROBES) {
        if cancelled() {
            break;
        }
        std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|p| scope.spawn(move || probe_input_facts(p, cancelled)))
                .collect();
            facts.extend(
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_default()),
            );
        });
    }
    facts
}

#[cfg(test)]
mod facts_tests {
    use super::parse_input_facts;

    #[test]
    fn parses_audio_and_vp9_alpha_from_ffprobe_json() {
        let alpha = r#"{"streams":[{"codec_name":"vp9","codec_type":"video","tags":{"alpha_mode":"1"}},{"codec_name":"opus","codec_type":"audio"}]}"#;
        let f = parse_input_facts(alpha);
        assert!(f.has_audio);
        assert_eq!(f.alpha_decoder, Some("libvpx-vp9"));

        let upper = r#"{"streams":[{"codec_name":"vp9","codec_type":"video","tags":{"ALPHA_MODE":"1"}}]}"#;
        assert_eq!(parse_input_facts(upper).alpha_decoder, Some("libvpx-vp9"));

        let vp8 = r#"{"streams":[{"codec_name":"vp8","codec_type":"video","tags":{"alpha_mode":"1"}}]}"#;
        assert_eq!(parse_input_facts(vp8).alpha_decoder, Some("libvpx"));

        let plain = r#"{"streams":[{"codec_name":"vp9","codec_type":"video","tags":{"ENCODER":"x"}}]}"#;
        let f = parse_input_facts(plain);
        assert!(!f.has_audio && f.alpha_decoder.is_none());

        let h264 = r#"{"streams":[{"codec_name":"h264","codec_type":"video","tags":{"alpha_mode":"1"}}]}"#;
        assert!(parse_input_facts(h264).alpha_decoder.is_none());
        assert_eq!(parse_input_facts("not json"), super::InputFacts::default());
    }
}

#[cfg(unix)]
#[test]
fn regression_rich_dimensions() {
    use std::os::unix::fs::PermissionsExt;
    if let Some(file) = std::env::var_os("VH_TEST_RICH_VIDEO") {
        assert_eq!(probe_video_dimensions(Path::new(&file)), Some((2160, 3840)));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let tool = tmp.path().join("ffprobe");
    let file = tmp.path().join("video.mov");
    let json = serde_json::json!({"streams":[{"width":3840,"height":2160,"side_data_list":[{"metadata":"x".repeat(4096)},{"rotation":90}]}]});
    std::fs::write(&file, json.to_string()).unwrap();
    std::fs::write(
        &tool,
        "#!/bin/sh\nfor file do :; done\n/bin/cat \"$file\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        Command::new(std::env::current_exe().unwrap())
            .arg("regression_rich_dimensions")
            .env("VH_TEST_RICH_VIDEO", file)
            .env("PATH", tmp.path())
            .status()
            .unwrap()
            .success()
    );
}
