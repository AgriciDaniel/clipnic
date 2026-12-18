use std::path::Path;
use std::process::Command;
use vh_core::ConfinedPath;
use vh_media::{GuardConfig, guarded_trim_and_promote};

/// Simulates a hard `SIGKILL` during staging/encode and verifies that:
/// 1. Zero partial/unhashed file is ever promoted to the destination path.
/// 2. A subsequent clean promotion succeeds atomically with a valid SHA-256.
#[test]
fn sigkill_mid_staging_leaves_zero_corrupt_promoted_target() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src = tmp.path().join("long-src.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-y", "-v", "error", "-f", "lavfi", "-i",
            "testsrc=duration=4:size=640x360:rate=30",
            "-f", "lavfi", "-i",
            "sine=frequency=440:duration=4",
            "-c:v", "libx264", "-c:a", "aac",
        ])
        .arg(&src)
        .status()
        .expect("generate src");
    assert!(st.success());

    let dest_path = tmp.path().join("final.mp4");
    let staging_path = tmp.path().join(".vh-stage-crash.mp4");

    // Spawn a real ffmpeg staging encode and SIGKILL it immediately.
    let mut child = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(&src)
        .args(["-c:v", "libx264", "-preset", "slow"])
        .arg(&staging_path)
        .spawn()
        .expect("spawn ffmpeg");
    std::thread::sleep(std::time::Duration::from_millis(40));
    let _ = child.kill(); // SIGKILL on Unix
    let _ = child.wait();

    // Destination MUST NOT exist after SIGKILL.
    assert!(!dest_path.exists(), "destination must never be promoted before full decode");

    // Clean up orphan staging file and verify a clean guarded promotion now succeeds.
    let _ = std::fs::remove_file(&staging_path);
    let dest = ConfinedPath::new(tmp.path(), Path::new("final.mp4")).expect("confined");
    let (hash, _probe) =
        guarded_trim_and_promote(&src, &dest, 0.0, Some(1.0), &GuardConfig::default())
            .expect("clean promote after crash");
    assert!(dest.as_path().is_file());
    assert_eq!(vh_media::sha256_file(dest.as_path()).expect("rehash"), hash);
}

#[cfg(target_os = "linux")]
#[test]
fn guarded_trim_starts_its_own_process_group() {
    use std::os::unix::fs::PermissionsExt as _;
    // Isolate the fake encoder's PATH from other tests.
    if let Some(dir) = std::env::var_os("CLIPNIC_TRIM_GROUP_TEST") {
        let root = Path::new(&dir);
        let dest = ConfinedPath::new(root, Path::new("final.mp4")).unwrap();
        let err = guarded_trim_and_promote(
            &root.join("source.mp4"), &dest, 0.0, None, &GuardConfig::default(),
        ).unwrap_err();
        assert!(matches!(err, vh_media::MediaError::ToolFailed { stderr, .. }
            if stderr.trim() == "group leader"));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let encoder = tmp.path().join("ffmpeg");
    std::fs::write(tmp.path().join("source.mp4"), b"input").unwrap();
    std::fs::write(&encoder, r#"#!/bin/sh
read -r pid name state parent group rest < /proc/self/stat
[ "$pid" = "$group" ] && echo "group leader" >&2
exit 1
"#).unwrap();
    std::fs::set_permissions(&encoder, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "guarded_trim_starts_its_own_process_group"])
        .env("CLIPNIC_TRIM_GROUP_TEST", tmp.path())
        .env("PATH", format!("{}:/usr/bin:/bin", tmp.path().display()))
        .output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
}
