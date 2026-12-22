//! Shared subprocess launch, cgroup/process-group isolation, and crash-sweep cleanup.
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// Follow normal CLI and virtualenv symlinks, but reject empty files and directories.
pub fn executable_file(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Drain to EOF while retaining only the first `limit` bytes. Retry interrupted reads.
pub fn drain_pipe_bounded<R: std::io::Read>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut retained = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if retained.len() < limit {
                    let take = n.min(limit - retained.len());
                    retained.extend_from_slice(&chunk[..take]);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    retained
}

/// Kill the unreaped leader of a dedicated process group (and its cgroup, if tracked) and wait for it.
pub fn kill_process_group_and_reap(child: &mut Child) {
    kill_process_group_and_child(child);
    let _ = child.wait();
}

/// Only for an unreaped leader of a dedicated process group. Wait after signaling.
pub fn kill_process_group_and_child(child: &mut Child) {
    #[cfg(target_os = "linux")]
    {
        if let Some(worker) = lookup_active_worker(child.id()) {
            if let Some(dir) = worker.cgroup_dir {
                let _ = kill_cgroup_dir(&dir);
            } else {
                let _ = kill_processes_with_worker_tag(&worker.tag);
            }
        }
    }
    #[cfg(unix)]
    {
        if let Ok(pid) = libc::pid_t::try_from(child.id())
            && pid > 0
        {
            // SAFETY: `child` was spawned with `process_group(0)` and has not been reaped yet,
            // so `-pid` targets only this child's own process group.
            let _ = unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
    let _ = child.kill();
}

#[cfg(target_os = "linux")]
static WORKER_REGISTRY_DIR: std::sync::LazyLock<std::sync::RwLock<Option<PathBuf>>> =
    std::sync::LazyLock::new(|| std::sync::RwLock::new(None));

#[cfg(target_os = "linux")]
#[derive(Clone)]
struct ActiveWorker {
    cgroup_dir: Option<PathBuf>,
    tag: String,
}

#[cfg(target_os = "linux")]
static ACTIVE_WORKERS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<u32, ActiveWorker>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Register the vault directory where active worker records are stored for crash recovery.
pub fn set_worker_registry_dir(dir: PathBuf) {
    #[cfg(target_os = "linux")]
    {
        let mut slot = WORKER_REGISTRY_DIR
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = Some(dir);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = dir;
}

#[cfg(target_os = "linux")]
fn active_worker_registry_dir() -> Option<PathBuf> {
    WORKER_REGISTRY_DIR
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

#[cfg(target_os = "linux")]
fn register_active_worker(pid: u32, worker: ActiveWorker) {
    let mut map = ACTIVE_WORKERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.insert(pid, worker);
}

#[cfg(target_os = "linux")]
fn unregister_active_worker(pid: u32) {
    let mut map = ACTIVE_WORKERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.remove(&pid);
}

#[cfg(target_os = "linux")]
fn lookup_active_worker(pid: u32) -> Option<ActiveWorker> {
    let map = ACTIVE_WORKERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.get(&pid).cloned()
}

#[cfg(target_os = "linux")]
fn current_cgroup_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(override_dir) = std::env::var_os("CLIPNIC_TEST_CGROUP_ROOT") {
        let dir = PathBuf::from(override_dir);
        return dir.is_dir().then_some(dir);
    }
    let raw = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let rel = raw.lines().find_map(|line| line.strip_prefix("0::"))?;
    let trimmed = rel.trim().trim_start_matches('/');
    let base = if trimmed.is_empty() {
        PathBuf::from("/sys/fs/cgroup")
    } else {
        Path::new("/sys/fs/cgroup").join(trimmed)
    };
    base.is_dir().then_some(base)
}

#[cfg(target_os = "linux")]
fn is_valid_worker_cgroup_path(dir: &Path) -> bool {
    if !dir.starts_with("/sys/fs/cgroup") {
        return false;
    }
    if dir
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.starts_with("vh-w-"))
}

#[cfg(target_os = "linux")]
fn create_worker_cgroup() -> Option<(PathBuf, std::os::fd::OwnedFd)> {
    use std::os::unix::fs::OpenOptionsExt as _;

    let base = current_cgroup_dir()?;
    let dir = base.join(format!("vh-w-{}", ulid::Ulid::new()));
    if std::fs::create_dir(&dir).is_err() {
        return None;
    }
    if !dir.join("cgroup.kill").exists() {
        let _ = std::fs::remove_dir(&dir);
        return None;
    }
    let procs_file = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(dir.join("cgroup.procs"));
    if let Ok(file) = procs_file {
        Some((dir, file.into()))
    } else {
        let _ = std::fs::remove_dir(&dir);
        None
    }
}

#[cfg(target_os = "linux")]
fn cgroup_has_live_procs(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("cgroup.procs"))
        .is_ok_and(|raw| raw.lines().any(|l| !l.trim().is_empty()))
}

#[cfg(target_os = "linux")]
fn kill_cgroup_dir(dir: &Path) -> bool {
    if !is_valid_worker_cgroup_path(dir) {
        return false;
    }
    let had_procs = cgroup_has_live_procs(dir);
    let _ = std::fs::write(dir.join("cgroup.kill"), b"1");
    had_procs
}

#[cfg(target_os = "linux")]
fn remove_cgroup_dir_bounded(dir: &Path) {
    if !is_valid_worker_cgroup_path(dir) {
        return;
    }
    for _ in 0..80 {
        match remove_cgroup_tree(dir) {
            Ok(()) => return,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
}

/// Removes an empty worker cgroup and the ones inside it. A worker that starts workers of its own
/// has them there, and killing it kills the guards that would have removed them.
#[cfg(target_os = "linux")]
fn remove_cgroup_tree(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) && is_valid_worker_cgroup_path(&entry.path())
        {
            let _ = remove_cgroup_tree(&entry.path());
        }
    }
    std::fs::remove_dir(dir)
}

/// Removes a worker's record, unless its cgroup is still there: then the record is all the next
/// start has to find it by.
#[cfg(target_os = "linux")]
fn forget_worker(record: Option<&Path>, cgroup: Option<&Path>) {
    if let Some(record) = record
        && !cgroup.is_some_and(Path::is_dir)
    {
        let _ = std::fs::remove_file(record);
    }
}

#[cfg(target_os = "linux")]
fn parse_proc_stat(stat: &str) -> Option<(u8, u64)> {
    let (_, rest) = stat.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    let state = fields.next()?.as_bytes().first().copied()?;
    // Field 22 (1-based) is starttime; after `)` field 3 is index 0, so field 22 is index 19.
    let starttime = fields.nth(18)?.parse::<u64>().ok()?;
    Some((state, starttime))
}

#[cfg(target_os = "linux")]
fn proc_state_and_starttime(pid: u32) -> Option<(u8, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_proc_stat(&stat)
}

#[cfg(target_os = "linux")]
fn proc_is_live_with_starttime(pid: u32, expected_starttime: u64) -> bool {
    proc_state_and_starttime(pid).is_some_and(|(state, start)| {
        start == expected_starttime && !matches!(state, b'Z' | b'X' | b'x')
    })
}

/// Fail-closed check: returns `true` only with complete proof that `(owner_pid, owner_starttime)`
/// is no longer alive (missing `/proc/<pid>/stat`, zombie/dead state, or reused PID with a
/// different `starttime`). Missing evidence, zero values, own PID, or unreadable `/proc` always
/// return `false` so live workers are never killed.
#[cfg(target_os = "linux")]
fn owner_is_proven_dead(owner_pid: u32, owner_starttime: u64, my_pid: u32) -> bool {
    if owner_pid == 0 || owner_starttime == 0 || owner_pid == my_pid {
        return false;
    }
    match std::fs::read_to_string(format!("/proc/{owner_pid}/stat")) {
        Ok(raw_stat) => {
            let Some((state, observed_starttime)) = parse_proc_stat(&raw_stat) else {
                return false;
            };
            observed_starttime != owner_starttime || matches!(state, b'Z' | b'X' | b'x')
        }
        Err(err) => {
            err.kind() == std::io::ErrorKind::NotFound || err.raw_os_error() == Some(libc::ESRCH)
        }
    }
}

#[cfg(target_os = "linux")]
fn kill_processes_with_worker_tag(tag: &str) -> usize {
    use std::os::unix::fs::MetadataExt as _;

    if tag.is_empty() {
        return 0;
    }
    let needle = format!("CLIPNIC_WORKER_TAG={tag}");
    let my_pid = std::process::id();
    // SAFETY: `getuid` has no preconditions and always succeeds.
    let owner_uid = unsafe { libc::getuid() };
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return 0;
    };
    let mut killed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = name_str.parse::<u32>() else {
            continue;
        };
        if pid == my_pid {
            continue;
        }
        let path = entry.path();
        if std::fs::metadata(&path).is_ok_and(|m| m.uid() != owner_uid) {
            continue;
        }
        let Ok(raw) = std::fs::read(path.join("environ")) else {
            continue;
        };
        if raw.split(|&b| b == 0).any(|kv| kv == needle.as_bytes())
            && let Ok(raw_pid) = libc::pid_t::try_from(pid)
            && raw_pid > 0
        {
            // SAFETY: `raw_pid` belongs to our UID and carries this dead worker's unique tag.
            if unsafe { libc::kill(raw_pid, libc::SIGKILL) } == 0 {
                killed += 1;
            }
        }
    }
    killed
}

#[cfg(target_os = "linux")]
fn write_worker_record(
    registry_dir: &Path,
    tag: &str,
    child_pid: libc::pid_t,
    cgroup_dir: Option<&Path>,
) -> Option<PathBuf> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let parent = registry_dir.parent()?;
    if !parent.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return None;
    }
    if std::fs::symlink_metadata(registry_dir).is_ok_and(|m| m.is_symlink() || !m.is_dir()) {
        return None;
    }
    if std::fs::create_dir_all(registry_dir).is_err() {
        return None;
    }
    let owner_pid = std::process::id();
    let owner_start = proc_state_and_starttime(owner_pid).map_or(0, |(_, s)| s);
    let worker_pid_u32 = u32::try_from(child_pid).ok()?;
    let worker_start = proc_state_and_starttime(worker_pid_u32).map_or(0, |(_, s)| s);
    let record_path = registry_dir.join(format!("w-{tag}.worker"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&record_path)
        .ok()?;
    let cgroup_str = cgroup_dir.and_then(|p| p.to_str()).unwrap_or("");
    let body = format!(
        "owner_pid={owner_pid}\nowner_starttime={owner_start}\nworker_pid={worker_pid_u32}\nworker_starttime={worker_start}\ncgroup={cgroup_str}\ntag={tag}\n"
    );
    if file.write_all(body.as_bytes()).is_err() {
        let _ = std::fs::remove_file(&record_path);
        return None;
    }
    Some(record_path)
}

/// Find and terminate any leftover workers (including `setsid`/`setpgid` escapees) recorded
/// under `registry_dir` whose owning app process is no longer alive. Returns the number of
/// stale worker records whose surviving processes were killed. A record whose cgroup could not be
/// removed stays for the next sweep.
pub fn sweep_stale_workers(registry_dir: &Path) -> usize {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = registry_dir;
        0
    }
    #[cfg(target_os = "linux")]
    {
        if !registry_dir
            .symlink_metadata()
            .is_ok_and(|m| !m.is_symlink() && m.is_dir())
        {
            return 0;
        }
        let Ok(entries) = std::fs::read_dir(registry_dir) else {
            return 0;
        };
        let my_pid = std::process::id();
        let mut killed_workers = 0usize;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if !name_str.starts_with("w-") || !name_str.ends_with(".worker") {
                continue;
            }
            let path = entry.path();
            if !path
                .symlink_metadata()
                .is_ok_and(|m| !m.is_symlink() && m.is_file())
            {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let mut owner_pid: Option<u32> = None;
            let mut owner_starttime: Option<u64> = None;
            let mut worker_pid: Option<u32> = None;
            let mut worker_starttime: Option<u64> = None;
            let mut cgroup: Option<PathBuf> = None;
            let mut tag: Option<String> = None;
            for line in raw.lines() {
                if let Some(v) = line.strip_prefix("owner_pid=") {
                    owner_pid = v.trim().parse().ok();
                } else if let Some(v) = line.strip_prefix("owner_starttime=") {
                    owner_starttime = v.trim().parse().ok();
                } else if let Some(v) = line.strip_prefix("worker_pid=") {
                    worker_pid = v.trim().parse().ok();
                } else if let Some(v) = line.strip_prefix("worker_starttime=") {
                    worker_starttime = v.trim().parse().ok();
                } else if let Some(v) = line.strip_prefix("cgroup=") {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() {
                        cgroup = Some(PathBuf::from(trimmed));
                    }
                } else if let Some(v) = line.strip_prefix("tag=") {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() {
                        tag = Some(trimmed.to_owned());
                    }
                }
            }

            let (Some(opid), Some(ostart)) = (owner_pid, owner_starttime) else {
                // Without complete owner identity evidence, never kill or delete the record.
                continue;
            };
            if !owner_is_proven_dead(opid, ostart, my_pid) {
                // Owning app instance is still running or cannot be proven dead.
                continue;
            }

            let mut killed_any = false;
            if let Some(ref cgrp) = cgroup
                && is_valid_worker_cgroup_path(cgrp)
            {
                if kill_cgroup_dir(cgrp) {
                    killed_any = true;
                }
                remove_cgroup_dir_bounded(cgrp);
            }
            if let Some(ref t) = tag
                && kill_processes_with_worker_tag(t) > 0
            {
                killed_any = true;
            }
            if let (Some(wpid), Some(wstart)) = (worker_pid, worker_starttime)
                && wstart > 0
                && proc_is_live_with_starttime(wpid, wstart)
                && let Ok(raw_wpid) = libc::pid_t::try_from(wpid)
                && raw_wpid > 0
            {
                // SAFETY: `wpid` matches recorded `worker_starttime`, preventing PID-reuse misfires.
                let _ = unsafe { libc::kill(-raw_wpid, libc::SIGKILL) };
                if unsafe { libc::kill(raw_wpid, libc::SIGKILL) } == 0 {
                    killed_any = true;
                }
            }
            if killed_any {
                killed_workers += 1;
            }
            let ours = cgroup.filter(|c| is_valid_worker_cgroup_path(c));
            forget_worker(Some(&path), ours.as_deref());
        }
        killed_workers
    }
}

#[cfg(target_os = "linux")]
struct WorkerGate {
    pid_r: libc::c_int,
    pid_w: libc::c_int,
    go_r: libc::c_int,
    go_w: libc::c_int,
    cgroup_procs_fd: libc::c_int,
    armed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(target_os = "linux")]
fn cloexec_pipe() -> std::io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::{FromRawFd as _, OwnedFd};

    let mut fds = [-1; 2];
    // SAFETY: `fds` points to a valid 2-element `c_int` array for `pipe2`.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `pipe2` succeeded and returned two newly opened owned file descriptors.
    let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
    // SAFETY: `fds[1]` is the write end returned by `pipe2`.
    let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    Ok((read_fd, write_fd))
}

#[cfg(target_os = "linux")]
unsafe fn write_all_raw(fd: libc::c_int, mut buf: &[u8]) -> std::io::Result<()> {
    while !buf.is_empty() {
        // SAFETY: `buf` is valid for `buf.len()` bytes; `write` is async-signal-safe.
        let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(err);
        }
        if n == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero));
        }
        buf = &buf[n.cast_unsigned()..];
    }
    Ok(())
}

#[cfg(target_os = "linux")]
unsafe fn read_byte_raw(fd: libc::c_int) -> std::io::Result<Option<u8>> {
    let mut byte = 0u8;
    loop {
        // SAFETY: `&raw mut byte` is valid for 1 byte; `read` is async-signal-safe.
        let n = unsafe { libc::read(fd, (&raw mut byte).cast(), 1) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(err);
        }
        return Ok((n == 1).then_some(byte));
    }
}

/// Isolate the tool for group cancellation and bind its lifetime to the spawning thread on Linux.
fn configure_media_child(cmd: &mut Command, #[cfg(target_os = "linux")] gate: Option<WorkerGate>) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt as _;
        use std::sync::atomic::Ordering;

        let parent = std::process::id();
        // SAFETY: the post-fork hook only uses async-signal-safe Linux calls,
        // atomic loads, and allocation-free errors.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(
                    libc::PR_SET_PDEATHSIG,
                    libc::SIGKILL as libc::c_ulong,
                    0usize,
                    0usize,
                    0usize,
                ) == -1
                {
                    return Err(std::io::Error::last_os_error());
                }
                // The parent may have died between fork and prctl.
                if libc::getppid().cast_unsigned() != parent {
                    return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
                }
                if let Some(ref gate) = gate
                    && gate.armed.load(Ordering::Acquire)
                {
                    // Guarantee this child already leads its own process group and belongs to
                    // its dedicated cgroup before sending its PID so every descendant (even one
                    // that calls setsid/setpgid) is captured from its first instruction.
                    if libc::setpgid(0, 0) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if gate.cgroup_procs_fd >= 0 {
                        let move_res = write_all_raw(gate.cgroup_procs_fd, b"0");
                        let _ = libc::close(gate.cgroup_procs_fd);
                        move_res?;
                    }
                    let _ = libc::close(gate.pid_r);
                    let _ = libc::close(gate.go_w);
                    let pid_bytes = libc::getpid().to_ne_bytes();
                    let write_res = write_all_raw(gate.pid_w, &pid_bytes);
                    let _ = libc::close(gate.pid_w);
                    write_res?;
                    let ack = read_byte_raw(gate.go_r);
                    let _ = libc::close(gate.go_r);
                    if ack? != Some(1) {
                        return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
                    }
                }
                Ok(())
            });
        }
    }
}

#[cfg(target_os = "linux")]
type SpawnHoldFds = Vec<std::os::fd::OwnedFd>;

#[cfg(target_os = "linux")]
struct SpawnRequest {
    command: Command,
    reply: std::sync::mpsc::Sender<(Command, std::io::Result<Child>)>,
    hold_fds: SpawnHoldFds,
    priority_hook: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

#[cfg(target_os = "linux")]
fn current_priority() -> i32 {
    // SAFETY: Linux returns the calling thread's current nice value.
    unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) }.min(19)
}

/// Establish the normal launcher priority before a media worker lowers its own.
#[cfg(target_os = "linux")]
pub fn prepare_media_launcher() -> std::io::Result<()> {
    media_launcher(current_priority()).map(|_| ())
}

#[cfg(target_os = "linux")]
fn media_launcher(priority: i32) -> std::io::Result<(i32, std::sync::mpsc::Sender<SpawnRequest>)> {
    use std::sync::{Mutex, atomic::Ordering, mpsc};

    // A launcher may lower its children's priority, but cannot raise it without
    // privileges. If a quieter caller arrived first, keep that thread alive
    // for PDEATHSIG and start a new baseline from the higher priority caller.
    static LAUNCHERS: Mutex<Vec<(i32, mpsc::Sender<SpawnRequest>)>> = Mutex::new(Vec::new());
    let mut launchers = LAUNCHERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if launchers.last().is_none_or(|(base, _)| *base > priority) {
        let (tx, rx) = mpsc::channel::<SpawnRequest>();
        std::thread::Builder::new()
            .name("media-spawn".into())
            .spawn(move || {
                for SpawnRequest {
                    mut command,
                    reply,
                    hold_fds,
                    priority_hook,
                } in rx
                {
                    let child = command.spawn();
                    if let Some(active) = priority_hook {
                        active.store(false, Ordering::Relaxed);
                    }
                    drop(hold_fds);
                    if let Err(mpsc::SendError((_, Ok(mut orphan)))) = reply.send((command, child))
                    {
                        kill_process_group_and_child(&mut orphan);
                        let _ = orphan.wait();
                    }
                }
            })?;
        launchers.push((priority, tx));
    }
    let (base, sender) = launchers
        .last()
        .ok_or_else(|| std::io::Error::other("no media launcher"))?;
    Ok((*base, sender.clone()))
}

#[cfg(target_os = "linux")]
fn enqueue_spawn(
    cmd: &mut Command,
    hold_fds: SpawnHoldFds,
) -> std::io::Result<std::sync::mpsc::Receiver<(Command, std::io::Result<Child>)>> {
    use std::os::unix::process::CommandExt as _;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    let priority = current_priority();
    let (base, sender) = media_launcher(priority)?;
    let mut priority_hook = None;
    if base < priority {
        // Command retains pre_exec hooks on reuse. Disarm this one in the
        // launcher after spawn so a later full-power request stays unchanged.
        let active = Arc::new(AtomicBool::new(true));
        let enabled = Arc::clone(&active);
        // SAFETY: only an atomic load and a Linux syscall after fork.
        unsafe {
            cmd.pre_exec(move || {
                if enabled.load(Ordering::Relaxed)
                    && libc::setpriority(libc::PRIO_PROCESS, 0, priority) == -1
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        priority_hook = Some(active);
    }
    let (reply, result) = mpsc::channel();
    let command = std::mem::replace(cmd, Command::new(""));
    if let Err(mpsc::SendError(req)) = sender.send(SpawnRequest {
        command,
        reply,
        hold_fds,
        priority_hook,
    }) {
        *cmd = req.command;
        return Err(std::io::Error::other("media spawner stopped"));
    }
    Ok(result)
}

/// Launch on a permanent Linux thread. `PR_SET_PDEATHSIG` follows the thread
/// that forks, even when another worker owns and waits for the returned child.
/// Only spawn on the same launcher is serialized. Pipe reads, cancellation and waits stay with callers.
pub fn spawn_media_child(cmd: &mut Command) -> std::io::Result<Child> {
    #[cfg(not(target_os = "linux"))]
    {
        configure_media_child(cmd);
        cmd.spawn()
    }
    #[cfg(target_os = "linux")]
    {
        configure_media_child(cmd, None);
        let result = enqueue_spawn(cmd, Vec::new())?;
        let (command, child) = result.recv().map_err(std::io::Error::other)?;
        *cmd = command;
        child
    }
}

/// Guards a worker and all of its descendants (including double-forked or `setsid`/`setpgid`
/// processes) across both normal shutdown and abrupt `SIGKILL` of the owning application.
/// Keep it until the tool has exited.
pub struct WorkerGroup {
    #[cfg(target_os = "linux")]
    guard: Option<Child>,
    #[cfg(target_os = "linux")]
    cgroup_dir: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    tag: String,
    #[cfg(target_os = "linux")]
    child_pid: Option<u32>,
    #[cfg(target_os = "linux")]
    worker_starttime: Option<u64>,
    #[cfg(target_os = "linux")]
    record_path: Option<PathBuf>,
}

impl Drop for WorkerGroup {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            use std::io::Write as _;

            let pid = self.child_pid.take();
            if let Some(pid) = pid {
                unregister_active_worker(pid);
            }
            if let Some(ref cgrp) = self.cgroup_dir {
                let _ = kill_cgroup_dir(cgrp);
                if let Some(mut guard) = self.guard.take() {
                    if let Some(mut stdin) = guard.stdin.take() {
                        let _ = stdin.write_all(b"q\n");
                    }
                    let _ = guard.wait();
                }
                remove_cgroup_dir_bounded(cgrp);
            } else {
                let _ = kill_processes_with_worker_tag(&self.tag);
                if let (Some(pid), Some(wstart)) = (pid, self.worker_starttime)
                    && wstart > 0
                    && proc_is_live_with_starttime(pid, wstart)
                    && let Ok(raw_pid) = libc::pid_t::try_from(pid)
                    && raw_pid > 0
                {
                    // SAFETY: `pid` still matches `worker_starttime`, preventing PID-reuse misfires.
                    let _ = unsafe { libc::kill(-raw_pid, libc::SIGKILL) };
                }
                if let Some(mut guard) = self.guard.take() {
                    if let Some(mut stdin) = guard.stdin.take() {
                        let _ = stdin.write_all(b"q\n");
                    }
                    let _ = guard.wait();
                }
            }
            forget_worker(self.record_path.as_deref(), self.cgroup_dir.as_deref());
        }
    }
}

// The record goes last and only with the cgroup, as in `forget_worker`. Cgroups of workers that the
// worker started go first, two levels deep; anything deeper is left to the next start.
#[cfg(target_os = "linux")]
const GUARD_CGROUP_SCRIPT: &str = "\
printf x; \
if ! read -r _; then \
  printf 1 > \"$1/cgroup.kill\" 2>/dev/null; \
  i=0; \
  while [ \"$i\" -lt 100 ]; do \
    /bin/rmdir \"$1\"/vh-w-*/vh-w-* \"$1\"/vh-w-* 2>/dev/null; \
    /bin/rmdir \"$1\" 2>/dev/null && break; \
    /bin/sleep 0.01; \
    i=$((i + 1)); \
  done; \
  [ -n \"$2\" ] && [ ! -d \"$1\" ] && /bin/rm -f \"$2\" 2>/dev/null; \
fi";

#[cfg(target_os = "linux")]
const GUARD_FALLBACK_SCRIPT: &str = "\
printf x; \
if ! read -r _; then \
  tag=\"$1\"; rec=\"$2\"; wpid=\"$3\"; wstart=\"$4\"; \
  nl='\n'; \
  for f in /proc/[0-9]*/environ; do \
    p=${f#/proc/}; p=${p%/environ}; \
    [ \"$p\" = \"$$\" ] && continue; \
    env_lines=$(/bin/tr '\\0' '\\n' < \"$f\" 2>/dev/null); \
    case \"${nl}${env_lines}${nl}\" in \
      *\"${nl}CLIPNIC_WORKER_TAG=${tag}${nl}\"*) kill -KILL \"$p\" 2>/dev/null ;; \
    esac; \
  done; \
  if [ -n \"$wpid\" ] && [ -n \"$wstart\" ] && [ \"$wstart\" != \"0\" ] && [ -r \"/proc/$wpid/stat\" ]; then \
    rest=$(/bin/cat \"/proc/$wpid/stat\" 2>/dev/null); \
    rest=${rest##*) }; \
    set -- $rest; \
    if [ \"$#\" -ge 20 ]; then \
      shift 19; \
      [ \"$1\" = \"$wstart\" ] && kill -KILL \"-$wpid\" 2>/dev/null; \
    fi; \
  fi; \
  [ -n \"$rec\" ] && /bin/rm -f \"$rec\" 2>/dev/null; \
fi";

/// Launch a script or agent that may itself spawn long-running workers (including
/// processes that double-fork or call `setsid`/`setpgid`).
pub fn spawn_worker(cmd: &mut Command) -> std::io::Result<(Child, WorkerGroup)> {
    #[cfg(target_os = "linux")]
    let registry = active_worker_registry_dir();
    #[cfg(not(target_os = "linux"))]
    let registry: Option<PathBuf> = None;
    spawn_worker_with_registry(cmd, registry.as_deref())
}

/// Launch a guarded worker and optionally record it under `registry_dir` for crash-recovery sweeps.
pub fn spawn_worker_with_registry(
    cmd: &mut Command,
    registry_dir: Option<&Path>,
) -> std::io::Result<(Child, WorkerGroup)> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = registry_dir;
        return Ok((spawn_media_child(cmd)?, WorkerGroup {}));
    }

    #[cfg(target_os = "linux")]
    {
        use std::fs::File;
        use std::io::{Read as _, Write as _};
        use std::os::fd::AsRawFd as _;
        use std::os::unix::process::CommandExt as _;
        use std::process::Stdio;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let tag = ulid::Ulid::new().to_string();
        cmd.env("CLIPNIC_WORKER_TAG", &tag);

        let (cgroup_dir, cgroup_procs_fd) = match create_worker_cgroup() {
            Some((dir, fd)) => (Some(dir), Some(fd)),
            None => (None, None),
        };

        let (pid_r, pid_w) = match cloexec_pipe() {
            Ok(pair) => pair,
            Err(err) => {
                drop(cgroup_procs_fd);
                if let Some(ref dir) = cgroup_dir {
                    remove_cgroup_dir_bounded(dir);
                }
                return Err(err);
            }
        };
        let (go_r, go_w) = match cloexec_pipe() {
            Ok(pair) => pair,
            Err(err) => {
                drop(cgroup_procs_fd);
                if let Some(ref dir) = cgroup_dir {
                    remove_cgroup_dir_bounded(dir);
                }
                return Err(err);
            }
        };

        let armed = Arc::new(AtomicBool::new(true));
        let gate = WorkerGate {
            pid_r: pid_r.as_raw_fd(),
            pid_w: pid_w.as_raw_fd(),
            go_r: go_r.as_raw_fd(),
            go_w: go_w.as_raw_fd(),
            cgroup_procs_fd: cgroup_procs_fd
                .as_ref()
                .map_or(-1, std::os::fd::AsRawFd::as_raw_fd),
            armed: Arc::clone(&armed),
        };
        configure_media_child(cmd, Some(gate));

        let mut hold_fds = vec![pid_w, go_r];
        if let Some(fd) = cgroup_procs_fd {
            hold_fds.push(fd);
        }
        let result = match enqueue_spawn(cmd, hold_fds) {
            Ok(rx) => rx,
            Err(err) => {
                if let Some(ref dir) = cgroup_dir {
                    remove_cgroup_dir_bounded(dir);
                }
                return Err(err);
            }
        };
        let mut pid_file = File::from(pid_r);
        let mut go_file = File::from(go_w);

        let mut pid_bytes = [0u8; std::mem::size_of::<libc::pid_t>()];
        let mut record_path: Option<PathBuf> = None;
        let guard_or_err = if pid_file.read_exact(&mut pid_bytes).is_ok() {
            let child_pid = libc::pid_t::from_ne_bytes(pid_bytes);
            let child_pid_u32 = u32::try_from(child_pid).ok();
            let worker_starttime = child_pid_u32
                .and_then(proc_state_and_starttime)
                .map(|(_, start)| start);
            record_path = registry_dir
                .and_then(|dir| write_worker_record(dir, &tag, child_pid, cgroup_dir.as_deref()));
            let record_arg = record_path.as_deref().and_then(Path::to_str).unwrap_or("");

            // Attach the guard and wait until the shell has initialized before letting
            // the child exec so workers forked by the child (including setsid/setpgid
            // descendants) can never outlive this owner during startup.
            let mut guard_cmd = Command::new("/bin/sh");
            guard_cmd
                .env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .process_group(0);
            if let Some(ref cgrp) = cgroup_dir {
                guard_cmd.args([
                    "-c",
                    GUARD_CGROUP_SCRIPT,
                    "vh-guard",
                    cgrp.to_str().unwrap_or(""),
                    record_arg,
                ]);
            } else {
                let child_pid_str = child_pid_u32.map_or_else(String::new, |p| p.to_string());
                let worker_start_str = worker_starttime.map_or_else(String::new, |s| s.to_string());
                guard_cmd.args([
                    "-c",
                    GUARD_FALLBACK_SCRIPT,
                    "vh-guard",
                    &tag,
                    record_arg,
                    &child_pid_str,
                    &worker_start_str,
                ]);
            }

            match guard_cmd.spawn() {
                Ok(mut guard) => {
                    let ready_res = guard.stdout.take().map_or_else(
                        || Err(std::io::Error::other("worker guard stdout missing")),
                        |mut out| {
                            let mut byte = [0u8; 1];
                            out.read_exact(&mut byte)
                        },
                    );
                    let group = WorkerGroup {
                        guard: Some(guard),
                        cgroup_dir: cgroup_dir.clone(),
                        tag: tag.clone(),
                        child_pid: child_pid_u32,
                        worker_starttime,
                        record_path: record_path.clone(),
                    };
                    match ready_res {
                        Ok(()) => {
                            let _ = go_file.write_all(&[1]);
                            drop(go_file);
                            Ok(Some(group))
                        }
                        Err(err) => {
                            drop(go_file);
                            drop(group);
                            Err(err)
                        }
                    }
                }
                Err(err) => {
                    drop(go_file);
                    if let Some(ref cgrp) = cgroup_dir {
                        let _ = kill_cgroup_dir(cgrp);
                        remove_cgroup_dir_bounded(cgrp);
                    }
                    forget_worker(record_path.as_deref(), cgroup_dir.as_deref());
                    Err(err)
                }
            }
        } else {
            // Child failed before reaching the pre_exec gate; surface the spawner error.
            drop(go_file);
            Ok(None)
        };
        drop(pid_file);

        let (command, child_res) = result.recv().map_err(std::io::Error::other)?;
        armed.store(false, Ordering::Release);
        *cmd = command;

        match (child_res, guard_or_err) {
            (Ok(child), Ok(Some(group))) => {
                register_active_worker(
                    child.id(),
                    ActiveWorker {
                        cgroup_dir: group.cgroup_dir.clone(),
                        tag: group.tag.clone(),
                    },
                );
                Ok((child, group))
            }
            (Ok(mut child), Ok(None)) => {
                kill_process_group_and_child(&mut child);
                let _ = child.wait();
                if let Some(ref cgrp) = cgroup_dir {
                    let _ = kill_cgroup_dir(cgrp);
                    remove_cgroup_dir_bounded(cgrp);
                }
                forget_worker(record_path.as_deref(), cgroup_dir.as_deref());
                Err(std::io::Error::other("worker gate failed to attach guard"))
            }
            (Ok(mut child), Err(guard_err)) => {
                kill_process_group_and_child(&mut child);
                let _ = child.wait();
                if let Some(ref cgrp) = cgroup_dir {
                    let _ = kill_cgroup_dir(cgrp);
                    remove_cgroup_dir_bounded(cgrp);
                }
                forget_worker(record_path.as_deref(), cgroup_dir.as_deref());
                Err(guard_err)
            }
            (Err(child_err), Ok(Some(group))) => {
                drop(group);
                Err(child_err)
            }
            (Err(child_err), Ok(None)) => {
                if let Some(ref cgrp) = cgroup_dir {
                    let _ = kill_cgroup_dir(cgrp);
                    remove_cgroup_dir_bounded(cgrp);
                }
                forget_worker(record_path.as_deref(), cgroup_dir.as_deref());
                Err(child_err)
            }
            (Err(_), Err(guard_err)) => {
                if let Some(ref cgrp) = cgroup_dir {
                    let _ = kill_cgroup_dir(cgrp);
                    remove_cgroup_dir_bounded(cgrp);
                }
                forget_worker(record_path.as_deref(), cgroup_dir.as_deref());
                Err(guard_err)
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    #[test]
    fn wave4_media_priority_orders() {
        let Some(order) = std::env::var_os("W4_PRIORITY_ORDER") else {
            for order in ["0,15,0", "15,0,10"] {
                let out = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "proc::tests::wave4_media_priority_orders"])
                    .env("W4_PRIORITY_ORDER", order)
                    .output()
                    .unwrap();
                let log = String::from_utf8_lossy(&out.stdout);
                assert!(
                    out.status.success() && log.contains("1 passed"),
                    "{order}: {log}"
                );
            }
            return;
        };
        // SAFETY: reads the calling thread's priority.
        let baseline = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
        for delta in order.to_str().unwrap().split(',') {
            let delta = delta.parse::<i32>().unwrap();
            let actual = std::thread::spawn(move || {
                // SAFETY: changes only this disposable thread.
                unsafe { libc::nice(delta) };
                let mut cmd = Command::new("nice");
                cmd.stdout(Stdio::piped());
                let out = spawn_media_child(&mut cmd)
                    .unwrap()
                    .wait_with_output()
                    .unwrap();
                String::from_utf8(out.stdout)
                    .unwrap()
                    .trim()
                    .parse::<i32>()
                    .unwrap()
            })
            .join()
            .unwrap();
            assert_eq!(actual, (baseline + delta).min(19));
            // SAFETY: reads the calling thread's priority.
            assert_eq!(
                unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) },
                baseline
            );
        }
    }

    struct TestDir(PathBuf);
    impl TestDir {
        fn new(prefix: &str) -> Self {
            let p = std::env::temp_dir().join(format!("{prefix}-{}", ulid::Ulid::new()));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct KillOnDrop(Option<Child>);
    impl KillOnDrop {
        fn new(child: Child) -> Self {
            Self(Some(child))
        }
        fn id(&self) -> u32 {
            self.0.as_ref().expect("child").id()
        }
    }
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    fn pid_is_live(pid: u32) -> bool {
        proc_state_and_starttime(pid).is_some_and(|(s, _)| !matches!(s, b'Z' | b'X' | b'x'))
    }

    fn read_worker_record_fields(reg_dir: &Path) -> Option<(String, String)> {
        let entry = fs::read_dir(reg_dir)
            .ok()?
            .flatten()
            .find(|e| e.path().extension().is_some_and(|x| x == "worker"))?;
        let raw = fs::read_to_string(entry.path()).ok()?;
        let cgroup = raw
            .lines()
            .find_map(|l| l.strip_prefix("cgroup="))
            .unwrap_or("")
            .to_owned();
        let tag = raw
            .lines()
            .find_map(|l| l.strip_prefix("tag="))
            .unwrap_or("")
            .to_owned();
        Some((cgroup, tag))
    }

    #[test]
    fn non_cgroup_fallback_stops_setsid_escapee_and_spares_untagged() {
        const MODE_ENV: &str = "CLIPNIC_TEST_FALLBACK_MODE";
        const WORK_ENV: &str = "CLIPNIC_TEST_FALLBACK_DIR";

        if let Some(mode) = std::env::var_os(MODE_ENV) {
            let work = PathBuf::from(std::env::var_os(WORK_ENV).expect("work dir"));
            let reg = work.join("reg");
            fs::create_dir_all(&reg).unwrap();
            let marker = work.join("grand.pid");
            let mut cmd = Command::new("/bin/sh");
            cmd.args([
                "-c",
                r#"setsid /bin/sh -c 'echo $$ > "$1"; exec /bin/sleep 30' child "$1" & wait"#,
                "parent",
            ])
            .arg(&marker)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

            if mode == "cancel" {
                let (mut child, guard) = spawn_worker_with_registry(&mut cmd, Some(&reg)).unwrap();
                let deadline = Instant::now() + Duration::from_secs(3);
                let grand_pid: u32 = loop {
                    if let Some(pid) = fs::read_to_string(&marker)
                        .ok()
                        .and_then(|s| s.trim().parse().ok())
                    {
                        break pid;
                    }
                    assert!(Instant::now() < deadline, "setsid child never wrote pid");
                    std::thread::sleep(Duration::from_millis(5));
                };
                let (cgroup, tag) =
                    read_worker_record_fields(&reg).expect("worker record must exist");
                assert!(
                    cgroup.is_empty(),
                    "expected non-cgroup fallback, got cgroup={cgroup}"
                );
                assert!(!tag.is_empty(), "expected non-empty CLIPNIC_WORKER_TAG");

                let bystander_plain = KillOnDrop::new(
                    Command::new("/bin/sleep")
                        .arg("30")
                        .env_remove("CLIPNIC_WORKER_TAG")
                        .spawn()
                        .unwrap(),
                );
                let bystander_suffix = KillOnDrop::new(
                    Command::new("/bin/sleep")
                        .arg("30")
                        .env("CLIPNIC_WORKER_TAG", format!("{tag}extra"))
                        .env("OTHER_CLIPNIC_WORKER_TAG", &tag)
                        .spawn()
                        .unwrap(),
                );

                kill_process_group_and_reap(&mut child);
                drop(guard);

                let kill_deadline = Instant::now() + Duration::from_secs(1);
                while Instant::now() < kill_deadline && pid_is_live(grand_pid) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let grand_alive = pid_is_live(grand_pid);
                if grand_alive {
                    // SAFETY: clean up leaked test sleeper before failing assertion.
                    let _ = unsafe { libc::kill(grand_pid as libc::pid_t, libc::SIGKILL) };
                }
                let plain_alive = pid_is_live(bystander_plain.id());
                let suffix_alive = pid_is_live(bystander_suffix.id());
                assert!(
                    !grand_alive,
                    "fallback cancel+drop failed to stop setsid escapee {grand_pid}"
                );
                assert!(plain_alive, "fallback killed untagged bystander");
                assert!(
                    suffix_alive,
                    "fallback killed bystander with substring/prefixed tag"
                );
                return;
            }

            if mode == "owner_sigkill" {
                let (mut child, _guard) = spawn_worker_with_registry(&mut cmd, Some(&reg)).unwrap();
                let _ = child.wait();
                std::thread::sleep(Duration::from_secs(30));
                return;
            }
            panic!("unknown mode: {mode:?}");
        }

        // Simulate a non-writable cgroup v2 directory (mode 0500).
        let ro_cgroup = TestDir::new("vh-ro-cgroup");
        fs::set_permissions(ro_cgroup.path(), fs::Permissions::from_mode(0o500)).unwrap();

        // Part 1: cancel + drop in a child process with CLIPNIC_TEST_CGROUP_ROOT pointing to ro_cgroup.
        let cancel_work = TestDir::new("vh-fb-cancel");
        let cancel_out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "proc::tests::non_cgroup_fallback_stops_setsid_escapee_and_spares_untagged",
                "--nocapture",
            ])
            .env(MODE_ENV, "cancel")
            .env(WORK_ENV, cancel_work.path())
            .env("CLIPNIC_TEST_CGROUP_ROOT", ro_cgroup.path())
            .output()
            .unwrap();
        assert!(
            cancel_out.status.success(),
            "fallback cancel path failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&cancel_out.stdout),
            String::from_utf8_lossy(&cancel_out.stderr),
        );

        // Part 2: owner SIGKILL under non-writable cgroup v2.
        let kill_work = TestDir::new("vh-fb-sigkill");
        let mut owner = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "proc::tests::non_cgroup_fallback_stops_setsid_escapee_and_spares_untagged",
            ])
            .env(MODE_ENV, "owner_sigkill")
            .env(WORK_ENV, kill_work.path())
            .env("CLIPNIC_TEST_CGROUP_ROOT", ro_cgroup.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let marker = kill_work.path().join("grand.pid");
        let reg = kill_work.path().join("reg");
        let deadline = Instant::now() + Duration::from_secs(5);
        let (grand_pid, tag) = loop {
            let pid_opt = fs::read_to_string(&marker)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            let rec_opt = read_worker_record_fields(&reg);
            if let (Some(pid), Some((cgroup, tag))) = (pid_opt, rec_opt) {
                assert!(
                    cgroup.is_empty(),
                    "expected non-cgroup fallback on owner_sigkill, got cgroup={cgroup}"
                );
                if !tag.is_empty() {
                    break (pid, tag);
                }
            }
            if Instant::now() >= deadline {
                let _ = owner.kill();
                let _ = owner.wait();
                panic!("owner_sigkill fixture never wrote grand.pid + record");
            }
            std::thread::sleep(Duration::from_millis(5));
        };

        let bystander_plain = KillOnDrop::new(
            Command::new("/bin/sleep")
                .arg("30")
                .env_remove("CLIPNIC_WORKER_TAG")
                .spawn()
                .unwrap(),
        );
        let bystander_suffix = KillOnDrop::new(
            Command::new("/bin/sleep")
                .arg("30")
                .env("CLIPNIC_WORKER_TAG", format!("{tag}extra"))
                .env("OTHER_CLIPNIC_WORKER_TAG", &tag)
                .spawn()
                .unwrap(),
        );

        let kill_at = Instant::now();
        owner.kill().unwrap();
        owner.wait().unwrap();

        while kill_at.elapsed() < Duration::from_secs(2) && pid_is_live(grand_pid) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let grand_alive = pid_is_live(grand_pid);
        if grand_alive {
            // SAFETY: clean up leaked test sleeper before failing assertion.
            let _ = unsafe { libc::kill(grand_pid as libc::pid_t, libc::SIGKILL) };
        }
        let plain_alive = pid_is_live(bystander_plain.id());
        let suffix_alive = pid_is_live(bystander_suffix.id());
        assert!(
            !grand_alive,
            "fallback guard failed to kill setsid escapee {grand_pid} on owner SIGKILL"
        );
        assert!(plain_alive, "fallback guard killed untagged bystander");
        assert!(
            suffix_alive,
            "fallback guard killed bystander with substring/prefixed tag"
        );
    }

    fn list_worker_cgroups(parent: &Path) -> Vec<String> {
        let Ok(entries) = fs::read_dir(parent) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_str()?.to_owned();
                name.starts_with("vh-w-").then_some(name)
            })
            .collect()
    }

    /// The process that waits to clean up the given worker cgroup, if it is running.
    fn guard_of(cgroup: &str) -> Option<u32> {
        fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
            let args = fs::read(entry.path().join("cmdline")).ok()?;
            let mut args = args.split(|b| *b == 0);
            (args.any(|a| a == b"vh-guard") && args.next() == Some(cgroup.as_bytes()))
                .then(|| entry.file_name().to_str()?.parse().ok())?
        })
    }

    struct RemoveCgroupOnDrop(PathBuf);
    impl Drop for RemoveCgroupOnDrop {
        fn drop(&mut self) {
            let _ = fs::write(self.0.join("cgroup.kill"), b"1");
            for _ in 0..80 {
                if fs::remove_dir(&self.0).is_ok() || !self.0.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn no_worker_cgroup_dirs_left_after_normal_exit_error_and_sigkill() {
        const MODE_ENV: &str = "CLIPNIC_TEST_CGROUP_CLEANUP_MODE";
        const WORK_ENV: &str = "CLIPNIC_TEST_CGROUP_CLEANUP_DIR";

        if let Some(mode) = std::env::var_os(MODE_ENV) {
            let work = PathBuf::from(std::env::var_os(WORK_ENV).expect("work dir"));
            if mode == "normal_and_error" {
                // 1. Normal exit (confirm a vh-w-* cgroup was created and then removed).
                let reg = work.join("reg-normal");
                fs::create_dir_all(&reg).unwrap();
                let mut ok_cmd = Command::new("/bin/true");
                let (mut child, guard) =
                    spawn_worker_with_registry(&mut ok_cmd, Some(&reg)).unwrap();
                let (cg, _) = read_worker_record_fields(&reg).expect("normal worker record");
                assert!(!cg.is_empty(), "expected cgroup mode for normal exit");
                assert!(
                    Path::new(&cg).is_dir(),
                    "expected vh-w-* cgroup dir to exist while guard is alive"
                );
                assert!(child.wait().unwrap().success());
                drop(guard);
                assert!(
                    !Path::new(&cg).exists(),
                    "vh-w-* cgroup dir remained after normal exit: {cg}"
                );
                assert!(read_worker_record_fields(&reg).is_none(), "record left after normal exit");

                // Cgroups of workers inside go too. One that cannot be removed keeps its record,
                // for the next start to find.
                for (inside, stays) in [("vh-w-a/vh-w-b/vh-w-c", false), ("busy", true)] {
                    fs::remove_dir_all(&reg).unwrap();
                    let (mut child, guard) =
                        spawn_worker_with_registry(&mut Command::new("/bin/true"), Some(&reg))
                            .unwrap();
                    let (cg, _) = read_worker_record_fields(&reg).expect("worker record");
                    let cg = Path::new(&cg);
                    fs::create_dir_all(cg.join(inside)).unwrap();
                    assert!(child.wait().unwrap().success());
                    drop(guard);
                    let left = (cg.is_dir(), read_worker_record_fields(&reg).is_some());
                    assert_eq!(left, (stays, stays), "{inside}: cgroup and record");
                    if stays {
                        fs::remove_dir(cg.join(inside)).unwrap();
                        fs::remove_dir(cg).unwrap();
                    }
                }

                // 2. Spawn errors: EACCES, ENOENT binary, ENOENT cwd.
                let non_exec = work.join("noexec.sh");
                fs::write(&non_exec, "#!/bin/sh\necho hi\n").unwrap();
                fs::set_permissions(&non_exec, fs::Permissions::from_mode(0o644)).unwrap();
                assert!(spawn_worker(&mut Command::new(&non_exec)).is_err());
                assert!(spawn_worker(&mut Command::new(work.join("missing-bin"))).is_err());
                let mut bad_cwd = Command::new("/bin/true");
                bad_cwd.current_dir(work.join("missing-cwd"));
                assert!(spawn_worker(&mut bad_cwd).is_err());
                return;
            }
            if mode == "owner_sigkill" {
                let reg = work.join("reg");
                fs::create_dir_all(&reg).unwrap();
                let mut cmd = Command::new("/bin/sleep");
                cmd.arg("30")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                let (mut child, _guard) = spawn_worker_with_registry(&mut cmd, Some(&reg)).unwrap();
                let _ = child.wait();
                std::thread::sleep(Duration::from_secs(30));
                return;
            }
            panic!("unknown mode: {mode:?}");
        }

        // Create a dedicated test sub-cgroup so parallel tests cannot interfere.
        let Some(base) = current_cgroup_dir() else {
            return;
        };
        let test_cg = base.join(format!("vh-test-{}", ulid::Ulid::new()));
        if fs::create_dir(&test_cg).is_err() {
            return;
        }
        let _cleanup = RemoveCgroupOnDrop(test_cg.clone());

        let work = TestDir::new("vh-cg-cleanup");

        // Run normal exit + error cases inside test_cg.
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "proc::tests::no_worker_cgroup_dirs_left_after_normal_exit_error_and_sigkill",
            ])
            .env(MODE_ENV, "normal_and_error")
            .env(WORK_ENV, work.path())
            .env("CLIPNIC_TEST_CGROUP_ROOT", &test_cg)
            .status()
            .unwrap();
        assert!(status.success(), "normal_and_error child failed");
        let after_normal_err = list_worker_cgroups(&test_cg);
        assert!(
            after_normal_err.is_empty(),
            "vh-w-* cgroups leaked after normal exit / error: {after_normal_err:?}"
        );

        // Owner SIGKILL, inside test_cg. "busy" stands for a cgroup that cannot be removed yet,
        // as when its processes are still going away on a busy machine. The others are what a
        // worker leaves that started workers of its own: the guard clears two levels of them.
        for (inside, guard_clears, sweep_clears) in [
            ("", true, true),
            ("vh-w-a/vh-w-b", true, true),
            ("vh-w-a/vh-w-b/vh-w-c", false, true),
            ("busy", false, false),
        ] {
            let reg = work.path().join("reg");
            let _ = fs::remove_dir_all(&reg);
            let mut owner = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "proc::tests::no_worker_cgroup_dirs_left_after_normal_exit_error_and_sigkill",
                ])
                .env(MODE_ENV, "owner_sigkill")
                .env(WORK_ENV, work.path())
                .env("CLIPNIC_TEST_CGROUP_ROOT", &test_cg)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            // The guard starts before the worker is let go, so a running worker has one.
            let worker_cg = loop {
                if let Some((cg, _)) = read_worker_record_fields(&reg)
                    && !cg.is_empty()
                    && guard_of(&cg).is_some()
                {
                    break PathBuf::from(cg);
                }
                assert!(
                    owner.try_wait().unwrap().is_none(),
                    "owner_sigkill ended before it recorded a worker cgroup"
                );
                std::thread::sleep(Duration::from_millis(5));
            };
            assert!(
                worker_cg.starts_with(&test_cg) && worker_cg.is_dir(),
                "expected worker cgroup inside test_cg, got {}",
                worker_cg.display()
            );
            fs::create_dir_all(worker_cg.join(inside)).unwrap();

            owner.kill().unwrap();
            owner.wait().unwrap();
            // The guard gives up by itself. The limit is only for one that never does.
            let limit = Instant::now() + Duration::from_secs(120);
            while let Some(guard) = guard_of(worker_cg.to_str().unwrap()) {
                if Instant::now() > limit {
                    let _ = Command::new("kill").args(["-9", &guard.to_string()]).status();
                    panic!("{inside}: the guard did not end");
                }
                std::thread::sleep(Duration::from_millis(10));
            }

            let left = || (worker_cg.is_dir(), read_worker_record_fields(&reg).is_some());
            assert_eq!(left(), (!guard_clears, !guard_clears), "{inside}: after the guard");
            assert_eq!(sweep_stale_workers(&reg), 0);
            assert_eq!(left(), (!sweep_clears, !sweep_clears), "{inside}: after the next start");
            if !sweep_clears {
                fs::remove_dir(worker_cg.join(inside)).unwrap();
                assert_eq!(sweep_stale_workers(&reg), 0);
                assert_eq!(left(), (false, false), "{inside}: after the start that finds it empty");
            }
            assert_eq!(list_worker_cgroups(&test_cg), Vec::<String>::new());
        }
    }
}
