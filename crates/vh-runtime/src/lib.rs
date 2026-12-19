//! Clipnic native multi-engine streaming runtime, cross-model prompt
//! builder, and optional background worker pool.

pub mod diagnostics;
pub mod engine;
pub mod laya;
pub mod models;
pub mod prompt;
pub mod protocol;
pub mod room;
pub mod skill_router;

pub use diagnostics::{
    DEFAULT_MAX_BACKUPS, DEFAULT_MAX_LOG_BYTES, DiagnosticsEntry, StudioDiagnosticsLog,
    read_recent_log_lines, redact_secrets,
};
pub use engine::{
    BoundedUtf8Buffer, CapPolicy, EngineRunner, MAX_RESPONSE_BYTES, McpStdioAttachment,
    ModelOption, PreparedCommand, RunHandle, RunRequest, RuntimeError, StreamEvent,
    TempMcpConfigGuard, available_models, build_agy_cmd, build_claude_cmd, build_codex_cmd,
    build_command, engine_installed, find_engine_binary, is_scrubbed_env_key, parse_ndjson_line,
    prepare_command, resolve_agy_model_and_effort, truncate_utf8_prefix, truncate_utf8_suffix,
};

pub use laya::{
    CalibratedDecision, DEFAULT_LAYA_TIMEOUT_SECS, DecisionAuthority, DecisionBackendUsed,
    LayaDecisionEngine, LayaDoctorReport, LayaPolicyError, MAX_SUBPROCESS_OUTPUT_BYTES,
    ProposedAction, verify_authority_allowed,
};
pub use prompt::{
    BuiltPrompt, HistoryTurn, MAX_ACTIVE_SKILL_CHARS, MAX_RECOMMENDED_ROUTES_CHARS,
    MAX_SOUL_MARKDOWN_CHARS, PromptExtras, PromptInput, STUDIO_MCP_ROUTING_GUIDANCE,
    UntrustedBlock, build_prompt, build_prompt_with_extras, estimate_extras_system_bytes,
    format_brain_uri, format_skill_uri, sanitize_untrusted_tag, verify_camel_boundaries,
};
pub use room::{
    MAX_AUTO_SUMMONS_PER_ROUND, MAX_ROOM_HOPS, SpecialistTurnPlan, build_handoff_context,
    parse_mentions_with_aliases, plan_team_turns,
};
pub use skill_router::{
    MAX_RESOLVED_SKILL_CHARS, RecommendedRoute, ResolvedSkillKind, ResolvedSkillPayload,
    STUDIO_MCP_SERVER_NAME, binary_dir_for_prepend_path, build_mcp_attachment_for_run,
    build_recommended_routes_hint, build_studio_env_for_run, is_conversational_message,
    recommend_routes, resolve_explicit_slash_or_action, resolve_library_skill_action,
    resolve_library_workflow_action,
};

use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;
use vh_core::{AgentSlotKind, HerdrAgentState};
use vh_herdr::HerdrDriver;

/// High-level state of an optional background worker tab without exposing
/// terminal-multiplexer terminology to the chat UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkerState {
    Working,
    Blocked,
    Idle,
    Done,
    Offline,
}

impl From<HerdrAgentState> for WorkerState {
    fn from(value: HerdrAgentState) -> Self {
        match value {
            HerdrAgentState::Working => Self::Working,
            HerdrAgentState::Blocked => Self::Blocked,
            HerdrAgentState::Idle => Self::Idle,
            HerdrAgentState::Done => Self::Done,
            _ => Self::Offline,
        }
    }
}

/// Snapshot of a single background studio worker slot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerSnapshot {
    pub slot: AgentSlotKind,
    pub role_label: String,
    pub state: WorkerState,
    pub attached: bool,
    pub last_activity: Option<String>,
}

#[derive(Debug, Error)]
pub enum WorkerPoolError {
    #[error("background worker runtime is not available on this host")]
    Unavailable,

    #[error("no active background worker is attached to slot {0}")]
    SlotOffline(String),

    #[error("background worker operation failed: {0}")]
    Backend(String),
}

/// Optional background worker pool backed by isolated background tabs.
///
/// Interactive chat runs directly through `EngineRunner`; this pool is only used
/// when dispatching long-running studio briefs to background specialist workers.
#[derive(Debug, Clone)]
pub struct BackgroundWorkerPool {
    driver: Option<HerdrDriver>,
    detection: vh_herdr::HerdrDetection,
}

impl BackgroundWorkerPool {
    pub fn stop_tab(&self, tab: &str) -> Result<(), WorkerPoolError> {
        self.driver
            .as_ref()
            .ok_or(WorkerPoolError::Unavailable)?
            .stop_worker_tab(tab)
            .map_err(|e| WorkerPoolError::Backend(e.to_string()))
    }

    /// Probes the local host for the optional background worker runtime.
    pub fn detect() -> Self {
        let detection = HerdrDriver::detect();
        Self {
            driver: detection.binary_path.clone().map(HerdrDriver::new),
            detection,
        }
    }

    pub fn is_available(&self) -> bool {
        self.driver.is_some()
    }

    /// Polls all configured background worker slots passively.
    pub fn poll_workers(&self) -> Vec<WorkerSnapshot> {
        let Some(ref driver) = self.driver else {
            return Vec::new();
        };
        driver
            .poll_slots()
            .into_iter()
            .map(|snap| WorkerSnapshot {
                slot: snap.slot,
                role_label: snap.assigned_role,
                state: WorkerState::from(snap.state),
                attached: snap.pane_id.is_some(),
                last_activity: snap.last_activity,
            })
            .collect()
    }

    /// Spawns a non-focused background specialist worker tab with non-secret studio env options.
    pub fn spawn_specialist_worker_with_options(
        &self,
        label: &str,
        agent_name: &str,
        engine: vh_core::EngineKind,
        cwd: &Path,
        options: &vh_herdr::WorkerLaunchOptions,
    ) -> Result<vh_herdr::SpawnedWorker, WorkerPoolError> {
        let driver = self.driver.as_ref().ok_or(WorkerPoolError::Unavailable)?;
        let kind = match engine {
            vh_core::EngineKind::Agy => "agy",
            vh_core::EngineKind::Claude => "claude",
            vh_core::EngineKind::Codex => "codex",
        };
        driver
            .spawn_background_worker_with_options(label, agent_name, kind, cwd, options)
            .map_err(|e| WorkerPoolError::Backend(e.to_string()))
    }

    /// Writes a CaMeL-fenced structured specialist brief and dispatches it to a worker pane.
    pub fn dispatch_structured_brief(
        &self,
        pane_id: &vh_core::HerdrPaneId,
        brief_path: &Path,
        spec: &vh_herdr::WorkerBriefSpec,
    ) -> Result<(), WorkerPoolError> {
        let driver = self.driver.as_ref().ok_or(WorkerPoolError::Unavailable)?;
        driver
            .dispatch_structured_brief(pane_id, brief_path, spec)
            .map(|_| ())
            .map_err(|e| WorkerPoolError::Backend(e.to_string()))
    }

    /// Polls one background specialist worker's state cleanly without throwing UI errors.
    pub fn poll_worker_state(&self, target: &str) -> WorkerState {
        let Some(ref driver) = self.driver else {
            return WorkerState::Offline;
        };
        driver
            .poll_worker_state(target)
            .map_or(WorkerState::Offline, WorkerState::from)
    }

    /// Returns local runtime detection metadata for `clipnic doctor` and diagnostics.
    pub fn detection(&self) -> vh_herdr::HerdrDetection {
        self.detection.clone()
    }
}
