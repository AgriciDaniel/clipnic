//! Run the real launch path in a disposable copy of the current test binary.
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

pub fn check(tool: &str, launch: impl FnOnce(&Path)) {
    if let Some(root) = std::env::var_os("CLIPNIC_CRASH_FIXTURE") {
        launch(&Path::new(&root).join("input.wav"));
        panic!("fixture exited early");
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let script = root.join(tool);
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::write(root.join("input.wav"), b"fixture").unwrap();
    fs::write(
        &script,
        r#"#!/bin/sh
case "$0" in *ffplay|*ffmpeg) echo "$$ $$" > "$CLIPNIC_CRASH_FIXTURE/pids"; exec sleep 10;; esac
sleep 10 &
echo "$$ $!" > "$CLIPNIC_CRASH_FIXTURE/pids"
wait
"#,
    )
    .unwrap();
    fs::set_permissions(script, fs::Permissions::from_mode(0o700)).unwrap();
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", thread::current().name().unwrap()])
        .env("CLIPNIC_CRASH_FIXTURE", root)
        .env("HOME", root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .spawn()
        .unwrap();
    let ready = Instant::now();
    let mut pids = loop {
        let ids: Vec<u32> = fs::read_to_string(root.join("pids"))
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        if ids.len() == 2 || ready.elapsed() > Duration::from_secs(5) {
            break ids;
        }
        thread::sleep(Duration::from_millis(5));
    };
    let start = Instant::now();
    parent.kill().unwrap();
    parent.wait().unwrap();
    assert_eq!(pids.len(), 2, "fixture never started");
    pids.dedup();
    let running = |pid: &u32| {
        fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| !stat.contains(") Z "))
    };
    // 5 s leaves room for a loaded 2 core runner; a survivor of SIGKILL never exits.
    while start.elapsed() < Duration::from_secs(5) && pids.iter().any(running) {
        thread::sleep(Duration::from_millis(5));
    }
    let survivors: Vec<_> = pids.iter().filter(|pid| running(pid)).collect();
    for pid in &survivors {
        Command::new("/bin/kill")
            .args(["-9", &pid.to_string()])
            .status()
            .unwrap();
    }
    assert!(
        survivors.is_empty(),
        "survived SIGKILL of parent: {survivors:?} of {pids:?}"
    );
}
