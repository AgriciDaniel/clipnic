//! Persistent background `FFmpeg` BGRA frame pipe player for smooth timeline playback.
//!
//! Spawns one bounded `ffmpeg` child writing raw `bgra` frames into a 4-frame
//! ring queue so the UI can paint at display cadence without spawning per-frame
//! processes or unbounded RAM growth.

use crate::{MediaError, redact_host_paths, reject_url_or_symlink, validate_preview_vf_extra};
use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_BUFFERED_FRAMES: usize = 4;
const MAX_STDERR_BYTES: usize = 8 * 1024;
const MAX_PACING_SLEEP_CHUNK: Duration = Duration::from_millis(10);

/// A single decoded video frame in 8-bit `BGRA` pixel order.
#[derive(Debug, Clone)]
pub struct RawBgraFrame {
    pub width: u32,
    pub height: u32,
    pub pts_ms: u64,
    pub bgra: Vec<u8>,
}

/// Manages a single persistent `FFmpeg` rawvideo `BGRA` pipe reader.
#[derive(Debug)]
pub struct StreamPlayer {
    frames: Arc<Mutex<VecDeque<RawBgraFrame>>>,
    stop_flag: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    reader_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl Default for StreamPlayer {
    fn default() -> Self {
        Self::new()
    }
}

fn read_trailing_stderr_capped<R: Read>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut ring: VecDeque<u8> = VecDeque::with_capacity(max_bytes);
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let slice = &chunk[..n];
                if slice.len() >= max_bytes {
                    ring.clear();
                    ring.extend(&slice[slice.len() - max_bytes..]);
                } else {
                    let overflow = ring
                        .len()
                        .saturating_add(slice.len())
                        .saturating_sub(max_bytes);
                    if overflow > 0 {
                        ring.drain(..overflow);
                    }
                    ring.extend(slice);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    ring.into_iter().collect()
}

fn build_stream_vf(
    eff_speed: f32,
    validated_vf: Option<&str>,
    w: u32,
    h: u32,
    out_fps: u32,
) -> String {
    let scale_pad_fps = format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,fps={out_fps}"
    );
    let mut vf_parts: Vec<String> = Vec::with_capacity(3);
    if (eff_speed - 1.0).abs() > 0.005 {
        vf_parts.push(format!("setpts=PTS/{eff_speed:.3}"));
    }
    if let Some(extra) = validated_vf {
        vf_parts.push(extra.to_owned());
    }
    vf_parts.push(scale_pad_fps);
    vf_parts.join(",")
}

impl StreamPlayer {
    /// Creates an idle `StreamPlayer` with no spawned child process.
    pub fn new() -> Self {
        Self {
            frames: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_BUFFERED_FRAMES))),
            stop_flag: Arc::new(AtomicBool::new(false)),
            child: Arc::new(Mutex::new(None)),
            reader_thread: None,
            stderr_thread: None,
            last_error: Arc::new(Mutex::new(None)),
        }
    }

    /// Starts (or restarts) streaming raw `BGRA` frames from `media_path` beginning at `start_ms`.
    pub fn start(
        &mut self,
        media_path: &Path,
        start_ms: u64,
        speed: f32,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<(), MediaError> {
        self.start_with_options(media_path, start_ms, speed, width, height, fps, None, None)
    }

    /// Starts (or restarts) real-time paced `BGRA` streaming from `media_path` with optional
    /// output duration limit (`duration_sec`) and validated visual filter prefix (`vf_extra`).
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors StreamPlayer::start signature with optional duration and preview filter arguments"
    )]
    pub fn start_with_options(
        &mut self,
        media_path: &Path,
        start_ms: u64,
        speed: f32,
        width: u32,
        height: u32,
        fps: u32,
        duration_sec: Option<f64>,
        vf_extra: Option<&str>,
    ) -> Result<(), MediaError> {
        self.stop();
        if let Ok(mut err_guard) = self.last_error.lock() {
            *err_guard = None;
        }
        reject_url_or_symlink(media_path)?;
        let validated_vf = match vf_extra {
            Some(raw) => validate_preview_vf_extra(raw)?,
            None => None,
        };

        let w = (width.clamp(64, 3840)) & !1;
        let h = (height.clamp(64, 2160)) & !1;
        let out_fps = fps.clamp(1, 60);
        let eff_speed = if speed.is_finite() {
            speed.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let start_sec = (start_ms as f64) / 1000.0;

        let vf = build_stream_vf(eff_speed, validated_vf, w, h, out_fps);

        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-readrate",
            &format!("{eff_speed:.3}"),
            "-ss",
            &format!("{start_sec:.3}"),
            "-i",
        ])
        .arg(media_path);
        if let Some(d) = duration_sec
            && d.is_finite()
            && d > 0.0
        {
            let dur = d.clamp(0.05, 86400.0);
            cmd.args(["-t", &format!("{dur:.3}")]);
        }
        cmd.args(["-vf", &vf, "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut spawned = crate::spawn_media_child(&mut cmd)?;

        let Some(mut stdout) = spawned.stdout.take() else {
            vh_core::proc::kill_process_group_and_child(&mut spawned);
            let _ = spawned.wait();
            return Err(MediaError::ToolFailed {
                tool: "ffmpeg stream_player".to_owned(),
                stderr: "failed to capture ffmpeg stdout pipe".to_owned(),
            });
        };
        let stderr_pipe = spawned.stderr.take();

        self.stop_flag.store(false, Ordering::Release);
        if let Ok(mut guard) = self.child.lock() {
            *guard = Some(spawned);
        }

        if let Some(stderr) = stderr_pipe {
            let last_error_ref = Arc::clone(&self.last_error);
            self.stderr_thread = Some(std::thread::spawn(move || {
                let bytes = read_trailing_stderr_capped(stderr, MAX_STDERR_BYTES);
                let text = String::from_utf8_lossy(&bytes);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let redacted = redact_host_paths(trimmed);
                    if let Ok(mut guard) = last_error_ref.lock() {
                        *guard = Some(redacted);
                    }
                }
            }));
        }

        let frames_ref = Arc::clone(&self.frames);
        let stop_ref = Arc::clone(&self.stop_flag);
        let child_ref = Arc::clone(&self.child);
        let frame_bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);

        let handle = std::thread::spawn(move || {
            let mut frame_idx = 0u64;
            let mut origin: Option<Instant> = None;
            loop {
                if stop_ref.load(Ordering::Acquire) {
                    break;
                }
                let mut buf = vec![0u8; frame_bytes];
                if stdout.read_exact(&mut buf).is_err() {
                    break;
                }
                if stop_ref.load(Ordering::Acquire) {
                    break;
                }
                let anchor = *origin.get_or_insert_with(Instant::now);
                if frame_idx > 0 {
                    let offset =
                        Duration::try_from_secs_f64((frame_idx as f64) / f64::from(out_fps))
                            .unwrap_or(Duration::ZERO);
                    if let Some(target) = anchor.checked_add(offset) {
                        loop {
                            if stop_ref.load(Ordering::Acquire) {
                                break;
                            }
                            let now = Instant::now();
                            if now >= target {
                                break;
                            }
                            let remaining = target.saturating_duration_since(now);
                            std::thread::sleep(remaining.min(MAX_PACING_SLEEP_CHUNK));
                        }
                    }
                    if stop_ref.load(Ordering::Acquire) {
                        break;
                    }
                }
                let delta_ms = ((frame_idx as f64) * 1000.0 / f64::from(out_fps)
                    * f64::from(eff_speed))
                .round() as u64;
                let frame = RawBgraFrame {
                    width: w,
                    height: h,
                    pts_ms: start_ms.saturating_add(delta_ms),
                    bgra: buf,
                };
                frame_idx = frame_idx.saturating_add(1);

                if let Ok(mut queue) = frames_ref.lock() {
                    while queue.len() >= MAX_BUFFERED_FRAMES {
                        queue.pop_front();
                    }
                    queue.push_back(frame);
                }
            }

            // Reap naturally exited ffmpeg child on EOF without blocking `stop()`.
            if !stop_ref.load(Ordering::Acquire) {
                for _ in 0..100 {
                    if stop_ref.load(Ordering::Acquire) {
                        break;
                    }
                    let reaped = if let Ok(mut guard) = child_ref.lock() {
                        match guard.as_mut() {
                            Some(ch) => match ch.try_wait() {
                                Ok(Some(_)) => {
                                    *guard = None;
                                    true
                                }
                                Ok(None) => false,
                                Err(_) => true,
                            },
                            None => true,
                        }
                    } else {
                        true
                    };
                    if reaped {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        });

        self.reader_thread = Some(handle);
        Ok(())
    }

    /// Pops and returns the freshest decoded `RawBgraFrame` without blocking the UI thread.
    pub fn latest_frame(&self) -> Option<RawBgraFrame> {
        let mut queue = self.frames.lock().ok()?;
        let newest = queue.pop_back();
        queue.clear();
        newest
    }

    /// Returns the most recent host-path-redacted trailing `FFmpeg` stderr output, if any.
    pub fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    /// Cleanly terminates any running `FFmpeg` child and joins reader threads so zero
    /// stray background processes remain.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Ok(mut guard) = self.child.lock()
            && let Some(mut ch) = guard.take()
        {
            vh_core::proc::kill_process_group_and_child(&mut ch);
            let _ = ch.wait();
        }
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
        if let Ok(mut queue) = self.frames.lock() {
            queue.clear();
        }
    }
}

impl Drop for StreamPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn build_stream_vf_applies_setpts_for_fine_speed_deltas() {
        let vf_fast = build_stream_vf(1.04, None, 320, 180, 24);
        assert!(
            vf_fast.starts_with("setpts=PTS/1.040,"),
            "expected setpts for 1.04x speed, got: {vf_fast}"
        );
        let vf_slow = build_stream_vf(0.96, Some("hflip"), 320, 180, 24);
        assert!(
            vf_slow.starts_with("setpts=PTS/0.960,hflip,"),
            "expected setpts before vf_extra for 0.96x speed, got: {vf_slow}"
        );
        let vf_normal = build_stream_vf(1.0, None, 320, 180, 24);
        assert!(
            !vf_normal.contains("setpts="),
            "1.0x speed should omit setpts, got: {vf_normal}"
        );
        let vf_within_eps = build_stream_vf(1.004, None, 320, 180, 24);
        assert!(
            !vf_within_eps.contains("setpts="),
            "1.004x speed within 0.005 epsilon should omit setpts, got: {vf_within_eps}"
        );
    }

    #[test]
    fn trailing_stderr_reader_caps_to_last_n_bytes() {
        let mut data = vec![b'a'; 12_000];
        data.extend_from_slice(b"TAIL_MARKER");
        let capped = read_trailing_stderr_capped(std::io::Cursor::new(data), MAX_STDERR_BYTES);
        assert_eq!(capped.len(), MAX_STDERR_BYTES);
        assert!(capped.ends_with(b"TAIL_MARKER"));
    }

    #[test]
    fn stream_player_paces_duration_applies_vf_and_captures_redacted_errors() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("paced_src.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=2.5:size=320x180:rate=24",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&src)
            .status()
            .expect("generate synthetic clip");
        assert!(status.success());

        // Capture a baseline unfiltered frame at start_ms=100 for vf comparison.
        let mut baseline_player = StreamPlayer::new();
        baseline_player
            .start_with_options(&src, 100, 1.0, 160, 90, 12, Some(0.25), None)
            .expect("start baseline player");
        let mut baseline_frame = None;
        for _ in 0..80 {
            if let Some(frame) = baseline_player.latest_frame() {
                baseline_frame = Some(frame);
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        baseline_player.stop();
        let baseline_frame = baseline_frame.expect("expected baseline frame");

        // Run paced playback for 0.8s out of a 2.5s clip with validated vf_extra.
        let mut player = StreamPlayer::new();
        let started = Instant::now();
        player
            .start_with_options(
                &src,
                100,
                1.0,
                160,
                90,
                12,
                Some(0.8),
                Some("eq=brightness=0.1,hflip"),
            )
            .expect("start paced player");

        let mut received_frames: Vec<RawBgraFrame> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(frame) = player.latest_frame() {
                received_frames.push(frame);
            }
            if player
                .reader_thread
                .as_ref()
                .is_none_or(JoinHandle::is_finished)
            {
                if let Some(frame) = player.latest_frame() {
                    received_frames.push(frame);
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let elapsed = started.elapsed();
        player.stop();

        assert!(
            elapsed >= Duration::from_millis(450),
            "stream player raced to EOF too quickly: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(2000),
            "stream player did not honor duration_sec=0.8 (elapsed {elapsed:?})"
        );
        assert!(
            received_frames.len() >= 4,
            "expected multiple paced BGRA frames, got {}",
            received_frames.len()
        );
        for frame in &received_frames {
            assert_eq!(frame.width, 160);
            assert_eq!(frame.height, 90);
            assert_eq!(frame.bgra.len(), 160 * 90 * 4);
            assert!(
                frame.bgra.iter().any(|&b| b != 0),
                "decoded BGRA frame must not be empty"
            );
            assert!(frame.pts_ms >= 100);
        }
        for pair in received_frames.windows(2) {
            assert!(
                pair[1].pts_ms > pair[0].pts_ms,
                "pts_ms must be strictly monotonic: {} -> {}",
                pair[0].pts_ms,
                pair[1].pts_ms
            );
        }
        assert_ne!(
            received_frames[0].bgra, baseline_frame.bgra,
            "vf_extra must visibly transform decoded BGRA pixels"
        );
        assert_eq!(player.last_error(), None);

        // Verify bad input captures host-path-redacted stderr and leaves no stray child.
        let home_missing = std::env::var_os("HOME").map_or_else(
            || tmp.path().join("definitely_missing_video.mp4"),
            |home| PathBuf::from(home).join(".vh-stream-player-nonexistent-test.mp4"),
        );
        player
            .start_with_options(&home_missing, 0, 1.0, 160, 90, 12, Some(0.5), None)
            .expect("spawn ffmpeg on missing input");
        let err_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < err_deadline {
            if player
                .stderr_thread
                .as_ref()
                .is_none_or(JoinHandle::is_finished)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        player.stop();
        let err_text = player
            .last_error()
            .expect("expected captured ffmpeg stderr on bad input");
        assert_ne!(err_text, "");
        assert!(!err_text.contains("/var/home/"));
        assert!(!err_text.contains("/home/"));
        assert!(!err_text.contains("/Users/"));
        if let Some(home) = std::env::var_os("HOME") {
            let home_str = home.to_string_lossy();
            if !home_str.is_empty() && home_str != "/" {
                assert!(!err_text.contains(home_str.as_ref()));
            }
        }

        // Rejected vf_extra must fail immediately and reset prior last_error.
        assert!(
            player
                .start_with_options(
                    &src,
                    0,
                    1.0,
                    160,
                    90,
                    12,
                    Some(0.5),
                    Some("movie=/etc/passwd")
                )
                .is_err()
        );
        assert_eq!(player.last_error(), None);
        assert!(player.child.lock().is_ok_and(|g| g.is_none()));
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../vh-transcript/src/parent_death.rs"]
mod parent_death;

#[cfg(all(test, target_os = "linux"))]
#[test]
fn ffmpeg_dies_with_parent() {
    parent_death::check("ffmpeg", |path| {
        let mut player = StreamPlayer::new();
        player.start(path, 0, 1.0, 64, 64, 10).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(10));
    });
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn stop_kills_and_reaps_child_process_group() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;

    const FIXTURE_ENV: &str = "CLIPNIC_STREAM_STOP_FIXTURE";
    if let Some(root) = std::env::var_os(FIXTURE_ENV) {
        let root = std::path::Path::new(&root);
        let input = root.join("input.mp4");
        let mut player = StreamPlayer::new();
        player.start(&input, 0, 1.0, 64, 64, 10).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let (grandchild_pid, child_pid): (u32, u32) = loop {
            let ids: Vec<u32> = fs::read_to_string(root.join("pids"))
                .unwrap_or_default()
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            if ids.len() == 2 {
                break (ids[0], ids[1]);
            }
            assert!(Instant::now() < deadline, "fake ffmpeg never wrote pids");
            std::thread::sleep(Duration::from_millis(5));
        };

        let stopped = Instant::now();
        player.stop();

        let alive = |pid: u32| {
            fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
        };
        while stopped.elapsed() < Duration::from_millis(500) && alive(grandchild_pid) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let child_present = fs::metadata(format!("/proc/{child_pid}")).is_ok();
        let grandchild_alive = alive(grandchild_pid);
        for pid in [child_pid, grandchild_pid] {
            if alive(pid) {
                let _ = Command::new("/bin/kill")
                    .args(["-9", &pid.to_string()])
                    .status();
            }
        }
        assert!(
            !child_present,
            "ffmpeg child {child_pid} was not reaped by StreamPlayer::stop()"
        );
        assert!(
            !grandchild_alive,
            "ffmpeg group member {grandchild_pid} survived StreamPlayer::stop()"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("input.mp4"), b"fixture").unwrap();
    let script = root.join("ffmpeg");
    fs::write(
        &script,
        "#!/bin/sh\n/bin/sleep 10 </dev/null >/dev/null 2>&1 &\necho \"$! $$\" > \"$CLIPNIC_STREAM_STOP_FIXTURE/pids\"\nexec /bin/sleep 10\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env(FIXTURE_ENV, root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
