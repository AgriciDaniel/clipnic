#![cfg(target_os = "linux")]
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use vh_core::proc::{kill_process_group_and_reap, spawn_worker_with_registry, sweep_stale_workers};

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn stat(pid: u32) -> Option<(String, u64)> {
    let data = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut it = data.rsplit_once(')')?.1.split_whitespace();
    Some((it.next()?.to_owned(), it.nth(18)?.parse().ok()?))
}
fn live(pid: u32) -> bool {
    stat(pid).is_some_and(|(s, _)| !matches!(s.as_str(), "Z" | "X" | "x"))
}

#[test]
fn ga_neon_cancel_detached_descendant() {
    let d = Dir::new();
    let marker = d.0.join("pid");
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        r#"setsid /bin/sh -c 'echo $$ > "$1"; exec /bin/sleep 6' child "$1" & wait"#,
        "parent",
    ])
    .arg(&marker);
    let (mut child, guard) = spawn_worker_with_registry(&mut cmd, Some(&d.0)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let pid: u32 = loop {
        if let Some(id) = fs::read_to_string(&marker)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            break id;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    };
    let start = stat(pid).unwrap().1;
    let record = fs::read_dir(&d.0)
        .unwrap()
        .flatten()
        .find(|e| e.path().extension().is_some_and(|x| x == "worker"))
        .unwrap();
    let fallback = fs::read_to_string(record.path())
        .unwrap()
        .contains("cgroup=\n");
    kill_process_group_and_reap(&mut child);
    drop(guard);
    std::thread::sleep(Duration::from_millis(300));
    let escaped = live(pid) && stat(pid).is_some_and(|(_, t)| t == start);
    if escaped {
        Command::new("/bin/kill")
            .args(["-9", &pid.to_string()])
            .status()
            .unwrap();
    }
    assert!(
        !escaped,
        "setsid child survived cancellation, fallback={fallback}, record remains={}",
        record.path().exists()
    );
}

#[test]
fn ga_neon_registry_identity_controls() {
    use std::os::unix::fs::symlink;
    let d = Dir::new();
    let path = d.0.join("w-test.worker");
    let mut sleeper = Command::new("/bin/sleep").arg("5").spawn().unwrap();
    let pid = sleeper.id();
    let ticks = stat(pid).unwrap().1;
    let record = |owner: u32, start: u64, worker: u64| {
        format!(
            "owner_pid={owner}\nowner_starttime={start}\nworker_pid={pid}\nworker_starttime={worker}\n"
        )
    };
    fs::write(&path, record(99999999, 1, ticks + 1)).unwrap();
    assert_eq!(sweep_stale_workers(&d.0), 0);
    assert!(live(pid));
    fs::write(&path, record(pid, ticks, ticks)).unwrap();
    assert_eq!(sweep_stale_workers(&d.0), 0);
    assert!(path.exists() && live(pid));
    fs::rename(&path, d.0.join("other")).unwrap();
    fs::write(d.0.join("other"), record(99999999, 1, ticks)).unwrap();
    symlink("other", &path).unwrap();
    assert_eq!(sweep_stale_workers(&d.0), 0);
    assert!(live(pid));
    sleeper.kill().unwrap();
    sleeper.wait().unwrap();
}

#[test]
fn ga_neon_missing_owner_evidence_spares_live_worker() {
    let d = Dir::new();
    let (mut child, guard) =
        spawn_worker_with_registry(Command::new("/bin/sleep").arg("5"), Some(&d.0)).unwrap();
    let path = fs::read_dir(&d.0).unwrap().next().unwrap().unwrap().path();
    let record = fs::read_to_string(&path).unwrap();
    fs::write(
        path,
        record
            .lines()
            .filter(|l| !l.starts_with("owner_starttime="))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let count = sweep_stale_workers(&d.0);
    std::thread::sleep(Duration::from_millis(100));
    let survived = live(child.id());
    drop(guard);
    child.wait().unwrap();
    assert_eq!((count, survived), (0, true));
}

#[test]
fn ga_neon_worker_burst() {
    let d = Dir::new();
    let groups: Vec<_> = (0..12)
        .map(|_| {
            spawn_worker_with_registry(Command::new("/bin/sleep").arg("3"), Some(&d.0)).unwrap()
        })
        .collect();
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 12);
    assert_eq!(sweep_stale_workers(&d.0), 0);
    for (mut c, g) in groups {
        drop(g);
        assert!(!c.wait().unwrap().success());
    }
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 0);
}
