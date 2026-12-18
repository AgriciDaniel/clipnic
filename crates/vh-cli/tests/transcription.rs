#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn isolated_setup_resume_and_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let root = home.join("transcribe");
    let run = |action: &str, extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_clipnic"))
            .args([action, "--transcription"])
            .args(extra)
            .env("PATH", home)
            .env("HOME", home)
            .env("CLIPNIC_DATA_DIR", home)
            .env_remove("CLIPNIC_TRANSCRIBE_CMD")
            .env("CLIPNIC_VAULT", home)
            .output()
            .unwrap()
    };
    let doctor = || {
        let out = Command::new(env!("CARGO_BIN_EXE_clipnic"))
            .arg("--vault")
            .arg(home)
            .arg("doctor")
            .env("HOME", home)
            .env("PATH", home)
            .env("CLIPNIC_DATA_DIR", home)
            .env_remove("CLIPNIC_TRANSCRIBE_CMD")
            .output()
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["pillars"]["captions"]
            .clone()
    };
    assert!(
        doctor()["detail"]
            .as_str()
            .unwrap()
            .contains("install --transcription")
    );
    let dry_run = run("install", &["--dry-run"]);
    assert!(dry_run.status.success());
    let dry_json: serde_json::Value = serde_json::from_slice(&dry_run.stdout).unwrap();
    let ack = dry_json["acknowledgements"].as_str().unwrap_or("");
    assert!(
        ack.contains("NVIDIA Parakeet TDT 0.6B v2") && ack.contains("CC BY 4.0"),
        "expected Parakeet CC BY 4.0 attribution in dry-run JSON, got: {dry_json}"
    );
    assert!(!root.exists());
    for (bin, body) in [
        ("ffmpeg", "exit 0"),
        (
            "python3",
            r#"
echo fetching >> "$5"
if ! test -f "$4/partial"; then echo partial > "$4/partial"; exit 1; fi
/bin/mkdir -p "$4/venv/bin"
/bin/cp "$0" "$4/venv/bin/python"
printf w > "$4/venv/model.onnx"
echo '{"gpu":false,"files":{"venv/model.onnx":1}}' > "$4/ready.json"
"#,
        ),
    ] {
        let path = home.join(bin);
        fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(!run("install", &[]).status.success());
    let check = || {
        serde_json::from_slice::<serde_json::Value>(&run("install", &["--check"]).stdout).unwrap()["ok"]
            == true
    };
    assert!(!check());
    let resumed = run("install", &[]);
    assert!(resumed.status.success(), "{resumed:?}");
    let resumed_stderr = String::from_utf8_lossy(&resumed.stderr);
    assert!(resumed_stderr.contains("fetching"));
    assert!(
        resumed_stderr.contains("NVIDIA Parakeet TDT 0.6B v2")
            && resumed_stderr.contains("CC BY 4.0"),
        "expected Parakeet CC BY 4.0 attribution in install stderr, got: {resumed_stderr}"
    );
    assert!(check());
    assert_eq!(doctor()["detail"], "Clipnic Parakeet (CPU)");
    fs::write(root.join("venv/model.onnx"), "").unwrap();
    assert!(!check());
    assert!(run("uninstall", &["--dry-run"]).status.success());
    assert!(root.join("venv").exists());
    assert!(run("uninstall", &[]).status.success());
    assert!(!root.join("venv").exists());
    assert!(root.join("partial").exists());
    assert!(!run("uninstall", &[]).status.success());
    assert!(!home.join(".claude").exists());
}
