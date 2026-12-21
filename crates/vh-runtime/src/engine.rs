//! Native multi-engine NDJSON streaming runner for `Claude`, `Codex`, and `Agy`.
//!
//! Spawns local CLI tools in isolated process groups without a shell, strips
//! sensitive environment keys, parses streaming NDJSON into `StreamEvent`s, and
//! enforces O(1) amortized UTF-8-safe memory caps on responses.

mod steer;
use crate::prompt::BuiltPrompt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;
use vh_core::{EngineKind, ExecutionMode, ReasoningEffort, StudioArtifactCard, ToolStepRecord};

/// Maximum retained bytes for the bounded assistant response buffer (512 KiB).
pub const MAX_RESPONSE_BYTES: usize = 512 * 1024;

/// Maximum single NDJSON stdout line read before truncating the line safely.
const MAX_STDOUT_LINE_BYTES: usize = 512 * 1024;

/// Maximum captured stderr bytes per engine invocation.
const MAX_STDERR_BYTES: usize = 64 * 1024;

/// Maximum summary character count for compact tool-step rows.
const MAX_SUMMARY_CHARS: usize = 220;

/// Sensitive environment keys stripped from spawned engine subprocesses.
const SCRUBBED_ENV_KEYS: &[&str] = &[
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "ELEVENLABS_API_KEY",
    "FAL_KEY",
    "REPLICATE_API_TOKEN",
    "PEXELS_API_KEY",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "GOOGLE_AI_API_KEY",
    "CLIPNIC_MCP_HTTP_TOKEN",
    "VH_MCP_HTTP_TOKEN",
];

/// Dangerous dynamic loader, runtime, and shell injection variables blocked from per-run env forwarding.
const DANGEROUS_INJECTION_ENV_KEYS: &[&str] = &[
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "NODE_OPTIONS",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "BASH_ENV",
    "ENV",
    "PROMPT_COMMAND",
    "SHELLOPTS",
    "PS4",
];

fn is_valid_posix_env_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Returns `true` if `key` is empty, malformed, sensitive, or a dangerous loader/shell
/// injection variable that must never be forwarded into spawned engine or MCP subprocesses.
pub fn is_scrubbed_env_key(key: &str) -> bool {
    if !is_valid_posix_env_key(key) {
        return true;
    }
    SCRUBBED_ENV_KEYS
        .iter()
        .chain(DANGEROUS_INJECTION_ENV_KEYS.iter())
        .any(|blocked| blocked.eq_ignore_ascii_case(key))
}

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("working directory does not exist: {0}")]
    WorkingDirMissing(PathBuf),

    #[error("engine binary not found for {0}")]
    BinaryMissing(String),

    #[error("failed to write temporary per-run MCP config: {0}")]
    McpConfigWrite(#[source] std::io::Error),

    #[error("failed to spawn {engine}: {source}")]
    SpawnFailed {
        engine: String,
        #[source]
        source: std::io::Error,
    },
}

/// Retention policy for `BoundedUtf8Buffer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapPolicy {
    /// Keep the leading bytes up to `max_bytes` and drop trailing overflow.
    KeepHead,
    /// Keep the most recent bytes up to `max_bytes` by evicting oldest chunks in O(1).
    KeepTail,
}

/// O(1) amortized UTF-8-safe bounded text buffer.
#[derive(Debug, Clone)]
pub struct BoundedUtf8Buffer {
    max_bytes: usize,
    policy: CapPolicy,
    chunks: VecDeque<String>,
    total_bytes: usize,
    truncated: bool,
}

impl BoundedUtf8Buffer {
    pub fn new(max_bytes: usize, policy: CapPolicy) -> Self {
        Self {
            max_bytes,
            policy,
            chunks: VecDeque::new(),
            total_bytes: 0,
            truncated: false,
        }
    }

    pub fn response() -> Self {
        Self::new(MAX_RESPONSE_BYTES, CapPolicy::KeepHead)
    }

    pub fn len_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn is_empty(&self) -> bool {
        self.total_bytes == 0
    }

    pub fn was_truncated(&self) -> bool {
        self.truncated
    }

    /// Appends text while strictly preserving valid `UTF-8` char boundaries and `max_bytes`.
    pub fn push_str(&mut self, incoming: &str) {
        if incoming.is_empty() || self.max_bytes == 0 {
            if !incoming.is_empty() && self.max_bytes == 0 {
                self.truncated = true;
            }
            return;
        }

        match self.policy {
            CapPolicy::KeepHead => {
                let remaining = self.max_bytes.saturating_sub(self.total_bytes);
                if remaining == 0 {
                    self.truncated = true;
                    return;
                }
                if incoming.len() <= remaining {
                    self.total_bytes += incoming.len();
                    self.chunks.push_back(incoming.to_owned());
                } else {
                    let prefix = truncate_utf8_prefix(incoming, remaining);
                    if !prefix.is_empty() {
                        self.total_bytes += prefix.len();
                        self.chunks.push_back(prefix.to_owned());
                    }
                    self.truncated = true;
                }
            }
            CapPolicy::KeepTail => {
                if incoming.len() >= self.max_bytes {
                    self.chunks.clear();
                    let suffix = truncate_utf8_suffix(incoming, self.max_bytes);
                    self.total_bytes = suffix.len();
                    if !suffix.is_empty() {
                        self.chunks.push_back(suffix.to_owned());
                    }
                    if incoming.len() > self.max_bytes {
                        self.truncated = true;
                    }
                    return;
                }

                self.total_bytes += incoming.len();
                self.chunks.push_back(incoming.to_owned());

                while self.total_bytes > self.max_bytes {
                    self.truncated = true;
                    let excess = self.total_bytes - self.max_bytes;
                    let front_len = self.chunks.front().map_or(0, String::len);
                    if front_len <= excess {
                        if let Some(dropped) = self.chunks.pop_front() {
                            self.total_bytes = self.total_bytes.saturating_sub(dropped.len());
                        } else {
                            break;
                        }
                    } else if let Some(front) = self.chunks.front_mut() {
                        let keep_bytes = front.len() - excess;
                        let kept = truncate_utf8_suffix(front, keep_bytes).to_owned();
                        let removed = front.len() - kept.len();
                        let now_empty = kept.is_empty();
                        *front = kept;
                        self.total_bytes = self.total_bytes.saturating_sub(removed);
                        if now_empty {
                            self.chunks.pop_front();
                        }
                        break;
                    } else {
                        break;
                    }
                }
            }
        }
    }

    pub fn snapshot(&self) -> String {
        let mut out = String::with_capacity(self.total_bytes);
        for chunk in &self.chunks {
            out.push_str(chunk);
        }
        out
    }
}

/// Returns the longest prefix of `text` whose byte length is at most `max_bytes`,
/// snapped cleanly to a `UTF-8` character boundary.
pub fn truncate_utf8_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Returns the longest suffix of `text` whose byte length is at most `max_bytes`,
/// snapped cleanly to a `UTF-8` character boundary.
pub fn truncate_utf8_suffix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut start = text.len() - max_bytes;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// A selectable model entry for an agent engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    pub default_effort: ReasoningEffort,
    pub efforts: Vec<ReasoningEffort>,
    pub description: String,
    pub is_default: bool,
}

pub use crate::models::available_models;

struct AgyModelSpec {
    id: &'static str,
    max_effort: ReasoningEffort,
    append_effort_suffix: bool,
}

const AGY_MODEL_SPECS: &[AgyModelSpec] = &[
    AgyModelSpec {
        id: "gemini-4-neon",
        max_effort: ReasoningEffort::XHigh,
        append_effort_suffix: true,
    },
    AgyModelSpec {
        id: "gemini-4-carbon",
        max_effort: ReasoningEffort::High,
        append_effort_suffix: true,
    },
    AgyModelSpec {
        id: "gemini-4-hydrogen",
        max_effort: ReasoningEffort::XHigh,
        append_effort_suffix: true,
    },
    AgyModelSpec {
        id: "gemini-4-flash",
        max_effort: ReasoningEffort::High,
        append_effort_suffix: false,
    },
    AgyModelSpec {
        id: "gemini-pro-orchestrator-neon",
        max_effort: ReasoningEffort::Medium,
        append_effort_suffix: false,
    },
    AgyModelSpec {
        id: "gemini-pro-orchestrator",
        max_effort: ReasoningEffort::Medium,
        append_effort_suffix: false,
    },
    AgyModelSpec {
        id: "gemini-pro-orchestrator-argon",
        max_effort: ReasoningEffort::Medium,
        append_effort_suffix: false,
    },
    AgyModelSpec {
        id: "claude-opus-5-5",
        max_effort: ReasoningEffort::High,
        append_effort_suffix: true,
    },
    AgyModelSpec {
        id: "claude-sonnet-5-5",
        max_effort: ReasoningEffort::High,
        append_effort_suffix: true,
    },
];

fn strip_agy_effort_suffix(raw: &str) -> &str {
    let trimmed = raw.trim();
    for suffix in ["-xhigh", "-medium", "-high", "-low"] {
        if trimmed.len() > suffix.len()
            && trimmed[trimmed.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        {
            return &trimmed[..trimmed.len() - suffix.len()];
        }
    }
    trimmed
}

fn is_agy_model_compatible(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("gemini-") || lower.starts_with("claude-")
}

fn clamp_effort_to_max(effort: ReasoningEffort, max_effort: ReasoningEffort) -> ReasoningEffort {
    let rank = |e: ReasoningEffort| match e {
        ReasoningEffort::Low => 0u8,
        ReasoningEffort::Medium => 1,
        ReasoningEffort::High => 2,
        ReasoningEffort::XHigh => 3,
    };
    if rank(effort) <= rank(max_effort) {
        effort
    } else {
        max_effort
    }
}

/// Resolves Antigravity CLI `--model` and `--effort` flags without ever emitting
/// conflicting `--model <family>-<effort>` alongside `--effort`.
pub fn resolve_agy_model_and_effort(
    model: Option<&str>,
    effort: ReasoningEffort,
) -> (Option<String>, Option<&'static str>) {
    if let Some(raw) = model.map(str::trim).filter(|s| {
        !s.is_empty() && !s.eq_ignore_ascii_case("default") && is_agy_model_compatible(s)
    }) {
        if available_models(EngineKind::Agy)
            .iter()
            .any(|m| m.id == raw && (m.efforts.is_empty() || m.efforts.contains(&effort)))
        {
            return (Some(raw.to_owned()), None);
        }
        let base = strip_agy_effort_suffix(raw);
        if let Some(spec) = AGY_MODEL_SPECS
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(base))
        {
            if !spec.append_effort_suffix {
                return (Some(spec.id.to_owned()), None);
            }
            let clamped = clamp_effort_to_max(effort, spec.max_effort);
            return (Some(format!("{}-{}", spec.id, clamped.as_str())), None);
        }
        if base.len() < raw.len() {
            return (
                Some(format!("{}-{}", base.to_ascii_lowercase(), effort.as_str())),
                None,
            );
        }
        return (Some(raw.to_owned()), None);
    }

    (None, Some(effort.as_str()))
}

fn engine_candidates(engine: EngineKind) -> Vec<PathBuf> {
    let (env_var, bin_name) = match engine {
        EngineKind::Claude => ("CLIPNIC_CLAUDE_BIN", "claude"),
        EngineKind::Codex => ("CLIPNIC_CODEX_BIN", "codex"),
        EngineKind::Agy => ("CLIPNIC_AGY_BIN", "agy"),
    };
    if let Ok(explicit) = vh_core::compat::var(env_var)
        && !explicit.trim().is_empty()
    {
        let p = PathBuf::from(explicit.trim());
        return vh_core::proc::executable_file(&p)
            .then_some(p)
            .into_iter()
            .collect();
    }
    let mut dirs = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let local = [".local/bin", ".npm-global/bin", ".cargo/bin"].map(|d| home.join(d));
        if engine == EngineKind::Codex {
            dirs.extend(local);
        } else {
            dirs.splice(0..0, local);
        }
    }
    dirs.extend(["/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    dirs.into_iter()
        .map(|dir| dir.join(bin_name))
        .filter(|p| vh_core::proc::executable_file(p))
        .collect()
}

// Only the background catalog refresh probes binaries. Never launch a process
// from a render or installation check, or take an executable from disk cache.
static CODEX_SELECTION: Mutex<Option<(Vec<PathBuf>, Option<PathBuf>)>> = Mutex::new(None);

pub fn find_engine_binary(engine: EngineKind) -> Option<PathBuf> {
    let paths = engine_candidates(engine);
    if engine == EngineKind::Codex
        && let Some((checked, selected)) = &*CODEX_SELECTION.lock().unwrap()
        && checked == &paths
    {
        return selected.clone();
    }
    paths.into_iter().next()
}

fn codex_version(path: &Path, deadline: Instant) -> Option<(String, Vec<u64>)> {
    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = vh_core::proc::spawn_media_child(&mut cmd).ok()?;
    // Read only after exit. Excess output filling the pipe hits the same deadline.
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => {
                vh_core::proc::kill_process_group_and_reap(&mut child);
                return None;
            }
        }
    }
    let out = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let bytes = vh_core::proc::drain_pipe_bounded(out, 512);
        let _ = tx.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    let output = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()?;
    output.split_whitespace().find_map(|raw| {
        let token = raw.trim_start_matches('v').trim_end_matches([',', ';', ')']);
        let parts = token
            .split(['-', '+'])
            .next()?
            .split('.')
            .map(str::parse)
            .collect::<Result<Vec<u64>, _>>()
            .ok()?;
        (parts.len() >= 2).then(|| (token.to_owned(), parts))
    })
}

pub(crate) fn probe_codex() -> Option<(PathBuf, String)> {
    let paths = engine_candidates(EngineKind::Codex);
    let mut seen = std::collections::HashSet::new();
    let mut best = None;
    let mut highest = Vec::new();
    let end = Instant::now() + Duration::from_secs(6);
    for path in &paths {
        let now = Instant::now();
        if now >= end {
            break;
        }
        if let Ok(target) = path.canonicalize()
            && seen.insert(target)
            && let Some((version, parts)) =
                codex_version(path, end.min(now + Duration::from_secs(2)))
            && parts > highest
        {
            highest = parts;
            best = Some((path.clone(), version));
        }
    }
    let resolved = best.or_else(|| {
        paths
            .first()
            .cloned()
            .map(|path| (path, "unknown".to_owned()))
    });
    let selected = resolved.as_ref().map(|(p, _)| p.clone());
    *CODEX_SELECTION.lock().unwrap() = Some((paths, selected));
    resolved
}

/// Returns `true` when the CLI binary for `engine` is installed locally.
pub fn engine_installed(engine: EngineKind) -> bool {
    find_engine_binary(engine).is_some()
}

/// Normalized streaming events emitted from `Claude`, `Codex`, and `Agy` runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum StreamEvent {
    SessionStarted(String),
    TextDelta(String),
    ThinkingDelta(String),
    ToolStep {
        call_id: Option<String>,
        record: ToolStepRecord,
    },
    ChangedFile(String),
    ArtifactCard(StudioArtifactCard),
    Usage {
        input_tokens: u64,
        output_tokens: u64,
    },
    Finished {
        ok: bool,
        exit_code: i32,
        duration_ms: u64,
        error: Option<String>,
    },
}

/// Per-run stdio `MCP` 2.0 server attachment descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpStdioAttachment {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

impl McpStdioAttachment {
    /// Creates a new stdio `MCP` attachment with empty args and environment.
    pub fn new(name: impl Into<String>, command: PathBuf) -> Self {
        Self {
            name: name.into(),
            command,
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }

    /// Sets command-line arguments passed to the stdio `MCP` server.
    #[must_use]
    pub fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    /// Inserts a single scoped environment variable for this `MCP` server.
    #[must_use]
    pub fn with_env_var(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }
}

/// RAII guard for a per-run temporary `Claude` `--mcp-config` JSON file (`0600`).
///
/// Dropping the guard removes the temporary config file from disk.
#[derive(Debug)]
pub struct TempMcpConfigGuard {
    path: PathBuf,
}

impl TempMcpConfigGuard {
    /// Returns the filesystem path to the temporary `MCP` config file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes a per-run unique `0600` empty `{"mcpServers":{}}` JSON file under
    /// `std::env::temp_dir()` for strict `Claude` MCP isolation.
    pub fn write_empty_claude_mcp_config() -> Result<Self, RuntimeError> {
        Self::write_claude_mcp_payload(&serde_json::json!({ "mcpServers": {} }))
    }

    /// Writes a per-run unique `0600` JSON file under `std::env::temp_dir()` for `Claude` `--mcp-config`.
    pub fn write_claude_mcp_config(
        attachment: &McpStdioAttachment,
    ) -> Result<Self, RuntimeError> {
        let server_name = if attachment.name.trim().is_empty() {
            "clipnic"
        } else {
            attachment.name.trim()
        };

        let mut filtered_env = BTreeMap::new();
        for (key, value) in &attachment.env {
            if !is_scrubbed_env_key(key)
                && !key.eq_ignore_ascii_case("PATH")
                && !key.eq_ignore_ascii_case("CLIPNIC_CALLER_PROVIDER")
                && !value.contains('\0')
            {
                filtered_env.insert(key.clone(), value.clone());
            }
        }
        filtered_env.insert("CLIPNIC_CALLER_PROVIDER".to_owned(), "claude".to_owned());

        let mut servers = serde_json::Map::new();
        servers.insert(
            server_name.to_owned(),
            serde_json::json!({
                "command": attachment.command.to_string_lossy(),
                "args": attachment.args,
                "env": filtered_env,
            }),
        );
        let payload = serde_json::json!({
            "mcpServers": servers,
        });
        Self::write_claude_mcp_payload(&payload)
    }

    fn write_claude_mcp_payload(payload: &Value) -> Result<Self, RuntimeError> {
        use std::io::Write as _;

        let pid = std::process::id();
        let id = ulid::Ulid::new();
        let path = std::env::temp_dir().join(format!("vhp-mcp-{pid}-{id}.json"));

        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
        }

        let mut file = opts.open(&path).map_err(RuntimeError::McpConfigWrite)?;
        let guard = Self { path };

        #[cfg(unix)]
        {
            let mode = file
                .metadata()
                .map_err(RuntimeError::McpConfigWrite)?
                .permissions()
                .mode()
                & 0o777;
            if mode != 0o600 {
                return Err(RuntimeError::McpConfigWrite(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("expected 0600 permissions for MCP config, got {mode:04o}"),
                )));
            }
        }

        let bytes = serde_json::to_vec_pretty(payload)
            .map_err(|err| RuntimeError::McpConfigWrite(std::io::Error::other(err)))?;
        file.write_all(&bytes)
            .map_err(RuntimeError::McpConfigWrite)?;
        file.flush().map_err(RuntimeError::McpConfigWrite)?;

        Ok(guard)
    }
}

impl Drop for TempMcpConfigGuard {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_file(&self.path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                %err,
                path = %self.path.display(),
                "failed to remove temporary per-run MCP config file"
            );
        }
    }
}

/// Prepared subprocess command paired with its optional RAII temp `MCP` config guard.
#[derive(Debug)]
pub struct PreparedCommand {
    pub command: Command,
    pub mcp_config_guard: Option<TempMcpConfigGuard>,
}

/// Parameters for launching a single native streaming run.
#[derive(Debug, Clone)]
pub struct RunRequest {
    pub engine: EngineKind,
    pub execution_mode: ExecutionMode,
    pub working_dir: PathBuf,
    pub system_prompt: String,
    pub prompt: String,
    pub model: Option<String>,
    pub reasoning_effort: ReasoningEffort,
    pub session_id: Option<String>,
    pub allowed_tools: Vec<String>,
    pub mcp_server_cmd: Option<McpStdioAttachment>,
    /// When `true`, isolate this run from ambient user MCP servers and cloud connectors.
    pub isolate_mcp: bool,
    pub studio_env: BTreeMap<String, String>,
    pub prepend_path: Option<PathBuf>,
}

impl RunRequest {
    pub fn from_built_prompt(
        engine: EngineKind,
        execution_mode: ExecutionMode,
        working_dir: PathBuf,
        built: &BuiltPrompt,
        model: Option<String>,
        reasoning_effort: ReasoningEffort,
        session_id: Option<String>,
    ) -> Self {
        Self {
            engine,
            execution_mode,
            working_dir,
            system_prompt: built.system_prompt.clone(),
            prompt: built.user_prompt.clone(),
            model,
            reasoning_effort,
            session_id,
            allowed_tools: Vec::new(),
            mcp_server_cmd: None,
            isolate_mcp: false,
            studio_env: BTreeMap::new(),
            prepend_path: None,
        }
    }

    /// Enables strict isolation from ambient user MCP servers and cloud connectors.
    #[must_use]
    pub fn with_isolated_mcp(mut self, isolate: bool) -> Self {
        self.isolate_mcp = isolate;
        self
    }

    /// Attaches a per-run stdio `MCP` 2.0 server to this run request.
    #[must_use]
    pub fn with_mcp_server_cmd(mut self, attachment: McpStdioAttachment) -> Self {
        self.mcp_server_cmd = Some(attachment);
        self
    }

    /// Replaces the scoped studio environment variables injected into the subprocess.
    #[must_use]
    pub fn with_studio_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.studio_env = env;
        self
    }

    /// Inserts a single scoped studio environment variable into the subprocess.
    #[must_use]
    pub fn with_studio_env_var(
        mut self,
        key: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        self.studio_env.insert(key.into(), value.into());
        self
    }

    /// Sets a directory to prepend onto `PATH` for this run.
    #[must_use]
    pub fn with_prepend_path(mut self, dir: PathBuf) -> Self {
        self.prepend_path = Some(dir);
        self
    }
}

/// Handle returned by `EngineRunner::spawn` for reading events, inspecting bounded
/// buffers, or cleanly cancelling the isolated child process group.
///
/// Dropping an active `RunHandle` cancels its child process group cleanly without
/// blocking the dropping thread and removes any per-run temporary `MCP` config file.
pub struct RunHandle {
    input: Option<mpsc::Sender<steer::Input>>,
    pub run_id: u64,
    pub rx: mpsc::Receiver<StreamEvent>,
    control: RunControl,
    response_buf: Arc<Mutex<BoundedUtf8Buffer>>,
    final_result: Arc<Mutex<Option<String>>>,
    _mcp_config_guard: Option<TempMcpConfigGuard>,
}

impl RunHandle {
    /// Signals cancellation and terminates the spawned child process group without
    /// blocking the calling thread (`SIGTERM` immediately, escalating to `SIGKILL`
    /// on a background thread if the process group is still alive after 120 ms).
    pub fn cancel(&self) {
        if let Some(input) = &self.input {
            let _ = input.send(steer::Input::Close);
        }
        self.control.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.control.is_cancelled()
    }

    /// Process group id of the child (its leader's pid) while it is alive and not yet reaped.
    pub fn process_group(&self) -> Option<u32> {
        *lock_unpoisoned(&self.control.process_group_leader)
    }

    pub fn response_snapshot(&self) -> String {
        if let Ok(guard) = self.final_result.lock()
            && let Some(final_text) = guard.as_deref()
        {
            return final_text.to_owned();
        }
        self.response_buf
            .lock()
            .map_or_else(|_| String::new(), |guard| guard.snapshot())
    }

    #[cfg(test)]
    #[allow(clippy::used_underscore_binding)]
    pub(crate) fn mcp_config_path(&self) -> Option<&Path> {
        self._mcp_config_guard.as_ref().map(TempMcpConfigGuard::path)
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Shared cancellation and PID-reuse-safe process-group signaling state.
///
/// `process_group_leader` holds `Some(pgid)` while the child is alive or an unreaped
/// zombie, and is cleared to `None` under the mutex strictly before `child.wait()`
/// reaps the child. All `libc::kill(-pgid, ...)` calls execute while holding that
/// mutex, eliminating any window where a recycled PID/PGID could be signaled.
#[derive(Debug, Clone)]
struct RunControl {
    cancel_flag: Arc<AtomicBool>,
    process_group_leader: Arc<Mutex<Option<u32>>>,
    escalation_spawned: Arc<AtomicBool>,
}

impl RunControl {
    fn new(leader_pid: u32) -> Self {
        Self {
            cancel_flag: Arc::new(AtomicBool::new(false)),
            process_group_leader: Arc::new(Mutex::new(Some(leader_pid))),
            escalation_spawned: Arc::new(AtomicBool::new(false)),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancel_flag.load(Ordering::SeqCst)
    }

    fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        #[cfg(unix)]
        {
            let had_active_leader = {
                let guard = lock_unpoisoned(&self.process_group_leader);
                if let Some(pgid) = *guard {
                    send_signal_to_process_group(pgid, libc::SIGTERM);
                    true
                } else {
                    false
                }
            };
            if had_active_leader && !self.escalation_spawned.swap(true, Ordering::AcqRel) {
                let pgid_lock = Arc::clone(&self.process_group_leader);
                if let Err(err) = thread::Builder::new()
                    .name("vh-kill-escalate".to_owned())
                    .spawn(move || escalate_sigkill(&pgid_lock))
                {
                    tracing::warn!(
                        %err,
                        "failed to spawn kill escalation thread; sending immediate SIGKILL"
                    );
                    let guard = lock_unpoisoned(&self.process_group_leader);
                    if let Some(pgid) = *guard {
                        send_signal_to_process_group(pgid, libc::SIGKILL);
                    }
                }
            }
        }
    }

    #[cfg(test)]
    fn active_leader(&self) -> Option<u32> {
        *lock_unpoisoned(&self.process_group_leader)
    }
}

#[derive(PartialEq, Eq)]
struct ToolStepSignature {
    call_id: Option<String>,
    name: String,
    summary: String,
    ok: bool,
    duration_ms: Option<u64>,
}

/// Concurrent manager for active local engine runs.
#[derive(Debug, Default)]
pub struct EngineRunner {
    next_run_id: AtomicU64,
    active: Arc<Mutex<std::collections::HashMap<u64, RunControl>>>,
}

impl EngineRunner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels an active run by ID, terminating its isolated process group.
    pub fn cancel(&self, run_id: u64) -> bool {
        let entry = lock_unpoisoned(&self.active).get(&run_id).cloned();
        if let Some(control) = entry {
            control.cancel();
            true
        } else {
            false
        }
    }

    /// Cancels all active runs (intended for clean application shutdown).
    pub fn cancel_all(&self) {
        let controls: Vec<RunControl> = lock_unpoisoned(&self.active).values().cloned().collect();
        for control in controls {
            control.cancel();
        }
    }

    /// Spawns a local CLI engine in an isolated process group and streams `StreamEvent`s.
    pub fn spawn(&self, req: &RunRequest) -> Result<RunHandle, RuntimeError> {
        if !req.working_dir.is_dir() {
            return Err(RuntimeError::WorkingDirMissing(req.working_dir.clone()));
        }
        let binary = find_engine_binary(req.engine)
            .ok_or_else(|| RuntimeError::BinaryMissing(req.engine.as_str().to_owned()))?;

        let mut prepared = prepare_command(&binary, req)?;
        prepared.command.current_dir(&req.working_dir);

        self.spawn_prepared_command(req.engine, prepared.command, prepared.mcp_config_guard)
    }

    fn spawn_prepared_command(
        &self,
        engine: EngineKind,
        cmd: Command,
        mcp_config_guard: Option<TempMcpConfigGuard>,
    ) -> Result<RunHandle, RuntimeError> {
        self.spawn_stream(engine, cmd, mcp_config_guard, None)
    }

    fn spawn_stream(
        &self,
        engine: EngineKind,
        mut cmd: Command,
        mcp_config_guard: Option<TempMcpConfigGuard>,
        request: Option<RunRequest>,
    ) -> Result<RunHandle, RuntimeError> {
        let run_id = self.next_run_id.fetch_add(1, Ordering::SeqCst) + 1;
        cmd.stdin(if request.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        let (mut child, group) =
            vh_core::proc::spawn_worker(&mut cmd).map_err(|source| RuntimeError::SpawnFailed {
                engine: engine.as_str().to_owned(),
                source,
            })?;
        tracing::debug!(
            engine = engine.as_str(),
            run_id,
            "spawned native engine run"
        );

        let control = RunControl::new(child.id());
        let response_buf = Arc::new(Mutex::new(BoundedUtf8Buffer::response()));
        let final_result: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        lock_unpoisoned(&self.active).insert(run_id, control.clone());

        let (sender, receiver) = mpsc::channel::<StreamEvent>();
        let active_ref = Arc::clone(&self.active);
        let control_bg = control.clone();
        let resp_bg = Arc::clone(&response_buf);
        let final_result_bg = Arc::clone(&final_result);
        let fallback = request
            .as_ref()
            .filter(|r| r.engine == EngineKind::Codex)
            .map(|r| {
                let mut exec = build_codex_cmd(Path::new(cmd.get_program()), r);
                exec.current_dir(&r.working_dir)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                exec
            });
        let vault = request
            .as_ref()
            .and_then(|r| r.studio_env.get("CLIPNIC_VAULT"))
            .map(PathBuf::from);
        let input = request.zip(child.stdin.take()).map(|(req, pipe)| {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = steer::writer(pipe, &rx, &req);
            });
            tx
        });
        let mut writer = input.clone();
        let mut protocol = steer::Protocol::default();

        thread::spawn(move || {
            let started = Instant::now();
            let mut fallback = fallback;
            let mut group = group;
            loop {
                let rpc = writer.is_some() && engine == EngineKind::Codex;
                let stdout = child.stdout.take();
                let stderr = child.stderr.take();

                let stderr_worker = thread::spawn(move || read_bounded_stderr(stderr));
                let mut saw_text_delta = false;
                let mut stream_error: Option<String> = None;
                let mut last_tool_sig: Option<ToolStepSignature> = None;

                if let Some(stdout_pipe) = stdout {
                    let mut next = stdout_lines(stdout_pipe, rpc);
                    'read: loop {
                        let deadline =
                            (rpc && !protocol.started).then_some(started + Duration::from_secs(30));
                        let line = match next(deadline) {
                            Ok(Some(line)) => line,
                            Ok(None) => break,
                            Err(reason) => {
                                stream_error = Some(reason.into());
                                break;
                            }
                        };
                        if control_bg.is_cancelled() {
                            break 'read;
                        }
                        if line.truncated {
                            if is_truncated_result_prefix(&line.text) {
                                let msg = "oversized final result line exceeded 512 KiB stdout capture cap".to_owned();
                                tracing::warn!(
                                    engine = engine.as_str(),
                                    bytes = line.text.len(),
                                    "{msg}"
                                );
                                stream_error = Some(msg);
                                break 'read;
                            }
                            tracing::warn!(
                                engine = engine.as_str(),
                                bytes = line.text.len(),
                                "dropping oversized truncated NDJSON stdout line"
                            );
                            continue 'read;
                        }
                        let line = line.text;

                        let is_result = matches!(engine, EngineKind::Claude | EngineKind::Agy)
                            && is_result_line(&line);
                        let is_codex_final_msg = engine == EngineKind::Codex
                            && is_codex_completed_agent_message_line(&line);
                        let parsed = if let Some(tx) = &writer {
                            let events = protocol.parse(engine, &line, tx, &mut stream_error);
                            if protocol.done && engine != EngineKind::Claude {
                                let _ = tx.send(steer::Input::Close);
                                if stream_error.is_some() {
                                    break 'read;
                                }
                            }
                            events
                        } else {
                            parse_ndjson_line(engine, &line)
                        };

                        let mut saw_result_text = false;
                        let mut saw_result_error = false;
                        for ev in parsed {
                            match &ev {
                                StreamEvent::TextDelta(delta) => {
                                    if is_result
                                        && matches!(engine, EngineKind::Claude | EngineKind::Agy)
                                    {
                                        saw_result_text = true;
                                        if let Ok(mut final_guard) = final_result_bg.lock() {
                                            *final_guard = Some(
                                                truncate_utf8_prefix(delta, MAX_RESPONSE_BYTES)
                                                    .to_owned(),
                                            );
                                        }
                                    } else if is_codex_final_msg
                                        && let Ok(mut final_guard) = final_result_bg.lock()
                                    {
                                        *final_guard = Some(
                                            truncate_utf8_prefix(delta, MAX_RESPONSE_BYTES)
                                                .to_owned(),
                                        );
                                    }
                                    if is_result && saw_text_delta {
                                        continue;
                                    }
                                    saw_text_delta = true;
                                    if let Ok(mut resp_guard) = resp_bg.lock() {
                                        resp_guard.push_str(delta);
                                    }
                                }
                                StreamEvent::ToolStep { call_id, record } => {
                                    let sig = ToolStepSignature {
                                        call_id: call_id.clone(),
                                        name: record.name.clone(),
                                        summary: record.summary.clone(),
                                        ok: record.ok,
                                        duration_ms: record.duration_ms,
                                    };
                                    if last_tool_sig.as_ref() == Some(&sig) {
                                        continue;
                                    }
                                    last_tool_sig = Some(sig);
                                }
                                StreamEvent::Finished {
                                    ok: false,
                                    error: Some(err_msg),
                                    ..
                                } => {
                                    if is_result {
                                        saw_result_error = true;
                                    }
                                    stream_error = Some(err_msg.clone());
                                    continue;
                                }
                                _ => {}
                            }
                            if sender.send(ev).is_err() {
                                control_bg.cancel();
                                break 'read;
                            }
                        }
                        if is_result
                            && matches!(engine, EngineKind::Claude | EngineKind::Agy)
                            && !saw_result_text
                            && !saw_result_error
                            && let Ok(mut final_guard) = final_result_bg.lock()
                        {
                            // An empty authoritative final result must not fall back to earlier draft prose.
                            *final_guard = Some(String::new());
                        }
                        if is_result && engine == EngineKind::Claude {
                            saw_text_delta = false;
                        }
                    }
                }

                if let Some(tx) = writer.take() {
                    let _ = tx.send(steer::Input::Close);
                    if rpc && (stream_error.is_some() || !protocol.done) {
                        vh_core::proc::kill_process_group_and_child(&mut child);
                    }
                    if !protocol.done && stream_error.is_none() {
                        stream_error = Some("Engine closed before the turn finished".into());
                    }
                }
                let cancelled = control_bg.is_cancelled();
                #[cfg(not(unix))]
                if cancelled {
                    let _ = child.kill();
                }

                let exit_code = reap_child_safely(&mut child, &control_bg);
                drop(group);
                let stderr_text = stderr_worker.join().unwrap_or_default();
                // Only retry a rejected CLI subcommand before the handshake.
                // A protocol or model error must never replay a mutating turn.
                if exit_code != 0
                    && protocol.unavailable(&stderr_text)
                    && let Some(mut exec) = fallback.take()
                {
                    let mut leader = lock_unpoisoned(&control_bg.process_group_leader);
                    if !control_bg.is_cancelled() {
                        match vh_core::proc::spawn_worker(&mut exec) {
                            Ok((replacement, guard)) => {
                                *leader = Some(replacement.id());
                                child = replacement;
                                group = guard;
                                continue;
                            }
                            Err(e) => stream_error = Some(e.to_string()),
                        }
                    }
                }
                if rpc
                    && !cancelled
                    && (protocol.rpc_error.is_some() || !protocol.started)
                    && let Some(reason) = stream_error.as_mut()
                {
                    use crate::diagnostics::redact_secrets;
                    if let Some(root) = &vault {
                        let raw = protocol.rpc_error.as_deref().unwrap_or(reason);
                        let _ = vh_core::failure::record_codex_error(
                            root,
                            &redact_secrets(&truncate_chars(raw, 32768)),
                        );
                    }
                    let summary = reason
                        .lines()
                        .map(str::trim)
                        .find(|s| !s.is_empty())
                        .unwrap_or("unknown error");
                    *reason = format!(
                        "Codex did not start the turn: {}",
                        redact_secrets(&truncate_chars(summary, MAX_SUMMARY_CHARS))
                    );
                }
                lock_unpoisoned(&active_ref).remove(&run_id);
                let ok = !cancelled && exit_code == 0 && stream_error.is_none();
                let final_error = if cancelled {
                    Some("Run cancelled".to_owned())
                } else if stream_error.is_some() {
                    stream_error
                } else if exit_code != 0 {
                    let trimmed = stderr_text.trim();
                    if trimmed.is_empty() {
                        Some(format!("{} exited with code {exit_code}", engine.as_str()))
                    } else {
                        Some(truncate_chars(trimmed, 400))
                    }
                } else {
                    None
                };

                let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let _ = sender.send(StreamEvent::Finished {
                    ok,
                    exit_code,
                    duration_ms,
                    error: final_error,
                });
                break;
            }
        });

        Ok(RunHandle {
            input,
            run_id,
            rx: receiver,
            control,
            response_buf,
            final_result,
            _mcp_config_guard: mcp_config_guard,
        })
    }
}

fn normalized_session_id(req: &RunRequest) -> Option<&str> {
    req.session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
}

fn normalized_model(req: &RunRequest) -> Option<&str> {
    req.model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-') && !s.eq_ignore_ascii_case("default"))
}

fn is_valid_toml_bare_key(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn sanitize_toml_bare_key(raw: &str, fallback: &str) -> String {
    let sanitized: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized.bytes().all(|b| b == b'_' || b == b'-') {
        fallback.to_owned()
    } else {
        sanitized
    }
}

fn toml_quote_string(s: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_ascii_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn build_prepended_path(dir: &Path, existing: Option<&OsStr>) -> Option<OsString> {
    if !dir.is_absolute() {
        return None;
    }
    let mut paths = vec![dir.to_path_buf()];
    if let Some(raw_existing) = existing {
        paths.extend(
            std::env::split_paths(raw_existing)
                .filter(|p| !p.as_os_str().is_empty() && p.as_path() != dir),
        );
    }
    match std::env::join_paths(&paths) {
        Ok(joined) => Some(joined),
        Err(err) => {
            tracing::warn!(
                %err,
                path = %dir.display(),
                "failed to join prepended PATH entry"
            );
            None
        }
    }
}

fn apply_run_env(cmd: &mut Command, req: &RunRequest) {
    for key in SCRUBBED_ENV_KEYS
        .iter()
        .chain(DANGEROUS_INJECTION_ENV_KEYS.iter())
    {
        cmd.env_remove(key);
    }

    if let Some(dir) = &req.prepend_path
        && let Some(joined) = build_prepended_path(dir, std::env::var_os("PATH").as_deref())
    {
        cmd.env("PATH", joined);
    }

    for (key, value) in &req.studio_env {
        if !is_scrubbed_env_key(key)
            && !key.eq_ignore_ascii_case("PATH")
            && !key.eq_ignore_ascii_case("CLIPNIC_CALLER_PROVIDER")
            && !value.contains('\0')
        {
            cmd.env(key, value);
        }
    }

    cmd.env("CLIPNIC_CALLER_PROVIDER", req.engine.as_str());
}

fn append_codex_mcp_overrides(cmd: &mut Command, mcp: &McpStdioAttachment) {
    let server_key = sanitize_toml_bare_key(&mcp.name, "clipnic");
    let cmd_str = mcp.command.to_string_lossy();
    let command_override = format!(
        "mcp_servers.{server_key}.command={}",
        toml_quote_string(&cmd_str)
    );
    cmd.args(["-c", &command_override]);

    let args_toml = mcp
        .args
        .iter()
        .map(String::as_str)
        .map(toml_quote_string)
        .collect::<Vec<_>>()
        .join(",");
    let args_override = format!("mcp_servers.{server_key}.args=[{args_toml}]");
    cmd.args(["-c", &args_override]);

    for (key, value) in &mcp.env {
        if is_scrubbed_env_key(key)
            || !is_valid_toml_bare_key(key)
            || key.eq_ignore_ascii_case("PATH")
            || key.eq_ignore_ascii_case("CLIPNIC_CALLER_PROVIDER")
            || value.contains('\0')
        {
            continue;
        }
        let env_override = format!(
            "mcp_servers.{server_key}.env.{key}={}",
            toml_quote_string(value)
        );
        cmd.args(["-c", &env_override]);
    }

    let provider_override =
        format!("mcp_servers.{server_key}.env.CLIPNIC_CALLER_PROVIDER=\"codex\"");
    cmd.args(["-c", &provider_override]);
}

/// Builds the subprocess command and scoped environment for `Claude`.
pub fn build_claude_cmd(
    binary: &Path,
    req: &RunRequest,
    mcp_config_path: Option<&Path>,
) -> Command {
    claude_command(binary, req, mcp_config_path, false)
}

fn claude_command(
    binary: &Path,
    req: &RunRequest,
    mcp_config_path: Option<&Path>,
    live: bool,
) -> Command {
    let session_id = normalized_session_id(req);
    let model = normalized_model(req);

    let mut cmd = Command::new(binary);
    let perm_mode = match req.execution_mode {
        ExecutionMode::ReadOnly => "plan",
        ExecutionMode::Edit => "acceptEdits",
        ExecutionMode::Auto => "auto",
        ExecutionMode::FullAccess => "bypassPermissions",
    };
    cmd.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-mode",
        perm_mode,
    ]);
    if let Some(selected_model) = model {
        cmd.args(["--model", selected_model]);
    }
    let effort = match req.reasoning_effort {
        ReasoningEffort::XHigh => ReasoningEffort::High,
        other => other,
    };
    if available_models(EngineKind::Claude)
        .iter()
        .find(|m| Some(m.id.as_str()) == model)
        .is_none_or(|m| m.efforts.contains(&effort))
    {
        cmd.args(["--effort", effort.as_str()]);
    }
    if session_id.is_none() {
        let sys = req.system_prompt.trim();
        if !sys.is_empty() {
            cmd.args(["--append-system-prompt", sys]);
        }
    }
    if req.execution_mode != ExecutionMode::ReadOnly && !req.allowed_tools.is_empty() {
        let joined = req
            .allowed_tools
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        if !joined.is_empty() {
            cmd.args(["--allowedTools", &joined]);
        }
    }
    if let Some(sid) = session_id {
        cmd.args(["--resume", sid]);
    }
    if let Some(config_path) = mcp_config_path {
        if req.isolate_mcp {
            cmd.arg("--strict-mcp-config");
        }
        cmd.arg("--mcp-config").arg(config_path);
    } else if req.isolate_mcp {
        cmd.args(["--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#]);
    }
    if req.isolate_mcp {
        cmd.arg("--disable-slash-commands");
        if req.mcp_server_cmd.is_none() {
            cmd.args(["--disallowedTools", "mcp__*"]);
        }
    }
    if live {
        cmd.args(["--input-format", "stream-json", "--replay-user-messages"]);
    } else {
        cmd.args(["--", &req.prompt]);
    }
    apply_run_env(&mut cmd, req);
    if req.isolate_mcp {
        cmd.env("ENABLE_CLAUDEAI_MCP_SERVERS", "false");
    }
    cmd
}

fn codex_effort(req: &RunRequest) -> Option<ReasoningEffort> {
    let model = normalized_model(req);
    let mut effort = req.reasoning_effort;
    if let Some(row) = available_models(EngineKind::Codex)
        .into_iter()
        .find(|m| Some(m.id.as_str()) == model)
        && !row.efforts.contains(&effort)
    {
        let first = row.efforts.first()?;
        effort = if row.efforts.contains(&row.default_effort) {
            row.default_effort
        } else {
            *first
        };
    }
    Some(effort)
}

/// Builds the subprocess command and scoped environment for `Codex`.
pub fn build_codex_cmd(binary: &Path, req: &RunRequest) -> Command {
    let session_id = normalized_session_id(req);
    let model = normalized_model(req);

    let mut cmd = Command::new(binary);
    let apply_effort = |cmd: &mut Command| {
        let Some(effort) = codex_effort(req) else {
            return;
        };
        cmd.args([
            "-c",
            &format!("model_reasoning_effort=\"{}\"", effort.as_str()),
        ]);
    };
    if let Some(sid) = session_id {
        let sandbox_cfg = match req.execution_mode {
            ExecutionMode::ReadOnly => "sandbox_mode=\"read-only\"",
            ExecutionMode::Edit | ExecutionMode::Auto => "sandbox_mode=\"workspace-write\"",
            ExecutionMode::FullAccess => "sandbox_mode=\"danger-full-access\"",
        };
        cmd.args(["exec", "resume", "--json", "--skip-git-repo-check"]);
        if let Some(selected_model) = model {
            cmd.args(["-m", selected_model]);
        }
        apply_effort(&mut cmd);
        cmd.args(["-c", sandbox_cfg]);
        if req.execution_mode == ExecutionMode::Auto {
            cmd.args(["-c", "approval_policy=\"never\""]);
        }
        if req.isolate_mcp {
            cmd.args(["--ignore-user-config", "-c", "features.apps=false"]);
        }
        if let Some(mcp) = &req.mcp_server_cmd {
            append_codex_mcp_overrides(&mut cmd, mcp);
        }
        cmd.args(["--", sid, &req.prompt]);
    } else {
        let combined = combine_system_and_user(&req.system_prompt, &req.prompt);
        let dir_str = req.working_dir.to_string_lossy().into_owned();
        cmd.args(["exec", "--json", "--skip-git-repo-check", "-C", &dir_str]);
        match req.execution_mode {
            ExecutionMode::ReadOnly => {
                cmd.args(["-s", "read-only"]);
            }
            ExecutionMode::Edit => {
                cmd.args(["-s", "workspace-write"]);
            }
            ExecutionMode::Auto => {
                cmd.arg("--approve-for-me");
            }
            ExecutionMode::FullAccess => {
                cmd.args(["-s", "danger-full-access"]);
            }
        }
        if let Some(selected_model) = model {
            cmd.args(["-m", selected_model]);
        }
        apply_effort(&mut cmd);
        if req.isolate_mcp {
            cmd.args(["--ignore-user-config", "-c", "features.apps=false"]);
        }
        if let Some(mcp) = &req.mcp_server_cmd {
            append_codex_mcp_overrides(&mut cmd, mcp);
        }
        cmd.args(["--", &combined]);
    }
    apply_run_env(&mut cmd, req);
    cmd
}

/// Builds the subprocess command and scoped environment for `Agy`.
///
/// `agy` does not expose a per-run `--mcp-config` flag, so scoped studio
/// environment variables and `PATH` shims are injected directly without mutating
/// any user-global configuration under `~/.gemini/`.
pub fn build_agy_cmd(binary: &Path, req: &RunRequest) -> Command {
    let session_id = normalized_session_id(req);
    let model = normalized_model(req);

    let mut cmd = Command::new(binary);
    let prompt_payload = if session_id.is_some() {
        req.prompt.clone()
    } else {
        combine_system_and_user(&req.system_prompt, &req.prompt)
    };
    cmd.args(["--output-format", "stream-json"]);
    match req.execution_mode {
        ExecutionMode::ReadOnly => {
            cmd.args(["--mode", "plan"]);
        }
        ExecutionMode::Edit => {
            cmd.args(["--mode", "accept-edits"]);
        }
        ExecutionMode::Auto => {
            cmd.args(["--mode", "auto"]);
        }
        ExecutionMode::FullAccess => {
            cmd.arg("--dangerously-skip-permissions");
        }
    }
    let (resolved_model, resolved_effort) =
        resolve_agy_model_and_effort(model, req.reasoning_effort);
    if let Some(selected_model) = resolved_model {
        cmd.args(["--model", &selected_model]);
    }
    if let Some(effort_flag) = resolved_effort {
        cmd.args(["--effort", effort_flag]);
    }
    if let Some(sid) = session_id {
        cmd.args(["--resume", sid]);
    }
    if req.isolate_mcp {
        cmd.args([
            "--disable-slash-commands",
            "--settings",
            r#"{"disableSlashCommands":true,"permissions":{"deny":["mcp(*)","mcp(*/*)"]}}"#,
        ]);
    }
    cmd.arg(format!("-p={prompt_payload}"));

    if let Some(mcp) = &req.mcp_server_cmd {
        for (key, value) in &mcp.env {
            if !is_scrubbed_env_key(key)
                && !key.eq_ignore_ascii_case("PATH")
                && !key.eq_ignore_ascii_case("CLIPNIC_CALLER_PROVIDER")
                && !value.contains('\0')
                && !req.studio_env.contains_key(key)
            {
                cmd.env(key, value);
            }
        }
    }
    apply_run_env(&mut cmd, req);
    cmd
}

/// Builds the per-run subprocess command and writes any scoped temp `MCP` config file.
pub fn prepare_command(binary: &Path, req: &RunRequest) -> Result<PreparedCommand, RuntimeError> {
    let mcp_config_guard = match (req.engine, &req.mcp_server_cmd, req.isolate_mcp) {
        (EngineKind::Claude, Some(attachment), _) => {
            Some(TempMcpConfigGuard::write_claude_mcp_config(attachment)?)
        }
        (EngineKind::Claude, None, true) => {
            Some(TempMcpConfigGuard::write_empty_claude_mcp_config()?)
        }
        _ => None,
    };

    let command = match req.engine {
        EngineKind::Claude => build_claude_cmd(
            binary,
            req,
            mcp_config_guard.as_ref().map(TempMcpConfigGuard::path),
        ),
        EngineKind::Codex => build_codex_cmd(binary, req),
        EngineKind::Agy => build_agy_cmd(binary, req),
    };

    Ok(PreparedCommand {
        command,
        mcp_config_guard,
    })
}

/// Builds the exact subprocess command line for `Claude`, `Codex`, or `Agy`.
///
/// For `Claude` runs with a scoped `mcp_server_cmd`, use [`prepare_command`] so the
/// per-run `0600` `--mcp-config` JSON file is created and removed by RAII cleanup.
pub fn build_command(binary: &Path, req: &RunRequest) -> Command {
    match req.engine {
        EngineKind::Claude => build_claude_cmd(binary, req, None),
        EngineKind::Codex => build_codex_cmd(binary, req),
        EngineKind::Agy => build_agy_cmd(binary, req),
    }
}

/// Parses a single `NDJSON` stdout line from `Claude`, `Codex`, or `Agy` into `StreamEvent`s.
pub fn parse_ndjson_line(engine: EngineKind, line: &str) -> Vec<StreamEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        // Never emit broken/truncated JSON fragments as assistant text deltas.
        if trimmed.starts_with('{') {
            return Vec::new();
        }
        return vec![StreamEvent::TextDelta(format!("{line}\n"))];
    };
    if !val.is_object() {
        return vec![StreamEvent::TextDelta(format!("{line}\n"))];
    }

    match engine {
        EngineKind::Claude => parse_claude_value(&val),
        EngineKind::Codex => parse_codex_value(&val),
        EngineKind::Agy => parse_agy_value(&val),
    }
}

fn parse_claude_stream_inner(inner: &Value, events: &mut Vec<StreamEvent>) {
    let inner_type = inner.get("type").and_then(Value::as_str).unwrap_or("");
    match inner_type {
        "content_block_delta" => {
            if let Some(delta) = inner.get("delta") {
                let delta_type = delta.get("type").and_then(Value::as_str).unwrap_or("");
                match delta_type {
                    "text_delta" => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            events.push(StreamEvent::TextDelta(text.to_owned()));
                        }
                    }
                    "thinking_delta" => {
                        if let Some(thought) = delta
                            .get("thinking")
                            .or_else(|| delta.get("text"))
                            .and_then(extract_thinking_text)
                        {
                            events.push(StreamEvent::ThinkingDelta(thought));
                        }
                    }
                    _ => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            events.push(StreamEvent::TextDelta(text.to_owned()));
                        }
                        if let Some(thought) = delta.get("thinking").and_then(extract_thinking_text)
                        {
                            events.push(StreamEvent::ThinkingDelta(thought));
                        }
                    }
                }
            }
        }
        "content_block_start" => {
            if let Some(block) = inner.get("content_block") {
                let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
                match block_type {
                    "tool_use" => {
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool")
                            .to_owned();
                        let call_id = non_empty_str(block.get("id")).map(ToOwned::to_owned);
                        let input = block.get("input");
                        let summary = input.map_or_else(String::new, summarize_tool_input);
                        events.push(StreamEvent::ToolStep {
                            call_id,
                            record: ToolStepRecord {
                                name: name.clone(),
                                summary,
                                ok: true,
                                duration_ms: None,
                            },
                        });
                        if matches!(
                            name.as_str(),
                            "Edit" | "Write" | "MultiEdit" | "NotebookEdit"
                        ) && let Some(inp) = input
                        {
                            collect_changed_files(inp, events);
                        }
                    }
                    "thinking" => {
                        if let Some(thought) = block
                            .get("thinking")
                            .or_else(|| block.get("text"))
                            .and_then(extract_thinking_text)
                        {
                            events.push(StreamEvent::ThinkingDelta(thought));
                        }
                    }
                    "text" => {
                        if let Some(text) = block.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            events.push(StreamEvent::TextDelta(text.to_owned()));
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {
            if let Some(delta) = inner.get("delta") {
                if let Some(text) = delta.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    events.push(StreamEvent::TextDelta(text.to_owned()));
                }
                if let Some(thought) = delta.get("thinking").and_then(extract_thinking_text) {
                    events.push(StreamEvent::ThinkingDelta(thought));
                }
            }
        }
    }
}

fn parse_claude_value(val: &Value) -> Vec<StreamEvent> {
    let mut events = Vec::new();
    let event_type = val.get("type").and_then(Value::as_str).unwrap_or("");

    match event_type {
        "system" | "init" => {
            if let Some(sid) = non_empty_str(val.get("session_id")) {
                events.push(StreamEvent::SessionStarted(sid.to_owned()));
            }
        }
        "stream_event" => {
            if let Some(inner) = val.get("event") {
                parse_claude_stream_inner(inner, &mut events);
            } else {
                parse_claude_stream_inner(val, &mut events);
            }
        }
        "content_block_delta" | "content_block_start" => {
            parse_claude_stream_inner(val, &mut events);
        }
        "assistant" => {
            let blocks = val
                .get("message")
                .and_then(|m| m.get("content"))
                .or_else(|| val.get("content"))
                .and_then(Value::as_array);
            if let Some(items) = blocks {
                for block in items {
                    let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
                    match kind {
                        "thinking" => {
                            if let Some(thought) = block
                                .get("thinking")
                                .or_else(|| block.get("text"))
                                .and_then(extract_thinking_text)
                            {
                                events.push(StreamEvent::ThinkingDelta(thought));
                            }
                        }
                        "text" => {
                            if let Some(text) = non_empty_str(block.get("text")) {
                                events.push(StreamEvent::TextDelta(text.to_owned()));
                            }
                        }
                        "tool_use" => {
                            let name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_owned();
                            let call_id = non_empty_str(block.get("id")).map(ToOwned::to_owned);
                            let input = block.get("input");
                            let summary = input.map_or_else(String::new, summarize_tool_input);
                            events.push(StreamEvent::ToolStep {
                                call_id,
                                record: ToolStepRecord {
                                    name: name.clone(),
                                    summary,
                                    ok: true,
                                    duration_ms: None,
                                },
                            });
                            if matches!(
                                name.as_str(),
                                "Edit" | "Write" | "MultiEdit" | "NotebookEdit"
                            ) && let Some(inp) = input
                            {
                                collect_changed_files(inp, &mut events);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        "user" => {
            let blocks = val
                .get("message")
                .and_then(|m| m.get("content"))
                .or_else(|| val.get("content"))
                .and_then(Value::as_array);
            if let Some(items) = blocks {
                for block in items {
                    if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                        let call_id =
                            non_empty_str(block.get("tool_use_id")).map(ToOwned::to_owned);
                        let is_error = block
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let raw_text = block
                            .get("content")
                            .map_or_else(String::new, extract_text_content);
                        maybe_extract_artifact_card(&raw_text, &mut events);
                        let summary = truncate_chars(raw_text.trim(), MAX_SUMMARY_CHARS);
                        events.push(StreamEvent::ToolStep {
                            call_id,
                            record: ToolStepRecord {
                                name: "tool_result".to_owned(),
                                summary,
                                ok: !is_error,
                                duration_ms: None,
                            },
                        });
                    }
                }
            }
        }
        "result" => {
            if let Some(sid) = non_empty_str(val.get("session_id")) {
                events.push(StreamEvent::SessionStarted(sid.to_owned()));
            }
            if let Some(usage) = val.get("usage") {
                events.push(extract_usage(usage));
            }
            if let Some(card_val) = val.get("studio_artifact_card")
                && let Ok(card) = serde_json::from_value::<StudioArtifactCard>(card_val.clone())
            {
                events.push(StreamEvent::ArtifactCard(card));
            }
            let is_error = val
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if is_error {
                let msg = non_empty_str(val.get("result"))
                    .or_else(|| extract_error_message(val))
                    .unwrap_or("Claude run failed")
                    .to_owned();
                events.push(StreamEvent::Finished {
                    ok: false,
                    exit_code: 1,
                    duration_ms: 0,
                    error: Some(msg),
                });
            } else if let Some(text) = non_empty_str(val.get("result")) {
                events.push(StreamEvent::TextDelta(text.to_owned()));
            }
        }
        "error" => {
            let msg = extract_error_message(val).unwrap_or("Claude CLI error").to_owned();
            events.push(StreamEvent::Finished {
                ok: false,
                exit_code: 1,
                duration_ms: 0,
                error: Some(msg),
            });
        }
        _ => {}
    }

    events
}

fn parse_codex_value(val: &Value) -> Vec<StreamEvent> {
    let mut events = Vec::new();
    let event_type = val.get("type").and_then(Value::as_str).unwrap_or("");

    match event_type {
        "thread.started" => {
            if let Some(tid) =
                non_empty_str(val.get("thread_id").or_else(|| val.get("session_id")))
            {
                events.push(StreamEvent::SessionStarted(tid.to_owned()));
            }
        }
        "item.started" | "item.updated" | "item.completed" => {
            if let Some(item) = val.get("item") {
                let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                match item_type {
                    "reasoning" => {
                        if let Some(text) =
                            non_empty_str(item.get("text").or_else(|| item.get("summary")))
                        {
                            events.push(StreamEvent::ThinkingDelta(text.to_owned()));
                        }
                    }
                    "agent_message" => {
                        let text = item
                            .get("delta")
                            .or_else(|| item.get("text"))
                            .or_else(|| item.get("content"))
                            .map_or_else(String::new, extract_text_content);
                        if !text.is_empty() {
                            events.push(StreamEvent::TextDelta(text));
                        }
                    }
                    "command_execution" => {
                        let call_id = non_empty_str(item.get("id")).map(ToOwned::to_owned);
                        let command = item.get("command").and_then(Value::as_str).unwrap_or("");
                        let exit_code = item.get("exit_code").and_then(Value::as_i64);
                        let status = item.get("status").and_then(Value::as_str).unwrap_or("");
                        let ok = !status.eq_ignore_ascii_case("failed")
                            && exit_code.is_none_or(|code| code == 0);
                        let summary = if command.trim().is_empty() {
                            item.get("aggregated_output")
                                .or_else(|| item.get("output"))
                                .and_then(Value::as_str)
                                .map_or_else(String::new, |s| truncate_chars(s.trim(), MAX_SUMMARY_CHARS))
                        } else {
                            truncate_chars(command.trim(), MAX_SUMMARY_CHARS)
                        };
                        events.push(StreamEvent::ToolStep {
                            call_id,
                            record: ToolStepRecord {
                                name: "command".to_owned(),
                                summary,
                                ok,
                                duration_ms: item.get("duration_ms").and_then(Value::as_u64),
                            },
                        });
                    }
                    "mcp_tool_call" => {
                        let call_id = non_empty_str(item.get("id")).map(ToOwned::to_owned);
                        let tool = item
                            .get("tool")
                            .or_else(|| item.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("mcp_tool");
                        let name = match item.get("server").and_then(Value::as_str) {
                            Some(server) if !server.is_empty() => format!("{server}:{tool}"),
                            _ => tool.to_owned(),
                        };
                        let summary = item
                            .get("arguments")
                            .map_or_else(String::new, summarize_tool_input);
                        let has_err = item.get("error").is_some_and(|v| !v.is_null())
                            || item
                                .get("status")
                                .and_then(Value::as_str)
                                .is_some_and(|s| s.eq_ignore_ascii_case("failed"));
                        if let Some(res) = item.get("result").or_else(|| item.get("output")) {
                            let res_text = extract_text_content(res);
                            maybe_extract_artifact_card(&res_text, &mut events);
                        }
                        events.push(StreamEvent::ToolStep {
                            call_id,
                            record: ToolStepRecord {
                                name,
                                summary,
                                ok: !has_err,
                                duration_ms: item.get("duration_ms").and_then(Value::as_u64),
                            },
                        });
                    }
                    "file_change" => {
                        let failed = item
                            .get("status")
                            .and_then(Value::as_str)
                            .is_some_and(|s| s.eq_ignore_ascii_case("failed"));
                        if !failed {
                            if let Some(changes) = item.get("changes").and_then(Value::as_array) {
                                for change in changes {
                                    if let Some(path) = non_empty_str(
                                        change.get("path").or_else(|| change.get("file_path")),
                                    ) {
                                        events.push(StreamEvent::ChangedFile(path.to_owned()));
                                    }
                                }
                            } else if let Some(path) =
                                non_empty_str(item.get("path").or_else(|| item.get("file_path")))
                            {
                                events.push(StreamEvent::ChangedFile(path.to_owned()));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        "turn.completed" => {
            if let Some(usage) = val.get("usage") {
                events.push(extract_usage(usage));
            }
        }
        "turn.failed" | "error" => {
            let msg = extract_error_message(val).unwrap_or("Codex CLI error").to_owned();
            events.push(StreamEvent::Finished {
                ok: false,
                exit_code: 1,
                duration_ms: 0,
                error: Some(msg),
            });
        }
        _ => {}
    }

    events
}

fn extract_agy_params<'a>(step: &'a Value, tc: Option<&'a Value>) -> Option<&'a Value> {
    const PARAM_KEYS: [&str; 8] = [
        "arguments",
        "parameters",
        "input",
        "args",
        "tool_args",
        "payload",
        "subagent",
        "tool_input",
    ];
    for source in [tc, Some(step)].into_iter().flatten() {
        for key in PARAM_KEYS {
            if let Some(v) = source.get(key)
                && !v.is_null()
            {
                return Some(v);
            }
        }
    }
    None
}

fn first_str_key<'a>(sources: &[Option<&'a Value>], keys: &[&str]) -> Option<&'a str> {
    for source in sources.iter().flatten() {
        for key in keys {
            if let Some(s) = non_empty_str(source.get(key)) {
                return Some(s);
            }
        }
    }
    None
}

fn first_val_key<'a>(sources: &[Option<&'a Value>], keys: &[&str]) -> Option<&'a Value> {
    for source in sources.iter().flatten() {
        for key in keys {
            if let Some(v) = source.get(key)
                && !v.is_null()
            {
                return Some(v);
            }
        }
    }
    None
}

fn extract_agy_tool_summary(
    step: &Value,
    tc: Option<&Value>,
    params: Option<&Value>,
    tool_name: &str,
) -> String {
    const SUMMARY_KEYS: [&str; 12] = [
        "toolSummary",
        "tool_summary",
        "title",
        "description",
        "summary",
        "CommandLine",
        "command",
        "Path",
        "file_path",
        "path",
        "Query",
        "query",
    ];
    let sources = [params, tc, Some(step)];

    if tool_name == "invoke_subagent" || tool_name.contains("subagent") {
        let role = first_str_key(&sources, &["Role", "role"]);
        let type_name = first_str_key(&sources, &["TypeName", "type_name", "subagent_type"]);
        match (role, type_name) {
            (Some(r), Some(t)) => {
                return truncate_chars(&format!("{r} ({t})"), MAX_SUMMARY_CHARS);
            }
            (Some(r), None) => return truncate_chars(r, MAX_SUMMARY_CHARS),
            (None, Some(t)) => return truncate_chars(t, MAX_SUMMARY_CHARS),
            (None, None) => {
                if let Some(prompt) = first_str_key(&sources, &["Prompt", "prompt"]) {
                    return truncate_chars(prompt, MAX_SUMMARY_CHARS);
                }
            }
        }
    }

    if tool_name == "send_message" || tool_name == "agent_message" {
        if let Some(recipient) = first_str_key(&sources, &["Recipient", "recipient"]) {
            return truncate_chars(&format!("To {recipient}"), MAX_SUMMARY_CHARS);
        }
        if let Some(msg) = first_str_key(&sources, &["Message", "message"]) {
            return truncate_chars(msg, MAX_SUMMARY_CHARS);
        }
    }

    if tool_name == "update_steps"
        && let Some(arr) = first_val_key(&sources, &["steps"]).and_then(Value::as_array)
        && !arr.is_empty()
    {
        let active_title = arr.iter().find_map(|item| {
            let status = item.get("status").and_then(Value::as_str).unwrap_or("");
            if status == "in_progress" {
                non_empty_str(item.get("title"))
            } else {
                None
            }
        });
        let label = match active_title {
            Some(title) => format!("{} checklist items: {title}", arr.len()),
            None => format!("{} checklist items", arr.len()),
        };
        return truncate_chars(&label, MAX_SUMMARY_CHARS);
    }

    if matches!(tool_name, "run_command" | "bash" | "shell" | "command")
        && let Some(s) = first_str_key(
            &sources,
            &["toolSummary", "tool_summary", "CommandLine", "command", "cmd"],
        )
    {
        return truncate_chars(s, MAX_SUMMARY_CHARS);
    }

    if matches!(
        tool_name,
        "read_file"
            | "edit_file"
            | "write_file"
            | "view_file"
            | "write_to_file"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "Write"
            | "Edit"
    ) && let Some(s) = first_str_key(&sources, &["Path", "path", "file_path", "TargetFile"])
    {
        return truncate_chars(s, MAX_SUMMARY_CHARS);
    }

    if matches!(tool_name, "search_web" | "web_search" | "grep" | "grep_search")
        && let Some(s) = first_str_key(&sources, &["query", "Query", "url", "Url", "pattern"])
    {
        return truncate_chars(s, MAX_SUMMARY_CHARS);
    }

    if let Some(s) = first_str_key(&[Some(step), tc, params], &SUMMARY_KEYS) {
        return truncate_chars(s, MAX_SUMMARY_CHARS);
    }
    if let Some(p) = params {
        let s = summarize_tool_input(p);
        if !s.trim().is_empty() {
            return s;
        }
    }
    if let Some(t) = tc {
        let s = summarize_tool_input(t);
        if !s.trim().is_empty() {
            return s;
        }
    }
    let fallback = tool_name.replace('_', " ");
    let trimmed = fallback.trim();
    if trimmed.is_empty() {
        "Run tool".to_owned()
    } else {
        truncate_chars(trimmed, MAX_SUMMARY_CHARS)
    }
}

fn parse_agy_value(val: &Value) -> Vec<StreamEvent> {
    if let Some(event_name) = val.get("event").and_then(Value::as_str) {
        let mut events = Vec::new();
        match event_name {
            "init" => {
                if let Some(cid) = non_empty_str(
                    val.get("conversation_id")
                        .or_else(|| val.get("init").and_then(|i| i.get("conversation_id")))
                        .or_else(|| val.get("session_id")),
                ) {
                    events.push(StreamEvent::SessionStarted(cid.to_owned()));
                }
            }
            "thinking" | "thought" | "reasoning" => {
                let candidate = val
                    .get("thinking_delta")
                    .or_else(|| val.get("reasoning_delta"))
                    .or_else(|| val.get("thought_delta"))
                    .or_else(|| val.get("thinking"))
                    .or_else(|| val.get("reasoning"))
                    .or_else(|| val.get("thought"))
                    .or_else(|| val.get("text"))
                    .or_else(|| val.get("content"));
                if let Some(thought) = candidate.and_then(extract_thinking_text) {
                    events.push(StreamEvent::ThinkingDelta(thought));
                }
            }
            "step_update" => {
                let step = val.get("step_update").unwrap_or(val);
                let step_type = step.get("step_type").and_then(Value::as_str).unwrap_or("");
                let state = step.get("state").and_then(Value::as_str).unwrap_or("");

                let thought_candidate = step
                    .get("thinking_delta")
                    .or_else(|| step.get("reasoning_delta"))
                    .or_else(|| step.get("thought_delta"))
                    .or_else(|| step.get("thinking"))
                    .or_else(|| step.get("reasoning"))
                    .or_else(|| step.get("thought"))
                    .or_else(|| {
                        matches!(step_type, "thinking" | "thought" | "reasoning")
                            .then(|| step.get("text").or_else(|| step.get("content")))
                            .flatten()
                    });
                if let Some(thought) = thought_candidate.and_then(extract_thinking_text) {
                    events.push(StreamEvent::ThinkingDelta(thought));
                }

                if let Some(delta) = step.get("text_delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    events.push(StreamEvent::TextDelta(delta.to_owned()));
                }

                let tc = step
                    .get("tool_call")
                    .or_else(|| step.get("tool_use"))
                    .or_else(|| step.get("tool_info"))
                    .or_else(|| step.get("subagent"));
                if matches!(
                    step_type,
                    "tool" | "tool_call" | "tool_use" | "command" | "subagent" | "agent_message"
                ) || step_type.contains("subagent")
                    || step.get("tool_name").is_some()
                    || tc.is_some()
                {
                    let name = tc
                        .and_then(|t| t.get("tool_name").or_else(|| t.get("name")))
                        .or_else(|| step.get("tool_name"))
                        .or_else(|| step.get("name"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(if step_type.is_empty() {
                            "tool"
                        } else {
                            step_type
                        })
                        .to_owned();
                    let params = extract_agy_params(step, tc);
                    let call_id = step
                        .get("step_index")
                        .and_then(Value::as_u64)
                        .map(|i| format!("agy-step-{i}"))
                        .or_else(|| {
                            tc.and_then(|t| {
                                non_empty_str(t.get("call_id").or_else(|| t.get("id")))
                                    .map(ToOwned::to_owned)
                            })
                        })
                        .or_else(|| {
                            non_empty_str(step.get("call_id").or_else(|| step.get("id")))
                                .map(ToOwned::to_owned)
                        });
                    let summary = extract_agy_tool_summary(step, tc, params, &name);
                    let ok = !state.eq_ignore_ascii_case("ERROR")
                        && !state.eq_ignore_ascii_case("FAILED")
                        && !state.eq_ignore_ascii_case("DENIED")
                        && !state.eq_ignore_ascii_case("REJECTED")
                        && step.get("error").is_none_or(Value::is_null)
                        && step.get("is_error").and_then(Value::as_bool) != Some(true);
                    events.push(StreamEvent::ToolStep {
                        call_id,
                        record: ToolStepRecord {
                            name: name.clone(),
                            summary,
                            ok,
                            duration_ms: step.get("duration_ms").and_then(Value::as_u64),
                        },
                    });

                    if matches!(
                        name.as_str(),
                        "write_file"
                            | "edit_file"
                            | "write_to_file"
                            | "replace_file_content"
                            | "multi_replace_file_content"
                            | "Write"
                            | "Edit"
                    ) {
                        let src = params.or(tc).unwrap_or(step);
                        collect_changed_files(src, &mut events);
                    }

                    let out = step
                        .get("output")
                        .or_else(|| step.get("tool_result"))
                        .or_else(|| step.get("result"))
                        .or_else(|| step.get("response"))
                        .or_else(|| {
                            tc.and_then(|t| {
                                t.get("output")
                                    .or_else(|| t.get("tool_result"))
                                    .or_else(|| t.get("result"))
                                    .or_else(|| t.get("response"))
                            })
                        });
                    if let Some(out_val) = out {
                        let out_text = extract_text_content(out_val);
                        maybe_extract_artifact_card(&out_text, &mut events);
                    }
                }
            }
            "result" => {
                let res = val.get("result").unwrap_or(val);
                if let Some(cid) = non_empty_str(
                    res.get("conversation_id")
                        .or_else(|| val.get("conversation_id"))
                        .or_else(|| res.get("session_id")),
                ) {
                    events.push(StreamEvent::SessionStarted(cid.to_owned()));
                }
                if let Some(usage) = res.get("usage").or_else(|| val.get("usage")) {
                    events.push(extract_usage(usage));
                }
                if let Some(card_val) = res
                    .get("studio_artifact_card")
                    .or_else(|| val.get("studio_artifact_card"))
                    && let Ok(card) = serde_json::from_value::<StudioArtifactCard>(card_val.clone())
                {
                    events.push(StreamEvent::ArtifactCard(card));
                }
                let status = res.get("status").and_then(Value::as_str).unwrap_or("");
                if status.eq_ignore_ascii_case("ERROR")
                    || status.eq_ignore_ascii_case("FAILED")
                    || res.get("error").is_some_and(|v| !v.is_null())
                {
                    let msg = extract_error_message(res)
                        .or_else(|| extract_error_message(val))
                        .unwrap_or("Antigravity run failed")
                        .to_owned();
                    events.push(StreamEvent::Finished {
                        ok: false,
                        exit_code: 1,
                        duration_ms: 0,
                        error: Some(msg),
                    });
                } else if let Some(resp) = non_empty_str(res.get("response")) {
                    events.push(StreamEvent::TextDelta(resp.to_owned()));
                }
            }
            "error" => {
                let msg = extract_error_message(val)
                    .unwrap_or("Antigravity CLI error")
                    .to_owned();
                events.push(StreamEvent::Finished {
                    ok: false,
                    exit_code: 1,
                    duration_ms: 0,
                    error: Some(msg),
                });
            }
            _ => {}
        }
        return events;
    }

    // Gemini CLI `result` envelopes carry `stats` or `status` rather than Claude's `usage`/`is_error`.
    if val.get("type").and_then(Value::as_str) == Some("result")
        && (val.get("stats").is_some() || val.get("status").is_some())
    {
        return parse_gemini_value(val);
    }

    // Fallback for Claude-compatible NDJSON envelopes emitted by wrappers, then Gemini CLI.
    let claude_events = parse_claude_value(val);
    if !claude_events.is_empty() {
        return claude_events;
    }
    parse_gemini_value(val)
}

fn parse_gemini_value(val: &Value) -> Vec<StreamEvent> {
    let mut events = Vec::new();
    let event_type = val.get("type").and_then(Value::as_str).unwrap_or("");

    match event_type {
        "init" => {
            if let Some(sid) = non_empty_str(val.get("session_id")) {
                events.push(StreamEvent::SessionStarted(sid.to_owned()));
            }
        }
        "message" => {
            let role = val.get("role").and_then(Value::as_str).unwrap_or("");
            if matches!(role, "assistant" | "model")
                && let Some(content) = val.get("content")
            {
                match content {
                    Value::String(s) if !s.is_empty() => {
                        events.push(StreamEvent::TextDelta(s.clone()));
                    }
                    Value::Array(items) => {
                        for item in items {
                            let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
                            if matches!(kind, "thought" | "thinking" | "reasoning") {
                                if let Some(thought) = extract_thinking_text(item) {
                                    events.push(StreamEvent::ThinkingDelta(thought));
                                }
                            } else {
                                let text = extract_text_content(item);
                                if !text.is_empty() {
                                    events.push(StreamEvent::TextDelta(text));
                                }
                            }
                        }
                    }
                    _ => {
                        let text = extract_text_content(content);
                        if !text.is_empty() {
                            events.push(StreamEvent::TextDelta(text));
                        }
                    }
                }
            }
        }
        "thought" | "thinking" | "reasoning" => {
            let candidate = val
                .get("content")
                .or_else(|| val.get("text"))
                .or_else(|| val.get("thinking"))
                .or_else(|| val.get("reasoning"))
                .or_else(|| val.get("thought"));
            if let Some(thought) = candidate.and_then(extract_thinking_text) {
                events.push(StreamEvent::ThinkingDelta(thought));
            }
        }
        "tool_use" => {
            let name = val
                .get("tool_name")
                .or_else(|| val.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_owned();
            let call_id =
                non_empty_str(val.get("tool_id").or_else(|| val.get("id"))).map(ToOwned::to_owned);
            let params = val
                .get("parameters")
                .or_else(|| val.get("input"))
                .or_else(|| val.get("args"))
                .or_else(|| val.get("arguments"));
            let summary = params.map_or_else(String::new, summarize_tool_input);
            events.push(StreamEvent::ToolStep {
                call_id,
                record: ToolStepRecord {
                    name: name.clone(),
                    summary,
                    ok: true,
                    duration_ms: val.get("duration_ms").and_then(Value::as_u64),
                },
            });
            if matches!(
                name.as_str(),
                "write_file" | "replace" | "edit_file" | "Write" | "Edit"
            ) && let Some(p) = params
            {
                collect_changed_files(p, &mut events);
            }
        }
        "tool_result" => {
            let call_id =
                non_empty_str(val.get("tool_id").or_else(|| val.get("id"))).map(ToOwned::to_owned);
            let name = val
                .get("tool_name")
                .or_else(|| val.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("tool_result")
                .to_owned();
            let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
            let is_failed = status_str.eq_ignore_ascii_case("error")
                || status_str.eq_ignore_ascii_case("failed")
                || val.get("is_error").and_then(Value::as_bool) == Some(true)
                || val.get("error").is_some_and(|v| !v.is_null());
            let raw_text = val
                .get("output")
                .or_else(|| val.get("result"))
                .or_else(|| val.get("content"))
                .map_or_else(String::new, extract_text_content);
            maybe_extract_artifact_card(&raw_text, &mut events);
            let summary = truncate_chars(raw_text.trim(), MAX_SUMMARY_CHARS);
            events.push(StreamEvent::ToolStep {
                call_id,
                record: ToolStepRecord {
                    name,
                    summary,
                    ok: !is_failed,
                    duration_ms: val.get("duration_ms").and_then(Value::as_u64),
                },
            });
        }
        "result" => {
            if let Some(sid) = non_empty_str(val.get("session_id")) {
                events.push(StreamEvent::SessionStarted(sid.to_owned()));
            }
            if let Some(stats) = val.get("stats").or_else(|| val.get("usage")) {
                events.push(extract_usage(stats));
            }
            let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
            if status_str.eq_ignore_ascii_case("error")
                || status_str.eq_ignore_ascii_case("failed")
                || val.get("error").is_some_and(|v| !v.is_null())
            {
                let msg = extract_error_message(val)
                    .unwrap_or("Gemini run failed")
                    .to_owned();
                events.push(StreamEvent::Finished {
                    ok: false,
                    exit_code: 1,
                    duration_ms: 0,
                    error: Some(msg),
                });
            }
        }
        "error" => {
            let msg = extract_error_message(val)
                .unwrap_or("Gemini CLI error")
                .to_owned();
            events.push(StreamEvent::Finished {
                ok: false,
                exit_code: 1,
                duration_ms: 0,
                error: Some(msg),
            });
        }
        _ => {}
    }

    events
}

fn combine_system_and_user(system_prompt: &str, user_prompt: &str) -> String {
    let sys = system_prompt.trim();
    let usr = user_prompt.trim();
    if sys.is_empty() {
        usr.to_owned()
    } else if usr.is_empty() {
        sys.to_owned()
    } else {
        format!("{sys}\n\n{usr}")
    }
}

fn is_result_line(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return false;
    }
    serde_json::from_str::<Value>(trimmed).is_ok_and(|v| {
        v.get("type").and_then(Value::as_str) == Some("result")
            || v.get("event").and_then(Value::as_str) == Some("result")
    })
}

fn is_truncated_result_prefix(line: &str) -> bool {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('{') {
        return false;
    }
    let head = truncate_utf8_prefix(trimmed, 256);
    head.contains("\"type\":\"result\"")
        || head.contains("\"type\": \"result\"")
        || head.contains("\"event\":\"result\"")
        || head.contains("\"event\": \"result\"")
}

fn is_codex_completed_agent_message_line(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return false;
    }
    serde_json::from_str::<Value>(trimmed).is_ok_and(|v| {
        v.get("type").and_then(Value::as_str) == Some("item.completed")
            && v.get("item")
                .and_then(|item| item.get("type"))
                .and_then(Value::as_str)
                == Some("agent_message")
    })
}

fn non_empty_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

fn extract_usage(usage: &Value) -> StreamEvent {
    let input_tokens = usage
        .get("input_tokens")
        .or_else(|| usage.get("prompt_tokens"))
        .or_else(|| usage.get("input"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output_tokens = usage
        .get("output_tokens")
        .or_else(|| usage.get("completion_tokens"))
        .or_else(|| usage.get("output"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    StreamEvent::Usage {
        input_tokens,
        output_tokens,
    }
}

fn extract_thinking_text(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => (!s.trim().is_empty()).then(|| s.clone()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().filter_map(extract_thinking_text).collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        Value::Object(map) => {
            for key in [
                "delta",
                "thinking_delta",
                "reasoning_delta",
                "thought_delta",
                "thinking",
                "reasoning",
                "thought",
                "text",
                "summary",
                "content",
            ] {
                if let Some(found) = map.get(key).and_then(extract_thinking_text) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_error_message(val: &Value) -> Option<&str> {
    non_empty_str(val.get("message"))
        .or_else(|| non_empty_str(val.get("error")))
        .or_else(|| val.get("error").and_then(|e| non_empty_str(e.get("message"))))
}

fn extract_text_content(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .or_else(|| item.get("text").and_then(Value::as_str))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(map) => map
            .get("text")
            .or_else(|| map.get("content"))
            .and_then(Value::as_str)
            .map_or_else(|| val.to_string(), ToOwned::to_owned),
        _ => String::new(),
    }
}

fn summarize_tool_input(val: &Value) -> String {
    const KEYS: [&str; 10] = [
        "toolSummary",
        "description",
        "command",
        "CommandLine",
        "Path",
        "file_path",
        "path",
        "TargetFile",
        "query",
        "Query",
    ];
    for key in KEYS {
        if let Some(s) = non_empty_str(val.get(key)) {
            return truncate_chars(s.trim(), MAX_SUMMARY_CHARS);
        }
    }
    if let Some(s) = val.as_str() {
        return truncate_chars(s.trim(), MAX_SUMMARY_CHARS);
    }
    if val.as_object().is_some_and(serde_json::Map::is_empty) {
        return String::new();
    }
    truncate_chars(&val.to_string(), MAX_SUMMARY_CHARS)
}

fn collect_changed_files(val: &Value, events: &mut Vec<StreamEvent>) {
    for key in ["Path", "file_path", "path", "TargetFile"] {
        if let Some(path) = non_empty_str(val.get(key)) {
            events.push(StreamEvent::ChangedFile(path.to_owned()));
            return;
        }
    }
}

fn maybe_extract_artifact_card(raw_text: &str, events: &mut Vec<StreamEvent>) {
    let trimmed = raw_text.trim();
    if !trimmed.starts_with('{') {
        return;
    }
    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
        if let Some(card_val) = parsed.get("studio_artifact_card")
            && let Ok(card) = serde_json::from_value::<StudioArtifactCard>(card_val.clone())
        {
            events.push(StreamEvent::ArtifactCard(card));
        } else if let Ok(card) = serde_json::from_value::<StudioArtifactCard>(parsed) {
            events.push(StreamEvent::ArtifactCard(card));
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

struct BoundedLine {
    text: String,
    truncated: bool,
}

// A blocked pipe read must not prevent the owner of the child from timing out
// the handshake. Keep backpressure and the original direct reader for CLI runs.
type NextLine = Box<dyn FnMut(Option<Instant>) -> Result<Option<BoundedLine>, &'static str>>;

fn stdout_lines(stdout: std::process::ChildStdout, rpc: bool) -> NextLine {
    const TIMEOUT: &str = "no turn/started within 30 seconds";
    // Even with excludeTurns, thread.preview can contain a large first prompt.
    const LIMIT: usize = 8 * 1024 * 1024;
    let mut reader = BufReader::new(stdout);
    let mut buf = Vec::with_capacity(4096);
    if !rpc {
        return Box::new(move |_| {
            Ok(read_bounded_line(
                &mut reader,
                &mut buf,
                MAX_STDOUT_LINE_BYTES,
            ))
        });
    }
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        while let Some(line) = read_bounded_line(&mut reader, &mut buf, LIMIT + 1) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    Box::new(move |deadline: Option<Instant>| {
        let line = if let Some(end) = deadline {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(TIMEOUT);
            }
            match rx.recv_timeout(remaining) {
                Ok(line) => Some(line),
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(TIMEOUT),
            }
        } else {
            rx.recv().ok()
        };
        if line
            .as_ref()
            .is_some_and(|s| s.truncated || s.text.len() > LIMIT)
        {
            return Err("app-server response exceeded 8 MiB");
        }
        Ok(line)
    })
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> Option<BoundedLine> {
    buf.clear();
    let mut total = 0usize;
    let mut truncated = false;
    loop {
        let Ok(available) = reader.fill_buf() else {
            return None;
        };
        if available.is_empty() {
            if total == 0 {
                return None;
            }
            break;
        }
        let newline_pos = available.iter().position(|&b| b == b'\n');
        let consume = newline_pos.map_or(available.len(), |idx| idx + 1);
        let copy_slice = newline_pos.map_or(available, |idx| &available[..idx]);
        if buf.len() < max_bytes {
            let room = max_bytes - buf.len();
            let take = copy_slice.len().min(room);
            buf.extend_from_slice(&copy_slice[..take]);
            if copy_slice.len() > room {
                truncated = true;
            }
        } else if !copy_slice.is_empty() {
            truncated = true;
        }
        total += consume;
        reader.consume(consume);
        if newline_pos.is_some() {
            break;
        }
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Some(BoundedLine {
        text: String::from_utf8_lossy(buf).into_owned(),
        truncated,
    })
}

fn read_bounded_stderr<R: Read>(stderr: Option<R>) -> String {
    let Some(mut pipe) = stderr else {
        return String::new();
    };
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out.len() < MAX_STDERR_BYTES {
                    let take = n.min(MAX_STDERR_BYTES - out.len());
                    out.extend_from_slice(&chunk[..take]);
                }
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(unix)]
fn send_signal_to_process_group(group_id: u32, signal: libc::c_int) {
    let Ok(leader) = libc::pid_t::try_from(group_id) else {
        return;
    };
    if leader <= 1 {
        return;
    }
    // SAFETY: Caller holds `process_group_leader` mutex and observed `Some(group_id)`.
    // Because the waiter thread clears `process_group_leader` to `None` strictly before
    // `child.wait()` reaps the child, the leader created via `CommandExt::process_group(0)`
    // is guaranteed unreaped and its PID/PGID cannot have been recycled by the kernel.
    // Guarding `leader <= 1` also makes `libc::kill(-1, ...)` structurally unreachable.
    let _ = unsafe { libc::kill(-leader, signal) };
}

#[cfg(unix)]
fn escalate_sigkill(process_group_leader: &Mutex<Option<u32>>) {
    const ESCALATION_STEP: Duration = Duration::from_millis(20);
    const ESCALATION_STEPS: usize = 6;

    for _ in 0..ESCALATION_STEPS {
        thread::sleep(ESCALATION_STEP);
        if lock_unpoisoned(process_group_leader).is_none() {
            return;
        }
    }

    let guard = lock_unpoisoned(process_group_leader);
    if let Some(pgid) = *guard {
        send_signal_to_process_group(pgid, libc::SIGKILL);
    }
}

#[cfg(unix)]
fn wait_until_exited_without_reaping(pid: u32) {
    let Some(id) = libc::id_t::try_from(pid).ok() else {
        return;
    };
    loop {
        // SAFETY: `libc::siginfo_t` is a C POD struct; zero-initialization is valid
        // before passing its pointer to `libc::waitid`.
        let mut siginfo: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `WEXITED | WNOWAIT` blocks until child `pid` exits without reaping its
        // zombie entry, keeping PID/PGID pinned until `process_group_leader` is cleared.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                id,
                &raw mut siginfo,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if rc == 0 {
            return;
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return;
    }
}

fn reap_child_safely(child: &mut std::process::Child, control: &RunControl) -> i32 {
    #[cfg(unix)]
    {
        wait_until_exited_without_reaping(child.id());

        // While the process-group leader is still an unreaped zombie, its PGID cannot
        // be recycled. On cancellation, SIGKILL any surviving grandchild in the same
        // process group (which may still hold stderr open) before disarming signaling
        // and reaping the leader.
        let mut guard = lock_unpoisoned(&control.process_group_leader);
        if control.is_cancelled()
            && let Some(pgid) = *guard
        {
            send_signal_to_process_group(pgid, libc::SIGKILL);
        }
        *guard = None;
        drop(guard);
    }

    #[cfg(not(unix))]
    {
        let mut guard = lock_unpoisoned(&control.process_group_leader);
        *guard = None;
        drop(guard);
    }

    match child.wait() {
        Ok(status) => status.code().unwrap_or(-1),
        Err(_) => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn picker_version_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("codex");
        std::fs::write(&path, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        assert!(codex_version(&path, start + Duration::from_millis(100)).is_none());
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn parses_claude_ndjson_events() {
        let init_line = r#"{"type":"system","session_id":"claude-sess-1"}"#;
        let evs = parse_ndjson_line(EngineKind::Claude, init_line);
        assert!(matches!(
            evs.as_slice(),
            [StreamEvent::SessionStarted(id)] if id == "claude-sess-1"
        ));

        let assistant_line = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Checking audio loudness"},{"type":"text","text":"Mastered to -14 LUFS."},{"type":"tool_use","name":"Edit","input":{"file_path":"crates/vh-app/src/main.rs"}}]}}"#;
        let evs2 = parse_ndjson_line(EngineKind::Claude, assistant_line);
        assert!(
            evs2.iter()
                .any(|e| matches!(e, StreamEvent::ThinkingDelta(t) if t.contains("loudness")))
        );
        assert!(
            evs2.iter()
                .any(|e| matches!(e, StreamEvent::TextDelta(t) if t.contains("-14 LUFS")))
        );
        assert!(
            evs2.iter()
                .any(|e| matches!(e, StreamEvent::ChangedFile(p) if p == "crates/vh-app/src/main.rs"))
        );

        let result_line = r#"{"type":"result","session_id":"claude-sess-1","usage":{"input_tokens":1200,"output_tokens":340},"result":"Done"}"#;
        let evs3 = parse_ndjson_line(EngineKind::Claude, result_line);
        assert!(evs3.iter().any(|e| matches!(
            e,
            StreamEvent::Usage {
                input_tokens: 1200,
                output_tokens: 340
            }
        )));
    }

    #[test]
    fn parses_codex_ndjson_events() {
        let thread_line = r#"{"type":"thread.started","thread_id":"codex-th-42"}"#;
        let evs = parse_ndjson_line(EngineKind::Codex, thread_line);
        assert!(matches!(
            evs.as_slice(),
            [StreamEvent::SessionStarted(id)] if id == "codex-th-42"
        ));

        let msg_line = r#"{"type":"item.completed","item":{"type":"agent_message","text":"Contact sheet rendered."}}"#;
        let evs2 = parse_ndjson_line(EngineKind::Codex, msg_line);
        assert!(matches!(
            evs2.as_slice(),
            [StreamEvent::TextDelta(t)] if t == "Contact sheet rendered."
        ));

        let file_line = r#"{"type":"item.completed","item":{"type":"file_change","status":"completed","changes":[{"path":"studio-vault/Skills/fframes/SKILL.md"}]}}"#;
        let evs3 = parse_ndjson_line(EngineKind::Codex, file_line);
        assert!(matches!(
            evs3.as_slice(),
            [StreamEvent::ChangedFile(p)] if p == "studio-vault/Skills/fframes/SKILL.md"
        ));

        let turn_line = r#"{"type":"turn.completed","usage":{"input_tokens":800,"output_tokens":210}}"#;
        let evs4 = parse_ndjson_line(EngineKind::Codex, turn_line);
        assert!(matches!(
            evs4.as_slice(),
            [StreamEvent::Usage {
                input_tokens: 800,
                output_tokens: 210
            }]
        ));
    }

    #[test]
    fn parses_agy_ndjson_events() {
        let init_line = r#"{"event":"init","conversation_id":"agy-conv-99"}"#;
        let evs = parse_ndjson_line(EngineKind::Agy, init_line);
        assert!(matches!(
            evs.as_slice(),
            [StreamEvent::SessionStarted(id)] if id == "agy-conv-99"
        ));

        let step_line = r#"{"event":"step_update","step_update":{"step_type":"tool_call","state":"DONE","thinking_delta":"Planning Remotion scene","text_delta":"Scene ready.","tool_name":"write_file","arguments":{"Path":"remotion/src/Hero.tsx"}}}"#;
        let evs2 = parse_ndjson_line(EngineKind::Agy, step_line);
        assert!(
            evs2.iter()
                .any(|e| matches!(e, StreamEvent::ThinkingDelta(t) if t.contains("Remotion")))
        );
        assert!(
            evs2.iter()
                .any(|e| matches!(e, StreamEvent::TextDelta(t) if t == "Scene ready."))
        );
        assert!(
            evs2.iter()
                .any(|e| matches!(e, StreamEvent::ChangedFile(p) if p == "remotion/src/Hero.tsx"))
        );

        let res_line = r#"{"event":"result","result":{"status":"OK","conversation_id":"agy-conv-99","usage":{"input_tokens":500,"output_tokens":150},"response":"All checks passed."}}"#;
        let evs3 = parse_ndjson_line(EngineKind::Agy, res_line);
        assert!(evs3.iter().any(|e| matches!(
            e,
            StreamEvent::Usage {
                input_tokens: 500,
                output_tokens: 150
            }
        )));
        assert!(
            evs3.iter()
                .any(|e| matches!(e, StreamEvent::TextDelta(t) if t == "All checks passed."))
        );
    }

    #[test]
    fn bounded_utf8_buffers_cap_cleanly_on_multibyte_boundaries() {
        // Multi-byte UTF-8 emojis (4 bytes each) + accented chars (2 bytes each).
        let sample = "🎬é🎬é🎬é🎬";

        let mut head = BoundedUtf8Buffer::new(10, CapPolicy::KeepHead);
        head.push_str(sample);
        assert!(head.was_truncated());
        assert!(head.len_bytes() <= 10);
        let head_snap = head.snapshot();
        assert!(std::str::from_utf8(head_snap.as_bytes()).is_ok());
        assert_eq!(head_snap, "🎬é🎬");

        let mut tail = BoundedUtf8Buffer::new(10, CapPolicy::KeepTail);
        tail.push_str("alpha🎬");
        tail.push_str("beta🎬");
        tail.push_str("é🎬");
        assert!(tail.was_truncated());
        assert!(tail.len_bytes() <= 10);
        let tail_snap = tail.snapshot();
        assert!(std::str::from_utf8(tail_snap.as_bytes()).is_ok());
        assert!(tail_snap.ends_with("é🎬"));
    }

    #[test]
    fn available_models_includes_expected_defaults() {
        let agy_models = available_models(EngineKind::Agy);
        assert!(agy_models.iter().any(|m| m.id == "gemini-4-neon-high" && m.is_default));
        assert!(agy_models.iter().any(|m| m.id == "gemini-4-neon-xhigh"));

        let claude_models = available_models(EngineKind::Claude);
        assert!(claude_models.iter().any(|m| m.id == "claude-opus-5-5" && m.is_default));
        assert!(claude_models.iter().any(|m| m.id == "claude-haiku-5-5"));

        let codex_models = available_models(EngineKind::Codex);
        assert!(codex_models.iter().any(|m| m.id == "gpt-6.3-astra" && m.is_default));
        assert!(codex_models.iter().any(|m| m.id == "gpt-6.2-sol"));
    }

    fn command_args(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn resolve_agy_model_and_effort_never_emits_conflicting_flags() {
        // Explicit effort-suffixed model does not also emit --effort.
        assert_eq!(
            resolve_agy_model_and_effort(Some("gemini-4-neon-high"), ReasoningEffort::High),
            (Some("gemini-4-neon-high".to_owned()), None)
        );
        // Bare family model gets resolved effort suffix and no --effort flag.
        assert_eq!(
            resolve_agy_model_and_effort(Some("gemini-4-neon"), ReasoningEffort::XHigh),
            (Some("gemini-4-neon-xhigh".to_owned()), None)
        );
        // Model whose max effort is High clamps XHigh to High.
        assert_eq!(
            resolve_agy_model_and_effort(Some("claude-opus-5-5"), ReasoningEffort::XHigh),
            (Some("claude-opus-5-5-high".to_owned()), None)
        );
        // Orchestrator and non-suffixed models keep exact ID and no --effort flag.
        assert_eq!(
            resolve_agy_model_and_effort(
                Some("gemini-pro-orchestrator-neon"),
                ReasoningEffort::XHigh
            ),
            (Some("gemini-pro-orchestrator-neon".to_owned()), None)
        );
        assert_eq!(
            resolve_agy_model_and_effort(Some("gemini-4-flash"), ReasoningEffort::Medium),
            (Some("gemini-4-flash".to_owned()), None)
        );
        // None or "default" omits --model and emits explicit --effort.
        assert_eq!(
            resolve_agy_model_and_effort(None, ReasoningEffort::Medium),
            (None, Some("medium"))
        );
        assert_eq!(
            resolve_agy_model_and_effort(Some("default"), ReasoningEffort::High),
            (None, Some("high"))
        );
        // Incompatible model falls back to effort-only flag.
        assert_eq!(
            resolve_agy_model_and_effort(Some("gpt-5.4-codex"), ReasoningEffort::Low),
            (None, Some("low"))
        );

        // Verify built `agy` command never contains both `--model` and `--effort`.
        let req = RunRequest {
            engine: EngineKind::Agy,
            execution_mode: ExecutionMode::Edit,
            working_dir: PathBuf::from("/tmp"),
            system_prompt: "System contract".to_owned(),
            prompt: "Trim intro".to_owned(),
            model: Some("gemini-4-neon-high".to_owned()),
            reasoning_effort: ReasoningEffort::High,
            session_id: None,
            allowed_tools: Vec::new(),
            mcp_server_cmd: None,
            isolate_mcp: false,
            studio_env: BTreeMap::new(),
            prepend_path: None,
        };
        let args = command_args(&build_command(Path::new("/usr/bin/agy"), &req));
        assert!(args.iter().any(|a| a == "--model"));
        assert!(args.iter().any(|a| a == "gemini-4-neon-high"));
        assert!(!args.iter().any(|a| a == "--effort"));
    }

    #[test]
    fn build_command_skips_duplicate_system_prompt_when_resuming_all_engines() {
        let sys = "UNIQUE_SYSTEM_PREFIX_MARKER";
        let user = "Follow up on scene 2";

        for engine in EngineKind::ALL {
            let fresh_req = RunRequest {
                engine,
                execution_mode: ExecutionMode::Edit,
                working_dir: PathBuf::from("/tmp"),
                system_prompt: sys.to_owned(),
                prompt: user.to_owned(),
                model: None,
                reasoning_effort: ReasoningEffort::Medium,
                session_id: None,
                allowed_tools: Vec::new(),
                mcp_server_cmd: None,
                isolate_mcp: false,
                studio_env: BTreeMap::new(),
                prepend_path: None,
            };
            let fresh_args = command_args(&build_command(Path::new("/usr/bin/tool"), &fresh_req));
            assert!(
                fresh_args.iter().any(|a| a.contains(sys)),
                "fresh run for {} must include system prompt",
                engine.as_str()
            );

            let mut resume_req = fresh_req;
            resume_req.session_id = Some("sess-resume-42".to_owned());
            let resume_args = command_args(&build_command(Path::new("/usr/bin/tool"), &resume_req));
            assert!(
                !resume_args.iter().any(|a| a.contains(sys)),
                "resumed run for {} must skip duplicate system prompt: {resume_args:?}",
                engine.as_str()
            );
            assert!(
                !resume_args.iter().any(|a| a == "--append-system-prompt"),
                "resumed run for {} must not pass --append-system-prompt",
                engine.as_str()
            );
            assert!(
                resume_args.iter().any(|a| a.contains(user)),
                "resumed run for {} must still include user prompt",
                engine.as_str()
            );
            assert!(
                resume_args.iter().any(|a| a == "sess-resume-42"),
                "resumed run for {} must include session id",
                engine.as_str()
            );
        }
    }

    #[test]
    fn parses_agy_parameters_subagent_call_id_and_structured_thinking() {
        let param_line = r#"{"event":"step_update","step_update":{"step_index":4,"step_type":"tool_call","state":"RUNNING","tool_name":"read_file","parameters":{"Path":"crates/vh-runtime/src/engine.rs"}}}"#;
        let evs = parse_ndjson_line(EngineKind::Agy, param_line);
        assert!(evs.iter().any(|e| matches!(
            e,
            StreamEvent::ToolStep {
                call_id: Some(cid),
                record
            } if cid == "agy-step-4"
                && record.name == "read_file"
                && record.summary == "crates/vh-runtime/src/engine.rs"
                && record.ok
        )));

        let subagent_line = r#"{"event":"step_update","step_update":{"step_index":7,"step_type":"subagent","state":"DONE","tool_name":"invoke_subagent","subagent":{"Role":"Media Auditor","TypeName":"research","Prompt":"Inspect loudness"}}}"#;
        let evs_sub = parse_ndjson_line(EngineKind::Agy, subagent_line);
        assert!(evs_sub.iter().any(|e| matches!(
            e,
            StreamEvent::ToolStep {
                call_id: Some(cid),
                record
            } if cid == "agy-step-7"
                && record.name == "invoke_subagent"
                && record.summary == "Media Auditor (research)"
        )));

        // Array and object reasoning/thought deltas.
        let reasoning_arr = r#"{"event":"step_update","step_update":{"step_type":"reasoning","reasoning":[{"text":"Check frame rate"},{"thought":"Confirm 24fps lock"}]}}"#;
        let evs_r1 = parse_ndjson_line(EngineKind::Agy, reasoning_arr);
        assert!(evs_r1.iter().any(|e| matches!(
            e,
            StreamEvent::ThinkingDelta(t) if t == "Check frame rate\nConfirm 24fps lock"
        )));

        let thought_obj = r#"{"event":"step_update","step_update":{"step_type":"thinking","thought":{"delta":"Evaluating audio peak"}}}"#;
        let evs_r2 = parse_ndjson_line(EngineKind::Agy, thought_obj);
        assert!(evs_r2.iter().any(|e| matches!(
            e,
            StreamEvent::ThinkingDelta(t) if t == "Evaluating audio peak"
        )));
    }

    #[test]
    fn parses_gemini_cli_fallback_events_under_agy() {
        let init_line = r#"{"type":"init","session_id":"gem-sess-7"}"#;
        let evs_init = parse_ndjson_line(EngineKind::Agy, init_line);
        assert!(matches!(
            evs_init.as_slice(),
            [StreamEvent::SessionStarted(id)] if id == "gem-sess-7"
        ));

        let msg_line = r#"{"type":"message","role":"assistant","delta":true,"content":"Rendering preview..."}"#;
        let evs_msg = parse_ndjson_line(EngineKind::Agy, msg_line);
        assert!(matches!(
            evs_msg.as_slice(),
            [StreamEvent::TextDelta(t)] if t == "Rendering preview..."
        ));

        let tool_use = r#"{"type":"tool_use","tool_id":"gem-call-1","tool_name":"write_file","parameters":{"path":"out/scene.json"}}"#;
        let tool_use_events = parse_ndjson_line(EngineKind::Agy, tool_use);
        assert!(tool_use_events.iter().any(|e| matches!(
            e,
            StreamEvent::ToolStep {
                call_id: Some(cid),
                record
            } if cid == "gem-call-1" && record.name == "write_file" && record.summary == "out/scene.json"
        )));
        assert!(tool_use_events.iter().any(|e| matches!(
            e,
            StreamEvent::ChangedFile(p) if p == "out/scene.json"
        )));

        let tool_res = r#"{"type":"tool_result","tool_id":"gem-call-1","status":"success","output":"Wrote 512 bytes"}"#;
        let tool_result_events = parse_ndjson_line(EngineKind::Agy, tool_res);
        assert!(tool_result_events.iter().any(|e| matches!(
            e,
            StreamEvent::ToolStep {
                call_id: Some(cid),
                record
            } if cid == "gem-call-1" && record.summary == "Wrote 512 bytes" && record.ok
        )));

        let result_stats = r#"{"type":"result","session_id":"gem-sess-7","status":"success","stats":{"input_tokens":640,"output_tokens":180}}"#;
        let evs_res = parse_ndjson_line(EngineKind::Agy, result_stats);
        assert!(evs_res.iter().any(|e| matches!(
            e,
            StreamEvent::SessionStarted(id) if id == "gem-sess-7"
        )));
        assert!(evs_res.iter().any(|e| matches!(
            e,
            StreamEvent::Usage {
                input_tokens: 640,
                output_tokens: 180
            }
        )));
    }

    #[test]
    fn parses_claude_stream_event_deltas_and_tool_block_start() {
        let text_delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello studio"}}}"#;
        let text_events = parse_ndjson_line(EngineKind::Claude, text_delta);
        assert!(matches!(
            text_events.as_slice(),
            [StreamEvent::TextDelta(t)] if t == "Hello studio"
        ));

        let thinking_delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Weighing cut points"}}}"#;
        let thinking_events = parse_ndjson_line(EngineKind::Claude, thinking_delta);
        assert!(matches!(
            thinking_events.as_slice(),
            [StreamEvent::ThinkingDelta(t)] if t == "Weighing cut points"
        ));

        let tool_start = r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_99","name":"Edit","input":{"file_path":"src/timeline.rs"}}}}"#;
        let tool_start_events = parse_ndjson_line(EngineKind::Claude, tool_start);
        assert!(tool_start_events.iter().any(|e| matches!(
            e,
            StreamEvent::ToolStep {
                call_id: Some(cid),
                record
            } if cid == "toolu_99" && record.name == "Edit" && record.summary == "src/timeline.rs"
        )));
        assert!(tool_start_events.iter().any(|e| matches!(
            e,
            StreamEvent::ChangedFile(p) if p == "src/timeline.rs"
        )));
    }

    #[test]
    fn parses_agy_result_with_null_error_as_success() {
        let null_err_line =
            r#"{"event":"result","result":{"status":"OK","error":null,"response":"Done"}}"#;
        let evs = parse_ndjson_line(EngineKind::Agy, null_err_line);
        assert!(
            evs.iter()
                .any(|e| matches!(e, StreamEvent::TextDelta(t) if t == "Done")),
            "expected TextDelta(\"Done\") when error is null, got: {evs:?}"
        );
        assert!(
            !evs.iter()
                .any(|e| matches!(e, StreamEvent::Finished { ok: false, .. })),
            "null error must not emit a failed Finished event: {evs:?}"
        );

        // Verify the runner's terminal status calculation stays ok: true, error: None.
        let mut stream_error: Option<String> = None;
        for ev in &evs {
            if let StreamEvent::Finished {
                ok: false,
                error: Some(msg),
                ..
            } = ev
            {
                stream_error = Some(msg.clone());
            }
        }
        let terminal = StreamEvent::Finished {
            ok: stream_error.is_none(),
            exit_code: 0,
            duration_ms: 0,
            error: stream_error,
        };
        assert!(matches!(
            terminal,
            StreamEvent::Finished {
                ok: true,
                error: None,
                ..
            }
        ));

        // Non-null error still emits Finished { ok: false, error: Some(...) }.
        let real_err_line =
            r#"{"event":"result","result":{"status":"OK","error":"quota exceeded","response":"Ignored"}}"#;
        let err_evs = parse_ndjson_line(EngineKind::Agy, real_err_line);
        assert!(err_evs.iter().any(|e| matches!(
            e,
            StreamEvent::Finished {
                ok: false,
                error: Some(msg),
                ..
            } if msg == "quota exceeded"
        )));
    }

    #[cfg(unix)]
    fn process_group_is_gone(pgid: u32) -> bool {
        let Ok(leader) = libc::pid_t::try_from(pgid) else {
            return true;
        };
        // SAFETY: Signal 0 only probes whether any process remains in process group `leader`.
        let rc = unsafe { libc::kill(-leader, 0) };
        rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    #[cfg(unix)]
    #[test]
    fn run_handle_drop_cancels_active_process_group_quickly() {
        let runner = EngineRunner::new();
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let handle = runner
            .spawn_prepared_command(EngineKind::Codex, cmd, None)
            .expect("spawn sleep 30");

        let pgid = handle
            .control
            .active_leader()
            .expect("active process group leader");
        let pgid_lock = Arc::clone(&handle.control.process_group_leader);

        let drop_started = Instant::now();
        drop(handle);
        let drop_elapsed = drop_started.elapsed();
        assert!(
            drop_elapsed < Duration::from_millis(50),
            "dropping RunHandle must not block calling thread (took {drop_elapsed:?})"
        );

        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if lock_unpoisoned(&pgid_lock).is_none() && process_group_is_gone(pgid) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }

        assert!(
            lock_unpoisoned(&pgid_lock).is_none(),
            "waiter thread must clear process_group_leader after reaping"
        );
        assert!(
            process_group_is_gone(pgid),
            "process group {pgid} must be terminated promptly with zero stray sleep process"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_handle_cancel_after_reap_is_safe_noop() {
        let runner = EngineRunner::new();
        let cmd = Command::new("true");
        let handle = runner
            .spawn_prepared_command(EngineKind::Codex, cmd, None)
            .expect("spawn true");

        let mut saw_finished = false;
        while let Ok(ev) = handle.rx.recv_timeout(Duration::from_secs(5)) {
            if matches!(ev, StreamEvent::Finished { ok: true, .. }) {
                saw_finished = true;
                break;
            }
        }
        assert!(saw_finished, "expected Finished {{ ok: true }} from true");
        assert!(
            handle.control.active_leader().is_none(),
            "process_group_leader must be None after Finished"
        );

        for _ in 0..3 {
            handle.cancel();
        }
        assert!(
            handle.control.active_leader().is_none(),
            "process_group_leader must remain None after repeated cancel() calls"
        );
        assert!(
            !handle.control.escalation_spawned.load(Ordering::Acquire),
            "cancel() after reap must not spawn an escalation thread"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_handle_escalates_sigterm_ignoring_child_to_sigkill() {
        let runner = EngineRunner::new();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap '' TERM; printf 'READY\\n'; sleep 30"]);
        let handle = runner
            .spawn_prepared_command(EngineKind::Codex, cmd, None)
            .expect("spawn SIGTERM-ignoring shell");

        let pgid = handle
            .control
            .active_leader()
            .expect("active process group leader");

        let mut ready = false;
        let ready_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < ready_deadline {
            let remaining = ready_deadline.saturating_duration_since(Instant::now());
            match handle.rx.recv_timeout(remaining) {
                Ok(StreamEvent::TextDelta(text)) if text.contains("READY") => {
                    ready = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        assert!(ready, "shell must install SIGTERM trap and print READY");

        let cancel_started = Instant::now();
        handle.cancel();
        let cancel_elapsed = cancel_started.elapsed();
        assert!(
            cancel_elapsed < Duration::from_millis(50),
            "cancel() must return immediately without blocking (took {cancel_elapsed:?})"
        );
        assert!(
            handle.control.escalation_spawned.load(Ordering::Acquire),
            "cancel() must spawn background SIGKILL escalation thread"
        );

        let mut saw_cancelled_finish = false;
        let kill_deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < kill_deadline {
            let remaining = kill_deadline.saturating_duration_since(Instant::now());
            match handle.rx.recv_timeout(remaining) {
                Ok(StreamEvent::Finished { ok: false, .. }) => {
                    saw_cancelled_finish = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let total_elapsed = cancel_started.elapsed();
        assert!(
            saw_cancelled_finish,
            "escalation thread must kill SIGTERM-ignoring child with SIGKILL within ~500ms (elapsed {total_elapsed:?})"
        );
        assert!(
            total_elapsed >= Duration::from_millis(100),
            "child should have ignored SIGTERM until the 120ms escalation window (elapsed {total_elapsed:?})"
        );
        assert!(
            handle.control.active_leader().is_none(),
            "process_group_leader must be cleared after SIGKILL reap"
        );
        assert!(
            process_group_is_gone(pgid),
            "entire process group {pgid} (shell + sleep) must be gone after SIGKILL"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_handle_cancel_kills_sigterm_ignoring_grandchild_holding_stderr() {
        let runner = EngineRunner::new();
        let mut cmd = Command::new("sh");
        // Leader shell exits immediately on SIGTERM, while the background grandchild
        // ignores SIGTERM and keeps stderr open (stdout closed so stdout EOFs right away).
        cmd.args([
            "-c",
            "(trap '' TERM; exec sleep 30) 1>/dev/null & printf 'READY\\n'; wait",
        ]);
        let handle = runner
            .spawn_prepared_command(EngineKind::Codex, cmd, None)
            .expect("spawn shell with SIGTERM-ignoring grandchild");

        let pgid = handle
            .control
            .active_leader()
            .expect("active process group leader");

        let mut ready = false;
        let ready_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < ready_deadline {
            let remaining = ready_deadline.saturating_duration_since(Instant::now());
            match handle.rx.recv_timeout(remaining) {
                Ok(StreamEvent::TextDelta(text)) if text.contains("READY") => {
                    ready = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        assert!(ready, "shell must spawn grandchild and print READY");

        let cancel_started = Instant::now();
        handle.cancel();

        let mut saw_cancelled_finish = false;
        let finish_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < finish_deadline {
            let remaining = finish_deadline.saturating_duration_since(Instant::now());
            match handle.rx.recv_timeout(remaining) {
                Ok(StreamEvent::Finished { ok: false, .. }) => {
                    saw_cancelled_finish = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let elapsed = cancel_started.elapsed();
        assert!(
            saw_cancelled_finish,
            "reap_child_safely must SIGKILL surviving grandchild holding stderr open (elapsed {elapsed:?})"
        );
        assert!(
            elapsed < Duration::from_secs(1),
            "cancellation must complete promptly without waiting for 30s grandchild (elapsed {elapsed:?})"
        );
        assert!(
            handle.control.active_leader().is_none(),
            "process_group_leader must be cleared after reap"
        );
        // Allow init/subreaper a brief moment to reap the SIGKILLed grandchild zombie.
        let reap_deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < reap_deadline && !process_group_is_gone(pgid) {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            process_group_is_gone(pgid),
            "process group {pgid} including grandchild must be completely gone"
        );
    }

    fn command_env_map(cmd: &Command) -> BTreeMap<String, Option<String>> {
        cmd.get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    include!("engine/steer_tests.rs");
    #[test]
    fn regression_logs_auto_resume_noninteractive() {
        let mut req = sample_run_request(EngineKind::Codex);
        req.execution_mode = ExecutionMode::Auto;
        req.session_id = Some("session".into());
        let cmd = build_codex_cmd(Path::new("codex"), &req);
        assert!(
            cmd.get_args()
                .any(|arg| arg == r#"approval_policy="never""#)
        );
    }

    fn sample_run_request(engine: EngineKind) -> RunRequest {
        RunRequest {
            engine,
            execution_mode: ExecutionMode::Edit,
            working_dir: PathBuf::from("/tmp"),
            system_prompt: "Studio system contract".to_owned(),
            prompt: "Inspect project timeline".to_owned(),
            model: None,
            reasoning_effort: ReasoningEffort::Medium,
            session_id: None,
            allowed_tools: Vec::new(),
            mcp_server_cmd: None,
            isolate_mcp: false,
            studio_env: BTreeMap::new(),
            prepend_path: None,
        }
    }

    #[test]
    fn is_scrubbed_env_key_blocks_secrets_loader_vars_and_malformed_names() {
        for blocked in [
            "",
            "BAD=KEY",
            "BAD KEY",
            " BAD",
            "BAD-KEY",
            "BAD.KEY",
            "1BAD",
            "BAD\0KEY",
            "BAD\nKEY",
            "BAD\tKEY",
            "OPENAI_API_KEY",
            "openai_api_key",
            "ANTHROPIC_API_KEY",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "ELEVENLABS_API_KEY",
            "FAL_KEY",
            "REPLICATE_API_TOKEN",
            "PEXELS_API_KEY",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_SESSION_TOKEN",
            "GITHUB_TOKEN",
            "GH_TOKEN",
            "LD_PRELOAD",
            "ld_preload",
            "LD_LIBRARY_PATH",
            "LD_AUDIT",
            "DYLD_INSERT_LIBRARIES",
            "DYLD_LIBRARY_PATH",
            "NODE_OPTIONS",
            "PYTHONPATH",
            "PYTHONSTARTUP",
            "BASH_ENV",
            "ENV",
            "PROMPT_COMMAND",
            "SHELLOPTS",
            "PS4",
        ] {
            assert!(
                is_scrubbed_env_key(blocked),
                "expected env key {blocked:?} to be scrubbed"
            );
        }

        for allowed in [
            "CLIPNIC_VAULT",
            "CLIPNIC_SOCK",
            "CLIPNIC_PROJECT",
            "CLIPNIC_CALLER_PROVIDER",
            "RUST_LOG",
            "_PRIVATE_OK_1",
        ] {
            assert!(
                !is_scrubbed_env_key(allowed),
                "expected env key {allowed:?} to be allowed"
            );
        }
    }

    #[test]
    fn prepare_command_claude_writes_0600_mcp_config_scrubs_env_and_cleans_up_on_drop() {
        let attachment =
            McpStdioAttachment::new("clipnic", PathBuf::from("/usr/local/bin/clipnic"))
                .with_args(["mcp", "serve", "--project", "demo"])
                .with_env_var("CLIPNIC_VAULT", "/tmp/studio-vault")
                .with_env_var("OPENAI_API_KEY", "sk-must-be-stripped")
                .with_env_var("PEXELS_API_KEY", "px-must-be-stripped")
                .with_env_var("AWS_SESSION_TOKEN", "aws-session-secret")
                .with_env_var("LD_PRELOAD", "/tmp/evil.so")
                .with_env_var("LD_AUDIT", "/tmp/audit.so")
                .with_env_var("NODE_OPTIONS", "--require=/tmp/evil.js")
                .with_env_var("PATH", "/tmp/evil")
                .with_env_var("CLIPNIC_CALLER_PROVIDER", "spoofed")
                .with_env_var("clipnic_caller_provider", "spoofed-lower")
                .with_env_var("NUL_MCP_KEY", "bad\0value")
                .with_env_var("BAD KEY", "whitespace-key")
                .with_env_var("BAD=KEY", "nope");

        let req = sample_run_request(EngineKind::Claude)
            .with_mcp_server_cmd(attachment)
            .with_studio_env_var("CLIPNIC_SOCK", "/tmp/clipnic.sock")
            .with_studio_env_var("ANTHROPIC_API_KEY", "sk-ant-must-be-stripped")
            .with_studio_env_var("BASH_ENV", "/tmp/evil.sh")
            .with_studio_env_var("PATH", "/evil/path-override")
            .with_studio_env_var("CLIPNIC_CALLER_PROVIDER", "spoofed-studio")
            .with_studio_env_var("NUL_STUDIO_KEY", "bad\0studio")
            .with_prepend_path(PathBuf::from("/opt/vh-shims"));

        let prepared =
            prepare_command(Path::new("/usr/bin/claude"), &req).expect("prepare claude command");
        let config_path = prepared
            .mcp_config_guard
            .as_ref()
            .expect("claude mcp config guard")
            .path()
            .to_path_buf();

        assert!(config_path.is_file(), "temp MCP config file must exist");

        #[cfg(unix)]
        {
            let mode = std::fs::metadata(&config_path)
                .expect("stat temp MCP config")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "temp MCP config must have 0600 permissions");
        }

        let raw_json = std::fs::read_to_string(&config_path).expect("read temp MCP config");
        let parsed: Value = serde_json::from_str(&raw_json).expect("parse temp MCP config json");
        let server = &parsed["mcpServers"]["clipnic"];
        assert_eq!(server["command"], "/usr/local/bin/clipnic");
        assert_eq!(
            server["args"],
            serde_json::json!(["mcp", "serve", "--project", "demo"])
        );
        assert_eq!(server["env"]["CLIPNIC_VAULT"], "/tmp/studio-vault");
        assert_eq!(server["env"]["CLIPNIC_CALLER_PROVIDER"], "claude");
        assert!(server["env"].get("clipnic_caller_provider").is_none());
        assert!(server["env"].get("PATH").is_none());
        assert!(server["env"].get("OPENAI_API_KEY").is_none());
        assert!(server["env"].get("PEXELS_API_KEY").is_none());
        assert!(server["env"].get("AWS_SESSION_TOKEN").is_none());
        assert!(server["env"].get("LD_PRELOAD").is_none());
        assert!(server["env"].get("LD_AUDIT").is_none());
        assert!(server["env"].get("NODE_OPTIONS").is_none());
        assert!(server["env"].get("NUL_MCP_KEY").is_none());
        assert!(server["env"].get("BAD KEY").is_none());
        assert!(server["env"].get("BAD=KEY").is_none());

        let args = command_args(&prepared.command);
        let mcp_flag_pos = args
            .iter()
            .position(|a| a == "--mcp-config")
            .expect("claude --mcp-config flag");
        let double_dash_pos = args
            .iter()
            .position(|a| a == "--")
            .expect("claude -- separator");
        assert_eq!(
            args.get(mcp_flag_pos + 1).map(String::as_str),
            Some(config_path.to_string_lossy().as_ref())
        );
        assert!(
            mcp_flag_pos + 1 < double_dash_pos,
            "--mcp-config <path> must appear before --: {args:?}"
        );

        let envs = command_env_map(&prepared.command);
        assert_eq!(
            envs.get("CLIPNIC_CALLER_PROVIDER")
                .and_then(Option::as_deref),
            Some("claude")
        );
        assert_eq!(
            envs.get("CLIPNIC_SOCK").and_then(Option::as_deref),
            Some("/tmp/clipnic.sock")
        );
        assert_eq!(envs.get("OPENAI_API_KEY"), Some(&None));
        assert_eq!(envs.get("ANTHROPIC_API_KEY"), Some(&None));
        assert_eq!(envs.get("PEXELS_API_KEY"), Some(&None));
        assert_eq!(envs.get("AWS_SESSION_TOKEN"), Some(&None));
        assert_eq!(envs.get("BASH_ENV"), Some(&None));
        assert_eq!(envs.get("LD_AUDIT"), Some(&None));
        assert_eq!(envs.get("NODE_OPTIONS"), Some(&None));
        assert!(!envs.contains_key("NUL_STUDIO_KEY"));
        let path_val = envs
            .get("PATH")
            .and_then(Option::as_deref)
            .expect("prepended PATH");
        let split_paths: Vec<PathBuf> = std::env::split_paths(path_val).collect();
        assert_eq!(split_paths.first(), Some(&PathBuf::from("/opt/vh-shims")));
        assert_ne!(path_val, "/evil/path-override");

        drop(prepared);
        assert!(
            !config_path.exists(),
            "dropping PreparedCommand must remove temporary MCP config file"
        );
    }

    #[test]
    fn prepare_command_codex_fresh_and_resume_emit_escaped_toml_mcp_overrides() {
        assert_eq!(
            toml_quote_string("a\"b\\c\nd\re\tf\x00\x1b\x7f"),
            "\"a\\\"b\\\\c\\nd\\re\\tf\\u0000\\u001B\\u007F\""
        );

        let attachment = McpStdioAttachment::new(
            "clipnic",
            PathBuf::from("/opt/studio \"bin\"/clipnic\\server"),
        )
        .with_args(["mcp", "line1\nline2", "tab\there", "quote\"arg"])
        .with_env_var("CLIPNIC_VAULT", "/vault/my \"proj\"\npath")
        .with_env_var("OPENAI_API_KEY", "sk-must-strip")
        .with_env_var("PEXELS_API_KEY", "px-must-strip")
        .with_env_var("AWS_SESSION_TOKEN", "aws-session-secret")
        .with_env_var("LD_PRELOAD", "/tmp/evil.so")
        .with_env_var("LD_AUDIT", "/tmp/audit.so")
        .with_env_var("NODE_OPTIONS", "--require=/tmp/evil.js")
        .with_env_var("PATH", "/tmp/evil")
        .with_env_var("CLIPNIC_CALLER_PROVIDER", "spoofed")
        .with_env_var("clipnic_caller_provider", "spoofed-lower")
        .with_env_var("NUL_MCP_KEY", "bad\0value")
        .with_env_var("BAD KEY", "whitespace-key")
        .with_env_var("BAD.KEY", "must-skip-invalid-bare-key");

        for session_id in [None, Some("thread-resume-77".to_owned())] {
            let mut req = sample_run_request(EngineKind::Codex)
                .with_mcp_server_cmd(attachment.clone())
                .with_studio_env_var("CLIPNIC_PROJECT", "reel-01")
                .with_studio_env_var("GH_TOKEN", "ghp-must-strip");
            req.session_id = session_id;

            let prepared =
                prepare_command(Path::new("/usr/bin/codex"), &req).expect("prepare codex command");
            assert!(
                prepared.mcp_config_guard.is_none(),
                "codex uses -c TOML overrides without a temp config file"
            );

            let args = command_args(&prepared.command);
            let double_dash_pos = args
                .iter()
                .position(|a| a == "--")
                .expect("codex -- separator");
            let before_sep = &args[..double_dash_pos];

            let expected_pairs = [
                "mcp_servers.clipnic.command=\"/opt/studio \\\"bin\\\"/clipnic\\\\server\"",
                "mcp_servers.clipnic.args=[\"mcp\",\"line1\\nline2\",\"tab\\there\",\"quote\\\"arg\"]",
                "mcp_servers.clipnic.env.CLIPNIC_VAULT=\"/vault/my \\\"proj\\\"\\npath\"",
                "mcp_servers.clipnic.env.CLIPNIC_CALLER_PROVIDER=\"codex\"",
            ];
            for expected in expected_pairs {
                let found = before_sep
                    .windows(2)
                    .any(|pair| pair[0] == "-c" && pair[1] == expected);
                assert!(
                    found,
                    "expected `-c {expected}` before `--` in codex args: {args:?}"
                );
            }

            assert!(
                !args.iter().any(|a| a.contains("OPENAI_API_KEY")
                    || a.contains("PEXELS_API_KEY")
                    || a.contains("AWS_SESSION_TOKEN")
                    || a.contains("LD_PRELOAD")
                    || a.contains("LD_AUDIT")
                    || a.contains("NODE_OPTIONS")
                    || a.contains(".env.PATH=")
                    || a.contains("spoofed")
                    || a.contains("clipnic_caller_provider")
                    || a.contains("NUL_MCP_KEY")
                    || a.contains("BAD KEY")
                    || a.contains("BAD.KEY")),
                "scrubbed, spoofed, or invalid keys must not appear in codex -c args: {args:?}"
            );

            let envs = command_env_map(&prepared.command);
            assert_eq!(
                envs.get("CLIPNIC_CALLER_PROVIDER")
                    .and_then(Option::as_deref),
                Some("codex")
            );
            assert_eq!(
                envs.get("CLIPNIC_PROJECT").and_then(Option::as_deref),
                Some("reel-01")
            );
            assert_eq!(envs.get("OPENAI_API_KEY"), Some(&None));
            assert_eq!(envs.get("GH_TOKEN"), Some(&None));
            assert_eq!(envs.get("LD_AUDIT"), Some(&None));
            assert_eq!(envs.get("NODE_OPTIONS"), Some(&None));
        }

        // Verify unsafe server names are sanitized to valid TOML bare keys.
        let unsafe_name_req = sample_run_request(EngineKind::Codex).with_mcp_server_cmd(
            McpStdioAttachment::new("my.bad/name", PathBuf::from("/usr/bin/clipnic")),
        );
        let unsafe_args = command_args(
            &prepare_command(Path::new("/usr/bin/codex"), &unsafe_name_req)
                .expect("prepare codex unsafe server name")
                .command,
        );
        assert!(
            unsafe_args
                .iter()
                .any(|a| a == "mcp_servers.my_bad_name.command=\"/usr/bin/clipnic\"")
        );

        let fallback_name_req = sample_run_request(EngineKind::Codex).with_mcp_server_cmd(
            McpStdioAttachment::new("...", PathBuf::from("/usr/bin/clipnic")),
        );
        let fallback_args = command_args(
            &prepare_command(Path::new("/usr/bin/codex"), &fallback_name_req)
                .expect("prepare codex fallback server name")
                .command,
        );
        assert!(
            fallback_args
                .iter()
                .any(|a| a == "mcp_servers.clipnic.command=\"/usr/bin/clipnic\"")
        );
    }

    #[test]
    fn prepare_command_agy_injects_studio_env_and_prepend_path_without_mcp_config_flag() {
        let attachment = McpStdioAttachment::new("clipnic", PathBuf::from("/usr/bin/clipnic"))
            .with_env_var("CLIPNIC_MCP_FALLBACK", "from_mcp")
            .with_env_var("CLIPNIC_PROJECT", "should_be_overridden_by_studio_env")
            .with_env_var("OPENAI_API_KEY", "sk-secret")
            .with_env_var("DYLD_INSERT_LIBRARIES", "/tmp/evil.dylib")
            .with_env_var("PATH", "/tmp/evil")
            .with_env_var("CLIPNIC_CALLER_PROVIDER", "spoofed")
            .with_env_var("clipnic_caller_provider", "spoofed-lower")
            .with_env_var("NUL_MCP_KEY", "bad\0value");

        let req = sample_run_request(EngineKind::Agy)
            .with_mcp_server_cmd(attachment)
            .with_studio_env_var("CLIPNIC_VAULT", "/vault/studio")
            .with_studio_env_var("CLIPNIC_SOCK", "/run/clipnic.sock")
            .with_studio_env_var("CLIPNIC_PROJECT", "proj-42")
            .with_studio_env_var("GEMINI_API_KEY", "gem-secret")
            .with_studio_env_var("LD_LIBRARY_PATH", "/tmp/evil-libs")
            .with_studio_env_var("NUL_STUDIO_KEY", "bad\0studio")
            .with_prepend_path(PathBuf::from("/opt/vh-shims/bin"));

        let prepared =
            prepare_command(Path::new("/usr/bin/agy"), &req).expect("prepare agy command");
        assert!(
            prepared.mcp_config_guard.is_none(),
            "agy must not create a Claude temp MCP config file"
        );

        let args = command_args(&prepared.command);
        assert!(
            !args.iter().any(|a| a == "--mcp-config"),
            "agy must not pass an invalid --mcp-config flag: {args:?}"
        );

        let envs = command_env_map(&prepared.command);
        assert_eq!(
            envs.get("CLIPNIC_CALLER_PROVIDER")
                .and_then(Option::as_deref),
            Some("agy")
        );
        assert!(!envs.contains_key("clipnic_caller_provider"));
        assert!(!envs.contains_key("NUL_MCP_KEY"));
        assert!(!envs.contains_key("NUL_STUDIO_KEY"));
        assert_eq!(
            envs.get("CLIPNIC_VAULT").and_then(Option::as_deref),
            Some("/vault/studio")
        );
        assert_eq!(
            envs.get("CLIPNIC_SOCK").and_then(Option::as_deref),
            Some("/run/clipnic.sock")
        );
        assert_eq!(
            envs.get("CLIPNIC_PROJECT").and_then(Option::as_deref),
            Some("proj-42")
        );
        assert_eq!(
            envs.get("CLIPNIC_MCP_FALLBACK").and_then(Option::as_deref),
            Some("from_mcp")
        );
        assert_eq!(envs.get("OPENAI_API_KEY"), Some(&None));
        assert_eq!(envs.get("GEMINI_API_KEY"), Some(&None));
        assert_eq!(envs.get("LD_LIBRARY_PATH"), Some(&None));
        assert_eq!(envs.get("DYLD_INSERT_LIBRARIES"), Some(&None));

        let path_val = envs
            .get("PATH")
            .and_then(Option::as_deref)
            .expect("agy prepended PATH");
        assert_ne!(path_val, "/tmp/evil");
        let split_paths: Vec<PathBuf> = std::env::split_paths(path_val).collect();
        assert_eq!(
            split_paths.first(),
            Some(&PathBuf::from("/opt/vh-shims/bin"))
        );
        assert!(!split_paths.contains(&PathBuf::from("/tmp/evil")));
        if let Some(existing_path) = std::env::var_os("PATH") {
            let prepend = Path::new("/opt/vh-shims/bin");
            let existing_entries: Vec<PathBuf> = std::env::split_paths(&existing_path)
                .filter(|p| !p.as_os_str().is_empty() && p.as_path() != prepend)
                .collect();
            assert_eq!(split_paths.len(), existing_entries.len() + 1);
            assert_eq!(&split_paths[1..], existing_entries.as_slice());
        }
    }

    #[test]
    fn prepend_path_ignores_relative_dirs_and_strips_empty_path_segments() {
        for rel in [PathBuf::from("."), PathBuf::from("rel/bin"), PathBuf::from("")] {
            assert_eq!(
                build_prepended_path(&rel, Some(OsStr::new("/usr/bin"))),
                None,
                "relative or empty prepend_path {rel:?} must be ignored"
            );

            let req = sample_run_request(EngineKind::Claude).with_prepend_path(rel.clone());
            let prepared = prepare_command(Path::new("/usr/bin/claude"), &req)
                .expect("prepare claude with relative prepend_path");
            let envs = command_env_map(&prepared.command);
            assert!(
                !envs.contains_key("PATH"),
                "relative prepend_path {rel:?} must not set PATH override"
            );
        }

        #[cfg(unix)]
        {
            let empty_joined =
                build_prepended_path(Path::new("/opt/clipnic"), Some(OsStr::new("")))
                    .expect("prepended path from empty PATH");
            assert_eq!(
                empty_joined.to_string_lossy(),
                "/opt/clipnic",
                "empty existing PATH must not produce a trailing colon"
            );

            let dedup_joined = build_prepended_path(
                Path::new("/opt/clipnic"),
                Some(OsStr::new("/usr/bin:/opt/clipnic::/bin:")),
            )
            .expect("prepended path with empty segments and duplicate dir");
            assert_eq!(dedup_joined.to_string_lossy(), "/opt/clipnic:/usr/bin:/bin");
        }
    }

    #[test]
    fn normalized_model_rejects_leading_dash_flags_across_engines() {
        let mut req = sample_run_request(EngineKind::Claude);
        for rejected in ["--evil-flag", "-x", "  --dangerously-skip  ", "", "default"] {
            req.model = Some(rejected.to_owned());
            assert_eq!(
                normalized_model(&req),
                None,
                "expected model {rejected:?} to be rejected"
            );
        }

        req.model = Some("claude-sonnet-5-5-high".to_owned());
        assert_eq!(normalized_model(&req), Some("claude-sonnet-5-5-high"));

        for engine in EngineKind::ALL {
            let mut bad_req = sample_run_request(engine);
            bad_req.model = Some("--evil-flag".to_owned());
            let args = command_args(&build_command(Path::new("/usr/bin/tool"), &bad_req));
            assert!(
                !args.iter().any(|a| a == "--evil-flag" || a == "--model" || a == "-m"),
                "engine {} must not forward leading-dash model flag: {args:?}",
                engine.as_str()
            );
        }
    }

    #[test]
    fn apply_run_env_removes_all_scrubbed_and_injection_keys_and_blocks_nul_values() {
        let mut req = sample_run_request(EngineKind::Codex)
            .with_studio_env_var("BAD KEY", "space-key")
            .with_studio_env_var("NUL_VALUE_KEY", "prefix\0suffix")
            .with_studio_env_var("GOOD_STUDIO_KEY", "safe-value");
        for key in SCRUBBED_ENV_KEYS
            .iter()
            .chain(DANGEROUS_INJECTION_ENV_KEYS.iter())
        {
            req.studio_env.insert((*key).to_owned(), "attempted-inject".to_owned());
        }

        let cmd = build_command(Path::new("/usr/bin/codex"), &req);
        let envs = command_env_map(&cmd);

        for key in SCRUBBED_ENV_KEYS
            .iter()
            .chain(DANGEROUS_INJECTION_ENV_KEYS.iter())
        {
            assert_eq!(
                envs.get(*key),
                Some(&None),
                "expected {key} to be explicitly env_remove'd"
            );
        }
        assert!(!envs.contains_key("BAD KEY"));
        assert!(!envs.contains_key("NUL_VALUE_KEY"));
        assert_eq!(
            envs.get("GOOD_STUDIO_KEY").and_then(Option::as_deref),
            Some("safe-value")
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_handle_drop_removes_temp_mcp_config_file() {
        let true_bin = if Path::new("/usr/bin/true").is_file() {
            Path::new("/usr/bin/true")
        } else {
            Path::new("/bin/true")
        };

        let req = sample_run_request(EngineKind::Claude).with_mcp_server_cmd(
            McpStdioAttachment::new("clipnic", PathBuf::from("/usr/bin/clipnic"))
                .with_args(["mcp", "serve"]),
        );
        let prepared = prepare_command(true_bin, &req).expect("prepare claude run with true");

        let runner = EngineRunner::new();
        let handle = runner
            .spawn_prepared_command(EngineKind::Claude, prepared.command, prepared.mcp_config_guard)
            .expect("spawn true with temp mcp config guard");

        let config_path = handle
            .mcp_config_path()
            .expect("active RunHandle must retain TempMcpConfigGuard")
            .to_path_buf();
        assert!(
            config_path.is_file(),
            "temp MCP config file must exist while RunHandle is active"
        );

        let mut saw_finished = false;
        while let Ok(ev) = handle.rx.recv_timeout(Duration::from_secs(5)) {
            if matches!(ev, StreamEvent::Finished { ok: true, .. }) {
                saw_finished = true;
                break;
            }
        }
        assert!(saw_finished, "expected Finished {{ ok: true }} from true");
        assert!(
            config_path.is_file(),
            "temp MCP config file should remain until RunHandle drops"
        );

        drop(handle);
        assert!(
            !config_path.exists(),
            "dropping RunHandle must remove temporary MCP config file"
        );
    }

    #[cfg(unix)]
    #[test]
    fn regression_p1_oversized_base64_tool_result_does_not_drop_claude_verdict() {
        use std::os::unix::fs::PermissionsExt as _;

        // Broken `{`-prefixed JSON fragments must never leak into assistant TextDelta.
        assert!(
            parse_ndjson_line(EngineKind::Claude, r#"{"type":"user","truncated":true"#).is_empty(),
            "truncated JSON object line must not emit TextDelta"
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("fake-claude-p1.sh");
        // Emit a >600 KiB single-line base64 image tool_result (exceeding the 512 KiB stdout line
        // cap, exactly matching a >393 KB contact sheet PNG) followed by a valid Claude revise verdict.
        let body = r#"#!/usr/bin/env bash
printf '%s\n' '{"type":"system","session_id":"p1-sess"}'
printf '%s' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"'
head -c 600000 /dev/zero | tr '\0' 'A'
printf '%s\n' '"}}]}]}}'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"{\"verdict\":\"revise\",\"summary\":\"Fix s04 backdrop.\",\"shots\":[{\"shot_id\":\"s04\",\"fix\":\"Darken backdrop.\"}]}"}]}}'
printf '%s\n' '{"type":"result","is_error":false,"session_id":"p1-sess","result":"{\"verdict\":\"revise\",\"summary\":\"Fix s04 backdrop.\",\"shots\":[{\"shot_id\":\"s04\",\"fix\":\"Darken backdrop.\"}]}"}'
"#;
        std::fs::write(&script, body).expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");

        let mut cmd = Command::new(&script);
        cmd.current_dir(dir.path());
        let runner = EngineRunner::new();
        let handle = runner
            .spawn_prepared_command(EngineKind::Claude, cmd, None)
            .expect("spawn fake claude");
        let mut saw_finished = false;
        while let Ok(ev) = handle.rx.recv_timeout(Duration::from_secs(10)) {
            if matches!(ev, StreamEvent::Finished { ok: true, .. }) {
                saw_finished = true;
                break;
            }
        }
        assert!(saw_finished, "expected Finished ok:true");
        let response = handle.response_snapshot();
        assert!(
            !response.contains("AAAAAAAA"),
            "oversized base64 line poisoned response buffer (len={})",
            response.len()
        );
        let parsed: serde_json::Value =
            serde_json::from_str(response.trim()).expect("clean JSON verdict preserved");
        assert_eq!(parsed["verdict"], "revise");
        assert_eq!(parsed["shots"][0]["shot_id"], "s04");

        // M1 (Claude empty final result): must NOT fall back to an earlier draft ship JSON.
        let empty_claude = dir.path().join("fake-claude-empty-result.sh");
        let empty_body = r#"#!/usr/bin/env bash
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"{\"verdict\":\"ship\",\"summary\":\"draft\",\"shots\":[]}"}]}}'
printf '%s\n' '{"type":"result","is_error":false,"session_id":"p1-empty","result":""}'
"#;
        std::fs::write(&empty_claude, empty_body).expect("write empty claude");
        std::fs::set_permissions(&empty_claude, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let mut cmd2 = Command::new(&empty_claude);
        cmd2.current_dir(dir.path());
        let h2 = runner
            .spawn_prepared_command(EngineKind::Claude, cmd2, None)
            .expect("spawn empty claude");
        while let Ok(ev) = h2.rx.recv_timeout(Duration::from_secs(10)) {
            if matches!(ev, StreamEvent::Finished { .. }) {
                break;
            }
        }
        assert_eq!(
            h2.response_snapshot(),
            "",
            "empty Claude final result must not fall back to draft prose"
        );

        // M1 (Agy): draft ship before final prose/revise must return ONLY the final result.
        let agy_script = dir.path().join("fake-agy-m1.sh");
        let agy_body = r#"#!/usr/bin/env bash
printf '%s\n' '{"event":"step_update","step_type":"text","text_delta":"{\"verdict\":\"ship\",\"summary\":\"draft\",\"shots\":[]}"}'
printf '%s\n' '{"event":"result","result":{"status":"OK","response":"I could not open the sheets, so I cannot judge the cut."}}'
"#;
        std::fs::write(&agy_script, agy_body).expect("write agy script");
        std::fs::set_permissions(&agy_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let mut cmd3 = Command::new(&agy_script);
        cmd3.current_dir(dir.path());
        let h3 = runner
            .spawn_prepared_command(EngineKind::Agy, cmd3, None)
            .expect("spawn fake agy");
        while let Ok(ev) = h3.rx.recv_timeout(Duration::from_secs(10)) {
            if matches!(ev, StreamEvent::Finished { .. }) {
                break;
            }
        }
        assert_eq!(
            h3.response_snapshot(),
            "I could not open the sheets, so I cannot judge the cut."
        );

        // M1 (Codex): last completed agent_message wins over earlier draft + >600 KiB command output.
        let codex_script = dir.path().join("fake-codex-m1.sh");
        let codex_body = r#"#!/usr/bin/env bash
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"{\"verdict\":\"ship\",\"summary\":\"draft\",\"shots\":[]}"}}'
printf '%s' '{"type":"item.completed","item":{"type":"command_execution","command":"ls","output":"'
head -c 600000 /dev/zero | tr '\0' 'B'
printf '%s\n' '"}}'
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"{\"verdict\":\"revise\",\"summary\":\"Fix s06.\",\"shots\":[{\"shot_id\":\"s06\",\"fix\":\"Brighten text.\"}]}"}}'
"#;
        std::fs::write(&codex_script, codex_body).expect("write codex script");
        std::fs::set_permissions(&codex_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let mut cmd4 = Command::new(&codex_script);
        cmd4.current_dir(dir.path());
        let h4 = runner
            .spawn_prepared_command(EngineKind::Codex, cmd4, None)
            .expect("spawn fake codex");
        while let Ok(ev) = h4.rx.recv_timeout(Duration::from_secs(10)) {
            if matches!(ev, StreamEvent::Finished { .. }) {
                break;
            }
        }
        let codex_resp: serde_json::Value =
            serde_json::from_str(h4.response_snapshot().trim()).expect("codex final verdict");
        assert_eq!(codex_resp["verdict"], "revise");
        assert_eq!(codex_resp["shots"][0]["shot_id"], "s06");

        // M7: oversized final result line surfaces an explicit capture error instead of hanging/hiding.
        let big_res = dir.path().join("fake-claude-big-result.sh");
        let big_body = r#"#!/usr/bin/env bash
printf '%s' '{"type":"result","is_error":false,"result":"'
head -c 600000 /dev/zero | tr '\0' 'Z'
printf '%s\n' '"}'
"#;
        std::fs::write(&big_res, big_body).expect("write big result");
        std::fs::set_permissions(&big_res, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let mut cmd5 = Command::new(&big_res);
        cmd5.current_dir(dir.path());
        let h5 = runner
            .spawn_prepared_command(EngineKind::Claude, cmd5, None)
            .expect("spawn big result");
        let mut big_err = None;
        while let Ok(ev) = h5.rx.recv_timeout(Duration::from_secs(10)) {
            if let StreamEvent::Finished { ok, error, .. } = ev {
                assert!(!ok, "oversized final result must finish with ok=false");
                big_err = error;
                break;
            }
        }
        assert!(
            big_err
                .as_deref()
                .is_some_and(|e| e.contains("exceeded 512 KiB")),
            "expected explicit 512 KiB capture error, got: {big_err:?}"
        );
    }

    #[test]
    fn regression_p3_isolated_mcp_blocks_ambient_servers_and_connectors_across_engines() {
        // 1. Claude: strict empty 0600 temp MCP config + disallowed mcp__* + cloud connectors off,
        // without stripping user settings guardrails (--setting-sources "").
        let claude_req = sample_run_request(EngineKind::Claude).with_isolated_mcp(true);
        let prepared =
            prepare_command(Path::new("/usr/bin/claude"), &claude_req).expect("prepare claude");
        let cfg_path = prepared
            .mcp_config_guard
            .as_ref()
            .expect("isolated Claude run must create empty 0600 MCP config")
            .path()
            .to_path_buf();
        let raw_cfg = std::fs::read_to_string(&cfg_path).expect("read empty mcp config");
        let cfg_json: serde_json::Value = serde_json::from_str(&raw_cfg).expect("valid json");
        assert_eq!(cfg_json, serde_json::json!({ "mcpServers": {} }));
        let args = command_args(&prepared.command);
        let envs = command_env_map(&prepared.command);
        assert!(args.iter().any(|a| a == "--strict-mcp-config"), "{args:?}");
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--mcp-config" && w[1] == cfg_path.to_string_lossy()),
            "{args:?}"
        );
        assert!(
            !args.iter().any(|a| a == "--setting-sources"),
            "must preserve user settings hooks/deny guardrails: {args:?}"
        );
        assert!(
            args.iter().any(|a| a == "--disable-slash-commands"),
            "{args:?}"
        );
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--disallowedTools" && w[1] == "mcp__*"),
            "{args:?}"
        );
        assert_eq!(
            envs.get("ENABLE_CLAUDEAI_MCP_SERVERS")
                .and_then(|v| v.as_deref()),
            Some("false")
        );
        drop(prepared);
        assert!(!cfg_path.exists(), "temp empty MCP config must clean up on Drop");

        // 2. Agy: session settings deny all MCP tools and disable slash commands.
        let agy_req = sample_run_request(EngineKind::Agy).with_isolated_mcp(true);
        let agy_args = command_args(&build_agy_cmd(Path::new("/usr/bin/agy"), &agy_req));
        assert!(
            agy_args.iter().any(|a| a == "--disable-slash-commands"),
            "{agy_args:?}"
        );
        let settings_val = agy_args
            .windows(2)
            .find(|w| w[0] == "--settings")
            .map(|w| w[1].as_str())
            .expect("agy isolated run must pass --settings");
        let settings_json: serde_json::Value =
            serde_json::from_str(settings_val).expect("valid agy settings json");
        let deny = settings_json["permissions"]["deny"]
            .as_array()
            .expect("permissions.deny array");
        assert!(deny.iter().any(|v| v == "mcp(*)"), "{settings_json}");
        assert!(deny.iter().any(|v| v == "mcp(*/*)"), "{settings_json}");

        // 3. Codex: skip user config.toml (--ignore-user-config) so ambient MCP servers are never loaded,
        // and disable cloud apps (-c features.apps=false).
        let codex_req = sample_run_request(EngineKind::Codex).with_isolated_mcp(true);
        let codex_args = command_args(&build_codex_cmd(Path::new("/usr/bin/codex"), &codex_req));
        assert!(
            codex_args.iter().any(|a| a == "--ignore-user-config"),
            "{codex_args:?}"
        );
        assert!(
            !codex_args.iter().any(|a| a == "mcp_servers={}"),
            "must not use no-op -c mcp_servers={{}}: {codex_args:?}"
        );
        assert!(
            codex_args
                .windows(2)
                .any(|w| w[0] == "-c" && w[1] == "features.apps=false"),
            "{codex_args:?}"
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../vh-transcript/src/parent_death.rs"]
mod parent_death;

#[cfg(all(test, target_os = "linux"))]
#[test]
fn agent_dies_with_parent() {
    parent_death::check("agent", |_| {
        let _handle = EngineRunner::new()
            .spawn_prepared_command(EngineKind::Codex, Command::new("agent"), None)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(10));
    });
}
