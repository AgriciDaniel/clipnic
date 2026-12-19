//! Attack lane atk2: rename compatibility, fallback precedence, socket isolation,
//! legacy MCP IDs / skill:// links, hello-clipnic sample, clipnic+vh binaries,
//! and installer dry-run safety.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn clipnic_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_clipnic"))
}

fn vh_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_vh"))
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn atk2_rename_env_precedence_new_wins_over_old() {
    let tmp = tempfile::tempdir().unwrap();
    let new_vault = tmp.path().join("new-vault");
    let old_vault = tmp.path().join("old-vault");
    let new_home = tmp.path().join("new-home");
    let old_home = tmp.path().join("old-home");
    std::fs::create_dir_all(&new_vault).unwrap();
    std::fs::create_dir_all(&old_vault).unwrap();
    std::fs::create_dir_all(&new_home).unwrap();
    std::fs::create_dir_all(&old_home).unwrap();

    // Both new and old set -> new MUST win.
    let out = Command::new(clipnic_bin())
        .args(["install", "--target", "all", "--dry-run"])
        .env("HOME", tmp.path().join("unrelated-home"))
        .env("CLIPNIC_VAULT", &new_vault)
        .env("VIDEO_HUB_VAULT", &old_vault)
        .env("CLIPNIC_INSTALL_HOME", &new_home)
        .env("VH_INSTALL_HOME", &old_home)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "clipnic install --dry-run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["install_home"], serde_json::json!(new_home));
    let mcp_cmd = val["results"][0]["mcp_add_command"].as_str().unwrap();
    assert!(
        mcp_cmd.contains(new_vault.to_str().unwrap()),
        "new CLIPNIC_VAULT must win over VIDEO_HUB_VAULT: {mcp_cmd}"
    );
    assert!(
        !mcp_cmd.contains(old_vault.to_str().unwrap()),
        "old VIDEO_HUB_VAULT leaked when CLIPNIC_VAULT was set: {mcp_cmd}"
    );

    // Only old set -> old fallback works.
    let out_old = Command::new(clipnic_bin())
        .args(["install", "--target", "all", "--dry-run"])
        .env("HOME", tmp.path().join("unrelated-home"))
        .env_remove("CLIPNIC_VAULT")
        .env("VIDEO_HUB_VAULT", &old_vault)
        .env_remove("CLIPNIC_INSTALL_HOME")
        .env("VH_INSTALL_HOME", &old_home)
        .output()
        .unwrap();
    assert!(out_old.status.success());
    let val_old: Value = serde_json::from_slice(&out_old.stdout).unwrap();
    assert_eq!(val_old["install_home"], serde_json::json!(old_home));
    let mcp_cmd_old = val_old["results"][0]["mcp_add_command"].as_str().unwrap();
    assert!(
        mcp_cmd_old.contains(old_vault.to_str().unwrap()),
        "legacy VIDEO_HUB_VAULT should work when CLIPNIC_VAULT is absent: {mcp_cmd_old}"
    );
}

#[test]
fn atk2_rename_data_dir_old_only_vs_both_present() {
    let tmp = tempfile::tempdir().unwrap();
    let share = tmp.path().join(".local/share");
    let old_dir = share.join("video-hub-pro");
    let new_dir = share.join("clipnic");

    // Neither exists -> defaults to new path.
    assert_eq!(vh_core::compat::root(&share), new_dir);

    // Old present, new absent -> prefers old.
    std::fs::create_dir_all(&old_dir).unwrap();
    assert_eq!(vh_core::compat::root(&share), old_dir);

    // Both present -> new wins.
    std::fs::create_dir_all(&new_dir).unwrap();
    assert_eq!(vh_core::compat::root(&share), new_dir);
}

#[cfg(unix)]
#[test]
fn atk2_rename_old_socket_from_another_vault_is_ignored() {
    use std::os::unix::net::UnixListener;

    let tmp = tempfile::tempdir().unwrap();
    let run_dir = tmp.path().join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    let vault_a = tmp.path().join("vault-a");
    let vault_b = tmp.path().join("vault-b");
    std::fs::create_dir_all(&vault_a).unwrap();
    std::fs::create_dir_all(&vault_b).unwrap();

    let old_sock_a_name = vh_core::ipc::vault_socket_name(&vault_a).replacen("clipnic-", "vh-", 1);
    let old_sock_a = run_dir.join(&old_sock_a_name);
    let legacy_static = run_dir.join("video-hub-pro.sock");
    let _listener_a = UnixListener::bind(&old_sock_a).unwrap();
    let _listener_legacy = UnixListener::bind(&legacy_static).unwrap();

    // Verify via subprocess with isolated XDG_RUNTIME_DIR and no CLIPNIC_SOCK.
    // Wait: we can also test directly via compat + ipc using a temp env lock.
    // Use a child process test or direct socket_path_for_vault check:
    let prev_run = std::env::var_os("XDG_RUNTIME_DIR");
    let prev_sock = std::env::var_os("CLIPNIC_SOCK");
    let prev_old_sock = std::env::var_os("VIDEO_HUB_SOCK");
    // SAFETY: integration test runs in its own binary; restore immediately.
    unsafe {
        std::env::set_var("XDG_RUNTIME_DIR", &run_dir);
        std::env::remove_var("CLIPNIC_SOCK");
        std::env::remove_var("VIDEO_HUB_SOCK");
    }
    let resolved_a = vh_core::ipc::socket_path_for_vault(&vault_a);
    let resolved_b = vh_core::ipc::socket_path_for_vault(&vault_b);
    // SAFETY: restore original env.
    unsafe {
        match prev_run {
            Some(v) => std::env::set_var("XDG_RUNTIME_DIR", v),
            None => std::env::remove_var("XDG_RUNTIME_DIR"),
        }
        match prev_sock {
            Some(v) => std::env::set_var("CLIPNIC_SOCK", v),
            None => std::env::remove_var("CLIPNIC_SOCK"),
        }
        match prev_old_sock {
            Some(v) => std::env::set_var("VIDEO_HUB_SOCK", v),
            None => std::env::remove_var("VIDEO_HUB_SOCK"),
        }
    }

    assert_eq!(
        resolved_a, old_sock_a,
        "same vault should still discover its own legacy vh-<hash>.sock when clipnic sock is absent"
    );
    assert_ne!(
        resolved_b, old_sock_a,
        "vault B must NEVER attach to vault A's old socket"
    );
    assert_ne!(
        resolved_b, legacy_static,
        "vault B must ignore legacy static video-hub-pro.sock"
    );
    assert_eq!(
        resolved_b,
        run_dir.join(vh_core::ipc::vault_socket_name(&vault_b)),
        "vault B must compute its own clipnic-<hash>.sock"
    );
}

#[test]
fn atk2_rename_old_mcp_ids_and_skill_links() {
    for id in ["clipnic", "video-hub-pro", "video_hub_pro", "VIDEO-HUB-PRO"] {
        assert!(
            vh_core::compat::server_id(id),
            "server_id should recognize {id}"
        );
    }
    assert_eq!(vh_core::compat::skill_slug("video-hub-pro"), "clipnic");
    assert_eq!(
        vh_core::compat::skill_uri("skill://video-hub-pro/SKILL.md"),
        "skill://clipnic/SKILL.md"
    );
    assert_eq!(
        vh_core::compat::skill_uri("skill://video-hub-pro/skills/video-hub-pro"),
        "skill://clipnic/skills/clipnic"
    );
    assert_eq!(
        vh_core::compat::skill_uri("skill://video-hub-pro/skill/video-hub-pro"),
        "skill://clipnic/skill/clipnic"
    );
    assert_eq!(
        vh_core::compat::skill_uri("workflow://video-hub-pro/pro-blog"),
        "workflow://clipnic/pro-blog"
    );

    // Attack: nested SKILL.md path under legacy skills/video-hub-pro/ and underscore server ID.
    assert_eq!(
        vh_core::compat::skill_uri("skill://video-hub-pro/skills/video-hub-pro/SKILL.md"),
        "skill://clipnic/skills/clipnic/SKILL.md",
        "legacy skill URI with /SKILL.md suffix should normalize root skill segment too"
    );
    assert_eq!(
        vh_core::compat::skill_uri("skill://video_hub_pro/SKILL.md"),
        "skill://clipnic/SKILL.md",
        "legacy underscore server ID skill://video_hub_pro/ should also normalize"
    );
}

#[test]
fn atk2_rename_hello_clipnic_sample_and_both_binaries_work() {
    let vault = repo_root().join("studio-vault");
    let sample_dir = vault.join("Projects/Active/hello-clipnic");
    assert!(
        sample_dir.join("clipnic-project.json").is_file(),
        "hello-clipnic sample must have clipnic-project.json"
    );
    assert!(
        sample_dir.join("PROJECT.md").is_file(),
        "hello-clipnic sample must have PROJECT.md"
    );
    let raw = std::fs::read_to_string(sample_dir.join("clipnic-project.json")).unwrap();
    let meta: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(meta["slug"], "hello-clipnic");
    assert_eq!(meta["title"], "Hello, Clipnic");

    // Both `clipnic` and `vh` binaries must work and report the current Clipnic version.
    let version = env!("CARGO_PKG_VERSION");
    let tmp = tempfile::tempdir().unwrap();
    let scratch_vault = tmp.path().join("vault");
    std::fs::create_dir_all(&scratch_vault).unwrap();

    for (name, bin) in [("clipnic", clipnic_bin()), ("vh", vh_bin())] {
        let ver = Command::new(&bin).arg("--version").output().unwrap();
        assert!(ver.status.success(), "{name} --version failed");
        let stdout = String::from_utf8_lossy(&ver.stdout);
        assert!(
            stdout.contains(version),
            "{name} --version should print {version}, got: {stdout}"
        );

        let list = Command::new(&bin)
            .arg("--vault")
            .arg(&scratch_vault)
            .args(["project", "list"])
            .env_remove("CLIPNIC_SOCK")
            .env_remove("VIDEO_HUB_SOCK")
            .output()
            .unwrap();
        assert!(
            list.status.success(),
            "{name} project list failed: {}",
            String::from_utf8_lossy(&list.stderr)
        );
    }
}

#[test]
fn atk2_rename_installer_dry_run_in_fake_home_touches_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake_home = tmp.path().join("fake-home");
    let vault = tmp.path().join("vault");
    std::fs::create_dir_all(&fake_home).unwrap();
    std::fs::create_dir_all(&vault).unwrap();

    // Run with ONLY HOME=fake_home (no CLIPNIC_INSTALL_HOME) and verify zero writes.
    let out = Command::new(clipnic_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["install", "--target", "all", "--dry-run", "--print-snippet"])
        .env("HOME", &fake_home)
        .env_remove("CLIPNIC_INSTALL_HOME")
        .env_remove("VH_INSTALL_HOME")
        .env_remove("CLIPNIC_SOCK")
        .env_remove("VIDEO_HUB_SOCK")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "dry-run failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["ok"], true);
    assert_eq!(val["dry_run"], true);
    assert_eq!(val["install_home"], serde_json::json!(fake_home));
    assert_eq!(val["client_configs_mutated"], false);

    let entries: Vec<_> = std::fs::read_dir(&fake_home)
        .unwrap()
        .flatten()
        .collect();
    assert!(
        entries.is_empty(),
        "installer --dry-run must create zero files/dirs in fake HOME, found: {entries:?}"
    );
}
