//! Shared fixtures for the human approval gate tests.
#![allow(dead_code)]

use std::path::Path;

use serde_json::{Value, json};
use vh_core::{ClientRequestId, ProjectKind, ProjectSlug};
use vh_ledger::Ledger;
use vh_mcp::mcp2::McpServerState;
use vh_mcp::mcp2::protocol::handle_request;
use vh_vault::StudioVault;

pub fn state_with_project(tmp: &Path) -> McpServerState {
    let root = tmp.join("vault");
    std::fs::create_dir_all(root.join("Projects/Active/demo-film/sandboxes/remotion-main"))
        .unwrap();
    std::fs::create_dir_all(root.join("Projects/Active/demo-film/sandboxes/fframes-main"))
        .unwrap();
    let vault = StudioVault::new(&root);
    let mut ledger = Ledger::open(&vault.ledger_path()).unwrap();
    ledger
        .create_project(
            &ProjectSlug::parse("demo-film").unwrap(),
            "Demo Film",
            ProjectKind::Hybrid,
            "Projects/Active/demo-film",
            &ClientRequestId::generate(),
        )
        .unwrap();
    McpServerState::new_for_vault(vault)
}

#[allow(clippy::needless_pass_by_value)] // call sites build the arguments inline with json!
pub fn call(state: &McpServerState, tool: &str, arguments: Value) -> Value {
    let resp = handle_request(
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments }
        }),
        None,
        state,
    )
    .expect("response");
    let mut result = resp["result"].clone();
    // Error results carry their JSON in content[0].text; expose it as structuredContent.
    if result.get("structuredContent").is_none()
        && let Some(text) = result["content"][0]["text"].as_str()
        && let Ok(parsed) = serde_json::from_str::<Value>(text)
    {
        result["structuredContent"] = parsed;
    }
    result
}

