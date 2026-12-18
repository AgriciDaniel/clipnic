//! M3: Google AI keys and the MCP HTTP token never reach spawned agents.

#[test]
fn m3_google_ai_key_and_mcp_token_are_scrubbed() {
    for key in [
        "GOOGLE_AI_API_KEY",
        "CLIPNIC_MCP_HTTP_TOKEN",
        "VH_MCP_HTTP_TOKEN",
        "google_ai_api_key",
    ] {
        assert!(vh_runtime::is_scrubbed_env_key(key), "{key} must be scrubbed");
    }
    assert!(!vh_runtime::is_scrubbed_env_key("LANG"));
}
