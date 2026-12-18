//! H2: once a human grants a `run-code` approval in the Clipnic UI, the MCP render is queued,
//! and the approval is single-use.

mod gate_support;

use serde_json::json;
use vh_core::{ActionClass, ApprovalDecision, ClientRequestId, DecisionChannel, ProjectSlug};
use vh_ledger::Ledger;

#[test]
fn h2_mcp_render_runs_once_after_human_grants_run_code() {
    let tmp = tempfile::tempdir().unwrap();
    let state = gate_support::state_with_project(tmp.path());
    let slug = ProjectSlug::parse("demo-film").unwrap();
    let target = "remotion:render:sandboxes/remotion-main";
    let mut ledger = Ledger::open(&state.vault.ledger_path()).unwrap();
    let apr = ledger
        .request_approval(
            &slug,
            ActionClass::RunCode,
            vh_core::action_hash_for(ActionClass::RunCode, &slug, target),
            target,
            "$0",
            "project sandbox",
            "delete render",
            600,
            &ClientRequestId::generate(),
        )
        .unwrap();
    // What the Studio UI does when the person clicks Approve.
    ledger
        .decide_approval(
            &apr.approval_id,
            ApprovalDecision::Approved,
            DecisionChannel::StudioUi,
            &ClientRequestId::generate(),
        )
        .unwrap();
    drop(ledger);

    let args = json!({
        "action": "remotion",
        "subcommand": "render",
        "project_slug": "demo-film",
        "rel_path": "sandboxes/remotion-main",
        "approval_id": apr.approval_id
    });
    let queued = gate_support::call(&state, "studio_media_tool", args.clone());
    assert_eq!(queued["isError"], json!(false), "{queued}");
    assert!(queued["structuredContent"]["task_id"].is_string(), "{queued}");

    let again = gate_support::call(&state, "studio_media_tool", args);
    assert_eq!(again["isError"], json!(true), "single use: {again}");
    assert_eq!(again["structuredContent"]["error"], json!("human_approval_required"));
}
