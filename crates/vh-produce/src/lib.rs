//! `clipnic produce`: shot-parallel production. One agent run per shot plus one sound run, code
//! checks every file, code assembles and renders, then one read-only final check.
//!
//! The library exposes a [`ProductionHandle`] (start, snapshot, cancel, wait) so the CLI and the
//! desktop app drive the same code. Progress lives in `work/production.json`, replaced
//! atomically on every change.

pub mod model;
pub mod prompt;
pub mod verify;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use vh_codefilm::StoryboardAssemblyOptions;
use vh_codefilm::hybrid_director::{prepare_storyboard_timeline, save_prepared_timeline};
use vh_core::{
    ConfinedPath, CriticStatus, CriticVerdict, EngineKind, ExecutionMode, HybridStoryboard,
    ProjectSlug, ReasoningEffort, StoryboardShot, VideoEngineKind,
};
use vh_edl::{ExportOptions, ExportPresetKind, render_timeline_with_guard};
use vh_runtime::{EngineRunner, RunHandle, RunRequest, StreamEvent};
use vh_timeline::{AudioTrackClip, TimelineHistory, TimelineOp};

pub use model::{
    AgentResult, AntiSlideshowSummary, CheckReport, PRODUCTION_SCHEMA_VERSION, PhaseRecord,
    Production, ProductionState, RunRecord, ShotFix, UnitKind, UnitState, UnitStatus,
};
pub use prompt::StationCard;

use crate::verify::{
    MAX_SMALL_FILE_BYTES, check_audio_facts, check_clip_facts, confine_agent_path,
    ensure_plain_dir, read_optional_small_file, read_small_file,
    sha256_file_hex, sha256_hex, write_atomic,
};

/// Project-relative path of the progress file.
pub const PRODUCTION_REL: &str = "work/production.json";
/// Project-relative path of the final check report.
pub const CHECK_REL: &str = "work/check.json";
/// Unit id of the sound run (its folder is `work/shots/_sound`).
pub const SOUND_UNIT_ID: &str = "_sound";
/// Unit id of the final check run.
pub const CHECK_UNIT_ID: &str = "_check";

/// Default per-unit agent timeout (20 minutes).
pub const DEFAULT_UNIT_TIMEOUT: Duration = Duration::from_mins(20);

const LOCK_FILE: &str = "produce.lock";
const CANCEL_FILE: &str = "produce.cancel";
const CACHE_FILE: &str = ".produce-cache.json";
const MAX_ATTEMPTS: u32 = 2;
const MAX_CHECK_ATTEMPTS: u32 = 2;
const MAX_ROUNDS: u32 = 2;
const MAX_JOBS: usize = 16;
const POLL: Duration = Duration::from_millis(100);
const HEARTBEAT: Duration = Duration::from_secs(1);

#[derive(Debug, Error)]
pub enum ProduceError {
    #[error("{0}")]
    Invalid(String),
    #[error("a production is already running for this project (pid {0})")]
    AlreadyRunning(u32),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// Everything one production needs. Paths are absolute; `out_rel` is project-relative.
#[derive(Debug, Clone)]
pub struct ProduceConfig {
    pub project_dir: PathBuf,
    /// Studio vault root; station cards load from `<vault>/Stations/<name>.md`.
    pub vault_root: PathBuf,
    pub slug: String,
    pub engine: EngineKind,
    pub model: Option<String>,
    pub jobs: usize,
    /// When not empty, only these shots run; every other shot must have a cached good result.
    pub only: Vec<String>,
    /// A person's notes, shot id (or `_sound`) to note. Each named unit runs again in round 1
    /// with the note as its fix, exactly as if the final check had asked for it.
    pub fixes: BTreeMap<String, String>,
    pub out_rel: PathBuf,
    pub run_check: bool,
    /// Burn the timeline captions into the picture. Off by default: captions stay on the
    /// timeline caption track only.
    pub burn_captions: bool,
    /// Ledger that receives the final check verdict.
    pub ledger_path: Option<PathBuf>,
    /// The `clipnic` binary; its folder is put first on the agents' `PATH`.
    pub vh_bin: Option<PathBuf>,
}

/// Engine and model of the project's most recently updated conversation, if any.
pub fn last_conversation_engine(
    ledger_path: &Path,
    slug: &str,
) -> Option<(EngineKind, Option<String>)> {
    if !ledger_path.is_file() {
        return None;
    }
    let ledger = vh_ledger::Ledger::open_read_only(ledger_path).ok()?;
    ledger
        .list_conversations()
        .ok()?
        .into_iter()
        .filter(|c| c.project_slug.as_ref().is_some_and(|s| s.as_str() == slug))
        .max_by(|a, b| a.updated_at.cmp(&b.updated_at))
        .map(|c| (c.engine, c.model))
}

/// Explicit choices win; otherwise the last conversation's engine and model; otherwise agy.
/// The conversation's model is only reused when the engine is the conversation's engine.
pub fn resolve_engine_and_model(
    explicit_engine: Option<EngineKind>,
    explicit_model: Option<String>,
    last: Option<(EngineKind, Option<String>)>,
) -> (EngineKind, Option<String>) {
    let engine = explicit_engine
        .or_else(|| last.as_ref().map(|(e, _)| *e))
        .unwrap_or(EngineKind::Agy);
    let model = explicit_model.or_else(|| {
        last.and_then(|(e, m)| if e == engine { m } else { None })
    });
    (engine, model)
}

/// Reads `work/production.json` of a project, if present.
/// Reads `work/production.json` as a person should see it: a record that says it is live but
/// whose production is not ([`production_is_alive`]) comes back as `stopped`, with its unfinished
/// units cancelled and a note. Use [`read_production_raw`] for the file exactly as written.
pub fn read_production(project_dir: &Path) -> Result<Option<Production>, ProduceError> {
    let Some(mut prod) = read_production_raw(project_dir)? else {
        return Ok(None);
    };
    if prod.state.is_live() && !production_is_alive(project_dir, &prod) {
        prod.state = ProductionState::Stopped;
        prod.notes.push(format!(
            "its process (pid {}) ended without finishing; any leftover runs stop on the next start or on clipnic produce cancel",
            prod.pid
        ));
        for u in &mut prod.units {
            if matches!(u.state, UnitState::Queued | UnitState::Running | UnitState::Checking) {
                u.state = UnitState::Cancelled;
                if u.error.is_none() {
                    u.error = Some("the production process ended".to_owned());
                }
            }
        }
    }
    Ok(Some(prod))
}

/// Whether `prod` is really running now: it says it is live, a process holds the OS lock on
/// `work/produce.lock`, that process is the record's owner, and the owner's start time matches
/// the one recorded (so a reused pid does not count).
pub fn production_is_alive(project_dir: &Path, prod: &Production) -> bool {
    if !prod.state.is_live() {
        return false;
    }
    let Some(holder) = live_lock_holder(&project_dir.join("work")) else {
        return false;
    };
    if holder != prod.pid {
        return false;
    }
    match prod.pid_start_ticks {
        Some(ticks) => process_start_ticks(prod.pid) == Some(ticks),
        // Records written before start times were kept: the lock and pid must do.
        None => true,
    }
}

/// Returns the pid of the live production holding `work/produce.lock`, if any.
pub fn live_production_pid(project_dir: &Path) -> Option<u32> {
    live_lock_holder(&project_dir.join("work"))
}

/// `work/production.json` exactly as written, live or not.
pub fn read_production_raw(project_dir: &Path) -> Result<Option<Production>, ProduceError> {
    let path = project_dir.join(PRODUCTION_REL);
    let Some(text) = read_optional_small_file(&path, 8 * 1024 * 1024).map_err(ProduceError::Invalid)?
    else {
        return Ok(None);
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| ProduceError::Invalid(format!("{PRODUCTION_REL} is not readable: {e}")))
}

/// Asks a live production of this project, in any process, to stop. Returns `false` when no
/// production is live.
/// When no production is live but `work/production.json` still shows runs (the owner was
/// killed), those leftover runs are stopped and the record is marked cancelled.
pub fn request_cancel(project_dir: &Path) -> Result<bool, ProduceError> {
    let work = project_dir.join("work");
    if let Some(pid) = live_lock_holder(&work) {
        write_atomic(&work.join(CANCEL_FILE), format!("{pid}\n").as_bytes())?;
        return Ok(true);
    }
    // Take the lock so no production starts while the old record is cleaned up.
    let Ok(guard) = LockGuard::acquire(&work) else {
        return Ok(false);
    };
    let stopped = stop_leftover_runs(project_dir);
    let mut cleaned = false;
    if let Ok(Some(mut prod)) = read_production_raw(project_dir)
        && prod.state.is_live()
    {
        prod.state = ProductionState::Cancelled;
        prod.finished_at = Some(now_ts());
        prod.notes.push(format!(
            "its process had ended; cancel stopped {stopped} leftover run(s)"
        ));
        for u in &mut prod.units {
            u.process = None;
            if matches!(u.state, UnitState::Queued | UnitState::Running | UnitState::Checking) {
                u.state = UnitState::Cancelled;
            }
        }
        let bytes = serde_json::to_vec_pretty(&prod).map_err(|e| ProduceError::Invalid(e.to_string()))?;
        write_atomic(&project_dir.join(PRODUCTION_REL), &bytes)?;
        cleaned = true;
    }
    drop(guard);
    Ok(stopped > 0 || cleaned)
}

/// Start time of a process in clock ticks since boot (`/proc/<pid>/stat` field 22).
#[cfg(not(target_os = "linux"))]
fn process_start_ticks(_: u32) -> Option<u64> {
    None
}

#[cfg(target_os = "linux")]
fn process_start_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name sits in parentheses and may contain spaces; fields follow the last ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// Stops the process groups recorded as running in `work/production.json` whose leader still
/// has the recorded start time, so a reused pid is never touched. Returns how many it stopped.
#[cfg(target_os = "linux")]
fn stop_leftover_runs(project_dir: &Path) -> usize {
    let Ok(Some(prod)) = read_production_raw(project_dir) else {
        return 0;
    };
    let mut stopped = 0;
    for mark in prod.units.iter().filter_map(|u| u.process.as_ref()) {
        if mark.pgid <= 1 || process_start_ticks(mark.pgid) != Some(mark.start_ticks) {
            continue;
        }
        let Ok(pgid) = i32::try_from(mark.pgid) else {
            continue;
        };
        // SAFETY: plain signal to a process group whose leader was just matched by pid and
        // start time.
        if unsafe { libc::kill(-pgid, libc::SIGKILL) } == 0 {
            stopped += 1;
        }
    }
    stopped
}

#[cfg(not(target_os = "linux"))]
fn stop_leftover_runs(_: &Path) -> usize {
    // No /proc start-time identity. Never signal a possibly recycled PID.
    0
}

/// Station card names for a shot, preferred first.
pub fn station_names_for_shot(shot: &StoryboardShot) -> Vec<String> {
    let primary = match shot.engine {
        VideoEngineKind::HuashuMotion => "huashu-motion",
        VideoEngineKind::Remotion21st => "remotion",
        VideoEngineKind::HuashuArtMotion => "huashu-art",
        VideoEngineKind::TalkingHead => "footage",
        VideoEngineKind::Sculta => "sculta",
        VideoEngineKind::Hybrid if shot.carrier.is_real_ui_or_footage() => "footage",
        other => other.as_str(),
    };
    let mut names = vec![primary.to_owned()];
    if shot.engine.as_str() != primary {
        names.push(shot.engine.as_str().to_owned());
    }
    names
}

/// Loads the first existing card of `names` from `<vault>/Stations/`.
pub fn load_station_card(vault_root: &Path, names: &[String]) -> StationCard {
    for name in names {
        let rel = format!("Stations/{name}.md");
        if let Ok(Some(text)) = read_optional_small_file(&vault_root.join(&rel), 64 * 1024) {
            return StationCard {
                name: name.clone(),
                found_rel: Some(rel),
                text: Some(text),
            };
        }
    }
    StationCard {
        name: names.first().cloned().unwrap_or_default(),
        found_rel: None,
        text: None,
    }
}

fn now_ts() -> String {
    jiff::Timestamp::now().to_string()
}

fn ms_since(t: Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn lock_holder(path: &Path) -> Option<u32> {
    read_small_file(path, 64).ok()?.trim().parse().ok()
}


/// Opens `work/produce.lock` without following a symlink. The file stays in place; only the
/// OS lock on it says whether a production is live.
#[cfg(unix)]
fn open_lock_file(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Tries a non-blocking OS lock (`flock`). `Ok(false)` means another process holds it.
#[cfg(unix)]
fn try_flock(file: &fs::File, mode: libc::c_int) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is owned by `file` and stays open for the call.
    let rc = unsafe { libc::flock(file.as_raw_fd(), mode | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(true);
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(false)
    } else {
        Err(err)
    }
}

/// Whether a live production holds the lock of this `work/` folder, with the pid it wrote.
#[cfg(unix)]
fn live_lock_holder(work_dir: &Path) -> Option<u32> {
    let path = work_dir.join(LOCK_FILE);
    let file = open_lock_file(&path).ok()?;
    // A shared lock is refused only while a production holds its exclusive lock.
    match try_flock(&file, libc::LOCK_SH) {
        Ok(false) => Some(lock_holder(&path).unwrap_or(0)),
        Ok(true) => {
            let _ = file.unlock();
            None
        }
        Err(_) => None,
    }
}

// Windows byte-range locks also prevent other handles from reading the PID.
// Deny write and delete sharing instead, leaving status readers access.
#[cfg(windows)]
fn try_windows_owner(path: &Path) -> std::io::Result<Option<fs::File>> {
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_SHARE_READ: u32 = 1;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let mut options = fs::File::options();
    options.share_mode(FILE_SHARE_READ);
    match vh_core::fs::open_windows_lock(path, &mut options) {
        Ok(file) => Ok(Some(file)),
        Err(err) if err.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(None),
        Err(err) => Err(err),
    }
}

#[cfg(windows)]
fn live_lock_holder(work_dir: &Path) -> Option<u32> {
    let path = work_dir.join(LOCK_FILE);
    match try_windows_owner(&path).ok()? {
        None => Some(lock_holder(&path).unwrap_or(0)),
        Some(_) => None,
    }
}

/// Holds an exclusive OS lock on `work/produce.lock` for the life of a production. The kernel
/// drops it when the process ends in any way, so a dead owner never blocks the next start.
#[derive(Debug)]
struct LockGuard {
    file: fs::File,
}

impl LockGuard {
    #[cfg(windows)]
    fn acquire(work_dir: &Path) -> Result<Self, ProduceError> {
        let path = work_dir.join(LOCK_FILE);
        for _ in 0..5 {
            if let Some(mut file) = try_windows_owner(&path)? {
                file.set_len(0)?;
                writeln!(file, "{}", std::process::id())?;
                return Ok(Self { file });
            }
            thread::sleep(Duration::from_millis(40));
        }
        Err(ProduceError::AlreadyRunning(
            lock_holder(&path).unwrap_or(0),
        ))
    }

    #[cfg(unix)]
    fn acquire(work_dir: &Path) -> Result<Self, ProduceError> {
        let path = work_dir.join(LOCK_FILE);
        let mut file = open_lock_file(&path)?;
        // A status or cancel probe holds a shared lock for a moment; wait that out.
        for attempt in 0..5 {
            if try_flock(&file, libc::LOCK_EX)? {
                file.set_len(0)?;
                writeln!(file, "{}", std::process::id())?;
                return Ok(Self { file });
            }
            if attempt < 4 {
                thread::sleep(Duration::from_millis(40));
            }
        }
        Err(ProduceError::AlreadyRunning(lock_holder(&path).unwrap_or(0)))
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        // Clear the pid while still holding the lock, then explicitly unlock so a
        // fork-inherited descriptor cannot keep the lock alive until exec.
        let _ = self.file.set_len(0);
        #[cfg(unix)]
        let _ = self.file.unlock();
    }
}

/// Progress shared between the orchestrator, the workers and the handle.
struct Shared {
    prod: Mutex<Production>,
    path: PathBuf,
    t0: Instant,
    unit_t0: Mutex<HashMap<String, Instant>>,
    /// First failure to write `work/production.json`; the production stops on it.
    write_error: Mutex<Option<String>>,
}

impl Shared {
    /// Applies `f`, refreshes elapsed times and replaces `work/production.json`.
    fn update(&self, f: impl FnOnce(&mut Production)) {
        let mut prod = lock(&self.prod);
        f(&mut prod);
        prod.elapsed_ms = ms_since(self.t0);
        {
            let starts = lock(&self.unit_t0);
            for unit in &mut prod.units {
                if matches!(unit.state, UnitState::Running | UnitState::Checking)
                    && let Some(t) = starts.get(&unit.id)
                {
                    unit.elapsed_ms = ms_since(*t);
                }
            }
        }
        let written = serde_json::to_vec_pretty(&*prod)
            .map_err(|e| e.to_string())
            .and_then(|bytes| write_atomic(&self.path, &bytes).map_err(|e| e.to_string()));
        if let Err(err) = written {
            let mut slot = lock(&self.write_error);
            if slot.is_none() {
                *slot = Some(format!("could not write {PRODUCTION_REL}: {err}"));
            }
        }
    }

    /// Set once `work/production.json` could not be written.
    fn write_failure(&self) -> Option<String> {
        lock(&self.write_error).clone()
    }

    fn unit(&self, id: &str, f: impl FnOnce(&mut UnitStatus)) {
        self.update(|p| {
            if let Some(u) = p.unit_mut(id) {
                f(u);
            }
        });
    }

    fn snapshot(&self) -> Production {
        lock(&self.prod).clone()
    }
}

struct Ctx {
    guard: vh_media::GuardConfig,
    cfg: ProduceConfig,
    unit_timeout: Duration,
    storyboard: HybridStoryboard,
    style: String,
    sound: Option<String>,
    brief: Option<String>,
    shared: Arc<Shared>,
    runner: Arc<EngineRunner>,
    cancel: Arc<AtomicBool>,
    stop_siblings: AtomicBool,
}

impl Ctx {
    fn cancel_requested(&self) -> bool {
        if self.stop_siblings.load(Ordering::SeqCst) || self.cancel.load(Ordering::SeqCst) {
            return true;
        }
        if self.cfg.project_dir.join("work").join(CANCEL_FILE).exists() {
            self.cancel.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }

    fn shot(&self, id: &str) -> Option<&StoryboardShot> {
        self.storyboard.shots.iter().find(|s| s.shot_id == id)
    }

    fn verifier_request(&self, prompt: String, env: impl Fn(&str) -> Option<String>) -> RunRequest {
        let engine = env("CLIPNIC_VERIFIER_ENGINE")
            .as_deref()
            .and_then(EngineKind::parse)
            .unwrap_or(self.cfg.engine);
        let model = env("CLIPNIC_VERIFIER_MODEL")
            .filter(|m| !m.trim().is_empty())
            .or_else(|| {
                (engine == self.cfg.engine)
                    .then(|| self.cfg.model.clone())
                    .flatten()
            });
        self.request_for(prompt, ExecutionMode::ReadOnly, engine, model)
    }

    fn run_request(&self, prompt: String, mode: ExecutionMode) -> RunRequest {
        self.request_for(prompt, mode, self.cfg.engine, self.cfg.model.clone())
    }

    fn request_for(
        &self,
        prompt: String,
        mode: ExecutionMode,
        engine: EngineKind,
        model: Option<String>,
    ) -> RunRequest {
        let cfg = &self.cfg;
        RunRequest {
            engine,
            execution_mode: mode,
            working_dir: cfg.project_dir.clone(),
            system_prompt: prompt::RULES.to_owned(),
            prompt,
            model,
            reasoning_effort: ReasoningEffort::Medium,
            session_id: None,
            allowed_tools: Vec::new(),
            mcp_server_cmd: None,
            isolate_mcp: true,
            studio_env: vh_runtime::build_studio_env_for_run(
                &cfg.vault_root,
                Some(&cfg.slug),
                None,
                engine,
            ),
            prepend_path: cfg
                .vh_bin
                .as_deref()
                .and_then(vh_runtime::binary_dir_for_prepend_path),
        }
    }
}

/// Live handle on one production. Dropping it does not stop the production; call
/// [`ProductionHandle::cancel`] for that.
pub struct ProductionHandle {
    shared: Arc<Shared>,
    cancel: Arc<AtomicBool>,
    runner: Arc<EngineRunner>,
    thread: Option<JoinHandle<()>>,
}

impl ProductionHandle {
    /// Validates the inputs, takes the project lock and starts the production in the background
    /// using [`DEFAULT_UNIT_TIMEOUT`] per unit.
    pub fn start(cfg: ProduceConfig) -> Result<Self, ProduceError> {
        Self::start_with_timeout(cfg, DEFAULT_UNIT_TIMEOUT)
    }

    /// Validates the inputs, takes the project lock and starts the production in the background
    /// with an explicit per-unit timeout.
    pub fn start_with_timeout(
        cfg: ProduceConfig,
        unit_timeout: Duration,
    ) -> Result<Self, ProduceError> {
        Self::start_with_guard(cfg, unit_timeout, vh_media::GuardConfig::default())
    }

    /// Keep the Studio memory thresholds for the eventual master render.
    pub fn start_with_guard(
        cfg: ProduceConfig,
        unit_timeout: Duration,
        guard: vh_media::GuardConfig,
    ) -> Result<Self, ProduceError> {
        if unit_timeout.is_zero() {
            return Err(ProduceError::Invalid(
                "unit timeout must be greater than 0 seconds".to_owned(),
            ));
        }
        let mut cfg = cfg;
        cfg.jobs = cfg.jobs.clamp(1, MAX_JOBS);
        let meta = fs::symlink_metadata(&cfg.project_dir).map_err(|e| {
            ProduceError::Invalid(format!("project folder {}: {e}", cfg.project_dir.display()))
        })?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(ProduceError::Invalid(
                "project folder must be a plain folder, not a symlink".to_owned(),
            ));
        }
        let work_dir =
            ensure_plain_dir(&cfg.project_dir, Path::new("work")).map_err(ProduceError::Invalid)?;
        let lock_guard = LockGuard::acquire(&work_dir)?;
        let _ = fs::remove_file(work_dir.join(CANCEL_FILE));
        let leftovers = stop_leftover_runs(&cfg.project_dir);

        let storyboard = vh_codefilm::load_storyboard(&cfg.project_dir)
            .map_err(|e| ProduceError::Invalid(format!("work/storyboard.json: {e}")))?;
        let report = vh_codefilm::validate_storyboard_in_project(&cfg.project_dir, &storyboard);
        if !report.ok {
            let reasons: Vec<String> = report
                .errors
                .iter()
                .map(|e| match &e.shot_id {
                    Some(id) => format!("[{id}] {}", e.message),
                    None => e.message.clone(),
                })
                .collect();
            return Err(ProduceError::Invalid(format!(
                "work/storyboard.json is not valid: {}",
                reasons.join("; ")
            )));
        }
        let style = match read_optional_small_file(&work_dir.join("STYLE.md"), MAX_SMALL_FILE_BYTES)
        {
            Ok(Some(text)) if !text.trim().is_empty() => text,
            Ok(_) => {
                return Err(ProduceError::Invalid(
                    "work/STYLE.md is required: one style sheet for the whole film".to_owned(),
                ));
            }
            Err(e) => return Err(ProduceError::Invalid(e)),
        };
        let sound = read_optional_small_file(&work_dir.join("SOUND.md"), MAX_SMALL_FILE_BYTES)
            .map_err(ProduceError::Invalid)?
            .filter(|t| !t.trim().is_empty());
        let brief = read_optional_small_file(&work_dir.join("BRIEF.md"), MAX_SMALL_FILE_BYTES)
            .map_err(ProduceError::Invalid)?;

        if let Some(bad) = storyboard.shots.iter().find(|s| s.shot_id.starts_with('_')) {
            return Err(ProduceError::Invalid(format!(
                "shot id '{}' starts with '_', which is kept for production units such as {SOUND_UNIT_ID} and {CHECK_UNIT_ID}",
                bad.shot_id
            )));
        }
        for id in &cfg.only {
            if !storyboard.shots.iter().any(|s| &s.shot_id == id) {
                return Err(ProduceError::Invalid(format!(
                    "--only names '{id}', which is not a shot in work/storyboard.json"
                )));
            }
        }
        for (id, note) in &cfg.fixes {
            let known = storyboard.shots.iter().any(|s| &s.shot_id == id)
                || (id == SOUND_UNIT_ID && sound.is_some());
            if !known {
                return Err(ProduceError::Invalid(format!(
                    "--fix names '{id}', which is not a shot in work/storyboard.json{}",
                    if id == SOUND_UNIT_ID { " (and work/SOUND.md is missing)" } else { "" }
                )));
            }
            if note.trim().is_empty() {
                return Err(ProduceError::Invalid(format!("--fix for '{id}' has an empty note")));
            }
        }
        let out_str = cfg.out_rel.to_string_lossy().into_owned();
        vh_core::validate_storyboard_rel_path(&out_str)
            .map_err(|r| ProduceError::Invalid(format!("--out '{out_str}': {r}")))?;
        if cfg.out_rel.extension().and_then(|e| e.to_str()) != Some("mp4") {
            return Err(ProduceError::Invalid(format!(
                "--out '{out_str}' must end in .mp4"
            )));
        }

        let mut units: Vec<UnitStatus> = storyboard
            .shots
            .iter()
            .map(|s| UnitStatus::new(&s.shot_id, UnitKind::Shot))
            .collect();
        if sound.is_some() {
            units.push(UnitStatus::new(SOUND_UNIT_ID, UnitKind::Sound));
        }
        if cfg.run_check {
            units.push(UnitStatus::new(CHECK_UNIT_ID, UnitKind::Check));
        }
        let mut notes = Vec::new();
        if leftovers > 0 {
            notes.push(format!(
                "stopped {leftovers} leftover run(s) of an earlier production whose process had ended"
            ));
        }
        if prompt::extract_fixed_list(&style).is_none() {
            notes.push(
                "work/STYLE.md has no 'Must not change' fixed list; running without continuity locks"
                    .to_owned(),
            );
        }
        let production = Production {
            schema_version: PRODUCTION_SCHEMA_VERSION,
            production_id: ulid::Ulid::new().to_string(),
            slug: cfg.slug.clone(),
            state: ProductionState::Producing,
            pid: std::process::id(),
            pid_start_ticks: process_start_ticks(std::process::id()),
            started_at: now_ts(),
            finished_at: None,
            elapsed_ms: 0,
            engine: cfg.engine.as_str().to_owned(),
            model: cfg.model.clone(),
            jobs: cfg.jobs,
            round: 1,
            output: None,
            output_sha256: None,
            verdict: None,
            check_summary: None,
            anti_slideshow: None,
            error: None,
            notes,
            phases: Vec::new(),
            units,
        };
        let shared = Arc::new(Shared {
            prod: Mutex::new(production),
            path: cfg.project_dir.join(PRODUCTION_REL),
            t0: Instant::now(),
            unit_t0: Mutex::new(HashMap::new()),
            write_error: Mutex::new(None),
        });
        shared.update(|_| {});
        if let Some(err) = shared.write_failure() {
            return Err(ProduceError::Invalid(format!("{err}; nothing was started")));
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let runner = Arc::new(EngineRunner::new());
        let ctx = Arc::new(Ctx {
            guard,
            cfg,
            unit_timeout,
            storyboard,
            style,
            sound,
            brief,
            shared: Arc::clone(&shared),
            runner: Arc::clone(&runner),
            cancel: Arc::clone(&cancel),
            stop_siblings: AtomicBool::new(false),
        });
        let thread = thread::Builder::new()
            .name("vh-produce".to_owned())
            .spawn(move || orchestrate(&ctx, lock_guard))?;
        Ok(Self {
            shared,
            cancel,
            runner,
            thread: Some(thread),
        })
    }

    /// Current progress, the same content as `work/production.json`.
    pub fn snapshot(&self) -> Production {
        self.shared.snapshot()
    }

    /// Stops every run (process-group cancel) and launches nothing new.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.runner.cancel_all();
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Blocks until the production ends and returns its final state.
    pub fn wait(mut self) -> Production {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.shared.snapshot()
    }
}

/// Why a production stopped early.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stop {
    Cancelled,
    EnvBroken(String),
    Failed(String),
}

fn orchestrate(ctx: &Arc<Ctx>, lock_guard: LockGuard) {
    let mut end = orchestrate_rounds(ctx);
    if let Some(err) = ctx.shared.write_failure() {
        ctx.runner.cancel_all();
        end = Err(Stop::Failed(err));
    }
    if ctx.cancel_requested() {
        ctx.runner.cancel_all();
    }
    ctx.shared.update(|p| {
        match &end {
            Ok(()) => p.state = ProductionState::Done,
            Err(Stop::Cancelled) => p.state = ProductionState::Cancelled,
            Err(Stop::EnvBroken(msg)) => {
                p.state = ProductionState::EnvBroken;
                p.error = Some(msg.clone());
            }
            Err(Stop::Failed(msg)) => {
                p.state = ProductionState::Failed;
                p.error = Some(msg.clone());
            }
        }
        let reason = match &end {
            Ok(()) => "not run".to_owned(),
            Err(Stop::Cancelled) => "cancelled".to_owned(),
            Err(Stop::EnvBroken(_)) => "not run: environment broken".to_owned(),
            Err(Stop::Failed(_)) => "not run: production failed".to_owned(),
        };
        for u in &mut p.units {
            if matches!(
                u.state,
                UnitState::Queued | UnitState::Running | UnitState::Checking
            ) {
                u.state = UnitState::Cancelled;
                if u.error.is_none() {
                    u.error = Some(reason.clone());
                }
            }
        }
        p.finished_at = Some(now_ts());
    });
    let _ = fs::remove_file(ctx.cfg.project_dir.join("work").join(CANCEL_FILE));
    drop(lock_guard);
}

fn record_phase(ctx: &Ctx, round: u32, phase: &str, t: Instant) {
    ctx.shared.update(|p| {
        p.phases.push(PhaseRecord {
            round,
            phase: phase.to_owned(),
            elapsed_ms: ms_since(t),
        });
    });
}

fn orchestrate_rounds(ctx: &Arc<Ctx>) -> Result<(), Stop> {
    let mut fixes: BTreeMap<String, String> = ctx
        .cfg
        .fixes
        .iter()
        .map(|(id, note)| (id.clone(), note.trim().to_owned()))
        .collect();
    for round in 1..=MAX_ROUNDS {
        ctx.shared.update(|p| {
            p.round = round;
            p.state = ProductionState::Producing;
        });
        let t = Instant::now();
        let jobs = plan_jobs(ctx, round, &fixes)?;
        run_units(ctx, jobs, &fixes, run_job)?;
        record_phase(ctx, round, "shots", t);
        if let Some(err) = ctx.shared.write_failure() {
            return Err(Stop::Failed(err));
        }
        if ctx.cancel_requested() {
            return Err(Stop::Cancelled);
        }

        ctx.shared.update(|p| p.state = ProductionState::Assembling);
        let t = Instant::now();
        let plated = assemble_and_render(ctx)?;
        record_phase(ctx, round, "assemble", t);
        if let Some(err) = ctx.shared.write_failure() {
            return Err(Stop::Failed(err));
        }
        if ctx.cancel_requested() {
            return Err(Stop::Cancelled);
        }
        if !ctx.cfg.run_check {
            ctx.shared
                .update(|p| p.notes.push("final check skipped (--no-check)".to_owned()));
            return plated.publish(ctx);
        }

        ctx.shared.update(|p| p.state = ProductionState::Checking);
        let t = Instant::now();
        let report = run_final_check(ctx, round, &plated, make_check_sheets)?;
        record_phase(ctx, round, "check", t);
        ctx.shared.update(|p| {
            p.verdict = Some(report.verdict.clone());
            p.check_summary = Some(report.summary.clone());
        });
        if report.verdict == "ship" {
            return plated.publish(ctx);
        }
        if report.verdict == "blocked" {
            ctx.shared.update(|p| {
                p.notes.push(format!(
                    "Review blocked. Human decision needed. {}",
                    report.summary
                ));
            });
            return plated.publish(ctx);
        }
        fixes = revision_fixes(&report);
        if round == MAX_ROUNDS || fixes.is_empty() {
            ctx.shared.update(|p| {
                p.notes.push(
                    "final check still asks for changes; the person decides what happens next"
                        .to_owned(),
                );
            });
            return plated.publish(ctx);
        }
        // Retain the reviewed first cut without replacing the user's finished film.
        archive_output(&ctx.cfg.project_dir, Path::new(&plated.out_rel)).map_err(Stop::Failed)?;
        ctx.shared.unit(CHECK_UNIT_ID, |u| {
            u.state = UnitState::Queued;
            u.error = None;
        });
    }
    Ok(())
}

/// One unit attempt waiting to run.
#[derive(Debug, Clone)]
struct Job {
    id: String,
    kind: UnitKind,
    attempt: u32,
    retry_error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheRecord {
    input_hash: String,
    output: String,
    output_sha256: String,
    #[serde(default)]
    overlay: Option<String>,
    overlay_sha256: Option<String>,
}

fn unit_dir_rel(id: &str) -> String {
    format!("work/shots/{id}")
}

fn shot_card(ctx: &Ctx, shot: &StoryboardShot) -> StationCard {
    load_station_card(&ctx.cfg.vault_root, &station_names_for_shot(shot))
}

fn sound_card(ctx: &Ctx) -> StationCard {
    load_station_card(&ctx.cfg.vault_root, &["sound".to_owned()])
}

fn card_fingerprint(card: &StationCard) -> String {
    card.text.as_deref().map_or_else(
        || format!("missing:{}", card.name),
        |t| sha256_hex(t.as_bytes()),
    )
}

fn shot_input_hash(ctx: &Ctx, shot: &StoryboardShot, card: &StationCard) -> String {
    let mut clean = shot.clone();
    clean.rendered_clip_path = None;
    let shot_json = serde_json::to_string(&clean).unwrap_or_default();
    let carrier = shot
        .carrier_source_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || "none".to_owned(),
            |rel| {
                let path = ctx.cfg.project_dir.join(rel);
                match fs::symlink_metadata(&path) {
                    Ok(m) if m.is_file() => {
                        sha256_file_hex(&path).unwrap_or_else(|e| format!("unreadable:{e}"))
                    }
                    _ => format!("absent:{rel}"),
                }
            },
        );
    let sb = &ctx.storyboard;
    sha256_hex(
        format!(
            "vh-produce-shot-v1\nshot:{shot_json}\ncanvas:{}x{}@{}\nstyle:{}\ncarrier:{carrier}\ncard:{}",
            sb.width,
            sb.height,
            sb.fps,
            sha256_hex(ctx.style.as_bytes()),
            card_fingerprint(card)
        )
        .as_bytes(),
    )
}

fn sound_input_hash(ctx: &Ctx, card: &StationCard) -> String {
    let canonical = prompt::sound_prompt_with_timeout(
        &ctx.storyboard,
        &ctx.style,
        ctx.sound.as_deref().unwrap_or(""),
        card,
        None,
        None,
    );
    sha256_hex(format!("vh-produce-sound-v2\n{canonical}").as_bytes())
}

fn input_hash_for(ctx: &Ctx, id: &str) -> (String, StationCard) {
    if id == SOUND_UNIT_ID {
        let card = sound_card(ctx);
        (sound_input_hash(ctx, &card), card)
    } else if let Some(shot) = ctx.shot(id) {
        let card = shot_card(ctx, shot);
        (shot_input_hash(ctx, shot, &card), card)
    } else {
        (String::new(), StationCard {
            name: String::new(),
            found_rel: None,
            text: None,
        })
    }
}

/// Returns the cached record when the inputs match and the output is unchanged on disk.
fn cache_hit(ctx: &Ctx, id: &str, input_hash: &str) -> Option<CacheRecord> {
    let dir_rel = unit_dir_rel(id);
    let path = ctx.cfg.project_dir.join(&dir_rel).join(CACHE_FILE);
    let text = read_optional_small_file(&path, 64 * 1024).ok()??;
    let rec: CacheRecord = serde_json::from_str(&text).ok()?;
    if rec.input_hash != input_hash {
        return None;
    }
    let out = confine_agent_path(&ctx.cfg.project_dir, &dir_rel, &rec.output).ok()?;
    if sha256_file_hex(&out).ok()? != rec.output_sha256 {
        return None;
    }
    if let Some(ov) = &rec.overlay {
        let path = confine_agent_path(&ctx.cfg.project_dir, &dir_rel, ov).ok()?;
        if sha256_file_hex(&path).ok()? != *rec.overlay_sha256.as_ref()? {
            return None;
        }
    }
    Some(rec)
}

fn note_station_card(ctx: &Ctx, id: &str, card: &StationCard) {
    let found = card.found_rel.clone();
    let note = found.is_none().then(|| {
        format!(
            "{id}: no station card at Stations/{}.md; the prompt says so",
            card.name
        )
    });
    ctx.shared.update(|p| {
        if let Some(u) = p.unit_mut(id) {
            u.station_card = found;
        }
        if let Some(n) = note
            && !p.notes.contains(&n)
        {
            p.notes.push(n);
        }
    });
}

fn plan_jobs(ctx: &Ctx, round: u32, fixes: &BTreeMap<String, String>) -> Result<Vec<Job>, Stop> {
    let new_job = |id: &str, kind| Job {
        id: id.to_owned(),
        kind,
        attempt: 1,
        retry_error: None,
    };
    let mut jobs = Vec::new();
    if round > 1 {
        for id in fixes.keys() {
            let kind = if id == SOUND_UNIT_ID {
                UnitKind::Sound
            } else {
                UnitKind::Shot
            };
            jobs.push(new_job(id, kind));
        }
    } else {
        for shot in &ctx.storyboard.shots {
            let id = shot.shot_id.as_str();
            let forced = ctx.cfg.only.iter().any(|o| o == id) || fixes.contains_key(id);
            if !forced {
                let (hash, card) = input_hash_for(ctx, id);
                note_station_card(ctx, id, &card);
                if let Some(rec) = cache_hit(ctx, id, &hash) {
                    ctx.shared.unit(id, |u| {
                        u.state = UnitState::Cached;
                        u.output = Some(rec.output);
                        u.overlay = rec.overlay;
                    });
                    continue;
                }
                if !ctx.cfg.only.is_empty() {
                    return Err(Stop::Failed(format!(
                        "{id} has no good result to reuse; add it to --only or run without --only"
                    )));
                }
            }
            jobs.push(new_job(id, UnitKind::Shot));
        }
        if ctx.sound.is_some() {
            let (hash, card) = input_hash_for(ctx, SOUND_UNIT_ID);
            note_station_card(ctx, SOUND_UNIT_ID, &card);
            let cached = if fixes.contains_key(SOUND_UNIT_ID) {
                None
            } else {
                cache_hit(ctx, SOUND_UNIT_ID, &hash)
            };
            if let Some(rec) = cached {
                ctx.shared.unit(SOUND_UNIT_ID, |u| {
                    u.state = UnitState::Cached;
                    u.output = Some(rec.output);
                });
            } else {
                jobs.push(new_job(SOUND_UNIT_ID, UnitKind::Sound));
            }
        }
    }
    Ok(jobs)
}

/// What one unit attempt ended with.
#[derive(Debug)]
enum JobResult {
    Ok,
    Terminal(String),
    Failed(String),
    EnvBroken(String),
    Cancelled,
}

struct Outcome {
    job: Job,
    result: JobResult,
}

/// Runs every job: shots longest first with at most `jobs` at once, the sound run beside them.
fn run_units(
    ctx: &Arc<Ctx>,
    jobs: Vec<Job>,
    fixes: &BTreeMap<String, String>,
    worker: fn(&Ctx, &Job, Option<&str>) -> JobResult,
) -> Result<(), Stop> {
    let duration_of = |id: &str| ctx.shot(id).map_or(0, |s| s.duration_ms);
    let (mut sound_jobs, mut shot_jobs): (Vec<Job>, Vec<Job>) =
        jobs.into_iter().partition(|j| j.kind == UnitKind::Sound);
    shot_jobs.sort_by_key(|j| std::cmp::Reverse(duration_of(&j.id)));
    let mut queue: VecDeque<Job> = shot_jobs.into();
    for job in queue.iter().chain(sound_jobs.iter()) {
        let fix = fixes.get(&job.id).cloned();
        ctx.shared.unit(&job.id, |u| {
            u.state = UnitState::Queued;
            u.error = None;
            u.fix = fix;
        });
    }

    let (tx, rx) = mpsc::channel::<Outcome>();
    let mut active_shots = 0usize;
    let mut active_total = 0usize;
    let mut stop: Option<Stop> = None;
    let mut failures: Vec<String> = Vec::new();
    let mut all_failures_retried = true;
    let mut last_beat = Instant::now();

    let launch = |job: Job, tx: &mpsc::Sender<Outcome>| {
        let ctx = Arc::clone(ctx);
        let tx = tx.clone();
        let fix = fixes.get(&job.id).cloned();
        let name = format!("vh-produce-{}", job.id);
        let spawned = thread::Builder::new().name(name).spawn({
            let tx = tx.clone();
            let job = job.clone();
            move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    worker(&ctx, &job, fix.as_deref())
                }))
                .unwrap_or_else(|_| JobResult::EnvBroken("worker panicked".to_owned()));
                let _ = tx.send(Outcome { job, result });
            }
        });
        if let Err(err) = spawned {
            let _ = tx.send(Outcome {
                job,
                result: JobResult::EnvBroken(format!("could not start a worker thread: {err}")),
            });
        }
    };

    if let Some(job) = sound_jobs.pop() {
        launch(job, &tx);
        active_total += 1;
    }

    loop {
        if stop.is_none()
            && let Some(err) = ctx.shared.write_failure()
        {
            stop = Some(Stop::Failed(err));
            ctx.runner.cancel_all();
        }
        if ctx.cancel_requested() {
            if stop.is_none() {
                stop = Some(Stop::Cancelled);
            }
            ctx.runner.cancel_all();
        }
        while stop.is_none() && active_shots < ctx.cfg.jobs {
            let Some(job) = queue.pop_front() else {
                break;
            };
            launch(job, &tx);
            active_shots += 1;
            active_total += 1;
        }
        if active_total == 0 && (queue.is_empty() || stop.is_some()) {
            break;
        }
        match rx.recv_timeout(POLL) {
            Ok(Outcome { job, result }) => {
                active_total = active_total.saturating_sub(1);
                if job.kind == UnitKind::Shot {
                    active_shots = active_shots.saturating_sub(1);
                }
                match result {
                    JobResult::Ok => {}
                    JobResult::Cancelled => {
                        if stop.is_none() {
                            stop = Some(Stop::Cancelled);
                        }
                    }
                    JobResult::Terminal(msg) => {
                        all_failures_retried &= job.attempt > 1;
                        failures.push(format!("{}: {msg}", job.id));
                    }
                    JobResult::EnvBroken(msg) => {
                        ctx.shared.unit(&job.id, |u| {
                            u.state = UnitState::EnvBroken;
                            u.error = Some(msg.clone());
                            u.process = None;
                        });
                        let msg = format!("{}: {msg}", job.id);
                        if stop.is_none() {
                            // Workers still preparing a spawn are invisible to cancel_all.
                            ctx.stop_siblings.store(true, Ordering::SeqCst);
                            ctx.runner.cancel_all();
                            stop = Some(Stop::EnvBroken(msg));
                        }
                    }
                    JobResult::Failed(err) => {
                        if job.attempt < MAX_ATTEMPTS && stop.is_none() {
                            ctx.shared.unit(&job.id, |u| u.state = UnitState::Queued);
                            let retry = Job {
                                attempt: job.attempt + 1,
                                retry_error: Some(err),
                                ..job
                            };
                            if retry.kind == UnitKind::Sound {
                                launch(retry, &tx);
                                active_total += 1;
                            } else {
                                queue.push_front(retry);
                            }
                        } else {
                            failures.push(format!("{}: {err}", job.id));
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if last_beat.elapsed() >= HEARTBEAT {
                    ctx.shared.update(|_| {});
                    last_beat = Instant::now();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    // All workers have reported. A later batch can reuse this context.
    ctx.stop_siblings.store(false, Ordering::SeqCst);
    let reason = match &stop {
        Some(Stop::Cancelled) => "cancelled before it started",
        Some(Stop::EnvBroken(_)) => "not started: another run reported a broken environment",
        _ => "not started",
    };
    for job in queue {
        ctx.shared.unit(&job.id, |u| {
            u.state = UnitState::Cancelled;
            u.error = Some(reason.to_owned());
        });
    }
    if let Some(stop) = stop {
        return Err(stop);
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(Stop::Failed(format!(
            "{} unit(s) failed{}: {}",
            failures.len(),
            if all_failures_retried { " after retry" } else { "" },
            failures.join(" | ")
        )))
    }
}

/// What a finished engine run reported.
#[derive(Debug, Default)]
struct RunEnd {
    exit_code: Option<i32>,
    error: Option<String>,
    input_tokens: u64,
    output_tokens: u64,
    duration_ms: u64,
    cancelled: bool,
    timed_out: bool,
}

fn format_timeout(d: Duration) -> String {
    if d.subsec_millis() == 0 {
        format!("{} s", d.as_secs())
    } else {
        format!("{:.1} s", d.as_secs_f64())
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push_str("...");
    }
    out
}

/// Follows a run until its process has exited, updating `last_step` and keeping the token
/// numbers of this run. Each run is a fresh session, so the last usage report is this run's.
fn drive_run(ctx: &Ctx, unit_id: &str, handle: &RunHandle) -> RunEnd {
    let mut end = RunEnd::default();
    let started = Instant::now();
    let mut cancel_sent = false;
    let mut timed_out = false;
    loop {
        if !cancel_sent && ctx.cancel_requested() {
            handle.cancel();
            cancel_sent = true;
        } else if !cancel_sent && !timed_out && started.elapsed() >= ctx.unit_timeout {
            handle.cancel();
            timed_out = true;
        }
        match handle.rx.recv_timeout(POLL) {
            Ok(StreamEvent::ToolStep { record, .. }) => {
                let step = truncate_chars(format!("{} {}", record.name, record.summary).trim(), 160);
                ctx.shared.unit(unit_id, |u| u.last_step = Some(step));
            }
            Ok(StreamEvent::Usage {
                input_tokens,
                output_tokens,
            }) => {
                end.input_tokens = input_tokens;
                end.output_tokens = output_tokens;
            }
            Ok(StreamEvent::Finished {
                exit_code,
                error,
                duration_ms,
                ..
            }) => {
                end.exit_code = Some(exit_code);
                end.error = error;
                end.duration_ms = duration_ms;
                break;
            }
            Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                end.error = Some("engine stream closed without a finish event".to_owned());
                break;
            }
        }
    }
    if end.duration_ms == 0 {
        end.duration_ms = ms_since(started);
    }
    end.timed_out = timed_out && !cancel_sent;
    end.cancelled = cancel_sent || (!timed_out && ctx.cancel.load(Ordering::SeqCst));
    end
}

fn begin_unit(ctx: &Ctx, id: &str, attempt: u32, step: &str) -> String {
    let started_at = now_ts();
    lock(&ctx.shared.unit_t0).insert(id.to_owned(), Instant::now());
    let ts = started_at.clone();
    let step = step.to_owned();
    ctx.shared.unit(id, |u| {
        u.state = UnitState::Running;
        u.attempt = attempt;
        u.started_at = Some(ts);
        u.elapsed_ms = 0;
        u.last_step = Some(step);
        u.error = None;
    });
    started_at
}

/// Records the run's process group and start time in `work/production.json`.
fn mark_process(ctx: &Ctx, id: &str, handle: &RunHandle) {
    let mark = handle.process_group().and_then(|pgid| {
        process_start_ticks(pgid).map(|start_ticks| model::ProcessMark { pgid, start_ticks })
    });
    ctx.shared.unit(id, |u| u.process = mark);
}

fn finish_unit(
    ctx: &Ctx,
    id: &str,
    run: RunRecord,
    state: UnitState,
    outputs: Option<(String, Option<String>)>,
) {
    let elapsed = lock(&ctx.shared.unit_t0).get(id).map(|t| ms_since(*t));
    ctx.shared.unit(id, |u| {
        u.state = state;
        u.process = None;
        u.error.clone_from(&run.error);
        if let Some(ms) = elapsed {
            u.elapsed_ms = ms;
        }
        if let Some((out, ov)) = outputs {
            u.output = Some(out);
            u.overlay = ov;
        }
        u.runs.push(run);
    });
}

fn verify_agent_output(
    ctx: &Ctx,
    job: &Job,
    dir_rel: &str,
    res: &AgentResult,
) -> Result<(String, Option<String>, Vec<String>), String> {
    let project = &ctx.cfg.project_dir;
    if job.kind == UnitKind::Sound {
        let audio = res
            .audio
            .as_deref()
            .ok_or_else(|| "result.json says ok but names no \"audio\" file".to_owned())?;
        let path = confine_agent_path(project, dir_rel, audio)?;
        let facts = verify::measure_audio_cancelable(&path, &|| ctx.cancel_requested())?;
        let expected_ms = prompt::produced_length_ms(&ctx.storyboard);
        let notes = check_audio_facts(&facts, expected_ms)?;
        return Ok((audio.trim().to_owned(), None, notes));
    }
    let shot = ctx
        .shot(&job.id)
        .ok_or_else(|| format!("{} is not in the storyboard", job.id))?;
    let clip = res
        .clip
        .as_deref()
        .ok_or_else(|| "result.json says ok but names no \"clip\" file".to_owned())?;
    let path = confine_agent_path(project, dir_rel, clip)?;
    let facts = verify::measure_clip_cancelable(&path, &|| ctx.cancel_requested())?;
    let sb = &ctx.storyboard;
    check_clip_facts(&facts, sb.width, sb.height, sb.fps, shot.duration_ms)?;
    let overlay = match res.overlay.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(ov) => {
            let ov_path = confine_agent_path(project, dir_rel, ov)?;
            vh_media::verify_full_decode_cancelable(&ov_path, &|| ctx.cancel_requested())
                .map_err(|e| format!("overlay '{ov}' does not decode: {e}"))?;
            Some(ov.to_owned())
        }
        None => None,
    };
    Ok((clip.trim().to_owned(), overlay, Vec::new()))
}

type UnitFiles = HashMap<PathBuf, (u64, Option<std::time::SystemTime>)>;

fn unit_files(root: &Path) -> UnitFiles {
    let mut files = UnitFiles::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let path = entry.path();
            if meta.is_dir() {
                dirs.push(path);
            } else if meta.is_file() && meta.len() > 0 && path != root.join("result.json") {
                files.insert(path, (meta.len(), meta.modified().ok()));
            }
        }
    }
    files
}

// Snapshot after prompt creation. Deletions and unchanged prior renders do not count.
fn timeout_result(dir: &Path, before: &UnitFiles, msg: String) -> JobResult {
    if read_small_file(&dir.join("result.json"), MAX_SMALL_FILE_BYTES)
        .is_ok_and(|text| !text.trim().is_empty())
        || unit_files(dir).iter().any(|(path, stamp)| before.get(path) != Some(stamp))
    {
        JobResult::Failed(msg)
    } else {
        JobResult::Terminal(msg)
    }
}

/// One attempt of a shot or sound unit: prompt, run, then code checks the result itself.
fn run_job(ctx: &Ctx, job: &Job, fix: Option<&str>) -> JobResult {
    let id = job.id.as_str();
    let dir_rel = unit_dir_rel(id);
    let started_at = begin_unit(ctx, id, job.attempt, "starting engine");
    let mut run = RunRecord {
        round: lock(&ctx.shared.prod).round,
        attempt: job.attempt,
        started_at,
        duration_ms: 0,
        exit_code: None,
        input_tokens: 0,
        output_tokens: 0,
        outcome: UnitState::Running,
        error: None,
    };
    let fail = |mut run: RunRecord, state: UnitState, msg: String| {
        run.outcome = state;
        run.error = Some(msg.clone());
        finish_unit(ctx, id, run, state, None);
        match state {
            UnitState::EnvBroken => JobResult::EnvBroken(msg),
            UnitState::Cancelled => JobResult::Cancelled,
            _ => JobResult::Failed(msg),
        }
    };

    let unit_dir = match ensure_plain_dir(&ctx.cfg.project_dir, Path::new(&dir_rel)) {
        Ok(dir) => dir,
        Err(e) => return fail(run, UnitState::Failed, format!("unit folder: {e}")),
    };
    let result_path = unit_dir.join("result.json");
    if fs::symlink_metadata(&result_path).is_ok()
        && let Err(e) = fs::remove_file(&result_path)
    {
        return fail(run, UnitState::Failed, format!("could not clear old result.json: {e}"));
    }

    let (input_hash, card) = input_hash_for(ctx, id);
    note_station_card(ctx, id, &card);
    let mut fix_text = Vec::new();
    if let Some(f) = fix {
        fix_text.push(format!("Final check: {f}"));
    }
    if let Some(e) = &job.retry_error {
        fix_text.push(format!("Code check of attempt {}: {e}", job.attempt - 1));
    }
    let fix_joined = (!fix_text.is_empty()).then(|| fix_text.join("\n"));
    let prompt = if job.kind == UnitKind::Sound {
        prompt::sound_prompt_with_timeout(
            &ctx.storyboard,
            &ctx.style,
            ctx.sound.as_deref().unwrap_or(""),
            &card,
            fix_joined.as_deref(),
            Some(ctx.unit_timeout),
        )
    } else {
        let Some(shot) = ctx.shot(id) else {
            return fail(
                run,
                UnitState::Failed,
                format!("{id} is not in the storyboard"),
            );
        };
        prompt::shot_prompt_with_timeout(
            &ctx.storyboard,
            shot,
            &ctx.style,
            &card,
            fix_joined.as_deref(),
            Some(ctx.unit_timeout),
        )
    };
    let _ = write_atomic(&unit_dir.join("prompt.md"), prompt.as_bytes());

    if ctx.cancel_requested() {
        return fail(run, UnitState::Cancelled, "cancelled".to_owned());
    }
    let before = unit_files(&unit_dir);
    let req = ctx.run_request(prompt, ExecutionMode::Auto);
    let handle = match ctx.runner.spawn(&req) {
        Ok(h) => h,
        Err(e) => {
            return fail(
                run,
                UnitState::EnvBroken,
                format!("could not start {}: {e}", ctx.cfg.engine.as_str()),
            );
        }
    };
    mark_process(ctx, id, &handle);
    let end = drive_run(ctx, id, &handle);
    drop(handle);
    run.exit_code = end.exit_code;
    run.duration_ms = end.duration_ms;
    run.input_tokens = end.input_tokens;
    run.output_tokens = end.output_tokens;
    if end.cancelled {
        return fail(run, UnitState::Cancelled, "cancelled".to_owned());
    }
    if end.timed_out {
        let limit = format_timeout(ctx.unit_timeout);
        let msg = format!("agent timed out after {limit}; its process group was stopped");
        run.outcome = UnitState::Failed;
        run.error = Some(msg.clone());
        finish_unit(ctx, id, run, UnitState::Failed, None);
        return timeout_result(&unit_dir, &before, msg);
    }

    let text = match read_optional_small_file(&result_path, MAX_SMALL_FILE_BYTES) {
        Ok(Some(text)) => text,
        Ok(None) => {
            let code = end
                .exit_code
                .map_or_else(|| "unknown".to_owned(), |c| c.to_string());
            let why = end
                .error
                .as_deref()
                .map(|e| format!(": {}", truncate_chars(e, 2_000)))
                .unwrap_or_default();
            return fail(
                run,
                UnitState::Failed,
                format!("the agent exited (code {code}) without writing {dir_rel}/result.json{why}"),
            );
        }
        Err(e) => return fail(run, UnitState::Failed, format!("result.json: {e}")),
    };
    let res: AgentResult = match serde_json::from_str(&text) {
        Ok(r) => r,
        Err(e) => return fail(run, UnitState::Failed, format!("result.json is not valid: {e}")),
    };
    match res.status.trim() {
        "ok" => {}
        "env_broken" => {
            return fail(
                run,
                UnitState::EnvBroken,
                format!("agent reported a broken environment: {}", res.notes.trim()),
            );
        }
        "failed" => {
            return fail(
                run,
                UnitState::Failed,
                format!("agent reported failure: {}", res.notes.trim()),
            );
        }
        other => {
            return fail(
                run,
                UnitState::Failed,
                format!("result.json status '{other}' is not ok, failed or env_broken"),
            );
        }
    }

    ctx.shared.unit(id, |u| {
        u.state = UnitState::Checking;
        u.last_step = Some("code is checking the file".to_owned());
    });
    let (output, overlay, check_notes) = match verify_agent_output(ctx, job, &dir_rel, &res) {
        Ok(v) => v,
        Err(_) if ctx.cancel_requested() => {
            return fail(run, UnitState::Cancelled, "cancelled".to_owned());
        }
        Err(e) => return fail(run, UnitState::Failed, format!("code check: {e}")),
    };
    if !check_notes.is_empty() {
        ctx.shared.update(|p| {
            if let Some(u) = p.unit_mut(id) {
                for note in &check_notes {
                    if !u.notes.contains(note) {
                        u.notes.push(note.clone());
                    }
                }
            }
            for note in &check_notes {
                let tagged = format!("{id}: {note}");
                if !p.notes.contains(&tagged) {
                    p.notes.push(tagged);
                }
            }
        });
    }
    if let Ok(out_abs) = confine_agent_path(&ctx.cfg.project_dir, &dir_rel, &output)
        && let Ok(sha) = sha256_file_hex(&out_abs)
    {
        let rec = CacheRecord {
            input_hash,
            output: output.clone(),
            output_sha256: sha,
            overlay: overlay.clone(),
            overlay_sha256: overlay.as_ref().and_then(|ov| {
                let path = confine_agent_path(&ctx.cfg.project_dir, &dir_rel, ov).ok()?;
                sha256_file_hex(&path).ok()
            }),
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(&rec) {
            let _ = write_atomic(&unit_dir.join(CACHE_FILE), &bytes);
        }
    }
    if let Some(code) = run.exit_code.filter(|c| *c != 0) {
        let note = format!(
            "attempt {}: the agent exited with code {code} after writing its result; the file passed every code check, so it is kept",
            job.attempt
        );
        ctx.shared.unit(id, |u| u.notes.push(note));
    }
    run.outcome = UnitState::Ok;
    finish_unit(ctx, id, run, UnitState::Ok, Some((output, overlay)));
    JobResult::Ok
}

/// Keep a hard link to the previous cut while its public path stays readable.
fn archive_output(project: &Path, out_rel: &Path) -> Result<Option<PathBuf>, String> {
    let out_abs = project.join(out_rel);
    match fs::symlink_metadata(&out_abs) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(m) if !m.is_file() => Err(format!("{} is not a regular file", out_rel.display())),
        Ok(_) => {
            let parent = out_rel.parent().unwrap_or_else(|| Path::new(""));
            let aside_dir = ensure_plain_dir(project, &parent.join(".superseded"))?;
            let stem = out_rel.file_stem().unwrap_or_default().to_string_lossy();
            let dest = aside_dir.join(format!("{stem}-{}.mp4", ulid::Ulid::new()));
            fs::hard_link(out_abs, &dest)
                .map_err(|e| format!("could not archive old output: {e}"))?;
            Ok(Some(dest))
        }
    }
}

/// Code plates the dish: storyboard onto the timeline, the sound master under it, then render.
/// Where one beat landed in the rendered cut.
#[derive(Debug, Clone)]
struct PlacedBeat {
    shot_id: String,
    start_ms: u64,
    duration_ms: u64,
    /// Overlap with the previous beat (0 for a hard cut).
    transition_ms: u64,
}

/// What code plated: the cut and where every beat sits in it.
struct Plated {
    duration_ms: u64,
    history: TimelineHistory,
    prior_timeline: Option<String>,
    out_rel: String,
    out_abs: PathBuf,
    sha: String,
    beats: Vec<PlacedBeat>,
}

impl Drop for Plated {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.out_abs);
    }
}

impl Plated {
    fn publish(mut self, ctx: &Ctx) -> Result<(), Stop> {
        let project = &ctx.cfg.project_dir;
        let dest = ConfinedPath::new(project, &ctx.cfg.out_rel)
            .map_err(|e| Stop::Failed(format!("--out: {e}")))?;
        let current = vh_timeline::read_timeline_json(project)
            .map_err(|e| e.to_string())
            .map_err(Stop::Failed)?;
        if current != self.prior_timeline {
            return Err(Stop::Failed(
                "timeline changed during production".to_owned(),
            ));
        }
        if let Some(err) = ctx.shared.write_failure() {
            return Err(Stop::Failed(err));
        }
        // Commit point. From here finish both replacements, even if a late stop arrives.
        if ctx.cancel_requested() {
            return Err(Stop::Cancelled);
        }
        let prior = archive_output(project, &ctx.cfg.out_rel).map_err(Stop::Failed)?;
        fs::rename(&self.out_abs, dest.as_path()).map_err(|e| Stop::Failed(e.to_string()))?;
        if let Err(err) = save_prepared_timeline(project, &mut self.history) {
            let restored = match prior {
                Some(path) => fs::rename(path, dest.as_path()),
                None => fs::remove_file(dest.as_path()),
            };
            if let Err(e) = restored {
                return Err(Stop::Failed(format!(
                    "timeline: {err}, restoring film: {e}"
                )));
            }
            return Err(Stop::Failed(err.to_string()));
        }
        ctx.shared.update(|p| {
            p.output = Some(ctx.cfg.out_rel.to_string_lossy().into_owned());
            p.output_sha256 = Some(self.sha.clone());
        });
        Ok(())
    }
}

fn assemble_and_render(ctx: &Ctx) -> Result<Plated, Stop> {
    if ctx.cancel_requested() {
        return Err(Stop::Cancelled);
    }
    let project = &ctx.cfg.project_dir;
    let prod = ctx.shared.snapshot();
    let mut sb = ctx.storyboard.clone();
    for shot in &mut sb.shots {
        let unit = prod
            .unit(&shot.shot_id)
            .filter(|u| u.state.is_good())
            .ok_or_else(|| Stop::Failed(format!("{} has no good clip", shot.shot_id)))?;
        shot.rendered_clip_path.clone_from(&unit.output);
        if unit.overlay.is_some() {
            shot.alpha_overlay_path.clone_from(&unit.overlay);
        }
    }
    let opts = StoryboardAssemblyOptions {
        render_out_rel: None,
        actor: "produce".to_owned(),
        ..StoryboardAssemblyOptions::default()
    };
    let prior_timeline = vh_timeline::read_timeline_json(project)
        .map_err(|e| e.to_string())
        .map_err(Stop::Failed)?;
    let cancelled = || ctx.cancel_requested();
    let prepared = prepare_storyboard_timeline(project, &sb, &opts, &cancelled);
    if cancelled() {
        return Err(Stop::Cancelled);
    }
    let mut history = prepared.map_err(|e| Stop::Failed(format!("assembly failed: {e}")))?;
    let audio = prod
        .unit(SOUND_UNIT_ID)
        .filter(|u| u.state.is_good())
        .and_then(|u| u.output.clone());
    if let Some(audio_rel) = audio {
        let total = history.current.timeline.total_duration_ms();
        history
            .apply_ops(
                "produce",
                "Attach sound master",
                &[TimelineOp::AddAudioBed {
                    track: AudioTrackClip {
                        track_id: "produce-sound-master".to_owned(),
                        asset_path: PathBuf::from(audio_rel),
                        label: "Sound master".to_owned(),
                        start_ms: 0,
                        duration_ms: total,
                        gain_db: 0.0,
                        duck_under_voice: false,
                        muted: false,
                    },
                }],
            )
            .map_err(|e| Stop::Failed(format!("could not attach the sound master: {e}")))?;
    }

    let out_rel = ctx
        .cfg
        .out_rel
        .with_file_name(format!(".vh-production-{}.mp4", ulid::Ulid::new()));
    if let Some(parent) = out_rel.parent().filter(|p| !p.as_os_str().is_empty()) {
        ensure_plain_dir(project, parent).map_err(Stop::Failed)?;
    }
    let dest = ConfinedPath::new(project, &out_rel).map_err(|e| Stop::Failed(format!("--out: {e}")))?;
    let preset = if sb.height > sb.width {
        ExportPresetKind::VerticalShort9x16
    } else {
        ExportPresetKind::Youtube1080pFast
    };
    let export = ExportOptions {
        preset,
        use_nvenc: false,
        burn_captions_ass: None,
    };
    // Captions stay on the caption track (T1) in timeline.json; the render only burns them in
    // when asked.
    let mut render_tl = history.current.timeline.clone();
    if !ctx.cfg.burn_captions {
        if let Some(track) = render_tl.tracks.iter_mut().find(|t| t.track_id.eq_ignore_ascii_case("T1")) {
            track.visible = false;
        } else {
            let mut hidden = vh_timeline::TrackState::new("T1");
            hidden.visible = false;
            render_tl.tracks.push(hidden);
        }
    }
    if ctx.cancel_requested() {
        return Err(Stop::Cancelled);
    }
    let result = render_timeline_with_guard(
        &render_tl,
        project,
        &dest,
        &export,
        &ctx.guard,
        |_| {},
        &cancelled,
    );
    let (sha, probe) = match result {
        Ok(value) => value,
        Err(_) if cancelled() => return Err(Stop::Cancelled),
        Err(e) => return Err(Stop::Failed(format!("render failed: {e}"))),
    };
    let tl = &history.current.timeline;
    let beats = tl
        .video_clips
        .iter()
        .zip(sb.shots.iter())
        .enumerate()
        .map(|(idx, (clip, shot))| PlacedBeat {
            shot_id: shot.shot_id.clone(),
            start_ms: tl.clip_start_ms(idx),
            duration_ms: clip.effective_duration_ms(),
            transition_ms: if clip.transition_in == vh_timeline::TransitionKind::Cut {
                0
            } else {
                clip.transition_ms
            },
        })
        .collect();
    Ok(Plated {
        duration_ms: verify::master_duration_ms(&probe),
        history,
        prior_timeline,
        out_rel: out_rel.to_string_lossy().replace('\\', "/"),
        out_abs: dest.as_path().to_path_buf(),
        sha: sha.to_hex(),
        beats,
    })
}

/// Frames per sheet; about 12 stay readable in one image.
const FRAMES_PER_SHEET: usize = 12;
const SHEET_COLUMNS: usize = 4;

/// Frames the check needs to see.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FramePoint {
    shot_id: String,
    t_ms: u64,
    label: String,
    /// True on the opening frame of a shot, whose brightness code measures.
    opening: bool,
}

/// Mean luma at or below this share of the black-to-white range counts as near black.
const NEAR_BLACK_LUMA: f64 = 0.06;

/// For every shot: its opening frame (about two frames after its join, once any transition
/// has finished) and frames a quarter and three quarters in. In time order, labelled.
fn check_frame_points(beats: &[PlacedBeat], fps: u32) -> Vec<FramePoint> {
    let two_frames_ms = 2_000 / u64::from(fps.max(1));
    let mut points = Vec::new();
    for (idx, beat) in beats.iter().enumerate() {
        let opening = beat
            .start_ms
            .saturating_add(beat.transition_ms)
            .saturating_add(two_frames_ms)
            .min(beat.start_ms + beat.duration_ms / 4);
        let label = if idx == 0 {
            format!("{} opens", beat.shot_id)
        } else {
            format!("{} opens after {}", beat.shot_id, beats[idx - 1].shot_id)
        };
        points.push(FramePoint {
            shot_id: beat.shot_id.clone(),
            t_ms: opening,
            label,
            opening: true,
        });
        for frac in [1u64, 3] {
            points.push(FramePoint {
                shot_id: beat.shot_id.clone(),
                t_ms: beat.start_ms.saturating_add(beat.duration_ms * frac / 4),
                label: beat.shot_id.clone(),
                opening: false,
            });
        }
    }
    points.sort_by_key(|p| p.t_ms);
    points.dedup_by(|a, b| a.t_ms == b.t_ms && a.shot_id == b.shot_id);
    points
}

fn frame_luma(stdout: &[u8]) -> Option<f64> {
    let text = String::from_utf8_lossy(stdout);
    let yavg = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("lavfi.signalstats.YAVG="))?
        .trim()
        .parse::<f64>()
        .ok()?;
    // 8-bit limited range: black is 16, white is 235.
    Some(((yavg - 16.0) / 219.0).clamp(0.0, 1.0))
}

fn render_check_image(ctx: &Ctx, args: &[&std::ffi::OsStr]) -> Result<Option<Vec<u8>>, Stop> {
    if ctx.cancel_requested() {
        return Err(Stop::Cancelled);
    }
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-v", "error", "-y"])
        .args(args);
    match verify::run_command_cancelable(&mut cmd, || ctx.cancel_requested()) {
        Ok(o) => Ok(o.status.success().then_some(o.stdout)),
        Err(ref e) if e == "cancelled" => Err(Stop::Cancelled),
        Err(_) => Ok(None),
    }
}

/// Labelled thumbnail sheets and measurements for the read-only check.
#[derive(Debug)]
struct CheckInputs {
    sheets: Vec<String>,
    /// Openings measured near black: shot id, time in the cut, mean luma share.
    dark_openings: Vec<(String, u64, f64)>,
}

fn make_check_sheets(ctx: &Ctx, round: u32, plated: &Plated) -> Result<CheckInputs, Stop> {
    let project = &ctx.cfg.project_dir;
    let dir_rel = format!("work/check/r{round}");
    let points = check_frame_points(&plated.beats, ctx.storyboard.fps);
    render_sheets(project, &dir_rel, &plated.out_abs, &points, |args| {
        render_check_image(ctx, args)
    })
}

fn render_sheets(
    project: &Path,
    dir_rel: &str,
    video: &Path,
    points: &[FramePoint],
    mut render: impl FnMut(&[&std::ffi::OsStr]) -> Result<Option<Vec<u8>>, Stop>,
) -> Result<CheckInputs, Stop> {
    if points.is_empty() {
        return Err(Stop::Failed("no frame points".to_owned()));
    }
    let dir = ensure_plain_dir(project, Path::new(dir_rel)).map_err(Stop::Failed)?;
    // FFmpeg can exit successfully without writing a frame. Never reuse a stale file.
    let mut produce = |args: &[&std::ffi::OsStr], path: &Path| {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Stop::Failed(format!("{}: {e}", path.display()))),
        }
        Ok(render(args)?
            .filter(|_| fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)))
    };
    let mut dark_openings = Vec::new();
    for (index, point) in points.iter().enumerate() {
        let FramePoint { t_ms, label, .. } = point;
        let secs = (*t_ms as f64) / 1000.0;
        let text = format!("{label} at {secs:.3} s (thumbnail)");
        let frame = dir.join(format!("f-{:03}.png", index + 1));
        // Measure the unscaled frame before the label changes any pixels.
        let stats = if point.opening {
            "signalstats,metadata=print:key=lavfi.signalstats.YAVG:file=-,"
        } else {
            ""
        };
        let labelled = format!(
            "{stats}scale=480:-2,drawtext=text='{text}':x=10:y=10:fontsize=16:fontcolor=white:box=1:boxcolor=black@0.65:boxborderw=6"
        );
        let ss = format!("{secs:.3}");
        let with_label: &[&std::ffi::OsStr] = &[
            "-ss".as_ref(),
            ss.as_ref(),
            "-i".as_ref(),
            video.as_os_str(),
            "-frames:v".as_ref(),
            "1".as_ref(),
            "-vf".as_ref(),
            labelled.as_ref(),
            frame.as_os_str(),
        ];
        let stdout = match produce(with_label, &frame)? {
            Some(stdout) => stdout,
            None => produce(with_label, &frame)?.ok_or_else(|| {
                Stop::Failed(format!(
                    "missing labelled frame for {text} after two attempts"
                ))
            })?,
        };
        if point.opening
            && let Some(luma) = frame_luma(&stdout)
            && luma <= NEAR_BLACK_LUMA
        {
            dark_openings.push((point.shot_id.clone(), *t_ms, luma));
        }
    }
    let mut sheets = Vec::new();
    for (index, chunk) in points.chunks(FRAMES_PER_SHEET).enumerate() {
        let first = index * FRAMES_PER_SHEET + 1;
        let count = chunk.len();
        let rows = count.div_ceil(SHEET_COLUMNS);
        let cols = SHEET_COLUMNS.min(count);
        let sheet_rel = format!("{dir_rel}/sheet-{}.png", sheets.len() + 1);
        let pattern = dir.join("f-%03d.png");
        let start = first.to_string();
        let tile = format!("tile={cols}x{rows}:nb_frames={count}:padding=4:color=black");
        let sheet_abs = project.join(&sheet_rel);
        let ok = produce(
            &[
                "-framerate".as_ref(),
                "1".as_ref(),
                "-start_number".as_ref(),
                start.as_ref(),
                "-i".as_ref(),
                pattern.as_os_str(),
                "-vf".as_ref(),
                tile.as_ref(),
                "-frames:v".as_ref(),
                "1".as_ref(),
                sheet_abs.as_os_str(),
            ],
            &sheet_abs,
        )?;
        if ok.is_none() {
            return Err(Stop::Failed(format!(
                "missing {sheet_rel} for frames {first} through {}",
                first + count - 1
            )));
        }
        sheets.push(sheet_rel);
    }
    Ok(CheckInputs {
        sheets,
        dark_openings,
    })
}

fn blocked(reason: impl Into<String>) -> CheckReport {
    CheckReport {
        verdict: "blocked".to_owned(),
        summary: reason.into(),
        shots: Vec::new(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewResponse {
    verdict: String,
    summary: String,
    #[serde(default)]
    shots: Vec<Fix>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fix {
    shot_id: String,
    fix: String,
}

fn validate_review(ctx: &Ctx, response: &str) -> CheckReport {
    let Some(ReviewResponse {
        verdict,
        summary,
        shots,
    }) = verify::extract_json_object(response)
    else {
        return blocked("expected exactly one unambiguous verdict JSON object");
    };
    let mut report = CheckReport {
        verdict,
        summary,
        shots: shots
            .into_iter()
            .map(|f| ShotFix {
                shot_id: f.shot_id,
                fix: f.fix,
            })
            .collect(),
    };
    let reason = if report.summary.trim().is_empty() {
        "missing review summary"
    } else {
        match report.verdict.as_str() {
            "blocked" => return report,
            "ship" if report.shots.is_empty() => return report,
            "ship" => "ship contradicts the requested fixes",
            "revise" if report.shots.is_empty() => "no revision targets",
            "revise" => {
                for f in &report.shots {
                    if f.fix.trim().is_empty()
                        || (ctx.shot(&f.shot_id).is_none()
                            && !(f.shot_id == SOUND_UNIT_ID && ctx.sound.is_some()))
                    {
                        report.summary = format!(
                            "unknown target or empty fix for '{}'. {}",
                            f.shot_id, report.summary
                        );
                        "blocked".clone_into(&mut report.verdict);
                        break;
                    }
                }
                return report;
            }
            _ => "unknown verdict",
        }
    };
    report.summary = format!("{reason}. {}", report.summary);
    "blocked".clone_into(&mut report.verdict);
    report
}

fn revision_fixes(report: &CheckReport) -> BTreeMap<String, String> {
    let mut fixes = BTreeMap::<String, String>::new();
    if report.verdict == "revise" {
        for f in &report.shots {
            let text = fixes.entry(f.shot_id.clone()).or_default();
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&f.fix);
        }
    }
    fixes
}

fn record_verdict(ctx: &Ctx, report: &CheckReport, sha: &str, sheet: Option<&str>) {
    let Some(ledger_path) = &ctx.cfg.ledger_path else {
        return;
    };
    let note = (|| -> Result<(), String> {
        let slug = ProjectSlug::parse(&ctx.cfg.slug).map_err(|e| e.to_string())?;
        let mut ledger = vh_ledger::Ledger::open(ledger_path).map_err(|e| e.to_string())?;
        // The ledger has no blocked status. Revise keeps the human acceptance gate closed.
        let mut findings = vec![if report.verdict == "blocked" {
            format!("Review blocked. {}", report.summary)
        } else {
            report.summary.clone()
        }];
        findings.extend(report.shots.iter().map(|s| format!("{}: {}", s.shot_id, s.fix)));
        let verdict = CriticVerdict {
            reviewer_role: "final-check".to_owned(),
            status: CriticStatus::parse(&report.verdict).unwrap_or(CriticStatus::Revise),
            slop_flags: Vec::new(),
            findings,
            contact_sheet_path: sheet.map(str::to_owned),
            evaluated_at: now_ts(),
        };
        ledger
            .record_critic_verdict(&slug, sha.parse().ok(), &verdict)
            .map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = note {
        ctx.shared
            .update(|p| p.notes.push(format!("could not record the verdict in the ledger: {e}")));
    }
}

/// The one read-only check at the pass. Code writes `work/check.json` from its answer.
fn run_final_check(
    ctx: &Ctx,
    round: u32,
    plated: &Plated,
    prepare: impl FnOnce(&Ctx, u32, &Plated) -> Result<CheckInputs, Stop>,
) -> Result<CheckReport, Stop> {
    let out_abs = plated.out_abs.as_path();
    let started_at = begin_unit(ctx, CHECK_UNIT_ID, round, "measuring the cut");
    let mut run = RunRecord {
        round,
        attempt: 1,
        started_at,
        duration_ms: 0,
        exit_code: None,
        input_tokens: 0,
        output_tokens: 0,
        outcome: UnitState::Running,
        error: None,
    };
    let fail = |mut run: RunRecord, msg: String| {
        run.outcome = UnitState::Failed;
        run.error = Some(msg.clone());
        finish_unit(ctx, CHECK_UNIT_ID, run, UnitState::Failed, None);
        Stop::Failed(format!("final check: {msg}"))
    };

    let production = ctx.shared.snapshot();
    let mut shots = Vec::new();
    for shot in &ctx.storyboard.shots {
        let id = &shot.shot_id;
        let Some(unit) = production.unit(id) else {
            continue;
        };
        for output in unit.output.iter().chain(&unit.overlay) {
            let decodes = confine_agent_path(&ctx.cfg.project_dir, &unit_dir_rel(id), output)
                .is_ok_and(|path| {
                    vh_media::verify_full_decode_cancelable(&path, &|| ctx.cancel_requested())
                        .is_ok()
                });
            if ctx.cancel_requested() {
                finish_unit(ctx, CHECK_UNIT_ID, run, UnitState::Cancelled, None);
                return Err(Stop::Cancelled);
            }
            if !decodes {
                shots.push(ShotFix {
                    shot_id: id.clone(),
                    fix: "Re-render the shot and verify that its media decodes completely."
                        .to_owned(),
                });
                break;
            }
        }
    }
    if !shots.is_empty() {
        let report = CheckReport {
            verdict: "revise".to_owned(),
            summary: "Shot media failed to decode.".to_owned(),
            shots,
        };
        return finish_review(ctx, plated, run, report, None);
    }

    let CheckInputs {
        sheets,
        dark_openings,
    } = match prepare(ctx, round, plated) {
        Ok(v) => v,
        Err(Stop::Cancelled) => {
            run.outcome = UnitState::Cancelled;
            finish_unit(ctx, CHECK_UNIT_ID, run, UnitState::Cancelled, None);
            return Err(Stop::Cancelled);
        }
        Err(Stop::Failed(reason)) => {
            let report = blocked(format!("Incomplete review. {reason}"));
            return finish_review(ctx, plated, run, report, None);
        }
        Err(other) => return Err(other),
    };
    let Some((integrated_lufs, true_peak_dbtp)) =
        verify::measure_loudness_with_duration(out_abs, Some(plated.duration_ms), || ctx.cancel_requested())
    else {
        run.outcome = UnitState::Cancelled;
        finish_unit(ctx, CHECK_UNIT_ID, run, UnitState::Cancelled, None);
        return Err(Stop::Cancelled);
    };
    let anti_slideshow = vh_media::anti_slideshow::run_anti_slideshow_gate_with_duration(
        out_abs,
        &vh_media::anti_slideshow::AntiSlideshowConfig::default(),
        Some(plated.duration_ms),
    )
    .ok()
    .map(|r| AntiSlideshowSummary {
        pass: r.pass,
        longest_frozen_ms: r.longest_frozen_ms,
        static_frame_ratio: r.static_frame_ratio,
        frozen_segment_count: r.frozen_segment_count,
        failure_reasons: r.failure_reasons,
    });
    ctx.shared.update(|p| p.anti_slideshow.clone_from(&anti_slideshow));
    let has_sound = ctx
        .shared
        .snapshot()
        .unit(SOUND_UNIT_ID)
        .is_some_and(|u| u.state.is_good());
    let facts = prompt::CheckFacts {
        output_rel: plated.out_rel.clone(),
        sheets: sheets.clone(),
        frames_dir: None, // These are labelled thumbnails, not full-size frames.
        dark_openings,
        decodes: true,
        duration_ms: plated.duration_ms,
        planned_duration_ms: prompt::produced_length_ms(&ctx.storyboard),
        integrated_lufs,
        true_peak_dbtp,
        has_sound_master: has_sound,
        anti_slideshow,
    };
    let card = load_station_card(&ctx.cfg.vault_root, &["final-check".to_owned()]);
    note_station_card(ctx, CHECK_UNIT_ID, &card);
    let prompt = prompt::check_prompt_with_timeout(
        &ctx.storyboard,
        &ctx.style,
        ctx.brief.as_deref(),
        &card,
        &facts,
        Some(ctx.unit_timeout),
    );
    let check_dir = ensure_plain_dir(
        &ctx.cfg.project_dir,
        Path::new(&format!("work/check/r{round}")),
    )
    .ok();

    for check_attempt in 1..=MAX_CHECK_ATTEMPTS {
        if check_attempt > 1 {
            let started_at = begin_unit(
                ctx,
                CHECK_UNIT_ID,
                check_attempt,
                "retrying final check after parse or checker error",
            );
            run = RunRecord {
                round,
                attempt: check_attempt,
                started_at,
                duration_ms: 0,
                exit_code: None,
                input_tokens: 0,
                output_tokens: 0,
                outcome: UnitState::Running,
                error: None,
            };
        }
        if ctx.cancel_requested() {
            finish_unit(ctx, CHECK_UNIT_ID, run, UnitState::Cancelled, None);
            return Err(Stop::Cancelled);
        }
        ctx.shared.unit(CHECK_UNIT_ID, |u| {
            u.last_step = Some("starting engine".to_owned());
        });
        let request = ctx.verifier_request(prompt.clone(), |key| std::env::var(key).ok());
        let handle = match ctx.runner.spawn(&request) {
            Ok(h) => h,
            Err(e) => {
                let msg = format!("could not start {}: {e}", request.engine.as_str());
                run.outcome = UnitState::EnvBroken;
                run.error = Some(msg.clone());
                finish_unit(ctx, CHECK_UNIT_ID, run, UnitState::EnvBroken, None);
                return Err(Stop::EnvBroken(msg));
            }
        };
        mark_process(ctx, CHECK_UNIT_ID, &handle);
        let end = drive_run(ctx, CHECK_UNIT_ID, &handle);
        let response = handle.response_snapshot();
        drop(handle);
        if let Some(dir) = &check_dir {
            let _ = write_atomic(
                &dir.join(format!("response-attempt-{check_attempt}.txt")),
                response.as_bytes(),
            );
            let _ = write_atomic(&dir.join("response.txt"), response.as_bytes());
        }
        run.exit_code = end.exit_code;
        run.duration_ms = end.duration_ms;
        run.input_tokens = end.input_tokens;
        run.output_tokens = end.output_tokens;
        if end.cancelled {
            run.outcome = UnitState::Cancelled;
            finish_unit(ctx, CHECK_UNIT_ID, run, UnitState::Cancelled, None);
            return Err(Stop::Cancelled);
        }
        if end.timed_out {
            let limit = format_timeout(ctx.unit_timeout);
            return Err(fail(
                run,
                format!("final check agent timed out after {limit}; its process group was stopped"),
            ));
        }
        let checker_crashed = end.exit_code != Some(0) || end.error.is_some();
        let unparsable = !checker_crashed
            && verify::extract_json_object::<ReviewResponse>(&response).is_none();
        let report = if checker_crashed {
            blocked(format!(
                "checker exited with {:?}. {}",
                end.exit_code,
                end.error.unwrap_or_default()
            ))
        } else {
            validate_review(ctx, &response)
        };
        if check_attempt < MAX_CHECK_ATTEMPTS && (checker_crashed || unparsable) {
            run.outcome = UnitState::Failed;
            run.error = Some(report.summary);
            ctx.shared.unit(CHECK_UNIT_ID, |u| {
                u.process = None;
                u.error.clone_from(&run.error);
                u.runs.push(run.clone());
            });
            continue;
        }
        return finish_review(ctx, plated, run, report, sheets.first().map(String::as_str));
    }
    unreachable!("MAX_CHECK_ATTEMPTS >= 1")
}

fn finish_review(
    ctx: &Ctx,
    plated: &Plated,
    mut run: RunRecord,
    report: CheckReport,
    sheet: Option<&str>,
) -> Result<CheckReport, Stop> {
    let bytes = serde_json::to_vec_pretty(&report).map_err(|e| Stop::Failed(e.to_string()))?;
    if let Err(e) = write_atomic(&ctx.cfg.project_dir.join(CHECK_REL), &bytes) {
        let msg = format!("could not write {CHECK_REL}: {e}");
        run.outcome = UnitState::Failed;
        run.error = Some(msg.clone());
        finish_unit(ctx, CHECK_UNIT_ID, run, UnitState::Failed, None);
        return Err(Stop::Failed(msg));
    }
    record_verdict(ctx, &report, &plated.sha, sheet);
    let final_state = if report.verdict == "blocked" {
        run.outcome = UnitState::Blocked;
        run.error = Some(report.summary.clone());
        vh_core::failure::record_with_context(
            &ctx.cfg.vault_root,
            "produce",
            "final-check",
            &vh_core::failure::FailureContext {
                subcommand: Some("run".to_owned()),
                exit_code: Some(3),
                errno: None,
                project_slug: Some(ctx.cfg.slug.clone()),
                unit_id: Some(CHECK_UNIT_ID.to_owned()),
                message: Some(report.summary.clone()),
            },
        );
        UnitState::Blocked
    } else {
        run.outcome = UnitState::Ok;
        UnitState::Ok
    };
    finish_unit(
        ctx,
        CHECK_UNIT_ID,
        run,
        final_state,
        Some((CHECK_REL.to_owned(), None)),
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_core::{CameraMotionPreset, MixedMediaPass, VisualCarrierKind};

    #[test]
    fn engine_defaults_follow_last_conversation_else_agy() {
        assert_eq!(
            resolve_engine_and_model(None, None, None),
            (EngineKind::Agy, None)
        );
        let last = Some((EngineKind::Claude, Some("opus".to_owned())));
        assert_eq!(
            resolve_engine_and_model(None, None, last.clone()),
            (EngineKind::Claude, Some("opus".to_owned()))
        );
        assert_eq!(
            resolve_engine_and_model(Some(EngineKind::Agy), None, last.clone()),
            (EngineKind::Agy, None),
            "another engine does not inherit the conversation's model"
        );
        assert_eq!(
            resolve_engine_and_model(None, Some("sonnet".to_owned()), last),
            (EngineKind::Claude, Some("sonnet".to_owned()))
        );
    }

    #[test]
    fn station_names_map_engines_to_vault_cards() {
        let mut shot = HybridStoryboard::starter_hybrid_template("x").shots[0].clone();
        shot.optics.camera_motion = CameraMotionPreset::LockedTripod;
        shot.optics.mixed_media_pass = MixedMediaPass::KineticTypeOverlay;
        shot.engine = VideoEngineKind::Remotion21st;
        assert_eq!(station_names_for_shot(&shot), vec!["remotion", "remotion-21st"]);
        shot.engine = VideoEngineKind::HuashuMotion;
        assert_eq!(station_names_for_shot(&shot), vec!["huashu-motion"]);
        shot.engine = VideoEngineKind::Sculta;
        assert_eq!(station_names_for_shot(&shot), vec!["sculta"]);
        shot.engine = VideoEngineKind::Hybrid;
        shot.carrier = VisualCarrierKind::MixedMediaCutaway;
        assert_eq!(station_names_for_shot(&shot), vec!["hybrid"]);
    }

    #[test]
    fn missing_station_card_is_reported_not_fatal() {
        let tmp = tempfile::tempdir().expect("tmp");
        fs::create_dir_all(tmp.path().join("Stations")).expect("mkdir");
        fs::write(tmp.path().join("Stations/remotion.md"), "card body").expect("write");
        let found = load_station_card(tmp.path(), &["remotion".to_owned()]);
        assert_eq!(found.found_rel.as_deref(), Some("Stations/remotion.md"));
        let missing = load_station_card(tmp.path(), &["fframes".to_owned()]);
        assert!(missing.found_rel.is_none());
        assert_eq!(missing.name, "fframes");
    }

    #[test]
    fn second_lock_in_live_process_is_refused_and_released_on_drop() {
        let tmp = tempfile::tempdir().expect("tmp");
        let first = LockGuard::acquire(tmp.path()).expect("first lock");
        match LockGuard::acquire(tmp.path()) {
            Err(ProduceError::AlreadyRunning(pid)) => assert_eq!(pid, std::process::id()),
            other => panic!("expected AlreadyRunning, got {other:?}"),
        }
        assert_eq!(live_lock_holder(tmp.path()), Some(std::process::id()));
        drop(first);
        assert_eq!(live_lock_holder(tmp.path()), None, "released on drop");
        // A pid left by a dead process means nothing without the OS lock.
        fs::write(tmp.path().join(LOCK_FILE), "999999999\n").expect("write");
        assert_eq!(live_lock_holder(tmp.path()), None);
        let taken = LockGuard::acquire(tmp.path()).expect("stale lock taken over");
        drop(taken);
    }

    #[cfg(unix)]
    #[test]
    fn lock_releases_even_with_inherited_descriptor() {
        let tmp = tempfile::tempdir().expect("tmp");
        let first = LockGuard::acquire(tmp.path()).expect("first lock");
        let inherited = first.file.try_clone().expect("clone lock descriptor");
        drop(first);
        assert_eq!(
            live_lock_holder(tmp.path()),
            None,
            "explicit unlock must release flock even while a cloned descriptor stays open"
        );
        drop(inherited);
    }

    fn write_live_record(dir: &Path, pid: u32, ticks: Option<u64>) {
        let mut units = vec![UnitStatus::new("shot-01", UnitKind::Shot), UnitStatus::new("shot-02", UnitKind::Shot)];
        units[0].state = UnitState::Ok;
        units[1].state = UnitState::Running;
        let mut json = serde_json::json!({
            "schema_version": 1, "production_id": "p1", "slug": "s", "state": "producing",
            "pid": pid, "started_at": "t", "finished_at": null, "elapsed_ms": 0,
            "engine": "agy", "model": null, "jobs": 2, "round": 1, "output": null,
            "output_sha256": null, "verdict": null, "check_summary": null, "error": null,
            "notes": [], "phases": [], "units": []
        });
        if let Some(t) = ticks {
            json["pid_start_ticks"] = t.into();
        }
        json["units"] = serde_json::to_value(&units).expect("units");
        fs::create_dir_all(dir.join("work")).expect("work");
        fs::write(dir.join(PRODUCTION_REL), json.to_string()).expect("write");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_record_whose_owner_died_reads_as_stopped_and_a_live_one_as_live() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut dead = std::process::Command::new("true").spawn().expect("true");
        let dead_pid = dead.id();
        dead.wait().expect("reap");
        write_live_record(tmp.path(), dead_pid, Some(1));

        let raw = read_production_raw(tmp.path()).expect("read").expect("record");
        assert_eq!(raw.state, ProductionState::Producing, "the file is left as written");
        assert!(!production_is_alive(tmp.path(), &raw));
        let seen = read_production(tmp.path()).expect("read").expect("record");
        assert_eq!(seen.state, ProductionState::Stopped);
        assert_eq!(seen.unit("shot-01").expect("u").state, UnitState::Ok);
        assert_eq!(seen.unit("shot-02").expect("u").state, UnitState::Cancelled);
        assert!(seen.notes.iter().any(|n| n.contains("ended without finishing")));

        // Owner alive and holding the lock, with its true start time: live.
        let me = std::process::id();
        let ticks = process_start_ticks(me).expect("ticks");
        let guard = LockGuard::acquire(&tmp.path().join("work")).expect("lock");
        write_live_record(tmp.path(), me, Some(ticks));
        let seen = read_production(tmp.path()).expect("read").expect("record");
        assert_eq!(seen.state, ProductionState::Producing);
        assert!(production_is_alive(tmp.path(), &seen));
        // Same pid, other start time (a reused pid): not the owner.
        write_live_record(tmp.path(), me, Some(ticks + 1));
        assert_eq!(read_production(tmp.path()).expect("r").expect("p").state, ProductionState::Stopped);
        // Lock released: not live even with everything else matching.
        drop(guard);
        write_live_record(tmp.path(), me, Some(ticks));
        assert_eq!(read_production(tmp.path()).expect("r").expect("p").state, ProductionState::Stopped);
    }

    #[test]
    fn racing_starts_over_a_stale_lock_let_exactly_one_win() {
        for _ in 0..20 {
            let tmp = tempfile::tempdir().expect("tmp");
            fs::write(tmp.path().join(LOCK_FILE), "999999999\n").expect("stale");
            let barrier = Arc::new(std::sync::Barrier::new(8));
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let dir = tmp.path().to_path_buf();
                    let barrier = Arc::clone(&barrier);
                    thread::spawn(move || {
                        barrier.wait();
                        let got = LockGuard::acquire(&dir).ok();
                        // Hold it long enough that every other start has given up.
                        thread::sleep(Duration::from_millis(400));
                        got.is_some()
                    })
                })
                .collect();
            let wins: Vec<bool> = handles.into_iter().map(|h| h.join().expect("join")).collect();
            assert_eq!(wins.iter().filter(|w| **w).count(), 1, "{wins:?}");
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn leftover_runs_are_stopped_only_when_pid_and_start_time_both_match() {
        use std::os::unix::process::CommandExt;
        let tmp = tempfile::tempdir().expect("tmp");
        fs::create_dir_all(tmp.path().join("work")).expect("work");
        let spawn = || {
            std::process::Command::new("sleep")
                .arg("30")
                .process_group(0)
                .stdin(std::process::Stdio::null())
                .spawn()
                .expect("sleep")
        };
        let mut matched = spawn();
        let mut other = spawn();
        let mark = |pid: u32, ticks: u64| model::ProcessMark {
            pgid: pid,
            start_ticks: ticks,
        };
        let real = process_start_ticks(matched.id()).expect("ticks");
        let mut prod_units = vec![UnitStatus::new("shot-01", UnitKind::Shot), UnitStatus::new("shot-02", UnitKind::Shot)];
        prod_units[0].process = Some(mark(matched.id(), real));
        // Same pid, wrong start time: a reused pid must not be touched.
        prod_units[1].process = Some(mark(other.id(), real.saturating_sub(7)));
        let mut json: serde_json::Value = serde_json::json!({
            "schema_version": 1, "production_id": "x", "slug": "s", "state": "producing",
            "pid": 999_999_999u32, "started_at": "t", "finished_at": null, "elapsed_ms": 0,
            "engine": "agy", "model": null, "jobs": 2, "round": 1, "output": null,
            "output_sha256": null, "verdict": null, "check_summary": null, "error": null,
            "notes": [], "phases": [], "units": []
        });
        json["units"] = serde_json::to_value(&prod_units).expect("units");
        fs::write(tmp.path().join(PRODUCTION_REL), json.to_string()).expect("production");

        assert_eq!(stop_leftover_runs(tmp.path()), 1);
        let status = matched.wait().expect("wait");
        assert!(!status.success(), "the matching group was killed");
        thread::sleep(Duration::from_millis(100));
        assert!(other.try_wait().expect("try_wait").is_none(), "the mismatched one still runs");
        let _ = other.kill();
        let _ = other.wait();
    }

    #[test]
    fn default_unit_timeout_is_twenty_minutes_and_zero_is_rejected() {
        assert_eq!(DEFAULT_UNIT_TIMEOUT, Duration::from_mins(20));
        let tmp = tempfile::tempdir().expect("tmp");
        let cfg = ProduceConfig {
            project_dir: tmp.path().to_path_buf(),
            vault_root: tmp.path().to_path_buf(),
            slug: "timeout-check".to_owned(),
            engine: EngineKind::Agy,
            model: None,
            jobs: 1,
            only: Vec::new(),
            fixes: BTreeMap::new(),
            out_rel: PathBuf::from("work/out/x.mp4"),
            run_check: false,
            burn_captions: false,
            ledger_path: None,
            vh_bin: None,
        };
        let Err(err) = ProductionHandle::start_with_timeout(cfg, Duration::ZERO) else {
            panic!("zero timeout must be rejected");
        };
        assert!(err.to_string().contains("greater than 0"), "{err}");
    }

    fn fixture(root: &Path) -> Ctx {
        let cfg = ProduceConfig {
            project_dir: root.to_path_buf(),
            vault_root: root.to_path_buf(),
            slug: "timeout-check".to_owned(),
            engine: EngineKind::Agy,
            model: None,
            jobs: 1,
            only: Vec::new(),
            fixes: BTreeMap::new(),
            out_rel: PathBuf::from("work/out/x.mp4"),
            run_check: false,
            burn_captions: false,
            ledger_path: Some(root.join("ledger.db")),
            vh_bin: None,
        };
        vh_ledger::Ledger::open(cfg.ledger_path.as_ref().expect("path"))
            .expect("ledger")
            .create_project(
                &ProjectSlug::parse(&cfg.slug).expect("slug"),
                "Test",
                vh_core::ProjectKind::Recorded,
                "Projects/Active/timeout-check",
                &vh_core::ClientRequestId::generate(),
            )
            .expect("project");
        write_live_record(root, std::process::id(), None);
        let mut prod = read_production_raw(root)
            .expect("read")
            .expect("production");
        prod.units
            .push(UnitStatus::new(SOUND_UNIT_ID, UnitKind::Sound));
        prod.units
            .push(UnitStatus::new(CHECK_UNIT_ID, UnitKind::Check));
        let mut storyboard = HybridStoryboard::starter_hybrid_template("test");
        storyboard.shots.truncate(2);
        Ctx {
            guard: vh_media::GuardConfig::default(),
            cfg,
            storyboard,
            style: "ink".to_owned(),
            sound: Some("mix".to_owned()),
            brief: None,
            unit_timeout: Duration::from_secs(1),
            shared: Arc::new(Shared {
                prod: Mutex::new(prod),
                path: root.join(PRODUCTION_REL),
                t0: Instant::now(),
                unit_t0: Mutex::new(HashMap::new()),
                write_error: Mutex::new(None),
            }),
            runner: Arc::new(EngineRunner::new()),
            cancel: Arc::new(AtomicBool::new(false)),
            stop_siblings: AtomicBool::new(false),
        }
    }

    #[test]
    fn warm_cache_replans_changed_carrier_overlay_and_dissolve() {
        let tmp = tempfile::tempdir().expect("tmp");
        let root = tmp.path();
        let mut ctx = fixture(root);
        let carrier = root.join("take.mp4");
        ctx.storyboard.shots[1].carrier_source_path = Some("take.mp4".into());
        fs::write(&carrier, b"take A").unwrap();
        for id in ["shot-01", "shot-02", SOUND_UNIT_ID] {
            let dir = unit_dir_rel(id);
            fs::create_dir_all(root.join(&dir)).expect("dir");
            let output = format!("{dir}/out");
            fs::write(root.join(&output), "media").expect("media");
            let overlay = (id == "shot-01").then(|| format!("{dir}/overlay"));
            if let Some(path) = &overlay {
                fs::write(root.join(path), "layer").expect("layer");
            }
            let rec = CacheRecord {
                input_hash: input_hash_for(&ctx, id).0,
                output,
                output_sha256: sha256_hex(b"media"),
                overlay_sha256: overlay.as_ref().map(|_| sha256_hex(b"layer")),
                overlay,
            };
            fs::write(
                root.join(dir).join(CACHE_FILE),
                serde_json::to_vec(&rec).expect("json"),
            )
            .expect("cache");
        }
        let planned = |ctx: &Ctx| {
            plan_jobs(ctx, 1, &BTreeMap::new())
                .expect("jobs")
                .into_iter()
                .map(|job| job.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(planned(&ctx), Vec::<String>::new());
        fs::write(&carrier, b"take B").unwrap();
        assert_eq!(planned(&ctx), ["shot-02"]);
        fs::write(&carrier, b"take A").unwrap();
        assert_eq!(planned(&ctx), Vec::<String>::new());
        fs::write(root.join("work/shots/shot-01/overlay"), "other").expect("edit");
        assert_eq!(planned(&ctx), ["shot-01"]);
        fs::write(root.join("work/shots/shot-01/overlay"), "layer").expect("restore");
        ctx.storyboard.shots[1].transition_in = Some("dissolve".to_owned());
        ctx.storyboard.shots[1].transition_ms = Some(400);
        assert_eq!(planned(&ctx), ["shot-02", SOUND_UNIT_ID]);
    }

    #[test]
    fn wave4_verifier_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = fixture(tmp.path());
        for engine in [EngineKind::Claude, EngineKind::Codex, EngineKind::Agy] {
            let req = ctx.verifier_request(String::new(), |key| match key {
                "CLIPNIC_VERIFIER_ENGINE" => Some(engine.as_str().to_owned()),
                "CLIPNIC_VERIFIER_MODEL" => Some("judge".to_owned()),
                _ => None,
            });
            assert_eq!(req.engine, engine);
            assert_eq!(req.model.as_deref(), Some("judge"));
        }
    }

    #[test]
    fn wave4_decode_before_verifier() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = fixture(tmp.path());
        for id in ["shot-01", "shot-02"] {
            let dir = unit_dir_rel(id);
            fs::create_dir_all(tmp.path().join(&dir)).unwrap();
            let path = format!("{dir}/clip.mp4");
            fs::write(tmp.path().join(&path), b"broken").unwrap();
            ctx.shared.unit(id, |u| {
                u.state = UnitState::Ok;
                u.output = Some(path);
            });
        }
        let plated = Plated {
            duration_ms: 0,
            history: TimelineHistory::new(vh_timeline::ProjectTimeline::default()),
            prior_timeline: None,
            out_abs: tmp.path().join("fake"),
            out_rel: "fake".to_owned(),
            sha: sha256_hex(b"cut"),
            beats: vec![],
        };
        let report = run_final_check(&ctx, 1, &plated, |_, _, _| {
            panic!("entered verifier preparation")
        })
        .unwrap();
        assert_eq!(report.verdict, "revise");
        assert_eq!(
            revision_fixes(&report).into_keys().collect::<Vec<_>>(),
            ["shot-01", "shot-02"]
        );
        assert_eq!(
            validate_review(&ctx, &serde_json::to_string(&report).unwrap()),
            report
        );
    }

    #[test]
    fn review_requires_every_labelled_frame_and_tile() {
        let tmp = tempfile::tempdir().expect("tmp");
        let ctx = fixture(tmp.path());
        let beats: Vec<_> = (0..6)
            .map(|i| PlacedBeat {
                shot_id: format!("shot-{i}"),
                start_ms: 1000 * i,
                duration_ms: 1000,
                transition_ms: 0,
            })
            .collect();
        let points = check_frame_points(&beats, 30);
        assert_eq!(points.len(), 18);
        let plated = Plated {
            duration_ms: 0,
            history: TimelineHistory::new(vh_timeline::ProjectTimeline::default()),
            prior_timeline: None,
            out_abs: tmp.path().join("fake"),
            out_rel: "fake".to_owned(),
            sha: sha256_hex(b"cut"),
            beats,
        };
        for (missing, transient, expected) in [
            ("f-005.png", true, 2),
            ("f-005.png", false, 2),
            ("sheet-2.png", false, 1),
        ] {
            let mut attempts = 0;
            let result = render_sheets(
                tmp.path(),
                "work/check/r1",
                Path::new("fake"),
                &points,
                |args| {
                    let path = Path::new(args.last().expect("path"));
                    if path.ends_with(missing) {
                        attempts += 1;
                        if !transient || attempts == 1 {
                            return Ok(Some(Vec::new())); // success without output, even on a warm run
                        }
                    }
                    if path
                        .file_name()
                        .expect("name")
                        .to_string_lossy()
                        .starts_with("f-")
                    {
                        assert!(
                            args.iter()
                                .any(|a| a.to_string_lossy().contains("drawtext"))
                        );
                    }
                    fs::write(path, "image").expect("image");
                    Ok(Some(Vec::new()))
                },
            );
            assert_eq!(attempts, expected);
            if transient {
                assert_eq!(result.expect("recovered").sheets.len(), 2);
            } else {
                let Stop::Failed(reason) = result.expect_err("incomplete") else {
                    panic!("wrong stop")
                };
                assert!(
                    reason.contains("shot-1 at 1.250") || reason.contains("sheet-2.png"),
                    "{reason}"
                );
                let report = run_final_check(&ctx, 1, &plated, |_, _, _| Err(Stop::Failed(reason)))
                    .expect("human review");
                assert_eq!(report.verdict, "blocked");
                assert!(report.summary.contains("Incomplete review"));
                let saved: CheckReport =
                    serde_json::from_slice(&fs::read(tmp.path().join(CHECK_REL)).expect("read"))
                        .expect("report");
                assert_eq!(saved, report);
                assert_nonshipping(&ctx, &report);
            }
        }
    }

    fn assert_nonshipping(ctx: &Ctx, report: &CheckReport) {
        let ledger =
            vh_ledger::Ledger::open(ctx.cfg.ledger_path.as_ref().expect("path")).expect("ledger");
        let entry = ledger
            .latest_critic_verdict(&ProjectSlug::parse(&ctx.cfg.slug).expect("slug"))
            .expect("read")
            .expect("entry");
        assert_eq!(entry.verdict.status, CriticStatus::Revise);
        assert!(entry.verdict.findings[0].contains(&report.summary));
    }

    #[test]
    fn ambiguous_or_blocked_verdict_cannot_ship_or_schedule_a_redo() {
        let tmp = tempfile::tempdir().expect("tmp");
        let ctx = fixture(tmp.path());
        let ship = r#"{"verdict":"ship","summary":"ok","shots":[]}"#;
        assert_eq!(validate_review(&ctx, ship).verdict, "ship");
        assert_eq!(validate_review(&ctx, &format!("{ship}{ship}")).verdict, "ship");
        let prefix = r#"reading {"tool":"check"}"#;
        assert_eq!(validate_review(&ctx, &format!("{prefix}{ship}")).verdict, "ship");
        for text in [
            &format!("{ship}{}", ship.replace("ok", "different")),
            &format!("[{ship}]"),
            r#"{"verdict":"ship","verdict":"revise","summary":"bad"}"#,
            r#"{"verdict":"ship","summary":"ok","shots":[{"shot_id":"shot-01","fix":"dark"}]}"#,
            r#"{"verdict":"blocked","summary":"cannot open sheets"}"#,
            r#"{"verdict":"revise","summary":"bad","shots":[{"shot_id":"shot-01","fix":"dark"},{"shot_id":"unknown","fix":"light"}]}"#,
        ] {
            let report = validate_review(&ctx, text);
            assert_eq!(report.verdict, "blocked");
            assert_ne!(report.summary, "");
            assert!(revision_fixes(&report).is_empty());
            record_verdict(&ctx, &report, &sha256_hex(text.as_bytes()), None);
            assert_nonshipping(&ctx, &report);
        }
        let report = validate_review(
            &ctx,
            r#"{"verdict":"revise","summary":"bad","shots":[{"shot_id":"shot-01","fix":"lift"},{"shot_id":"shot-01","fix":"crop"}]}"#,
        );
        let fixes = revision_fixes(&report);
        assert_eq!(fixes["shot-01"], "lift\ncrop");
        assert_eq!(plan_jobs(&ctx, 2, &fixes).expect("jobs").len(), 1);
    }

    #[test]
    fn opus_fenced_or_prefixed_verdict_is_not_blocked() {
        let tmp = tempfile::tempdir().expect("tmp");
        let ctx = fixture(tmp.path());
        let body = r#"{"verdict":"revise","summary":"Shot one is dark.","shots":[{"shot_id":"shot-01","fix":"Lift exposure"}]}"#;
        let mut blocked = Vec::new();
        for text in [
            body.to_owned(),
            format!("```json\n{body}\n```"),
            format!("Here is my verdict:\n{body}"),
        ] {
            let report = validate_review(&ctx, &text);
            if report.verdict != "revise" {
                blocked.push((text, report.summary));
            }
        }
        assert!(blocked.is_empty(), "{blocked:#?}");
    }

    #[test]
    fn precise_media_mismatch_reaches_the_second_attempt() {
        let tmp = tempfile::tempdir().expect("tmp");
        let ctx = Arc::new(fixture(tmp.path()));
        let job = Job {
            id: "shot-01".to_owned(),
            kind: UnitKind::Shot,
            attempt: 1,
            retry_error: None,
        };
        run_units(&ctx, vec![job], &BTreeMap::new(), |_, job, _| {
            let facts = verify::ClipFacts {
                width: 640,
                height: 360,
                fps: 25.0,
                duration_ms: 1500,
            };
            let error = check_clip_facts(&facts, 320, 180, 30, 1000).expect_err("bad clip");
            if job.attempt == 1 {
                JobResult::Failed(error)
            } else {
                assert_eq!(job.retry_error.as_ref(), Some(&error));
                JobResult::Ok
            }
        })
        .expect("retry succeeds");
    }

    #[test]
    #[cfg(unix)]
    fn w3_env_broken_stops_active_sibling() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        if std::env::var_os("CLIPNIC_W3_FAKE").is_none() {
            let fake = tmp.path().join("fake");
            fs::write(&fake, "#!/bin/sh\nexec /bin/sleep 4\n").unwrap();
            fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("w3_env_broken_stops_active_sibling")
                    .env("CLIPNIC_W3_FAKE", "1")
                    .env("CLIPNIC_AGY_BIN", fake)
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        }
        let ctx = Arc::new(fixture(tmp.path()));
        let sibling = ctx
            .runner
            .spawn(&ctx.run_request("fixture".into(), ExecutionMode::Auto))
            .unwrap();
        let job = Job {
            id: "shot-01".into(),
            kind: UnitKind::Shot,
            attempt: 1,
            retry_error: None,
        };
        assert!(matches!(
            run_units(&ctx, vec![job], &BTreeMap::new(), |_, _, _| {
                JobResult::EnvBroken("fixture".into())
            }),
            Err(Stop::EnvBroken(_))
        ));
        let deadline = Instant::now() + Duration::from_secs(2);
        while sibling.process_group().is_some() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let stopped = sibling.process_group().is_none();
        sibling.cancel();
        for _ in &sibling.rx {}
        assert!(stopped, "sibling still running");
    }

    #[test]
    #[cfg(unix)]
    fn attack_env_broken_starting_sibling_race() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        if std::env::var_os("CLIPNIC_W3_ATTACK_SIBLING_RACE").is_none() {
            let fake = tmp.path().join("fake");
            fs::write(&fake, "#!/bin/sh\nexec /bin/sleep 4\n").unwrap();
            fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "tests::attack_env_broken_starting_sibling_race",
                    ])
                    .env("CLIPNIC_W3_ATTACK_SIBLING_RACE", "1")
                    .env("CLIPNIC_AGY_BIN", fake)
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        }

        let dir_b = tmp.path().join("b");
        fs::create_dir_all(&dir_b).unwrap();
        let mut ctx_b = fixture(&dir_b);
        ctx_b.cfg.jobs = 2;
        ctx_b.unit_timeout = Duration::from_secs(3);
        let ctx_b = Arc::new(ctx_b);
        let jobs = vec![
            Job {
                id: "shot-01".into(),
                kind: UnitKind::Shot,
                attempt: 1,
                retry_error: None,
            },
            Job {
                id: "shot-02".into(),
                kind: UnitKind::Shot,
                attempt: 1,
                retry_error: None,
            },
        ];
        let t1 = Instant::now();
        let res_b = run_units(&ctx_b, jobs, &BTreeMap::new(), |ctx, job, _| {
            if job.id == "shot-01" {
                JobResult::EnvBroken("broken-early".into())
            } else {
                // Simulate input_hash_for / prompt.md write before run_unit checks cancel_requested().
                thread::sleep(Duration::from_millis(80));
                if ctx.cancel_requested() {
                    return JobResult::Cancelled;
                }
                let handle = ctx
                    .runner
                    .spawn(&ctx.run_request("s2".into(), ExecutionMode::Auto))
                    .unwrap();
                let end = drive_run(ctx, &job.id, &handle);
                if end.cancelled {
                    JobResult::Cancelled
                } else {
                    JobResult::Failed("timed_out".into())
                }
            }
        });
        assert!(matches!(res_b, Err(Stop::EnvBroken(_))));
        assert!(
            t1.elapsed() < Duration::from_secs(2),
            "starting sibling escaped EnvBroken cancel_all() and ran {:?}",
            t1.elapsed()
        );
    }

    #[test]
    fn panic_terminates_worker_and_timeout_retries_only_fresh_progress() {
        let tmp = tempfile::tempdir().expect("tmp");
        let ctx = Arc::new(fixture(tmp.path()));
        let jobs = || {
            vec![Job {
                id: "shot-01".to_owned(),
                kind: UnitKind::Shot,
                attempt: 1,
                retry_error: None,
            }]
        };
        let (tx, rx) = mpsc::channel();
        let copy = Arc::clone(&ctx);
        let join = thread::spawn(move || {
            let result = run_units(&copy, jobs(), &BTreeMap::new(), |_, _, _| {
                panic!("injected")
            });
            tx.send(result).expect("completion");
        });
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3)),
            Ok(Err(Stop::EnvBroken(_)))
        ));
        join.join().expect("scheduler");
        assert_eq!(
            ctx.shared.snapshot().unit("shot-01").expect("unit").state,
            UnitState::EnvBroken
        );

        let preview = tmp.path().join("previews");
        fs::create_dir_all(&preview).unwrap();
        let clip = preview.join("clip.mp4");
        fs::write(&clip, "old").unwrap();
        let before = unit_files(tmp.path());
        assert!(matches!(timeout_result(tmp.path(), &before, String::new()), JobResult::Terminal(_)));
        fs::write(&clip, "updated").unwrap();
        assert!(matches!(timeout_result(tmp.path(), &before, String::new()), JobResult::Failed(_)));
        let dir = tmp.path().join("attempt");
        fs::create_dir(&dir).unwrap();
        for expected in [1, 2] {
            if expected == 2 {
                fs::write(dir.join("result.json"), "{").expect("partial");
            }
            let result = run_units(&ctx, jobs(), &BTreeMap::new(), |ctx, job, _| {
                ctx.shared.unit(&job.id, |u| u.attempt = job.attempt);
                if job.attempt == 2 {
                    assert_eq!(job.retry_error.as_deref(), Some("timeout"));
                }
                timeout_result(
                    &ctx.cfg.project_dir.join("attempt"),
                    &UnitFiles::new(),
                    "timeout".to_owned(),
                )
            });
            assert!(matches!(result, Err(Stop::Failed(_))));
            assert_eq!(
                ctx.shared.snapshot().unit("shot-01").expect("unit").attempt,
                expected
            );
        }
    }

    #[test]
    fn regression_p3_produce_requests_enable_mcp_isolation() {
        let tmp = tempfile::tempdir().expect("tmp");
        let ctx = fixture(tmp.path());
        let shot_req = ctx.run_request("render shot".to_owned(), ExecutionMode::Auto);
        assert!(
            shot_req.isolate_mcp,
            "shot worker requests must enable MCP isolation"
        );
        let verifier_req = ctx.verifier_request("check cut".to_owned(), |k| {
            (k == "CLIPNIC_VERIFIER_ENGINE").then(|| "claude".to_owned())
        });
        assert!(
            verifier_req.isolate_mcp,
            "verifier requests must enable MCP isolation"
        );
        assert_eq!(verifier_req.engine, EngineKind::Claude);
    }
}

#[cfg(test)]
#[path = "../../vh-timeline/tests/support/large.rs"]
mod large_fixture;

#[test]
fn reads_large_timeline_after_fifty_edits() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    large_fixture::seed(root);
    let raw = vh_timeline::read_timeline_json(root).expect("read").expect("present");
    let h: TimelineHistory = serde_json::from_str(&raw).expect("decode");
    assert_eq!(h.current.timeline.video_clips.len(), 300);
}
