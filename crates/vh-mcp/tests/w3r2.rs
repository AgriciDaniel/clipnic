use serde_json::json;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{fs, path::PathBuf};
use vh_core::ProjectSlug;
use vh_mcp::mcp2::{McpServerState, tools::call_tool};
use vh_vault::StudioVault;

#[test]
#[cfg(unix)]
fn attack_mcp_anti_slideshow_missing_ffprobe_names_program() {
    let dir = tempfile::tempdir().unwrap();
    let child_env = vh_core::compat::env_key("CLIPNIC_ATTACK_MCP_AS");
    if std::env::var_os(child_env).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "attack_mcp_anti_slideshow_missing_ffprobe_names_program",
            ])
            .env(child_env, dir.path())
            .env("HOME", dir.path())
            .env("PATH", dir.path())
            .status()
            .unwrap();
        assert!(status.success(), "anti_slideshow child failed");
        return;
    }
    let root = PathBuf::from(std::env::var_os(child_env).unwrap());
    let vault = StudioVault::new(root);
    let slug = ProjectSlug::parse("demo").unwrap();
    let proj = vault.scaffold_project_dirs(&slug).unwrap();
    fs::write(proj.join("clip.mp4"), b"fixture").unwrap();
    let state = McpServerState::new_for_vault(vault);

    let anti = call_tool(
        "studio_quality_gate",
        &json!({"action": "anti_slideshow", "project_slug": "demo", "rel_path": "clip.mp4"}),
        &state,
    )
    .unwrap();
    assert_eq!(anti["isError"], true, "{anti}");
    let txt = anti["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        txt.contains("ffprobe"),
        "studio_quality_gate.anti_slideshow hid missing binary behind: {txt}"
    );

    let probe = PathBuf::from(std::env::var_os(child_env).unwrap()).join("ffprobe");
    fs::write(
        &probe,
        r#"#!/bin/sh
echo '{"format":{"duration":"5"}}'
"#,
    )
    .unwrap();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
    let result = call_tool(
        "studio_quality_gate",
        &json!({"action": "anti_slideshow", "project_slug": "demo", "rel_path": "clip.mp4"}),
        &state,
    )
    .unwrap();
    assert_eq!(result["isError"], true);
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("ffmpeg"),
        "{result}"
    );
}

#[test]
fn packaging_set_reports_atomic_save_failure() {
    let dir = tempfile::tempdir().unwrap();
    let vault = StudioVault::new(dir.path().to_owned());
    let slug = ProjectSlug::parse("demo").unwrap();
    let proj = vault.scaffold_project_dirs(&slug).unwrap();
    fs::create_dir(proj.join("PACKAGING.md")).unwrap();
    let state = McpServerState::new_for_vault(vault);
    vh_core::failure::log_atomic_saves_to(dir.path(), "mcp");
    let result = call_tool(
        "studio_project",
        &json!({"action":"packaging_set","project_slug":"demo","content":"titles"}),
        &state,
    )
    .unwrap();
    assert_eq!(result["isError"], true);
    let log = fs::read_to_string(dir.path().join("_system/logs/failures.jsonl")).unwrap();
    assert!(log.contains("save"));
}
