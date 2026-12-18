#![cfg(target_os = "linux")]
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("vh-attack-{}", ulid::Ulid::new()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn attack_h7_startup_window_race_probe() {
    const CHILD_ENV: &str = "CLIPNIC_ATTACK_STARTUP_WINDOW";

    // Pin just this test thread. Its re-exec and worker inherit the same CPU.
    // SAFETY: both calls use a live cpu_set_t of the supplied size and pid 0
    // selects the calling thread. The index is bounded by CPU_SETSIZE.
    unsafe {
        let mut mask: libc::cpu_set_t = std::mem::zeroed();
        let size = std::mem::size_of_val(&mask);
        assert_eq!(libc::sched_getaffinity(0, size, &raw mut mask), 0);
        let cpu = (0..libc::CPU_SETSIZE as usize)
            .find(|&i| libc::CPU_ISSET(i, &mask))
            .expect("at least one allowed CPU");
        libc::CPU_ZERO(&mut mask);
        libc::CPU_SET(cpu, &mut mask);
        assert_eq!(libc::sched_setaffinity(0, size, &raw const mask), 0);
    }

    if let Some(root) = std::env::var_os(CHILD_ENV) {
        let root = Path::new(&root);
        let script = root.join("fast_fork.sh");
        let mut cmd = Command::new(&script);
        let (mut child, _group) = vh_core::proc::spawn_worker(&mut cmd).expect("spawn_worker");
        let _ = child.wait();
        std::thread::sleep(Duration::from_secs(10));
        return;
    }

    let dir = TempDir::new();
    let root = dir.path();
    let script = root.join("fast_fork.sh");
    let pid_file = root.join("worker.pid");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\n/bin/sleep 10 &\necho $! > \"{}\"\n/bin/sleep 10\n",
            pid_file.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

    let mut escaped = 0usize;
    for _ in 0..100 {
        let _ = fs::remove_file(&pid_file);
        let mut owner = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "attack_h7_startup_window_race_probe"])
            .env(CHILD_ENV, root)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let worker_pid: u32 = loop {
            if let Ok(raw) = fs::read_to_string(&pid_file)
                && let Ok(pid) = raw.trim().parse()
            {
                break pid;
            }
            if Instant::now() >= deadline {
                let _ = owner.kill();
                let _ = owner.wait();
                panic!("worker never wrote pid");
            }
            std::thread::yield_now();
        };
        let kill_at = Instant::now();
        owner.kill().unwrap();
        owner.wait().unwrap();
        while kill_at.elapsed() < Duration::from_millis(300) && proc_is_live(worker_pid) {
            std::thread::sleep(Duration::from_millis(5));
        }
        if proc_is_live(worker_pid) {
            escaped += 1;
            let _ = Command::new("/bin/kill")
                .args(["-9", &worker_pid.to_string()])
                .status();
        }
    }
    assert_eq!(escaped, 0, "{escaped}/100 workers escaped startup window");
}

#[test]
fn double_fork_inside_worker_group_dies_with_owner() {
    const CHILD_ENV: &str = "CLIPNIC_WORKER_DOUBLE_FORK";
    if let Some(root) = std::env::var_os(CHILD_ENV) {
        let root = Path::new(&root);
        let script = root.join("double_fork.sh");
        let mut cmd = Command::new(&script);
        let (mut child, _group) = vh_core::proc::spawn_worker(&mut cmd).expect("spawn_worker");
        let _ = child.wait();
        std::thread::sleep(Duration::from_secs(10));
        return;
    }

    let dir = TempDir::new();
    let root = dir.path();
    let script = root.join("double_fork.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\n(\n  /bin/sleep 10 &\n  echo $! > \"{}/grandchild.pid\"\n)\necho $$ > \"{}/child.pid\"\n/bin/sleep 10\n",
            root.display(),
            root.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

    let mut owner = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "double_fork_inside_worker_group_dies_with_owner"])
        .env(CHILD_ENV, root)
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let (child_pid, grand_pid): (u32, u32) = loop {
        let c = fs::read_to_string(root.join("child.pid"))
            .ok()
            .and_then(|s| s.trim().parse().ok());
        let g = fs::read_to_string(root.join("grandchild.pid"))
            .ok()
            .and_then(|s| s.trim().parse().ok());
        if let (Some(c), Some(g)) = (c, g) {
            break (c, g);
        }
        assert!(Instant::now() < deadline, "fixture never wrote pids");
        std::thread::sleep(Duration::from_millis(5));
    };

    let kill_at = Instant::now();
    owner.kill().unwrap();
    owner.wait().unwrap();

    while kill_at.elapsed() < Duration::from_secs(1)
        && (proc_is_live(child_pid) || proc_is_live(grand_pid))
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let child_alive = proc_is_live(child_pid);
    let grand_alive = proc_is_live(grand_pid);
    for pid in [child_pid, grand_pid] {
        if proc_is_live(pid) {
            let _ = Command::new("/bin/kill")
                .args(["-9", &pid.to_string()])
                .status();
        }
    }
    assert!(
        !child_alive && !grand_alive,
        "double-fork orphan survived: child_alive={child_alive} ({child_pid}), grand_alive={grand_alive} ({grand_pid})"
    );
}

#[test]
fn fast_exiting_worker_child_does_not_fail_spawn_worker() {
    let dir = TempDir::new();
    let script = dir.path().join("fast.sh");
    fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

    for i in 0..30 {
        let mut cmd = Command::new(&script);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (mut child, group) = vh_core::proc::spawn_worker(&mut cmd)
            .unwrap_or_else(|e| panic!("spawn_worker failed on fast child at iter {i}: {e}"));
        let status = child.wait().unwrap();
        assert!(status.success());
        drop(group);
    }
}

#[test]
fn exec_failure_and_missing_cwd_return_error_without_deadlock_or_guard_leak() {
    let dir = TempDir::new();
    let non_exec = dir.path().join("not_exec.sh");
    fs::write(&non_exec, "#!/bin/sh\necho hi\n").unwrap();
    fs::set_permissions(&non_exec, fs::Permissions::from_mode(0o644)).unwrap();

    let mut cmd = Command::new(&non_exec);
    let err = vh_core::proc::spawn_worker(&mut cmd)
        .err()
        .expect("EACCES expected");
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

    let mut missing = Command::new(dir.path().join("does_not_exist"));
    let err2 = vh_core::proc::spawn_worker(&mut missing)
        .err()
        .expect("ENOENT expected");
    assert_eq!(err2.kind(), std::io::ErrorKind::NotFound);

    let mut bad_cwd = Command::new("/bin/true");
    bad_cwd.current_dir(dir.path().join("no_such_dir"));
    let err3 = vh_core::proc::spawn_worker(&mut bad_cwd)
        .err()
        .expect("ENOENT for missing cwd expected");
    assert_eq!(err3.kind(), std::io::ErrorKind::NotFound);
}

fn proc_is_live(pid: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some((_, rest)) = stat.rsplit_once(')') else {
        return false;
    };
    let state = rest.trim_start().as_bytes().first().copied();
    !matches!(state, Some(b'Z' | b'X' | b'x'))
}

fn proc_pgrp_and_sid(pid: u32) -> Option<(i32, i32)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    let _state = fields.next()?;
    let _ppid = fields.next()?;
    let pgrp: i32 = fields.next()?.parse().ok()?;
    let sid: i32 = fields.next()?.parse().ok()?;
    Some((pgrp, sid))
}

#[test]
fn double_fork_setsid_escapee_dies_with_owner() {
    const OWNER_ENV: &str = "CLIPNIC_WORKER_SETSID_OWNER";
    const WORKER_ENV: &str = "CLIPNIC_WORKER_SETSID_CHILD";

    if let Some(root) = std::env::var_os(WORKER_ENV) {
        let root = Path::new(&root);
        let my_pid = std::process::id();
        fs::write(root.join("child.pid"), format!("{my_pid}\n")).unwrap();
        // Double-fork into a brand new session via setsid().
        // SAFETY: immediate child only invokes libc syscalls and execs /bin/sleep.
        let mid = unsafe { libc::fork() };
        if mid == 0 {
            let _ = unsafe { libc::setsid() };
            let grand = unsafe { libc::fork() };
            if grand == 0 {
                let gpid = unsafe { libc::getpid() };
                let path = root.join("grand.pid");
                let _ = fs::write(&path, format!("{gpid}\n"));
                let prog = std::ffi::CString::new("/bin/sleep").unwrap();
                let secs = std::ffi::CString::new("30").unwrap();
                let argv = [prog.as_ptr(), secs.as_ptr(), std::ptr::null()];
                unsafe { libc::execv(prog.as_ptr(), argv.as_ptr()) };
                unsafe { libc::_exit(127) };
            }
            unsafe { libc::_exit(0) };
        }
        std::thread::sleep(Duration::from_secs(30));
        return;
    }

    if let Some(root) = std::env::var_os(OWNER_ENV) {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "double_fork_setsid_escapee_dies_with_owner"])
            .env(WORKER_ENV, &root)
            .env_remove(OWNER_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (mut child, _group) = vh_core::proc::spawn_worker(&mut cmd).expect("spawn_worker");
        let _ = child.wait();
        std::thread::sleep(Duration::from_secs(10));
        return;
    }

    let dir = TempDir::new();
    let root = dir.path();
    let mut owner = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "double_fork_setsid_escapee_dies_with_owner"])
        .env(OWNER_ENV, root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let (child_pid, grand_pid): (u32, u32) = loop {
        let c = fs::read_to_string(root.join("child.pid"))
            .ok()
            .and_then(|s| s.trim().parse().ok());
        let g = fs::read_to_string(root.join("grand.pid"))
            .ok()
            .and_then(|s| s.trim().parse().ok());
        if let (Some(c), Some(g)) = (c, g) {
            break (c, g);
        }
        if Instant::now() >= deadline {
            let _ = owner.kill();
            let _ = owner.wait();
            panic!("setsid fixture never wrote pids");
        }
        std::thread::sleep(Duration::from_millis(5));
    };

    // Confirm the grandchild genuinely escaped the worker's process group and session.
    let (child_pg, child_session) = proc_pgrp_and_sid(child_pid).expect("child stat");
    let (grand_pg, grand_session) = proc_pgrp_and_sid(grand_pid).expect("grand stat");
    assert_ne!(grand_pg, child_pg, "grandchild must leave worker pgid");
    assert_ne!(
        grand_session, child_session,
        "grandchild must enter a new session"
    );

    let kill_at = Instant::now();
    owner.kill().unwrap();
    owner.wait().unwrap();

    while kill_at.elapsed() < Duration::from_secs(1)
        && (proc_is_live(child_pid) || proc_is_live(grand_pid))
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let child_alive = proc_is_live(child_pid);
    let grand_alive = proc_is_live(grand_pid);
    for pid in [child_pid, grand_pid] {
        if proc_is_live(pid) {
            let _ = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        }
    }
    assert!(
        !child_alive && !grand_alive,
        "setsid double-fork escapee survived owner SIGKILL: child_alive={child_alive} ({child_pid}), grand_alive={grand_alive} ({grand_pid})"
    );
}

#[test]
fn setpgid_escapee_dies_with_owner() {
    const OWNER_ENV: &str = "CLIPNIC_WORKER_SETPGID_OWNER";
    const WORKER_ENV: &str = "CLIPNIC_WORKER_SETPGID_CHILD";

    if let Some(root) = std::env::var_os(WORKER_ENV) {
        let root = Path::new(&root);
        let my_pid = std::process::id();
        fs::write(root.join("child.pid"), format!("{my_pid}\n")).unwrap();
        // SAFETY: immediate child only calls setpgid + execv.
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            let _ = unsafe { libc::setpgid(0, 0) };
            let gpid = unsafe { libc::getpid() };
            let _ = fs::write(root.join("escaped.pid"), format!("{gpid}\n"));
            let prog = std::ffi::CString::new("/bin/sleep").unwrap();
            let secs = std::ffi::CString::new("30").unwrap();
            let argv = [prog.as_ptr(), secs.as_ptr(), std::ptr::null()];
            unsafe { libc::execv(prog.as_ptr(), argv.as_ptr()) };
            unsafe { libc::_exit(127) };
        }
        std::thread::sleep(Duration::from_secs(30));
        return;
    }

    if let Some(root) = std::env::var_os(OWNER_ENV) {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "setpgid_escapee_dies_with_owner"])
            .env(WORKER_ENV, &root)
            .env_remove(OWNER_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (mut child, _group) = vh_core::proc::spawn_worker(&mut cmd).expect("spawn_worker");
        let _ = child.wait();
        std::thread::sleep(Duration::from_secs(10));
        return;
    }

    let dir = TempDir::new();
    let root = dir.path();
    let mut owner = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "setpgid_escapee_dies_with_owner"])
        .env(OWNER_ENV, root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let (child_pid, escaped_pid): (u32, u32) = loop {
        let c = fs::read_to_string(root.join("child.pid"))
            .ok()
            .and_then(|s| s.trim().parse().ok());
        let e = fs::read_to_string(root.join("escaped.pid"))
            .ok()
            .and_then(|s| s.trim().parse().ok());
        if let (Some(c), Some(e)) = (c, e) {
            break (c, e);
        }
        if Instant::now() >= deadline {
            let _ = owner.kill();
            let _ = owner.wait();
            panic!("setpgid fixture never wrote pids");
        }
        std::thread::sleep(Duration::from_millis(5));
    };

    let (child_pg, _) = proc_pgrp_and_sid(child_pid).expect("child stat");
    let (esc_pg, _) = proc_pgrp_and_sid(escaped_pid).expect("escaped stat");
    assert_ne!(esc_pg, child_pg, "child must leave worker pgid");

    let kill_at = Instant::now();
    owner.kill().unwrap();
    owner.wait().unwrap();

    while kill_at.elapsed() < Duration::from_secs(1)
        && (proc_is_live(child_pid) || proc_is_live(escaped_pid))
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let child_alive = proc_is_live(child_pid);
    let esc_alive = proc_is_live(escaped_pid);
    for pid in [child_pid, escaped_pid] {
        if proc_is_live(pid) {
            let _ = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        }
    }
    assert!(
        !child_alive && !esc_alive,
        "setpgid escapee survived owner SIGKILL: child_alive={child_alive} ({child_pid}), esc_alive={esc_alive} ({escaped_pid})"
    );
}
