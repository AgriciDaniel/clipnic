//! Media, audio/earshot, open archive, stock, transcript, polish, forensics, QC,
//! code-film (`FFrames` / `Remotion`), Flow, and cache CLI handlers.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use vh_codefilm::{
    BUNDLED_TRANSITION_PRESETS, BUNDLED_VIDEO_COMPONENTS, DesignTokenSet, FFramesAdapter,
    FlowProjectManifest, PaidApiApprovalProof, PreviewRequest, ReaVideoAdapter,
    Remotion21stAdapter, RenderAdapter, RenderRequest, ScaffoldRequest, PaidJob, VeoFetch,
    check_before_paying, check_model_in_service,
    extract_style_teardown, flow_doctor, flow_shot_action_hash, generate_contact_sheet,
    fetch_paid_video, generate_veo_official_api, read_paid_jobs,
    import_flow_clip, init_flow_manifest, install_21st_component_scanned, search_21st_components,
    validate_flow_manifest,
};
use vh_core::{ActionClass, ApprovalDecision, ClientRequestId, ConfinedPath, ProjectSlug};
use vh_ledger::Ledger;
use vh_media::{
    AntiSlideshowConfig, GuardConfig, OpenArchiveItem, OpenArchiveProvider,
    extract_preview_frame_png, guarded_trim_and_promote, probe_json, reject_url_or_symlink,
    sha256_file,
};
use vh_transcript::{
    CaptionQcConfig, RoughCutConfig, build_cues_2x42, detect_rough_cut_candidates,
    lint_caption_cues, render_ass_1440p, render_remotion_captions_json, render_webvtt,
};
use vh_vault::StudioVault;

use crate::{
    confine_output_path, emit_json, find_project_words_json, load_and_clean_words, sanitize_stem,
    write_text_file,
};

#[derive(Subcommand)]
pub enum MediaAction {
    /// Inspect media streams and format metadata via `FFprobe`.
    Probe {
        /// Repeat for ordered per-file results with up to four concurrent probes.
        #[arg(long, required = true)]
        input: Vec<PathBuf>,
    },
    /// Trim a local media clip and atomically promote it to `deliverables/`.
    PromoteTrim {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        out_name: String,
        #[arg(long, default_value_t = 0.0)]
        start_sec: f64,
        #[arg(long)]
        duration_sec: Option<f64>,
        #[arg(long, default_value = "Rune (Media Engineer)")]
        role: String,
    },
    /// Generate a tiled PNG contact sheet from a local video file.
    #[command(name = "contact-sheet")]
    ContactSheet {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 3)]
        cols: u32,
        #[arg(long, default_value_t = 2)]
        rows: u32,
    },
    /// Scan a project's confined media bin (`inputs/`, `deliverables/`, `work/`).
    #[command(name = "bin-scan")]
    BinScan {
        #[arg(long)]
        slug: String,
    },
    /// Copy a local media file into a project's confined directory and compute its SHA-256.
    Import {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        src: PathBuf,
        #[arg(long = "out-name")]
        out_name: Option<String>,
        #[arg(long, default_value = "inputs")]
        subdir: String,
    },
    /// Inspect a confined project media file (`probe`, `frame`, or `contact-sheet`).
    #[command(name = "look-at-shot")]
    LookAtShot {
        #[arg(long)]
        slug: String,
        #[arg(long = "rel-path")]
        rel_path: String,
        #[arg(long, default_value = "probe")]
        mode: String,
        #[arg(long = "timestamp-ms", default_value_t = 0)]
        timestamp_ms: u64,
        #[arg(long, default_value_t = 3)]
        cols: u32,
        #[arg(long, default_value_t = 2)]
        rows: u32,
    },
}

#[derive(Subcommand)]
pub enum AudioAction {
    /// Local procedural SFX and audio description via `earshot`.
    Earshot {
        #[command(subcommand)]
        action: EarshotAction,
    },
    /// List local sound library assets in the studio vault and personal SFX folder.
    #[command(name = "sounds-list")]
    SoundsList {
        #[arg(long)]
        group: Option<String>,
        #[arg(long)]
        query: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum EarshotAction {
    /// Check `earshot` CLI availability and model status.
    Doctor,
    /// Describe an audio file using `earshot describe --json`.
    Describe {
        #[arg(long)]
        input: PathBuf,
    },
    /// Synthesize procedural SFX variations into a confined output path.
    Make {
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 3)]
        variations: u8,
    },
    /// Build a procedural SFX asset and recipe sidecar without playback.
    Build {
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum ArchiveAction {
    /// Search Wikimedia Commons, Internet Archive, or NASA open archival media.
    Search {
        #[arg(long, default_value = "wikimedia")]
        provider: String,
        #[arg(long)]
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: u32,
    },
    /// Download a validated archival asset into a project's `inputs/` directory.
    Download {
        #[arg(long)]
        slug: String,
        #[arg(long, default_value = "wikimedia")]
        provider: String,
        #[arg(long)]
        url: String,
        #[arg(long = "out-name")]
        out_name: String,
        #[arg(long, default_value = "Archival Asset")]
        title: String,
        #[arg(long, default_value = "Unknown")]
        author: String,
        #[arg(long, default_value = "Public Domain / CC")]
        license: String,
        #[arg(long = "source-url")]
        source_url: Option<String>,
        #[arg(long = "verify-decode")]
        verify_decode: bool,
    },
}

#[derive(Subcommand)]
pub enum StockAction {
    /// Search confined stock footage and photos via `Pexels`.
    Search {
        #[arg(long)]
        query: String,
        #[arg(long = "media-type", default_value = "video")]
        media_type: String,
        #[arg(long = "per-page", default_value_t = 12)]
        per_page: u32,
    },
    /// Download a validated Pexels stock asset into a project's `inputs/` directory.
    Download {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        url: String,
        #[arg(long = "out-name")]
        out_name: String,
        #[arg(long, default_value = "Pexels Stock")]
        title: String,
        #[arg(long, default_value = "Pexels Creator")]
        creator: String,
        #[arg(long = "media-type", default_value = "video")]
        media_type: String,
    },
}

#[derive(Subcommand)]
pub enum TranscriptAction {
    /// Mine long-to-short highlight candidates from project word-level transcripts.
    Mine {
        #[arg(long)]
        slug: String,
        #[arg(long = "min-sec", default_value_t = 15.0)]
        min_sec: f64,
        #[arg(long = "max-sec", default_value_t = 58.0)]
        max_sec: f64,
        #[arg(long = "max-results", default_value_t = 5)]
        max_results: usize,
    },
    /// Transcribe a recording with local transcription into `work/transcript.words.json` plus
    /// captions (`.srt`, `.ass`, `.vtt`, `.remotion.json`). Fails on an empty transcript.
    Transcribe {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        input: PathBuf,
    },
    /// Detect rough-cut silence, filler, and repeated-take candidates.
    #[command(name = "rough-cut")]
    RoughCut {
        #[arg(long)]
        slug: Option<String>,
        #[arg(long = "words-json")]
        words_json: Option<PathBuf>,
    },
    /// Lint caption cues built from word timestamps for reading speed, length, and overlaps.
    #[command(name = "caption-qc")]
    CaptionQc {
        #[arg(long)]
        slug: Option<String>,
        #[arg(long = "words-json")]
        words_json: Option<PathBuf>,
    },
    /// Export 1440p `.ass` captions from project or explicit `words.json`.
    #[command(name = "export-ass")]
    ExportAss {
        #[arg(long)]
        slug: Option<String>,
        #[arg(long = "words-json")]
        words_json: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Export `WebVTT` captions from project or explicit `words.json`.
    #[command(name = "export-vtt")]
    ExportVtt {
        #[arg(long)]
        slug: Option<String>,
        #[arg(long = "words-json")]
        words_json: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum PolishAction {
    /// Run the native talking-head finishing chain (pitch, EQ, -14 LUFS master, trim, QA strips).
    Full {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value = "part1")]
        stem: String,
    },
    /// Run the voice-only screen-recording polish script (`polish.sh voice`).
    #[command(name = "voice-only")]
    VoiceOnly {
        #[arg(long)]
        input: PathBuf,
        #[arg(long = "offset-sec", default_value_t = 0.0, allow_hyphen_values = true)]
        offset_sec: f64,
        #[arg(long = "head-cut-sec")]
        head_cut_sec: Option<f64>,
        #[arg(long = "zoom-out")]
        zoom_out: bool,
        #[arg(long = "music-track")]
        music_track: Option<PathBuf>,
    },
    /// Non-destructive cut keeping `<stem>.uncut.mp4`, kept cut, and remainder.
    Cut {
        #[arg(long)]
        input: PathBuf,
        #[arg(long = "end-sec")]
        end_sec: f64,
        #[arg(long = "start-sec", default_value_t = 0.0)]
        start_sec: f64,
    },
}

#[derive(Subcommand)]
pub enum ForensicsAction {
    /// Analyze a video's shot cuts, cadence, keyframes, and write `VIDEO.md`.
    Analyze {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        input: PathBuf,
        #[arg(long = "out-rel", default_value = "work/forensics")]
        out_rel: PathBuf,
        #[arg(long = "scene-threshold", default_value_t = 0.3)]
        scene_threshold: f64,
        #[arg(long = "max-keyframes", default_value_t = 8)]
        max_keyframes: usize,
    },
    /// Compare a motion-cloned candidate video against a reference video via SSIM + strip.
    #[command(name = "compare-clone")]
    CompareClone {
        #[arg(long)]
        reference: PathBuf,
        #[arg(long)]
        candidate: PathBuf,
        #[arg(long = "out-dir")]
        out_dir: PathBuf,
        #[arg(long, default_value_t = 6)]
        samples: usize,
    },
}

#[derive(Subcommand)]
pub enum QcAction {
    /// Run deterministic visual, framing, motion-rhythm, and secret-pattern quality checks.
    Visual {
        #[arg(long)]
        slug: String,
        /// Optional video file path to inspect (defaults to promoted deliverable, else latest production output).
        #[arg(long)]
        input: Option<PathBuf>,
    },
    /// Run the bounded `FFmpeg` `freezedetect` anti-slideshow gate on a video file.
    #[command(name = "anti-slideshow")]
    AntiSlideshow {
        #[arg(long)]
        input: PathBuf,
    },
    /// Run deterministic caption QC linting on a project or explicit `words.json`.
    Caption {
        #[arg(long)]
        slug: Option<String>,
        #[arg(long = "words-json")]
        words_json: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum FFramesAction {
    Doctor,
    New {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "Built with native Rust FFrames")]
        subtitle: String,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        #[arg(long, default_value_t = 8.0)]
        duration: f32,
    },
    Preview {
        #[arg(long)]
        sandbox: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    Render {
        #[arg(long)]
        sandbox: PathBuf,
        #[arg(long)]
        dest: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum RemotionAction {
    Doctor,
    Categories,
    Components,
    #[command(name = "search-21st")]
    Search21st {
        #[arg(long)]
        query: String,
    },
    #[command(name = "add-21st")]
    Add21st {
        #[arg(long)]
        component: String,
        #[arg(long)]
        sandbox: PathBuf,
    },
    New {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "Built with Remotion v4 + 21st.dev")]
        subtitle: String,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        #[arg(long, default_value_t = 8.0)]
        duration: f32,
    },
    Preview {
        #[arg(long)]
        sandbox: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    Render {
        #[arg(long)]
        sandbox: PathBuf,
        #[arg(long)]
        dest: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum CaptionsAction {
    ExportRemotion {
        #[arg(long)]
        words_json: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    ExportVtt {
        #[arg(long)]
        words_json: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum FlowAction {
    Doctor,
    Init {
        #[arg(long)]
        slug: String,
    },
    Validate {
        #[arg(long)]
        slug: String,
    },
    #[command(name = "import-clip")]
    ImportClip {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        src: PathBuf,
    },
    #[command(name = "generate-api")]
    GenerateApi {
        #[arg(long)]
        slug: String,
        #[arg(long = "shot-id")]
        shot_id: String,
        #[arg(long = "approval-id")]
        approval_id: String,
        /// How long to wait for the video. The payment is recorded either way.
        #[arg(long = "wait-sec", default_value_t = 600)]
        wait_sec: u64,
    },
    /// Fetch videos that were paid for and are not here yet. Free, and can be repeated.
    Fetch {
        #[arg(long)]
        slug: String,
        #[arg(long = "shot-id")]
        shot_id: Option<String>,
        #[arg(long = "wait-sec", default_value_t = 0)]
        wait_sec: u64,
    },
}

#[derive(Clone, Copy, Subcommand)]
pub enum CacheAction {
    Inspect,
    Prune,
}

fn inspect_file(path: &Path) -> Result<serde_json::Value> {
    let raw = probe_json(path).context("ffprobe failed to inspect the media file")?;
    Ok(serde_json::from_str(&raw)?)
}

fn probe_files(inputs: &[PathBuf]) -> Vec<serde_json::Value> {
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    let mut results = vec![serde_json::Value::Null; inputs.len()];
    let chunk = inputs.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        for (paths, rows) in inputs.chunks(chunk).zip(results.chunks_mut(chunk)) {
            scope.spawn(move || {
                for (path, row) in paths.iter().zip(rows) {
                    let input = path.to_string_lossy();
                    *row = match inspect_file(path) {
                        Ok(probe) => serde_json::json!({"input": input, "ok": true, "probe": probe}),
                        Err(e) => serde_json::json!({"input": input, "ok": false, "error": format!("{e:#}")}),
                    };
                }
            });
        }
    });
    results
}

pub fn handle_media(vault: &StudioVault, action: MediaAction) -> Result<()> {
    match action {
        MediaAction::Probe { input } => {
            if let [path] = input.as_slice() {
                return emit_json(&serde_json::json!({ "ok": true, "probe": inspect_file(path)? }));
            }
            let results = probe_files(&input);
            let ok = results.iter().all(|row| row["ok"] == true);
            emit_json(&serde_json::json!({ "ok": ok, "results": results }))
        }
        MediaAction::PromoteTrim {
            slug,
            input,
            out_name,
            start_sec,
            duration_sec,
            role,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let deliv_dir = proj_dir.join("deliverables");
            let dest = ConfinedPath::new(&deliv_dir, Path::new(&out_name))?;
            let (hash, probe) = guarded_trim_and_promote(
                &input,
                &dest,
                start_sec,
                duration_sec,
                &GuardConfig::default(),
            )?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let seq = ledger.record_promoted_artifact(
                &slug,
                hash,
                &format!("deliverables/{out_name}"),
                "promoted-cut",
                &probe,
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
                "sha256": hash,
                "path": dest.as_path(),
            }))
        }
        MediaAction::ContactSheet {
            input,
            out,
            cols,
            rows,
        } => {
            let dest = confine_output_path(&out)?;
            let written = generate_contact_sheet(&input, &dest, cols, rows)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "path": written,
                "cols": cols,
                "rows": rows,
            }))
        }
        MediaAction::BinScan { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let items = vault.scan_project_media_bin(&slug)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "count": items.len(),
                "items": items,
            }))
        }
        MediaAction::Import {
            slug,
            src,
            out_name,
            subdir,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            reject_url_or_symlink(&src)?;
            if !src.is_file() {
                bail!("source file does not exist: {}", src.display());
            }
            if !matches!(subdir.as_str(), "inputs" | "work" | "deliverables") {
                bail!("subdir must be inputs|work|deliverables");
            }
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let target_dir = proj_dir.join(&subdir);
            let file_name = out_name.unwrap_or_else(|| {
                src.file_name().map_or_else(
                    || "imported.bin".to_owned(),
                    |n| n.to_string_lossy().into_owned(),
                )
            });
            let dest = ConfinedPath::new(&target_dir, Path::new(&file_name))?;
            if dest.as_path().exists() {
                bail!("destination already exists: {}", dest.as_path().display());
            }
            vh_core::fs::copy_atomic(&src, dest.as_path())?;
            let hash = sha256_file(dest.as_path())?;
            let probe = probe_json(dest.as_path())
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "rel_path": format!("{subdir}/{file_name}"),
                "path": dest.as_path(),
                "sha256": hash,
                "probe": probe,
            }))
        }
        MediaAction::LookAtShot {
            slug,
            rel_path,
            mode,
            timestamp_ms,
            cols,
            rows,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.project_dir(&slug);
            let rel = vh_mcp::mcp2::catalog::normalize_safe_rel_path(&rel_path)
                .map_err(|_| anyhow::anyhow!("invalid rel_path '{rel_path}'"))?;
            let confined = ConfinedPath::new(&proj_dir, &rel)?;
            reject_url_or_symlink(confined.as_path())?;
            if !confined.as_path().is_file() {
                bail!("media file not found: {}", confined.as_path().display());
            }
            let sha = sha256_file(confined.as_path())?;
            let probe = probe_json(confined.as_path())
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
            let mut output_rel_path = None;
            let look_dir = proj_dir.join("work").join("look");
            match mode.trim().to_ascii_lowercase().as_str() {
                "probe" => {}
                "frame" => {
                    std::fs::create_dir_all(&look_dir)?;
                    let out_rel = format!("work/look/frame-{}.png", ulid::Ulid::new());
                    let out_confined = ConfinedPath::new(&proj_dir, Path::new(&out_rel))?;
                    let bytes = extract_preview_frame_png(confined.as_path(), timestamp_ms, 960)?;
                    std::fs::write(out_confined.as_path(), bytes)?;
                    output_rel_path = Some(out_rel);
                }
                "contact-sheet" | "contact_sheet" => {
                    std::fs::create_dir_all(&look_dir)?;
                    let out_rel = format!("work/look/sheet-{}.png", ulid::Ulid::new());
                    let out_confined = ConfinedPath::new(&proj_dir, Path::new(&out_rel))?;
                    generate_contact_sheet(confined.as_path(), &out_confined, cols, rows)?;
                    output_rel_path = Some(out_rel);
                }
                other => bail!("invalid mode '{other}' (expected probe|frame|contact-sheet)"),
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "mode": mode,
                "rel_path": rel_path,
                "sha256": sha,
                "output_rel_path": output_rel_path,
                "probe": probe,
            }))
        }
    }
}

pub fn handle_audio(vault: &StudioVault, action: AudioAction) -> Result<()> {
    match action {
        AudioAction::Earshot { action } => {
            let adapter = vh_media::earshot::EarshotAdapter::default();
            match action {
                EarshotAction::Doctor => {
                    let report = adapter.doctor();
                    emit_json(&serde_json::json!({
                        "ok": report.installed,
                        "report": report,
                    }))
                }
                EarshotAction::Describe { input } => {
                    let desc = adapter.describe_audio(&input)?;
                    emit_json(&serde_json::json!({
                        "ok": true,
                        "description": desc,
                    }))
                }
                EarshotAction::Make {
                    prompt,
                    out,
                    variations,
                } => {
                    let dest = confine_output_path(&out)?;
                    let artifact = adapter.make_sfx(&prompt, &dest, variations)?;
                    emit_json(&serde_json::json!({
                        "ok": true,
                        "artifact": artifact,
                    }))
                }
                EarshotAction::Build { prompt, out } => {
                    let dest = confine_output_path(&out)?;
                    let artifact = adapter.build_sfx(&prompt, &dest)?;
                    emit_json(&serde_json::json!({
                        "ok": true,
                        "artifact": artifact,
                    }))
                }
            }
        }
        AudioAction::SoundsList { group, query } => {
            let mut items = vault.scan_sound_library();
            if let Some(ref g) = group {
                let needle = g.trim().to_ascii_lowercase();
                items.retain(|i| i.group.to_ascii_lowercase().contains(&needle));
            }
            if let Some(ref q) = query {
                let needle = q.trim().to_ascii_lowercase();
                items.retain(|i| {
                    i.title.to_ascii_lowercase().contains(&needle)
                        || i.description.to_ascii_lowercase().contains(&needle)
                        || i.tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(&needle))
                });
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "count": items.len(),
                "sounds": items,
            }))
        }
    }
}

fn parse_archive_provider(raw: &str) -> Result<OpenArchiveProvider> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "wikimedia" | "wikimedia-commons" | "wikimedia_commons" => {
            Ok(OpenArchiveProvider::WikimediaCommons)
        }
        "internet-archive" | "internet_archive" | "archive" => {
            Ok(OpenArchiveProvider::InternetArchive)
        }
        "nasa" => Ok(OpenArchiveProvider::Nasa),
        other => bail!("invalid archive provider '{other}' (wikimedia|internet-archive|nasa)"),
    }
}

pub fn handle_archive(vault: &StudioVault, action: ArchiveAction) -> Result<()> {
    match action {
        ArchiveAction::Search {
            provider,
            query,
            limit,
        } => {
            let prov = parse_archive_provider(&provider)?;
            let items = vh_media::open_archive::search_open_archive(prov, &query, limit)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "provider": prov,
                "query": query,
                "count": items.len(),
                "items": items,
            }))
        }
        ArchiveAction::Download {
            slug,
            provider,
            url,
            out_name,
            title,
            author,
            license,
            source_url,
            verify_decode,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let prov = parse_archive_provider(&provider)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let dest = ConfinedPath::new(&proj_dir.join("inputs"), Path::new(&out_name))?;
            let item = OpenArchiveItem {
                provider: prov,
                id: format!("cli-{}", ulid::Ulid::new()),
                title,
                author,
                license,
                media_type: "media".to_owned(),
                source_url: source_url.unwrap_or_else(|| url.clone()),
                download_url: url,
                thumbnail_url: None,
                width: None,
                height: None,
                duration_sec: None,
            };
            let attr =
                vh_media::open_archive::download_open_archive_asset(&item, &dest, verify_decode)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "attribution": attr,
            }))
        }
    }
}

pub fn handle_stock(vault: &StudioVault, action: StockAction) -> Result<()> {
    match action {
        StockAction::Search {
            query,
            media_type,
            per_page,
        } => {
            let items = vh_media::pexels::search_pexels(&query, &media_type, per_page)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "query": query,
                "media_type": media_type,
                "count": items.len(),
                "items": items,
            }))
        }
        StockAction::Download {
            slug,
            url,
            out_name,
            title,
            creator,
            media_type,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let dest = ConfinedPath::new(&proj_dir.join("inputs"), Path::new(&out_name))?;
            let item = vh_media::pexels::PexelsItem {
                id: format!("pexels-{}", ulid::Ulid::new()),
                media_type,
                title,
                creator: creator.clone(),
                source_url: url.clone(),
                thumbnail_url: String::new(),
                download_url: url,
                width: 0,
                height: 0,
                duration_sec: None,
                attribution: format!("Media by {creator} on Pexels"),
            };
            let sha = vh_media::pexels::download_pexels_to_confined(&item, &dest)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "path": dest.as_path(),
                "sha256": sha,
            }))
        }
    }
}

fn resolve_words_source(
    vault: &StudioVault,
    slug: Option<&str>,
    words_json: Option<&Path>,
) -> Result<PathBuf> {
    if let Some(p) = words_json {
        return Ok(p.to_path_buf());
    }
    if let Some(raw_slug) = slug {
        let parsed = ProjectSlug::parse(raw_slug)?;
        let proj_dir = vault.project_dir(&parsed);
        return find_project_words_json(&proj_dir).with_context(|| {
            format!(
                "no *.words.json transcript found inside {}",
                proj_dir.display()
            )
        });
    }
    bail!("provide either --slug or --words-json");
}

pub fn handle_transcript(vault: &StudioVault, action: TranscriptAction) -> Result<()> {
    match action {
        TranscriptAction::Mine {
            slug,
            min_sec,
            max_sec,
            max_results,
        } => {
            let words_path = resolve_words_source(vault, Some(&slug), None)?;
            let (words, applied_fixes) = load_and_clean_words(&words_path)?;
            let candidates =
                vh_transcript::build_short_candidates(&words, min_sec, max_sec, max_results);
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "source": words_path,
                "applied_fixes": applied_fixes,
                "count": candidates.len(),
                "candidates": candidates,
            }))
        }
        TranscriptAction::Transcribe { slug, input } => {
            let parsed = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&parsed)?;
            let recording = crate::commands_timeline::resolve_recording(&proj_dir, &input)?;
            let media = if recording.is_absolute() {
                recording.clone()
            } else {
                proj_dir.join(&recording)
            };
            let mut report = vh_mcp::mcp2::tools::transcribe_into_project(&proj_dir, &media)
                .map_err(anyhow::Error::msg)?;
            if let Some(obj) = report.as_object_mut() {
                obj.insert("slug".to_owned(), serde_json::json!(slug));
                obj.insert("input".to_owned(), serde_json::json!(recording));
            }
            emit_json(&report)
        }
        TranscriptAction::RoughCut { slug, words_json } => {
            let words_path = resolve_words_source(vault, slug.as_deref(), words_json.as_deref())?;
            let (words, applied_fixes) = load_and_clean_words(&words_path)?;
            let candidates = detect_rough_cut_candidates(&words, &RoughCutConfig::default());
            emit_json(&serde_json::json!({
                "ok": true,
                "source": words_path,
                "applied_fixes": applied_fixes,
                "count": candidates.len(),
                "candidates": candidates,
            }))
        }
        TranscriptAction::CaptionQc { slug, words_json } => {
            let words_path = resolve_words_source(vault, slug.as_deref(), words_json.as_deref())?;
            let (words, applied_fixes) = load_and_clean_words(&words_path)?;
            let cues = build_cues_2x42(&words);
            let report = lint_caption_cues(&cues, &CaptionQcConfig::default());
            emit_json(&serde_json::json!({
                "ok": report.pass,
                "source": words_path,
                "applied_fixes": applied_fixes,
                "cue_count": cues.len(),
                "report": report,
            }))
        }
        TranscriptAction::ExportAss {
            slug,
            words_json,
            out,
        } => {
            let words_path = resolve_words_source(vault, slug.as_deref(), words_json.as_deref())?;
            let (words, applied_fixes) = load_and_clean_words(&words_path)?;
            let cues = build_cues_2x42(&words);
            let rendered = render_ass_1440p(&cues);
            write_text_file(&out, &rendered)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "format": "ass-1440p",
                "source": words_path,
                "out": out,
                "cue_count": cues.len(),
                "applied_fixes": applied_fixes,
            }))
        }
        TranscriptAction::ExportVtt {
            slug,
            words_json,
            out,
        } => {
            let words_path = resolve_words_source(vault, slug.as_deref(), words_json.as_deref())?;
            let (words, applied_fixes) = load_and_clean_words(&words_path)?;
            let cues = build_cues_2x42(&words);
            let rendered = render_webvtt(&cues);
            write_text_file(&out, &rendered)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "format": "webvtt",
                "source": words_path,
                "out": out,
                "cue_count": cues.len(),
                "applied_fixes": applied_fixes,
            }))
        }
    }
}

pub fn handle_polish(vault: &StudioVault, action: PolishAction) -> Result<()> {
    match action {
        PolishAction::Full { slug, input, stem } => {
            let slug = ProjectSlug::parse(&slug)?;
            let safe_stem = sanitize_stem(&stem);
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let deliv_dir = proj_dir.join("deliverables");
            let res = vh_polish::run_native_finish_chain(
                &input,
                &deliv_dir,
                &safe_stem,
                &vh_polish::PolishConfig::default(),
            )?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let probe = probe_json(&res.clean_mp4)?;
            let seq = ledger.record_promoted_artifact(
                &slug,
                res.sha256,
                &format!("deliverables/{safe_stem}.clean.mp4"),
                "polished-master",
                &probe,
                "Echo (Audio Engineer)",
                &ClientRequestId::generate(),
            )?;
            let proj = ledger.get_project(&slug)?;
            let arts = ledger.list_artifacts(&slug)?;
            let reviews = ledger.list_reviews(&slug)?;
            vault.project_obsidian_view(&proj, &arts, &reviews)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "ledger_seq": seq,
                "loudness_status": if res.measured_lufs.is_some() { "measured" } else { "unmeasured" },
                "polish": res,
            }))
        }
        PolishAction::VoiceOnly {
            input,
            offset_sec,
            head_cut_sec,
            zoom_out,
            music_track,
        } => {
            let cfg = vh_polish::VoiceOnlyConfig {
                offset_sec,
                head_cut_sec,
                zoom_out,
                music_track,
            };
            let output = vh_polish::run_voice_only_script(&input, &cfg)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "mode": "voice-only",
                "output": output,
            }))
        }
        PolishAction::Cut {
            input,
            end_sec,
            start_sec,
        } => {
            let result = vh_polish::non_destructive_cut(&input, end_sec, start_sec)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "cut": result,
            }))
        }
    }
}

pub fn handle_forensics(vault: &StudioVault, action: ForensicsAction) -> Result<()> {
    match action {
        ForensicsAction::Analyze {
            slug,
            input,
            out_rel,
            scene_threshold,
            max_keyframes,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let adapter = ReaVideoAdapter::default();
            let report = adapter.analyze_video(
                &proj_dir,
                &input,
                &out_rel,
                scene_threshold,
                max_keyframes,
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "report": report,
            }))
        }
        ForensicsAction::CompareClone {
            reference,
            candidate,
            out_dir,
            samples,
        } => {
            let report = vh_media::anti_slideshow::compare_motion_clone(
                &reference, &candidate, &out_dir, samples,
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "report": report,
            }))
        }
    }
}

fn is_safe_regular_media_path(path: &std::path::Path) -> bool {
    let mut prefix = PathBuf::new();
    for comp in path.components() {
        prefix.push(comp.as_os_str());
        if matches!(
            prefix.to_str(),
            Some("/home" | "/var/run" | "/tmp" | "/var/tmp" | "/var/lock")
        ) {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&prefix)
            && meta.file_type().is_symlink()
        {
            return false;
        }
    }
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.file_type().is_file() && !m.file_type().is_symlink())
}

fn has_decodable_video_stream(path: &std::path::Path) -> bool {
    let Ok(raw) = vh_media::probe_json(path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    let has_video = val
        .get("streams")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|streams| {
            streams.iter().any(|s| {
                s.get("codec_type").and_then(serde_json::Value::as_str) == Some("video")
                    && s.get("width").and_then(serde_json::Value::as_u64).unwrap_or(0) > 0
                    && s.get("height").and_then(serde_json::Value::as_u64).unwrap_or(0) > 0
            })
        });
    has_video && vh_media::verify_outside_media(path, &|| false).is_ok()
}

pub fn handle_qc(vault: &StudioVault, action: QcAction) -> Result<()> {
    match action {
        QcAction::Visual { slug, input } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.project_dir(&slug);
            let latest_media = if let Some(explicit) = input {
                if is_safe_regular_media_path(&explicit) {
                    Some(explicit)
                } else {
                    return emit_json(&serde_json::json!({
                        "ok": false,
                        "status": "invalid_input",
                        "slug": slug,
                        "media_path": null,
                        "error": format!("input path '{}' is missing, not a regular file, or traverses a symlink", explicit.display()),
                    }));
                }
            } else {
                Ledger::open(&vault.ledger_path())
                    .ok()
                    .and_then(|ledger| ledger.list_artifacts(&slug).ok())
                    .and_then(|arts| {
                        arts.into_iter()
                            .map(|a| proj_dir.join(a.rel_path))
                            .find(|p| is_safe_regular_media_path(p))
                    })
                    .or_else(|| {
                        let deliv = proj_dir.join("deliverables");
                        std::fs::read_dir(deliv)
                            .ok()?
                            .flatten()
                            .map(|e| e.path())
                            .filter(|p| {
                                is_safe_regular_media_path(p)
                                    && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
                            })
                            .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
                    })
                    .or_else(|| {
                        vh_produce::read_production_raw(&proj_dir)
                            .ok()
                            .flatten()
                            .and_then(|p| p.output)
                            .and_then(|rel| {
                                vh_core::ConfinedPath::new(&proj_dir, std::path::Path::new(&rel))
                                    .ok()
                                    .map(|c| c.as_path().to_path_buf())
                                    .filter(|p| is_safe_regular_media_path(p))
                            })
                    })
                    .or_else(|| {
                        let fallback = proj_dir.join(format!("work/out/{}.mp4", slug.as_str()));
                        is_safe_regular_media_path(&fallback).then_some(fallback)
                    })
            };
            let timeline_opt = vh_timeline::TimelineHistory::load_if_exists(&proj_dir)
                .ok()
                .flatten()
                .map(|h| h.current.timeline);
            let summary = vh_score::run_visual_qc_summary(
                vault,
                &slug,
                latest_media.as_deref(),
                timeline_opt.as_ref(),
            );
            let Some(media_path) = latest_media else {
                return emit_json(&serde_json::json!({
                    "ok": false,
                    "status": "no_media",
                    "slug": slug,
                    "media_path": null,
                    "error": "no video media found for visual QC (pass --input or produce/promote a video first)",
                    "summary": summary,
                }));
            };
            if !has_decodable_video_stream(&media_path) {
                return emit_json(&serde_json::json!({
                    "ok": false,
                    "status": "undecodable_media",
                    "slug": slug,
                    "media_path": media_path,
                    "error": "media file has no decodable video stream or failed full decode",
                    "summary": summary,
                }));
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "status": "checked",
                "slug": slug,
                "media_path": media_path,
                "summary": summary,
            }))
        }
        QcAction::AntiSlideshow { input } => {
            let report = vh_media::anti_slideshow::run_anti_slideshow_gate(
                &input,
                &AntiSlideshowConfig::default(),
            )?;
            emit_json(&serde_json::json!({
                "ok": report.pass,
                "report": report,
            }))
        }
        QcAction::Caption { slug, words_json } => {
            let words_path = resolve_words_source(vault, slug.as_deref(), words_json.as_deref())?;
            let (words, applied_fixes) = load_and_clean_words(&words_path)?;
            let cues = build_cues_2x42(&words);
            let report = lint_caption_cues(&cues, &CaptionQcConfig::default());
            emit_json(&serde_json::json!({
                "ok": report.pass,
                "source": words_path,
                "applied_fixes": applied_fixes,
                "cue_count": cues.len(),
                "report": report,
            }))
        }
    }
}

pub fn handle_fframes(vault: &StudioVault, action: FFramesAction) -> Result<()> {
    let adapter = FFramesAdapter::default();
    match action {
        FFramesAction::Doctor => {
            let report = adapter.preflight()?;
            emit_json(&serde_json::json!({
                "ok": report.ready,
                "report": report,
            }))
        }
        FFramesAction::New {
            slug,
            id,
            title,
            subtitle,
            fps,
            duration,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let req = ScaffoldRequest {
                project_root: proj_dir,
                composition_id: id,
                title,
                subtitle,
                width: 1920,
                height: 1080,
                fps,
                duration_secs: duration,
                tokens: DesignTokenSet::default(),
            };
            let sandbox_dir = adapter.scaffold_project(&req)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "engine": "fframes",
                "sandbox_dir": sandbox_dir,
            }))
        }
        FFramesAction::Preview { sandbox, out } => {
            let contact_sheet_dest = confine_output_path(&out)?;
            let contact_sheet = adapter.render_preview_stills(&PreviewRequest {
                sandbox_dir: sandbox,
                contact_sheet_dest,
            })?;
            emit_json(&serde_json::json!({
                "ok": true,
                "contact_sheet": contact_sheet,
            }))
        }
        FFramesAction::Render { sandbox, dest } => {
            let confined_dest = confine_output_path(&dest)?;
            let output = adapter.render_master(&RenderRequest {
                sandbox_dir: sandbox,
                dest: confined_dest,
            })?;
            emit_json(&serde_json::json!({
                "ok": true,
                "output": output,
            }))
        }
    }
}

pub fn handle_remotion(vault: &StudioVault, action: RemotionAction) -> Result<()> {
    let adapter = Remotion21stAdapter;
    match action {
        RemotionAction::Doctor => {
            let report = adapter.preflight()?;
            emit_json(&serde_json::json!({
                "ok": report.ready,
                "report": report,
            }))
        }
        RemotionAction::Categories => {
            let categories = Remotion21stAdapter::catalog_categories();
            emit_json(&serde_json::json!({
                "ok": true,
                "categories": categories,
            }))
        }
        RemotionAction::Components => emit_json(&serde_json::json!({
            "ok": true,
            "components": BUNDLED_VIDEO_COMPONENTS,
            "transitions": BUNDLED_TRANSITION_PRESETS,
        })),
        RemotionAction::Search21st { query } => {
            let hits = search_21st_components(&query)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "count": hits.len(),
                "hits": hits,
            }))
        }
        RemotionAction::Add21st { component, sandbox } => {
            let scan = install_21st_component_scanned(&component, &sandbox)?;
            emit_json(&serde_json::json!({
                "ok": scan.clean,
                "component": component,
                "sandbox": sandbox,
                "scan": scan,
            }))
        }
        RemotionAction::New {
            slug,
            id,
            title,
            subtitle,
            fps,
            duration,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let req = ScaffoldRequest {
                project_root: proj_dir,
                composition_id: id,
                title,
                subtitle,
                width: 1920,
                height: 1080,
                fps,
                duration_secs: duration,
                tokens: DesignTokenSet::default(),
            };
            let sandbox_dir = adapter.scaffold_project(&req)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "engine": "remotion-21st",
                "sandbox_dir": sandbox_dir,
            }))
        }
        RemotionAction::Preview { sandbox, out } => {
            let contact_sheet_dest = confine_output_path(&out)?;
            let contact_sheet = adapter.render_preview_stills(&PreviewRequest {
                sandbox_dir: sandbox,
                contact_sheet_dest,
            })?;
            emit_json(&serde_json::json!({
                "ok": true,
                "contact_sheet": contact_sheet,
            }))
        }
        RemotionAction::Render { sandbox, dest } => {
            let confined_dest = confine_output_path(&dest)?;
            let output = adapter.render_master(&RenderRequest {
                sandbox_dir: sandbox,
                dest: confined_dest,
            })?;
            emit_json(&serde_json::json!({
                "ok": true,
                "output": output,
            }))
        }
    }
}

pub fn handle_captions(action: CaptionsAction) -> Result<()> {
    match action {
        CaptionsAction::ExportRemotion { words_json, out } => {
            let (words, applied_fixes) = load_and_clean_words(&words_json)?;
            let rendered = render_remotion_captions_json(&words)?;
            write_text_file(&out, &rendered)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "out": out,
                "word_count": words.len(),
                "applied_fixes": applied_fixes,
            }))
        }
        CaptionsAction::ExportVtt { words_json, out } => {
            let (words, applied_fixes) = load_and_clean_words(&words_json)?;
            let cues = build_cues_2x42(&words);
            let rendered = render_webvtt(&cues);
            write_text_file(&out, &rendered)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "out": out,
                "cue_count": cues.len(),
                "applied_fixes": applied_fixes,
            }))
        }
    }
}

pub fn handle_style_teardown(src: &Path, out_dir: &Path) -> Result<()> {
    let report = extract_style_teardown(src, out_dir)?;
    emit_json(&serde_json::json!({
        "ok": true,
        "teardown": report,
    }))
}

pub fn handle_flow(vault: &StudioVault, action: FlowAction) -> Result<()> {
    match action {
        FlowAction::Doctor => {
            let report = flow_doctor(vault.root());
            emit_json(&serde_json::json!({
                "ok": report.offline_scripts_ready && report.browser_automation_disabled,
                "report": report,
            }))
        }
        FlowAction::Init { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let proj = ledger.get_project(&slug)?;
            let scenes = ledger.list_scene_cards(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let manifest_path = init_flow_manifest(&proj_dir, &proj.title, &scenes)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "manifest_path": manifest_path,
                "scene_count": scenes.len(),
            }))
        }
        FlowAction::Validate { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.project_dir(&slug);
            let manifest_path = proj_dir.join("flow/shots.json");
            let raw = std::fs::read_to_string(&manifest_path).with_context(|| {
                format!(
                    "failed to read Flow shot manifest at {}",
                    manifest_path.display()
                )
            })?;
            let manifest: FlowProjectManifest = serde_json::from_str(&raw)?;
            let report = validate_flow_manifest(&manifest, &proj_dir);
            emit_json(&serde_json::json!({
                "ok": report.ok,
                "report": report,
            }))
        }
        FlowAction::ImportClip { slug, src } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let deliv_dir = proj_dir.join("deliverables");
            let raw_stem = src
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("flow-clip");
            let out_name = format!("flow-{}.mp4", sanitize_stem(raw_stem));
            let dest = ConfinedPath::new(&deliv_dir, Path::new(&out_name))?;
            let (sha, probe) = import_flow_clip(&src, &dest)?;
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let seq = ledger.record_promoted_artifact(
                &slug,
                sha,
                &format!("deliverables/{out_name}"),
                "flow-clip",
                &probe,
                "Director (Flow Import)",
                &ClientRequestId::generate(),
            )?;
            let proj = ledger.get_project(&slug)?;
            let arts = ledger.list_artifacts(&slug)?;
            let revs = ledger.list_reviews(&slug)?;
            vault.project_obsidian_view(&proj, &arts, &revs)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "ledger_seq": seq,
                "sha256": sha,
                "path": dest.as_path(),
            }))
        }
        FlowAction::GenerateApi {
            slug,
            shot_id,
            approval_id,
            wait_sec,
        } => {
            // Before the approval is looked at: what is wrong with it does not matter now.
            if let Err(err) = check_model_in_service() {
                bail!("{err}. Nothing was charged, and no approval was used.");
            }
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let manifest_path = proj_dir.join("flow/shots.json");
            let raw = std::fs::read_to_string(&manifest_path).with_context(|| {
                format!(
                    "failed to read Flow shot manifest at {}",
                    manifest_path.display()
                )
            })?;
            let manifest: FlowProjectManifest = serde_json::from_str(&raw)?;
            let shot = manifest
                .shots
                .iter()
                .find(|s| s.shot_id == shot_id)
                .with_context(|| {
                    format!("shot '{shot_id}' not found in {}", manifest_path.display())
                })?;

            let mut ledger = Ledger::open(&vault.ledger_path())?;
            let approvals = ledger.list_approvals(&slug)?;
            let approval = approvals
                .into_iter()
                .find(|a| a.approval_id == approval_id)
                .with_context(|| {
                    format!("approval_id '{approval_id}' not found for project '{slug}'")
                })?;
            if approval.action_class != ActionClass::Spend {
                bail!(
                    "approval '{approval_id}' has action_class '{}', expected 'spend' for paid Veo 3.1 API",
                    approval.action_class.as_str()
                );
            }
            if approval.human_decision != ApprovalDecision::Approved
                || approval.consumed_at.is_some()
            {
                bail!("approval '{approval_id}' is not an unconsumed approved spend gate");
            }
            // H1: paid generation needs an approval a person granted in the Clipnic window.
            if approval.decided_by != Some(vh_core::DecisionChannel::StudioUi) {
                bail!("approval '{approval_id}': {}", vh_ledger::HUMAN_ONLY_APPROVAL);
            }
            let expected_scoped_target = format!("flow:{slug}:{shot_id}");
            let expected_target = if approval.target == shot_id {
                shot_id.as_str()
            } else if approval.target == expected_scoped_target {
                expected_scoped_target.as_str()
            } else {
                bail!(
                    "approval '{approval_id}' target '{}' does not authorize shot '{shot_id}' (expected '{shot_id}' or '{expected_scoped_target}')",
                    approval.target
                );
            };
            let expected_action_hash = flow_shot_action_hash(&slug, expected_target, shot)?;
            if approval.action_hash != expected_action_hash {
                bail!(
                    "approval '{approval_id}' does not cover shot '{shot_id}' as it is now. The \
                     shot was edited or added after this approval was requested, or the approval \
                     is from an older version of Clipnic. Request a new approval. Nothing was \
                     spent."
                );
            }
            let deliv_dir = proj_dir.join("deliverables");
            let out_name = format!("flow-api-{}.mp4", sanitize_stem(&shot.shot_id));
            let dest = ConfinedPath::new(&deliv_dir, Path::new(&out_name))?;
            if let Err(err) = check_before_paying(shot, &proj_dir, &dest) {
                bail!("{err}. Nothing was charged, and the approval is still unused.");
            }
            let consumed = ledger.authorize_and_consume(
                ActionClass::Spend,
                expected_action_hash,
                expected_target,
                Some(&approval_id),
            )?;

            let proof = PaidApiApprovalProof {
                approval_id: consumed.approval_id().to_owned(),
                approved: true,
            };
            let job =
                generate_veo_official_api(&proof, shot, &proj_dir, expected_action_hash, &dest)?;
            emit_json(&fetch_and_report(vault, &mut ledger, &slug, job, wait_sec))
        }
        FlowAction::Fetch {
            slug,
            shot_id,
            wait_sec,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.project_dir(&slug);
            let mut ledger = Ledger::open(&vault.ledger_path())?;
            ledger.get_project(&slug)?;
            if !proj_dir.is_dir() {
                bail!("project '{slug}' is not among the active ones. Restore it first");
            }
            let mut found = read_paid_jobs(&proj_dir)?;
            if let Some(id) = shot_id {
                found.jobs.retain(|job| job.shot_id == id);
                if found.jobs.is_empty() {
                    bail!("no paid call for shot '{id}' is on record in project '{slug}'");
                }
            }
            let mut reports: Vec<_> = found
                .unreadable
                .iter()
                .map(|path| {
                    serde_json::json!({"ok": false, "status": "unreadable_record", "record": path})
                })
                .collect();
            for job in found.jobs.into_iter().filter(PaidJob::is_open) {
                reports.push(fetch_and_report(vault, &mut ledger, &slug, job, wait_sec));
            }
            emit_json(&serde_json::json!({
                "ok": reports.iter().all(|r| r["ok"] == true),
                "jobs": reports,
            }))
        }
    }
}

/// Asks for a paid video every ten seconds, as Google's guide does, until it is here or the time
/// is up, and says how that went. `ok` only when the video is in the project.
fn fetch_and_report(
    vault: &StudioVault,
    ledger: &mut Ledger,
    slug: &ProjectSlug,
    mut job: PaidJob,
    wait_sec: u64,
) -> serde_json::Value {
    let project_dir = vault.project_dir(slug);
    let output = job.output.clone();
    let mut seq = None;
    let mut enter = |sha256, probe: &str| {
        enter_paid_video(vault, ledger, slug, &output, sha256, probe)
            .map(|entered| seq = Some(entered))
            .map_err(|err| err.to_string())
    };
    let started = std::time::Instant::now();
    let wait = std::time::Duration::from_secs(wait_sec);
    let result = loop {
        let result = fetch_paid_video(&project_dir, &mut job, &mut enter);
        let left = wait.saturating_sub(started.elapsed());
        if !matches!(result, Ok(VeoFetch::Later(_))) || left.is_zero() {
            break result;
        }
        std::thread::sleep(left.min(std::time::Duration::from_secs(10)));
    };
    let error = match result {
        Ok(VeoFetch::Saved) => {
            return serde_json::json!({
                "ok": true,
                "status": "promoted",
                "ledger_seq": seq,
                "sha256": job.video_sha256,
                "path": project_dir.join(&job.output),
            });
        }
        Ok(VeoFetch::Later(trouble)) => trouble,
        Ok(VeoFetch::Failed) => None,
        Err(err) => Some(err.to_string()),
    };
    serde_json::json!({
        "ok": false,
        "status": if job.is_open() { "paid_not_fetched" } else { "no_video" },
        "message": job.status_text(),
        "error": error,
        "shot_id": job.shot_id,
        "approval_id": job.approval_id,
        "operation_name": job.operation_name,
        "record": job.record_path(&project_dir),
        "next_step": job.is_open().then(|| {
            format!("Do not pay again. Run `clipnic flow fetch --slug {slug}`, which costs nothing.")
        }),
    })
}

/// Enters a saved video in the ledger. Doing so again changes nothing but the event list.
fn enter_paid_video(
    vault: &StudioVault,
    ledger: &mut Ledger,
    slug: &ProjectSlug,
    output: &str,
    sha256: vh_core::ArtifactHash,
    probe: &str,
) -> Result<i64> {
    let seq = ledger.record_promoted_artifact(
        slug,
        sha256,
        output,
        "flow-veo-api",
        probe,
        "Director (Veo API)",
        &ClientRequestId::generate(),
    )?;
    let proj = ledger.get_project(slug)?;
    let arts = ledger.list_artifacts(slug)?;
    let revs = ledger.list_reviews(slug)?;
    vault.project_obsidian_view(&proj, &arts, &revs)?;
    Ok(seq)
}

pub fn handle_cache(vault: &StudioVault, action: CacheAction) -> Result<()> {
    let cache_root = vault.root().join(".cache");
    let policy = vh_media::cache::CacheLifecyclePolicy::default();
    match action {
        CacheAction::Inspect => {
            let report = vh_media::cache::inspect_cache(&cache_root, &policy, &[])?;
            emit_json(&serde_json::json!({
                "ok": true,
                "cache_root": cache_root,
                "report": report,
            }))
        }
        CacheAction::Prune => {
            let report = vh_media::cache::prune_cache_to_trash(&cache_root, &policy, &[])?;
            emit_json(&serde_json::json!({
                "ok": true,
                "cache_root": cache_root,
                "report": report,
            }))
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn disk_regression_import_limit() {
    const CHILD: &str = "CLIPNIC_IMPORT_TEST_ROOT";
    let Some(root) = std::env::var_os(CHILD) else {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("source.mp4"), [0; 4096]).unwrap();
        let output = std::process::Command::new("bash")
            .args(["-c", r#"ulimit -f 1 && exec "$@""#, "limit"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "commands_media::disk_regression_import_limit"])
            .env(CHILD, tmp.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    };
    vh_core::fs::ignore_file_size_signal();
    let root = PathBuf::from(root);
    let src = root.join("source.mp4");
    let vault = StudioVault::new(root);
    let slug = ProjectSlug::parse("disk").unwrap();
    let project = vault.scaffold_project_dirs(&slug).unwrap();
    let error = handle_media(
        &vault,
        MediaAction::Import {
            slug: "disk".into(),
            src,
            out_name: None,
            subdir: "inputs".into(),
        },
    )
    .unwrap_err();
    let error = error.downcast_ref::<std::io::Error>().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::FileTooLarge);
    assert_eq!(
        std::fs::read_dir(project.join("inputs")).unwrap().count(),
        0
    );
}
