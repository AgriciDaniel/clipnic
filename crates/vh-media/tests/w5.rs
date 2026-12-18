#![cfg(target_os = "linux")]
use std::{fs, process::Command};

fn isolated(name: &str, fake: Option<&str>) -> Option<tempfile::TempDir> {
    if std::env::var_os("W5_CHILD").is_some() {
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    if let Some(script) = fake {
        use std::os::unix::fs::PermissionsExt as _;
        let path = dir.path().join("ffmpeg");
        fs::write(&path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("W5_CHILD", "1")
        .env("PATH", dir.path())
        .env("TMPDIR", dir.path())
        .status()
        .unwrap();
    assert!(status.success());
    Some(dir)
}

#[test]
fn w5_cleanup() {
    if let Some(dir) = isolated("w5_cleanup", None) {
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        return;
    }
    assert!(
        vh_media::extract_clip_filmstrip(std::path::Path::new("Cargo.toml"), 0., 1., 6, 64)
            .is_err()
    );
}

#[test]
fn w5_stream() {
    if isolated(
        "w5_stream",
        Some("#!/bin/sh\nexec /usr/bin/head -c 33554432 /dev/zero\n"),
    )
    .is_some()
    {
        return;
    }
    let peak_kib = || {
        fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find(|s| s.starts_with("VmHWM:"))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<usize>()
            .unwrap()
    };
    let before = peak_kib();
    let peaks = vh_media::extract_audio_peaks(std::path::Path::new("Cargo.toml"), 96).unwrap();
    assert_eq!(peaks, vec![0.; 96]);
    let growth = peak_kib().saturating_sub(before);
    assert!(growth < 8192, "peak growth {growth} KiB");
}
