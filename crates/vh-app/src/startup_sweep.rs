//! Only remove private staging names after acquiring the vault lock.
use std::fs;
use std::path::Path;
use std::time::Duration;

const GRACE: Duration = Duration::from_hours(7 * 24);

fn directory(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn stale(meta: &fs::Metadata) -> bool {
    meta.modified()
        .ok()
        .and_then(|time| time.elapsed().ok())
        .is_some_and(|age| age > GRACE)
}

fn stale_tree(path: &Path) -> bool {
    fs::read_dir(path).is_ok_and(|mut entries| {
        entries.all(|entry| {
            entry
                .and_then(|e| Ok((e.path(), e.metadata()?)))
                .is_ok_and(|(child, meta)| {
                    stale(&meta) && (meta.is_file() || (meta.is_dir() && stale_tree(&child)))
                })
        })
    })
}

pub(super) fn run(root: &Path) {
    let system = root.join("_system");
    if directory(&system) {
        let workers = system.join("workers");
        let _ = vh_core::proc::sweep_stale_workers(&workers);
        vh_core::proc::set_worker_registry_dir(workers);
    }
    let projects = root.join("Projects");
    let active = projects.join("Active");
    if !directory(&projects) || !directory(&active) {
        return;
    }
    let Ok(entries) = fs::read_dir(active) else {
        return;
    };
    for project in entries.flatten() {
        if !project.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        for folder in ["work", "deliverables", "inputs"] {
            let path = project.path().join(folder);
            if !directory(&path) {
                continue;
            }
            let Ok(items) = fs::read_dir(path) else {
                continue;
            };
            for item in items.flatten() {
                let name = item.file_name();
                let Some(name) = name.to_str() else { continue };
                let export = name.starts_with(".vh-export-");
                let part = name.starts_with(".vh-copy-") && name.strip_suffix(".part").is_some();
                if !export && !part {
                    continue;
                }
                let Ok(meta) = item.metadata() else { continue };
                if !stale(&meta) {
                    continue;
                }
                let result = if export && meta.is_dir() && stale_tree(&item.path()) {
                    fs::remove_dir_all(item.path())
                } else if part && meta.is_file() {
                    fs::remove_file(item.path())
                } else {
                    continue;
                };
                if let Err(error) = result {
                    vh_core::failure::record(root, "app", "cleanup", error.raw_os_error());
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_stale_private_stages_are_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("Projects/Active/test");
        let inputs = project.join("inputs");
        let stage = project.join("deliverables/.vh-export-old");
        let recent = project.join("deliverables/.vh-export-live");
        for dir in [&stage, &recent, &inputs] {
            fs::create_dir_all(dir).unwrap();
        }
        let old = std::time::SystemTime::now() - GRACE * 2;
        let age = |path: &Path| fs::File::open(path).unwrap().set_modified(old).unwrap();
        let part = inputs.join(".vh-copy-old.part");
        let user = inputs.join("source.part");
        let outside = tmp.path().join(".vh-copy-other.part");
        for file in [&part, &user, &outside, &stage.join("movie")] {
            fs::write(file, "data").unwrap();
            age(file);
        }
        std::os::unix::fs::symlink(tmp.path(), project.join("work")).unwrap();
        fs::write(recent.join("movie"), "live").unwrap();
        age(&recent);
        age(&stage);
        run(tmp.path());
        assert!(!stage.exists() && !part.exists());
        assert!(user.exists() && outside.exists() && recent.join("movie").exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn startup_sweep_kills_setsid_worker_left_after_crash() {
        use std::process::{Command, Stdio};
        use std::time::Instant;

        const OWNER_ENV: &str = "CLIPNIC_SWEEP_SETSID_OWNER";

        fn is_live(pid: u32) -> bool {
            let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return false;
            };
            let Some((_, rest)) = stat.rsplit_once(')') else {
                return false;
            };
            let state = rest.trim_start().as_bytes().first().copied();
            !matches!(state, Some(b'Z' | b'X' | b'x'))
        }

        fn pgrp_and_sid(pid: u32) -> Option<(i32, i32)> {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let (_, rest) = stat.rsplit_once(')')?;
            let mut fields = rest.split_whitespace();
            let _state = fields.next()?;
            let _ppid = fields.next()?;
            let pgrp: i32 = fields.next()?.parse().ok()?;
            let sid: i32 = fields.next()?.parse().ok()?;
            Some((pgrp, sid))
        }

        if let Some(root) = std::env::var_os(OWNER_ENV) {
            let root = Path::new(&root);
            let workers_dir = root.join("_system/workers");
            // Publish the grandchild PID from inside the new session so the group check cannot race setsid.
            let script = root.join("setsid_worker.sh");
            let grand_pid_file = root.join("grand.pid");
            let child_pid_file = root.join("child.pid");
            fs::write(
                &script,
                format!(
                    "#!/bin/sh\necho $$ > \"{}\"\n( /bin/setsid /bin/sh -c 'echo $$ > \"$1\"; exec /bin/sleep 30' sh \"{}\" </dev/null >/dev/null 2>&1 & )\n/bin/sleep 30\n",
                    child_pid_file.display(),
                    grand_pid_file.display()
                ),
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
            }
            let mut cmd = Command::new(&script);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let (mut child, _group) =
                vh_core::proc::spawn_worker_with_registry(&mut cmd, Some(&workers_dir))
                    .expect("spawn_worker_with_registry");
            let _ = child.wait();
            std::thread::sleep(Duration::from_secs(10));
            return;
        }

        let tmp = tempfile::tempdir().unwrap();
        let vault_root = tmp.path();
        fs::create_dir_all(vault_root.join("_system")).unwrap();

        let mut owner = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "startup_sweep::tests::startup_sweep_kills_setsid_worker_left_after_crash",
            ])
            .env(OWNER_ENV, vault_root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let owner_pid = owner.id();

        let deadline = Instant::now() + Duration::from_secs(5);
        let (child_pid, grand_pid): (u32, u32) = loop {
            let c = fs::read_to_string(vault_root.join("child.pid"))
                .ok()
                .and_then(|s| s.trim().parse().ok());
            let g = fs::read_to_string(vault_root.join("grand.pid"))
                .ok()
                .and_then(|s| s.trim().parse().ok());
            if let (Some(c), Some(g)) = (c, g) {
                break (c, g);
            }
            if Instant::now() >= deadline {
                let _ = owner.kill();
                let _ = owner.wait();
                panic!("sweep setsid fixture never wrote pids");
            }
            std::thread::sleep(Duration::from_millis(5));
        };

        let (child_pg, child_session) = pgrp_and_sid(child_pid).expect("child stat");
        let (grand_pg, grand_session) = pgrp_and_sid(grand_pid).expect("grand stat");
        assert_ne!(grand_pg, child_pg);
        assert_ne!(grand_session, child_session);

        // Simulate a hard crash where both the guard and owner die before the guard can act,
        // leaving the setsid grandchild alive with its persisted worker record.
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                    continue;
                };
                let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
                    continue;
                };
                let Some((_, rest)) = stat.rsplit_once(')') else {
                    continue;
                };
                let parent_pid: Option<u32> =
                    rest.split_whitespace().nth(1).and_then(|s| s.parse().ok());
                if parent_pid != Some(owner_pid) {
                    continue;
                }
                let Ok(cmdline) = fs::read(entry.path().join("cmdline")) else {
                    continue;
                };
                if cmdline.windows(8).any(|w| w == b"vh-guard") {
                    let _ = Command::new("/bin/kill")
                        .args(["-9", &pid.to_string()])
                        .status();
                }
            }
        }
        owner.kill().unwrap();
        owner.wait().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            is_live(grand_pid),
            "setsid grandchild should still be alive before startup_sweep runs"
        );

        // Plant a live-owner record (current process) to verify startup_sweep spares active owners.
        let live_record = vault_root.join("_system/workers/w-live-owner.worker");
        fs::write(
            &live_record,
            format!("owner_pid={}\nowner_starttime=1\n", std::process::id()),
        )
        .unwrap();

        let sweep_at = Instant::now();
        run(vault_root);

        while sweep_at.elapsed() < Duration::from_secs(1) && is_live(grand_pid) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let still_alive = is_live(grand_pid);
        if still_alive {
            let _ = Command::new("/bin/kill")
                .args(["-9", &grand_pid.to_string()])
                .status();
        }
        let _ = fs::remove_file(&live_record);
        assert!(
            !still_alive,
            "startup_sweep must find and kill setsid worker {grand_pid} left after a crash"
        );
        let remaining_dead_records = fs::read_dir(vault_root.join("_system/workers"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy() != "w-live-owner.worker")
            .count();
        assert_eq!(
            remaining_dead_records, 0,
            "stale worker record must be removed"
        );
    }
}
