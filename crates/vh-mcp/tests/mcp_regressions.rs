mod gate_support;
use gate_support::{call, state_with_project};
use serde_json::{Value, json};
use vh_ledger::{CreateTaskParams, Ledger};
use vh_mcp::mcp2::{McpServerState, handle_request};

fn task(state: &McpServerState, key: &str) -> String {
    Ledger::open(&state.vault.ledger_path())
        .unwrap()
        .create_or_get_task(&CreateTaskParams {
            idempotency_key: key.into(),
            workspace_slug: "demo-film".into(),
            kind: "media.render".into(),
            current_step: "queued".into(),
            ttl_ms: 60000,
        })
        .unwrap()
        .0
        .task_id
}

#[test]
fn regression_wait() {
    let tmp = tempfile::tempdir().unwrap();
    let s = state_with_project(tmp.path());
    let id = task(&s, "wait");
    call(&s, "studio_task", json!({"action":"cancel","task_id":id}));
    let r = call(
        &s,
        "studio_task",
        json!({"action":"wait","task_id":id,"timeout_ms":1250}),
    );
    assert_eq!(r["structuredContent"]["effective_timeout_s"], 1.25, "{r}");
}

#[test]
fn regression_chat_slug() {
    let tmp = tempfile::tempdir().unwrap();
    let s = state_with_project(tmp.path());
    let r = call(
        &s,
        "studio_chat",
        json!({"action":"post_message","project_slug":"bad/slug","body":"test"}),
    );
    assert_eq!(
        r["structuredContent"]["error"], "invalid_project_slug",
        "{r}"
    );
}

#[test]
fn regression_citations() {
    let tmp = tempfile::tempdir().unwrap();
    let s = state_with_project(tmp.path());
    for (path, frag) in [("wiki/hot.md", ""), ("Skills/demo/SKILL.md", "#slug")] {
        let file = s.vault.root().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "citation").unwrap();
        let uri = format!("vault://{path}{frag}");
        let r = handle_request(
            &json!({"jsonrpc":"2.0","id":1,"method":"resources/read","params":{"uri":uri}}),
            None,
            &s,
        )
        .unwrap();
        assert_eq!(r["result"]["contents"][0]["text"], "citation", "{r}");
        assert_eq!(r["result"]["contents"][0]["uri"], uri);
    }
    std::fs::write(s.vault.root().join("secret.md"), "private").unwrap();
    std::fs::write(
        s.vault.root().join("Projects/Active/demo-film/private.md"),
        "private",
    )
    .unwrap();
    for uri in [
        "vault://wiki/../secret.md#slug",
        "vault://Skills/%2e%2e/secret.md",
        "vault://Projects/Active/demo-film/private.md",
    ] {
        assert!(vh_mcp::mcp2::catalog::read_resource(&s, uri).is_err());
    }
}

#[test]
fn regression_manifest() {
    let m: Value = serde_json::from_str(include_str!("../server.json")).unwrap();
    let cmd =
        m["_meta"]["io.modelcontextprotocol.registry/publisher-provided"]["httpLoopbackCommand"]
            .as_str()
            .unwrap();
    assert!(cmd.contains("CLIPNIC_MCP_HTTP_TOKEN"), "{cmd}");
    assert!(!m["description"].as_str().unwrap().contains("MRTR"));
    assert_eq!(m["version"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn regression_redo() {
    let tmp = tempfile::tempdir().unwrap();
    let s = state_with_project(tmp.path());
    let r = call(
        &s,
        "studio_timeline",
        json!({"action":"redo","project_slug":"demo-film","expected_revision":42}),
    );
    assert_eq!(r["structuredContent"]["error"], "revision_conflict", "{r}");
    assert_eq!(r["structuredContent"]["action"], "redo");
}

#[cfg(unix)]
#[test]
fn regression_standalone_events() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use vh_core::StudioEvent::*;
    use vh_mcp::{StudioEventBus, bind_secure_socket, serve_one_connection_with_bus};
    let tmp = tempfile::tempdir().unwrap();
    let mut s = state_with_project(tmp.path());
    s.sock_path = tmp.path().join("s");
    let listener = bind_secure_socket(&s.sock_path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let bus = StudioEventBus::new();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !stop.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
                if let Ok((stream, _)) = listener.accept() {
                    serve_one_connection_with_bus(stream, &s.vault, Some(&bus)).unwrap();
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
        });
        let run = |name, mut args: Value| {
            args["project_slug"] = json!("demo-film");
            call(&s, name, args)
        };
        run(
            "studio_project",
            json!({"action":"plan_upsert","scenes":[]}),
        );
        run(
            "studio_quality_gate",
            json!({"action":"submit_critic_verdict","status":"revise"}),
        );
        run(
            "studio_chat",
            json!({"action":"ask_user","question":"Ready?"}),
        );
        let a = run(
            "studio_approval",
            json!({"action":"request","action_class":"spend","target":"demo","cost_ceiling":"$1"}),
        );
        run(
            "studio_approval",
            json!({"action":"decide","approval_id":a["structuredContent"]["approval_id"],"decision":"denied"}),
        );
        let id = task(&s, "tool");
        let rpc = task(&s, "rpc");
        for action in ["resume", "cancel"] {
            call(&s, "studio_task", json!({"action":action,"task_id":id}));
            handle_request(
                &json!({"jsonrpc":"2.0","id":1,"method":format!("tasks/{action}"),"params":{"taskId":rpc}}),
                None,
                &s,
            );
        }
        stop.store(true, Ordering::Release);
    });
    let events = bus.events_since(0);
    assert!(
        matches!(
            events.as_slice(),
            [
                PlanUpdated { .. },
                CriticVerdictRecorded { .. },
                QuestionAsked { .. },
                ApprovalDecided { .. },
                ApprovalDecided { .. },
                TaskEvent { .. },
                TaskEvent { .. },
                TaskEvent { .. },
                TaskEvent { .. }
            ]
        ),
        "{events:?}"
    );
}

fn suggestion(extra: &Value) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let s = state_with_project(tmp.path());
    let op = vh_timeline::TimelineOp::SetMarker {
        marker: vh_timeline::TimelineMarker {
            marker_id: "one".into(),
            timeline_ms: 1,
            label: "one".into(),
        },
    };
    let stage = call(
        &s,
        "studio_timeline_suggest",
        json!({"action":"stage","project_slug":"demo-film","ops":[op]}),
    );
    assert_eq!(stage["isError"], false, "{stage}");
    let mut args = json!({"action":"apply","project_slug":"demo-film","batch_id":stage["structuredContent"]["batch_id"]});
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    handle_request(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"studio_timeline_suggest","arguments":args}}),None,&s).unwrap()
}

#[test]
fn regression_suggestion_conflict() {
    let r = &suggestion(&json!({"expected_revision":42}))["result"];
    assert_eq!(r["structuredContent"]["error"], "revision_conflict", "{r}");
    assert_eq!(r["structuredContent"]["action"], "apply");
}

#[test]
fn regression_suggestion_negative() {
    let r = suggestion(&json!({"accepted_indices":[0,-1]}));
    assert_eq!(r["error"]["code"], -32602, "{r}");
}
