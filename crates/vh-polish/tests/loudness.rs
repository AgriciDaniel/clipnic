#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn round2_polish_failure() {
    // Isolate PATH from other tests. Fail only the final measurement.
    let tmp = tempfile::tempdir().unwrap();
    if std::env::var_os("CLIPNIC_TEST_METER").is_none() {
        let wrapper = tmp.path().join("ffmpeg");
        fs::write(
            &wrapper,
            r#"#!/bin/sh
case "$*" in
    *clean.mp4*ebur128*) exit 1 ;;
esac
PATH="$CLIPNIC_TEST_METER" exec ffmpeg "$@"
"#,
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap();
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .env("CLIPNIC_TEST_METER", &path)
                .env("PATH", format!("{}:{path}", tmp.path().display()))
                .args(["--exact", "round2_polish_failure"])
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let raw = tmp.path().join("source.mp4");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=size=320x240:duration=2",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=2",
                "-c:v",
                "libx264",
                "-c:a",
                "aac"
            ])
            .arg(&raw)
            .status()
            .unwrap()
            .success()
    );
    let result = vh_polish::run_native_finish_chain(
        &raw,
        tmp.path(),
        "clip",
        &vh_polish::PolishConfig::default(),
    )
    .unwrap();
    assert_eq!(result.measured_lufs, None);
}
