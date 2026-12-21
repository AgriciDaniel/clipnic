//! Serialized shapes of `work/production.json`, `result.json` and `work/check.json`.

use serde::{Deserialize, Serialize};

/// Schema version written into `work/production.json`.
pub const PRODUCTION_SCHEMA_VERSION: u32 = 1;

/// State of one unit of work (a shot, the sound run, or the final check).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitState {
    Queued,
    Running,
    Checking,
    Ok,
    Blocked,
    Failed,
    EnvBroken,
    Cached,
    Cancelled,
}

impl UnitState {
    /// `true` once the unit holds a good result for this production.
    pub fn is_good(self) -> bool {
        matches!(self, Self::Ok | Self::Cached)
    }
}

/// What a unit produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    Shot,
    Sound,
    Check,
}

/// Overall state of a production.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductionState {
    /// Shot and sound runs are in flight.
    Producing,
    /// Code is assembling the timeline and rendering the cut.
    Assembling,
    /// The read-only final check run is in flight.
    Checking,
    /// Finished. See `verdict` for the check result (absent with `--no-check`).
    Done,
    /// A unit failed after its retry, or assembly or rendering failed.
    Failed,
    /// An agent reported a broken environment. Nothing new was launched after it.
    EnvBroken,
    /// Cancelled by the person.
    Cancelled,
    /// Never written to the file: how `read_production` shows a record that still says it is
    /// live while its process has ended (killed, crashed, machine restarted).
    Stopped,
}

impl ProductionState {
    /// `true` while the production can still change.
    pub fn is_live(self) -> bool {
        matches!(self, Self::Producing | Self::Assembling | Self::Checking)
    }
}

/// The process group of a live engine run and its leader's start time (clock ticks since
/// boot), so leftovers of a killed production can be stopped without touching a reused pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessMark {
    pub pgid: u32,
    pub start_ticks: u64,
}

/// One engine run of a unit, with its own token numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub round: u32,
    pub attempt: u32,
    pub started_at: String,
    pub duration_ms: u64,
    pub exit_code: Option<i32>,
    /// Tokens reported for this run only (fresh session per run).
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub outcome: UnitState,
    pub error: Option<String>,
}

/// Live status of one unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitStatus {
    pub id: String,
    pub kind: UnitKind,
    pub state: UnitState,
    pub attempt: u32,
    pub started_at: Option<String>,
    pub elapsed_ms: u64,
    pub last_step: Option<String>,
    pub error: Option<String>,
    /// Project-relative output (clip for a shot, audio for sound, report for the check).
    pub output: Option<String>,
    pub overlay: Option<String>,
    /// Station card the prompt carried, or `None` when it was missing.
    pub station_card: Option<String>,
    /// Fix note from the final check, when this unit was re-run for a revise.
    pub fix: Option<String>,
    /// Things a person should know about an accepted result.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The engine run in flight, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<ProcessMark>,
    /// Every attempt, failed ones with their reason, in order.
    pub runs: Vec<RunRecord>,
}

impl UnitStatus {
    pub fn new(id: &str, kind: UnitKind) -> Self {
        Self {
            id: id.to_owned(),
            kind,
            state: UnitState::Queued,
            attempt: 0,
            started_at: None,
            elapsed_ms: 0,
            last_step: None,
            error: None,
            output: None,
            overlay: None,
            station_card: None,
            fix: None,
            notes: Vec::new(),
            process: None,
            runs: Vec::new(),
        }
    }
}

/// Wall time of one phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhaseRecord {
    pub round: u32,
    pub phase: String,
    pub elapsed_ms: u64,
}

/// Deterministic anti-slideshow gate summary recorded on assembled cuts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AntiSlideshowSummary {
    pub pass: bool,
    pub longest_frozen_ms: u64,
    pub static_frame_ratio: f64,
    pub frozen_segment_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failure_reasons: Vec<String>,
}

/// Contents of `work/production.json`, the one source of truth for the app and the CLI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Production {
    pub schema_version: u32,
    pub production_id: String,
    pub slug: String,
    pub state: ProductionState,
    pub pid: u32,
    /// Start time of `pid` in clock ticks since boot, so a reused pid is not taken for the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid_start_ticks: Option<u64>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub elapsed_ms: u64,
    pub engine: String,
    pub model: Option<String>,
    pub jobs: usize,
    pub round: u32,
    pub output: Option<String>,
    pub output_sha256: Option<String>,
    pub verdict: Option<String>,
    pub check_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_slideshow: Option<AntiSlideshowSummary>,
    pub error: Option<String>,
    /// Plain notes for the person (missing station cards, skipped steps).
    pub notes: Vec<String>,
    pub phases: Vec<PhaseRecord>,
    pub units: Vec<UnitStatus>,
}

impl Production {
    pub fn unit(&self, id: &str) -> Option<&UnitStatus> {
        self.units.iter().find(|u| u.id == id)
    }

    pub fn unit_mut(&mut self, id: &str) -> Option<&mut UnitStatus> {
        self.units.iter_mut().find(|u| u.id == id)
    }

    /// Sum of tokens over every run of every unit.
    pub fn total_tokens(&self) -> (u64, u64) {
        self.units
            .iter()
            .flat_map(|u| u.runs.iter())
            .fold((0, 0), |(i, o), r| {
                (
                    i.saturating_add(r.input_tokens),
                    o.saturating_add(r.output_tokens),
                )
            })
    }
}

/// What an agent writes to `work/shots/<id>/result.json`. Untrusted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentResult {
    pub status: String,
    #[serde(default)]
    pub clip: Option<String>,
    #[serde(default)]
    pub overlay: Option<String>,
    #[serde(default)]
    pub audio: Option<String>,
    #[serde(default)]
    pub notes: String,
}

/// One fix the final check asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShotFix {
    pub shot_id: String,
    pub fix: String,
}

/// Contents of `work/check.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReport {
    pub verdict: String,
    pub summary: String,
    #[serde(default)]
    pub shots: Vec<ShotFix>,
}
