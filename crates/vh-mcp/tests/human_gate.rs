//! H1 and H2 over MCP: an MCP caller can ask for approval, but never receives a token it can
//! submit itself, cannot grant an approval, and cannot run project code without a
//! human-granted `run-code` approval.

mod gate_support;

use gate_support::{call, state_with_project};
use serde_json::{Map, Value, json};
use vh_core::{ApprovalDecision, ProjectSlug};
use vh_ledger::{Ledger, MrtrPayload};
use vh_mcp::mcp2::McpServerState;

fn approval_status(state: &McpServerState, id: &str) -> ApprovalDecision {
    let ledger = Ledger::open(&state.vault.ledger_path()).unwrap();
    ledger
        .list_approvals(&ProjectSlug::parse("demo-film").unwrap())
        .unwrap()
        .into_iter()
        .find(|a| a.approval_id == id)
        .expect("approval exists")
        .human_decision
}

#[test]
fn h1_approval_request_returns_no_submittable_token() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_project(tmp.path());
    let result = call(
        &state,
        "studio_approval",
        json!({
            "action": "request",
            "project_slug": "demo-film",
            "action_class": "spend",
            "target": "flow:demo-film:s1",
            "cost_ceiling": "$2.00"
        }),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    let sc: &Map<String, Value> = result["structuredContent"].as_object().unwrap();
    assert!(
        !sc.contains_key("requestState"),
        "MCP caller must not receive a token it can submit: {result}"
    );
    let blob = result.to_string();
    assert!(!blob.contains("\"v2."), "no signed MRTR token anywhere in the result");
    let id = sc["approval_id"].as_str().unwrap();
    assert_eq!(approval_status(&state, id), ApprovalDecision::Pending);
}

#[test]
fn h1_mcp_decide_cannot_grant_even_with_server_signed_token() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_project(tmp.path());
    let result = call(
        &state,
        "studio_approval",
        json!({
            "action": "request",
            "project_slug": "demo-film",
            "action_class": "spend",
            "target": "flow:demo-film:s1"
        }),
    );
    let id = result["structuredContent"]["approval_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Even a token the server itself signed (for example one read off disk by an agent) must
    // not let an MCP caller grant the approval.
    let now = jiff::Timestamp::now().as_millisecond();
    let token = state
        .signer
        .sign(&MrtrPayload {
            jti: format!("jti-{}", ulid::Ulid::new()),
            workspace: "demo-film".to_owned(),
            op: "studio_approval.decide".to_owned(),
            mutating: true,
            iat_ms: now,
            exp_ms: now + 60_000,
            state: json!({ "approval_id": id }),
        })
        .unwrap();
    for action in ["decide", "submit"] {
        let decided = call(
            &state,
            "studio_approval",
            json!({
                "action": action,
                "project_slug": "demo-film",
                "approval_id": id,
                "request_state": token,
                "decision": "approved"
            }),
        );
        assert_eq!(decided["isError"], json!(true), "{action}: {decided}");
        assert_eq!(
            decided["structuredContent"]["error"],
            json!("approval_requires_human_in_clipnic_ui"),
            "{decided}"
        );
    }
    assert_eq!(approval_status(&state, &id), ApprovalDecision::Pending);
}

#[test]
fn h2_mcp_code_running_renders_require_human_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_project(tmp.path());
    for (action, sub, rel) in [
        ("remotion", "render", "sandboxes/remotion-main"),
        ("remotion", "preview", "sandboxes/remotion-main"),
        ("fframes", "render", "sandboxes/fframes-main"),
    ] {
        let target = format!("{action}:{sub}:{rel}");
        // No approval at all.
        let bare = call(
            &state,
            "studio_media_tool",
            json!({ "action": action, "subcommand": sub, "project_slug": "demo-film", "rel_path": rel }),
        );
        assert_eq!(bare["isError"], json!(true), "{target}: {bare}");
        assert_eq!(
            bare["structuredContent"]["error"],
            json!("human_approval_required"),
            "{target}: {bare}"
        );
        assert_eq!(bare["structuredContent"]["target"], json!(target));

        // An approval the agent requested itself is still pending, so it is refused too.
        let req = call(
            &state,
            "studio_approval",
            json!({
                "action": "request",
                "project_slug": "demo-film",
                "action_class": "run-code",
                "target": target
            }),
        );
        assert_eq!(req["isError"], json!(false), "{req}");
        let id = req["structuredContent"]["approval_id"].as_str().unwrap();
        let pending = call(
            &state,
            "studio_media_tool",
            json!({
                "action": action,
                "subcommand": sub,
                "project_slug": "demo-film",
                "rel_path": rel,
                "approval_id": id
            }),
        );
        assert_eq!(pending["isError"], json!(true), "{target}: {pending}");
        assert_eq!(
            pending["structuredContent"]["error"],
            json!("human_approval_required")
        );
    }
}
