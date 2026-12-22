//! Studio, MCP 2.0 server, app IPC, Brainstein vault/RAG/graph/lint/eval/audit,
//! skills/workflows/agents, chat, Laya, project/plan/packaging/files/rights,
//! review/annotation/critic/scorecard/task/approval/verify/deliver/doctor/route/design handlers.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use vh_codefilm::{
    EngineRouter, FFramesAdapter, ProductionIntent, Remotion21stAdapter, RenderAdapter,
    ScultaAdapter, flow_doctor,
};
use vh_core::{
    ActionClass, AgentId, AnnotationStatus, ApprovalDecision, ArtifactHash, ClientRequestId,
    ConfinedPath, ConversationId, CriticStatus, CriticVerdict, EngineKind, ExecutionMode,
    FrameAnnotation, IpcRequest, LifecycleStage, MessageId, MessageRole, ProjectKind, ProjectSlug,
    ReasoningEffort, ReviewVerdict, SceneCard,
};
use vh_herdr::HerdrDriver;
use vh_ledger::{Ledger, MessageStatus, NewConversationParams, NewMessageParams, TaskStatus};
use vh_mcp::mcp2::catalog::{
    build_skill_catalog, normalize_safe_rel_path, parse_claim_ledger, parse_source_ledger,
    read_regular_file_bounded, read_resource, read_skill_content, slugify,
};
use vh_mcp::mcp2::tools::clamp_wait_timeout_s;
use vh_mcp::mcp2::{
    DEFAULT_HTTP_DEADLINE_MS, MAX_RESOURCE_BYTES, McpServerConfig, McpServerState, McpTransport,
    run_server,
};
use vh_media::{GuardConfig, doctor};
use vh_runtime::laya::{
    DecisionAuthority, LayaDecisionEngine, ProposedAction, verify_authority_allowed,
};
use vh_vault::{
    ConversationMarkdownSnapshot, ConversationMarkdownTurn, LinkGraph, NeighborDirection,
    RagIndex, RagQueryOptions, StudioVault, extract_wikilink_targets,
    render_conversation_markdown,
};

use crate::{
    confine_output_path, emit_json, find_in_path, home_dir, sanitize_stem, try_ipc_notify,
    write_text_file,
};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum McpTransportArg {
    Stdio,
    Http,
}

#[derive(Debug, Args)]
pub struct McpArgs {
    /// Transport mode (`stdio` or loopback `http`).
    #[arg(long, value_enum, default_value_t = McpTransportArg::Stdio)]
    pub transport: McpTransportArg,
    /// Optional default project slug for scoped MCP sessions.
    #[arg(long, env = vh_core::compat::env_key("CLIPNIC_PROJECT"))]
    pub project: Option<String>,
    /// Loopback bind host for HTTP mode (`127.0.0.1` or `::1` only).
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,
    /// Loopback TCP port for HTTP mode.
    #[arg(long, default_value_t = 8765)]
    pub port: u16,
    /// Reject legacy `initialize` requests under SEP-2575 instead of bridging statelessly.
    #[arg(long, default_value_t = false)]
    pub strict_v2: bool,
    /// Bearer token required on HTTP requests. HTTP mode will not start without one unless
    /// `--insecure-no-auth` is given.
    #[arg(long, env = vh_core::compat::env_key("CLIPNIC_MCP_HTTP_TOKEN"))]
    pub auth_token: Option<String>,
    /// Run the HTTP transport without a token. Any local program can then call the tools.
    #[arg(long, default_value_t = false)]
    pub insecure_no_auth: bool,
}

#[derive(Subcommand)]
pub enum AppAction {
    /// Focus the running Clipnic GUI window via local Unix socket.
    Focus,
    /// Open a project inside the running Clipnic GUI window.
    #[command(name = "open-project")]
    OpenProject {
        #[arg(long)]
        slug: String,
    },
    /// Seek the GUI timeline playhead to `position_ms`.
    Seek {
        #[arg(long)]
        slug: String,
        #[arg(long = "position-ms")]
        position_ms: u64,
    },
    /// Check whether the GUI Unix socket is live and return hub status.
    Status,
}

#[derive(Subcommand)]
pub enum BrainAction {
    /// Search the Brainstein vault using the Two-Partition `RagIndex` (`search` alias supported).
    #[command(visible_alias = "search")]
    Query {
        /// Positional search query (alternative to `--query`).
        #[arg(value_name = "QUERY")]
        query_pos: Option<String>,
        /// Search query flag (alternative to positional `QUERY`).
        #[arg(long = "query", value_name = "QUERY")]
        query_flag: Option<String>,
        #[arg(long)]
        scope: Option<String>,
        #[arg(long = "include-untrusted")]
        include_untrusted: bool,
        #[arg(long, default_value_t = 8)]
        limit: usize,
        #[arg(long = "max-chars", default_value_t = 12_000)]
        max_chars: usize,
        #[arg(long = "cache-dir")]
        cache_dir: Option<PathBuf>,
    },
    /// Safely read a vault note by `vault://` URI or confined relative path.
    Read {
        #[arg(long)]
        target: String,
    },
    /// Inspect the vault wikilink graph, `PageRank` centrality, or node neighbors.
    Graph {
        #[arg(long)]
        node: Option<String>,
        #[arg(long, default_value_t = 1)]
        depth: usize,
        #[arg(long, default_value = "both")]
        direction: String,
        #[arg(long, default_value_t = 20)]
        top: usize,
    },
    /// List 1-hop or 2-hop backlinks pointing to a vault note.
    Backlinks {
        #[arg(long)]
        node: String,
        #[arg(long, default_value_t = 1)]
        depth: usize,
    },
    /// List verified entries from `references/claim-ledger.md`.
    Claims {
        #[arg(long)]
        filter: Option<String>,
    },
    /// List source entries from `references/source-ledger.json`.
    Sources {
        #[arg(long)]
        filter: Option<String>,
    },
    /// Report vault health (required indexes, counts, broken paths).
    Health,
    /// Lint vault notes for broken links, missing frontmatter, em/en dashes, and orphan notes.
    Lint,
    /// Run deterministic vault evaluation checks (or optional Python `eval_brain.py`).
    Eval {
        #[arg(long = "use-script")]
        use_script: bool,
    },
    /// Run deterministic vault audit (health, lint, claims, sources, skills coverage).
    Audit {
        #[arg(long = "use-script")]
        use_script: bool,
    },
    /// Build or refresh the disposable RAG index (full or single-file incremental).
    Reindex {
        #[arg(long)]
        file: Option<String>,
        #[arg(long = "cache-dir")]
        cache_dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum SkillsAction {
    /// List Partition A studio skills from the vault catalog.
    List,
    /// Read a skill's markdown body by name, slug, or `skill://` URI.
    Get {
        #[arg(long)]
        name: String,
    },
    /// Sync and match deterministic capability routes from the vault for a query.
    Route {
        /// Positional query (alternative to `--query`).
        #[arg(value_name = "QUERY")]
        query_pos: Option<String>,
        /// Query flag (alternative to positional `QUERY`).
        #[arg(long = "query", value_name = "QUERY")]
        query_flag: Option<String>,
        #[arg(long, default_value_t = 5)]
        limit: usize,
    },
    /// Draft a reusable `SKILL.md` template under a project's `work/skill-drafts/<name>/`.
    #[command(name = "draft-from-project")]
    DraftFromProject {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        name: String,
    },
}

#[derive(Subcommand)]
pub enum WorkflowsAction {
    /// List studio workflows from `Workflows/`.
    List,
    /// Show a single workflow by ID or title.
    Show {
        #[arg(long)]
        id: String,
    },
}

#[derive(Subcommand)]
pub enum AgentsAction {
    /// List AI Team agents from `AI Team/Agents/`.
    List,
    /// Show a single agent role contract and companion soul markdown.
    Show {
        #[arg(long)]
        id: String,
    },
}

#[derive(Subcommand)]
pub enum ChatAction {
    /// List stored studio conversations.
    List,
    /// Create a new conversation in the SQLite ledger (with optional initial message).
    New {
        #[arg(long)]
        title: String,
        #[arg(long)]
        slug: Option<String>,
        #[arg(long = "lead-agent", default_value = "nova")]
        lead_agent: String,
        #[arg(long, default_value = "agy")]
        engine: String,
        #[arg(long, default_value = "auto")]
        mode: String,
        #[arg(long, default_value = "high")]
        effort: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long = "initial-message")]
        initial_message: Option<String>,
    },
    /// Read message history for a conversation.
    History {
        #[arg(long = "conversation-id")]
        conversation_id: String,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Fork an existing conversation up to a specific message ID.
    Fork {
        #[arg(long = "conversation-id")]
        conversation_id: String,
        #[arg(long = "up-to-message-id")]
        up_to_message_id: String,
        #[arg(long)]
        title: Option<String>,
    },
    /// Render a conversation as Obsidian-ready Markdown and optionally save to disk.
    #[command(name = "export-md")]
    ExportMd {
        #[arg(long = "conversation-id")]
        conversation_id: String,
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum LayaAction {
    /// Report Laya local calibrated decision engine status and authority ceiling.
    Status,
    /// Run a calibrated decision strictly bounded by `LocalReversibleOnly` authority.
    Decide {
        #[arg(long = "proposed-action", default_value = "route-capability")]
        proposed_action: String,
        #[arg(long)]
        text: String,
        #[arg(long)]
        question: Option<String>,
        #[arg(long = "choice")]
        choices: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum ProjectAction {
    /// Create a new project in the ledger and scaffold its Obsidian view.
    New {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "recorded")]
        kind: String,
    },
    /// List all studio projects from the ledger.
    List,
    /// Show detailed ledger metadata and counts for a project.
    Show {
        #[arg(long)]
        slug: String,
    },
    /// Move a project folder safely from `Projects/Active/<slug>` to `Projects/Archived/<slug>`.
    Archive {
        #[arg(long)]
        slug: String,
    },
}

#[derive(Subcommand)]
pub enum PlanAction {
    /// List scene cards for a project.
    List {
        #[arg(long)]
        slug: String,
    },
    /// Upsert scene cards for a project from JSON string or file.
    Upsert {
        #[arg(long)]
        slug: String,
        #[arg(long = "scenes-json")]
        scenes_json: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum PackagingAction {
    /// Read confined `PACKAGING.md` for a project.
    Show {
        #[arg(long)]
        slug: String,
    },
    /// Atomically write confined `PACKAGING.md` and notify GUI if live.
    Set {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        content: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Export parsed packaging metadata (titles, chapters, raw markdown) as JSON.
    Export {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Inspect title candidates from `PACKAGING.md` (with 60-char check) or append new titles.
    Titles {
        #[arg(long)]
        slug: String,
        #[arg(long = "add")]
        add: Vec<String>,
    },
    /// Inspect and validate `YouTube` chapters from `PACKAGING.md` (or suggest from scenes/markers).
    Chapters {
        #[arg(long)]
        slug: String,
    },
    /// Validate thumbnail image(s) for `YouTube` upload readiness (< 2 MiB, valid image format).
    #[command(name = "thumb-check")]
    ThumbCheck {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        image: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum FilesAction {
    /// List confined files inside a project directory.
    List {
        #[arg(long)]
        slug: String,
    },
    /// Soft-trash a confined project file into `<project>/.trash/` (never hard-deletes).
    Trash {
        #[arg(long)]
        slug: String,
        #[arg(long = "rel-path")]
        rel_path: String,
    },
}

#[derive(Subcommand)]
pub enum RightsAction {
    /// List persisted asset rights records from `<project>/work/rights.json`.
    List {
        #[arg(long)]
        slug: String,
    },
    /// Write `<project>/ATTRIBUTIONS.md` from recorded asset rights.
    #[command(name = "export-attributions")]
    ExportAttributions {
        #[arg(long)]
        slug: String,
    },
}

#[derive(Subcommand)]
pub enum ReviewAction {
    /// List recorded reviews for a project.
    List {
        #[arg(long)]
        slug: String,
    },
    /// Record a review verdict (`pass`, `fail`, or `dissent`) on an artifact hash.
    Add {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        sha256: String,
        #[arg(long, default_value = "Scout (Verifier)")]
        role: String,
        #[arg(long)]
        verdict: String,
        #[arg(long)]
        notes: String,
    },
    /// Advance a project through the 6-stage lifecycle gate.
    Advance {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        stage: String,
        #[arg(long)]
        sha256: Option<String>,
        #[arg(long, default_value = "Human")]
        role: String,
    },
}

#[derive(Subcommand)]
pub enum AnnotationAction {
    /// List frame-accurate visual annotations for a project.
    List {
        #[arg(long)]
        slug: String,
    },
    /// Add a frame-accurate visual annotation pin to a project.
    Add {
        #[arg(long)]
        slug: String,
        #[arg(long = "frame-ms")]
        frame_ms: u64,
        #[arg(long)]
        note: String,
        #[arg(long = "x-norm", default_value_t = 0.5)]
        x_norm: f32,
        #[arg(long = "y-norm", default_value_t = 0.5)]
        y_norm: f32,
        #[arg(long)]
        sha256: Option<String>,
    },
    /// Update/resolve an annotation status (`fixed`, `verified`, `dispatched`, `open`).
    Resolve {
        #[arg(long)]
        slug: String,
        #[arg(long = "annotation-id")]
        annotation_id: String,
        #[arg(long, default_value = "fixed")]
        status: String,
    },
}

#[derive(Subcommand)]
pub enum CriticAction {
    /// List recorded blind critic verdicts for a project.
    List {
        #[arg(long)]
        slug: String,
    },
    /// Submit a blind visual or editorial critic verdict (`ship`, `revise`, `reject`).
    Submit {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        status: String,
        #[arg(long)]
        reviewer: String,
        #[arg(long = "slop-flag")]
        slop_flags: Vec<String>,
        #[arg(long = "finding")]
        findings: Vec<String>,
        #[arg(long)]
        contact_sheet: Option<String>,
        #[arg(long)]
        sha256: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ScorecardAction {
    /// Show the latest persisted scorecard for a project.
    Show {
        #[arg(long)]
        slug: String,
    },
    /// List historical scorecard events from the append-only ledger.
    History {
        #[arg(long)]
        slug: String,
    },
}

#[derive(Subcommand)]
pub enum TaskAction {
    /// List durable MCP 2.0 tasks from the ledger.
    List {
        #[arg(long)]
        workspace: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Inspect a single task by ID.
    Get {
        #[arg(long = "task-id")]
        task_id: String,
    },
    /// Wait for a task to reach terminal state or advance a step (respects `CLIPNIC_CALLER_PROVIDER` wait cap).
    Wait {
        #[arg(long = "task-id")]
        task_id: String,
        #[arg(long, default_value = "done")]
        until: String,
        #[arg(long = "timeout-s", default_value_t = 5)]
        timeout_s: u64,
    },
    /// Cancel a running or waiting task.
    Cancel {
        #[arg(long = "task-id")]
        task_id: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Resume a paused or input-required task.
    Resume {
        #[arg(long = "task-id")]
        task_id: String,
        #[arg(long = "next-step", default_value = "resumed")]
        next_step: String,
    },
}

#[derive(Subcommand)]
pub enum ApprovalAction {
    Request {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        action_class: String,
        #[arg(long)]
        target: String,
        /// Highest cost, as the person should read it. Required for spend.
        #[arg(long)]
        cost_ceiling: Option<String>,
        #[arg(long)]
        blast_radius: String,
        #[arg(long)]
        rollback_plan: String,
    },
    /// Deny a pending approval. Only a person in the Clipnic window can approve.
    Decide {
        #[arg(long)]
        approval_id: String,
        /// `denied`. `approved` is refused here; approve in the Clipnic window.
        #[arg(long)]
        decision: String,
    },
    List {
        #[arg(long)]
        slug: String,
    },
}

#[derive(Subcommand)]
pub enum DesignAction {
    Index {
        #[arg(long)]
        category: Option<String>,
    },
    Search {
        #[arg(long)]
        query: String,
    },
    Board {
        #[arg(long)]
        id: String,
    },
    SlopList,
    Sync {
        #[arg(long)]
        from: PathBuf,
    },
}

pub fn handle_mcp(vault: &StudioVault, args: McpArgs) -> Result<()> {
    let default_project = match args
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
        transport: match args.transport {
            McpTransportArg::Stdio => McpTransport::Stdio,
            McpTransportArg::Http => McpTransport::Http,
        },
        host: args.host,
        port: args.port,
        strict_v2: args.strict_v2,
        auth_token: args
            .auth_token
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        allow_unauthenticated_http: args.insecure_no_auth,
        vault_root: vault.root().to_path_buf(),
        default_project,
        sock_path: vh_mcp::default_socket_path(),
        http_deadline_ms: DEFAULT_HTTP_DEADLINE_MS,
        bus: None,
    };
    run_server(&cfg)
}

pub fn handle_app(vault: &StudioVault, action: AppAction) -> Result<()> {
    let sock_path = vh_mcp::default_socket_path();
    match action {
        AppAction::Focus => {
            let (gui_live, resp) = try_ipc_notify(vault, IpcRequest::Focus);
            emit_json(&serde_json::json!({
                "ok": true,
                "action": "focus",
                "gui_live": gui_live,
                "socket_path": sock_path,
                "response": resp,
            }))
        }
        AppAction::OpenProject { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (gui_live, resp) = try_ipc_notify(
                vault,
                IpcRequest::OpenProject { slug: slug.clone() },
            );
            emit_json(&serde_json::json!({
                "ok": true,
                "action": "open-project",
                "slug": slug,
                "gui_live": gui_live,
                "response": resp,
            }))
        }
        AppAction::Seek { slug, position_ms } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (gui_live, resp) = try_ipc_notify(
                vault,
                IpcRequest::SeekTimeline {
                    slug: slug.clone(),
                    position_ms,
                },
            );
            emit_json(&serde_json::json!({
                "ok": true,
                "action": "seek",
                "slug": slug,
                "position_ms": position_ms,
                "gui_live": gui_live,
                "response": resp,
            }))
        }
        AppAction::Status => {
            let (gui_live, resp) = try_ipc_notify(vault, IpcRequest::HubStatus);
            let local_status = if resp.is_none() {
                Some(vh_mcp::handle_request(vault, IpcRequest::HubStatus))
            } else {
                None
            };
            emit_json(&serde_json::json!({
                "ok": true,
                "gui_live": gui_live,
                "socket_path": sock_path,
                "response": resp.or(local_status),
            }))
        }
    }
}

pub fn handle_brain(vault: &StudioVault, action: BrainAction) -> Result<()> {
    match action {
        BrainAction::Query {
            query_pos,
            query_flag,
            scope,
            include_untrusted,
            limit,
            max_chars,
            cache_dir,
        } => {
            let query = query_flag
                .or(query_pos)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("missing search query (pass <QUERY> or --query <QUERY>)"))?;
            let index = match cache_dir {
                Some(ref dir) => RagIndex::open_or_build_in(vault.root(), dir)?,
                None => RagIndex::open_or_build(vault.root())?,
            };
            let opts = RagQueryOptions {
                scope,
                trust_filter: None,
                include_untrusted,
                limit,
                max_chars,
            };
            let graph = LinkGraph::build(vault.root()).ok();
            let packed = index.query(&query, &opts, graph.as_ref())?;
            emit_json(&serde_json::json!({
                "ok": true,
                "query": query,
                "include_untrusted": include_untrusted,
                "count": packed.hits.len(),
                "total_chars": packed.total_chars,
                "truncated": packed.truncated,
                "recommended_uris": packed.recommended_uris,
                "hits": packed.hits,
            }))
        }
        BrainAction::Read { target } => {
            if target.contains("://") {
                let state = McpServerState::new_for_vault(vault.clone());
                let res = read_resource(&state, &target)
                    .map_err(|e| anyhow::anyhow!("failed to read resource '{target}': {e:?}"))?;
                emit_json(&serde_json::json!({
                    "ok": true,
                    "uri": res.uri,
                    "mime_type": res.mime_type,
                    "content": res.text,
                }))
            } else {
                let rel = normalize_safe_rel_path(&target)
                    .map_err(|e| anyhow::anyhow!("invalid relative path '{target}': {e:?}"))?;
                let content = read_regular_file_bounded(vault.root(), &rel, MAX_RESOURCE_BYTES)
                    .map_err(|e| anyhow::anyhow!("failed to read '{}': {e:?}", rel.display()))?;
                emit_json(&serde_json::json!({
                    "ok": true,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "bytes": content.len(),
                    "content": content,
                }))
            }
        }
        BrainAction::Graph {
            node,
            depth,
            direction,
            top,
        } => {
            let graph = LinkGraph::build(vault.root())?;
            if let Some(node_ref) = node {
                let dir = parse_neighbor_direction(&direction)?;
                let neighbors = graph
                    .graph_neighbors(&node_ref, depth, dir)
                    .with_context(|| format!("node not found in vault link graph: '{node_ref}'"))?;
                emit_json(&serde_json::json!({
                    "ok": true,
                    "node": node_ref,
                    "neighbors": neighbors,
                }))
            } else {
                let pr = graph.pagerank_default();
                let mut ranked: Vec<(&String, &f64)> = pr.iter().collect();
                ranked.sort_by(|a, b| b.1.total_cmp(a.1).then_with(|| a.0.cmp(b.0)));
                let top_nodes: Vec<serde_json::Value> = ranked
                    .into_iter()
                    .take(top)
                    .filter_map(|(id, score)| {
                        let n = graph.node(id)?;
                        Some(serde_json::json!({
                            "id": n.id,
                            "title": n.title,
                            "kind": n.kind.as_str(),
                            "rel_path": n.rel_path,
                            "pagerank": score,
                            "backlinks": graph.backlinks(id).len(),
                            "outlinks": graph.outgoing(id).len(),
                        }))
                    })
                    .collect();
                emit_json(&serde_json::json!({
                    "ok": true,
                    "node_count": graph.nodes.len(),
                    "edge_count": graph.edges.len(),
                    "top_nodes": top_nodes,
                }))
            }
        }
        BrainAction::Backlinks { node, depth } => {
            let graph = LinkGraph::build(vault.root())?;
            let neighbors = graph
                .graph_neighbors(&node, depth, NeighborDirection::In)
                .with_context(|| format!("node not found in vault link graph: '{node}'"))?;
            emit_json(&serde_json::json!({
                "ok": true,
                "node": node,
                "backlink_count": neighbors.backlinks.len(),
                "backlinks": neighbors.backlinks,
            }))
        }
        BrainAction::Claims { filter } => {
            let mut claims = parse_claim_ledger(vault);
            if let Some(ref f) = filter {
                let needle = f.trim().to_ascii_lowercase();
                claims.retain(|c| {
                    c.id.to_ascii_lowercase().contains(&needle)
                        || c.claim.to_ascii_lowercase().contains(&needle)
                        || c.verdict.to_ascii_lowercase().contains(&needle)
                });
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "count": claims.len(),
                "claims": claims,
            }))
        }
        BrainAction::Sources { filter } => {
            let mut sources = parse_source_ledger(vault);
            if let Some(ref f) = filter {
                let needle = f.trim().to_ascii_lowercase();
                sources.retain(|s| s.to_string().to_ascii_lowercase().contains(&needle));
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "count": sources.len(),
                "sources": sources,
            }))
        }
        BrainAction::Health => {
            let health = vault.brain_health()?;
            emit_json(&serde_json::json!({
                "ok": health.broken_paths.is_empty(),
                "health": health,
            }))
        }
        BrainAction::Lint => {
            let lint = run_vault_lint(vault)?;
            emit_json(&lint)
        }
        BrainAction::Eval { use_script } => {
            if use_script
                && let Some(out) =
                    run_vault_python_script(vault.root(), "eval_brain.py", VAULT_SCRIPT_TIMEOUT)?
            {
                return emit_json(&out);
            }
            let health = vault.brain_health()?;
            let graph = LinkGraph::build(vault.root())?;
            let skills = build_skill_catalog(vault);
            let claims = parse_claim_ledger(vault);
            let sources = parse_source_ledger(vault);
            let passed = health.broken_paths.is_empty();
            emit_json(&serde_json::json!({
                "ok": passed,
                "runner": "native-rust",
                "health": health,
                "graph_nodes": graph.nodes.len(),
                "graph_edges": graph.edges.len(),
                "skill_catalog_count": skills.len(),
                "claim_count": claims.len(),
                "source_count": sources.len(),
            }))
        }
        BrainAction::Audit { use_script } => {
            if use_script
                && let Some(out) =
                    run_vault_python_script(vault.root(), "audit_brain.py", VAULT_SCRIPT_TIMEOUT)?
            {
                return emit_json(&out);
            }
            let health = vault.brain_health()?;
            let lint = run_vault_lint(vault)?;
            let skills = build_skill_catalog(vault);
            let claims = parse_claim_ledger(vault);
            let sources = parse_source_ledger(vault);
            let lint_ok = lint
                .get("ok")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            emit_json(&serde_json::json!({
                "ok": health.broken_paths.is_empty() && lint_ok,
                "runner": "native-rust",
                "health": health,
                "lint": lint,
                "coverage": {
                    "skills": skills.len(),
                    "claims": claims.len(),
                    "sources": sources.len(),
                },
            }))
        }
        BrainAction::Reindex { file, cache_dir } => {
            let mut index = match cache_dir {
                Some(ref dir) => RagIndex::open_or_build_in(vault.root(), dir)?,
                None => RagIndex::open_or_build(vault.root())?,
            };
            let reindexed_chunks = if let Some(ref rel) = file {
                Some(index.reindex_file(rel)?)
            } else {
                None
            };
            emit_json(&serde_json::json!({
                "ok": true,
                "db_path": index.db_path(),
                "fingerprint": index.fingerprint(),
                "cache_hit": index.cache_hit(),
                "total_chunks": index.chunk_count()?,
                "reindexed_file": file,
                "reindexed_chunks": reindexed_chunks,
            }))
        }
    }
}

const VAULT_SCRIPT_TIMEOUT: Duration = Duration::from_secs(30);
const VAULT_SCRIPT_MAX_OUTPUT_BYTES: u64 = 1_048_576;

fn run_vault_python_script(
    vault_root: &Path,
    script_name: &str,
    timeout: Duration,
) -> Result<Option<serde_json::Value>> {
    let scripts_dir = vault_root.join("scripts");
    let Ok(dir_meta) = std::fs::symlink_metadata(&scripts_dir) else {
        return Ok(None);
    };
    if dir_meta.file_type().is_symlink() {
        bail!(
            "refusing to execute vault script under symlinked scripts directory: {}",
            scripts_dir.display()
        );
    }
    if !dir_meta.file_type().is_dir() {
        return Ok(None);
    }

    let script = scripts_dir.join(script_name);
    let Ok(file_meta) = std::fs::symlink_metadata(&script) else {
        return Ok(None);
    };
    if file_meta.file_type().is_symlink() {
        bail!(
            "refusing to execute symlinked vault script: {}",
            script.display()
        );
    }
    if !file_meta.file_type().is_file() {
        return Ok(None);
    }

    let mut child = Command::new("python3")
        .arg(&script)
        .arg("--vault")
        .arg(vault_root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to spawn python3 for {}", script.display()))?;

    let stdout_handle = child.stdout.take().map(|mut reader| {
        std::thread::spawn(move || {
            use std::io::Read as _;
            let mut buf = Vec::new();
            let _ = reader
                .by_ref()
                .take(VAULT_SCRIPT_MAX_OUTPUT_BYTES)
                .read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut reader| {
        std::thread::spawn(move || {
            use std::io::Read as _;
            let mut buf = Vec::new();
            let _ = reader
                .by_ref()
                .take(VAULT_SCRIPT_MAX_OUTPUT_BYTES)
                .read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "vault script '{script_name}' timed out after {}ms",
                timeout.as_millis()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    Ok(Some(serde_json::json!({
        "ok": status.success(),
        "runner": script_name,
        "exit_code": status.code(),
        "stdout": String::from_utf8_lossy(&stdout_bytes),
        "stderr": String::from_utf8_lossy(&stderr_bytes),
    })))
}

fn parse_neighbor_direction(raw: &str) -> Result<NeighborDirection> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "both" => Ok(NeighborDirection::Both),
        "in" | "backlinks" => Ok(NeighborDirection::In),
        "out" | "outlinks" => Ok(NeighborDirection::Out),
        other => bail!("invalid direction '{other}' (expected both|in|out)"),
    }
}

fn run_vault_lint(vault: &StudioVault) -> Result<serde_json::Value> {
    let graph = LinkGraph::build(vault.root())?;
    let mut broken_links: Vec<serde_json::Value> = Vec::new();
    let mut missing_frontmatter: Vec<String> = Vec::new();
    let mut dash_violations: Vec<serde_json::Value> = Vec::new();
    let mut orphan_notes: Vec<String> = Vec::new();
    let mut scanned_notes = 0usize;

    for (id, node) in &graph.nodes {
        let in_deg = graph.backlinks(id).len();
        let out_deg = graph.outgoing(id).len();
        if in_deg == 0 && out_deg == 0 {
            orphan_notes.push(node.rel_path.clone());
        }
        let rel = Path::new(&node.rel_path);
        let Ok(content) = read_regular_file_bounded(vault.root(), rel, MAX_RESOURCE_BYTES) else {
            continue;
        };
        scanned_notes += 1;

        if !content.starts_with("---\n")
            && (node.rel_path.starts_with("wiki/")
                || node.rel_path.starts_with("Skills/")
                || node.rel_path.starts_with("AI Team/"))
        {
            missing_frontmatter.push(node.rel_path.clone());
        }

        for target in extract_wikilink_targets(&content) {
            let trimmed = target.trim();
            if trimmed.is_empty() {
                continue;
            }
            if graph.symbols.resolve(trimmed).is_none() {
                broken_links.push(serde_json::json!({
                    "file": node.rel_path,
                    "target": trimmed,
                }));
            }
        }

        for (line_idx, line) in content.lines().enumerate() {
            if line.contains('\u{2013}') || line.contains('\u{2014}') {
                dash_violations.push(serde_json::json!({
                    "file": node.rel_path,
                    "line": line_idx + 1,
                }));
            }
        }
    }

    orphan_notes.sort();
    missing_frontmatter.sort();

    let ok = broken_links.is_empty() && dash_violations.is_empty();
    Ok(serde_json::json!({
        "ok": ok,
        "scanned_notes": scanned_notes,
        "broken_link_count": broken_links.len(),
        "broken_links": broken_links,
        "missing_frontmatter_count": missing_frontmatter.len(),
        "missing_frontmatter": missing_frontmatter,
        "dash_violation_count": dash_violations.len(),
        "dash_violations": dash_violations,
        "orphan_count": orphan_notes.len(),
        "orphan_notes": orphan_notes,
    }))
}

pub fn handle_skills(vault: &StudioVault, action: SkillsAction) -> Result<()> {
    match action {
        SkillsAction::List => {
            let catalog = build_skill_catalog(vault);
            let items: Vec<serde_json::Value> = catalog
                .into_iter()
                .map(|s| {
                    serde_json::json!({
                        "uri": s.uri,
                        "name": s.name,
                        "version": s.version,
                        "description": s.description,
                        "category": s.category,
                        "rel_path": s.rel_path,
                    })
                })
                .collect();
            emit_json(&serde_json::json!({
                "ok": true,
                "count": items.len(),
                "skills": items,
            }))
        }
        SkillsAction::Get { name } => {
            let name = vh_core::compat::skill_uri(vh_core::compat::skill_slug(&name));
            let needle = name.trim().to_ascii_lowercase();
            let slug_needle = slugify(&name);
            let catalog = build_skill_catalog(vault);
            let entry = catalog
                .into_iter()
                .find(|s| {
                    s.uri.to_ascii_lowercase() == needle
                        || s.name.to_ascii_lowercase() == needle
                        || slugify(&s.name) == slug_needle
                        || s.uri
                            .strip_prefix("skill://")
                            .is_some_and(|rest| rest.to_ascii_lowercase() == slug_needle)
                })
                .with_context(|| format!("skill not found: '{name}'"))?;
            let content = read_skill_content(vault, &entry)
                .map_err(|e| anyhow::anyhow!("failed to read skill '{}': {e:?}", entry.name))?;
            emit_json(&serde_json::json!({
                "ok": true,
                "uri": entry.uri,
                "name": entry.name,
                "category": entry.category,
                "rel_path": entry.rel_path,
                "content": content,
            }))
        }
        SkillsAction::Route {
            query_pos,
            query_flag,
            limit,
        } => {
            let query = query_flag
                .or(query_pos)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("missing route query (pass <QUERY> or --query <QUERY>)"))?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let sync = ledger.sync_capability_routes_from_vault(vault.root())?;
            let routes = ledger.match_capability_routes(&query, limit)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "query": query,
                "sync": sync,
                "count": routes.len(),
                "routes": routes,
            }))
        }
        SkillsAction::DraftFromProject { slug, name } => {
            let slug = ProjectSlug::parse(&slug)?;
            let safe_name = sanitize_stem(&name).to_ascii_lowercase();
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let rel = format!("work/skill-drafts/{safe_name}/SKILL.md");
            let draft_dir = proj_dir.join("work").join("skill-drafts").join(&safe_name);
            std::fs::create_dir_all(&draft_dir)?;
            let dest = ConfinedPath::new(&proj_dir, Path::new(&rel))?;
            let title = Ledger::open(&vault.ledger_path())
                .ok()
                .and_then(|l| l.get_project(&slug).ok())
                .map_or_else(|| slug.as_str().to_owned(), |p| p.title);
            let template = format!(
                "---\n\
                 name: {safe_name}\n\
                 description: Draft studio skill extracted from project {slug} ({title}).\n\
                 category: project-draft\n\
                 ---\n\n\
                 # {safe_name}\n\n\
                 ## Purpose\n\n\
                 Document repeatable steps learned from project `{slug}`.\n\n\
                 ## Procedure\n\n\
                 1. Inspect project deliverables and timeline settings.\n\
                 2. Apply verified deterministic checks before promotion.\n\
                 3. Record evidence and scorecard results in the studio ledger.\n"
            );
            std::fs::write(dest.as_path(), template)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "skill_name": safe_name,
                "rel_path": rel,
                "path": dest.as_path(),
            }))
        }
    }
}

pub fn handle_workflows(vault: &StudioVault, action: WorkflowsAction) -> Result<()> {
    let workflows = vault.load_workflows()?;
    match action {
        WorkflowsAction::List => emit_json(&serde_json::json!({
            "ok": true,
            "count": workflows.len(),
            "workflows": workflows.iter().map(|w| serde_json::json!({
                "id": w.id,
                "title": w.title,
                "description": w.description,
                "path": w.path,
            })).collect::<Vec<_>>(),
        })),
        WorkflowsAction::Show { id } => {
            let needle = id.trim().to_ascii_lowercase();
            let wf = workflows
                .into_iter()
                .find(|w| {
                    w.id.to_ascii_lowercase() == needle
                        || w.title.to_ascii_lowercase() == needle
                        || slugify(&w.title) == slugify(&id)
                })
                .with_context(|| format!("workflow not found: '{id}'"))?;
            emit_json(&serde_json::json!({
                "ok": true,
                "workflow": wf,
            }))
        }
    }
}

pub fn handle_agents(vault: &StudioVault, action: AgentsAction) -> Result<()> {
    let agents = vault.load_ai_team()?;
    match action {
        AgentsAction::List => emit_json(&serde_json::json!({
            "ok": true,
            "count": agents.len(),
            "agents": agents.iter().map(|a| serde_json::json!({
                "id": a.id,
                "name": a.name,
                "role": a.role,
                "area": a.area,
                "preview_line": a.preview_line,
                "skills": a.skills,
                "brains": a.brains,
                "reviewers": a.reviewers,
            })).collect::<Vec<_>>(),
        })),
        AgentsAction::Show { id } => {
            let needle = id.trim().to_ascii_lowercase();
            let agent = agents
                .into_iter()
                .find(|a| {
                    a.id.to_ascii_lowercase() == needle
                        || a.name.to_ascii_lowercase() == needle
                        || a.role_dir.to_ascii_lowercase() == needle
                })
                .with_context(|| format!("agent not found: '{id}'"))?;
            emit_json(&serde_json::json!({
                "ok": true,
                "agent": agent,
            }))
        }
    }
}

pub fn handle_chat(vault: &StudioVault, action: ChatAction) -> Result<()> {
    match action {
        ChatAction::List => {
            let ledger = Ledger::open(&vault.ledger_path())?;
            let convs = ledger.list_conversations()?;
            emit_json(&serde_json::json!({
                "ok": true,
                "count": convs.len(),
                "conversations": convs,
            }))
        }
        ChatAction::New {
            title,
            slug,
            lead_agent,
            engine,
            mode,
            effort,
            model,
            initial_message,
        } => {
            let project_slug = slug.map(|s| ProjectSlug::parse(&s)).transpose()?;
            let engine_kind =
                EngineKind::parse(&engine).context("invalid engine (claude|codex|agy)")?;
            let exec_mode = ExecutionMode::parse(&mode)
                .context("invalid mode (read-only|edit|auto|full-access)")?;
            let effort_kind =
                ReasoningEffort::parse(&effort).context("invalid effort (low|medium|high|xhigh)")?;
            let lead = AgentId::new(lead_agent);
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let conv = ledger.create_conversation(NewConversationParams {
                title,
                project_slug,
                lead_agent_id: lead.clone(),
                participants: vec![lead],
                engine: engine_kind,
                model,
                reasoning_effort: effort_kind,
                execution_mode: exec_mode,
                parent_conversation_id: None,
            })?;
            let mut first_msg = None;
            if let Some(body) = initial_message {
                let msg = ledger.append_message(NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::User,
                    agent_id: None,
                    body,
                    thinking: Vec::new(),
                    tool_steps: Vec::new(),
                    changed_files: Vec::new(),
                    artifact_cards: Vec::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    duration_ms: 0,
                    session_id: None,
                    status: MessageStatus::Completed,
                    attachments: Vec::new(),
                })?;
                first_msg = Some(msg);
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "conversation": conv,
                "initial_message": first_msg,
            }))
        }
        ChatAction::History {
            conversation_id,
            limit,
        } => {
            let cid = ConversationId::parse(&conversation_id)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let mut msgs = ledger.list_messages(&cid)?;
            if msgs.len() > limit {
                let start = msgs.len() - limit;
                msgs = msgs.split_off(start);
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "conversation_id": cid,
                "count": msgs.len(),
                "messages": msgs,
            }))
        }
        ChatAction::Fork {
            conversation_id,
            up_to_message_id,
            title,
        } => {
            let cid = ConversationId::parse(&conversation_id)?;
            let mid = MessageId::parse(&up_to_message_id)?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let forked = ledger.fork_conversation_up_to(&cid, &mid, title)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "conversation": forked,
            }))
        }
        ChatAction::ExportMd {
            conversation_id,
            out,
        } => {
            let cid = ConversationId::parse(&conversation_id)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let conv = ledger
                .list_conversations()?
                .into_iter()
                .find(|c| c.id == cid)
                .with_context(|| format!("conversation not found: {cid}"))?;
            let msgs = ledger.list_messages(&cid)?;
            let turns: Vec<ConversationMarkdownTurn> = msgs
                .into_iter()
                .map(|m| ConversationMarkdownTurn {
                    role: m.role.as_str().to_owned(),
                    agent_id: m.agent_id.map(|a| a.as_str().to_owned()),
                    body: m.body,
                    attachments: m.attachments,
                    thinking: m.thinking,
                    tool_steps: m
                        .tool_steps
                        .into_iter()
                        .map(|s| format!("{} ({})", s.name, if s.ok { "ok" } else { "err" }))
                        .collect(),
                    tokens: m.input_tokens.saturating_add(m.output_tokens),
                    duration_ms: m.duration_ms,
                    status: m.status.as_str().to_owned(),
                    created_at: m.created_at,
                })
                .collect();
            let snap = ConversationMarkdownSnapshot {
                id: conv.id.as_str().to_owned(),
                title: conv.title,
                project_slug: conv.project_slug.map(|s| s.as_str().to_owned()),
                lead_agent: conv.lead_agent_id.as_str().to_owned(),
                engine: conv.engine.as_str().to_owned(),
                model: conv.model,
                session_id: None,
                created_at: conv.created_at,
                updated_at: conv.updated_at,
                status: if conv.archived {
                    "archived".to_owned()
                } else {
                    "active".to_owned()
                },
                messages: turns,
            };
            let markdown = render_conversation_markdown(&snap);
            if let Some(ref out_path) = out {
                write_text_file(out_path, &markdown)?;
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "conversation_id": cid,
                "out": out,
                "markdown": markdown,
            }))
        }
    }
}

pub fn handle_laya(action: LayaAction) -> Result<()> {
    match action {
        LayaAction::Status => {
            let engine = LayaDecisionEngine::default();
            let report = engine.doctor();
            emit_json(&serde_json::json!({
                "ok": true,
                "authority": "local-reversible-only",
                "report": report,
            }))
        }
        LayaAction::Decide {
            proposed_action,
            text,
            question,
            choices,
        } => {
            let normalized = proposed_action.trim().to_ascii_lowercase();
            let proposed = match normalized.as_str() {
                "route-capability" => ProposedAction::RouteCapability,
                "rank-candidates" => ProposedAction::RankCandidates,
                "suggest-rough-cut" => ProposedAction::SuggestRoughCut,
                "score-quality" => ProposedAction::ScoreQuality,
                "classify-prompt" => ProposedAction::ClassifyPrompt,
                "human-accepted" => ProposedAction::HumanAccepted,
                "publish" => ProposedAction::Publish,
                "spend" | "cloud-upload" | "external-message" => ProposedAction::Spend,
                "git-push" => ProposedAction::GitCommitPush,
                "destructive-delete" => ProposedAction::IrreversibleDelete,
                other => bail!("unknown proposed_action '{other}'"),
            };

            if let Err(err) =
                verify_authority_allowed(DecisionAuthority::LocalReversibleOnly, proposed)
            {
                bail!(
                    "authority_refused (LocalReversibleOnly): '{normalized}' denied without explicit human approval ({err})"
                );
            }

            let engine = LayaDecisionEngine::offline_fallback_only();
            let decision = if choices.is_empty() {
                let q = question
                    .as_deref()
                    .unwrap_or("Does this candidate pass quality standards?");
                engine.decide_yes_no(&text, q)
            } else {
                let refs: Vec<&str> = choices.iter().map(String::as_str).collect();
                engine.decide_choice(&text, &refs)
            };

            emit_json(&serde_json::json!({
                "ok": true,
                "authority": "local-reversible-only",
                "proposed_action": normalized,
                "decision": decision,
            }))
        }
    }
}

pub fn handle_project(vault: &StudioVault, action: ProjectAction) -> Result<()> {
    match action {
        ProjectAction::New { slug, title, kind } => {
            let slug = ProjectSlug::parse(&slug)?;
            let kind = ProjectKind::parse(&kind)
                .context("invalid kind: code-film|recorded|hybrid")?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let rel_dir = format!("Projects/Active/{slug}");
            let proj = ledger.create_project(
                &slug,
                &title,
                kind,
                &rel_dir,
                &ClientRequestId::generate(),
            )?;
            let md = vault.project_obsidian_view(&proj, &[], &[])?;
            emit_json(&serde_json::json!({
                "ok": true,
                "project": proj,
                "obsidian_note": md,
            }))
        }
        ProjectAction::List => {
            let ledger = Ledger::open(&vault.ledger_path())?;
            let projects = ledger.list_projects()?;
            emit_json(&serde_json::json!({
                "ok": true,
                "count": projects.len(),
                "projects": projects,
            }))
        }
        ProjectAction::Show { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let proj = ledger.get_project(&slug)?;
            let artifacts = ledger.list_artifacts(&slug)?;
            let reviews = ledger.list_reviews(&slug)?;
            let scenes = ledger.list_scene_cards(&slug)?;
            let approvals = ledger.list_approvals(&slug)?;
            let annotations = ledger.list_annotations(&slug)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "project": proj,
                "artifact_count": artifacts.len(),
                "review_count": reviews.len(),
                "scene_count": scenes.len(),
                "approval_count": approvals.len(),
                "annotation_count": annotations.len(),
                "artifacts": artifacts,
            }))
        }
        ProjectAction::Archive { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let proj = ledger.get_project(&slug)?;
            let active_dir = vault.project_dir(&slug);
            let archived_parent = vault.root().join("Projects").join("Archived");
            std::fs::create_dir_all(&archived_parent)?;
            let archived_dir = archived_parent.join(slug.as_str());
            if archived_dir.exists() || archived_dir.is_symlink() {
                bail!(
                    "archived destination already exists: {}",
                    archived_dir.display()
                );
            }
            let moved = if let Ok(meta) = std::fs::symlink_metadata(&active_dir) {
                if meta.file_type().is_symlink() {
                    bail!("refusing to archive symlinked project directory");
                }
                std::fs::rename(&active_dir, &archived_dir)?;
                true
            } else {
                false
            };
            if let Err(error) = ledger.archive_project(&slug, true) {
                if moved {
                    std::fs::rename(&archived_dir, &active_dir).with_context(|| {
                        format!("Archive flag failed ({error}) and directory rollback failed")
                    })?;
                }
                return Err(error.into());
            }
            if moved {
                eprintln!("Project folder moved to Projects/Archived/{slug}/");
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": proj.slug,
                "title": proj.title,
                "moved": moved,
                "archived_path": archived_dir,
            }))
        }
    }
}

pub fn handle_plan(vault: &StudioVault, action: PlanAction) -> Result<()> {
    match action {
        PlanAction::List { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let scenes = ledger.list_scene_cards(&slug)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": scenes.len(),
                "scenes": scenes,
            }))
        }
        PlanAction::Upsert {
            slug,
            scenes_json,
            file,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let raw = match (scenes_json, file) {
                (Some(s), _) => s,
                (None, Some(path)) => std::fs::read_to_string(&path).with_context(|| {
                    format!("failed to read scenes JSON at {}", path.display())
                })?,
                (None, None) => bail!("provide either --scenes-json or --file"),
            };
            let scenes: Vec<SceneCard> =
                serde_json::from_str(&raw).context("failed to parse SceneCard JSON array")?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let seq = ledger.upsert_scene_cards(&slug, &scenes, &ClientRequestId::generate())?;
            let (gui_live, _) = try_ipc_notify(
                vault,
                IpcRequest::HubPlan {
                    project_slug: slug.clone(),
                    scenes: scenes.clone(),
                },
            );
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "ledger_seq": seq,
                "scene_count": scenes.len(),
                "gui_live": gui_live,
            }))
        }
    }
}

pub fn handle_packaging(vault: &StudioVault, action: PackagingAction) -> Result<()> {
    match action {
        PackagingAction::Show { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let rel = format!("Projects/Active/{}/PACKAGING.md", slug.as_str());
            match read_regular_file_bounded(vault.root(), Path::new(&rel), MAX_RESOURCE_BYTES) {
                Ok(content) => emit_json(&serde_json::json!({
                    "ok": true,
                    "slug": slug,
                    "exists": true,
                    "rel_path": rel,
                    "content": content,
                })),
                Err(_) => emit_json(&serde_json::json!({
                    "ok": true,
                    "slug": slug,
                    "exists": false,
                    "rel_path": rel,
                    "content": "",
                })),
            }
        }
        PackagingAction::Set {
            slug,
            content,
            file,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let body = match (content, file) {
                (Some(s), _) => s,
                (None, Some(p)) => std::fs::read_to_string(&p)
                    .with_context(|| format!("failed to read {}", p.display()))?,
                (None, None) => bail!("provide either --content or --file"),
            };
            write_packaging_atomic(vault, &slug, &body)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::PackagingUpdated { slug: slug.clone() });
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "rel_path": format!("Projects/Active/{}/PACKAGING.md", slug.as_str()),
                "bytes_written": body.len(),
                "gui_live": gui_live,
            }))
        }
        PackagingAction::Export { slug, out } => {
            let slug = ProjectSlug::parse(&slug)?;
            let rel = format!("Projects/Active/{}/PACKAGING.md", slug.as_str());
            let content =
                read_regular_file_bounded(vault.root(), Path::new(&rel), MAX_RESOURCE_BYTES)
                    .unwrap_or_default();
            let titles = parse_packaging_titles(&content);
            let chapters = parse_packaging_chapters(&content);
            let bundle = serde_json::json!({
                "ok": true,
                "slug": slug,
                "titles": titles,
                "chapters": chapters,
                "markdown": content,
            });
            let dest_path = if let Some(explicit) = out {
                confine_output_path(&explicit)?
            } else {
                let proj_dir = vault.scaffold_project_dirs(&slug)?;
                ConfinedPath::new(
                    &proj_dir.join("deliverables"),
                    Path::new("packaging-export.json"),
                )?
            };
            std::fs::write(dest_path.as_path(), serde_json::to_string_pretty(&bundle)?)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "path": dest_path.as_path(),
                "title_count": titles.len(),
                "chapter_count": chapters.len(),
            }))
        }
        PackagingAction::Titles { slug, add } => {
            let slug = ProjectSlug::parse(&slug)?;
            let rel = format!("Projects/Active/{}/PACKAGING.md", slug.as_str());
            let mut content =
                read_regular_file_bounded(vault.root(), Path::new(&rel), MAX_RESOURCE_BYTES)
                    .unwrap_or_default();
            let mut gui_live = false;
            if !add.is_empty() {
                content = insert_packaging_titles(&content, &add);
                write_packaging_atomic(vault, &slug, &content)?;
                gui_live =
                    try_ipc_notify(vault, IpcRequest::PackagingUpdated { slug: slug.clone() }).0;
            }
            let titles: Vec<serde_json::Value> = parse_packaging_titles(&content)
                .into_iter()
                .map(|t| {
                    let len = t.chars().count();
                    serde_json::json!({
                        "title": t,
                        "char_count": len,
                        "fits_60_chars": len <= 60,
                    })
                })
                .collect();
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": titles.len(),
                "titles": titles,
                "gui_live": gui_live,
            }))
        }
        PackagingAction::Chapters { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let rel = format!("Projects/Active/{}/PACKAGING.md", slug.as_str());
            let content =
                read_regular_file_bounded(vault.root(), Path::new(&rel), MAX_RESOURCE_BYTES)
                    .unwrap_or_default();
            let chapters = parse_packaging_chapters(&content);
            let starts_at_zero = chapters.first().is_some_and(|(sec, _)| *sec == 0);
            let ascending_10s = chapters.windows(2).all(|w| w[1].0 >= w[0].0 + 10);
            let valid = chapters.len() >= 3 && starts_at_zero && ascending_10s;
            let items: Vec<serde_json::Value> = chapters
                .into_iter()
                .map(|(sec, label)| {
                    serde_json::json!({
                        "seconds": sec,
                        "timestamp": format!("{:02}:{:02}", sec / 60, sec % 60),
                        "label": label,
                    })
                })
                .collect();
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "youtube_chapters_valid": valid,
                "starts_at_zero": starts_at_zero,
                "ascending_min_10s": ascending_10s,
                "count": items.len(),
                "chapters": items,
            }))
        }
        PackagingAction::ThumbCheck { slug, image } => {
            let slug = ProjectSlug::parse(&slug)?;
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Some(p) = image {
                candidates.push(p);
            } else {
                let deliv = vault.project_dir(&slug).join("deliverables");
                if deliv.is_dir() {
                    for entry in std::fs::read_dir(&deliv)?.flatten() {
                        let p = entry.path();
                        let ext = p
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(str::to_ascii_lowercase)
                            .unwrap_or_default();
                        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                            candidates.push(p);
                        }
                    }
                    candidates.sort();
                }
            }
            let max_bytes: u64 = 2 * 1024 * 1024;
            let mut checks = Vec::new();
            let mut all_pass = !candidates.is_empty();
            for path in candidates {
                let meta = std::fs::symlink_metadata(&path).ok();
                let is_file = meta
                    .as_ref()
                    .is_some_and(|m| !m.file_type().is_symlink() && m.file_type().is_file());
                let size_bytes = meta.as_ref().map_or(0, std::fs::Metadata::len);
                let under_2mb = size_bytes > 0 && size_bytes <= max_bytes;
                let format = if is_file {
                    detect_image_magic(&path)
                } else {
                    "missing".to_owned()
                };
                let valid_format = matches!(format.as_str(), "png" | "jpeg" | "webp");
                let passed = is_file && under_2mb && valid_format;
                if !passed {
                    all_pass = false;
                }
                checks.push(serde_json::json!({
                    "path": path,
                    "exists": is_file,
                    "size_bytes": size_bytes,
                    "under_2mb": under_2mb,
                    "format": format,
                    "passed": passed,
                }));
            }
            emit_json(&serde_json::json!({
                "ok": all_pass,
                "slug": slug,
                "checked": checks.len(),
                "thumbnails": checks,
            }))
        }
    }
}

fn write_packaging_atomic(vault: &StudioVault, slug: &ProjectSlug, content: &str) -> Result<()> {
    let proj_dir = vault.scaffold_project_dirs(slug)?;
    let confined = ConfinedPath::new(&proj_dir, Path::new("PACKAGING.md"))?;
    if let Ok(meta) = std::fs::symlink_metadata(confined.as_path())
        && meta.file_type().is_symlink()
    {
        bail!("refusing to write symlinked PACKAGING.md");
    }
    vh_core::fs::write_atomic(confined.as_path(), content.as_bytes())?;
    Ok(())
}

fn insert_packaging_titles(md: &str, additions: &[String]) -> String {
    let mut lines: Vec<String> = md.lines().map(ToOwned::to_owned).collect();
    let mut titles_heading_idx: Option<usize> = None;
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('#') {
            let h = rest.trim_start_matches('#').trim().to_ascii_lowercase();
            if h.contains("title") {
                titles_heading_idx = Some(idx);
                break;
            }
        }
    }

    if let Some(start_idx) = titles_heading_idx {
        let mut insert_at = lines.len();
        for (idx, line) in lines.iter().enumerate().skip(start_idx + 1) {
            if line.trim_start().starts_with('#') {
                insert_at = idx;
                break;
            }
        }
        // Place before trailing blank lines preceding the next section heading.
        while insert_at > start_idx + 1 && lines[insert_at - 1].trim().is_empty() {
            insert_at -= 1;
        }
        for (offset, title) in additions.iter().enumerate() {
            lines.insert(insert_at + offset, format!("- {title}"));
        }
        let mut out = lines.join("\n");
        out.push('\n');
        out
    } else {
        let mut out = md.to_owned();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("\n## Titles\n\n");
        for title in additions {
            let _ = writeln!(out, "- {title}");
        }
        out
    }
}

fn parse_packaging_titles(md: &str) -> Vec<String> {
    let mut in_titles = false;
    let mut out = Vec::new();
    for line in md.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix('#') {
            let h = heading.trim_start_matches('#').trim().to_ascii_lowercase();
            in_titles = h.contains("title");
            continue;
        }
        if in_titles {
            if let Some(rest) = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
            {
                let clean = rest.trim();
                if !clean.is_empty() {
                    out.push(clean.to_owned());
                }
            } else if let Some((num, rest)) = trimmed.split_once(". ")
                && !num.is_empty()
                && num.chars().all(|c| c.is_ascii_digit())
            {
                let clean = rest.trim();
                if !clean.is_empty() {
                    out.push(clean.to_owned());
                }
            }
        }
    }
    out
}

fn parse_packaging_chapters(md: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    for line in md.lines() {
        let trimmed = line
            .trim()
            .trim_start_matches('-')
            .trim_start_matches('*')
            .trim();
        let Some((ts, rest)) = trimmed.split_once(' ') else {
            continue;
        };
        if let Some(sec) = parse_mm_ss_timestamp(ts.trim()) {
            let label = rest.trim().trim_start_matches('-').trim();
            if !label.is_empty() {
                out.push((sec, label.to_owned()));
            }
        }
    }
    out
}

fn parse_mm_ss_timestamp(raw: &str) -> Option<u64> {
    let parts: Vec<&str> = raw.split(':').collect();
    match parts.as_slice() {
        [mm, ss] => {
            let m: u64 = mm.parse().ok()?;
            let s: u64 = ss.parse().ok()?;
            (s < 60).then_some(m * 60 + s)
        }
        [hh, mm, ss] => {
            let h: u64 = hh.parse().ok()?;
            let m: u64 = mm.parse().ok()?;
            let s: u64 = ss.parse().ok()?;
            (m < 60 && s < 60).then_some(h * 3600 + m * 60 + s)
        }
        _ => None,
    }
}

fn detect_image_magic(path: &Path) -> String {
    use std::io::Read as _;

    let Ok(file) = std::fs::File::open(path) else {
        return "unreadable".to_owned();
    };
    let mut bytes = Vec::with_capacity(16);
    if file.take(16).read_to_end(&mut bytes).is_err() {
        return "unreadable".to_owned();
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return "png".to_owned();
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "jpeg".to_owned();
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "webp".to_owned();
    }
    "unknown".to_owned()
}

pub fn handle_files(vault: &StudioVault, action: FilesAction) -> Result<()> {
    match action {
        FilesAction::List { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let files = vault.scan_project_files(&slug)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": files.len(),
                "files": files,
            }))
        }
        FilesAction::Trash { slug, rel_path } => {
            let slug = ProjectSlug::parse(&slug)?;
            let trashed = vault.soft_trash_project_file(&slug, &rel_path)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "rel_path": rel_path,
                "trashed_path": trashed,
            }))
        }
    }
}

pub fn handle_rights(vault: &StudioVault, action: RightsAction) -> Result<()> {
    match action {
        RightsAction::List { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let records = vault.load_asset_rights(&slug)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": records.len(),
                "records": records,
            }))
        }
        RightsAction::ExportAttributions { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let records = vault.load_asset_rights(&slug)?;
            let items: Vec<(String, String, String)> = records
                .into_iter()
                .map(|r| {
                    let credit = if r.attribution.trim().is_empty() {
                        format!("{} ({})", r.license, r.basis)
                    } else {
                        r.attribution
                    };
                    (r.rel_path, credit, r.license)
                })
                .collect();
            let path = vh_edl::write_attributions_md(&proj_dir, &items)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": items.len(),
                "path": path,
            }))
        }
    }
}

pub fn handle_review(vault: &StudioVault, action: ReviewAction) -> Result<()> {
    match action {
        ReviewAction::List { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let reviews = ledger.list_reviews(&slug)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": reviews.len(),
                "reviews": reviews,
            }))
        }
        ReviewAction::Add {
            slug,
            sha256,
            role,
            verdict,
            notes,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let hash: ArtifactHash = sha256.parse()?;
            let verdict = ReviewVerdict::parse(&verdict)
                .context("verdict must be pass|fail|dissent")?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let arts = ledger.list_artifacts(&slug)?;
            if !arts.iter().any(|artifact| artifact.sha256 == hash) {
                bail!("artifact {sha256} is not registered for project {slug}. Promote the artifact before adding a review.");
            }
            let rev = ledger.record_review(
                &slug,
                hash,
                &role,
                verdict,
                "{}",
                &notes,
                &ClientRequestId::generate(),
            )?;
            let proj = ledger.get_project(&slug)?;
            let revs = ledger.list_reviews(&slug)?;
            vault.project_obsidian_view(&proj, &arts, &revs)?;
            emit_json(&serde_json::json!({ "ok": true, "review": rev }))
        }
        ReviewAction::Advance {
            slug,
            stage,
            sha256,
            role,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let target = LifecycleStage::parse(&stage).context("invalid stage")?;
            let hash = sha256.map(|s| s.parse()).transpose()?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let seq = ledger.advance_stage(
                &slug,
                target,
                hash,
                &role,
                &ClientRequestId::generate(),
            )?;
            let proj = ledger.get_project(&slug)?;
            let arts = ledger.list_artifacts(&slug)?;
            let revs = ledger.list_reviews(&slug)?;
            vault.project_obsidian_view(&proj, &arts, &revs)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "ledger_seq": seq,
                "stage": target,
            }))
        }
    }
}

pub fn handle_annotation(vault: &StudioVault, action: AnnotationAction) -> Result<()> {
    match action {
        AnnotationAction::List { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let annotations = ledger.list_annotations(&slug)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": annotations.len(),
                "annotations": annotations,
            }))
        }
        AnnotationAction::Add {
            slug,
            frame_ms,
            note,
            x_norm,
            y_norm,
            sha256,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let hash = sha256.map(|s| s.parse()).transpose()?;
            let ann = FrameAnnotation {
                annotation_id: format!("ann-{}", ulid::Ulid::new()),
                project_slug: slug,
                artifact_sha256: hash,
                frame_ms,
                x_norm: x_norm.clamp(0.0, 1.0),
                y_norm: y_norm.clamp(0.0, 1.0),
                note,
                status: AnnotationStatus::Open,
                created_at: jiff::Timestamp::now().to_string(),
            };
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let seq = ledger.add_annotation(&ann, &ClientRequestId::generate())?;
            emit_json(&serde_json::json!({
                "ok": true,
                "ledger_seq": seq,
                "annotation": ann,
            }))
        }
        AnnotationAction::Resolve {
            slug,
            annotation_id,
            status,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let parsed_status = match status.trim().to_ascii_lowercase().as_str() {
                "open" => AnnotationStatus::Open,
                "dispatched" => AnnotationStatus::Dispatched,
                "fixed" | "resolved" => AnnotationStatus::Fixed,
                "verified" => AnnotationStatus::Verified,
                other => bail!("invalid annotation status '{other}' (open|dispatched|fixed|verified)"),
            };
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let seq = ledger.update_annotation_status(
                &slug,
                &annotation_id,
                parsed_status,
                &ClientRequestId::generate(),
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "ledger_seq": seq,
                "slug": slug,
                "annotation_id": annotation_id,
                "status": parsed_status,
            }))
        }
    }
}

pub fn handle_critic(vault: &StudioVault, action: CriticAction) -> Result<()> {
    match action {
        CriticAction::List { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            // Ensure schema exists first via Ledger::open.
            let _ledger = Ledger::open(&vault.ledger_path())?;
            let conn = rusqlite::Connection::open(vault.ledger_path())?;
            let mut stmt = conn.prepare(
                "SELECT verdict_id, artifact_sha256, payload_json
                 FROM critic_verdicts
                 WHERE project_slug = ?1
                 ORDER BY evaluated_at DESC, rowid DESC",
            )?;
            let rows = stmt.query_map(rusqlite::params![slug.as_str()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            let mut verdicts = Vec::new();
            for row in rows {
                let (verdict_id, sha_opt, payload_json) = row?;
                let verdict: CriticVerdict = serde_json::from_str(&payload_json)?;
                verdicts.push(serde_json::json!({
                    "verdict_id": verdict_id,
                    "project_slug": slug,
                    "artifact_sha256": sha_opt,
                    "verdict": verdict,
                }));
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": verdicts.len(),
                "verdicts": verdicts,
            }))
        }
        CriticAction::Submit {
            slug,
            status,
            reviewer,
            slop_flags,
            findings,
            contact_sheet,
            sha256,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let parsed_status =
                CriticStatus::parse(&status).context("status must be ship|revise|reject")?;
            let sha = sha256.map(|s| s.parse()).transpose()?;
            let verdict = CriticVerdict {
                reviewer_role: reviewer,
                status: parsed_status,
                slop_flags,
                findings,
                contact_sheet_path: contact_sheet,
                evaluated_at: jiff::Timestamp::now().to_string(),
            };
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let rec = ledger.record_critic_verdict(&slug, sha, &verdict)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "verdict": rec,
                "shipping": rec.verdict.status == CriticStatus::Ship,
            }))
        }
    }
}

pub fn handle_scorecard(vault: &StudioVault, action: ScorecardAction) -> Result<()> {
    match action {
        ScorecardAction::Show { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let latest = ledger
                .latest_scorecard_json(&slug)?
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "present": latest.is_some(),
                "scorecard": latest,
            }))
        }
        ScorecardAction::History { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let events: Vec<_> = ledger
                .list_events(&slug)?
                .into_iter()
                .filter(|e| e.event_type == "scorecard.recorded")
                .collect();
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": events.len(),
                "events": events,
            }))
        }
    }
}

pub fn handle_task(vault: &StudioVault, action: TaskAction) -> Result<()> {
    let mut ledger = Ledger::open(&vault.ledger_path())?;
    match action {
        TaskAction::List {
            workspace,
            status,
            limit,
        } => {
            let parsed_status = match status {
                Some(ref s) => Some(
                    TaskStatus::parse(s)
                        .with_context(|| format!("invalid task status '{s}'"))?,
                ),
                None => None,
            };
            let tasks = ledger.list_tasks(workspace.as_deref(), parsed_status, limit)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "count": tasks.len(),
                "tasks": tasks,
            }))
        }
        TaskAction::Get { task_id } => {
            let task = ledger
                .get_task(&task_id)?
                .with_context(|| format!("task not found: '{task_id}'"))?;
            emit_json(&serde_json::json!({
                "ok": true,
                "task": task,
            }))
        }
        TaskAction::Wait {
            task_id,
            until,
            timeout_s,
        } => {
            let (effective_timeout_s, provider_cap_s) = clamp_wait_timeout_s(timeout_s);
            let initial = ledger
                .get_task(&task_id)?
                .with_context(|| format!("task not found: '{task_id}'"))?;
            let start_step = initial.current_step.clone();
            let start_updated = initial.updated_ms;
            let mut latest = initial;
            let mut woke_early = latest.status.is_terminal();

            if !woke_early && effective_timeout_s > 0 {
                let deadline = Instant::now() + Duration::from_secs(effective_timeout_s);
                while Instant::now() < deadline {
                    let rem = deadline.saturating_duration_since(Instant::now());
                    std::thread::sleep(rem.min(Duration::from_millis(25)));
                    if let Ok(Some(cur)) = ledger.get_task(&task_id) {
                        latest = cur;
                        let done = match until.as_str() {
                            "step" | "milestone" => {
                                latest.status.is_terminal()
                                    || latest.current_step != start_step
                                    || latest.updated_ms != start_updated
                            }
                            _ => latest.status.is_terminal(),
                        };
                        if done {
                            woke_early = true;
                            break;
                        }
                    }
                }
            }

            emit_json(&serde_json::json!({
                "ok": true,
                "until": until,
                "woke_early": woke_early,
                "effective_timeout_s": effective_timeout_s,
                "provider_cap_s": provider_cap_s,
                "task": latest,
            }))
        }
        TaskAction::Cancel { task_id, reason } => {
            let task = ledger.cancel_task(&task_id, reason.as_deref())?;
            emit_json(&serde_json::json!({
                "ok": true,
                "task": task,
            }))
        }
        TaskAction::Resume { task_id, next_step } => {
            let task = ledger.resume_task(&task_id, &next_step)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "task": task,
            }))
        }
    }
}

pub fn handle_approval(vault: &StudioVault, action: ApprovalAction) -> Result<()> {
    match action {
        ApprovalAction::Request {
            slug,
            action_class,
            target,
            cost_ceiling,
            blast_radius,
            rollback_plan,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let cls = ActionClass::parse(&action_class).context("invalid action_class")?;
            // An empty cost is refused for spend by the ledger; other classes cost nothing.
            let default_cost = if cls == ActionClass::Spend { "" } else { "$0" };
            let cost_ceiling = cost_ceiling.unwrap_or_else(|| default_cost.to_owned());
            let project_dir = vault.project_dir(&slug);
            if let Some(why) = vh_codefilm::flow_spend_is_off(&project_dir, cls, &slug, &target) {
                anyhow::bail!("{why}");
            }
            let action_hash = vh_codefilm::approval_action_hash(&project_dir, cls, &slug, &target);
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let apr = ledger.request_approval(
                &slug,
                cls,
                action_hash,
                &target,
                &cost_ceiling,
                &blast_radius,
                &rollback_plan,
                3600,
                &ClientRequestId::generate(),
            )?;
            emit_json(&serde_json::json!({ "ok": true, "approval": apr }))
        }
        ApprovalAction::Decide {
            approval_id,
            decision,
        } => {
            let dec = ApprovalDecision::parse(&decision)
                .context("decision must be approved|denied")?;
            // Anyone with a shell (including an agent) can run the CLI, so it may only deny.
            // Approving happens in the Clipnic window.
            if dec != ApprovalDecision::Denied {
                anyhow::bail!("{}", vh_ledger::HUMAN_ONLY_APPROVAL);
            }
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            ledger.decide_approval(
                &approval_id,
                dec,
                vh_core::DecisionChannel::Agent,
                &ClientRequestId::generate(),
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "approval_id": approval_id,
                "decision": dec,
            }))
        }
        ApprovalAction::List { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let approvals = ledger.list_approvals(&slug)?;
            emit_json(&serde_json::json!({ "ok": true, "approvals": approvals }))
        }
    }
}

pub fn handle_verify(
    vault: &StudioVault,
    slug: &str,
    input: Option<&std::path::Path>,
) -> Result<()> {
    let slug = ProjectSlug::parse(slug)?;
    let mut ledger = Ledger::open(&vault.ledger_path())?;
    let card = vh_score::evaluate_project_with_input(vault, &ledger, &slug, input)?;
    let payload = serde_json::to_string(&card)?;
    let seq = ledger.record_scorecard(
        &slug,
        card.artifact_sha256,
        card.total_score,
        &card.grade,
        card.ready_for_human_accept,
        &payload,
        &ClientRequestId::generate(),
    )?;
    emit_json(&serde_json::json!({
        "ok": true,
        "ledger_seq": seq,
        "scorecard": card,
    }))
}

pub fn handle_deliver(vault: &StudioVault, slug: &str, caveats: &str) -> Result<()> {
    let slug = ProjectSlug::parse(slug)?;
    let ledger = Ledger::open(&vault.ledger_path())?;
    let proj = ledger.get_project(&slug)?;
    let arts = ledger.list_artifacts(&slug)?;
    let proj_dir = vault.project_dir(&slug);
    let mut mp4s = Vec::new();
    let mut missing = Vec::new();
    for a in arts {
        let p = proj_dir.join(&a.rel_path);
        if p.is_file() {
            mp4s.push((p, a.sha256));
        } else {
            missing.push(a.rel_path);
        }
    }
    if !missing.is_empty() {
        bail!("Missing promoted files: {}", missing.join(", "));
    }
    let summary =
        vh_edl::export_ready_ones_and_handoff(&proj_dir, &proj.title, &mp4s, caveats, |copy| {
            vh_produce::verify::measure_loudness(copy).0
        })?;
    emit_json(&serde_json::json!({
        "ok": true,
        "delivery": summary,
    }))
}

pub fn handle_route(intent: &ProductionIntent) -> Result<()> {
    let recommendation = EngineRouter::recommend(intent);
    emit_json(&serde_json::json!({
        "ok": true,
        "recommendation": recommendation,
    }))
}

pub fn handle_design(vault: &StudioVault, action: DesignAction) -> Result<()> {
    match action {
        DesignAction::Index { category } => {
            let mut picks = vault.load_design_catalog()?;
            if let Some(ref cat) = category {
                let needle = cat.trim().to_ascii_lowercase();
                picks.retain(|p| p.category.to_ascii_lowercase().contains(&needle));
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "count": picks.len(),
                "picks": picks,
            }))
        }
        DesignAction::Search { query } => {
            let needle = query.trim().to_ascii_lowercase();
            let picks: Vec<_> = vault
                .load_design_catalog()?
                .into_iter()
                .filter(|p| {
                    p.name.to_ascii_lowercase().contains(&needle)
                        || p.repo_or_url.to_ascii_lowercase().contains(&needle)
                        || p.category.to_ascii_lowercase().contains(&needle)
                        || p.flags.to_ascii_lowercase().contains(&needle)
                })
                .collect();
            let doc_hits = vault.search_vault(&query, Some("design"))?;
            emit_json(&serde_json::json!({
                "ok": true,
                "pick_count": picks.len(),
                "picks": picks,
                "doc_hits": doc_hits,
            }))
        }
        DesignAction::Board { id } => {
            let normalized = id.trim().to_ascii_uppercase();
            let board = vault
                .load_design_boards()
                .into_iter()
                .find(|b| b.id == normalized)
                .with_context(|| format!("unknown design board '{id}' (expected D1..D9)"))?;
            emit_json(&serde_json::json!({
                "ok": true,
                "board": board,
            }))
        }
        DesignAction::SlopList => {
            let docs = vault.load_design_docs()?;
            let banlist = docs
                .into_iter()
                .find(|d| d.slug == "slop-banlist")
                .context("Design Craft/SLOP-BANLIST.md not found in studio-vault")?;
            emit_json(&serde_json::json!({
                "ok": true,
                "doc": banlist,
            }))
        }
        DesignAction::Sync { from } => {
            let report = vault.sync_design_craft_from(&from)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "report": report,
            }))
        }
    }
}

pub fn handle_doctor(vault: &StudioVault) -> Result<()> {
    let media = doctor(&GuardConfig::default());
    let herdr = HerdrDriver::detect();
    let remotion_preflight = Remotion21stAdapter.preflight().ok();
    let fframes_preflight = FFramesAdapter::default().preflight().ok();
    let sculta = ScultaAdapter::default().doctor();
    let flow = flow_doctor(vault.root());
    let vault_health = vault.brain_health().ok();
    let design_repos = vault.load_design_catalog().unwrap_or_default();
    let roles = vault.load_ai_team().unwrap_or_default();
    let (captions_ok, captions_detail) = vh_transcript::engine::doctor();
    let polish_script = home_dir().map_or_else(
        || PathBuf::from(".claude/skills/video-polish/scripts/polish.sh"),
        |h| h.join(".claude/skills/video-polish/scripts/polish.sh"),
    );
    let vh_mcp_sibling = std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("clipnic-mcp"))
        .is_some_and(|p| p.is_file());
    let vh_mcp_present = find_in_path("clipnic-mcp").is_some() || vh_mcp_sibling;
    let brain_mcp_script = vault.root().join("scripts/brain_mcp_server.py");

    emit_json(&serde_json::json!({
        "ok": media.ffmpeg_ok && media.ffprobe_ok,
        "vault_root": vault.root(),
        "ai_team_roles": roles.len(),
        "pillars": {
            "media": {
                "ffmpeg_ok": media.ffmpeg_ok,
                "ffprobe_ok": media.ffprobe_ok,
                "ffplay_ok": find_in_path("ffplay").is_some(),
                "detail": media,
            },
            "ai_engines": {
                "agy": find_in_path("agy").is_some(),
                "claude": find_in_path("claude").is_some(),
                "codex": find_in_path("codex").is_some(),
            },
            "herdr": herdr,
            "remotion_21st": {
                "preflight": remotion_preflight,
                "cli_21st_installed": find_in_path("21st").is_some(),
            },
            "fframes": fframes_preflight,
            "sculta": sculta,
            "video_polish": {
                "podman": find_in_path("podman").is_some(),
                "polish_script_present": polish_script.is_file(),
                "polish_script_path": polish_script,
                "nvidia_smi": find_in_path("nvidia-smi").is_some(),
            },
            "captions": {
                "ok": captions_ok,
                "detail": captions_detail,
                "python3": find_in_path("python3").is_some(),
            },
            "google_flow": flow,
            "brainstein_vault": {
                "agents": vault_health.as_ref().map_or(roles.len(), |h| h.agent_count),
                "skills": vault_health.as_ref().map_or(0, |h| h.skill_count),
                "workflows": vault_health.as_ref().map_or(0, |h| h.workflow_count),
                "wiki_notes": vault_health.as_ref().map_or(0, |h| h.wiki_note_count),
                "design_craft_repos": design_repos.len(),
                "broken_links": vault_health.as_ref().map_or(0, |h| h.broken_paths.len()),
                "health": vault_health,
            },
            "mcp_servers": {
                "clipnic_mcp_binary": vh_mcp_present,
                "clipnic_mcp_subcommand": true,
                "brain_mcp_server_py": brain_mcp_script.is_file(),
                "brain_mcp_server_path": brain_mcp_script,
            },
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_syncs_sidebar() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let vault = StudioVault::new(tmp.path());
        handle_project(
            &vault,
            ProjectAction::New {
                slug: "demo".into(),
                title: "Demo".into(),
                kind: "recorded".into(),
            },
        )?;
        handle_project(
            &vault,
            ProjectAction::Archive {
                slug: "demo".into(),
            },
        )?;
        assert!(
            tmp.path()
                .join("Projects/Archived/demo/PROJECT.md")
                .is_file()
        );
        let ledger = Ledger::open(&vault.ledger_path())?;
        assert!(ledger.list_projects()?.is_empty());
        assert!(ledger.sidebar_projects()?[0].1.archived);
        Ok(())
    }
    #[test]
    fn packaging_failed_publish_cleans_up_temp() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let slug = ProjectSlug::parse("demo").unwrap();
        let project = vault.scaffold_project_dirs(&slug).unwrap();
        std::fs::create_dir(project.join("PACKAGING.md")).unwrap();
        assert!(write_packaging_atomic(&vault, &slug, "titles").is_err());
        assert!(!std::fs::read_dir(project).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
    }


    fn delivery_fixture() -> (tempfile::TempDir, StudioVault, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let slug = ProjectSlug::parse("delivery-test").unwrap();
        let project = vault.project_dir(&slug);
        std::fs::create_dir_all(&project).unwrap();
        let path = project.join("final.mp4");
        std::fs::write(&path, b"no audio stream").unwrap();
        let sha = vh_media::sha256_file(&path).unwrap();
        let mut ledger = Ledger::open(&vault.ledger_path()).unwrap();
        ledger
            .create_project(
                &slug,
                "Test",
                ProjectKind::Recorded,
                "delivery-test",
                &ClientRequestId::generate(),
            )
            .unwrap();
        ledger
            .record_promoted_artifact(
                &slug,
                sha,
                "final.mp4",
                "test",
                "{}",
                "test",
                &ClientRequestId::generate(),
            )
            .unwrap();
        (tmp, vault, project)
    }

    #[test]
    fn round2_missing_promoted() {
        let (_tmp, vault, project) = delivery_fixture();
        std::fs::remove_file(project.join("final.mp4")).unwrap();
        let err = handle_deliver(&vault, "delivery-test", "").unwrap_err();
        assert!(err.to_string().contains("final.mp4"));
        assert!(!project.join("HANDOFF.md").exists());
    }

    #[test]
    fn delivery_reports_missing_loudness() {
        let (_tmp, vault, project) = delivery_fixture();
        handle_deliver(&vault, "delivery-test", "").unwrap();
        let md = std::fs::read_to_string(project.join("HANDOFF.md")).unwrap();
        assert!(
            md.contains("not measured") && !md.contains("-14.0 LUFS"),
            "{md}"
        );
    }

    #[test]
    fn detect_image_magic_reads_bounded_header_only() {
        let dir = tempfile::tempdir().expect("tempdir");

        let png = dir.path().join("sample.png");
        let mut png_bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png_bytes.resize(65_536, 0xAA);
        std::fs::write(&png, &png_bytes).expect("write png");
        assert_eq!(detect_image_magic(&png), "png");

        let jpg = dir.path().join("sample.jpg");
        std::fs::write(&jpg, [0xFF, 0xD8, 0xFF]).expect("write jpg");
        assert_eq!(detect_image_magic(&jpg), "jpeg");

        let webp = dir.path().join("sample.webp");
        std::fs::write(&webp, b"RIFF1234WEBPextra").expect("write webp");
        assert_eq!(detect_image_magic(&webp), "webp");

        let txt = dir.path().join("sample.txt");
        std::fs::write(&txt, b"plain text").expect("write txt");
        assert_eq!(detect_image_magic(&txt), "unknown");
    }

    #[cfg(unix)]
    #[test]
    fn vault_python_script_refuses_symlinks_and_enforces_timeout() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("tempdir");
        let outside = dir.path().join("outside.py");
        std::fs::write(&outside, "print('owned')\n").expect("write outside");

        // Case 1: symlinked scripts/ directory must be refused
        let vault1 = dir.path().join("vault1");
        std::fs::create_dir_all(&vault1).expect("mkdir vault1");
        let outside_dir = dir.path().join("outside_scripts");
        std::fs::create_dir_all(&outside_dir).expect("mkdir outside_scripts");
        std::fs::write(outside_dir.join("eval_brain.py"), "print('hi')\n").expect("write script");
        symlink(&outside_dir, vault1.join("scripts")).expect("symlink scripts dir");
        let err = run_vault_python_script(&vault1, "eval_brain.py", Duration::from_secs(5))
            .expect_err("symlinked scripts/ dir must be refused");
        assert!(err.to_string().contains("symlinked"));

        // Case 2: symlinked script file must be refused
        let vault2 = dir.path().join("vault2");
        std::fs::create_dir_all(vault2.join("scripts")).expect("mkdir scripts");
        symlink(&outside, vault2.join("scripts/audit_brain.py")).expect("symlink script file");
        let err = run_vault_python_script(&vault2, "audit_brain.py", Duration::from_secs(5))
            .expect_err("symlinked script file must be refused");
        assert!(err.to_string().contains("symlinked"));

        // Case 3: hanging script must be killed and reaped on timeout
        if crate::find_in_path("python3").is_some() {
            let vault3 = dir.path().join("vault3");
            std::fs::create_dir_all(vault3.join("scripts")).expect("mkdir scripts");
            std::fs::write(
                vault3.join("scripts/eval_brain.py"),
                "import time\ntime.sleep(30)\n",
            )
            .expect("write sleep script");
            let start = Instant::now();
            let err = run_vault_python_script(&vault3, "eval_brain.py", Duration::from_millis(200))
                .expect_err("hanging script must time out");
            assert!(err.to_string().contains("timed out"));
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "timeout did not trigger promptly: {:?}",
                start.elapsed()
            );
        }
    }
}
