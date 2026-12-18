use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, ValueEnum};
use vh_core::ProjectSlug;
use vh_mcp::default_socket_path;
use vh_mcp::mcp2::{DEFAULT_HTTP_DEADLINE_MS, McpServerConfig, McpTransport, run_server};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TransportArg {
    Stdio,
    Http,
}

#[derive(Debug, Parser)]
#[command(
    name = "clipnic-mcp",
    display_name = "Clipnic",
    version,
    about = "Clipnic stateless MCP 2.0 (2026-07-28) server over STDIO or loopback Streamable HTTP."
)]
struct Cli {
    /// Transport mode (`stdio` or loopback `http`).
    #[arg(long, value_enum, default_value_t = TransportArg::Stdio)]
    transport: TransportArg,

    /// Loopback bind host for HTTP mode (`127.0.0.1` or `::1` only).
    #[arg(long, default_value = "127.0.0.1")]
    host: String,

    /// Loopback TCP port for HTTP mode.
    #[arg(long, default_value_t = 8765)]
    port: u16,

    /// Reject legacy `initialize` requests under SEP-2575 instead of bridging statelessly.
    #[arg(long, default_value_t = false)]
    strict_v2: bool,

    /// Bearer token required on HTTP requests. HTTP mode will not start without one unless
    /// `--insecure-no-auth` is given.
    #[arg(long, env = vh_core::compat::env_key("CLIPNIC_MCP_HTTP_TOKEN"))]
    auth_token: Option<String>,
    /// Run the HTTP transport without a token. Any local program can then call the tools.
    #[arg(long, default_value_t = false)]
    insecure_no_auth: bool,

    /// Path to the Clipnic studio vault root.
    #[arg(long, env = vh_core::compat::env_key("CLIPNIC_VAULT"), default_value = "studio-vault")]
    vault: PathBuf,

    /// Optional default project slug for scoped MCP sessions.
    #[arg(long, env = vh_core::compat::env_key("CLIPNIC_PROJECT"))]
    project: Option<String>,
}

fn main() -> Result<()> {
    vh_core::fs::ignore_file_size_signal();
    let cli = Cli::parse();
    vh_core::failure::log_atomic_saves_to(&cli.vault, "mcp");
    run(cli)
}

fn run(cli: Cli) -> Result<()> {
    let default_project = match cli
        .project
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(
            ProjectSlug::parse(raw)
                .with_context(|| format!("invalid --project slug '{raw}'"))?,
        ),
        None => None,
    };
    let cfg = McpServerConfig {
        transport: match cli.transport {
            TransportArg::Stdio => McpTransport::Stdio,
            TransportArg::Http => McpTransport::Http,
        },
        host: cli.host,
        port: cli.port,
        strict_v2: cli.strict_v2,
        auth_token: cli
            .auth_token
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        allow_unauthenticated_http: cli.insecure_no_auth,
        vault_root: cli.vault,
        default_project,
        sock_path: default_socket_path(),
        http_deadline_ms: DEFAULT_HTTP_DEADLINE_MS,
        bus: None,
    };
    run_server(&cfg)
        .inspect_err(|_| vh_core::failure::record(&cfg.vault_root, "mcp", "server", None))
}

#[test]
fn rejected_transport_logs_no_token() {
    let root = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from([
        "clipnic-mcp",
        "--vault",
        root.path().to_str().unwrap(),
        "--transport",
        "http",
        "--host",
        "0.0.0.0",
        "--auth-token",
        "private-token",
    ]);
    assert!(run(cli).is_err());
    let raw = std::fs::read_to_string(root.path().join("_system/logs/failures.jsonl")).unwrap();
    assert!(!raw.contains("private-token"));
    let entry: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(entry["source"], "mcp");
    assert_eq!(entry["operation"], "server");
}
