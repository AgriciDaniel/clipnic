//! Integrated MCP 2.0 (2026-07-28) server library for Clipnic.
//!
//! Provides a pure stateless JSON-RPC 2.0 dispatcher with dual-stack legacy
//! `initialize` compatibility (`--strict-v2` disables it under SEP-2575),
//! native `io.modelcontextprotocol/skills` (SEP-2640), native
//! `io.modelcontextprotocol/tasks` (SEP-2663), fail-closed extension
//! negotiation, Two-Partition Brainstein RAG enforcement, SEP-2567 signed
//! MRTR approvals, STDIO oversized-line smuggling protection, and hardened
//! loopback-only Streamable HTTP transport.

pub mod catalog;
pub mod protocol;
pub mod tools;
pub mod transport;

pub use protocol::{handle_raw_json, handle_request};
pub use transport::{McpHttpHandle, McpHttpServer, serve_http, serve_stdio, serve_stdio_with_io};

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vh_core::ProjectSlug;
use vh_ledger::MrtrSigner;
use vh_vault::StudioVault;

use crate::{StudioEventBus, default_socket_path};

pub const PROTOCOL_VERSION: &str = "2026-07-28";
pub const LEGACY_PROTOCOL_VERSIONS: &[&str] = &[
    "2026-07-28",
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];
pub const JSON_SCHEMA_2020_12: &str = "https://json-schema.org/draft/2020-12/schema";
pub const SERVER_NAME: &str = "clipnic";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const MAX_BODY_BYTES: usize = 262_144;
pub const MAX_RESOURCE_BYTES: usize = 524_288;
pub const MAX_REQUIRED_EXTENSIONS: usize = 16;
pub const MAX_CONCURRENT_HTTP_REQUESTS: usize = 8;
pub const MAX_CONCURRENT_HTTP_CONNECTIONS: usize = 16;
pub const MAX_CONCURRENT_HTTP_LONG_POLLS: usize = 3;
pub const MAX_CONCURRENT_MEDIA_TASKS: usize = 4;
pub const DEFAULT_HTTP_DEADLINE_MS: u64 = 5_000;
pub const HEALTH_CACHE_TTL: Duration = Duration::from_secs(5);
pub const TOOLS_CACHE_TTL_MS: u64 = 300_000;

pub const EXT_SKILLS: &str = "io.modelcontextprotocol/skills";
pub const EXT_TASKS: &str = "io.modelcontextprotocol/tasks";
pub const EXT_APPS: &str = "io.modelcontextprotocol/apps";

/// Supported transport mode for the Clipnic MCP 2.0 server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTransport {
    Stdio,
    Http,
}

/// Configuration shared by both the standalone `clipnic-mcp` binary and `clipnic mcp`.
#[derive(Debug, Clone)]
pub struct McpServerConfig {
    pub transport: McpTransport,
    pub host: String,
    pub port: u16,
    pub strict_v2: bool,
    pub auth_token: Option<String>,
    /// Lets the HTTP transport start without a Bearer token. Off by default.
    pub allow_unauthenticated_http: bool,
    pub vault_root: PathBuf,
    pub default_project: Option<ProjectSlug>,
    pub sock_path: PathBuf,
    pub http_deadline_ms: u64,
    pub bus: Option<StudioEventBus>,
}

/// Shown when the HTTP transport would start without a token.
pub const HTTP_TOKEN_REQUIRED: &str = "the MCP HTTP transport needs a Bearer token: set \
    CLIPNIC_MCP_HTTP_TOKEN or pass --auth-token (pass --insecure-no-auth to run without one)";

/// Refuses an HTTP transport with no token unless the opt-out was given explicitly.
pub fn check_http_auth(cfg: &McpServerConfig) -> anyhow::Result<()> {
    if cfg.transport == McpTransport::Http
        && cfg.auth_token.is_none()
        && !cfg.allow_unauthenticated_http
    {
        anyhow::bail!(HTTP_TOKEN_REQUIRED);
    }
    Ok(())
}

impl Default for McpServerConfig {
    fn default() -> Self {
        let vault_root = vh_core::compat::var_os("CLIPNIC_VAULT")
            .map_or_else(|| PathBuf::from("studio-vault"), PathBuf::from);
        let auth_token = vh_core::compat::var("CLIPNIC_MCP_HTTP_TOKEN")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let default_project = vh_core::compat::var("CLIPNIC_PROJECT")
            .ok()
            .and_then(|s| ProjectSlug::parse(s.trim()).ok());
        Self {
            transport: McpTransport::Stdio,
            host: "127.0.0.1".to_owned(),
            port: 8765,
            strict_v2: false,
            auth_token,
            allow_unauthenticated_http: false,
            vault_root,
            default_project,
            sock_path: default_socket_path(),
            http_deadline_ms: DEFAULT_HTTP_DEADLINE_MS,
            bus: None,
        }
    }
}

/// Compact handle stored in memory for inspected or extracted media artifacts.
///
/// Exposed via `media://<media_id>/probe` without ever stuffing base64 bytes
/// or absolute host paths into MCP responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaHandleRecord {
    pub media_id: String,
    pub project_slug: Option<String>,
    pub rel_path: String,
    pub output_rel_path: Option<String>,
    pub kind: String,
    pub duration_ms: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub sha256: Option<String>,
    pub probe: Value,
    pub created_at: String,
}

/// Shared runtime state for the stateless MCP 2.0 dispatcher and transports.
pub struct McpServerState {
    pub vault: StudioVault,
    pub default_project: Option<ProjectSlug>,
    pub sock_path: PathBuf,
    pub strict_v2: bool,
    pub auth_token: Option<String>,
    pub http_deadline_ms: u64,
    pub bus: Option<StudioEventBus>,
    pub signer: Arc<MrtrSigner>,
    pub media_handles: Mutex<BTreeMap<String, MediaHandleRecord>>,
    pub active_http_requests: AtomicUsize,
    pub active_http_connections: AtomicUsize,
    pub active_http_long_polls: AtomicUsize,
    pub active_media_tasks: Arc<AtomicUsize>,
    pub shutting_down: Arc<AtomicBool>,
    pub health_cache: Mutex<Option<(Instant, Value)>>,
    pub rag_cache_dir: Option<PathBuf>,
}

impl Drop for McpServerState {
    fn drop(&mut self) {
        self.shutting_down.store(true, Ordering::Release);
    }
}

fn sync_capability_routes_best_effort(vault: &StudioVault) {
    let root = vault.root();
    if root.is_dir()
        && (root.join("Skills").is_dir()
            || root.join("Workflows").is_dir()
            || vault.ledger_path().exists())
        && let Ok(mut ledger) = vh_ledger::Ledger::open(&vault.ledger_path())
    {
        let _ = ledger.sync_capability_routes_from_vault(root);
    }
}

impl McpServerState {
    /// Constructs a server state from `McpServerConfig`, loading or creating a
    /// persistent vault MRTR HMAC key when the vault directory exists.
    pub fn from_config(cfg: &McpServerConfig) -> Self {
        let vault = StudioVault::new(cfg.vault_root.clone());
        let signer = if vault.root().is_dir() {
            MrtrSigner::load_or_create_for_vault(vault.root())
                .unwrap_or_else(|_| MrtrSigner::ephemeral())
        } else {
            MrtrSigner::ephemeral()
        };
        sync_capability_routes_best_effort(&vault);
        Self {
            vault,
            default_project: cfg.default_project.clone(),
            sock_path: cfg.sock_path.clone(),
            strict_v2: cfg.strict_v2,
            auth_token: cfg.auth_token.clone(),
            http_deadline_ms: cfg.http_deadline_ms,
            bus: cfg.bus.clone(),
            signer: Arc::new(signer),
            media_handles: Mutex::new(BTreeMap::new()),
            active_http_requests: AtomicUsize::new(0),
            active_http_connections: AtomicUsize::new(0),
            active_http_long_polls: AtomicUsize::new(0),
            active_media_tasks: Arc::new(AtomicUsize::new(0)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            health_cache: Mutex::new(None),
            rag_cache_dir: None,
        }
    }

    /// Convenience constructor for tests and embedded callers targeting `vault`.
    pub fn new_for_vault(vault: StudioVault) -> Self {
        let signer = if vault.root().is_dir() {
            MrtrSigner::load_or_create_for_vault(vault.root())
                .unwrap_or_else(|_| MrtrSigner::ephemeral())
        } else {
            MrtrSigner::ephemeral()
        };
        sync_capability_routes_best_effort(&vault);
        Self {
            vault,
            default_project: None,
            sock_path: PathBuf::from("/nonexistent/clipnic-mcp-unused.sock"),
            strict_v2: false,
            auth_token: None,
            http_deadline_ms: DEFAULT_HTTP_DEADLINE_MS,
            bus: None,
            signer: Arc::new(signer),
            media_handles: Mutex::new(BTreeMap::new()),
            active_http_requests: AtomicUsize::new(0),
            active_http_connections: AtomicUsize::new(0),
            active_http_long_polls: AtomicUsize::new(0),
            active_media_tasks: Arc::new(AtomicUsize::new(0)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            health_cache: Mutex::new(None),
            rag_cache_dir: None,
        }
    }

    /// Registers a media handle in the in-memory registry and returns its `media_id`.
    pub fn register_media_handle(&self, rec: MediaHandleRecord) -> String {
        let id = rec.media_id.clone();
        if let Ok(mut guard) = self.media_handles.lock() {
            guard.insert(id.clone(), rec);
        }
        id
    }

    /// Looks up a registered media handle by `media_id`.
    pub fn get_media_handle(&self, id: &str) -> Option<MediaHandleRecord> {
        self.media_handles
            .lock()
            .ok()
            .and_then(|guard| guard.get(id).cloned())
    }

    /// Lists all registered media handles in deterministic `media_id` order.
    pub fn list_media_handles(&self) -> Vec<MediaHandleRecord> {
        self.media_handles
            .lock()
            .map_or_else(|_| Vec::new(), |guard| guard.values().cloned().collect())
    }

    /// Computes or returns a 5-second TTL cached vault health report without leaking host paths.
    pub fn get_cached_health(&self) -> Value {
        let now = Instant::now();
        if let Ok(guard) = self.health_cache.lock()
            && let Some((ts, ref cached)) = *guard
            && now.duration_since(ts) < HEALTH_CACHE_TTL
        {
            return cached.clone();
        }

        let computed = match self.vault.brain_health() {
            Ok(report) => json!({
                "ok": true,
                "has_codex": report.has_codex,
                "has_hot_cache": report.has_hot_cache,
                "has_index": report.has_index,
                "has_source_ledger": report.has_source_ledger,
                "has_evals": report.has_evals,
                "has_brain_mcp": report.has_brain_mcp,
                "agent_count": report.agent_count,
                "skill_count": report.skill_count,
                "workflow_count": report.workflow_count,
                "wiki_note_count": report.wiki_note_count,
                "source_count": report.source_count,
                "broken_paths_count": report.broken_paths.len(),
                "broken_paths": report.broken_paths,
            }),
            Err(_) => json!({
                "ok": false,
                "error": "vault_health_unavailable",
            }),
        };

        if let Ok(mut guard) = self.health_cache.lock() {
            *guard = Some((Instant::now(), computed.clone()));
        }
        computed
    }

    /// Returns the effective disposable RAG cache directory for this server state.
    pub fn effective_rag_cache_dir(&self) -> PathBuf {
        self.rag_cache_dir
            .clone()
            .unwrap_or_else(vh_vault::default_rag_cache_dir)
    }
}

/// Runs the MCP 2.0 server using the selected transport (`stdio` or loopback `http`).
pub fn run_server(cfg: &McpServerConfig) -> anyhow::Result<()> {
    check_http_auth(cfg)?;
    let state = Arc::new(McpServerState::from_config(cfg));
    match cfg.transport {
        McpTransport::Stdio => {
            serve_stdio(&state)?;
            Ok(())
        }
        McpTransport::Http => serve_http(&cfg.host, cfg.port, state),
    }
}
