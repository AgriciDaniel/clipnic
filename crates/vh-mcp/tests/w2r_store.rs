use vh_core::{ClientRequestId, ProjectKind, ProjectSlug};
use vh_ledger::Ledger;
use vh_mcp::mcp2::McpServerState;
use vh_mcp::mcp2::catalog::read_resource;
use vh_timeline::{TimelineHistory, TimelineMarker, TimelineOp};
use vh_vault::StudioVault;

fn make_state(dir: &std::path::Path) -> (StudioVault, ProjectSlug, McpServerState) {
    let vault = StudioVault::new(dir.to_path_buf());
    let slug = ProjectSlug::parse("mcp-attack").expect("slug");
    vault.scaffold_project_dirs(&slug).expect("scaffold");
    let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
    ledger
        .create_project(
            &slug,
            "MCP Attack",
            ProjectKind::Recorded,
            "Projects/Active/mcp-attack",
            &ClientRequestId::generate(),
        )
        .expect("create project");
    let state = McpServerState::new_for_vault(vault.clone());
    (vault, slug, state)
}

#[test]
fn w2r_resource_undo() {
    check_resource(false);
}

#[test]
fn w2r_large_resource() {
    check_resource(true);
}

fn check_resource(large: bool) {
    let dir = tempfile::tempdir().expect("tempdir");
    let (vault, slug, state) = make_state(dir.path());
    let proj_dir = vault.project_dir(&slug);

    // 1. Save a small timeline with 2 edits (so undo_count == 2 in sidecar).
    let mut h = TimelineHistory::load_or_init(&proj_dir, "Small", &[]).expect("init");
    h.apply_ops(
        "user",
        "m1",
        &[TimelineOp::SetMarker {
            marker: TimelineMarker {
                marker_id: "m1".into(),
                timeline_ms: 1000,
                label: "m1".into(),
            },
        }],
    )
    .expect("m1");
    h.save_atomic(&proj_dir).expect("save m1");
    h.apply_ops(
        "user",
        "m2",
        &[TimelineOp::SetMarker {
            marker: TimelineMarker {
                marker_id: "m2".into(),
                timeline_ms: 2000,
                label: "m2".into(),
            },
        }],
    )
    .expect("m2");
    h.save_atomic(&proj_dir).expect("save m2");

    // Verify TimelineHistory::load_if_exists reports can_undo == true.
    let reloaded = TimelineHistory::load_if_exists(&proj_dir)
        .expect("load")
        .expect("some");
    assert!(reloaded.can_undo());

    let uri = format!("project://{}/timeline", slug.as_str());
    if !large {
        let res = read_resource(&state, &uri).expect("read small timeline resource");
        let parsed: serde_json::Value = serde_json::from_str(&res.text).unwrap();
        assert_eq!(parsed["can_undo"], true);
        return;
    }
    let big_label = "x".repeat(4000);
    let mut ops = Vec::new();
    for i in 0..170u64 {
        ops.push(TimelineOp::SetMarker {
            marker: TimelineMarker {
                marker_id: format!("big-{i}"),
                timeline_ms: i * 100,
                label: big_label.clone(),
            },
        });
    }
    h.apply_ops("user", "big", &ops).expect("big ops");
    h.save_atomic(&proj_dir).expect("save big");
    let file_len = TimelineHistory::timeline_file(&proj_dir)
        .metadata()
        .expect("meta")
        .len();
    assert!(file_len > 524_288 && file_len < 32 * 1024 * 1024);

    let res = read_resource(&state, &uri).expect("read large timeline resource");
    let parsed: serde_json::Value = serde_json::from_str(&res.text).unwrap();
    assert_eq!(parsed["marker_count"], 172);
    assert_eq!(parsed["can_undo"], true);
}
