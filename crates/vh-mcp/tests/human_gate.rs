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
            "target": "voice-over:demo-film",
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
            "target": "voice-over:demo-film",
            "cost_ceiling": "$2.00"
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

/// The request must cover the shot as it is now, exactly as the paid call checks it.
#[test]
fn a_spend_request_over_mcp_is_bound_to_the_shot() {
    // In a process of its own, where the video model counts as still running.
    if std::env::var_os("CLIPNIC_TEST_VEO_IN_SERVICE").is_none() {
        let name = "a_spend_request_over_mcp_is_bound_to_the_shot";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("CLIPNIC_TEST_VEO_IN_SERVICE", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_project(tmp.path());
    let slug = ProjectSlug::parse("demo-film").unwrap();
    let project = state.vault.project_dir(&slug);
    let path = vh_codefilm::init_flow_manifest(&project, "Demo", &[]).unwrap();
    let manifest: vh_codefilm::FlowProjectManifest =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let shot = &manifest.shots[0];
    let target = format!("flow:demo-film:{}", shot.shot_id);
    let result = call(
        &state,
        "studio_approval",
        json!({
            "action": "request",
            "project_slug": "demo-film",
            "action_class": "spend",
            "target": target,
            "cost_ceiling": "$2.00"
        }),
    );
    let id = result["structuredContent"]["approval_id"].as_str().unwrap();
    let ledger = Ledger::open(&state.vault.ledger_path()).unwrap();
    assert_eq!(
        ledger.get_approval(id).unwrap().unwrap().action_hash,
        vh_codefilm::flow_shot_action_hash(&slug, &target, shot).unwrap()
    );
}

/// Nobody is asked to approve a cost for a video that cannot be made.
#[test]
fn a_flow_shot_cannot_be_put_up_for_approval_while_the_model_is_shut_down() {
    let Some(why) = vh_core::paid_video::why_off() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_project(tmp.path());
    let slug = ProjectSlug::parse("demo-film").unwrap();
    vh_codefilm::init_flow_manifest(&state.vault.project_dir(&slug), "Demo", &[]).unwrap();
    for target in ["shot-01", "flow:demo-film:shot-01"] {
        let result = call(
            &state,
            "studio_approval",
            json!({
                "action": "request",
                "project_slug": "demo-film",
                "action_class": "spend",
                "target": target,
                "cost_ceiling": "$2.00"
            }),
        );
        assert_eq!(result["isError"], json!(true), "{result}");
        let reason = result["structuredContent"]["reason"].as_str().unwrap();
        assert!(reason.starts_with(&why), "{reason}");
    }
    let ledger = Ledger::open(&state.vault.ledger_path()).unwrap();
    assert!(ledger.list_approvals(&slug).unwrap().is_empty(), "nothing reaches the person");
}

#[test]
fn spend_requests_must_state_a_cost() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_project(tmp.path());
    let mut args = json!({
        "action": "request",
        "project_slug": "demo-film",
        "action_class": "spend",
        "target": "voice-over:demo-film"
    });
    let missing = call(&state, "studio_approval", args.clone());
    assert_eq!(missing["isError"], json!(true), "{missing}");
    assert_eq!(
        missing["structuredContent"]["error"],
        json!("missing_cost_ceiling")
    );
    args["cost_ceiling"] = json!("  ");
    let blank = call(&state, "studio_approval", args.clone());
    assert_eq!(blank["isError"], json!(true), "{blank}");
    let ledger = Ledger::open(&state.vault.ledger_path()).unwrap();
    assert!(
        ledger
            .list_approvals(&ProjectSlug::parse("demo-film").unwrap())
            .unwrap()
            .is_empty(),
        "nothing reaches the person"
    );
    // Actions that cost nothing keep their default.
    args["action_class"] = json!("publish");
    args.as_object_mut().unwrap().remove("cost_ceiling");
    let publish = call(&state, "studio_approval", args);
    assert_eq!(publish["isError"], json!(false), "{publish}");
    assert_eq!(
        publish["structuredContent"]["approval"]["cost_ceiling"],
        json!("$0")
    );
}
