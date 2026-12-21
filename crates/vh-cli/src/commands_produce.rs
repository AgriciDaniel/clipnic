//! CLI handlers for `clipnic produce`: `run`, `start`, `status` and `cancel`. The work happens in
//! `vh-produce`; this file only parses flags, prints progress and maps Ctrl+C to cancel.
//! `start` launches the same `run` detached, for agents that should not wait on a film.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use serde_json::json;
use vh_core::{EngineKind, ProjectSlug};
use vh_produce::{
    ProduceConfig, Production, ProductionHandle, ProductionState, last_conversation_engine,
    read_production, request_cancel, resolve_engine_and_model,
};
use vh_vault::StudioVault;

use crate::commands_director::require_regular_project_dir;
use crate::emit_json;

/// Flags shared by `run` and `start`.
#[derive(Args, Clone, Debug)]
pub struct RunArgs {
    #[arg(long)]
    slug: String,
    /// Shot runs at once (the sound run does not count).
    #[arg(long, default_value_t = 4)]
    jobs: usize,
    /// Agent engine (agy, claude or codex). Default: the project's last conversation, else agy.
    #[arg(long)]
    engine: Option<String>,
    /// Model for every run. Default: the project's last conversation model for that engine.
    #[arg(long)]
    model: Option<String>,
    /// Comma-separated shot ids to run again; every other shot must have a cached good result.
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// A person's note for one shot (or `_sound`), as `ID=NOTE`; repeatable. That unit runs
    /// again with the note as its fix.
    #[arg(long = "fix", value_name = "ID=NOTE")]
    fix: Vec<String>,
    /// Project-relative output, default `work/out/<slug>.mp4`.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Skip the final check run.
    #[arg(long = "no-check")]
    no_check: bool,
    /// Burn the captions into the picture. By default they stay on the caption track only.
    #[arg(long = "burn-captions")]
    burn_captions: bool,
    /// Per-unit agent timeout in seconds (default 1200, 20 minutes).
    #[arg(
        long = "unit-timeout-secs",
        alias = "unit-timeout",
        default_value_t = vh_produce::DEFAULT_UNIT_TIMEOUT.as_secs()
    )]
    unit_timeout_secs: u64,
}

impl RunArgs {
    pub(crate) fn slug_str(&self) -> &str {
        &self.slug
    }

    /// The same flags as command-line arguments for a detached `clipnic produce run`.
    #[cfg(unix)]
    fn to_cli_args(&self) -> Vec<std::ffi::OsString> {
        let mut args: Vec<std::ffi::OsString> =
            vec!["--slug".into(), self.slug.clone().into(), "--jobs".into(), self.jobs.to_string().into()];
        if let Some(engine) = &self.engine {
            args.extend(["--engine".into(), engine.into()]);
        }
        if let Some(model) = &self.model {
            args.extend(["--model".into(), model.into()]);
        }
        if !self.only.is_empty() {
            args.extend(["--only".into(), self.only.join(",").into()]);
        }
        for fix in &self.fix {
            args.extend(["--fix".into(), fix.into()]);
        }
        if let Some(out) = &self.out {
            args.extend(["--out".into(), out.as_os_str().to_owned()]);
        }
        if self.no_check {
            args.push("--no-check".into());
        }
        if self.burn_captions {
            args.push("--burn-captions".into());
        }
        args.extend([
            "--unit-timeout-secs".into(),
            self.unit_timeout_secs.to_string().into(),
        ]);
        args
    }
}

#[derive(Subcommand)]
pub enum ProduceAction {
    /// Produce the film and wait: one agent run per shot plus one sound run, code checks and
    /// assembles, one final check. Progress goes to stderr; Ctrl+C stops every run.
    Run(RunArgs),
    /// Start the same production detached (own session, output in `work/produce.log`) and
    /// return once it is live or has failed to start. Follow it with `clipnic produce status`.
    Start(RunArgs),
    /// Print `work/production.json`.
    Status {
        #[arg(long)]
        slug: String,
    },
    /// Stop the live production of a project, in whatever process runs it.
    Cancel {
        #[arg(long)]
        slug: String,
    },
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_stop_signal(_sig: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

fn install_stop_signal_handlers() {
    INTERRUPTED.store(false, Ordering::SeqCst);
    let handler: extern "C" fn(libc::c_int) = on_stop_signal;
    // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
    unsafe {
        libc::signal(libc::SIGINT, handler as libc::sighandler_t);
        libc::signal(libc::SIGTERM, handler as libc::sighandler_t);
        #[cfg(unix)]
        libc::signal(libc::SIGHUP, handler as libc::sighandler_t);
    }
}

fn unit_line(p: &Production) -> Vec<String> {
    p.units
        .iter()
        .map(|u| {
            let state = serde_json::to_value(u.state)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            format!("{}:{}:{}", u.id, state, u.attempt)
        })
        .collect()
}

fn print_progress(p: &Production, last: &mut Vec<String>) {
    let now = unit_line(p);
    for (idx, unit) in p.units.iter().enumerate() {
        if last.get(idx) == now.get(idx) {
            continue;
        }
        let state = now[idx].split(':').nth(1).unwrap_or("");
        let mut line = format!("[produce] {} {state}", unit.id);
        if unit.attempt > 1 {
            let _ = write!(line, " (attempt {})", unit.attempt);
        }
        if matches!(state, "ok" | "blocked" | "failed" | "env_broken") && unit.elapsed_ms > 0 {
            let _ = write!(line, " after {:.1} s", unit.elapsed_ms as f64 / 1000.0);
        }
        if let Some(err) = unit.error.as_deref().filter(|_| state != "ok") {
            let _ = write!(line, ": {err}");
        }
        eprintln!("{line}");
    }
    *last = now;
}

/// Distinct non-zero CLI exit code when final check finishes in `blocked` state.
pub const PRODUCE_BLOCKED_EXIT_CODE: i32 = 3;

fn summary_json(p: &Production) -> serde_json::Value {
    let (input_tokens, output_tokens) = p.total_tokens();
    let ok = p.state == ProductionState::Done && matches!(p.verdict.as_deref(), Some("ship") | None);
    json!({
        "ok": ok,
        "slug": p.slug,
        "state": p.state,
        "verdict": p.verdict,
        "output": p.output,
        "elapsed_ms": p.elapsed_ms,
        "input_tokens": input_tokens,
        "output_tokens": output_tokens,
        "error": p.error,
        "notes": p.notes,
        "production": "work/production.json",
    })
}

fn produce_exit_code(p: &Production) -> i32 {
    if p.state == ProductionState::Done && p.verdict.as_deref() == Some("blocked") {
        return PRODUCE_BLOCKED_EXIT_CODE;
    }
    i32::from(!(p.state == ProductionState::Done && matches!(p.verdict.as_deref(), Some("ship") | None)))
}

pub fn handle_produce(vault: &StudioVault, action: ProduceAction) -> Result<i32> {
    match action {
        ProduceAction::Start(args) => {
            start_detached(vault, &args)?;
            Ok(i32::from(crate::emitted_not_ok()))
        }
        ProduceAction::Run(RunArgs {
            slug,
            jobs,
            engine,
            model,
            only,
            fix,
            out,
            no_check,
            burn_captions,
            unit_timeout_secs,
        }) => {
            let mut fixes = std::collections::BTreeMap::new();
            for raw in fix {
                let Some((id, note)) = raw.split_once('=') else {
                    bail!("--fix '{raw}' must be ID=NOTE");
                };
                fixes.insert(id.trim().to_owned(), note.trim().to_owned());
            }
            let parsed = ProjectSlug::parse(&slug)?;
            let project_dir = require_regular_project_dir(vault, &parsed)?;
            let explicit_engine = match engine.as_deref() {
                Some(raw) => match EngineKind::parse(raw) {
                    Some(kind) => Some(kind),
                    None => bail!("unknown engine '{raw}' (expected agy, claude or codex)"),
                },
                None => None,
            };
            let ledger_path = vault.ledger_path();
            let last = last_conversation_engine(&ledger_path, parsed.as_str());
            let (engine, model) = resolve_engine_and_model(explicit_engine, model, last);
            let cfg = ProduceConfig {
                project_dir,
                vault_root: vault.root().to_path_buf(),
                slug: parsed.as_str().to_owned(),
                engine,
                model,
                jobs,
                only: only
                    .into_iter()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect(),
                fixes,
                out_rel: out.unwrap_or_else(|| {
                    PathBuf::from(format!("work/out/{}.mp4", parsed.as_str()))
                }),
                run_check: !no_check,
                burn_captions,
                ledger_path: Some(ledger_path),
                vh_bin: std::env::current_exe().ok(),
            };
            install_stop_signal_handlers();
            let handle =
                ProductionHandle::start_with_timeout(cfg, Duration::from_secs(unit_timeout_secs))?;
            let mut last_lines = Vec::new();
            let mut cancel_sent = false;
            while !handle.is_finished() {
                if !cancel_sent && INTERRUPTED.load(Ordering::SeqCst) {
                    eprintln!("[produce] stopping every run");
                    handle.cancel();
                    cancel_sent = true;
                }
                print_progress(&handle.snapshot(), &mut last_lines);
                std::thread::sleep(Duration::from_millis(200));
            }
            let fin = handle.wait();
            print_progress(&fin, &mut last_lines);
            emit_json(&summary_json(&fin))?;
            Ok(produce_exit_code(&fin))
        }
        ProduceAction::Status { slug } => {
            let parsed = ProjectSlug::parse(&slug)?;
            let project_dir = require_regular_project_dir(vault, &parsed)?;
            if let Some(p) = read_production(&project_dir)? {
                let ok = p.state.is_live()
                    || (p.state == ProductionState::Done
                        && matches!(p.verdict.as_deref(), Some("ship") | None));
                let code = if p.state.is_live() {
                    0
                } else {
                    produce_exit_code(&p)
                };
                emit_json(&json!({
                    "ok": ok,
                    "alive": p.state.is_live(),
                    "state": p.state,
                    "verdict": p.verdict,
                    "production": p,
                }))?;
                Ok(code)
            } else {
                emit_json(&json!({
                    "ok": false,
                    "error": "no production has run for this project",
                }))?;
                Ok(1)
            }
        }
        ProduceAction::Cancel { slug } => {
            let parsed = ProjectSlug::parse(&slug)?;
            let project_dir = require_regular_project_dir(vault, &parsed)?;
            let live = request_cancel(&project_dir)?;
            emit_json(&json!({
                "ok": live,
                "cancel_requested": live,
                "message": if live { "cancel requested; runs stop within a second" } else { "no live production for this project" },
            }))?;
            Ok(i32::from(!live))
        }
    }
}

/// How long `start` waits for the detached run to show up live.
#[cfg(unix)]
const START_WAIT: Duration = Duration::from_secs(30);

#[cfg(not(unix))]
fn start_detached(_: &StudioVault, _: &RunArgs) -> Result<()> {
    bail!("Detached production requires Unix. Use clipnic produce run in the foreground.")
}

/// Launches `clipnic produce run` in its own session with output in `work/produce.log`, waits
/// until `work/production.json` shows that process live (or it exits), prints the state.
#[cfg(unix)]
fn start_detached(vault: &StudioVault, args: &RunArgs) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;

    let parsed = ProjectSlug::parse(&args.slug)?;
    let project_dir = require_regular_project_dir(vault, &parsed)?;
    let work = project_dir.join("work");
    if !work.is_dir() {
        bail!("{} has no work/ folder", project_dir.display());
    }
    // Serialize concurrent `clipnic produce start` invocations and check the live lock before opening
    // `work/produce.log` so a second start never truncates a running production's log.
    let start_lock_path = work.join("produce.start.lock");
    let start_lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&start_lock_path)?;
    let _start_lock = match vh_core::fs::FileLock::try_acquire(start_lock) {
        Ok(guard) => guard,
        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
            bail!("a production is already starting for this project");
        }
        Err(err) => return Err(err.into()),
    };
    if let Some(pid) = vh_produce::live_production_pid(&project_dir) {
        bail!("a production is already running for this project (pid {pid})");
    }

    let log_path = work.join("produce.log");
    if fs_is_symlink(&log_path) {
        bail!("work/produce.log is a symlink; refusing to write through it");
    }
    let log = std::fs::File::create(&log_path)?;
    let log_err = log.try_clone()?;
    let before = read_production(&project_dir).ok().flatten().map(|p| p.production_id);

    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.arg("--vault")
        .arg(vault.root())
        .arg("--json")
        .args(["produce", "run"])
        .args(args.to_cli_args())
        .current_dir(&project_dir)
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(log_err);
    // SAFETY: setsid is async-signal-safe and only detaches the child from our session and
    // terminal, so closing the terminal or a Ctrl+C here does not reach the production.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let pid = child.id();

    let t0 = std::time::Instant::now();
    loop {
        if let Some(p) = read_production(&project_dir).ok().flatten()
            && p.pid == pid
            && Some(&p.production_id) != before.as_ref()
        {
            return emit_json(&json!({
                "ok": true,
                "slug": p.slug,
                "state": p.state,
                "pid": pid,
                "production_id": p.production_id,
                "units": p.units.len(),
                "log": "work/produce.log",
                "next": format!("clipnic produce status --slug {}", p.slug),
            }));
        }
        if let Some(status) = child.try_wait()? {
            return emit_json(&json!({
                "ok": false,
                "error": format!("the production did not start ({status})"),
                "log": "work/produce.log",
                "log_tail": log_tail(&log_path),
            }));
        }
        if t0.elapsed() > START_WAIT {
            return emit_json(&json!({
                "ok": false,
                "error": format!("pid {pid} did not show up in work/production.json within {} s; it may still be starting", START_WAIT.as_secs()),
                "pid": pid,
                "log": "work/produce.log",
            }));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(unix)]
fn fs_is_symlink(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// The last lines of the detached run's log, for an error report.
#[cfg(unix)]
fn log_tail(path: &std::path::Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_done_production(verdict: Option<&str>) -> Production {
        Production {
            schema_version: 1,
            production_id: "p2-test".to_owned(),
            slug: "demo".to_owned(),
            state: ProductionState::Done,
            pid: 1,
            pid_start_ticks: None,
            started_at: String::new(),
            finished_at: Some(String::new()),
            elapsed_ms: 1_000,
            engine: "agy".to_owned(),
            model: None,
            jobs: 4,
            round: 1,
            output: Some("work/out/demo.mp4".to_owned()),
            output_sha256: None,
            verdict: verdict.map(str::to_owned),
            check_summary: Some("checker blocked".to_owned()),
            anti_slideshow: None,
            error: None,
            notes: Vec::new(),
            phases: Vec::new(),
            units: Vec::new(),
        }
    }

    #[test]
    fn regression_p2_blocked_verdict_is_not_ok_and_exits_distinctly() {
        let blocked = sample_done_production(Some("blocked"));
        assert_eq!(summary_json(&blocked)["ok"], false);
        assert_eq!(produce_exit_code(&blocked), PRODUCE_BLOCKED_EXIT_CODE);

        let revise = sample_done_production(Some("revise"));
        assert_eq!(summary_json(&revise)["ok"], false);
        assert_eq!(produce_exit_code(&revise), 1);

        let ship = sample_done_production(Some("ship"));
        assert_eq!(summary_json(&ship)["ok"], true);
        assert_eq!(produce_exit_code(&ship), 0);

        let no_check = sample_done_production(None);
        assert_eq!(summary_json(&no_check)["ok"], true);
        assert_eq!(produce_exit_code(&no_check), 0);
    }
}
