//! Every action of `studio_media_tool`, with the subcommands that need a run-code approval granted
//! in the Clipnic window. A new action fails this test until someone decides. The comments give
//! the reason for an empty list; only the gate itself is tested here.

mod gate_support;

use std::collections::BTreeSet;

use gate_support::{call, state_with_project};
use serde_json::{Value, json};
use vh_mcp::mcp2::protocol::handle_request;

const ASKS_FOR: &[(&str, &[&str])] = &[
    ("remotion", &["preview", "render"]),
    // `preview` draws a contact sheet with ffmpeg and never builds the project.
    ("fframes", &["render"]),
    // These run project pages and scripts inside the sandbox. `huashu_design ref_board` and, when
    // the person starts Clipnic with CLIPNIC_DARWIN_ALLOW_NETWORK=1, `darwin screenshot` go
    // online outside it.
    ("huashu", &[]),
    ("huashu_art", &[]),
    ("huashu_design", &[]),
    ("huashu_motion", &[]),
    ("darwin", &[]),
    ("nuwa", &[]),
    // Scripts are data for a pinned engine without file access by default.
    ("sculta", &[]),
    // These only read or write media, text and storyboards with programs Clipnic chose.
    ("caption_qc", &[]),
    ("earshot", &[]),
    ("hybrid_director", &[]),
    ("open_archive_search", &[]),
    ("polish", &[]),
    ("probe", &[]),
    ("render", &[]),
    ("rough_cut", &[]),
    ("transcribe", &[]),
    ("transcript_mine", &[]),
];

#[test]
fn every_media_action_is_decided_and_the_gate_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let state = state_with_project(tmp.path());
    let listed = handle_request(
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        None,
        &state,
    )
    .unwrap();
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "studio_media_tool")
        .unwrap();
    let offered: BTreeSet<&str> = tool["inputSchema"]["properties"]["action"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let decided: BTreeSet<&str> = ASKS_FOR.iter().map(|(name, _)| *name).collect();
    assert_eq!(offered, decided);

    for (action, subcommands) in ASKS_FOR {
        for sub in *subcommands {
            let refused = call(
                &state,
                "studio_media_tool",
                json!({
                    "action": action, "subcommand": sub, "project_slug": "demo-film",
                    "rel_path": format!("sandboxes/{action}-main")
                }),
            );
            assert_eq!(
                refused["structuredContent"]["error"],
                json!("human_approval_required"),
                "{action} {sub}: {refused}"
            );
        }
    }
}
