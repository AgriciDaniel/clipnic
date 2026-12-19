//! H2: once a human grants a `run-code` approval in the Clipnic UI, the MCP render is queued,
//! and the approval is single-use.

mod gate_support;

use gate_support::call;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use vh_core::{ActionClass, ApprovalDecision, ClientRequestId, DecisionChannel, ProjectSlug};
use vh_ledger::Ledger;
use vh_mcp::mcp2::McpServerState;

fn approved_render(state: &McpServerState) -> Value {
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

    json!({
        "action": "remotion",
        "subcommand": "render",
        "project_slug": "demo-film",
        "rel_path": "sandboxes/remotion-main",
        "approval_id": apr.approval_id
    })
}

#[test]
fn h2_mcp_render_runs_once_after_human_grants_run_code() {
    let tmp = tempfile::tempdir().unwrap();
    let state = gate_support::state_with_project(tmp.path());
    let args = approved_render(&state);
    let queued = gate_support::call(&state, "studio_media_tool", args.clone());
    assert_eq!(queued["isError"], json!(false), "{queued}");
    assert!(
        queued["structuredContent"]["task_id"].is_string(),
        "{queued}"
    );

    let again = gate_support::call(&state, "studio_media_tool", args);
    assert_eq!(again["isError"], json!(true), "single use: {again}");
    assert_eq!(
        again["structuredContent"]["error"],
        json!("human_approval_required")
    );
}

fn render_fixture() -> (tempfile::TempDir, McpServerState, Value) {
    let tmp = tempfile::tempdir().unwrap();
    let state = gate_support::state_with_project(tmp.path());
    // Only exercise admission. Stop workers before any render process starts.
    state.shutting_down.store(true, Ordering::Release);
    let mut args = approved_render(&state);
    args["idempotency_key"] = json!("render-1");
    (tmp, state, args)
}

#[test]
fn regression_render_queue() {
    let (_tmp, state, args) = render_fixture();
    state.active_media_tasks.store(4, Ordering::Release);
    let refused = call(&state, "studio_media_tool", args.clone());
    assert_eq!(
        refused["structuredContent"]["error"],
        "media_task_queue_saturated"
    );
    state.active_media_tasks.store(0, Ordering::Release);
    let queued = call(&state, "studio_media_tool", args);
    assert_eq!(queued["structuredContent"]["created"], true, "{queued}");
}

#[test]
fn regression_render_path() {
    let (_tmp, state, args) = render_fixture();
    let slug = ProjectSlug::parse("demo-film").unwrap();
    let dir = state
        .vault
        .project_dir(&slug)
        .join("sandboxes/remotion-main");
    std::fs::rename(&dir, dir.with_extension("held")).unwrap();
    let refused = call(&state, "studio_media_tool", args.clone());
    std::fs::rename(dir.with_extension("held"), &dir).unwrap();
    assert_eq!(
        refused["structuredContent"]["error"], "target_not_found",
        "{refused}"
    );
    let queued = call(&state, "studio_media_tool", args);
    assert_eq!(queued["structuredContent"]["created"], true, "{queued}");
}

#[test]
fn regression_render_default() {
    let (_tmp, mut state, mut args) = render_fixture();
    state.default_project = Some(ProjectSlug::parse("demo-film").unwrap());
    args.as_object_mut().unwrap().remove("project_slug");
    let queued = call(&state, "studio_media_tool", args);
    assert_eq!(queued["structuredContent"]["created"], true, "{queued}");
    let ledger = Ledger::open(&state.vault.ledger_path()).unwrap();
    assert_eq!(
        ledger
            .list_tasks(Some("demo-film"), None, 10)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn regression_render_retry() {
    let (_tmp, state, mut args) = render_fixture();
    let queued = call(&state, "studio_media_tool", args.clone());
    assert_eq!(queued["structuredContent"]["created"], true, "{queued}");
    let retry = call(&state, "studio_media_tool", args.clone());
    assert_eq!(retry["structuredContent"]["created"], false, "{retry}");
    assert_eq!(
        retry["structuredContent"]["task_id"],
        queued["structuredContent"]["task_id"]
    );
    args["idempotency_key"] = json!("render-2");
    let replay = call(&state, "studio_media_tool", args);
    assert_eq!(
        replay["structuredContent"]["error"],
        "human_approval_required"
    );
}
