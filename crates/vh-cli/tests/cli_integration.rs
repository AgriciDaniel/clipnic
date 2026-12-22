use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

fn vh_bin() -> &'static str {
    env!("CARGO_BIN_EXE_clipnic")
}

fn run_vh(vault: &Path, sock_path: &Path, args: &[&str]) -> Output {
    Command::new(vh_bin())
        .arg("--vault")
        .arg(vault)
        .args(args)
        .env("CLIPNIC_SOCK", sock_path)
        // The gates behind the model check are tested as if the model still ran.
        .env("CLIPNIC_TEST_VEO_IN_SERVICE", "1")
        .output()
        .expect("failed to execute clipnic binary")
}

fn run_vh_json(vault: &Path, sock_path: &Path, args: &[&str]) -> Value {
    let out = run_vh(vault, sock_path, args);
    assert!(
        out.status.success(),
        "clipnic {:?} failed (code {:?}):\nstdout: {}\nstderr: {}",
        args,
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON from clipnic {:?}: {e}\nstdout: {}",
            args,
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn seed_mini_vault(vault: &Path) {
    std::fs::create_dir_all(vault.join("Skills/demo-polish")).unwrap();
    std::fs::create_dir_all(vault.join("Workflows")).unwrap();
    std::fs::create_dir_all(vault.join("AI Team/Agents/nova")).unwrap();
    std::fs::create_dir_all(vault.join("wiki")).unwrap();
    std::fs::create_dir_all(vault.join("references")).unwrap();
    std::fs::create_dir_all(vault.join("Audio Library/SFX")).unwrap();

    std::fs::write(
        vault.join("SKILL.md"),
        "---\nname: clipnic\ndescription: Clipnic root skill\n---\n# Clipnic\n",
    )
    .unwrap();
    std::fs::write(vault.join("CLAUDE.md"), "# Claude Instructions\n").unwrap();
    std::fs::write(vault.join("CODEX.md"), "# Codex Instructions\n").unwrap();
    std::fs::write(vault.join("AGENTS.md"), "# Agents Instructions\n").unwrap();
    std::fs::write(vault.join("GEMINI.md"), "# Gemini Instructions\n").unwrap();
    std::fs::write(
        vault.join("Skills/demo-polish/SKILL.md"),
        "---\nname: demo-polish\ndescription: Polish talking-head audio and captions.\ncategory: audio\n---\n# Demo Polish\n\nSee [[overview]].\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("Workflows/ship-video.md"),
        "---\nid: ship-video\ntitle: Ship Video\ndescription: End to end video shipping workflow.\n---\n# Ship Video\n\nLinks to [[overview]].\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("AI Team/Agents/nova/AGENT.md"),
        "---\nid: nova\nname: Nova\nrole: Studio Secretary\narea: Orchestration\nskills:\n  - Skills/demo-polish/SKILL.md\nbrains:\n  - wiki/overview.md\n---\n# Nova\n\nCoordinates studio workflows.\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("AI Team/Agents/nova/SOUL.md"),
        "Calm, precise, evidence-first.\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("wiki/overview.md"),
        "---\ntitle: Overview\ntype: wiki\nstatus: active\n---\n# Overview\n\nCore hub note linking to [[audio-guide]].\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("wiki/audio-guide.md"),
        "---\ntitle: Audio Guide\ntype: wiki\nstatus: active\n---\n# Audio Guide\n\nTarget loudness is -14 LUFS. Linked from [[overview]].\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("references/claim-ledger.md"),
        "# Claim Ledger\n\n| # | RQ | Claim | Confidence | Verdict | Second Source |\n| --- | --- | --- | --- | --- | --- |\n| C-01 | RQ1 | Broadcast loudness targets -14 LUFS | HIGH | VERIFIED | EBU R128 |\n",
    )
    .unwrap();
    std::fs::write(
        vault.join("references/source-ledger.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "sources": [
                {
                    "id": "S-01",
                    "title": "EBU R128 Loudness Spec",
                    "url": "https://tech.ebu.ch/loudness",
                    "tier": "official"
                }
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(vault.join("Audio Library/SFX/whoosh.wav"), b"RIFF0000WAVE").unwrap();
}

#[test]
fn install_uninstall_connect_contract_a36c() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let fake_home = tmp.path().join("home");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);
    std::fs::create_dir_all(&fake_home).unwrap();

    // Check mode BEFORE install must emit "ok": false and exit non-zero (code 1).
    let pre_check = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["install", "--target", "all", "--check"])
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("CLIPNIC_SOCK", &sock)
        .output()
        .unwrap();
    assert_eq!(
        pre_check.status.code(),
        Some(1),
        "install --check before install must exit 1: {}",
        String::from_utf8_lossy(&pre_check.stdout)
    );
    let pre_check_val: Value = serde_json::from_slice(&pre_check.stdout).unwrap();
    assert_eq!(pre_check_val["ok"], false);

    for bin in [env!("CARGO_BIN_EXE_vh"), vh_bin()] {
        let version = Command::new(bin).arg("--version").output().unwrap();
        assert!(version.status.success());
        assert!(String::from_utf8_lossy(&version.stdout).contains(env!("CARGO_PKG_VERSION")));
    }
    for current in [false, true] {
        let mut command = Command::new(vh_bin());
        command
            .args(["install", "--dry-run"])
            .env("HOME", tmp.path().join("other-home"))
            .env_remove("CLIPNIC_INSTALL_HOME")
            .env_remove("CLIPNIC_VAULT")
            .env("VIDEO_HUB_VAULT", &vault)
            .env("VH_INSTALL_HOME", &fake_home);
        if current {
            command
                .env("CLIPNIC_INSTALL_HOME", &fake_home)
                .env("VH_INSTALL_HOME", tmp.path())
                .env("CLIPNIC_VAULT", &vault)
                .env("VIDEO_HUB_VAULT", tmp.path().join("missing"));
        }
        let output = command.output().unwrap();
        assert!(output.status.success());
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["install_home"], serde_json::json!(fake_home));
        assert_eq!(
            result["results"][0]["destination"],
            serde_json::json!(fake_home.join(".claude/skills/clipnic"))
        );
    }
    // Dry-run must not create any destination dirs.
    let dry_out = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["install", "--target", "all", "--dry-run", "--print-snippet"])
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("CLIPNIC_SOCK", &sock)
        .output()
        .unwrap();
    assert!(dry_out.status.success());
    let dry_val: Value = serde_json::from_slice(&dry_out.stdout).unwrap();
    assert_eq!(dry_val["ok"], true);
    assert_eq!(dry_val["dry_run"], true);
    assert!(!fake_home.join(".claude/skills/clipnic").exists());

    // Live install across claude, codex, agy.
    let inst_out = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["install", "--target", "all", "--print-snippet"])
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("CLIPNIC_SOCK", &sock)
        .output()
        .unwrap();
    assert!(
        inst_out.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&inst_out.stdout)
    );
    let inst_val: Value = serde_json::from_slice(&inst_out.stdout).unwrap();
    assert_eq!(inst_val["ok"], true);
    assert_eq!(inst_val["client_configs_mutated"], false);

    let claude_dir = fake_home.join(".claude/skills/clipnic");
    let codex_dir = fake_home.join(".agents/skills/clipnic");
    let agy_dir = fake_home.join(".gemini/config/skills/clipnic");
    assert!(
        !fake_home.join(".gemini/skills/clipnic").exists(),
        "Agy must install to .gemini/config/skills/clipnic, not .gemini/skills/clipnic"
    );
    for d in [&claude_dir, &codex_dir, &agy_dir] {
        assert!(d.is_dir(), "expected installed dir {}", d.display());
        assert!(d.join("SKILL.md").is_file());
        assert!(d.join("Skills/demo-polish/SKILL.md").is_file());
        assert!(d.join("Workflows/ship-video.md").is_file());
        assert!(d.join("AI Team/Agents/nova/AGENT.md").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(d).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "group/other permissions must be 0");
        }
    }

    // Re-install must create backups strictly OUTSIDE skills trees under
    // <home>/.local/share/clipnic/backups/ and leave ZERO .bak inside skills dirs.
    let reinst_out = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["install", "--target", "all"])
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("CLIPNIC_SOCK", &sock)
        .output()
        .unwrap();
    assert!(reinst_out.status.success());
    let reinst_val: Value = serde_json::from_slice(&reinst_out.stdout).unwrap();
    let results = reinst_val["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    for item in results {
        let bak = item["backup_path"]
            .as_str()
            .expect("re-install must report backup_path");
        assert!(
            bak.contains(".local/share/clipnic/backups/"),
            "backup must live outside skills trees: {bak}"
        );
        assert!(Path::new(bak).is_dir());
    }

    for skills_parent in [
        fake_home.join(".claude/skills"),
        fake_home.join(".agents/skills"),
        fake_home.join(".gemini/config/skills"),
    ] {
        for entry in std::fs::read_dir(&skills_parent).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(
                !name.contains(".bak"),
                "found forbidden .bak inside skills tree: {}",
                entry.path().display()
            );
        }
    }

    // Verify client MCP config files were NEVER created or mutated.
    assert!(!fake_home.join(".claude.json").exists());
    assert!(!fake_home.join(".codex/config.toml").exists());
    assert!(!fake_home.join(".gemini/config/mcp_config.json").exists());

    // Verify connect emits POSIX-single-quoted mcp add commands for Claude/Codex
    // and valid ~/.gemini/config/mcp_config.json guidance + JSON snippet for Agy (never `agy mcp add`).
    let conn_out = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["connect", "--target", "all", "--print-snippet"])
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("CLIPNIC_SOCK", &sock)
        .output()
        .unwrap();
    assert!(conn_out.status.success());
    let conn_val: Value = serde_json::from_slice(&conn_out.stdout).unwrap();
    let conns = conn_val["connections"].as_array().unwrap();
    let cmds: Vec<&str> = conns
        .iter()
        .map(|c| c["mcp_add_command"].as_str().unwrap())
        .collect();
    assert!(
        cmds.iter()
            .any(|c| c.starts_with("codex mcp add ")
                && c.contains("'CLIPNIC_CALLER_PROVIDER=codex'"))
    );
    assert!(
        cmds.iter().all(|c| !c.contains("agy mcp add")),
        "connect must never emit nonexistent `agy mcp add`: {cmds:?}"
    );
    let agy_conn = conns
        .iter()
        .find(|c| c["target"] == "agy")
        .expect("agy connection entry");
    assert!(
        agy_conn["mcp_add_command"]
            .as_str()
            .unwrap()
            .contains("~/.gemini/config/mcp_config.json")
    );
    let agy_snippet: Value =
        serde_json::from_str(agy_conn["snippet"].as_str().expect("agy snippet"))
            .expect("agy snippet must be valid JSON");
    assert_eq!(
        agy_snippet["mcpServers"]["clipnic"]["env"]["CLIPNIC_CALLER_PROVIDER"],
        "agy"
    );

    // Even without --print-snippet, `connect --target agy` includes the valid JSON snippet and zero `agy mcp add`.
    let agy_only_out = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["connect", "--target", "agy"])
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("CLIPNIC_SOCK", &sock)
        .output()
        .unwrap();
    assert!(agy_only_out.status.success());
    let agy_only_val: Value = serde_json::from_slice(&agy_only_out.stdout).unwrap();
    let agy_only = &agy_only_val["connections"][0];
    assert!(!agy_only["mcp_add_command"].as_str().unwrap().contains("agy mcp add"));
    let agy_only_snip: Value =
        serde_json::from_str(agy_only["snippet"].as_str().expect("agy default snippet"))
            .expect("agy default snippet must be valid JSON");
    assert_eq!(
        agy_only_snip["mcpServers"]["clipnic"]["env"]["CLIPNIC_CALLER_PROVIDER"],
        "agy"
    );

    // Check mode reports all 3 installed cleanly.
    let check_out = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["install", "--target", "all", "--check"])
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("CLIPNIC_SOCK", &sock)
        .output()
        .unwrap();
    assert!(check_out.status.success());
    let check_val: Value = serde_json::from_slice(&check_out.stdout).unwrap();
    assert_eq!(check_val["ok"], true);

    // Uninstall cleanly removes all 3 skill surfaces.
    let uninst_out = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args(["uninstall", "--target", "all"])
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("CLIPNIC_SOCK", &sock)
        .output()
        .unwrap();
    assert!(uninst_out.status.success());
    assert!(!claude_dir.exists());
    assert!(!codex_dir.exists());
    assert!(!agy_dir.exists());
    assert!(!fake_home.join(".claude.json").exists());
    assert!(!fake_home.join(".codex/config.toml").exists());
    assert!(!fake_home.join(".gemini/config/mcp_config.json").exists());
}

#[test]
fn audit_mcp_passes_clean_v2_and_fails_legacy_v1_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    std::fs::create_dir_all(&vault).unwrap();

    // Clean MCP 2.0 server file
    let clean_path = tmp.path().join("clean_mcp2.ts");
    std::fs::write(
        &clean_path,
        r"
// Clean stateless 2026-07-28 server (comment mentioning Mcp-Session-Id is ignored)
export function route(method: string) {
  if (method === 'server/discover') {
    return { protocolVersion: '2026-07-28' };
  }
  if (method === 'tools/list') {
    return { tools: [] };
  }
}
",
    )
    .unwrap();

    let clean_out = run_vh(
        &vault,
        &sock,
        &[
            "audit-mcp",
            "--target",
            clean_path.to_str().unwrap(),
            "--json",
            "--fail-on-high",
        ],
    );
    assert_eq!(
        clean_out.status.code(),
        Some(0),
        "clean MCP 2.0 fixture should pass: {}",
        String::from_utf8_lossy(&clean_out.stdout)
    );
    let clean_val: Value = serde_json::from_slice(&clean_out.stdout).unwrap();
    assert_eq!(clean_val["summary"]["passed"], true);
    assert_eq!(clean_val["total_findings"], 0);

    // Legacy v1 fixture with MCP2-STATELESS-001, MCP2-DEPRECATION-004, MCP2-SEC-009, MCP2-STATELESS-018
    let legacy_path = tmp.path().join("legacy_v1.ts");
    std::fs::write(
        &legacy_path,
        r"
export function legacy(req: any) {
  const sid = req.headers['Mcp-Session-Id'];
  const sample = 'sampling/createMessage';
  const form = { requestedSchema: { type: 'object', properties: { api_key: { type: 'string' } } } };
  if (req.method === 'tools/call') {
    return { sid, sample, form };
  }
}
",
    )
    .unwrap();

    let dirty_out = run_vh(
        &vault,
        &sock,
        &[
            "audit-mcp",
            "--target",
            legacy_path.to_str().unwrap(),
            "--json",
            "--fail-on-high",
        ],
    );
    assert_eq!(
        dirty_out.status.code(),
        Some(1),
        "legacy fixture must exit 1 with --fail-on-high: {}",
        String::from_utf8_lossy(&dirty_out.stdout)
    );
    let dirty_val: Value = serde_json::from_slice(&dirty_out.stdout).unwrap();
    assert_eq!(dirty_val["summary"]["passed"], false);
    let matched: BTreeSet<String> = dirty_val["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["rule_id"].as_str().unwrap().to_owned())
        .collect();
    for expected in [
        "MCP2-STATELESS-001",
        "MCP2-DEPRECATION-004",
        "MCP2-SEC-009",
        "MCP2-STATELESS-018",
    ] {
        assert!(
            matched.contains(expected),
            "expected {expected} in {matched:?}"
        );
    }

    // Missing target exits with code 2
    let missing = tmp.path().join("does-not-exist.ts");
    let miss_out = run_vh(
        &vault,
        &sock,
        &["audit-mcp", "--target", missing.to_str().unwrap(), "--json"],
    );
    assert_eq!(miss_out.status.code(), Some(2));
}

#[test]
fn end_to_end_projects_packaging_files_rights_brain_skills_workflows_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    // Project new / list / show
    let created = run_vh_json(
        &vault,
        &sock,
        &[
            "project",
            "new",
            "--slug",
            "demo-launch",
            "--title",
            "Demo Launch",
            "--kind",
            "hybrid",
        ],
    );
    assert_eq!(created["ok"], true);

    let listed = run_vh_json(&vault, &sock, &["project", "list"]);
    assert_eq!(listed["count"], 1);

    let shown = run_vh_json(&vault, &sock, &["project", "show", "--slug", "demo-launch"]);
    assert_eq!(shown["project"]["title"], "Demo Launch");

    // Plan upsert / list
    let scenes = serde_json::json!([
        {
            "scene_id": "sc-1",
            "project_slug": "demo-launch",
            "title": "Hook",
            "summary": "Cold open hook",
            "acceptance_criteria": ["Clear claim"],
            "start_ms": 0,
            "duration_ms": 5000,
            "status": "planned"
        }
    ]);
    let up = run_vh_json(
        &vault,
        &sock,
        &[
            "plan",
            "upsert",
            "--slug",
            "demo-launch",
            "--scenes-json",
            &scenes.to_string(),
        ],
    );
    assert_eq!(up["scene_count"], 1);
    let plan_list = run_vh_json(&vault, &sock, &["plan", "list", "--slug", "demo-launch"]);
    assert_eq!(plan_list["count"], 1);

    // Packaging set / show / titles / chapters / export / thumb-check
    let pkg_md = "# Packaging\n\n## Titles\n\n- Build with Clipnic\n\n## Chapters\n\n00:00 Intro\n00:20 Architecture\n01:05 Live Demo\n";
    let set_pkg = run_vh_json(
        &vault,
        &sock,
        &["packaging", "set", "--slug", "demo-launch", "--content", pkg_md],
    );
    assert_eq!(set_pkg["ok"], true);

    let show_pkg = run_vh_json(&vault, &sock, &["packaging", "show", "--slug", "demo-launch"]);
    assert_eq!(show_pkg["exists"], true);

    let titles = run_vh_json(
        &vault,
        &sock,
        &[
            "packaging",
            "titles",
            "--slug",
            "demo-launch",
            "--add",
            "Native Rust Video Editor",
        ],
    );
    assert_eq!(titles["count"], 2);

    let chapters = run_vh_json(
        &vault,
        &sock,
        &["packaging", "chapters", "--slug", "demo-launch"],
    );
    assert_eq!(chapters["youtube_chapters_valid"], true);
    assert_eq!(chapters["count"], 3);

    let exported = run_vh_json(
        &vault,
        &sock,
        &["packaging", "export", "--slug", "demo-launch"],
    );
    assert!(Path::new(exported["path"].as_str().unwrap()).is_file());

    // Write tiny valid PNG header in deliverables for thumb-check
    let thumb_path = vault.join("Projects/Active/demo-launch/deliverables/thumb.png");
    std::fs::create_dir_all(thumb_path.parent().unwrap()).unwrap();
    std::fs::write(&thumb_path, b"\x89PNG\r\n\x1a\n00000000").unwrap();
    let thumb_res = run_vh_json(
        &vault,
        &sock,
        &["packaging", "thumb-check", "--slug", "demo-launch"],
    );
    assert_eq!(thumb_res["ok"], true);
    assert_eq!(thumb_res["checked"], 1);

    // Files list / trash
    let scratch_file = vault.join("Projects/Active/demo-launch/work/note.txt");
    std::fs::create_dir_all(scratch_file.parent().unwrap()).unwrap();
    std::fs::write(&scratch_file, "draft").unwrap();
    let files_list = run_vh_json(&vault, &sock, &["files", "list", "--slug", "demo-launch"]);
    assert!(files_list["count"].as_u64().unwrap() >= 1);
    let trashed = run_vh_json(
        &vault,
        &sock,
        &[
            "files",
            "trash",
            "--slug",
            "demo-launch",
            "--rel-path",
            "work/note.txt",
        ],
    );
    assert!(!scratch_file.exists());
    assert!(Path::new(trashed["trashed_path"].as_str().unwrap()).is_file());

    // Rights list / export-attributions
    let rights_list = run_vh_json(&vault, &sock, &["rights", "list", "--slug", "demo-launch"]);
    assert_eq!(rights_list["ok"], true);
    let attrs = run_vh_json(
        &vault,
        &sock,
        &["rights", "export-attributions", "--slug", "demo-launch"],
    );
    assert!(Path::new(attrs["path"].as_str().unwrap()).is_file());

    // Brain health / reindex / query / search / read / graph / backlinks / claims / sources / lint / eval / audit
    let rag_cache = tmp.path().join("rag-cache");
    let health = run_vh_json(&vault, &sock, &["brain", "health"]);
    assert_eq!(health["health"]["agent_count"], 1);

    let reindex = run_vh_json(
        &vault,
        &sock,
        &["brain", "reindex", "--cache-dir", rag_cache.to_str().unwrap()],
    );
    assert!(reindex["total_chunks"].as_u64().unwrap() >= 1);

    let query = run_vh_json(
        &vault,
        &sock,
        &[
            "brain",
            "query",
            "--query",
            "LUFS loudness",
            "--cache-dir",
            rag_cache.to_str().unwrap(),
        ],
    );
    assert!(query["count"].as_u64().unwrap() >= 1);

    let search_alias = run_vh_json(
        &vault,
        &sock,
        &[
            "brain",
            "search",
            "--query",
            "LUFS",
            "--cache-dir",
            rag_cache.to_str().unwrap(),
        ],
    );
    assert!(search_alias["count"].as_u64().unwrap() >= 1);

    let read_note = run_vh_json(&vault, &sock, &["brain", "read", "--target", "wiki/overview.md"]);
    assert!(read_note["content"].as_str().unwrap().contains("Core hub note"));

    let graph = run_vh_json(&vault, &sock, &["brain", "graph"]);
    assert!(graph["node_count"].as_u64().unwrap() >= 2);

    let backlinks = run_vh_json(&vault, &sock, &["brain", "backlinks", "--node", "audio-guide"]);
    assert!(backlinks["backlink_count"].as_u64().unwrap() >= 1);

    let claims = run_vh_json(&vault, &sock, &["brain", "claims"]);
    assert_eq!(claims["count"], 1);

    let sources = run_vh_json(&vault, &sock, &["brain", "sources"]);
    assert_eq!(sources["count"], 1);

    let lint = run_vh_json(&vault, &sock, &["brain", "lint"]);
    assert_eq!(lint["ok"], true);

    let eval_res = run_vh_json(&vault, &sock, &["brain", "eval"]);
    assert_eq!(eval_res["runner"], "native-rust");

    let audit_res = run_vh_json(&vault, &sock, &["brain", "audit"]);
    assert_eq!(audit_res["runner"], "native-rust");

    // Skills list / get / route / draft-from-project
    let skills = run_vh_json(&vault, &sock, &["skills", "list"]);
    assert!(skills["count"].as_u64().unwrap() >= 1);

    let skill_get = run_vh_json(&vault, &sock, &["skills", "get", "--name", "demo-polish"]);
    assert!(skill_get["content"].as_str().unwrap().contains("Demo Polish"));

    let routed = run_vh_json(&vault, &sock, &["skills", "route", "--query", "audio polish"]);
    assert_eq!(routed["ok"], true);

    let drafted = run_vh_json(
        &vault,
        &sock,
        &[
            "skills",
            "draft-from-project",
            "--slug",
            "demo-launch",
            "--name",
            "launch-playbook",
        ],
    );
    assert!(Path::new(drafted["path"].as_str().unwrap()).is_file());

    // Workflows & Agents
    let wfs = run_vh_json(&vault, &sock, &["workflows", "list"]);
    assert_eq!(wfs["count"], 1);
    let wf = run_vh_json(&vault, &sock, &["workflows", "show", "--id", "ship-video"]);
    assert_eq!(wf["workflow"]["title"], "Ship Video");

    let agents = run_vh_json(&vault, &sock, &["agents", "list"]);
    assert_eq!(agents["count"], 1);
    let agent = run_vh_json(&vault, &sock, &["agents", "show", "--id", "nova"]);
    assert_eq!(agent["agent"]["name"], "Nova");

    // Project archive at the end
    let archived = run_vh_json(
        &vault,
        &sock,
        &["project", "archive", "--slug", "demo-launch"],
    );
    assert_eq!(archived["moved"], true);
    assert!(Path::new(archived["archived_path"].as_str().unwrap()).is_dir());
}

#[test]
fn end_to_end_timeline_all_ops_and_mlt_export() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    run_vh_json(
        &vault,
        &sock,
        &["project", "new", "--slug", "tl-demo", "--title", "Timeline Demo"],
    );

    let proj_dir = vault.join("Projects/Active/tl-demo");
    std::fs::create_dir_all(proj_dir.join("inputs")).unwrap();
    let clip1_asset = proj_dir.join("inputs/shot1.mp4");
    let clip2_asset = proj_dir.join("inputs/shot2.mp4");
    let music_asset = proj_dir.join("inputs/bed.wav");
    std::fs::write(&clip1_asset, b"dummy1").unwrap();
    std::fs::write(&clip2_asset, b"dummy2").unwrap();
    std::fs::write(&music_asset, b"dummy3").unwrap();

    // 1. add-clip (x2)
    let add1 = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "add-clip",
            "--slug",
            "tl-demo",
            "--asset",
            clip1_asset.to_str().unwrap(),
            "--label",
            "Shot 1",
            "--duration-ms",
            "6000",
        ],
    );
    let clip1_id = add1["clip_id"].as_str().unwrap().to_owned();
    let add2 = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "add-clip",
            "--slug",
            "tl-demo",
            "--asset",
            clip2_asset.to_str().unwrap(),
            "--label",
            "Shot 2",
            "--duration-ms",
            "4000",
        ],
    );
    let clip2_id = add2["clip_id"].as_str().unwrap().to_owned();

    // 2. split
    let split = run_vh_json(
        &vault,
        &sock,
        &["timeline", "split", "--slug", "tl-demo", "--at-ms", "3000"],
    );
    assert_eq!(split["clip_count"], 3);

    // 3. trim
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "trim",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--in-ms",
            "500",
            "--out-ms",
            "3500",
        ],
    );

    // 4. reorder
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "reorder",
            "--slug",
            "tl-demo",
            "--from-idx",
            "0",
            "--to-idx",
            "1",
        ],
    );

    // 5. transition
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "transition",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--kind",
            "dissolve",
            "--ms",
            "450",
        ],
    );

    // 6. color
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "color",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--exposure",
            "0.2",
            "--contrast",
            "1.1",
            "--saturation",
            "1.05",
        ],
    );

    // 7. transform
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "transform",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--scale",
            "1.15",
            "--x-offset",
            "-0.05",
            "--opacity",
            "0.95",
        ],
    );

    // 8. audio
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "audio",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--speed",
            "1.25",
            "--gain-db",
            "-3.0",
            "--fade-in-ms",
            "100",
            "--fade-out-ms",
            "150",
        ],
    );

    // 9. add-overlay & 10. remove-overlay
    let ov = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "add-overlay",
            "--slug",
            "tl-demo",
            "--kind",
            "text-title",
            "--source-or-text",
            "Chapter One",
            "--start-ms",
            "0",
            "--duration-ms",
            "2000",
            "--overlay-id",
            "ov-title-1",
        ],
    );
    assert_eq!(ov["overlay_count"], 1);
    let rm_ov = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "remove-overlay",
            "--slug",
            "tl-demo",
            "--overlay-id",
            "ov-title-1",
        ],
    );
    assert_eq!(rm_ov["overlay_count"], 0);

    // 11. add-audio-bed
    let bed = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "add-audio-bed",
            "--slug",
            "tl-demo",
            "--asset",
            music_asset.to_str().unwrap(),
            "--label",
            "Music Bed",
            "--duration-ms",
            "8000",
            "--duck-under-voice",
        ],
    );
    assert_eq!(bed["audio_track_count"], 1);

    // 12. caption
    let cap = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "caption",
            "--slug",
            "tl-demo",
            "--cue-id",
            "cue-1",
            "--start-ms",
            "0",
            "--end-ms",
            "1800",
            "--text",
            "Hello world",
        ],
    );
    assert_eq!(cap["caption_count"], 1);

    // 13. slip
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "slip",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--delta-ms",
            "200",
        ],
    );

    // 14. track-lock & 15. track-state
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "track-lock",
            "--slug",
            "tl-demo",
            "--track-id",
            "A2",
            "--locked",
            "true",
        ],
    );
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "track-state",
            "--slug",
            "tl-demo",
            "--track-id",
            "A2",
            "--locked",
            "false",
            "--muted",
            "true",
        ],
    );

    // 16. marker
    let mk = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "marker",
            "--slug",
            "tl-demo",
            "--at-ms",
            "2500",
            "--label",
            "Key Beat",
        ],
    );
    assert_eq!(mk["marker_count"], 1);

    // 17. motion
    run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "motion",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--preset",
            "slow-push-in",
        ],
    );

    // 18. keyframes
    let kfs = serde_json::json!([
        {"time_ms": 0, "property": "scale", "value": 1.0, "easing": "linear"},
        {"time_ms": 1000, "property": "scale", "value": 1.2, "easing": "ease-out"}
    ]);
    let kf_res = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "keyframes",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--keyframes-json",
            &kfs.to_string(),
        ],
    );
    assert_eq!(kf_res["keyframe_count"], 2);

    // 19. canvas
    let cvs = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "canvas",
            "--slug",
            "tl-demo",
            "--width",
            "1920",
            "--height",
            "1080",
            "--fps",
            "60",
        ],
    );
    assert_eq!(cvs["fps"], 60);

    // 20. sync-link
    let sync = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "sync-link",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--link-id",
            "grp-1",
        ],
    );
    assert_eq!(sync["sync_link"], "grp-1");

    // 21. delete + undo + redo + show
    let _ = clip1_id;
    let del = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "delete",
            "--slug",
            "tl-demo",
            "--clip-id",
            &clip2_id,
            "--ripple",
        ],
    );
    assert_eq!(del["clip_count"], 2);

    let undone = run_vh_json(&vault, &sock, &["timeline", "undo", "--slug", "tl-demo"]);
    assert_eq!(undone["undone"], true);
    let redone = run_vh_json(&vault, &sock, &["timeline", "redo", "--slug", "tl-demo"]);
    assert_eq!(redone["redone"], true);

    let shown = run_vh_json(&vault, &sock, &["timeline", "show", "--slug", "tl-demo"]);
    assert_eq!(shown["ok"], true);
    assert_eq!(shown["timeline"]["fps"], 60);

    // EDL export-mlt
    let mlt_out = tmp.path().join("tl-demo.kdenlive");
    let mlt = run_vh_json(
        &vault,
        &sock,
        &[
            "edl",
            "export-mlt",
            "--slug",
            "tl-demo",
            "--out",
            mlt_out.to_str().unwrap(),
        ],
    );
    assert_eq!(mlt["format"], "kdenlive-mlt");
    assert!(mlt_out.is_file());
    let xml = std::fs::read_to_string(&mlt_out).unwrap();
    assert!(xml.contains("<mlt"));
}

#[test]
fn end_to_end_chat_laya_annotations_critic_tasks_app_huashu_audio() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    run_vh_json(
        &vault,
        &sock,
        &["project", "new", "--slug", "gov-demo", "--title", "Governance Demo"],
    );

    // Chat new / list / history / fork / export-md
    let conv_new = run_vh_json(
        &vault,
        &sock,
        &[
            "chat",
            "new",
            "--title",
            "Director Thread",
            "--slug",
            "gov-demo",
            "--initial-message",
            "Review pacing for scene 1",
        ],
    );
    let conv_id = conv_new["conversation"]["id"].as_str().unwrap().to_owned();
    let msg_id = conv_new["initial_message"]["id"].as_str().unwrap().to_owned();

    let conv_list = run_vh_json(&vault, &sock, &["chat", "list"]);
    assert_eq!(conv_list["count"], 1);

    let hist = run_vh_json(
        &vault,
        &sock,
        &["chat", "history", "--conversation-id", &conv_id],
    );
    assert_eq!(hist["count"], 1);

    let forked = run_vh_json(
        &vault,
        &sock,
        &[
            "chat",
            "fork",
            "--conversation-id",
            &conv_id,
            "--up-to-message-id",
            &msg_id,
            "--title",
            "Forked Cut",
        ],
    );
    assert_eq!(forked["conversation"]["title"], "Forked Cut");

    let md_out = tmp.path().join("thread.md");
    let exported = run_vh_json(
        &vault,
        &sock,
        &[
            "chat",
            "export-md",
            "--conversation-id",
            &conv_id,
            "--out",
            md_out.to_str().unwrap(),
        ],
    );
    assert!(exported["markdown"].as_str().unwrap().contains("Director Thread"));
    assert!(md_out.is_file());

    // Laya status & decide (allowed reversible action succeeds; spend MUST be denied!)
    let laya_status = run_vh_json(&vault, &sock, &["laya", "status"]);
    assert_eq!(laya_status["authority"], "local-reversible-only");

    let laya_ok = run_vh_json(
        &vault,
        &sock,
        &[
            "laya",
            "decide",
            "--proposed-action",
            "route-capability",
            "--text",
            "Polish voice and trim silence",
            "--choice",
            "video-polish",
            "--choice",
            "remotion",
        ],
    );
    assert_eq!(laya_ok["ok"], true);

    for denied_action in ["spend", "publish", "destructive-delete", "git-push"] {
        let denied = run_vh(
            &vault,
            &sock,
            &[
                "laya",
                "decide",
                "--proposed-action",
                denied_action,
                "--text",
                "Execute paid upload now",
            ],
        );
        assert!(
            !denied.status.success(),
            "laya decide must deny '{denied_action}' without human approval"
        );
        let body: Value = serde_json::from_slice(&denied.stdout).unwrap();
        assert_eq!(body["ok"], false);
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .contains("authority_refused")
        );
    }

    // Annotation add / list / resolve
    let ann = run_vh_json(
        &vault,
        &sock,
        &[
            "annotation",
            "add",
            "--slug",
            "gov-demo",
            "--frame-ms",
            "1200",
            "--note",
            "Tighten lower-third padding",
        ],
    );
    let ann_id = ann["annotation"]["annotation_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ann_list = run_vh_json(&vault, &sock, &["annotation", "list", "--slug", "gov-demo"]);
    assert_eq!(ann_list["count"], 1);
    let ann_res = run_vh_json(
        &vault,
        &sock,
        &[
            "annotation",
            "resolve",
            "--slug",
            "gov-demo",
            "--annotation-id",
            &ann_id,
            "--status",
            "fixed",
        ],
    );
    assert_eq!(ann_res["status"], "fixed");

    // Critic submit / list
    let crit_sub = run_vh_json(
        &vault,
        &sock,
        &[
            "critic",
            "submit",
            "--slug",
            "gov-demo",
            "--status",
            "ship",
            "--reviewer",
            "Lens (Visual Critic)",
            "--finding",
            "Clean typography and contrast",
        ],
    );
    assert_eq!(crit_sub["shipping"], true);
    let crit_list = run_vh_json(&vault, &sock, &["critic", "list", "--slug", "gov-demo"]);
    assert_eq!(crit_list["count"], 1);

    // Seed a durable task directly via vh-ledger, then test task list / get / cancel
    let ledger_path = vault.join("_system/ledger.sqlite3");
    let mut ledger = vh_ledger::Ledger::open(&ledger_path).unwrap();
    let (task_rec, _created) = ledger
        .create_or_get_task(&vh_ledger::CreateTaskParams {
            idempotency_key: "cli-test-task-1".to_owned(),
            workspace_slug: "gov-demo".to_owned(),
            kind: "studio_timeline".to_owned(),
            current_step: "queued".to_owned(),
            ttl_ms: 60_000,
        })
        .unwrap();
    drop(ledger);

    let task_list = run_vh_json(&vault, &sock, &["task", "list", "--workspace", "gov-demo"]);
    assert_eq!(task_list["count"], 1);
    let task_get = run_vh_json(
        &vault,
        &sock,
        &["task", "get", "--task-id", &task_rec.task_id],
    );
    assert_eq!(task_get["task"]["task_id"], task_rec.task_id);
    let task_cancel = run_vh_json(
        &vault,
        &sock,
        &[
            "task",
            "cancel",
            "--task-id",
            &task_rec.task_id,
            "--reason",
            "cancelled by test",
        ],
    );
    assert_eq!(task_cancel["task"]["status"], "cancelled");

    // App status (headless, gui_live = false)
    let app_st = run_vh_json(&vault, &sock, &["app", "status"]);
    assert_eq!(app_st["ok"], true);
    assert_eq!(app_st["gui_live"], false);

    // Huashu recipes & grammars
    let recipes = run_vh_json(&vault, &sock, &["huashu", "recipes"]);
    assert!(recipes["count"].as_u64().unwrap() >= 1);
    let grammars = run_vh_json(&vault, &sock, &["huashu", "grammars"]);
    assert!(grammars["count"].as_u64().unwrap() >= 1);

    // Audio sounds-list
    let sounds = run_vh_json(&vault, &sock, &["audio", "sounds-list"]);
    assert_eq!(sounds["ok"], true);
}

#[test]
fn security_regressions_p2_9_flow_approval_timeline_paths_and_brain_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    run_vh_json(
        &vault,
        &sock,
        &["project", "new", "--slug", "sec-demo", "--title", "Security Demo"],
    );

    // 1. Flow GenerateApi must bind approval target to shot_id and reject mismatched shot_id
    let scenes = serde_json::json!([
        {
            "scene_id": "shot-alpha",
            "project_slug": "sec-demo",
            "title": "Alpha",
            "summary": "First shot",
            "acceptance_criteria": ["Sharp"],
            "start_ms": 0,
            "duration_ms": 4000,
            "status": "planned"
        },
        {
            "scene_id": "shot-beta",
            "project_slug": "sec-demo",
            "title": "Beta",
            "summary": "Second shot",
            "acceptance_criteria": ["Clear"],
            "start_ms": 4000,
            "duration_ms": 4000,
            "status": "planned"
        }
    ]);
    run_vh_json(
        &vault,
        &sock,
        &[
            "plan",
            "upsert",
            "--slug",
            "sec-demo",
            "--scenes-json",
            &scenes.to_string(),
        ],
    );
    let flow_init = run_vh_json(&vault, &sock, &["flow", "init", "--slug", "sec-demo"]);
    assert_eq!(flow_init["ok"], true);
    let manifest_path = vault.join("Projects/Active/sec-demo/flow/shots.json");
    let manifest_raw = std::fs::read_to_string(&manifest_path).unwrap();
    let manifest_val: Value = serde_json::from_str(&manifest_raw).unwrap();
    let shots = manifest_val["shots"].as_array().unwrap();
    assert!(shots.len() >= 2);
    let first_shot_id = shots[0]["shot_id"].as_str().unwrap().to_owned();
    let second_shot_id = shots[1]["shot_id"].as_str().unwrap().to_owned();

    // Request and approve spend ONLY for first_shot_id
    let apr = run_vh_json(
        &vault,
        &sock,
        &[
            "approval",
            "request",
            "--slug",
            "sec-demo",
            "--action-class",
            "spend",
            "--target",
            &first_shot_id,
            "--cost-ceiling",
            "$1.00",
            "--blast-radius",
            "single Veo clip",
            "--rollback-plan",
            "delete generated file",
        ],
    );
    let approval_id = apr["approval"]["approval_id"].as_str().unwrap().to_owned();
    // A person approves in the Clipnic window (the CLI can no longer grant).
    vh_ledger::Ledger::open(&vh_vault::StudioVault::new(&vault).ledger_path())
        .unwrap()
        .decide_approval(
            &approval_id,
            vh_core::ApprovalDecision::Approved,
            vh_core::DecisionChannel::StudioUi,
            &vh_core::ClientRequestId::generate(),
        )
        .unwrap();

    // Attempting to use first_shot_id's approval for second_shot_id MUST fail
    let mismatched = run_vh(
        &vault,
        &sock,
        &[
            "flow",
            "generate-api",
            "--slug",
            "sec-demo",
            "--shot-id",
            &second_shot_id,
            "--approval-id",
            &approval_id,
        ],
    );
    assert!(
        !mismatched.status.success(),
        "generate-api must reject approval bound to a different shot_id"
    );
    let err_json: Value = serde_json::from_slice(&mismatched.stdout).unwrap();
    assert_eq!(err_json["ok"], false);
    assert!(
        err_json["error"]
            .as_str()
            .unwrap()
            .contains("does not authorize shot")
    );

    // Verify the rejected attempt did NOT consume the approval token
    let listed_aprs = run_vh_json(&vault, &sock, &["approval", "list", "--slug", "sec-demo"]);
    assert!(listed_aprs["approvals"][0]["consumed_at"].is_null());

    // 2. Timeline ops must reject URLs and symlinks
    let proj_dir = vault.join("Projects/Active/sec-demo");
    std::fs::create_dir_all(proj_dir.join("inputs")).unwrap();
    let real_clip = proj_dir.join("inputs/real.mp4");
    std::fs::write(&real_clip, b"dummy").unwrap();
    let added = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "add-clip",
            "--slug",
            "sec-demo",
            "--asset",
            real_clip.to_str().unwrap(),
            "--label",
            "Real",
            "--duration-ms",
            "3000",
        ],
    );
    let clip_id = added["clip_id"].as_str().unwrap().to_owned();

    // URL rejected in add-clip
    let url_clip = run_vh(
        &vault,
        &sock,
        &[
            "timeline",
            "add-clip",
            "--slug",
            "sec-demo",
            "--asset",
            "https://evil.example/a.mp4",
            "--label",
            "Bad",
            "--duration-ms",
            "3000",
        ],
    );
    assert!(!url_clip.status.success());

    // URL rejected in color --lut-path
    let url_lut = run_vh(
        &vault,
        &sock,
        &[
            "timeline",
            "color",
            "--slug",
            "sec-demo",
            "--clip-id",
            &clip_id,
            "--lut-path",
            "http://evil.example/lut.cube",
        ],
    );
    assert!(!url_lut.status.success());

    // URL rejected in image / video-pip add-overlay
    for kind in ["image", "video-pip"] {
        let url_ov = run_vh(
            &vault,
            &sock,
            &[
                "timeline",
                "add-overlay",
                "--slug",
                "sec-demo",
                "--kind",
                kind,
                "--source-or-text",
                "https://evil.example/logo.png",
            ],
        );
        assert!(
            !url_ov.status.success(),
            "add-overlay kind={kind} must reject URL"
        );
    }

    // URL rejected in add-audio-bed
    let url_bed = run_vh(
        &vault,
        &sock,
        &[
            "timeline",
            "add-audio-bed",
            "--slug",
            "sec-demo",
            "--asset",
            "pipe:0",
            "--label",
            "Bad Bed",
        ],
    );
    assert!(!url_bed.status.success());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let link_clip = proj_dir.join("inputs/link.mp4");
        symlink(&real_clip, &link_clip).unwrap();
        let sym_clip = run_vh(
            &vault,
            &sock,
            &[
                "timeline",
                "add-clip",
                "--slug",
                "sec-demo",
                "--asset",
                link_clip.to_str().unwrap(),
                "--label",
                "Sym",
                "--duration-ms",
                "1000",
            ],
        );
        assert!(!sym_clip.status.success());

        // TimelineSuggestAction::List must skip symlinked suggestion batch files
        let outside_batch = tmp.path().join("outside-batch.json");
        std::fs::write(
            &outside_batch,
            serde_json::json!({
                "id": "escaped",
                "author": "attacker",
                "summary": "symlink escape",
                "ops": [],
                "created_ms": 0
            })
            .to_string(),
        )
        .unwrap();
        let sugg_dir = proj_dir.join("work/suggestions");
        std::fs::create_dir_all(&sugg_dir).unwrap();
        symlink(&outside_batch, sugg_dir.join("escaped.json")).unwrap();
        let sugg_list = run_vh_json(
            &vault,
            &sock,
            &["timeline", "suggest", "list", "--slug", "sec-demo"],
        );
        assert_eq!(sugg_list["count"], 0);

        // Brain eval --use-script must refuse symlinked script
        let evil_py = tmp.path().join("evil.py");
        std::fs::write(&evil_py, "print('pwned')\n").unwrap();
        std::fs::create_dir_all(vault.join("scripts")).unwrap();
        symlink(&evil_py, vault.join("scripts/eval_brain.py")).unwrap();
        let eval_sym = run_vh(&vault, &sock, &["brain", "eval", "--use-script"]);
        assert!(!eval_sym.status.success());
    }
}

#[test]
fn mcp_stdio_runtime_contract_and_positional_queries() {
    use std::io::Write as _;
    use std::process::Stdio;

    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    // Exact argv shape emitted by vh-runtime::skill_router::build_mcp_attachment_for_run:
    // `clipnic mcp --transport stdio --vault <vault_root> --project <slug>`
    let mut child = Command::new(vh_bin())
        .args([
            "mcp",
            "--transport",
            "stdio",
            "--vault",
            vault.to_str().unwrap(),
            "--project",
            "demo-launch",
        ])
        .env("CLIPNIC_SOCK", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn clipnic mcp stdio");

    {
        let stdin = child.stdin.as_mut().expect("child stdin");
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{{}}}}"#
        )
        .unwrap();
    }
    let out = child.wait_with_output().expect("wait clipnic mcp stdio");
    assert!(
        out.status.success(),
        "clipnic mcp --transport stdio --vault ... --project ... failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let resp: Value = serde_json::from_slice(&out.stdout).expect("valid JSON-RPC discover reply");
    assert_eq!(resp["result"]["resultType"], "complete");
    assert!(
        resp["result"]["supportedVersions"]
            .as_array()
            .is_some_and(|versions| versions.iter().any(|v| v == "2026-07-28")),
        "expected 2026-07-28 in supportedVersions: {resp}"
    );
    assert!(resp["result"].get("protocolVersion").is_none());

    // Positional query syntax for `brain query` and `skills route`
    let rag_cache = tmp.path().join("rag-cache");
    let pos_query = run_vh_json(
        &vault,
        &sock,
        &[
            "brain",
            "query",
            "LUFS loudness",
            "--cache-dir",
            rag_cache.to_str().unwrap(),
            "--json",
        ],
    );
    assert!(pos_query["count"].as_u64().unwrap() >= 1);

    let pos_route = run_vh_json(&vault, &sock, &["skills", "route", "audio polish", "--json"]);
    assert_eq!(pos_route["ok"], true);
}

#[test]
fn darwin_screenshot_allow_network_fails_closed_without_env_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    // Unset CLIPNIC_DARWIN_ALLOW_NETWORK must fail closed and avoid scaffolding.
    let out_unset = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args([
            "darwin",
            "screenshot",
            "--slug",
            "net-guard-unset",
            "--html-rel",
            "work/card.html",
            "--out-png-rel",
            "work/card.png",
            "--allow-network",
        ])
        .env("CLIPNIC_SOCK", &sock)
        .env_remove("CLIPNIC_DARWIN_ALLOW_NETWORK")
        .output()
        .unwrap();
    assert_eq!(
        out_unset.status.code(),
        Some(2),
        "darwin screenshot --allow-network must fail closed when env is unset: {}",
        String::from_utf8_lossy(&out_unset.stdout)
    );
    let body: Value = serde_json::from_slice(&out_unset.stdout).unwrap();
    assert_eq!(body["ok"], false);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("CLIPNIC_DARWIN_ALLOW_NETWORK=1"),
        "expected CLIPNIC_DARWIN_ALLOW_NETWORK=1 in error: {body}"
    );
    assert!(
        !vault.join("Projects/Active/net-guard-unset").exists(),
        "blocked screenshot must not scaffold project directory"
    );

    // Non-"1" value must also fail closed.
    let out_zero = Command::new(vh_bin())
        .arg("--vault")
        .arg(&vault)
        .args([
            "darwin",
            "screenshot",
            "--slug",
            "net-guard-zero",
            "--html-rel",
            "work/card.html",
            "--out-png-rel",
            "work/card.png",
            "--allow-network",
        ])
        .env("CLIPNIC_SOCK", &sock)
        .env("CLIPNIC_DARWIN_ALLOW_NETWORK", "0")
        .output()
        .unwrap();
    assert_eq!(out_zero.status.code(), Some(2));
    assert!(!vault.join("Projects/Active/net-guard-zero").exists());
}

#[test]
fn huashu_read_only_commands_fail_without_scaffolding_missing_project() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    let cases: &[(&str, &[&str])] = &[
        (
            "ghost-motion-check",
            &[
                "huashu-motion",
                "check",
                "--slug",
                "ghost-motion-check",
                "--dir-rel",
                "work/launch",
            ],
        ),
        (
            "ghost-motion-qa",
            &[
                "huashu-motion",
                "qa",
                "--slug",
                "ghost-motion-qa",
                "--target-rel",
                "deliverables/film.mp4",
            ],
        ),
        (
            "ghost-motion-music",
            &["huashu-motion", "music", "--slug", "ghost-motion-music"],
        ),
        (
            "ghost-motion-sound",
            &[
                "huashu-motion",
                "sound",
                "--slug",
                "ghost-motion-sound",
                "--list",
            ],
        ),
        (
            "ghost-motion-beats",
            &[
                "huashu-motion",
                "beats",
                "--slug",
                "ghost-motion-beats",
                "--target-rel",
                "inputs/track.mp3",
            ],
        ),
        (
            "ghost-art-lint",
            &[
                "huashu-art",
                "lint",
                "--slug",
                "ghost-art-lint",
                "--spec-rel",
                "work/spec.json",
            ],
        ),
        (
            "ghost-art-qa",
            &[
                "huashu-art",
                "qa",
                "--slug",
                "ghost-art-qa",
                "--spec-rel",
                "work/spec.json",
            ],
        ),
        (
            "ghost-design-lint",
            &[
                "huashu-design",
                "lint",
                "--slug",
                "ghost-design-lint",
                "--files-rel",
                "work/index.html",
            ],
        ),
        (
            "ghost-design-polish-log",
            &[
                "huashu-design",
                "polish",
                "--slug",
                "ghost-design-polish-log",
                "--log-dir-rel",
                "work/polish",
            ],
        ),
        (
            "ghost-nuwa-qc",
            &[
                "nuwa",
                "quality-check",
                "--slug",
                "ghost-nuwa-qc",
                "--target-rel",
                "work/persona",
            ],
        ),
        (
            "ghost-darwin-tally",
            &[
                "darwin",
                "tally",
                "--slug",
                "ghost-darwin-tally",
                "--key-rel",
                "work/key.json",
                "--votes-dir-rel",
                "work/votes",
            ],
        ),
    ];

    for (slug, args) in cases {
        let out = run_vh(&vault, &sock, args);
        assert!(
            !out.status.success(),
            "read-only command {args:?} must fail on missing project '{slug}'"
        );
        let body: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "invalid JSON from {args:?}: {e}\nstdout: {}",
                String::from_utf8_lossy(&out.stdout)
            )
        });
        assert_eq!(body["ok"], false);
        assert!(
            body["error"]
                .as_str()
                .unwrap_or_default()
                .contains("does not exist in vault"),
            "expected missing project error for {args:?}, got: {body}"
        );
        let proj_dir = vault.join("Projects/Active").join(slug);
        assert!(
            !proj_dir.exists(),
            "read-only command {args:?} must NEVER create {}",
            proj_dir.display()
        );
    }
}

#[test]
fn huashu_doctors_emit_ready_and_ok_false_exits_nonzero_and_global_json_consistent() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    // 1. All 5 huashu/nuwa/darwin doctor commands include top-level "ready" matching "ok" and report.ready,
    // and exit 0 iff ok == true (else exit 1).
    for cmd in [
        "huashu-motion",
        "huashu-art",
        "huashu-design",
        "nuwa",
        "darwin",
    ] {
        let out = run_vh(&vault, &sock, &[cmd, "doctor", "--json"]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let val: Value = serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("{cmd} doctor --json invalid JSON: {e}\n{stdout}"));
        let ready = val["ready"]
            .as_bool()
            .unwrap_or_else(|| panic!("{cmd} doctor missing top-level boolean 'ready': {val}"));
        assert_eq!(val["ok"], ready, "{cmd} doctor 'ok' must match 'ready'");
        assert_eq!(
            val["report"]["ready"], ready,
            "{cmd} doctor 'ready' must match 'report.ready'"
        );
        let expected_code = i32::from(!ready);
        assert_eq!(
            out.status.code(),
            Some(expected_code),
            "{cmd} doctor exit code must match ok={ready}: {val}"
        );
    }

    // 2. Deterministic "ok": false emitted via emit_json (brain lint with broken wikilink)
    // must exit with code 1 and emit a single valid JSON document (no duplicate JSON).
    std::fs::write(
        vault.join("wiki/broken.md"),
        "---\ntitle: Broken\n---\nLinks to [[nonexistent-target-xyz]].\n",
    )
    .unwrap();
    let lint_fail = run_vh(&vault, &sock, &["brain", "lint", "--json"]);
    assert_eq!(
        lint_fail.status.code(),
        Some(1),
        "brain lint emitting ok: false must exit 1: {}",
        String::from_utf8_lossy(&lint_fail.stdout)
    );
    let lint_stdout = String::from_utf8_lossy(&lint_fail.stdout);
    let lint_val: Value = serde_json::from_str(lint_stdout.trim()).unwrap();
    assert_eq!(lint_val["ok"], false);
    assert_eq!(
        lint_stdout.trim().lines().count(),
        1,
        "global --json must emit single-line compact JSON: {lint_stdout}"
    );

    // 3. Global --json works consistently both BEFORE and AFTER subcommands.
    let before_json = run_vh(&vault, &sock, &["--json", "project", "list"]);
    assert!(before_json.status.success());
    let before_stdout = String::from_utf8_lossy(&before_json.stdout);
    assert_eq!(before_stdout.trim().lines().count(), 1);
    let before_val: Value = serde_json::from_str(before_stdout.trim()).unwrap();

    let after_json = run_vh(&vault, &sock, &["project", "list", "--json"]);
    assert!(after_json.status.success());
    let after_stdout = String::from_utf8_lossy(&after_json.stdout);
    assert_eq!(after_stdout.trim().lines().count(), 1);
    let after_val: Value = serde_json::from_str(after_stdout.trim()).unwrap();
    assert_eq!(before_val, after_val);

    // 4. `clipnic route --help` lists Huashu Best One engines first.
    let route_help = Command::new(vh_bin())
        .args(["route", "--help"])
        .output()
        .unwrap();
    assert!(route_help.status.success());
    let help_text = String::from_utf8_lossy(&route_help.stdout);
    let huashu_pos = help_text
        .find("huashu-motion")
        .expect("route --help must list huashu-motion");
    let talking_head_pos = help_text
        .find("talking-head")
        .expect("route --help must list talking-head");
    assert!(
        huashu_pos < talking_head_pos,
        "route --help must list Huashu Best One engines first:\n{help_text}"
    );
    assert!(help_text.contains("huashu-art-motion"));
    assert!(help_text.contains("huashu-design"));
}

#[test]
fn timeline_add_clip_probes_relative_asset_and_renders_in_project_live() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);

    run_vh_json(
        &vault,
        &sock,
        &["project", "new", "--slug", "rel-render", "--title", "Rel Render"],
    );
    let proj_dir = vault.join("Projects/Active/rel-render");
    let rel_clip = proj_dir.join("deliverables/clip-2s.mp4");
    std::fs::create_dir_all(rel_clip.parent().unwrap()).unwrap();
    let st = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=2:size=320x180:rate=24",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&rel_clip)
        .status()
        .expect("generate 2s mp4");
    assert!(st.success());

    // Add using relative --asset WITHOUT --duration-ms: must probe ~2000ms instead of 5000ms!
    let added = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "add-clip",
            "--slug",
            "rel-render",
            "--asset",
            "deliverables/clip-2s.mp4",
            "--label",
            "Relative Clip",
        ],
    );
    let total_dur = added["total_duration_ms"].as_u64().unwrap();
    assert!(
        (1700..=2300).contains(&total_dur),
        "expected probed ~2000ms duration for relative asset, got {total_dur}ms"
    );

    // Render using `clipnic timeline render` which resolves relative paths via compile_timeline_and_render_in_project.
    let out_mp4 = proj_dir.join("deliverables/rendered-master.mp4");
    let rendered = run_vh_json(
        &vault,
        &sock,
        &[
            "timeline",
            "render",
            "--slug",
            "rel-render",
            "--preset",
            "youtube-1080p-fast",
            "--out",
            out_mp4.to_str().unwrap(),
        ],
    );
    assert_eq!(rendered["ok"], true);
    assert!(out_mp4.is_file());
}

#[test]
fn w4_missing_review_artifact_names_hash_and_project() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    seed_mini_vault(&vault);
    let sock = tmp.path().join("sock");
    run_vh_json(
        &vault,
        &sock,
        &[
            "project",
            "new",
            "--slug",
            "review-demo",
            "--title",
            "Review",
        ],
    );
    let hash = "a".repeat(64);
    let out = run_vh(
        &vault,
        &sock,
        &[
            "review",
            "add",
            "--slug",
            "review-demo",
            "--sha256",
            &hash,
            "--verdict",
            "pass",
            "--notes",
            "Clean",
        ],
    );
    assert!(!out.status.success());
    let msg = String::from_utf8_lossy(&out.stdout);
    assert!(
        msg.contains(&hash) && msg.contains("review-demo") && msg.contains("not registered"),
        "{msg}"
    );
}

#[test]
fn w4_existing_output_precedes_caption_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    seed_mini_vault(&vault);
    let dest = tmp.path().join("existing.mp4");
    std::fs::write(&dest, "original").unwrap();
    let out = run_vh(
        &vault,
        &tmp.path().join("sock"),
        &[
            "timeline",
            "render",
            "--slug",
            "export-demo",
            "--preset",
            "youtube-1080p-fast",
            "--burn-captions",
            "../missing.ass",
            "--out",
            dest.to_str().unwrap(),
        ],
    );
    assert!(!out.status.success());
    let msg = String::from_utf8_lossy(&out.stdout);
    assert!(msg.contains("destination already exists"), "{msg}");
    assert_eq!(std::fs::read_to_string(dest).unwrap(), "original");
}

#[test]
fn media_probe_names_missing_ffprobe() {
    let tmp = tempfile::tempdir().unwrap();
    let clip = tmp.path().join("clip.mp4");
    std::fs::write(&clip, b"fixture").unwrap();
    let out = Command::new(vh_bin())
        .arg("--vault")
        .arg(tmp.path())
        .args(["media", "probe", "--input"])
        .arg(clip)
        .env("PATH", tmp.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stdout);
    assert!(err.contains("ffprobe"), "{err}");
}

#[test]
fn w4r2_existing_edl_outputs_are_preserved() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);
    run_vh_json(
        &vault,
        &sock,
        &[
            "project",
            "new",
            "--slug",
            "demo-launch",
            "--title",
            "Demo Launch",
        ],
    );
    let mut failures = vec![];
    for action in ["export-fcpxml", "export-otio", "export-mlt"] {
        let path = tmp.path().join(action);
        std::fs::write(&path, b"keep").unwrap();
        let output = run_vh(
            &vault,
            &sock,
            &[
                "edl",
                action,
                "--slug",
                "demo-launch",
                "--out",
                path.to_str().unwrap(),
            ],
        );
        if output.status.success()
            || std::fs::read(&path).unwrap() != b"keep"
            || !String::from_utf8_lossy(&output.stdout).contains("already exists")
        {
            failures.push((action, output));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn cli_displays_clipnic_and_keeps_vh_usage() {
    for flag in ["--version", "--help"] {
        let output = Command::new(vh_bin()).arg(flag).output().unwrap();
        assert!(output.status.success(), "{flag} failed");
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("Clipnic"));
        if flag == "--help" {
            assert!(text.contains("Usage: clipnic "));
        } else {
            assert!(text.contains(env!("CARGO_PKG_VERSION")));
        }
    }
}

#[test]
fn help_and_doctor_say_that_paid_video_is_off() {
    let Some(date) = vh_core::paid_video::VEO_SHUT_DOWN else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    for args in [&["flow", "--help"][..], &["flow", "doctor"], &["doctor"]] {
        let out = Command::new(vh_bin())
            .arg("--vault")
            .arg(tmp.path())
            .args(args)
            .env("CLIPNIC_SOCK", tmp.path().join("unused.sock"))
            .env("GEMINI_API_KEY", "offline-placeholder")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("switched off") && text.contains(date), "{args:?}: {text}");
        assert!(!text.contains("approved vh-ledger gate"), "{args:?}: {text}");
    }
}

/// H1: the CLI (which any agent with a shell can run) can request or deny an approval but
/// never grant one, and the paid Veo path accepts only an approval granted in the Clipnic UI.
#[test]
fn h1_cli_cannot_grant_and_veo_requires_ui_granted_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = tmp.path().join("vault");
    let sock = tmp.path().join("unused.sock");
    seed_mini_vault(&vault);
    run_vh_json(
        &vault,
        &sock,
        &["project", "new", "--slug", "gate-demo", "--title", "Gate Demo"],
    );
    let scenes = serde_json::json!([{
        "scene_id": "shot-alpha",
        "project_slug": "gate-demo",
        "title": "Alpha",
        "summary": "First shot",
        "acceptance_criteria": ["Sharp"],
        "start_ms": 0,
        "duration_ms": 4000,
        "status": "planned"
    }]);
    run_vh_json(
        &vault,
        &sock,
        &["plan", "upsert", "--slug", "gate-demo", "--scenes-json", &scenes.to_string()],
    );
    run_vh_json(&vault, &sock, &["flow", "init", "--slug", "gate-demo"]);
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(vault.join("Projects/Active/gate-demo/flow/shots.json")).unwrap(),
    )
    .unwrap();
    let shot_id = manifest["shots"][0]["shot_id"].as_str().unwrap().to_owned();

    let apr = run_vh_json(
        &vault,
        &sock,
        &[
            "approval", "request", "--slug", "gate-demo", "--action-class", "spend",
            "--target", &shot_id, "--cost-ceiling", "$1.00", "--blast-radius", "one clip",
            "--rollback-plan", "delete clip",
        ],
    );
    let approval_id = apr["approval"]["approval_id"].as_str().unwrap().to_owned();

    // 1. The CLI cannot grant.
    let grant = run_vh(
        &vault,
        &sock,
        &["approval", "decide", "--approval-id", &approval_id, "--decision", "approved"],
    );
    assert!(!grant.status.success(), "CLI must not be able to grant an approval");
    let listed = run_vh_json(&vault, &sock, &["approval", "list", "--slug", "gate-demo"]);
    assert_eq!(listed["approvals"][0]["human_decision"], "pending");

    // 2. A row marked approved outside the UI (forged, or from an older version) is refused
    //    by the Veo spend path before anything is spent.
    let ledger_path = vh_vault::StudioVault::new(&vault).ledger_path();
    rusqlite::Connection::open(ledger_path)
        .unwrap()
        .execute(
            "UPDATE approvals SET human_decision = 'approved', decided_at = '2026-12-18T00:00:00Z'
             WHERE approval_id = ?1",
            [&approval_id],
        )
        .unwrap();
    let veo = run_vh(
        &vault,
        &sock,
        &[
            "flow", "generate-api", "--slug", "gate-demo", "--shot-id", &shot_id,
            "--approval-id", &approval_id,
        ],
    );
    assert!(!veo.status.success());
    let body: Value = serde_json::from_slice(&veo.stdout).unwrap();
    assert!(
        body["error"].as_str().unwrap().contains("Clipnic window"),
        "Veo must refuse an approval not granted in the UI: {body}"
    );

    // 3. The CLI may still deny.
    let apr2 = run_vh_json(
        &vault,
        &sock,
        &[
            "approval", "request", "--slug", "gate-demo", "--action-class", "publish",
            "--target", "youtube", "--cost-ceiling", "$0", "--blast-radius", "public",
            "--rollback-plan", "set private",
        ],
    );
    let id2 = apr2["approval"]["approval_id"].as_str().unwrap().to_owned();
    let denied = run_vh_json(
        &vault,
        &sock,
        &["approval", "decide", "--approval-id", &id2, "--decision", "denied"],
    );
    assert_eq!(denied["decision"], "denied");
}
