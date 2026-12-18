use std::fs;
use std::io;
use std::process::Command;

use super::{FAIL_SYNC, write_atomic, write_atomic_checked};

#[test]
fn gap_attack_dir_sync_warning_lost_from_configured_vault_log() {
    const CHILD: &str = "CLIPNIC_GAP_DIR_SYNC_VAULT_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "fs::gap_attack_dir_sync::gap_attack_dir_sync_warning_lost_from_configured_vault_log",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let root = std::env::temp_dir().join(format!("vh-gap-sync-{}", ulid::Ulid::new()));
    let vault = root.join("vault");
    let project_dir = vault.join("projects/demo");
    fs::create_dir_all(&project_dir).unwrap();

    // Configure vault failure logging exactly as vh-app and vh-mcp do on startup.
    crate::failure::log_atomic_saves_to(&vault, "app");

    FAIL_SYNC.set(true);
    write_atomic(&project_dir.join("timeline.json"), b"{}").unwrap();
    assert_eq!(fs::read(project_dir.join("timeline.json")).unwrap(), b"{}");

    let vault_log = vault.join("_system/logs/failures.jsonl");
    let rogue_dir = project_dir.join("_system");
    let has_vault_warning = fs::read_to_string(&vault_log)
        .is_ok_and(|s| s.contains("directory_sync_warning"));
    let rogue_created = rogue_dir.exists();
    let _ = fs::remove_dir_all(&root);

    assert!(
        has_vault_warning,
        "directory_sync_warning was missing from configured vault log {} (rogue project _system created: {rogue_created})",
        vault_log.display()
    );
    assert!(
        !rogue_created,
        "directory_sync_warning polluted project directory with rogue _system/logs"
    );
}

#[test]
fn gap_attack_dir_sync_warning_lost_when_parent_blocks_system_dir() {
    const CHILD: &str = "CLIPNIC_GAP_DIR_SYNC_BLOCKED_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "fs::gap_attack_dir_sync::gap_attack_dir_sync_warning_lost_when_parent_blocks_system_dir",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let root = std::env::temp_dir().join(format!("vh-gap-sync-blk-{}", ulid::Ulid::new()));
    let vault = root.join("vault");
    let target_dir = root.join("external");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&target_dir).unwrap();
    // A regular file named `_system` prevents creating `_system/logs` in target_dir.
    fs::write(target_dir.join("_system"), b"occupied").unwrap();

    crate::failure::log_atomic_saves_to(&vault, "app");

    FAIL_SYNC.set(true);
    write_atomic(&target_dir.join("save.json"), b"ok").unwrap();

    let vault_log = vault.join("_system/logs/failures.jsonl");
    let recorded = fs::read_to_string(&vault_log)
        .is_ok_and(|s| s.contains("directory_sync_warning"));
    let _ = fs::remove_dir_all(&root);

    assert!(
        recorded,
        "directory_sync_warning was completely lost when target_dir/_system was blocked, even though configured vault log was writable"
    );
}

#[test]
fn gap_attack_pre_rename_failures_never_report_success() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("vh-gap-pre-{}", ulid::Ulid::new()));
    fs::create_dir(&dir)?;

    // 1. Validation check failure before rename must still return Err even with FAIL_SYNC armed.
    let target = dir.join("checked");
    FAIL_SYNC.set(true);
    let err: io::Result<()> = write_atomic_checked(&target, b"data", |_| {
        Err(io::Error::new(io::ErrorKind::InvalidData, "rejected"))
    });
    assert_eq!(err.unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert!(!target.exists());
    // Clear FAIL_SYNC if not consumed.
    FAIL_SYNC.set(false);

    // 2. Rename failure (target is a directory) must return Err and leave no temp file.
    let existing_dir = dir.join("subdir");
    fs::create_dir(&existing_dir)?;
    FAIL_SYNC.set(true);
    assert!(write_atomic(&existing_dir, b"cannot-overwrite-dir").is_err());
    FAIL_SYNC.set(false);

    // 3. Pinned private write rename failure must return Err and leave no temp file.
    #[cfg(unix)]
    {
        use super::write_private_atomic_at;
        use std::fs::File;
        use std::path::Path;

        let pinned = File::open(&dir)?;
        FAIL_SYNC.set(true);
        assert!(write_private_atomic_at(&pinned, Path::new("subdir"), b"bad").is_err());
        FAIL_SYNC.set(false);
    }

    let entries: Vec<_> = fs::read_dir(&dir)?
        .map(|e| e.unwrap().file_name())
        .collect();
    fs::remove_dir_all(&dir)?;
    assert_eq!(entries.len(), 1, "temp files leaked: {entries:?}");
    Ok(())
}
