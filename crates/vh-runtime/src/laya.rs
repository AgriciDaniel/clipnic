//! Local calibrated decision engine (`Laya`) with compile-time
//! zero-standing-authority enforcement and a pure-Rust deterministic fallback.
//!
//! `LayaDecisionEngine` enforces `DecisionAuthority::LocalReversibleOnly` at
//! compile time and refuses all human-only actions (`HumanAccepted`, `Publish`,
//! `Spend`, `GitCommitPush`, `IrreversibleDelete`). Optional offline Python
//! execution runs strictly on CPU (`CUDA_VISIBLE_DEVICES=""`) with
//! `HF_HUB_OFFLINE="1"` and `TRANSFORMERS_OFFLINE="1"` so it never downloads
//! weights or allocates GPU VRAM while Maxine NIM containers run.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;

/// Default bounded timeout in seconds for optional offline `Laya` subprocesses.
pub const DEFAULT_LAYA_TIMEOUT_SECS: u64 = 15;

/// Maximum captured bytes per subprocess pipe (256 KiB).
pub const MAX_SUBPROCESS_OUTPUT_BYTES: usize = 256 * 1024;

/// Maximum serialized JSON payload bytes written to subprocess `stdin` (1 MiB).
pub const MAX_SUBPROCESS_STDIN_BYTES: usize = 1024 * 1024;

const DEFAULT_DEVICE: &str = "cpu";
const MAX_CACHE_SCAN_DEPTH: usize = 4;
const MAX_CACHE_SCAN_ENTRIES: usize = 256;
const PIPE_READ_CHUNK_BYTES: usize = 8 * 1024;
const MAX_SUBPROCESS_DRAIN_BYTES: usize = 16 * 1024 * 1024;
const MIN_VALID_SUBPROCESS_PROBABILITY: f32 = -0.01;
const MAX_VALID_SUBPROCESS_PROBABILITY: f32 = 1.01;
const MAX_CHOICE_TEXT_BIGRAM_TOKENS: usize = 512;
const MAX_CHOICE_OPTION_BIGRAM_TOKENS: usize = 64;

const LAYA_OFFLINE_RUNNER_PY: &str = r#"import json, sys
payload = json.loads(sys.stdin.read())
mode = payload.get("mode")
device = payload.get("device", "cpu")
import laya
agent = laya.load(device=device, local_files_only=True)
if mode == "choice":
    choices = payload.get("choices") or []
    text = payload.get("text", "")
    res = laya.decide(agent, text, schema={"type": "object", "properties": {"pick": {"type": "string", "enum": choices}}, "required": ["pick"]}, return_details=True)
    label = str(res.values.get("pick", ""))
    prob = float(res.answer_confidence.get("pick") or 0.0)
    print(json.dumps({"label": label, "probability": prob}))
elif mode == "yes_no":
    text = payload.get("text", "")
    question = payload.get("question", "")
    res = laya.decide(agent, f"{question}\n{text}", schema={"type": "object", "properties": {"answer": {"type": "boolean"}}, "required": ["answer"]}, return_details=True)
    ans = bool(res.values.get("answer", False))
    probs = res.probabilities.get("answer") or {}
    p_yes = float(probs.get(True, probs.get("true", 1.0 if ans else 0.0)))
    print(json.dumps({"label": "yes" if ans else "no", "probability": p_yes}))
elif mode == "batch_scores":
    items = payload.get("items") or []
    question = payload.get("question", "")
    out = []
    for item in items:
        res = laya.decide(agent, f"{question}\n{item}", schema={"type": "object", "properties": {"answer": {"type": "boolean"}}, "required": ["answer"]}, return_details=True)
        ans = bool(res.values.get("answer", False))
        probs = res.probabilities.get("answer") or {}
        p_yes = float(probs.get(True, probs.get("true", 1.0 if ans else 0.0)))
        out.append({"label": "yes" if p_yes >= 0.5 else "no", "probability": p_yes})
    print(json.dumps({"items": out}))
else:
    sys.exit(2)
"#;

const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "being", "by", "can", "could", "did", "do",
    "does", "for", "from", "had", "has", "have", "how", "i", "if", "in", "into", "is", "it", "its",
    "me", "my", "of", "on", "or", "our", "should", "that", "the", "their", "them", "there",
    "these", "they", "this", "those", "to", "us", "was", "we", "were", "what", "when", "where",
    "which", "who", "will", "with", "would", "you", "your",
];

const NEGATION_CUES: &[&str] = &[
    "absent",
    "arent",
    "avoid",
    "bad",
    "broken",
    "cannot",
    "cant",
    "corrupt",
    "corrupted",
    "denied",
    "deny",
    "desynced",
    "didnt",
    "disabled",
    "doesnt",
    "dont",
    "error",
    "fail",
    "failed",
    "failing",
    "fails",
    "failure",
    "false",
    "hasnt",
    "havent",
    "invalid",
    "isnt",
    "lack",
    "lacking",
    "lacks",
    "missing",
    "neither",
    "never",
    "no",
    "none",
    "nor",
    "not",
    "poor",
    "refuse",
    "refused",
    "refuses",
    "refusing",
    "reject",
    "rejected",
    "unable",
    "unusable",
    "wasnt",
    "werent",
    "without",
    "wont",
];

const PREDICATE_FAILURE_CUES: &[&str] = &[
    "absent",
    "blurry",
    "broken",
    "clipped",
    "corrupt",
    "corrupted",
    "denied",
    "desynced",
    "disabled",
    "error",
    "fail",
    "failed",
    "failing",
    "fails",
    "invalid",
    "missing",
    "muffled",
    "noisy",
    "refused",
    "rejected",
    "unusable",
];

const AFFIRMATIVE_CUES: &[&str] = &[
    "accurate",
    "approved",
    "audible",
    "available",
    "cached",
    "clean",
    "cleanly",
    "clear",
    "clearly",
    "complete",
    "completed",
    "confirmed",
    "crisp",
    "enabled",
    "good",
    "great",
    "installed",
    "keep",
    "kept",
    "matched",
    "matches",
    "ok",
    "okay",
    "pass",
    "passed",
    "passing",
    "present",
    "ready",
    "sharp",
    "strong",
    "succeeded",
    "success",
    "successful",
    "sync",
    "synced",
    "true",
    "valid",
    "verified",
    "working",
    "works",
    "yes",
];

/// Compile-time authority boundary for autonomous `Laya` decisions.
///
/// Only `LocalReversibleOnly` exists as a valid authority variant so autonomous
/// decision engines cannot be constructed with publish, spend, or destructive
/// standing authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionAuthority {
    LocalReversibleOnly,
}

/// Action proposed for autonomous scoring or gating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProposedAction {
    // Allowed local reversible actions.
    RouteCapability,
    RankCandidates,
    SuggestRoughCut,
    ScoreQuality,
    ClassifyPrompt,
    // Hard-refused human-only actions (Zero Standing Authority).
    HumanAccepted,
    Publish,
    Spend,
    GitCommitPush,
    IrreversibleDelete,
}

/// Policy rejection error returned when a human-only action is proposed to
/// an autonomous decision engine.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LayaPolicyError {
    #[error(
        "decision authority {authority:?} refuses human-only action {action:?}: requires explicit human approval"
    )]
    AuthorityRefused {
        authority: DecisionAuthority,
        action: ProposedAction,
    },
}

/// Verifies that `authority` is allowed to autonomously evaluate `action`.
///
/// Only `DecisionAuthority::LocalReversibleOnly` paired with one of the five
/// local reversible actions (`RouteCapability`, `RankCandidates`,
/// `SuggestRoughCut`, `ScoreQuality`, `ClassifyPrompt`) is permitted. All five
/// human-only actions (`HumanAccepted`, `Publish`, `Spend`, `GitCommitPush`,
/// `IrreversibleDelete`) are unconditionally refused.
pub const fn verify_authority_allowed(
    authority: DecisionAuthority,
    action: ProposedAction,
) -> Result<(), LayaPolicyError> {
    match (authority, action) {
        (
            DecisionAuthority::LocalReversibleOnly,
            ProposedAction::RouteCapability
            | ProposedAction::RankCandidates
            | ProposedAction::SuggestRoughCut
            | ProposedAction::ScoreQuality
            | ProposedAction::ClassifyPrompt,
        ) => Ok(()),
        (
            DecisionAuthority::LocalReversibleOnly,
            ProposedAction::HumanAccepted
            | ProposedAction::Publish
            | ProposedAction::Spend
            | ProposedAction::GitCommitPush
            | ProposedAction::IrreversibleDelete,
        ) => Err(LayaPolicyError::AuthorityRefused { authority, action }),
    }
}

/// Backend that produced a `CalibratedDecision`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionBackendUsed {
    LayaCpu,
    RustHeuristicFallback,
}

/// Calibrated decision output with probability strictly finite in `[0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibratedDecision {
    pub label: String,
    pub probability: f32,
    pub engine_used: DecisionBackendUsed,
}

/// Offline diagnostic snapshot for `LayaDecisionEngine`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayaDoctorReport {
    pub venv_dir: PathBuf,
    pub venv_python: PathBuf,
    pub venv_present: bool,
    pub weights_cached: bool,
    pub device: String,
    pub laya_ready: bool,
    pub fallback_ready: bool,
    pub notes: Vec<String>,
}

/// Local calibrated decision engine with strict CPU-only offline subprocess
/// sandboxing and an always-ready deterministic Rust heuristic fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayaDecisionEngine {
    pub venv_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub device: String,
    pub timeout_secs: u64,
    pub authority: DecisionAuthority,
}

impl Default for LayaDecisionEngine {
    fn default() -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        Self {
            venv_dir: vh_core::compat::data_subpath(&home, "venvs/laya"),
            cache_dir: vh_core::compat::data_subpath(&home, "cache/laya"),
            device: DEFAULT_DEVICE.to_owned(),
            timeout_secs: DEFAULT_LAYA_TIMEOUT_SECS,
            authority: DecisionAuthority::LocalReversibleOnly,
        }
    }
}

impl LayaDecisionEngine {
    /// Creates an engine configured with explicit `venv_dir` and `cache_dir`
    /// paths, defaulting to `"cpu"` and `DecisionAuthority::LocalReversibleOnly`.
    pub fn with_paths(venv_dir: PathBuf, cache_dir: PathBuf) -> Self {
        Self {
            venv_dir,
            cache_dir,
            device: DEFAULT_DEVICE.to_owned(),
            timeout_secs: DEFAULT_LAYA_TIMEOUT_SECS,
            authority: DecisionAuthority::LocalReversibleOnly,
        }
    }

    /// Creates an engine pinned to the pure-Rust deterministic fallback with
    /// empty subprocess paths and zero filesystem or network side effects.
    pub fn offline_fallback_only() -> Self {
        Self {
            venv_dir: PathBuf::new(),
            cache_dir: PathBuf::new(),
            device: DEFAULT_DEVICE.to_owned(),
            timeout_secs: DEFAULT_LAYA_TIMEOUT_SECS,
            authority: DecisionAuthority::LocalReversibleOnly,
        }
    }

    /// Returns the expected Python interpreter path `<venv_dir>/bin/python3`.
    pub fn venv_python_path(&self) -> PathBuf {
        if self.venv_dir.as_os_str().is_empty() {
            return PathBuf::new();
        }
        self.venv_dir.join("bin").join("python3")
    }

    /// Runs a pure read-only offline readiness check without touching the
    /// network or downloading model weights.
    pub fn doctor(&self) -> LayaDoctorReport {
        let venv_python = self.venv_python_path();
        let venv_bin = self.venv_dir.join("bin");
        let venv_present = self.has_valid_venv_python();
        let weights_cached = has_offline_cached_weights(&self.cache_dir);
        let device = self.effective_device().to_owned();
        let laya_ready = venv_present && weights_cached;

        let mut notes = Vec::new();
        if venv_python.as_os_str().is_empty() {
            notes.push("Configured in offline Rust fallback-only mode.".to_owned());
        } else if venv_present {
            notes.push(format!(
                "Verified executable Python at {}.",
                venv_python.display()
            ));
        } else if is_symlink_path(&self.venv_dir) || is_symlink_path(&venv_bin) {
            notes.push(format!(
                "Skipped {} because strict policy requires non-symlink venv directories.",
                venv_python.display()
            ));
        } else {
            notes.push(format!(
                "Venv Python missing or not executable at {}; using Rust heuristic fallback.",
                venv_python.display()
            ));
        }

        if weights_cached {
            notes.push(format!(
                "Offline cached weights detected in {}.",
                self.cache_dir.display()
            ));
        } else {
            notes.push(
                "No offline cached Laya weights found; HF_HUB_OFFLINE=1 prevents auto-downloads."
                    .to_owned(),
            );
        }

        if device.eq_ignore_ascii_case(DEFAULT_DEVICE) {
            notes.push(
                "CPU-only mode active (CUDA_VISIBLE_DEVICES=\"\"); zero idle VRAM conflict with GPU Maxine NIMs."
                    .to_owned(),
            );
        } else {
            notes.push(format!("Configured device: {device}."));
        }

        notes.push("Pure-Rust deterministic calibrated heuristic fallback is ready.".to_owned());

        LayaDoctorReport {
            venv_dir: self.venv_dir.clone(),
            venv_python,
            venv_present,
            weights_cached,
            device,
            laya_ready,
            fallback_ready: true,
            notes,
        }
    }

    /// Builds a sanitized offline Python subprocess `Command` with a cleared
    /// environment, private temporary `HOME` and working directory,
    /// `PYTHONSAFEPATH="1"`, strict offline Hugging Face flags, and
    /// `CUDA_VISIBLE_DEVICES=""` when running on CPU.
    pub fn build_sanitized_command(&self, temp_home: &Path) -> Command {
        let mut cmd = Command::new(self.venv_python_path());
        cmd.current_dir(temp_home)
            .env_clear()
            .env("HOME", temp_home)
            .env("HF_HOME", &self.cache_dir)
            .env("HUGGINGFACE_HUB_CACHE", &self.cache_dir)
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("PYTHONSAFEPATH", "1")
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("OMP_NUM_THREADS", "3")
            .env("USE_TF", "0")
            .env("PATH", "/usr/bin:/bin")
            .args(["-s", "-B", "-c", LAYA_OFFLINE_RUNNER_PY])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if self.effective_device().eq_ignore_ascii_case(DEFAULT_DEVICE) {
            cmd.env("CUDA_VISIBLE_DEVICES", "");
        }

        #[cfg(unix)]
        {
            cmd.process_group(0);
        }

        cmd
    }

    /// Selects the highest-probability choice from `choices` for `text`.
    ///
    /// Uses the offline CPU `Laya` subprocess only when a venv
    /// Python executable and locally cached weights are present; otherwise
    /// falls back cleanly to the deterministic pure-Rust heuristic.
    pub fn decide_choice(&self, text: &str, choices: &[&str]) -> CalibratedDecision {
        if choices.is_empty() {
            return CalibratedDecision {
                label: String::new(),
                probability: 0.0,
                engine_used: DecisionBackendUsed::RustHeuristicFallback,
            };
        }

        if let Some(decision) = self.try_laya_choice(text, choices) {
            return decision;
        }

        decide_choice_heuristic(text, choices)
    }

    /// Authority-checked wrapper around `decide_choice`.
    ///
    /// Calls `verify_authority_allowed(self.authority, action)?` before
    /// computing any decision.
    pub fn decide_choice_for_action(
        &self,
        action: ProposedAction,
        text: &str,
        choices: &[&str],
    ) -> Result<CalibratedDecision, LayaPolicyError> {
        verify_authority_allowed(self.authority, action)?;
        Ok(self.decide_choice(text, choices))
    }

    /// Returns a calibrated `"yes"` or `"no"` decision for `question` given
    /// `text`, with `probability` in `[0.5, 1.0]` representing confidence in
    /// the returned label.
    pub fn decide_yes_no(&self, text: &str, question: &str) -> CalibratedDecision {
        if let Some(decision) = self.try_laya_yes_no(text, question) {
            return decision;
        }

        decide_yes_no_heuristic(text, question)
    }

    /// Authority-checked wrapper around `decide_yes_no`.
    pub fn decide_yes_no_for_action(
        &self,
        action: ProposedAction,
        text: &str,
        question: &str,
    ) -> Result<CalibratedDecision, LayaPolicyError> {
        verify_authority_allowed(self.authority, action)?;
        Ok(self.decide_yes_no(text, question))
    }

    /// Scores each item against `question` in input order.
    ///
    /// Each returned `CalibratedDecision` holds the calibrated `"yes"`
    /// probability strictly in `[0.0, 1.0]` (so matching items rank strictly
    /// higher than unrelated or negated items) along with its `"yes"` / `"no"`
    /// label.
    pub fn decide_batch_scores(&self, items: &[&str], question: &str) -> Vec<CalibratedDecision> {
        if items.is_empty() {
            return Vec::new();
        }

        if let Some(decisions) = self.try_laya_batch_scores(items, question) {
            return decisions;
        }

        decide_batch_scores_heuristic(items, question)
    }

    /// Authority-checked wrapper around `decide_batch_scores`.
    pub fn decide_batch_scores_for_action(
        &self,
        action: ProposedAction,
        items: &[&str],
        question: &str,
    ) -> Result<Vec<CalibratedDecision>, LayaPolicyError> {
        verify_authority_allowed(self.authority, action)?;
        Ok(self.decide_batch_scores(items, question))
    }

    fn effective_device(&self) -> &str {
        let trimmed = self.device.trim();
        if trimmed.is_empty() {
            DEFAULT_DEVICE
        } else {
            trimmed
        }
    }

    fn has_valid_venv_python(&self) -> bool {
        if !is_non_symlink_dir(&self.venv_dir) {
            return false;
        }
        let bin_dir = self.venv_dir.join("bin");
        if !is_non_symlink_dir(&bin_dir) {
            return false;
        }
        is_executable_file(&bin_dir.join("python3"))
    }

    fn can_invoke_laya_subprocess(&self) -> bool {
        self.has_valid_venv_python() && has_offline_cached_weights(&self.cache_dir)
    }

    fn try_laya_choice(&self, text: &str, choices: &[&str]) -> Option<CalibratedDecision> {
        if !self.can_invoke_laya_subprocess() {
            return None;
        }
        let payload = serde_json::json!({
            "mode": "choice",
            "device": self.effective_device(),
            "text": text,
            "choices": choices,
        });
        let raw = self.run_offline_subprocess(&payload)?;
        parse_laya_choice_response(&raw, choices)
    }

    fn try_laya_yes_no(&self, text: &str, question: &str) -> Option<CalibratedDecision> {
        if !self.can_invoke_laya_subprocess() {
            return None;
        }
        let payload = serde_json::json!({
            "mode": "yes_no",
            "device": self.effective_device(),
            "text": text,
            "question": question,
        });
        let raw = self.run_offline_subprocess(&payload)?;
        parse_laya_yes_no_response(&raw)
    }

    fn try_laya_batch_scores(
        &self,
        items: &[&str],
        question: &str,
    ) -> Option<Vec<CalibratedDecision>> {
        if !self.can_invoke_laya_subprocess() {
            return None;
        }
        let payload = serde_json::json!({
            "mode": "batch_scores",
            "device": self.effective_device(),
            "items": items,
            "question": question,
        });
        let raw = self.run_offline_subprocess(&payload)?;
        parse_laya_batch_scores_response(&raw, items.len())
    }

    fn run_offline_subprocess(&self, payload: &serde_json::Value) -> Option<Vec<u8>> {
        let stdin_bytes = serde_json::to_vec(payload).ok()?;
        if stdin_bytes.len() > MAX_SUBPROCESS_STDIN_BYTES {
            tracing::debug!(
                stdin_bytes = stdin_bytes.len(),
                max_bytes = MAX_SUBPROCESS_STDIN_BYTES,
                "offline laya subprocess stdin payload exceeded cap; falling back"
            );
            return None;
        }
        let temp_home = PrivateTempHome::create().ok()?;
        let mut cmd = self.build_sanitized_command(temp_home.path());
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                tracing::debug!(error = %err, "offline laya subprocess spawn failed; falling back");
                return None;
            }
        };

        let child_pid = child.id();
        let stdout_handle = child.stdout.take().map(|mut pipe| {
            thread::spawn(move || read_bounded_pipe(&mut pipe, MAX_SUBPROCESS_OUTPUT_BYTES))
        });
        let stderr_handle = child.stderr.take().map(|mut pipe| {
            thread::spawn(move || read_bounded_pipe(&mut pipe, MAX_SUBPROCESS_OUTPUT_BYTES))
        });
        let stdin_handle = child.stdin.take().map(|mut pipe| {
            thread::spawn(move || {
                let write_ok = pipe.write_all(&stdin_bytes).is_ok();
                drop(pipe);
                write_ok
            })
        });

        let timeout = Duration::from_secs(self.timeout_secs.max(1));
        let deadline = Instant::now() + timeout;
        let exit_status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        tracing::debug!(
                            timeout_secs = self.timeout_secs.max(1),
                            "offline laya subprocess timed out; killing process group"
                        );
                        kill_process_group(child_pid);
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    thread::sleep(Duration::from_millis(15));
                }
                Err(_) => {
                    kill_process_group(child_pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };

        let stdin_ok = stdin_handle.is_none_or(|h| h.join().unwrap_or(false));
        let stdout_result = stdout_handle.and_then(|h| h.join().ok());
        if let Some(handle) = stderr_handle {
            let _ = handle.join();
        }

        if !stdin_ok || !exit_status.is_some_and(|st| st.success()) {
            return None;
        }

        let (stdout_bytes, truncated) = stdout_result?;
        if truncated || stdout_bytes.is_empty() {
            return None;
        }
        Some(stdout_bytes)
    }
}

#[derive(Debug, Deserialize)]
struct SingleDecisionPayload {
    label: String,
    probability: f32,
}

#[derive(Debug, Deserialize)]
struct BatchDecisionPayload {
    items: Vec<SingleDecisionPayload>,
}

fn validate_subprocess_probability(raw: f32) -> Option<f32> {
    if !raw.is_finite()
        || !(MIN_VALID_SUBPROCESS_PROBABILITY..=MAX_VALID_SUBPROCESS_PROBABILITY).contains(&raw)
    {
        return None;
    }
    Some(raw.clamp(0.0, 1.0))
}

fn parse_laya_choice_response(raw: &[u8], choices: &[&str]) -> Option<CalibratedDecision> {
    let parsed: SingleDecisionPayload = serde_json::from_slice(raw).ok()?;
    if !choices.contains(&parsed.label.as_str()) {
        return None;
    }
    let probability = validate_subprocess_probability(parsed.probability)?;
    Some(CalibratedDecision {
        label: parsed.label,
        probability,
        engine_used: DecisionBackendUsed::LayaCpu,
    })
}

fn parse_laya_yes_no_response(raw: &[u8]) -> Option<CalibratedDecision> {
    let parsed: SingleDecisionPayload = serde_json::from_slice(raw).ok()?;
    if !matches!(parsed.label.as_str(), "yes" | "no") {
        return None;
    }
    let p_yes = validate_subprocess_probability(parsed.probability)?;
    let (label, prob) = if p_yes >= 0.5 {
        ("yes".to_owned(), p_yes)
    } else {
        ("no".to_owned(), clamp_probability(1.0 - p_yes))
    };
    Some(CalibratedDecision {
        label,
        probability: prob,
        engine_used: DecisionBackendUsed::LayaCpu,
    })
}

fn parse_laya_batch_scores_response(
    raw: &[u8],
    expected_len: usize,
) -> Option<Vec<CalibratedDecision>> {
    let parsed: BatchDecisionPayload = serde_json::from_slice(raw).ok()?;
    if parsed.items.len() != expected_len {
        return None;
    }

    let mut results = Vec::with_capacity(expected_len);
    for entry in parsed.items {
        if !matches!(entry.label.as_str(), "yes" | "no") {
            return None;
        }
        let p_yes = validate_subprocess_probability(entry.probability)?;
        results.push(CalibratedDecision {
            label: if p_yes >= 0.5 {
                "yes".to_owned()
            } else {
                "no".to_owned()
            },
            probability: p_yes,
            engine_used: DecisionBackendUsed::LayaCpu,
        });
    }
    Some(results)
}

struct PrivateTempHome {
    path: PathBuf,
}

impl PrivateTempHome {
    fn create() -> std::io::Result<Self> {
        let path = std::env::temp_dir().join(format!("vh-laya-home-{}", ulid::Ulid::new()));
        #[cfg(unix)]
        {
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            builder.create(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
        }
        #[cfg(not(unix))]
        {
            fs::create_dir(&path)?;
        }
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PrivateTempHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn is_non_symlink_dir(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return false;
    }
    fs::symlink_metadata(path)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.file_type().is_dir())
}

fn is_symlink_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

fn is_executable_file(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return false;
    }
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn has_offline_cached_weights(cache_dir: &Path) -> bool {
    if cache_dir.as_os_str().is_empty() {
        return false;
    }
    let Ok(root_meta) = fs::symlink_metadata(cache_dir) else {
        return false;
    };
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return false;
    }

    let mut stack = vec![(cache_dir.to_path_buf(), 0usize)];
    let mut visited = 0usize;

    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry_res in entries {
            if visited >= MAX_CACHE_SCAN_ENTRIES {
                return false;
            }
            visited += 1;

            let Ok(entry) = entry_res else {
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.file_type().is_file() && meta.len() > 0 && is_weight_artifact(&path) {
                return true;
            }
            if meta.file_type().is_dir() && depth < MAX_CACHE_SCAN_DEPTH {
                stack.push((path, depth + 1));
            }
        }
    }

    false
}

fn is_weight_artifact(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase);
    if matches!(ext.as_deref(), Some("safetensors" | "onnx")) {
        return true;
    }
    let file_name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase);
    matches!(
        file_name.as_deref(),
        Some("pytorch_model.bin" | "model.bin" | "weights.pt" | "weights.pth")
    )
}

fn read_bounded_pipe<R: Read>(reader: &mut R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut buf = [0u8; PIPE_READ_CHUNK_BYTES];
    let mut total_read = 0usize;
    let mut truncated = false;
    let drain_cap = MAX_SUBPROCESS_DRAIN_BYTES.max(max_bytes.saturating_add(1));

    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() < max_bytes {
                    let remaining = max_bytes - out.len();
                    let to_copy = n.min(remaining);
                    out.extend_from_slice(&buf[..to_copy]);
                    if n > remaining {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
                total_read = total_read.saturating_add(n);
                if total_read >= drain_cap {
                    truncated = true;
                    break;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }

    (out, truncated)
}

#[cfg(unix)]
fn kill_process_group(group_id: u32) {
    let Ok(leader) = libc::pid_t::try_from(group_id) else {
        return;
    };
    if leader <= 0 {
        return;
    }
    // SAFETY: `leader` is the process group leader created via `CommandExt::process_group(0)`.
    // Sending `SIGKILL` to `-leader` terminates only that isolated child process group.
    let _ = unsafe { libc::kill(-leader, libc::SIGKILL) };
}

#[cfg(not(unix))]
fn kill_process_group(_group_id: u32) {}

fn clamp_probability(raw: f32) -> f32 {
    if raw.is_finite() {
        raw.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn sigmoid(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.5;
    }
    let clamped = x.clamp(-20.0, 20.0);
    clamp_probability(1.0 / (1.0 + (-clamped).exp()))
}

fn softmax(scores: &[f32], temperature: f32) -> Vec<f32> {
    if scores.is_empty() {
        return Vec::new();
    }
    let temp = if temperature.is_finite() && temperature > 0.0 {
        temperature
    } else {
        1.0
    };
    let finite_scores: Vec<f32> = scores
        .iter()
        .map(|&s| if s.is_finite() { s } else { 0.0 })
        .collect();
    let max_score = finite_scores
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let exps: Vec<f32> = finite_scores
        .iter()
        .map(|&s| ((s - max_score) / temp).exp())
        .collect();
    let sum: f32 = exps.iter().copied().sum();
    if !sum.is_finite() || sum <= 0.0 {
        let uniform = clamp_probability(1.0 / (scores.len() as f32));
        return vec![uniform; scores.len()];
    }
    exps.into_iter()
        .map(|val| clamp_probability(val / sum))
        .collect()
}

fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        if ch == '\'' || ch == '\u{2019}' {
            continue;
        }
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn tokenize(input: &str) -> Vec<String> {
    normalize_text(input)
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect()
}

fn is_stop_word(token: &str) -> bool {
    STOP_WORDS.binary_search(&token).is_ok()
}

fn is_negation_cue(token: &str) -> bool {
    NEGATION_CUES.binary_search(&token).is_ok()
}

fn is_predicate_failure_cue(token: &str) -> bool {
    PREDICATE_FAILURE_CUES.binary_search(&token).is_ok()
}

fn is_affirmative_cue(token: &str) -> bool {
    AFFIRMATIVE_CUES.binary_search(&token).is_ok()
}

fn stem_token(token: &str) -> String {
    if token.len() <= 3 {
        return token.to_owned();
    }
    if let Some(base) = token.strip_suffix("ies")
        && base.len() >= 2
    {
        return format!("{base}y");
    }
    for suffix in ["ation", "ment", "ness", "ing", "ion", "ed", "es", "ly", "er"] {
        if let Some(base) = token.strip_suffix(suffix)
            && base.len() >= 3
        {
            return base.to_owned();
        }
    }
    if let Some(base) = token.strip_suffix('s')
        && base.len() >= 3
        && !token.ends_with("ss")
        && !token.ends_with("us")
        && !token.ends_with("is")
    {
        return base.to_owned();
    }
    token.to_owned()
}

fn content_tokens(tokens: &[String]) -> Vec<String> {
    let filtered: Vec<String> = tokens
        .iter()
        .filter(|tok| tok.len() >= 2 && !is_stop_word(tok))
        .cloned()
        .collect();
    if filtered.is_empty() {
        tokens.to_vec()
    } else {
        filtered
    }
}

fn word_bigrams(tokens: &[String]) -> HashSet<(&str, &str)> {
    tokens
        .windows(2)
        .map(|pair| (pair[0].as_str(), pair[1].as_str()))
        .collect()
}

fn char_bigrams(word: &str) -> Vec<[char; 2]> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 2 {
        return Vec::new();
    }
    let mut pairs: Vec<[char; 2]> = chars.windows(2).map(|w| [w[0], w[1]]).collect();
    pairs.sort_unstable();
    pairs
}

fn bigram_dice_precomputed(
    left: &str,
    left_bigrams: &[[char; 2]],
    right: &str,
    right_bigrams: &[[char; 2]],
) -> f32 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    if left == right {
        return 1.0;
    }
    if left_bigrams.is_empty() || right_bigrams.is_empty() {
        return 0.0;
    }
    let mut i = 0usize;
    let mut j = 0usize;
    let mut shared = 0usize;
    while i < left_bigrams.len() && j < right_bigrams.len() {
        match left_bigrams[i].cmp(&right_bigrams[j]) {
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    (2.0 * (shared as f32)) / ((left_bigrams.len() + right_bigrams.len()) as f32)
}

fn bigram_dice(a: &str, b: &str) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let left_bigrams = char_bigrams(a);
    let right_bigrams = char_bigrams(b);
    bigram_dice_precomputed(a, &left_bigrams, b, &right_bigrams)
}

fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let left_ok = idx == 0 || bytes[idx - 1] == b' ';
        let right_ok = end == bytes.len() || bytes[end] == b' ';
        if left_ok && right_ok {
            return true;
        }
        let mut next = idx + 1;
        while next < haystack.len() && !haystack.is_char_boundary(next) {
            next += 1;
        }
        start = next;
        if start >= haystack.len() {
            break;
        }
    }
    false
}

fn decide_choice_heuristic(text: &str, choices: &[&str]) -> CalibratedDecision {
    if choices.is_empty() {
        return CalibratedDecision {
            label: String::new(),
            probability: 0.0,
            engine_used: DecisionBackendUsed::RustHeuristicFallback,
        };
    }

    let text_norm = normalize_text(text);
    let text_tokens = tokenize(text);
    let text_content_all = content_tokens(&text_tokens);
    let mut seen_text_tokens: HashSet<&str> = HashSet::new();
    let text_content: Vec<&str> = text_content_all
        .iter()
        .map(String::as_str)
        .filter(|&tok| seen_text_tokens.insert(tok))
        .take(MAX_CHOICE_TEXT_BIGRAM_TOKENS)
        .collect();
    let text_token_set: HashSet<&str> = text_tokens.iter().map(String::as_str).collect();
    let text_stems: HashSet<String> = text_content.iter().map(|&t| stem_token(t)).collect();
    let text_word_bigrams = word_bigrams(&text_tokens);
    let text_bigram_entries: Vec<(&str, Vec<[char; 2]>)> = text_content
        .iter()
        .map(|&tok| (tok, char_bigrams(tok)))
        .collect();

    let mut raw_scores = Vec::with_capacity(choices.len());
    for &choice in choices {
        let choice_norm = normalize_text(choice);
        if choice_norm.is_empty() {
            raw_scores.push(-1.0_f32);
            continue;
        }
        let choice_tokens = tokenize(choice);
        let mut choice_content = content_tokens(&choice_tokens);
        choice_content.truncate(MAX_CHOICE_OPTION_BIGRAM_TOKENS);
        let choice_stems: Vec<String> = choice_content.iter().map(|t| stem_token(t)).collect();
        let choice_word_bigrams = word_bigrams(&choice_tokens);
        let choice_bigram_entries: Vec<(&str, Vec<[char; 2]>)> = choice_content
            .iter()
            .map(|tok| (tok.as_str(), char_bigrams(tok)))
            .collect();

        let phrase_score = if contains_whole_phrase(&text_norm, &choice_norm) {
            3.5_f32
        } else if choice_norm.len() >= 4 && text_norm.contains(&choice_norm) {
            2.0_f32
        } else {
            0.0_f32
        };

        let exact_matches = choice_content
            .iter()
            .filter(|tok| text_token_set.contains(tok.as_str()))
            .count();
        let exact_recall = exact_matches as f32 / (choice_content.len().max(1) as f32);

        let stem_matches = choice_stems
            .iter()
            .filter(|stem| text_stems.contains(stem.as_str()))
            .count();
        let stem_recall = stem_matches as f32 / (choice_stems.len().max(1) as f32);

        let word_bigram_recall = if choice_word_bigrams.is_empty() {
            0.0_f32
        } else {
            let shared = choice_word_bigrams
                .iter()
                .filter(|&bg| text_word_bigrams.contains(bg))
                .count();
            shared as f32 / (choice_word_bigrams.len() as f32)
        };

        let char_bigram_sim =
            if text_bigram_entries.is_empty() || choice_bigram_entries.is_empty() {
                0.0_f32
            } else {
                let sum: f32 = choice_bigram_entries
                    .iter()
                    .map(|(choice_tok, choice_bigrams)| {
                        text_bigram_entries
                            .iter()
                            .map(|(text_tok, text_bigrams)| {
                                bigram_dice_precomputed(
                                    choice_tok,
                                    choice_bigrams,
                                    text_tok,
                                    text_bigrams,
                                )
                            })
                            .fold(0.0_f32, f32::max)
                    })
                    .sum();
                sum / (choice_bigram_entries.len() as f32)
            };

        let score = phrase_score
            + (2.2_f32 * exact_recall)
            + (1.3_f32 * stem_recall)
            + (1.5_f32 * word_bigram_recall)
            + (1.4_f32 * char_bigram_sim);
        raw_scores.push(score);
    }

    let probs = softmax(&raw_scores, 0.95_f32);
    let mut best_idx = 0usize;
    let mut best_prob = -1.0_f32;
    for (idx, &prob) in probs.iter().enumerate() {
        if prob > best_prob {
            best_prob = prob;
            best_idx = idx;
        }
    }

    CalibratedDecision {
        label: choices[best_idx].to_owned(),
        probability: clamp_probability(best_prob),
        engine_used: DecisionBackendUsed::RustHeuristicFallback,
    }
}

fn split_clauses(text: &str) -> Vec<Vec<String>> {
    let mut clauses = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if matches!(ch, '.' | '!' | '?' | ';' | ',' | '\n') {
            if !current.trim().is_empty() {
                clauses.push(tokenize(&current));
                current.clear();
            }
        } else {
            current.push(ch);
        }
    }
    if !current.trim().is_empty() {
        clauses.push(tokenize(&current));
    }

    let mut refined = Vec::new();
    for clause in clauses {
        let mut segment = Vec::new();
        for tok in clause {
            if tok == "but" || tok == "however" || tok == "yet" {
                if !segment.is_empty() {
                    refined.push(std::mem::take(&mut segment));
                }
            } else {
                segment.push(tok);
            }
        }
        if !segment.is_empty() {
            refined.push(segment);
        }
    }
    refined
}

fn is_negated_in_clause(tokens: &[String], index: usize) -> bool {
    let lookback_start = index.saturating_sub(3);
    if tokens[lookback_start..index]
        .iter()
        .any(|tok| is_negation_cue(tok))
    {
        return true;
    }
    let lookahead_end = (index + 4).min(tokens.len());
    tokens[(index + 1)..lookahead_end]
        .iter()
        .any(|tok| is_predicate_failure_cue(tok) || tok == "not" || tok == "never")
}

fn score_yes_probability(text: &str, question: &str) -> f32 {
    let question_tokens = tokenize(question);
    let question_content = content_tokens(&question_tokens);
    let mut question_stems: Vec<String> = Vec::new();
    for tok in &question_content {
        let stem = stem_token(tok);
        if !question_stems.contains(&stem) {
            question_stems.push(stem);
        }
    }
    let question_bigrams = word_bigrams(&question_tokens);

    let clauses = split_clauses(text);
    let mut affirmed_stems: HashSet<usize> = HashSet::new();
    let mut negated_stems: HashSet<usize> = HashSet::new();
    let mut pos_cues = 0usize;
    let mut neg_cues = 0usize;
    let mut unnegated_bigram_hits = 0usize;

    for clause in &clauses {
        let clause_has_neg = clause.iter().any(|tok| is_negation_cue(tok));
        if !clause_has_neg && !question_bigrams.is_empty() {
            for bg in word_bigrams(clause) {
                if question_bigrams.contains(&bg) {
                    unnegated_bigram_hits += 1;
                }
            }
        }

        for (idx, tok) in clause.iter().enumerate() {
            let tok_stem = stem_token(tok);
            let negated_here = is_negated_in_clause(clause, idx);

            for (q_idx, q_stem) in question_stems.iter().enumerate() {
                let matched = tok_stem == *q_stem
                    || (tok.len() >= 4 && q_stem.len() >= 4 && bigram_dice(&tok_stem, q_stem) >= 0.75);
                if matched {
                    if negated_here {
                        negated_stems.insert(q_idx);
                    } else {
                        affirmed_stems.insert(q_idx);
                    }
                }
            }

            if is_negation_cue(tok) {
                neg_cues += 1;
            } else if is_affirmative_cue(tok) {
                let prev_neg = clause[idx.saturating_sub(2)..idx]
                    .iter()
                    .any(|prev| is_negation_cue(prev));
                if prev_neg {
                    neg_cues += 1;
                } else {
                    pos_cues += 1;
                }
            }
        }
    }

    for negated_idx in &negated_stems {
        affirmed_stems.remove(negated_idx);
    }

    let q_denom = question_stems.len().max(1) as f32;
    let affirmed_ratio = affirmed_stems.len() as f32 / q_denom;
    let negated_ratio = negated_stems.len() as f32 / q_denom;
    let phrase_bonus = ((unnegated_bigram_hits as f32) * 0.25_f32).min(0.75_f32);

    let base_prior = -0.35_f32;
    let overlap_term = (2.6_f32 * affirmed_ratio) - (2.8_f32 * negated_ratio) + phrase_bonus;
    let cue_term = (0.55_f32 * (pos_cues.min(4) as f32)) - (0.75_f32 * (neg_cues.min(5) as f32));
    let logit = (base_prior + overlap_term + cue_term).clamp(-8.0_f32, 8.0_f32);
    sigmoid(logit)
}

fn decide_yes_no_heuristic(text: &str, question: &str) -> CalibratedDecision {
    let p_yes = score_yes_probability(text, question);
    let (label, probability) = if p_yes >= 0.5_f32 {
        ("yes".to_owned(), p_yes)
    } else {
        ("no".to_owned(), clamp_probability(1.0_f32 - p_yes))
    };
    CalibratedDecision {
        label,
        probability,
        engine_used: DecisionBackendUsed::RustHeuristicFallback,
    }
}

fn decide_batch_scores_heuristic(items: &[&str], question: &str) -> Vec<CalibratedDecision> {
    items
        .iter()
        .map(|item| {
            let p_yes = score_yes_probability(item, question);
            CalibratedDecision {
                label: if p_yes >= 0.5_f32 {
                    "yes".to_owned()
                } else {
                    "no".to_owned()
                },
                probability: p_yes,
                engine_used: DecisionBackendUsed::RustHeuristicFallback,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsString;

    #[test]
    fn authority_policy_allows_local_reversible_and_refuses_all_human_only_actions() {
        let allowed = [
            ProposedAction::RouteCapability,
            ProposedAction::RankCandidates,
            ProposedAction::SuggestRoughCut,
            ProposedAction::ScoreQuality,
            ProposedAction::ClassifyPrompt,
        ];
        let refused = [
            ProposedAction::HumanAccepted,
            ProposedAction::Publish,
            ProposedAction::Spend,
            ProposedAction::GitCommitPush,
            ProposedAction::IrreversibleDelete,
        ];

        let engine = LayaDecisionEngine::offline_fallback_only();
        assert_eq!(engine.authority, DecisionAuthority::LocalReversibleOnly);

        for action in allowed {
            assert_eq!(
                verify_authority_allowed(DecisionAuthority::LocalReversibleOnly, action),
                Ok(())
            );
            let res = engine.decide_choice_for_action(
                action,
                "route this render to fframes",
                &["fframes", "remotion", "huashu"],
            );
            assert!(res.is_ok());
        }

        for action in refused {
            let err = verify_authority_allowed(DecisionAuthority::LocalReversibleOnly, action)
                .expect_err("human-only action must be refused");
            assert_eq!(
                err,
                LayaPolicyError::AuthorityRefused {
                    authority: DecisionAuthority::LocalReversibleOnly,
                    action,
                }
            );
            assert!(err.to_string().contains("requires explicit human approval"));

            let choice_err = engine
                .decide_choice_for_action(
                    action,
                    "publish this video now",
                    &["fframes", "remotion"],
                )
                .expect_err("decide_choice_for_action must refuse human-only action");
            assert_eq!(choice_err, err);

            let yn_err = engine
                .decide_yes_no_for_action(action, "yes ready", "Publish now?")
                .expect_err("decide_yes_no_for_action must refuse human-only action");
            assert_eq!(yn_err, err);

            let batch_err = engine
                .decide_batch_scores_for_action(action, &["candidate"], "Publish?")
                .expect_err("decide_batch_scores_for_action must refuse human-only action");
            assert_eq!(batch_err, err);
        }
    }

    #[test]
    fn decide_choice_routes_video_queries_and_handles_empty_choices() {
        let engine = LayaDecisionEngine::offline_fallback_only();
        let choices = ["fframes", "remotion", "huashu"];

        let fframes_pick = engine.decide_choice(
            "Render deterministic timeline frames in Rust using fframes.",
            &choices,
        );
        assert_eq!(fframes_pick.label, "fframes");
        assert_eq!(
            fframes_pick.engine_used,
            DecisionBackendUsed::RustHeuristicFallback
        );
        assert!(fframes_pick.probability.is_finite());
        assert!((0.0_f32..=1.0_f32).contains(&fframes_pick.probability));
        assert!(fframes_pick.probability > 0.7_f32);

        let remotion_pick = engine.decide_choice(
            "Build an animated React SaaS walkthrough in remotion studio.",
            &choices,
        );
        assert_eq!(remotion_pick.label, "remotion");
        assert!(remotion_pick.probability.is_finite());
        assert!((0.0_f32..=1.0_f32).contains(&remotion_pick.probability));
        assert!(remotion_pick.probability > 0.7_f32);

        let huashu_pick = engine.decide_choice(
            "Produce a narrated slide deck video using huashu.",
            &choices,
        );
        assert_eq!(huashu_pick.label, "huashu");
        assert!(huashu_pick.probability.is_finite());
        assert!((0.0_f32..=1.0_f32).contains(&huashu_pick.probability));
        assert!(huashu_pick.probability > 0.7_f32);

        let empty = engine.decide_choice("any prompt", &[]);
        assert_eq!(empty.label, "");
        assert!(empty.probability.is_finite());
        assert!(empty.probability.abs() <= f32::EPSILON);
        assert_eq!(empty.engine_used, DecisionBackendUsed::RustHeuristicFallback);
    }

    #[test]
    fn decide_yes_no_distinguishes_affirmative_from_negated_evidence() {
        let engine = LayaDecisionEngine::offline_fallback_only();
        let question = "Is the audio synced and ready for rough cut?";

        let affirmative = engine.decide_yes_no(
            "Yes, the audio is synced cleanly, verified, and ready for the rough cut.",
            question,
        );
        assert_eq!(affirmative.label, "yes");
        assert_eq!(
            affirmative.engine_used,
            DecisionBackendUsed::RustHeuristicFallback
        );
        assert!(affirmative.probability.is_finite());
        assert!((0.5_f32..=1.0_f32).contains(&affirmative.probability));

        let negated = engine.decide_yes_no(
            "No, the audio is not synced and the track is missing and broken.",
            question,
        );
        assert_eq!(negated.label, "no");
        assert_eq!(
            negated.engine_used,
            DecisionBackendUsed::RustHeuristicFallback
        );
        assert!(negated.probability.is_finite());
        assert!((0.5_f32..=1.0_f32).contains(&negated.probability));
    }

    #[test]
    fn decide_batch_scores_ranks_matching_items_strictly_higher_than_unrelated_or_negated() {
        let engine = LayaDecisionEngine::offline_fallback_only();
        let question = "Does this clip have clean audio and sharp focus?";
        let items = [
            "Clip A has clean audio, sharp focus, and verified framing.",
            "B-roll photo of a wooden desk near a window.",
            "Clip C audio is not clean, focus is broken, and captions are missing.",
        ];

        let scores = engine.decide_batch_scores(&items, question);
        assert_eq!(scores.len(), items.len());
        for score in &scores {
            assert!(score.probability.is_finite());
            assert!((0.0_f32..=1.0_f32).contains(&score.probability));
            assert_eq!(score.engine_used, DecisionBackendUsed::RustHeuristicFallback);
        }

        assert_eq!(scores[0].label, "yes");
        assert_eq!(scores[1].label, "no");
        assert_eq!(scores[2].label, "no");
        assert!(scores[0].probability > scores[1].probability);
        assert!(scores[0].probability > scores[2].probability);
        assert!(scores[1].probability > scores[2].probability);
    }

    #[test]
    fn doctor_with_nonexistent_paths_reports_fallback_ready_and_cpu_device() {
        let temp_root = tempfile::tempdir().expect("create tempdir");
        let missing_venv = temp_root.path().join("does-not-exist-venv");
        let missing_cache = temp_root.path().join("does-not-exist-cache");

        let engine = LayaDecisionEngine::with_paths(missing_venv.clone(), missing_cache);
        let report = engine.doctor();

        assert_eq!(report.venv_dir, missing_venv);
        assert!(!report.venv_present);
        assert!(!report.weights_cached);
        assert!(!report.laya_ready);
        assert!(report.fallback_ready);
        assert_eq!(report.device, "cpu");
        assert_ne!(report.notes.len(), 0);
    }

    #[test]
    fn sanitized_subprocess_command_enforces_offline_cpu_and_no_secret_leakage() {
        let temp_root = tempfile::tempdir().expect("create tempdir");
        let venv_dir = temp_root.path().join("venv");
        let cache_dir = temp_root.path().join("cache");
        let temp_home = temp_root.path().join("private-home");

        let engine = LayaDecisionEngine::with_paths(venv_dir, cache_dir);
        let cmd = engine.build_sanitized_command(&temp_home);

        assert_eq!(cmd.get_current_dir(), Some(temp_home.as_path()));

        let envs: HashMap<OsString, Option<OsString>> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_os_string(), v.map(std::ffi::OsStr::to_os_string)))
            .collect();

        assert_eq!(
            envs.get(&OsString::from("CUDA_VISIBLE_DEVICES")),
            Some(&Some(OsString::from("")))
        );
        assert_eq!(
            envs.get(&OsString::from("HF_HUB_OFFLINE")),
            Some(&Some(OsString::from("1")))
        );
        assert_eq!(
            envs.get(&OsString::from("TRANSFORMERS_OFFLINE")),
            Some(&Some(OsString::from("1")))
        );
        assert_eq!(
            envs.get(&OsString::from("PYTHONSAFEPATH")),
            Some(&Some(OsString::from("1")))
        );
        assert_eq!(
            envs.get(&OsString::from("PYTHONNOUSERSITE")),
            Some(&Some(OsString::from("1")))
        );
        assert_eq!(
            envs.get(&OsString::from("PYTHONDONTWRITEBYTECODE")),
            Some(&Some(OsString::from("1")))
        );
        assert_eq!(
            envs.get(&OsString::from("OMP_NUM_THREADS")),
            Some(&Some(OsString::from("3")))
        );
        assert_eq!(
            envs.get(&OsString::from("HOME")),
            Some(&Some(temp_home.into_os_string()))
        );

        for forbidden in [
            "XDG_RUNTIME_DIR",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "HF_TOKEN",
            "HUGGING_FACE_HUB_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "GITHUB_TOKEN",
        ] {
            assert!(
                !envs.contains_key(&OsString::from(forbidden)),
                "forbidden env key must never be present: {forbidden}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn doctor_rejects_symlinked_venv_dir_and_venv_bin_dir() {
        use std::os::unix::fs::symlink;

        let temp_root = tempfile::tempdir().expect("create tempdir");
        let real_venv = temp_root.path().join("real-venv");
        let real_bin = real_venv.join("bin");
        fs::create_dir_all(&real_bin).expect("create real venv bin dir");
        let real_python = real_bin.join("python3");
        fs::write(&real_python, "#!/bin/sh\nexit 0\n").expect("write stub python3");
        fs::set_permissions(&real_python, fs::Permissions::from_mode(0o755))
            .expect("chmod python3");

        let cache_dir = temp_root.path().join("cache");
        fs::create_dir_all(&cache_dir).expect("create cache dir");
        fs::write(cache_dir.join("model.safetensors"), b"weights").expect("write cached weights");

        let valid_engine = LayaDecisionEngine::with_paths(real_venv.clone(), cache_dir.clone());
        let valid_report = valid_engine.doctor();
        assert!(valid_report.venv_present);
        assert!(valid_report.weights_cached);
        assert!(valid_report.laya_ready);

        let linked = temp_root.path().join("linked");
        fs::create_dir_all(linked.join("bin")).unwrap();
        let python = linked.join("bin/python3");
        symlink(&real_python, &python).unwrap();
        let engine = LayaDecisionEngine::with_paths(linked, cache_dir.clone());
        assert!(engine.doctor().laya_ready);
        fs::set_permissions(&real_python, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!engine.doctor().venv_present);
        fs::set_permissions(&real_python, fs::Permissions::from_mode(0o755)).unwrap();
        let symlink_venv = temp_root.path().join("symlink-venv");
        symlink(&real_venv, &symlink_venv).expect("create symlinked venv_dir");
        let symlink_venv_engine = LayaDecisionEngine::with_paths(symlink_venv, cache_dir.clone());
        let symlink_venv_report = symlink_venv_engine.doctor();
        assert!(!symlink_venv_report.venv_present);
        assert!(!symlink_venv_report.laya_ready);
        assert!(symlink_venv_report.fallback_ready);

        let real_parent_venv = temp_root.path().join("venv-with-symlink-bin");
        fs::create_dir_all(&real_parent_venv).expect("create real venv parent dir");
        symlink(&real_bin, real_parent_venv.join("bin")).expect("create symlinked venv bin");
        let symlink_bin_engine =
            LayaDecisionEngine::with_paths(real_parent_venv, cache_dir);
        let symlink_bin_report = symlink_bin_engine.doctor();
        assert!(!symlink_bin_report.venv_present);
        assert!(!symlink_bin_report.laya_ready);
        assert!(symlink_bin_report.fallback_ready);
    }

    #[test]
    fn subprocess_json_validator_rejects_out_of_range_probabilities_and_invalid_labels() {
        assert!(validate_subprocess_probability(999.0_f32).is_none());
        assert!(validate_subprocess_probability(-50.0_f32).is_none());
        assert!(validate_subprocess_probability(f32::NAN).is_none());
        assert!(validate_subprocess_probability(f32::INFINITY).is_none());
        assert!(validate_subprocess_probability(f32::NEG_INFINITY).is_none());

        let low_clamped =
            validate_subprocess_probability(-0.005_f32).expect("within tolerance low");
        assert!(low_clamped.abs() <= f32::EPSILON);
        let high_clamped =
            validate_subprocess_probability(1.005_f32).expect("within tolerance high");
        assert!((high_clamped - 1.0_f32).abs() <= f32::EPSILON);

        let choices = ["fframes", "remotion"];
        assert!(
            parse_laya_choice_response(br#"{"label":"fframes","probability":999.0}"#, &choices)
                .is_none()
        );
        assert!(
            parse_laya_choice_response(br#"{"label":"fframes","probability":-50.0}"#, &choices)
                .is_none()
        );
        assert!(
            parse_laya_choice_response(br#"{"label":"fframes","probability":NaN}"#, &choices)
                .is_none()
        );
        let valid_choice =
            parse_laya_choice_response(br#"{"label":"fframes","probability":0.88}"#, &choices)
                .expect("valid choice payload");
        assert_eq!(valid_choice.label, "fframes");
        assert_eq!(valid_choice.engine_used, DecisionBackendUsed::LayaCpu);
        assert!((valid_choice.probability - 0.88_f32).abs() <= 1e-5_f32);

        assert!(parse_laya_yes_no_response(br#"{"label":"yes","probability":999.0}"#).is_none());
        assert!(parse_laya_yes_no_response(br#"{"label":"yes","probability":-50.0}"#).is_none());
        assert!(parse_laya_yes_no_response(br#"{"label":"yes","probability":NaN}"#).is_none());
        assert!(parse_laya_yes_no_response(br#"{"label":"maybe","probability":0.75}"#).is_none());
        let valid_yn = parse_laya_yes_no_response(br#"{"label":"no","probability":0.2}"#)
            .expect("valid yes/no payload");
        assert_eq!(valid_yn.label, "no");
        assert_eq!(valid_yn.engine_used, DecisionBackendUsed::LayaCpu);
        assert!((valid_yn.probability - 0.8_f32).abs() <= 1e-5_f32);

        assert!(
            parse_laya_batch_scores_response(
                br#"{"items":[{"label":"yes","probability":999.0}]}"#,
                1
            )
            .is_none()
        );
        assert!(
            parse_laya_batch_scores_response(
                br#"{"items":[{"label":"yes","probability":-50.0}]}"#,
                1
            )
            .is_none()
        );
        assert!(
            parse_laya_batch_scores_response(
                br#"{"items":[{"label":"yes","probability":NaN}]}"#,
                1
            )
            .is_none()
        );
        assert!(
            parse_laya_batch_scores_response(
                br#"{"items":[{"label":"maybe","probability":0.6}]}"#,
                1
            )
            .is_none()
        );
        let valid_batch = parse_laya_batch_scores_response(
            br#"{"items":[{"label":"yes","probability":0.9},{"label":"no","probability":0.1}]}"#,
            2,
        )
        .expect("valid batch payload");
        assert_eq!(valid_batch.len(), 2);
        assert_eq!(valid_batch[0].label, "yes");
        assert_eq!(valid_batch[1].label, "no");
    }

    #[test]
    fn read_bounded_pipe_drains_past_max_bytes_to_eof_and_marks_truncated() {
        let payload = vec![b'x'; 24 * 1024 + 37];
        let expected_len = payload.len() as u64;
        let mut cursor = std::io::Cursor::new(payload);

        let (captured, truncated) = read_bounded_pipe(&mut cursor, 128);
        assert_eq!(captured.len(), 128);
        assert!(captured.iter().all(|&b| b == b'x'));
        assert!(truncated);
        assert_eq!(cursor.position(), expected_len);

        let short_payload = b"{\"label\":\"yes\",\"probability\":0.9}".to_vec();
        let mut short_cursor = std::io::Cursor::new(short_payload.clone());
        let (short_captured, short_truncated) = read_bounded_pipe(&mut short_cursor, 128);
        assert_eq!(short_captured, short_payload);
        assert!(!short_truncated);
    }
}
