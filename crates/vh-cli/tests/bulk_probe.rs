#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn pipeline_bulk_probe_preserves_order_errors_and_worker_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let shim = dir.join("ffprobe");
    fs::write(
        &shim,
        r#"#!/bin/sh
for file do :; done
echo start >> "$LOG"
sleep 0.1
echo end >> "$LOG"
case "$file" in
  */2) echo broken >&2; exit 1;;
esac
printf '{"id":"%s"}\n' "${file##*/}"
"#,
    )
    .unwrap();
    fs::set_permissions(shim, fs::Permissions::from_mode(0o755)).unwrap();
    let log = dir.join("log");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_clipnic"));
    cmd.arg("--vault")
        .arg(dir)
        .args(["--json", "media", "probe"])
        .env("LOG", &log)
        .env(
            "PATH",
            format!("{}:{}", dir.display(), std::env::var("PATH").unwrap()),
        );
    for i in 0..20 {
        let file = dir.join(i.to_string());
        fs::write(&file, "fixture").unwrap();
        cmd.arg("--input").arg(file);
    }
    let out = cmd.output().unwrap();
    assert!(!out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(json["ok"], false);
    let rows = json["results"].as_array().unwrap();
    assert_eq!(rows.len(), 20);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["input"], dir.join(i.to_string()).to_str().unwrap());
        assert_eq!(row["ok"], i != 2);
        if i == 2 {
            assert!(row["error"].as_str().unwrap().contains("broken"));
        } else {
            assert_eq!(row["probe"]["id"], i.to_string());
        }
    }
    let (mut active, mut peak) = (0usize, 0);
    for event in fs::read_to_string(log).unwrap().lines() {
        if event == "start" {
            active += 1;
        } else {
            active -= 1;
        }
        peak = peak.max(active);
    }
    assert_eq!(active, 0);
    let cap = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    assert!((cap.min(2)..=cap).contains(&peak), "peak {peak}");
}
