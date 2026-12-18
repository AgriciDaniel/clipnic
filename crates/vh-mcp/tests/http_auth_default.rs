//! M2: the MCP HTTP transport must not start without a Bearer token by default.

use std::sync::mpsc;
use std::time::Duration;

use vh_mcp::mcp2::{McpServerConfig, McpTransport, run_server};

#[test]
fn m2_http_transport_refuses_to_start_without_a_token() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("free port")
        .port();
    let cfg = McpServerConfig {
        transport: McpTransport::Http,
        host: "127.0.0.1".to_owned(),
        port,
        auth_token: None,
        vault_root: tmp.path().join("vault"),
        sock_path: tmp.path().join("unused.sock"),
        ..McpServerConfig::default()
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(run_server(&cfg).map_err(|e| e.to_string()));
    });
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Err(msg)) => assert!(msg.contains("token"), "unclear refusal: {msg}"),
        Ok(Ok(())) => panic!("server returned Ok without a token"),
        Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => {
            panic!("HTTP server started and kept serving without a token")
        }
    }
}

#[test]
fn m2_http_transport_with_a_token_passes_the_auth_check() {
    let cfg = McpServerConfig {
        transport: McpTransport::Http,
        auth_token: Some("t0ken".to_owned()),
        ..McpServerConfig::default()
    };
    vh_mcp::mcp2::check_http_auth(&cfg).expect("token configured");
    let stdio = McpServerConfig {
        transport: McpTransport::Stdio,
        auth_token: None,
        ..McpServerConfig::default()
    };
    vh_mcp::mcp2::check_http_auth(&stdio).expect("stdio needs no token");
    let opted_out = McpServerConfig {
        transport: McpTransport::Http,
        auth_token: None,
        allow_unauthenticated_http: true,
        ..McpServerConfig::default()
    };
    vh_mcp::mcp2::check_http_auth(&opted_out).expect("explicit opt-out");
}
