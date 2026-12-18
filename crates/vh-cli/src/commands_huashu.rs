//! CLI parity handlers for the Huashu Best One creative toolchain:
//! `huashu-motion`, `huashu-art` (alias `huashu`), `huashu-design`, `nuwa`, and `darwin`.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{ArgAction, Subcommand};
use vh_codefilm::{
    DarwinAdapter, HuashuAdapter, HuashuDesignAdapter, HuashuMotionAdapter,
    HuashuMotionRenderOptions, HuashuMotionSoundOptions, HuashuRenderSpecOptions,
    HuashuRenderStillsOptions, NuwaAdapter,
};
use vh_core::ProjectSlug;
use vh_vault::StudioVault;

use crate::emit_json;

#[derive(Subcommand)]
pub enum HuashuMotionAction {
    /// Inspect `huashu-motion` engine, Node runtime, browser cache, and `om doctor` status.
    Doctor,
    /// List available `huashu-motion` starter templates (`om templates --json`).
    Templates,
    /// Scaffold a new `huashu-motion` project (`om new`) with signature disabled by default.
    New {
        #[arg(long)]
        slug: String,
        #[arg(long = "dir-rel")]
        dir_rel: PathBuf,
        #[arg(long)]
        template: Option<String>,
        #[arg(long = "enable-signature")]
        enable_signature: bool,
    },
    /// Capture treatment or keyframe stills (`om still`).
    Still {
        #[arg(long)]
        slug: String,
        #[arg(long = "target-rel")]
        target_rel: PathBuf,
        #[arg(long)]
        at: Option<String>,
        #[arg(long = "out-rel")]
        out_rel: Option<PathBuf>,
    },
    /// Render a direction palette swatch PNG (`om swatch`).
    Swatch {
        #[arg(long)]
        slug: String,
        #[arg(long = "directions-rel")]
        directions_rel: Option<PathBuf>,
        #[arg(long = "out-rel")]
        out_rel: Option<PathBuf>,
    },
    /// Validate a motion project against non-MIT exclusions and run `om check --json`.
    Check {
        #[arg(long)]
        slug: String,
        #[arg(long = "dir-rel")]
        dir_rel: PathBuf,
        #[arg(long)]
        samples: Option<u32>,
        #[arg(long)]
        source: bool,
    },
    /// Run `om qa --json` on a rendered video or project directory.
    Qa {
        #[arg(long)]
        slug: String,
        #[arg(long = "target-rel")]
        target_rel: PathBuf,
        #[arg(long = "loop-check")]
        loop_check: bool,
        #[arg(long = "sheet-fps")]
        sheet_fps: Option<u32>,
    },
    /// Render a `huashu-motion` project (`om render`).
    Render {
        #[arg(long)]
        slug: String,
        #[arg(long = "dir-rel")]
        dir_rel: PathBuf,
        #[arg(long)]
        format: Option<String>,
        #[arg(long)]
        fps: Option<u32>,
        #[arg(long = "out-rel")]
        out_rel: Option<PathBuf>,
        #[arg(long)]
        transparent: bool,
        #[arg(long)]
        silent: bool,
        #[arg(long)]
        software: bool,
    },
    /// List local music tracks (`om music list`) or copy a track into a project (`om music use`).
    Music {
        #[arg(long)]
        slug: String,
        #[arg(long = "use-track")]
        use_track: Option<String>,
        #[arg(long = "dir-rel")]
        dir_rel: Option<PathBuf>,
    },
    /// Analyze music beats (`om beats --json`).
    Beats {
        #[arg(long)]
        slug: String,
        #[arg(long = "target-rel")]
        target_rel: PathBuf,
        #[arg(long = "plot-rel")]
        plot_rel: Option<PathBuf>,
        #[arg(long)]
        bpm: Option<u32>,
    },
    /// Synthesize or configure project sound (`om sound`).
    Sound {
        #[arg(long)]
        slug: String,
        #[arg(long = "dir-rel")]
        dir_rel: Option<PathBuf>,
        #[arg(long)]
        list: bool,
        #[arg(long)]
        off: bool,
        #[arg(long = "music-rel")]
        music_rel: Option<PathBuf>,
        #[arg(long)]
        start: Option<f64>,
        #[arg(long)]
        bpm: Option<u32>,
    },
    /// Generate a shareable GIF and summary (`om share`).
    Share {
        #[arg(long)]
        slug: String,
        #[arg(long = "dir-rel")]
        dir_rel: PathBuf,
        #[arg(long)]
        from: Option<f64>,
        #[arg(long)]
        to: Option<f64>,
        #[arg(long = "video-rel")]
        video_rel: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum HuashuArtAction {
    /// Inspect `huashu-art-motion` engine installation, `Playwright` cache, and kernel sandbox readiness.
    Doctor,
    /// List all 53 art-history styles discovered or cataloged for `huashu-art-motion`.
    Styles {
        #[arg(long)]
        filter: Option<String>,
    },
    /// List legacy curated `Huashu` visual art recipes.
    Recipes {
        #[arg(long)]
        filter: Option<String>,
    },
    /// List both the 8 real Canvas explainer grammars and the legacy explainer grammar catalog.
    Grammars {
        #[arg(long)]
        filter: Option<String>,
    },
    /// Run `clip_lint.py` (with `--spec-rel`) or `storyboard_lint.py` (with `--storyboard-rel`).
    Lint {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        workdir: Option<PathBuf>,
        #[arg(long = "spec-rel")]
        spec_rel: Option<PathBuf>,
        #[arg(long = "storyboard-rel")]
        storyboard_rel: Option<PathBuf>,
        #[arg(long = "narration-rel")]
        narration_rel: Option<PathBuf>,
        #[arg(long)]
        strict: bool,
    },
    /// Run `qa.py`, `film_gate.py`, and/or `subzone_gate.py` inside the kernel sandbox.
    Qa {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        workdir: Option<PathBuf>,
        #[arg(long = "spec-rel")]
        spec_rel: Option<PathBuf>,
        #[arg(long = "project-dir-rel")]
        project_dir_rel: Option<PathBuf>,
        #[arg(long = "out-dir-rel")]
        out_dir_rel: Option<PathBuf>,
        #[arg(long)]
        fps: Option<f64>,
        #[arg(long = "film-gate-mp4-rel")]
        film_gate_mp4_rel: Option<PathBuf>,
        #[arg(long = "subzone-video-rel")]
        subzone_video_rel: Option<PathBuf>,
    },
    /// Concatenate rendered shots via `scripts/concat_shots.py` inside the kernel sandbox.
    Concat {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        workdir: Option<PathBuf>,
        #[arg(long = "inputs-rel", value_delimiter = ',', required = true)]
        inputs_rel: Vec<PathBuf>,
        #[arg(long = "out-mp4-rel")]
        out_mp4_rel: PathBuf,
        #[arg(long = "audio-rel")]
        audio_rel: Option<PathBuf>,
        #[arg(long)]
        fps: Option<u32>,
        #[arg(long)]
        crf: Option<u32>,
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Render preview stills (with `--stills-csv`) or a full video/clip via `scripts/engine/render.py`.
    Render {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        workdir: Option<PathBuf>,
        #[arg(long = "spec-rel")]
        spec_rel: Option<PathBuf>,
        #[arg(long = "out-rel")]
        out_rel: PathBuf,
        #[arg(long = "stills-csv")]
        stills_csv: Option<String>,
        #[arg(long)]
        alpha: bool,
        #[arg(long)]
        fps: Option<u32>,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
        #[arg(long = "audio-rel")]
        audio_rel: Option<PathBuf>,
        #[arg(long)]
        crf: Option<u32>,
        #[arg(long)]
        from: Option<f64>,
        #[arg(long)]
        to: Option<f64>,
        #[arg(long)]
        solo: Option<String>,
        #[arg(long)]
        film: Option<String>,
    },
    /// Backward-compatible preview stills render from a confined Huashu spec.
    #[command(name = "render-stills")]
    RenderStills {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        workdir: PathBuf,
        #[arg(long = "spec-rel")]
        spec_rel: PathBuf,
        #[arg(long = "out-dir-rel")]
        out_dir_rel: PathBuf,
        #[arg(long = "recipe-id")]
        recipe_id: String,
    },
    /// Backward-compatible master MP4 render from a confined Huashu spec.
    #[command(name = "render-spec")]
    RenderSpec {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        workdir: PathBuf,
        #[arg(long = "spec-rel")]
        spec_rel: PathBuf,
        #[arg(long = "output-mp4-rel")]
        output_mp4_rel: PathBuf,
        #[arg(long = "recipe-id")]
        recipe_id: String,
        #[arg(long = "grammar-id")]
        grammar_id: Option<String>,
    },
    /// Verify all assets inside a Huashu workdir against the MIT/OFL allowlist.
    #[command(name = "verify-assets")]
    VerifyAssets {
        #[arg(long)]
        workdir: PathBuf,
    },
    /// Package or verify a delivery bundle via `scripts/deliver.py` inside the kernel sandbox.
    Deliver {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        workdir: Option<PathBuf>,
        #[arg(long = "mp4-rel")]
        mp4_rel: Option<PathBuf>,
        #[arg(long = "out-dir-rel")]
        out_dir_rel: Option<PathBuf>,
        #[arg(long = "spec-rel")]
        spec_rel: Option<PathBuf>,
        #[arg(long = "project-dir-rel")]
        project_dir_rel: Option<PathBuf>,
        #[arg(long = "qa-dir-rel")]
        qa_dir_rel: Option<PathBuf>,
        #[arg(long = "verify-notes-rel")]
        verify_notes_rel: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum HuashuDesignAction {
    /// Inspect `huashu-design` engine, Python venv, Node modules, `Playwright` cache, and specimen count.
    Doctor,
    /// List MIT-safe `huashu-design` HTML style specimens (up to 100 across 7 categories).
    Specimens {
        #[arg(long)]
        filter: Option<String>,
    },
    /// Run `scripts/design_lint.py check --json` on one or more HTML files.
    Lint {
        #[arg(long)]
        slug: String,
        #[arg(long = "files-rel", required = true)]
        files_rel: Vec<PathBuf>,
        #[arg(long)]
        viewport: Option<String>,
        #[arg(long = "min-body")]
        min_body: Option<f32>,
        #[arg(long = "min-label")]
        min_label: Option<f32>,
    },
    /// Run `scripts/polish.py shot` (with `--file-rel`) or `scripts/polish.py log` (with `--log-dir-rel`).
    Polish {
        #[arg(long)]
        slug: String,
        #[arg(long = "file-rel")]
        file_rel: Option<PathBuf>,
        #[arg(long = "log-dir-rel")]
        log_dir_rel: Option<PathBuf>,
        #[arg(long)]
        viewport: Option<String>,
        #[arg(long)]
        mobile: bool,
    },
    /// Export an HTML slide deck directory to PDF via `scripts/export_deck_pdf.mjs`.
    #[command(name = "export-pdf")]
    ExportPdf {
        #[arg(long)]
        slug: String,
        #[arg(long = "slides-dir-rel")]
        slides_dir_rel: PathBuf,
        #[arg(long = "out-pdf-rel")]
        out_pdf_rel: PathBuf,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
    },
    /// Export an HTML deck to editable PPTX via Route A (`export_deck_pptx.mjs`) or Route B (`pptx_from_rendered.py`).
    #[command(name = "export-pptx")]
    ExportPptx {
        #[arg(long)]
        slug: String,
        #[arg(long, default_value = "a")]
        route: String,
        #[arg(long = "slides-dir-rel")]
        slides_dir_rel: Option<PathBuf>,
        #[arg(long = "html-rel")]
        html_rel: Option<PathBuf>,
        #[arg(long = "out-pptx-rel")]
        out_pptx_rel: PathBuf,
        #[arg(long)]
        selector: Option<String>,
        #[arg(long)]
        scale: Option<u32>,
    },
    /// Render App Store screenshot panels via `scripts/appstore_render.py`.
    Appstore {
        #[arg(long)]
        slug: String,
        #[arg(long = "file-rel")]
        file_rel: PathBuf,
        #[arg(long = "out-dir-rel")]
        out_dir_rel: PathBuf,
        #[arg(long)]
        size: Option<String>,
        #[arg(long = "min-headline")]
        min_headline: Option<f32>,
    },
    /// Render Xiaohongshu card images via `scripts/xhs_render.py`.
    Xhs {
        #[arg(long)]
        slug: String,
        #[arg(long = "files-rel", required = true)]
        files_rel: Vec<PathBuf>,
        #[arg(long = "out-dir-rel")]
        out_dir_rel: PathBuf,
        #[arg(long)]
        jpg: bool,
        #[arg(long = "min-body")]
        min_body: Option<f32>,
        #[arg(long = "min-label")]
        min_label: Option<f32>,
    },
    /// Bundle a standalone HTML artifact offline via `scripts/offline.py`.
    Offline {
        #[arg(long)]
        slug: String,
        #[arg(long = "html-rel")]
        html_rel: PathBuf,
        #[arg(long = "out-rel")]
        out_rel: Option<PathBuf>,
        #[arg(long = "inline-local")]
        inline_local: bool,
        #[arg(long = "allowed-origin")]
        allowed_origin: Vec<String>,
        #[arg(long = "allow-remote-origins")]
        allow_remote_origins: bool,
    },
    /// Capture a reference board from SSRF-checked URLs or confined local images via `scripts/ref_board.py`.
    #[command(name = "ref-board")]
    RefBoard {
        #[arg(long)]
        slug: String,
        #[arg(long = "source", required = true)]
        source: Vec<String>,
        #[arg(long = "out-rel")]
        out_rel: PathBuf,
        #[arg(long)]
        full: bool,
    },
}

#[derive(Subcommand)]
pub enum NuwaAction {
    /// Inspect `nuwa-skill` scripts and Python runtime readiness.
    Doctor,
    /// Merge primary-source research notes via `scripts/merge_research.py`.
    #[command(name = "merge-research")]
    MergeResearch {
        #[arg(long)]
        slug: String,
        #[arg(long = "target-rel")]
        target_rel: PathBuf,
        #[arg(long = "holdout-rel")]
        holdout_rel: Option<PathBuf>,
    },
    /// Audit a Nuwa persona skill with host-path leak and prompt-injection hygiene checks.
    #[command(name = "quality-check")]
    QualityCheck {
        #[arg(long)]
        slug: String,
        #[arg(long = "target-rel")]
        target_rel: PathBuf,
        #[arg(long = "holdout-rel")]
        holdout_rel: Option<PathBuf>,
    },
    /// Convert an SRT subtitle file into a clean transcript via `scripts/srt_to_transcript.py`.
    #[command(name = "srt-to-transcript")]
    SrtToTranscript {
        #[arg(long)]
        slug: String,
        #[arg(long = "input-rel")]
        input_rel: PathBuf,
        #[arg(long = "output-rel")]
        output_rel: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum DarwinAction {
    /// Inspect `darwin-skill` scripts, Python venv, Node modules, and `Playwright` cache readiness.
    Doctor,
    /// Run `scripts/darwin.py check` on one or more local skill paths.
    Check {
        #[arg(long = "path", required = true)]
        path: Vec<PathBuf>,
        #[arg(
            long = "json-output",
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            action = ArgAction::Set
        )]
        json_output: bool,
    },
    /// Build randomized blind-evaluation judge packets (`scripts/darwin.py pair`).
    Pair {
        #[arg(long)]
        slug: String,
        #[arg(long = "arm-a-rel")]
        arm_a_rel: PathBuf,
        #[arg(long = "arm-b-rel")]
        arm_b_rel: PathBuf,
        #[arg(long = "out-dir-rel")]
        out_dir_rel: PathBuf,
        #[arg(long = "key-rel")]
        key_rel: PathBuf,
        #[arg(long, default_value_t = 3)]
        judges: u32,
        #[arg(long)]
        tests: Option<String>,
        #[arg(long)]
        seed: Option<u64>,
    },
    /// Tally blind judge votes and compute ratchet verdict (`scripts/darwin.py tally`).
    Tally {
        #[arg(long)]
        slug: String,
        #[arg(long = "key-rel")]
        key_rel: PathBuf,
        #[arg(long = "votes-dir-rel")]
        votes_dir_rel: PathBuf,
        #[arg(long = "old-skill-rel")]
        old_skill_rel: Option<PathBuf>,
        #[arg(long = "new-skill-rel")]
        new_skill_rel: Option<PathBuf>,
    },
    /// Render a Darwin result card PNG offline by default (`scripts/screenshot.mjs`).
    Screenshot {
        #[arg(long)]
        slug: String,
        #[arg(long = "html-rel")]
        html_rel: PathBuf,
        #[arg(long = "out-png-rel")]
        out_png_rel: PathBuf,
        #[arg(long = "allow-network")]
        allow_network: bool,
    },
}

fn require_existing_project_dir(vault: &StudioVault, slug: &ProjectSlug) -> Result<PathBuf> {
    let dir = vault.project_dir(slug);
    if !dir.is_dir() {
        bail!("project '{slug}' does not exist in vault");
    }
    Ok(dir)
}

pub fn handle_huashu_motion(vault: &StudioVault, action: HuashuMotionAction) -> Result<()> {
    let adapter = HuashuMotionAdapter::default();
    match action {
        HuashuMotionAction::Doctor => {
            let report = adapter.doctor();
            emit_json(&serde_json::json!({
                "ok": report.ready,
                "ready": report.ready,
                "report": report,
            }))
        }
        HuashuMotionAction::Templates => {
            let out = adapter.templates()?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "output": out,
            }))
        }
        HuashuMotionAction::New {
            slug,
            dir_rel,
            template,
            enable_signature,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.new_project(
                &proj_dir,
                &dir_rel,
                template.as_deref(),
                enable_signature,
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "dir_rel": dir_rel,
                "template": template,
                "enable_signature": enable_signature,
                "output": out,
            }))
        }
        HuashuMotionAction::Still {
            slug,
            target_rel,
            at,
            out_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.still(&proj_dir, &target_rel, at.as_deref(), out_rel.as_deref())?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "target_rel": target_rel,
                "output": out,
            }))
        }
        HuashuMotionAction::Swatch {
            slug,
            directions_rel,
            out_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.swatch(
                &proj_dir,
                directions_rel.as_deref(),
                out_rel.as_deref(),
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "output": out,
            }))
        }
        HuashuMotionAction::Check {
            slug,
            dir_rel,
            samples,
            source,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_existing_project_dir(vault, &slug)?;
            let out = adapter.check(&proj_dir, &dir_rel, samples, source)?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "dir_rel": dir_rel,
                "output": out,
            }))
        }
        HuashuMotionAction::Qa {
            slug,
            target_rel,
            loop_check,
            sheet_fps,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_existing_project_dir(vault, &slug)?;
            let out = adapter.qa(&proj_dir, &target_rel, loop_check, sheet_fps)?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "target_rel": target_rel,
                "output": out,
            }))
        }
        HuashuMotionAction::Render {
            slug,
            dir_rel,
            format,
            fps,
            out_rel,
            transparent,
            silent,
            software,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let opts = HuashuMotionRenderOptions {
                format,
                fps,
                out_rel,
                transparent,
                silent,
                software,
            };
            let out = adapter.render(&proj_dir, &dir_rel, &opts)?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "dir_rel": dir_rel,
                "output": out,
            }))
        }
        HuashuMotionAction::Music {
            slug,
            use_track,
            dir_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_existing_project_dir(vault, &slug)?;
            if let Some(track_id) = use_track {
                let target_dir = dir_rel
                    .as_deref()
                    .context("--dir-rel is required when --use-track is specified")?;
                let out = adapter.music_use(&proj_dir, &track_id, target_dir)?;
                emit_json(&serde_json::json!({
                    "ok": out.ok,
                    "slug": slug,
                    "mode": "use",
                    "track_id": track_id,
                    "dir_rel": target_dir,
                    "output": out,
                }))
            } else {
                let out = adapter.music_list(&proj_dir)?;
                emit_json(&serde_json::json!({
                    "ok": out.ok,
                    "slug": slug,
                    "mode": "list",
                    "output": out,
                }))
            }
        }
        HuashuMotionAction::Beats {
            slug,
            target_rel,
            plot_rel,
            bpm,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = if plot_rel.is_none() {
                require_existing_project_dir(vault, &slug)?
            } else {
                vault.scaffold_project_dirs(&slug)?
            };
            let out = adapter.beats(&proj_dir, &target_rel, plot_rel.as_deref(), bpm)?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "target_rel": target_rel,
                "output": out,
            }))
        }
        HuashuMotionAction::Sound {
            slug,
            dir_rel,
            list,
            off,
            music_rel,
            start,
            bpm,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = if list {
                require_existing_project_dir(vault, &slug)?
            } else {
                vault.scaffold_project_dirs(&slug)?
            };
            let target_dir = if list {
                dir_rel.unwrap_or_else(|| PathBuf::from("."))
            } else {
                dir_rel.context("--dir-rel is required unless --list is set")?
            };
            let opts = HuashuMotionSoundOptions {
                list,
                off,
                music_rel,
                start_sec: start,
                bpm,
            };
            let out = adapter.sound(&proj_dir, &target_dir, &opts)?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "dir_rel": target_dir,
                "output": out,
            }))
        }
        HuashuMotionAction::Share {
            slug,
            dir_rel,
            from,
            to,
            video_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.share(&proj_dir, &dir_rel, from, to, video_rel.as_deref())?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "dir_rel": dir_rel,
                "output": out,
            }))
        }
    }
}

pub fn handle_huashu_art(vault: &StudioVault, action: HuashuArtAction) -> Result<()> {
    let adapter = HuashuAdapter::default();
    match action {
        HuashuArtAction::Doctor => {
            let report = adapter.doctor();
            emit_json(&serde_json::json!({
                "ok": report.ready,
                "ready": report.ready,
                "report": report,
            }))
        }
        HuashuArtAction::Styles { filter } => {
            let styles = adapter.list_styles(filter.as_deref());
            emit_json(&serde_json::json!({
                "ok": true,
                "count": styles.len(),
                "styles": styles,
            }))
        }
        HuashuArtAction::Recipes { filter } => {
            let recipes = adapter.list_recipes(filter.as_deref());
            emit_json(&serde_json::json!({
                "ok": true,
                "count": recipes.len(),
                "recipes": recipes,
            }))
        }
        HuashuArtAction::Grammars { filter } => {
            let canvas_grammars = adapter.list_canvas_grammars(filter.as_deref());
            let grammars = adapter.list_grammars(filter.as_deref());
            emit_json(&serde_json::json!({
                "ok": true,
                "count": grammars.len(),
                "canvas_count": canvas_grammars.len(),
                "canvas_grammars": canvas_grammars,
                "grammars": grammars,
            }))
        }
        HuashuArtAction::Lint {
            slug,
            workdir,
            spec_rel,
            storyboard_rel,
            narration_rel,
            strict,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_existing_project_dir(vault, &slug)?;
            let effective_workdir = workdir.as_deref().unwrap_or(proj_dir.as_path());
            match (spec_rel, storyboard_rel) {
                (Some(spec), None) => {
                    let out = adapter.clip_lint(&proj_dir, effective_workdir, &spec, strict)?;
                    emit_json(&serde_json::json!({
                        "ok": out.ok,
                        "slug": slug,
                        "mode": "clip_lint",
                        "spec_rel": spec,
                        "output": out,
                    }))
                }
                (None, Some(storyboard)) => {
                    let out = adapter.storyboard_lint(
                        &proj_dir,
                        effective_workdir,
                        &storyboard,
                        narration_rel.as_deref(),
                    )?;
                    emit_json(&serde_json::json!({
                        "ok": out.ok,
                        "slug": slug,
                        "mode": "storyboard_lint",
                        "storyboard_rel": storyboard,
                        "output": out,
                    }))
                }
                (Some(_), Some(_)) => {
                    bail!("provide only one of --spec-rel or --storyboard-rel");
                }
                (None, None) => {
                    bail!("provide either --spec-rel (clip_lint) or --storyboard-rel (storyboard_lint)");
                }
            }
        }
        HuashuArtAction::Qa {
            slug,
            workdir,
            spec_rel,
            project_dir_rel,
            out_dir_rel,
            fps,
            film_gate_mp4_rel,
            subzone_video_rel,
        } => {
            if spec_rel.is_none()
                && project_dir_rel.is_none()
                && film_gate_mp4_rel.is_none()
                && subzone_video_rel.is_none()
            {
                bail!(
                    "provide at least one of --spec-rel, --project-dir-rel, --film-gate-mp4-rel, or --subzone-video-rel"
                );
            }
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_existing_project_dir(vault, &slug)?;
            let effective_workdir = workdir.as_deref().unwrap_or(proj_dir.as_path());

            let qa_out = if spec_rel.is_some() || project_dir_rel.is_some() {
                Some(adapter.qa(
                    &proj_dir,
                    effective_workdir,
                    spec_rel.as_deref(),
                    project_dir_rel.as_deref(),
                    out_dir_rel.as_deref(),
                    fps,
                )?)
            } else {
                None
            };
            let film_gate_out = if let Some(mp4) = film_gate_mp4_rel.as_deref() {
                Some(adapter.film_gate(
                    &proj_dir,
                    effective_workdir,
                    mp4,
                    None,
                    None,
                    false,
                )?)
            } else {
                None
            };
            let subzone_out = if let Some(video) = subzone_video_rel.as_deref() {
                Some(adapter.subzone_gate(
                    &proj_dir,
                    effective_workdir,
                    video,
                    None,
                    fps,
                    None,
                )?)
            } else {
                None
            };

            let overall_ok = qa_out.as_ref().is_none_or(|o| o.ok)
                && film_gate_out.as_ref().is_none_or(|o| o.ok)
                && subzone_out.as_ref().is_none_or(|o| o.ok);
            emit_json(&serde_json::json!({
                "ok": overall_ok,
                "slug": slug,
                "qa": qa_out,
                "film_gate": film_gate_out,
                "subzone_gate": subzone_out,
            }))
        }
        HuashuArtAction::Concat {
            slug,
            workdir,
            inputs_rel,
            out_mp4_rel,
            audio_rel,
            fps,
            crf,
            dry_run,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let effective_workdir = workdir.as_deref().unwrap_or(proj_dir.as_path());
            let out = adapter.concat_shots(
                &proj_dir,
                effective_workdir,
                &inputs_rel,
                &out_mp4_rel,
                audio_rel.as_deref(),
                fps,
                crf,
                dry_run,
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "out_mp4_rel": out_mp4_rel,
                "output": out,
            }))
        }
        HuashuArtAction::Render {
            slug,
            workdir,
            spec_rel,
            out_rel,
            stills_csv,
            alpha,
            fps,
            width,
            height,
            audio_rel,
            crf,
            from,
            to,
            solo,
            film,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let effective_workdir = workdir.as_deref().unwrap_or(proj_dir.as_path());
            if let Some(csv) = stills_csv {
                let opts = HuashuRenderStillsOptions {
                    stills_csv: csv,
                    fps,
                    width,
                    height,
                    solo,
                    film,
                    no_counter: false,
                };
                let out = adapter.render_stills_at(
                    &proj_dir,
                    effective_workdir,
                    spec_rel.as_deref(),
                    &out_rel,
                    &opts,
                )?;
                emit_json(&serde_json::json!({
                    "ok": out.ok,
                    "slug": slug,
                    "mode": "stills",
                    "out_rel": out_rel,
                    "output": out,
                }))
            } else {
                let opts = HuashuRenderSpecOptions {
                    alpha,
                    fps,
                    width,
                    height,
                    audio_rel,
                    crf,
                    from_sec: from,
                    to_sec: to,
                    film,
                    solo,
                };
                let out = adapter.render_spec_with_options(
                    &proj_dir,
                    effective_workdir,
                    spec_rel.as_deref(),
                    &out_rel,
                    &opts,
                )?;
                emit_json(&serde_json::json!({
                    "ok": out.ok,
                    "slug": slug,
                    "mode": "video",
                    "out_rel": out_rel,
                    "output": out,
                }))
            }
        }
        HuashuArtAction::RenderStills {
            slug,
            workdir,
            spec_rel,
            out_dir_rel,
            recipe_id,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let stdout = adapter.execute_render_stills(
                &proj_dir,
                &workdir,
                &spec_rel,
                &out_dir_rel,
                &recipe_id,
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "recipe_id": recipe_id,
                "output": stdout,
            }))
        }
        HuashuArtAction::RenderSpec {
            slug,
            workdir,
            spec_rel,
            output_mp4_rel,
            recipe_id,
            grammar_id,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let stdout = adapter.execute_render_spec(
                &proj_dir,
                &workdir,
                &spec_rel,
                &output_mp4_rel,
                &recipe_id,
                grammar_id.as_deref(),
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "slug": slug,
                "recipe_id": recipe_id,
                "grammar_id": grammar_id,
                "output": stdout,
            }))
        }
        HuashuArtAction::VerifyAssets { workdir } => {
            adapter.verify_workdir_assets(&workdir)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "workdir": workdir,
                "verified": true,
            }))
        }
        HuashuArtAction::Deliver {
            slug,
            workdir,
            mp4_rel,
            out_dir_rel,
            spec_rel,
            project_dir_rel,
            qa_dir_rel,
            verify_notes_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let effective_workdir = workdir.as_deref().unwrap_or(proj_dir.as_path());
            let out = adapter.deliver(
                &proj_dir,
                effective_workdir,
                mp4_rel.as_deref(),
                out_dir_rel.as_deref(),
                spec_rel.as_deref(),
                project_dir_rel.as_deref(),
                qa_dir_rel.as_deref(),
                verify_notes_rel.as_deref(),
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "output": out,
            }))
        }
    }
}

pub fn handle_huashu_design(vault: &StudioVault, action: HuashuDesignAction) -> Result<()> {
    let adapter = HuashuDesignAdapter::default();
    match action {
        HuashuDesignAction::Doctor => {
            let report = adapter.doctor();
            emit_json(&serde_json::json!({
                "ok": report.ready,
                "ready": report.ready,
                "report": report,
            }))
        }
        HuashuDesignAction::Specimens { filter } => {
            let specimens = adapter.list_specimens(filter.as_deref());
            emit_json(&serde_json::json!({
                "ok": true,
                "count": specimens.len(),
                "specimens": specimens,
            }))
        }
        HuashuDesignAction::Lint {
            slug,
            files_rel,
            viewport,
            min_body,
            min_label,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_existing_project_dir(vault, &slug)?;
            let out = adapter.design_lint(
                &proj_dir,
                &files_rel,
                viewport.as_deref(),
                min_body,
                min_label,
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "output": out,
            }))
        }
        HuashuDesignAction::Polish {
            slug,
            file_rel,
            log_dir_rel,
            viewport,
            mobile,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            match (file_rel, log_dir_rel) {
                (Some(file), None) => {
                    let proj_dir = vault.scaffold_project_dirs(&slug)?;
                    let out =
                        adapter.polish_shot(&proj_dir, &file, viewport.as_deref(), mobile)?;
                    emit_json(&serde_json::json!({
                        "ok": out.ok,
                        "slug": slug,
                        "mode": "shot",
                        "file_rel": file,
                        "output": out,
                    }))
                }
                (None, Some(log_dir)) => {
                    let proj_dir = require_existing_project_dir(vault, &slug)?;
                    let out = adapter.polish_log(&proj_dir, &log_dir)?;
                    emit_json(&serde_json::json!({
                        "ok": out.ok,
                        "slug": slug,
                        "mode": "log",
                        "log_dir_rel": log_dir,
                        "output": out,
                    }))
                }
                (Some(_), Some(_)) => {
                    bail!("provide only one of --file-rel or --log-dir-rel");
                }
                (None, None) => {
                    bail!("provide either --file-rel (polish shot) or --log-dir-rel (polish log)");
                }
            }
        }
        HuashuDesignAction::ExportPdf {
            slug,
            slides_dir_rel,
            out_pdf_rel,
            width,
            height,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.export_deck_pdf(
                &proj_dir,
                &slides_dir_rel,
                &out_pdf_rel,
                width,
                height,
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "out_pdf_rel": out_pdf_rel,
                "output": out,
            }))
        }
        HuashuDesignAction::ExportPptx {
            slug,
            route,
            slides_dir_rel,
            html_rel,
            out_pptx_rel,
            selector,
            scale,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            match route.trim().to_ascii_lowercase().as_str() {
                "a" => {
                    let slides_dir = slides_dir_rel
                        .as_deref()
                        .context("--slides-dir-rel is required for --route a")?;
                    let out =
                        adapter.export_deck_pptx_route_a(&proj_dir, slides_dir, &out_pptx_rel)?;
                    emit_json(&serde_json::json!({
                        "ok": out.ok,
                        "slug": slug,
                        "route": "a",
                        "out_pptx_rel": out_pptx_rel,
                        "output": out,
                    }))
                }
                "b" => {
                    let html = html_rel
                        .as_deref()
                        .context("--html-rel is required for --route b")?;
                    let out = adapter.export_deck_pptx_route_b(
                        &proj_dir,
                        html,
                        &out_pptx_rel,
                        selector.as_deref(),
                        scale,
                    )?;
                    emit_json(&serde_json::json!({
                        "ok": out.ok,
                        "slug": slug,
                        "route": "b",
                        "out_pptx_rel": out_pptx_rel,
                        "output": out,
                    }))
                }
                other => bail!("invalid --route '{other}' (expected 'a' or 'b')"),
            }
        }
        HuashuDesignAction::Appstore {
            slug,
            file_rel,
            out_dir_rel,
            size,
            min_headline,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.render_appstore(
                &proj_dir,
                &file_rel,
                &out_dir_rel,
                size.as_deref(),
                min_headline,
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "out_dir_rel": out_dir_rel,
                "output": out,
            }))
        }
        HuashuDesignAction::Xhs {
            slug,
            files_rel,
            out_dir_rel,
            jpg,
            min_body,
            min_label,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.render_xhs(
                &proj_dir,
                &files_rel,
                &out_dir_rel,
                jpg,
                min_body,
                min_label,
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "out_dir_rel": out_dir_rel,
                "output": out,
            }))
        }
        HuashuDesignAction::Offline {
            slug,
            html_rel,
            out_rel,
            inline_local,
            allowed_origin,
            allow_remote_origins,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.offline_bundle(
                &proj_dir,
                &html_rel,
                out_rel.as_deref(),
                inline_local,
                &allowed_origin,
                allow_remote_origins,
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "html_rel": html_rel,
                "output": out,
            }))
        }
        HuashuDesignAction::RefBoard {
            slug,
            source,
            out_rel,
            full,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.ref_board(&proj_dir, &source, &out_rel, full)?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "out_rel": out_rel,
                "output": out,
            }))
        }
    }
}

pub fn handle_nuwa(vault: &StudioVault, action: NuwaAction) -> Result<()> {
    let adapter = NuwaAdapter::default();
    match action {
        NuwaAction::Doctor => {
            let report = adapter.doctor();
            emit_json(&serde_json::json!({
                "ok": report.ready,
                "ready": report.ready,
                "report": report,
            }))
        }
        NuwaAction::MergeResearch {
            slug,
            target_rel,
            holdout_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.merge_research(&proj_dir, &target_rel, holdout_rel.as_deref())?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "target_rel": target_rel,
                "output": out,
            }))
        }
        NuwaAction::QualityCheck {
            slug,
            target_rel,
            holdout_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_existing_project_dir(vault, &slug)?;
            let out = adapter.quality_check(&proj_dir, &target_rel, holdout_rel.as_deref())?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "target_rel": target_rel,
                "output": out,
            }))
        }
        NuwaAction::SrtToTranscript {
            slug,
            input_rel,
            output_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.srt_to_transcript(&proj_dir, &input_rel, output_rel.as_deref())?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "input_rel": input_rel,
                "output": out,
            }))
        }
    }
}

pub fn handle_darwin(vault: &StudioVault, action: DarwinAction) -> Result<()> {
    let adapter = DarwinAdapter::default();
    match action {
        DarwinAction::Doctor => {
            let report = adapter.doctor();
            emit_json(&serde_json::json!({
                "ok": report.ready,
                "ready": report.ready,
                "report": report,
            }))
        }
        DarwinAction::Check { path, json_output } => {
            let out = adapter.check_skill(&path, json_output)?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "paths": path,
                "json_output": json_output,
                "output": out,
            }))
        }
        DarwinAction::Pair {
            slug,
            arm_a_rel,
            arm_b_rel,
            out_dir_rel,
            key_rel,
            judges,
            tests,
            seed,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out = adapter.pair_blind(
                &proj_dir,
                &arm_a_rel,
                &arm_b_rel,
                &out_dir_rel,
                &key_rel,
                judges,
                tests.as_deref(),
                seed,
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "out_dir_rel": out_dir_rel,
                "key_rel": key_rel,
                "output": out,
            }))
        }
        DarwinAction::Tally {
            slug,
            key_rel,
            votes_dir_rel,
            old_skill_rel,
            new_skill_rel,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_existing_project_dir(vault, &slug)?;
            let out = adapter.tally(
                &proj_dir,
                &key_rel,
                &votes_dir_rel,
                old_skill_rel.as_deref(),
                new_skill_rel.as_deref(),
            )?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "output": out,
            }))
        }
        DarwinAction::Screenshot {
            slug,
            html_rel,
            out_png_rel,
            allow_network,
        } => {
            if allow_network
                && vh_core::compat::var("CLIPNIC_DARWIN_ALLOW_NETWORK")
                    .ok()
                    .as_deref()
                    != Some("1")
            {
                bail!("darwin screenshot --allow-network requires CLIPNIC_DARWIN_ALLOW_NETWORK=1");
            }
            let slug = ProjectSlug::parse(&slug)?;
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            let out =
                adapter.screenshot_card(&proj_dir, &html_rel, &out_png_rel, allow_network)?;
            emit_json(&serde_json::json!({
                "ok": out.ok,
                "slug": slug,
                "html_rel": html_rel,
                "out_png_rel": out_png_rel,
                "output": out,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cli, Commands};
    use clap::Parser;

    #[test]
    fn parses_all_huashu_motion_subcommands_with_global_json() {
        let cases: &[&[&str]] = &[
            &["clipnic", "huashu-motion", "doctor", "--json"],
            &["clipnic", "--json", "huashu-motion", "templates"],
            &[
                "clipnic",
                "huashu-motion",
                "new",
                "--slug",
                "demo",
                "--dir-rel",
                "work/launch",
                "--template",
                "minimal",
                "--enable-signature",
                "--json",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "still",
                "--slug",
                "demo",
                "--target-rel",
                "work/launch",
                "--at",
                "0.5,2.0",
                "--out-rel",
                "work/stills",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "swatch",
                "--slug",
                "demo",
                "--directions-rel",
                "work/directions.md",
                "--out-rel",
                "work/swatch.png",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "check",
                "--slug",
                "demo",
                "--dir-rel",
                "work/launch",
                "--samples",
                "6",
                "--source",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "qa",
                "--slug",
                "demo",
                "--target-rel",
                "deliverables/film.mp4",
                "--loop-check",
                "--sheet-fps",
                "2",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "render",
                "--slug",
                "demo",
                "--dir-rel",
                "work/launch",
                "--format",
                "mov",
                "--fps",
                "60",
                "--out-rel",
                "deliverables/overlay.mov",
                "--transparent",
                "--silent",
                "--software",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "music",
                "--slug",
                "demo",
                "--json",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "music",
                "--slug",
                "demo",
                "--use-track",
                "pulse-01",
                "--dir-rel",
                "work/launch",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "beats",
                "--slug",
                "demo",
                "--target-rel",
                "inputs/track.mp3",
                "--plot-rel",
                "work/beats.png",
                "--bpm",
                "124",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "sound",
                "--slug",
                "demo",
                "--list",
                "--json",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "sound",
                "--slug",
                "demo",
                "--dir-rel",
                "work/launch",
                "--off",
                "--music-rel",
                "inputs/track.mp3",
                "--start",
                "1.5",
                "--bpm",
                "120",
            ],
            &[
                "clipnic",
                "huashu-motion",
                "share",
                "--slug",
                "demo",
                "--dir-rel",
                "work/launch",
                "--from",
                "0.5",
                "--to",
                "4.0",
                "--video-rel",
                "deliverables/film.mp4",
            ],
        ];

        for argv in cases {
            let parsed = Cli::try_parse_from(*argv)
                .unwrap_or_else(|e| panic!("failed to parse {argv:?}: {e}"));
            assert!(matches!(parsed.command, Commands::HuashuMotion { .. }));
        }
    }

    #[test]
    fn parses_all_huashu_art_subcommands_and_huashu_alias() {
        let alias_parsed = Cli::try_parse_from(["clipnic", "huashu", "doctor", "--json"])
            .expect("clipnic huashu alias must parse");
        assert!(alias_parsed.json);
        assert!(matches!(
            alias_parsed.command,
            Commands::HuashuArt {
                action: HuashuArtAction::Doctor
            }
        ));

        let cases: &[&[&str]] = &[
            &["clipnic", "huashu-art", "doctor", "--json"],
            &[
                "clipnic",
                "huashu-art",
                "styles",
                "--filter",
                "bauhaus",
                "--json",
            ],
            &["clipnic", "huashu", "recipes", "--filter", "ink"],
            &[
                "clipnic",
                "huashu-art",
                "grammars",
                "--filter",
                "vox",
                "--json",
            ],
            &[
                "clipnic",
                "huashu-art",
                "lint",
                "--slug",
                "demo",
                "--workdir",
                "/tmp/work",
                "--spec-rel",
                "work/spec.json",
                "--strict",
            ],
            &[
                "clipnic",
                "huashu-art",
                "lint",
                "--slug",
                "demo",
                "--storyboard-rel",
                "work/board.md",
                "--narration-rel",
                "work/script.txt",
            ],
            &[
                "clipnic",
                "huashu-art",
                "qa",
                "--slug",
                "demo",
                "--workdir",
                "/tmp/work",
                "--spec-rel",
                "work/spec.json",
                "--project-dir-rel",
                "work/proj",
                "--out-dir-rel",
                "work/qa",
                "--fps",
                "2.0",
                "--film-gate-mp4-rel",
                "deliverables/out.mp4",
                "--subzone-video-rel",
                "deliverables/out.mp4",
            ],
            &[
                "clipnic",
                "huashu-art",
                "concat",
                "--slug",
                "demo",
                "--inputs-rel",
                "work/a.mp4,work/b.mp4",
                "--out-mp4-rel",
                "deliverables/final.mp4",
                "--audio-rel",
                "inputs/vo.wav",
                "--fps",
                "30",
                "--crf",
                "18",
                "--dry-run",
            ],
            &[
                "clipnic",
                "huashu-art",
                "concat",
                "--slug",
                "demo",
                "--inputs-rel",
                "work/a.mp4",
                "--inputs-rel",
                "work/b.mp4",
                "--out-mp4-rel",
                "deliverables/final.mp4",
            ],
            &[
                "clipnic",
                "huashu-art",
                "render",
                "--slug",
                "demo",
                "--spec-rel",
                "work/spec.json",
                "--out-rel",
                "deliverables/out.mov",
                "--alpha",
                "--fps",
                "30",
                "--width",
                "1920",
                "--height",
                "1080",
                "--audio-rel",
                "inputs/vo.wav",
                "--crf",
                "18",
                "--from",
                "0.5",
                "--to",
                "3.5",
                "--solo",
                "scene1",
                "--film",
                "main",
            ],
            &[
                "clipnic",
                "huashu-art",
                "render",
                "--slug",
                "demo",
                "--spec-rel",
                "work/spec.json",
                "--out-rel",
                "work/stills",
                "--stills-csv",
                "0.5,2.0,4.0",
            ],
            &[
                "clipnic",
                "huashu",
                "render-stills",
                "--slug",
                "demo",
                "--workdir",
                "/tmp/work",
                "--spec-rel",
                "work/spec.json",
                "--out-dir-rel",
                "work/stills",
                "--recipe-id",
                "01_ink_wash",
            ],
            &[
                "clipnic",
                "huashu",
                "render-spec",
                "--slug",
                "demo",
                "--workdir",
                "/tmp/work",
                "--spec-rel",
                "work/spec.json",
                "--output-mp4-rel",
                "deliverables/out.mp4",
                "--recipe-id",
                "09_postimp",
                "--grammar-id",
                "vox",
            ],
            &[
                "clipnic",
                "huashu",
                "verify-assets",
                "--workdir",
                "/tmp/work",
            ],
            &[
                "clipnic",
                "huashu-art",
                "deliver",
                "--slug",
                "demo",
                "--mp4-rel",
                "deliverables/final.mp4",
                "--out-dir-rel",
                "deliverables/pack",
                "--spec-rel",
                "work/spec.json",
                "--project-dir-rel",
                "work/proj",
                "--qa-dir-rel",
                "work/qa",
                "--verify-notes-rel",
                "deliverables/notes.md",
            ],
        ];

        for argv in cases {
            let parsed = Cli::try_parse_from(*argv)
                .unwrap_or_else(|e| panic!("failed to parse {argv:?}: {e}"));
            assert!(matches!(parsed.command, Commands::HuashuArt { .. }));
        }

        // Verify comma-separated vs repeatable inputs-rel produce identical Vec lengths.
        let comma = Cli::try_parse_from([
            "clipnic",
            "huashu-art",
            "concat",
            "--slug",
            "demo",
            "--inputs-rel",
            "work/a.mp4,work/b.mp4",
            "--out-mp4-rel",
            "deliverables/out.mp4",
        ])
        .expect("comma concat");
        if let Commands::HuashuArt {
            action: HuashuArtAction::Concat { inputs_rel, .. },
        } = comma.command
        {
            assert_eq!(inputs_rel.len(), 2);
        } else {
            panic!("expected HuashuArtAction::Concat");
        }
    }

    #[test]
    fn parses_all_huashu_design_subcommands_with_global_json() {
        let cases: &[&[&str]] = &[
            &["clipnic", "huashu-design", "doctor", "--json"],
            &[
                "clipnic",
                "huashu-design",
                "specimens",
                "--filter",
                "ppt",
                "--json",
            ],
            &[
                "clipnic",
                "huashu-design",
                "lint",
                "--slug",
                "demo",
                "--files-rel",
                "work/slide1.html",
                "--files-rel",
                "work/slide2.html",
                "--viewport",
                "1440x900",
                "--min-body",
                "16",
                "--min-label",
                "12",
            ],
            &[
                "clipnic",
                "huashu-design",
                "polish",
                "--slug",
                "demo",
                "--file-rel",
                "work/page.html",
                "--viewport",
                "1280x720",
                "--mobile",
            ],
            &[
                "clipnic",
                "huashu-design",
                "polish",
                "--slug",
                "demo",
                "--log-dir-rel",
                "work/polish",
            ],
            &[
                "clipnic",
                "huashu-design",
                "export-pdf",
                "--slug",
                "demo",
                "--slides-dir-rel",
                "work/slides",
                "--out-pdf-rel",
                "deliverables/deck.pdf",
                "--width",
                "1920",
                "--height",
                "1080",
            ],
            &[
                "clipnic",
                "huashu-design",
                "export-pptx",
                "--slug",
                "demo",
                "--slides-dir-rel",
                "work/slides",
                "--out-pptx-rel",
                "deliverables/deck.pptx",
            ],
            &[
                "clipnic",
                "huashu-design",
                "export-pptx",
                "--slug",
                "demo",
                "--route",
                "b",
                "--html-rel",
                "work/deck.html",
                "--out-pptx-rel",
                "deliverables/deck.pptx",
                "--selector",
                ".slide",
                "--scale",
                "2",
            ],
            &[
                "clipnic",
                "huashu-design",
                "appstore",
                "--slug",
                "demo",
                "--file-rel",
                "work/shots.html",
                "--out-dir-rel",
                "deliverables/appstore",
                "--size",
                "1290x2796",
                "--min-headline",
                "48",
            ],
            &[
                "clipnic",
                "huashu-design",
                "xhs",
                "--slug",
                "demo",
                "--files-rel",
                "work/card1.html",
                "--files-rel",
                "work/card2.html",
                "--out-dir-rel",
                "deliverables/xhs",
                "--jpg",
                "--min-body",
                "24",
                "--min-label",
                "18",
            ],
            &[
                "clipnic",
                "huashu-design",
                "offline",
                "--slug",
                "demo",
                "--html-rel",
                "work/page.html",
                "--out-rel",
                "deliverables/page-offline.html",
                "--inline-local",
                "--allowed-origin",
                "https://fonts.gstatic.com",
                "--allowed-origin",
                "https://cdn.example.com",
                "--allow-remote-origins",
            ],
            &[
                "clipnic",
                "huashu-design",
                "ref-board",
                "--slug",
                "demo",
                "--source",
                "https://example.com",
                "--source",
                "inputs/ref.png",
                "--out-rel",
                "work/board.png",
                "--full",
            ],
        ];

        for argv in cases {
            let parsed = Cli::try_parse_from(*argv)
                .unwrap_or_else(|e| panic!("failed to parse {argv:?}: {e}"));
            assert!(matches!(parsed.command, Commands::HuashuDesign { .. }));
        }
    }

    #[test]
    fn parses_all_nuwa_and_darwin_subcommands_with_global_json() {
        let nuwa_cases: &[&[&str]] = &[
            &["clipnic", "nuwa", "doctor", "--json"],
            &[
                "clipnic",
                "nuwa",
                "merge-research",
                "--slug",
                "demo",
                "--target-rel",
                "work/persona",
                "--holdout-rel",
                "work/holdout.md",
            ],
            &[
                "clipnic",
                "nuwa",
                "quality-check",
                "--slug",
                "demo",
                "--target-rel",
                "work/persona",
                "--holdout-rel",
                "work/holdout.md",
            ],
            &[
                "clipnic",
                "nuwa",
                "srt-to-transcript",
                "--slug",
                "demo",
                "--input-rel",
                "inputs/talk.srt",
                "--output-rel",
                "work/talk.txt",
            ],
        ];
        for argv in nuwa_cases {
            let parsed = Cli::try_parse_from(*argv)
                .unwrap_or_else(|e| panic!("failed to parse {argv:?}: {e}"));
            assert!(matches!(parsed.command, Commands::Nuwa { .. }));
        }

        let darwin_cases: &[&[&str]] = &[
            &["clipnic", "darwin", "doctor", "--json"],
            &[
                "clipnic", "darwin", "check", "--path", "skills/a", "--path", "skills/b", "--json",
            ],
            &[
                "clipnic",
                "darwin",
                "check",
                "--path",
                "skills/a",
                "--json-output",
                "false",
            ],
            &[
                "clipnic",
                "darwin",
                "check",
                "--path",
                "skills/a",
                "--json-output",
            ],
            &[
                "clipnic",
                "darwin",
                "pair",
                "--slug",
                "demo",
                "--arm-a-rel",
                "work/arm-a",
                "--arm-b-rel",
                "work/arm-b",
                "--out-dir-rel",
                "work/blind",
                "--key-rel",
                "work/key.json",
                "--judges",
                "5",
                "--tests",
                "t1,t2",
                "--seed",
                "42",
            ],
            &[
                "clipnic",
                "darwin",
                "tally",
                "--slug",
                "demo",
                "--key-rel",
                "work/key.json",
                "--votes-dir-rel",
                "work/votes",
                "--old-skill-rel",
                "work/old/SKILL.md",
                "--new-skill-rel",
                "work/new/SKILL.md",
            ],
            &[
                "clipnic",
                "darwin",
                "screenshot",
                "--slug",
                "demo",
                "--html-rel",
                "work/card.html",
                "--out-png-rel",
                "work/card.png",
                "--allow-network",
            ],
        ];
        for argv in darwin_cases {
            let parsed = Cli::try_parse_from(*argv)
                .unwrap_or_else(|e| panic!("failed to parse {argv:?}: {e}"));
            assert!(matches!(parsed.command, Commands::Darwin { .. }));
        }

        // Verify darwin check --json-output defaults to true and honors false.
        let default_check =
            Cli::try_parse_from(["clipnic", "darwin", "check", "--path", "skills/a"])
                .expect("darwin check default");
        if let Commands::Darwin {
            action: DarwinAction::Check { json_output, .. },
        } = default_check.command
        {
            assert!(json_output);
        } else {
            panic!("expected DarwinAction::Check");
        }

        let false_check = Cli::try_parse_from([
            "clipnic",
            "darwin",
            "check",
            "--path",
            "skills/a",
            "--json-output=false",
        ])
        .expect("darwin check false");
        if let Commands::Darwin {
            action: DarwinAction::Check { json_output, .. },
        } = false_check.command
        {
            assert!(!json_output);
        } else {
            panic!("expected DarwinAction::Check");
        }
    }
}
