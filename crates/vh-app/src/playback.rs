use std::path::Path;
use std::process::{Child, Command, Stdio};

/// Manages synced audio playback via `ffplay -nodisp -autoexit` with speed (`atempo`),
/// clip out-point duration (`-t`), mute control, and guaranteed `Drop` cleanup so pausing,
/// seeking, or closing Clipnic never leaks a stray audio process.
#[derive(Default)]
pub struct AudioPlayback {
    child: Option<Child>,
}

fn build_atempo_chain(speed: f32) -> Option<String> {
    let clamped = if speed.is_finite() {
        speed.clamp(0.25, 4.0)
    } else {
        1.0
    };
    if (clamped - 1.0).abs() <= 0.01 {
        return None;
    }
    if clamped < 0.5 {
        let stage2 = (clamped * 2.0).clamp(0.5, 2.0);
        Some(format!("atempo=0.50,atempo={stage2:.3}"))
    } else if clamped > 2.0 {
        let stage2 = (clamped / 2.0).clamp(0.5, 2.0);
        Some(format!("atempo=2.00,atempo={stage2:.3}"))
    } else {
        Some(format!("atempo={clamped:.3}"))
    }
}

impl AudioPlayback {
    pub fn start(&mut self, media_path: &Path, start_ms: u64, speed: f32, volume: u8) {
        self.start_with_duration(media_path, start_ms, speed, None, volume);
    }

    pub fn start_with_duration(
        &mut self,
        media_path: &Path,
        start_ms: u64,
        speed: f32,
        duration_sec: Option<f64>,
        volume: u8,
    ) {
        self.stop();
        if volume == 0 || !media_path.is_file() {
            return;
        }
        if vh_media::reject_url_or_symlink(media_path).is_err() {
            return;
        }
        let secs = (start_ms as f64) / 1000.0;
        let mut cmd = Command::new("ffplay");
        cmd.args([
            "-nodisp",
            "-autoexit",
            "-loglevel",
            "quiet",
            "-protocol_whitelist",
            "file",
            "-volume",
            &volume.min(100).to_string(),
            "-ss",
            &format!("{secs:.3}"),
        ]);
        if let Some(dur) = duration_sec
            && dur.is_finite()
            && dur > 0.05
        {
            let clamped_dur = dur.clamp(0.05, 86_400.0);
            cmd.args(["-t", &format!("{clamped_dur:.3}")]);
        }
        if let Some(af) = build_atempo_chain(speed) {
            cmd.args(["-af", &af]);
        }
        cmd.arg("-i")
            .arg(media_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        self.child = vh_media::spawn_media_child(&mut cmd).ok();
    }

    pub fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            vh_core::proc::kill_process_group_and_child(&mut c);
            let _ = c.wait();
        }
    }
}

impl Drop for AudioPlayback {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::build_atempo_chain;

    #[test]
    fn atempo_chain_supports_quarter_to_four_x_speeds() {
        assert_eq!(build_atempo_chain(1.0), None);
        assert_eq!(build_atempo_chain(1.5).as_deref(), Some("atempo=1.500"));
        assert_eq!(
            build_atempo_chain(0.25).as_deref(),
            Some("atempo=0.50,atempo=0.500")
        );
        assert_eq!(
            build_atempo_chain(4.0).as_deref(),
            Some("atempo=2.00,atempo=2.000")
        );
        assert_eq!(build_atempo_chain(f32::NAN), None);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../vh-transcript/src/parent_death.rs"]
pub(crate) mod parent_death;

#[cfg(all(test, target_os = "linux"))]
#[test]
fn ffplay_dies_with_parent() {
    parent_death::check("ffplay", |path| {
        let mut player = AudioPlayback::default();
        player.start(path, 0, 1.0, 100);
        std::thread::sleep(std::time::Duration::from_secs(10));
    });
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn stop_kills_and_reaps_child_process_group() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::{Duration, Instant};

    const FIXTURE_ENV: &str = "CLIPNIC_AUDIO_STOP_FIXTURE";
    if let Some(root) = std::env::var_os(FIXTURE_ENV) {
        let root = Path::new(&root);
        let input = root.join("input.wav");
        let mut player = AudioPlayback::default();
        player.start(&input, 0, 1.0, 100);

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
            assert!(Instant::now() < deadline, "fake ffplay never wrote pids");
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
            "ffplay child {child_pid} was not reaped by AudioPlayback::stop()"
        );
        assert!(
            !grandchild_alive,
            "ffplay group member {grandchild_pid} survived AudioPlayback::stop()"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("input.wav"), b"fixture").unwrap();
    let script = root.join("ffplay");
    fs::write(
        &script,
        "#!/bin/sh\n/bin/sleep 10 </dev/null >/dev/null 2>&1 &\necho \"$! $$\" > \"$CLIPNIC_AUDIO_STOP_FIXTURE/pids\"\nexec /bin/sleep 10\n",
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
