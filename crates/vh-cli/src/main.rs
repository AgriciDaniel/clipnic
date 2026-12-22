mod audit_mcp;
mod commands_director;
mod commands_huashu;
mod commands_media;
mod commands_produce;
mod commands_sculta;
mod commands_studio;
mod commands_timeline;
mod install;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use vh_core::{ConfinedPath, IpcRequest, IpcResponse};
use vh_transcript::{WordStamp, apply_mishear_dictionary};
use vh_vault::StudioVault;

use crate::audit_mcp::{AuditMcpArgs, run_audit_mcp_cli};
use crate::commands_director::{DirectorAction, handle_director};
use crate::commands_produce::{ProduceAction, handle_produce};
use crate::commands_huashu::{
    DarwinAction, HuashuArtAction, HuashuDesignAction, HuashuMotionAction, NuwaAction,
    handle_darwin, handle_huashu_art, handle_huashu_design, handle_huashu_motion, handle_nuwa,
};
use crate::commands_media::{
    ArchiveAction, AudioAction, CacheAction, CaptionsAction, FFramesAction, FlowAction,
    ForensicsAction, MediaAction, PolishAction, QcAction, RemotionAction, StockAction,
    TranscriptAction, handle_archive, handle_audio, handle_cache, handle_captions, handle_fframes,
    handle_flow, handle_forensics, handle_media, handle_polish, handle_qc, handle_remotion,
    handle_stock, handle_style_teardown, handle_transcript,
};
use crate::commands_studio::{
    AgentsAction, AnnotationAction, AppAction, ApprovalAction, BrainAction, ChatAction,
    CriticAction, DesignAction, FilesAction, LayaAction, McpArgs, PackagingAction, PlanAction,
    ProjectAction, ReviewAction, RightsAction, ScorecardAction, SkillsAction, TaskAction,
    WorkflowsAction, handle_agents, handle_annotation, handle_app, handle_approval, handle_brain,
    handle_chat, handle_critic, handle_deliver, handle_design, handle_doctor, handle_files,
    handle_laya, handle_mcp, handle_packaging, handle_plan, handle_project, handle_review,
    handle_rights, handle_route, handle_scorecard, handle_skills, handle_task, handle_verify,
    handle_workflows,
};
use crate::commands_timeline::{EdlAction, TimelineAction, handle_edl, handle_timeline};
use crate::install::{
    ConnectArgs, InstallArgs, UninstallArgs, run_connect, run_install, run_uninstall,
};

#[derive(Parser)]
#[command(
    name = "clipnic",
    display_name = "Clipnic",
    version,
    about = "Clipnic local media, multi-engine video, MCP 2.0, evidence, and studio vault CLI"
)]
pub(crate) struct Cli {
    /// Path to studio vault directory (defaults to `./studio-vault` or `CLIPNIC_VAULT`).
    #[arg(long, env = vh_core::compat::env_key("CLIPNIC_VAULT"), global = true)]
    pub(crate) vault: Option<PathBuf>,

    /// Emit structured JSON output (global flag honored across all commands).
    #[arg(long, global = true)]
    pub(crate) json: bool,

    #[command(subcommand)]
    pub(crate) command: Commands,
}

/// The help line of `clipnic flow`.
fn flow_about() -> String {
    format!(
        "Plan and check Google Flow shots offline, import a clip made elsewhere, and fetch videos already paid for. {}",
        vh_core::paid_video::why_off()
            .unwrap_or_else(|| "Paid video calls need an approval.".to_owned())
    )
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Run the integrated stateless MCP 2.0 (2026-07-28) server over STDIO or loopback HTTP.
    Mcp(McpArgs),
    /// Model, inspect, and render zero-GPU animated 3D clips (`render-video`) with the external Sculta CLI.
    Sculta {
        #[command(subcommand)]
        action: commands_sculta::ScultaAction,
    },
    /// Read-only static MCP 2.0 compliance and security auditor (18 rules).
    #[command(name = "audit-mcp")]
    AuditMcp(AuditMcpArgs),
    /// Install Clipnic skills or the optional transcription engine.
    Install(InstallArgs),
    /// Remove Clipnic skills or the optional transcription engine.
    Uninstall(UninstallArgs),
    /// Emit POSIX-single-quoted `mcp add` commands and manual config snippets.
    Connect(ConnectArgs),
    /// Control or query a running Clipnic GUI session over its local Unix socket.
    App {
        #[command(subcommand)]
        action: AppAction,
    },
    /// Query, read, graph, lint, evaluate, audit, and reindex the Brainstein studio vault.
    Brain {
        #[command(subcommand)]
        action: BrainAction,
    },
    /// List, read, route, and draft studio skills.
    Skills {
        #[command(subcommand)]
        action: SkillsAction,
    },
    /// List and inspect studio workflows.
    Workflows {
        #[command(subcommand)]
        action: WorkflowsAction,
    },
    /// List and inspect AI Team agent role contracts.
    Agents {
        #[command(subcommand)]
        action: AgentsAction,
    },
    /// Manage persistent studio conversations, history, forks, and Markdown exports.
    Chat {
        #[command(subcommand)]
        action: ChatAction,
    },
    /// Query or run local calibrated Laya decisions (strictly bounded to `LocalReversibleOnly`).
    Laya {
        #[command(subcommand)]
        action: LayaAction,
    },
    /// Check `FFmpeg`, `FFprobe`, Herdr, RAM guard, and studio vault readiness.
    Doctor,
    /// Manage projects in the `SQLite` `WAL` ledger and Obsidian vault.
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },
    /// Manage structured project scene plans.
    Plan {
        #[command(subcommand)]
        action: PlanAction,
    },
    /// Manage confined `PACKAGING.md` titles, chapters, exports, and thumbnail checks.
    Packaging {
        #[command(subcommand)]
        action: PackagingAction,
    },
    /// List or soft-trash confined project files.
    Files {
        #[command(subcommand)]
        action: FilesAction,
    },
    /// Inspect asset provenance records and export `ATTRIBUTIONS.md`.
    Rights {
        #[command(subcommand)]
        action: RightsAction,
    },
    /// Local media probing, contact sheets, bin scans, confined imports, and shot inspection.
    Media {
        #[command(subcommand)]
        action: MediaAction,
    },
    /// Local procedural SFX (`earshot`) and studio sound library inspection.
    Audio {
        #[command(subcommand)]
        action: AudioAction,
    },
    /// Search and download zero-API-key archival media (Wikimedia, Internet Archive, NASA).
    Archive {
        #[command(subcommand)]
        action: ArchiveAction,
    },
    /// Search and download confined stock footage and photos via `Pexels`.
    Stock {
        #[command(subcommand)]
        action: StockAction,
    },
    /// Record reviews, preserved dissent, and advance 6-stage lifecycle gates.
    Review {
        #[command(subcommand)]
        action: ReviewAction,
    },
    /// Manage frame-accurate visual review annotations.
    Annotation {
        #[command(subcommand)]
        action: AnnotationAction,
    },
    /// Zero-standing-authority approval requests and decisions.
    Approval {
        #[command(subcommand)]
        action: ApprovalAction,
    },
    /// Run the deterministic 6-dimension Scout Verifier and Scorecard on a project.
    Verify {
        #[arg(long)]
        slug: String,
        /// Optional pre-promotion video file path to verify explicitly.
        #[arg(long)]
        input: Option<PathBuf>,
    },
    /// Inspect latest scorecards and historical ledger scorecard events.
    Scorecard {
        #[command(subcommand)]
        action: ScorecardAction,
    },
    /// Manage durable MCP 2.0 tasks in the SQLite ledger.
    Task {
        #[command(subcommand)]
        action: TaskAction,
    },
    /// Run talking-head polish, voice-only screen polish, or non-destructive cuts.
    Polish {
        #[command(subcommand)]
        action: PolishAction,
    },
    /// Export finished MP4s only to `ready ones/` and write `HANDOFF.md`.
    Deliver {
        #[arg(long)]
        slug: String,
        #[arg(long, default_value = "Verified by Scout and Clipnic.")]
        caveats: String,
    },
    /// Recommend the best video engine (`huashu-motion`, `huashu-art-motion`, `huashu-design`, `talking-head`, `fframes`, `remotion-21st`, or `hybrid`, plus `sculta` in `required_tools` for 3D CAD assets).
    Route {
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        talking_head: bool,
        #[arg(long)]
        react_21st: bool,
        #[arg(long)]
        fframes: bool,
        #[arg(long)]
        overlays: bool,
    },
    /// Native Rust `FFrames` programmatic video preflight, scaffolding, contact sheets, and rendering.
    Fframes {
        #[command(subcommand)]
        action: FFramesAction,
    },
    /// React `Remotion` + `21st.dev/community/video` preflight, categories, scaffolding, and rendering.
    Remotion {
        #[command(subcommand)]
        action: RemotionAction,
    },
    /// `Huashu` `GSAP` launch films, motion graphics, and transparent alpha overlays (`om.js`).
    #[command(name = "huashu-motion")]
    HuashuMotion {
        #[command(subcommand)]
        action: HuashuMotionAction,
    },
    /// `Huashu` Art Motion styles, Canvas grammars, QA, assembly, and sandboxed renders.
    #[command(name = "huashu-art", visible_alias = "huashu")]
    HuashuArt {
        #[command(subcommand)]
        action: HuashuArtAction,
    },
    /// `Huashu` Design specimens, design lint, visual polish, deck exports, and reference boards.
    #[command(name = "huashu-design")]
    HuashuDesign {
        #[command(subcommand)]
        action: HuashuDesignAction,
    },
    /// `Nuwa` persona skill research merge, quality hygiene checks, and `SRT` conversion.
    Nuwa {
        #[command(subcommand)]
        action: NuwaAction,
    },
    /// `Darwin` skill auditor, blind judge pairing, ratchet tallying, and result card screenshots.
    Darwin {
        #[command(subcommand)]
        action: DarwinAction,
    },
    /// Reference video shot forensics (`VIDEO.md`) and SSIM motion-clone comparisons.
    Forensics {
        #[command(subcommand)]
        action: ForensicsAction,
    },
    /// Export normalized caption sidecars for `Remotion` (`@remotion/captions` JSON) and `FFrames` (`WebVTT`).
    Captions {
        #[command(subcommand)]
        action: CaptionsAction,
    },
    /// Record and list blind visual or editorial critic verdicts in the studio ledger.
    Critic {
        #[command(subcommand)]
        action: CriticAction,
    },
    /// Query the ported Design Craft catalog, boards (`D1` to `D9`), slop banlist, or sync from local Design Brain.
    Design {
        #[command(subcommand)]
        action: DesignAction,
    },
    /// Export `FCPXML 1.10`, `OpenTimelineIO` JSON, `Kdenlive MLT`, or 9:16 vertical shorts.
    Edl {
        #[command(subcommand)]
        action: EdlAction,
    },
    /// Probe a reference video, detect scene cuts, and extract 4 keyframe PNG stills for style teardown.
    StyleTeardown {
        #[arg(long)]
        src: PathBuf,
        #[arg(long = "out-dir")]
        out_dir: PathBuf,
    },
    #[command(about = flow_about())]
    Flow {
        #[command(subcommand)]
        action: FlowAction,
    },
    /// All-in-one shot-by-shot Hybrid Director storyboards, camera/optics presets, anti-slop validation, and timeline assembly.
    Director {
        #[command(subcommand)]
        action: DirectorAction,
    },
    /// Shot-parallel production: one agent per shot, code assembles, one final check (`work/production.json`).
    Produce {
        #[command(subcommand)]
        action: ProduceAction,
    },
    /// Inspect, edit, suggest, undo/redo, and render the project multi-track timeline (`work/timeline.json`).
    Timeline {
        #[command(subcommand)]
        action: TimelineAction,
    },
    /// Run deterministic visual, anti-slideshow, and caption quality checks.
    Qc {
        #[command(subcommand)]
        action: QcAction,
    },
    /// Mine highlight candidates, detect rough cuts, lint captions, and export ASS/VTT.
    Transcript {
        #[command(subcommand)]
        action: TranscriptAction,
    },
    /// Inspect or soft-quarantine studio cache files into `.trash` (never hard-deletes).
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },
}

static EMITTED_NOT_OK: AtomicBool = AtomicBool::new(false);
static COMPACT_JSON_OUTPUT: AtomicBool = AtomicBool::new(false);

pub(crate) fn emitted_not_ok() -> bool {
    EMITTED_NOT_OK.load(Ordering::Relaxed)
}

pub(crate) fn emit_json(value: &serde_json::Value) -> Result<()> {
    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(false) {
        EMITTED_NOT_OK.store(true, Ordering::Relaxed);
    }
    if COMPACT_JSON_OUTPUT.load(Ordering::Relaxed) {
        println!("{}", serde_json::to_string(value)?);
    } else {
        println!("{}", serde_json::to_string_pretty(value)?);
    }
    Ok(())
}

/// Sends a best-effort live IPC notification if and only if the GUI Unix socket exists.
/// Remains 100% headless when the GUI is closed.
pub(crate) fn try_ipc_notify(
    vault: &StudioVault,
    request: IpcRequest,
) -> (bool, Option<IpcResponse>) {
    let sock_path = vh_mcp::default_socket_path();
    if !sock_path.exists() {
        return (false, None);
    }
    let resp = vh_mcp::call_or_fallback(&sock_path, vault, request);
    (resp.ok, Some(resp))
}

pub(crate) fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub(crate) fn sanitize_stem(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "clip".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn resolve_vault(arg: Option<PathBuf>) -> PathBuf {
    arg.unwrap_or_else(|| PathBuf::from("studio-vault"))
}

pub(crate) fn confine_output_path(path: &Path) -> Result<ConfinedPath> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => std::env::current_dir()?,
    };
    std::fs::create_dir_all(&parent)?;
    let file_name = path
        .file_name()
        .context("output path must include a file name")?;
    Ok(ConfinedPath::new(&parent, Path::new(file_name))?)
}

pub(crate) fn load_and_clean_words(words_json: &Path) -> Result<(Vec<WordStamp>, usize)> {
    let raw = vh_transcript::read_transcript_text(words_json)
        .with_context(|| format!("failed to read words JSON at {}", words_json.display()))?;
    let mut words: Vec<WordStamp> = vh_transcript::parse_parakeet_words(&raw)
        .with_context(|| format!("failed to parse words JSON at {}", words_json.display()))?;
    let applied_fixes = apply_mishear_dictionary(&mut words);
    Ok((words, applied_fixes))
}

pub(crate) fn write_text_file(out: &Path, body: &str) -> Result<()> {
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out, body)?;
    Ok(())
}

pub(crate) fn find_project_words_json(project_dir: &Path) -> Option<PathBuf> {
    let direct = [
        project_dir.join("work").join("transcript.words.json"),
        project_dir.join("work").join("words.json"),
    ];
    for cand in direct {
        if cand.is_file() {
            return Some(cand);
        }
    }
    for sub in ["work", "deliverables", "inputs"] {
        let dir = project_dir.join(sub);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut matches: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with(".words.json"))
            })
            .collect();
        matches.sort();
        if let Some(first) = matches.into_iter().next() {
            return Some(first);
        }
    }
    None
}

fn main() {
    vh_core::fs::ignore_file_size_signal();
    match run() {
        Ok(0) => {}
        Ok(code) => std::process::exit(code),
        Err(err) => {
            let out = serde_json::json!({ "ok": false, "error": format!("{err:#}") });
            if COMPACT_JSON_OUTPUT.load(Ordering::Relaxed) {
                println!("{out}");
            } else {
                match serde_json::to_string_pretty(&out) {
                    Ok(rendered) => println!("{rendered}"),
                    Err(_) => println!("{out}"),
                }
            }
            std::process::exit(2);
        }
    }
}

fn run() -> Result<i32> {
    EMITTED_NOT_OK.store(false, Ordering::Relaxed);
    COMPACT_JSON_OUTPUT.store(false, Ordering::Relaxed);
    run_cli(Cli::parse())
}

fn failure_errno(err: &anyhow::Error) -> Option<i32> {
    vh_core::failure::raw_errno(err.chain())
}

fn extract_cli_context(command: &Commands) -> (Option<String>, Option<String>) {
    match command {
        Commands::Verify { slug, .. } | Commands::Deliver { slug, .. } => {
            (None, Some(slug.clone()))
        }
        Commands::Produce { action } => match action {
            ProduceAction::Run(a) => (Some("run".to_owned()), Some(a.slug_str().to_owned())),
            ProduceAction::Start(a) => (Some("start".to_owned()), Some(a.slug_str().to_owned())),
            ProduceAction::Status { slug } => (Some("status".to_owned()), Some(slug.clone())),
            ProduceAction::Cancel { slug } => (Some("cancel".to_owned()), Some(slug.clone())),
        },
        Commands::Qc { action } => match action {
            QcAction::Visual { slug, .. } => (Some("visual".to_owned()), Some(slug.clone())),
            QcAction::AntiSlideshow { .. } => (Some("anti-slideshow".to_owned()), None),
            QcAction::Caption { slug, .. } => (Some("caption".to_owned()), slug.clone()),
        },
        Commands::Director { action } => {
            let (sub, slug) = action.failure_context();
            (Some(sub.to_owned()), slug.map(str::to_owned))
        }
        Commands::Timeline { action } => {
            let (sub, slug) = action.failure_context();
            (Some(sub.to_owned()), slug.map(str::to_owned))
        }
        Commands::Project { .. } => (Some("project".to_owned()), None),
        Commands::AuditMcp(_) => (Some("audit-mcp".to_owned()), None),
        Commands::Sculta { .. } => (Some("sculta".to_owned()), None),
        _ => (None, None),
    }
}

fn run_cli(cli: Cli) -> Result<i32> {
    COMPACT_JSON_OUTPUT.store(cli.json, Ordering::Relaxed);
    let vault_root = resolve_vault(cli.vault);
    let (subcommand, project_slug) = extract_cli_context(&cli.command);
    let operation = match &cli.command {
        Commands::Media {
            action: MediaAction::Import { .. },
        } => "import",
        Commands::Timeline {
            action: TimelineAction::Render { .. },
        }
        | Commands::Edl { .. }
        | Commands::Rights {
            action: RightsAction::ExportAttributions { .. },
        } => "export",
        Commands::Timeline {
            action: TimelineAction::Show { .. },
        } => "load",
        Commands::Timeline { .. } => "save",
        Commands::Transcript {
            action: TranscriptAction::Transcribe { .. },
        } => "transcribe",
        Commands::Sculta { .. } => "sculta",
        Commands::Mcp(_) => "mcp",
        Commands::AuditMcp(_) => "audit-mcp",
        Commands::Install(_) => "install",
        Commands::Uninstall(_) => "uninstall",
        Commands::Connect(_) => "connect",
        Commands::App { .. } => "app",
        Commands::Brain { .. } => "brain",
        Commands::Skills { .. } => "skills",
        Commands::Workflows { .. } => "workflows",
        Commands::Agents { .. } => "agents",
        Commands::Chat { .. } => "chat",
        Commands::Laya { .. } => "laya",
        Commands::Doctor => "doctor",
        Commands::Project { .. } => "project",
        Commands::Plan { .. } => "plan",
        Commands::Packaging { .. } => "packaging",
        Commands::Files { .. } => "files",
        Commands::Rights { .. } => "rights",
        Commands::Media { .. } => "media",
        Commands::Audio { .. } => "audio",
        Commands::Archive { .. } => "archive",
        Commands::Stock { .. } => "stock",
        Commands::Review { .. } => "review",
        Commands::Annotation { .. } => "annotation",
        Commands::Approval { .. } => "approval",
        Commands::Verify { .. } => "verify",
        Commands::Scorecard { .. } => "scorecard",
        Commands::Task { .. } => "task",
        Commands::Polish { .. } => "polish",
        Commands::Deliver { .. } => "deliver",
        Commands::Route { .. } => "route",
        Commands::Fframes { .. } => "fframes",
        Commands::Remotion { .. } => "remotion",
        Commands::HuashuMotion { .. } => "huashu-motion",
        Commands::HuashuArt { .. } => "huashu-art",
        Commands::HuashuDesign { .. } => "huashu-design",
        Commands::Nuwa { .. } => "nuwa",
        Commands::Darwin { .. } => "darwin",
        Commands::Forensics { .. } => "forensics",
        Commands::Captions { .. } => "captions",
        Commands::Critic { .. } => "critic",
        Commands::Design { .. } => "design",
        Commands::StyleTeardown { .. } => "style-teardown",
        Commands::Flow { .. } => "flow",
        Commands::Director { .. } => "director",
        Commands::Produce { .. } => "produce",
        Commands::Qc { .. } => "qc",
        Commands::Transcript { .. } => "transcript",
        Commands::Cache { .. } => "cache",
    };
    let result = dispatch(&vault_root, cli.command, cli.json);
    if !matches!(result, Ok(0)) {
        let errno = result.as_ref().err().and_then(failure_errno);
        let exit_code = match &result {
            Ok(code) => Some(*code),
            Err(_) => Some(2),
        };
        let message = match &result {
            Ok(code) => Some(format!("command returned non-zero status {code}")),
            Err(err) => Some(format!("{err:#}")),
        };
        vh_core::failure::record_with_context(
            &vault_root,
            "cli",
            operation,
            &vh_core::failure::FailureContext {
                subcommand,
                exit_code,
                errno,
                project_slug,
                unit_id: None,
                message,
            },
        );
    }
    result
}

fn dispatch(root: &Path, command: Commands, json: bool) -> Result<i32> {
    let vault = StudioVault::new(root);

    match command {
        Commands::Sculta { action } => return commands_sculta::run(&vault, action, json),
        Commands::Mcp(args) => {
            handle_mcp(&vault, args)?;
        }
        Commands::AuditMcp(args) => {
            return Ok(run_audit_mcp_cli(&args, json));
        }
        Commands::Install(args) => {
            let out = run_install(&args, vault.root())?;
            emit_json(&out)?;
        }
        Commands::Uninstall(args) => {
            let out = run_uninstall(&args, vault.root())?;
            emit_json(&out)?;
        }
        Commands::Connect(args) => {
            let out = run_connect(&args, vault.root())?;
            emit_json(&out)?;
        }
        Commands::App { action } => handle_app(&vault, action)?,
        Commands::Brain { action } => handle_brain(&vault, action)?,
        Commands::Skills { action } => handle_skills(&vault, action)?,
        Commands::Workflows { action } => handle_workflows(&vault, action)?,
        Commands::Agents { action } => handle_agents(&vault, action)?,
        Commands::Chat { action } => handle_chat(&vault, action)?,
        Commands::Laya { action } => handle_laya(action)?,
        Commands::Doctor => handle_doctor(&vault)?,
        Commands::Project { action } => handle_project(&vault, action)?,
        Commands::Plan { action } => handle_plan(&vault, action)?,
        Commands::Packaging { action } => handle_packaging(&vault, action)?,
        Commands::Files { action } => handle_files(&vault, action)?,
        Commands::Rights { action } => handle_rights(&vault, action)?,
        Commands::Media { action } => handle_media(&vault, action)?,
        Commands::Audio { action } => handle_audio(&vault, action)?,
        Commands::Archive { action } => handle_archive(&vault, action)?,
        Commands::Stock { action } => handle_stock(&vault, action)?,
        Commands::Review { action } => handle_review(&vault, action)?,
        Commands::Annotation { action } => handle_annotation(&vault, action)?,
        Commands::Approval { action } => handle_approval(&vault, action)?,
        Commands::Verify { slug, input } => handle_verify(&vault, &slug, input.as_deref())?,
        Commands::Scorecard { action } => handle_scorecard(&vault, action)?,
        Commands::Task { action } => handle_task(&vault, action)?,
        Commands::Polish { action } => handle_polish(&vault, action)?,
        Commands::Deliver { slug, caveats } => handle_deliver(&vault, &slug, &caveats)?,
        Commands::Route {
            prompt,
            talking_head,
            react_21st,
            fframes,
            overlays,
        } => {
            let intent = vh_codefilm::ProductionIntent {
                has_live_camera_or_screen: talking_head,
                needs_talking_head_polish: talking_head,
                needs_react_ui_mockups_or_21st: react_21st,
                needs_high_speed_vector_or_shader_motion: fframes,
                needs_alpha_overlays_over_footage: overlays,
                target_fps: 30,
                prompt_summary: prompt,
            };
            handle_route(&intent)?;
        }
        Commands::Fframes { action } => handle_fframes(&vault, action)?,
        Commands::Remotion { action } => handle_remotion(&vault, action)?,
        Commands::HuashuMotion { action } => handle_huashu_motion(&vault, action)?,
        Commands::HuashuArt { action } => handle_huashu_art(&vault, action)?,
        Commands::HuashuDesign { action } => handle_huashu_design(&vault, action)?,
        Commands::Nuwa { action } => handle_nuwa(&vault, action)?,
        Commands::Darwin { action } => handle_darwin(&vault, action)?,
        Commands::Forensics { action } => handle_forensics(&vault, action)?,
        Commands::Captions { action } => handle_captions(action)?,
        Commands::Critic { action } => handle_critic(&vault, action)?,
        Commands::Design { action } => handle_design(&vault, action)?,
        Commands::Edl { action } => handle_edl(&vault, action)?,
        Commands::StyleTeardown { src, out_dir } => handle_style_teardown(&src, &out_dir)?,
        Commands::Flow { action } => handle_flow(&vault, action)?,
        Commands::Director { action } => handle_director(&vault, action)?,
        Commands::Produce { action } => return handle_produce(&vault, action),
        Commands::Timeline { action } => handle_timeline(&vault, action)?,
        Commands::Qc { action } => handle_qc(&vault, action)?,
        Commands::Transcript { action } => handle_transcript(&vault, action)?,
        Commands::Cache { action } => handle_cache(&vault, action)?,
    }
    if EMITTED_NOT_OK.load(Ordering::Relaxed) {
        Ok(1)
    } else {
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_core::EngineKind;
    use vh_runtime::build_mcp_attachment_for_run;

    #[test]
    fn regression_logs_nested_errno() {
        let cause = anyhow::Error::new(std::io::Error::from_raw_os_error(13)).context("private");
        let err = anyhow::Error::new(std::io::Error::other(cause.into_boxed_dyn_error()));
        assert_eq!(failure_errno(&err), Some(13));
    }

    #[test]
    fn regression_logs_project() {
        let root = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from([
            "clipnic",
            "--vault",
            root.path().to_str().unwrap(),
            "project",
            "show",
            "--slug",
            "missing",
        ]);
        assert!(!matches!(run_cli(cli), Ok(0)));
        let raw = std::fs::read_to_string(root.path().join("_system/logs/failures.jsonl")).unwrap();
        let entry: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(entry["operation"], "project");
    }

    #[test]
    fn failed_import_logs_only_metadata() {
        let root = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from([
            "clipnic",
            "--vault",
            root.path().to_str().unwrap(),
            "media",
            "import",
            "--slug",
            "demo",
            "--src",
            "private-prompt-secret.mov",
        ]);
        assert!(run_cli(cli).is_err());
        let raw = std::fs::read_to_string(root.path().join("_system/logs/failures.jsonl")).unwrap();
        assert!(!raw.contains("secret") && !raw.contains(root.path().to_str().unwrap()));
        let entry: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(entry["operation"], "import");
        assert_eq!(entry["source"], "cli");
        assert_eq!(entry["exit_code"], 2);
        assert_eq!(entry["clipnic_version"], env!("CARGO_PKG_VERSION"));
        assert!(entry["message"].as_str().is_some_and(|m| !m.is_empty()));
    }

    #[test]
    fn regression_p4_cli_failure_records_actionable_context() {
        let root = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from([
            "clipnic",
            "--vault",
            root.path().to_str().unwrap(),
            "qc",
            "visual",
            "--slug",
            "empty-proj",
        ]);
        assert_eq!(run_cli(cli).unwrap(), 1);
        let raw = std::fs::read_to_string(root.path().join("_system/logs/failures.jsonl")).unwrap();
        let entry: serde_json::Value = serde_json::from_str(raw.trim()).unwrap();
        assert_eq!(entry["operation"], "qc");
        assert_eq!(entry["subcommand"], "visual");
        assert_eq!(entry["project_slug"], "empty-proj");
        assert_eq!(entry["exit_code"], 1);
        assert_eq!(entry["clipnic_version"], env!("CARGO_PKG_VERSION"));
        assert!(entry["message"].as_str().is_some_and(|m| !m.is_empty()));
    }

    #[test]
    fn mcp_attachment_argv_contract_parses_cleanly() {
        let vault_root = Path::new("/tmp/vhp-studio-vault");
        let sock_path = Path::new("/tmp/vhp.sock");
        let att = build_mcp_attachment_for_run(
            Path::new("/usr/local/bin/clipnic"),
            vault_root,
            Some("demo-film"),
            Some(sock_path),
            EngineKind::Claude,
        );

        let mut argv = vec!["clipnic".to_owned()];
        argv.extend(att.args.clone());
        let parsed =
            Cli::try_parse_from(&argv).expect("clipnic mcp attachment argv must parse cleanly");
        assert_eq!(parsed.vault.as_deref(), Some(vault_root));
        match parsed.command {
            Commands::Mcp(mcp) => {
                assert!(matches!(mcp.transport, crate::commands_studio::McpTransportArg::Stdio));
                assert_eq!(mcp.project.as_deref(), Some("demo-film"));
            }
            _ => panic!("expected Commands::Mcp"),
        }

        // Also verify without --project
        let att_no_proj = build_mcp_attachment_for_run(
            Path::new("/usr/local/bin/clipnic"),
            vault_root,
            None,
            None,
            EngineKind::Codex,
        );
        let mut argv2 = vec!["clipnic".to_owned()];
        argv2.extend(att_no_proj.args);
        let parsed2 = Cli::try_parse_from(&argv2)
            .expect("clipnic mcp attachment argv without --project must parse cleanly");
        assert_eq!(parsed2.vault.as_deref(), Some(vault_root));
        match parsed2.command {
            Commands::Mcp(mcp) => {
                assert!(matches!(mcp.transport, crate::commands_studio::McpTransportArg::Stdio));
                assert!(mcp.project.is_none());
            }
            _ => panic!("expected Commands::Mcp"),
        }
    }
}

#[cfg(test)]
mod gap_attack_transcript_lock;
