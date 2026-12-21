//! CLI handlers for `clipnic director` (All-in-One Shot-by-Shot Hybrid Director):
//! `optics-presets`, `init`, `validate`, `plan-shots`, and `assemble`.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::Subcommand;
use serde_json::json;
use vh_codefilm::{
    STORYBOARD_REL_PATH, StoryboardAssemblyOptions, assemble_storyboard_to_timeline,
    compile_storyboard_directions, load_storyboard, project_has_real_media_or_ui,
    save_storyboard_atomic, validate_storyboard_in_project,
};
use vh_core::{CameraOpticsSpec, HybridStoryboard, IpcRequest, ProjectSlug};
use vh_edl::ExportPresetKind;
use vh_ledger::Ledger;
use vh_vault::StudioVault;

use crate::{emit_json, try_ipc_notify};

#[derive(Subcommand)]
pub enum DirectorAction {
    /// Emit all camera bodies, lenses, apertures, 11 camera motions, lighting worlds, mixed-media passes, and visual carriers.
    #[command(name = "optics-presets")]
    OpticsPresets,
    /// Initialize a confined 4-beat starter `work/storyboard.json` inside a project.
    Init {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        title: Option<String>,
    },
    /// Run deterministic Design Brain anti-slop and on-disk asset validation on `work/storyboard.json`.
    Validate {
        #[arg(long)]
        slug: String,
    },
    /// Compile deterministic engine-specific `ShotDirectionPlan` recipes for every beat in `work/storyboard.json`.
    #[command(name = "plan-shots")]
    PlanShots {
        #[arg(long)]
        slug: String,
    },
    /// Assemble `work/storyboard.json` onto `work/timeline.json` and optionally render a verified MP4 via `vh-edl`.
    Assemble {
        #[arg(long)]
        slug: String,
        #[arg(long = "render-out")]
        render_out: Option<PathBuf>,
        #[arg(long, default_value = "1080p")]
        preset: String,
        #[arg(long)]
        nvenc: bool,
    },
}

impl DirectorAction {
    pub(crate) fn failure_context(&self) -> (&'static str, Option<&str>) {
        match self {
            Self::OpticsPresets => ("optics-presets", None),
            Self::Init { slug, .. } => ("init", Some(slug.as_str())),
            Self::Validate { slug } => ("validate", Some(slug.as_str())),
            Self::PlanShots { slug } => ("plan-shots", Some(slug.as_str())),
            Self::Assemble { slug, .. } => ("assemble", Some(slug.as_str())),
        }
    }
}

pub(crate) fn require_regular_project_dir(vault: &StudioVault, slug: &ProjectSlug) -> Result<PathBuf> {
    let vault_root = vault.root();
    let Ok(root_meta) = std::fs::symlink_metadata(vault_root) else {
        bail!("studio vault root does not exist");
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        bail!("studio vault root must be a regular non-symlink directory");
    }
    let canon_vault = std::fs::canonicalize(vault_root)?;

    let mut cur = vault_root.to_path_buf();
    for seg in ["Projects", "Active", slug.as_str()] {
        cur.push(seg);
        let Ok(meta) = std::fs::symlink_metadata(&cur) else {
            bail!("project '{slug}' does not exist in vault");
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            bail!("project '{slug}' path contains a symlink or non-directory ancestor");
        }
    }

    let canon_proj = std::fs::canonicalize(&cur)?;
    if !canon_proj.starts_with(&canon_vault) {
        bail!("project '{slug}' escapes studio vault root");
    }
    Ok(cur)
}

fn resolve_init_title(vault: &StudioVault, slug: &ProjectSlug, explicit: Option<&str>) -> String {
    if let Some(t) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return t.to_owned();
    }
    if let Ok(ledger) = Ledger::open_read_only(&vault.ledger_path())
        && let Ok(project) = ledger.get_project(slug)
        && !project.title.trim().is_empty()
    {
        return project.title;
    }
    slug.as_str().to_owned()
}

fn parse_director_export_preset(raw: &str) -> Result<ExportPresetKind> {
    let Some(preset) = ExportPresetKind::parse(raw) else {
        bail!("unsupported export preset '{raw}' (expected 1080p, 4k, or 9x16)");
    };
    match preset {
        ExportPresetKind::Youtube1080pFast
        | ExportPresetKind::Youtube4kMaster
        | ExportPresetKind::VerticalShort9x16 => Ok(preset),
        _ => bail!(
            "preset '{raw}' is not a video master preset for director assemble (expected 1080p, 4k, or 9x16)"
        ),
    }
}

fn relative_display(project_dir: &Path, path: &Path) -> String {
    let canon_root = std::fs::canonicalize(project_dir).unwrap_or_else(|_| project_dir.to_path_buf());
    path.strip_prefix(&canon_root)
        .or_else(|_| path.strip_prefix(project_dir))
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn handle_director(vault: &StudioVault, action: DirectorAction) -> Result<()> {
    match action {
        DirectorAction::OpticsPresets => {
            let catalog = CameraOpticsSpec::catalog();
            emit_json(&json!({
                "ok": true,
                "catalog": catalog,
            }))
        }
        DirectorAction::Init { slug, title } => {
            let parsed_slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_regular_project_dir(vault, &parsed_slug)?;
            let resolved_title = resolve_init_title(vault, &parsed_slug, title.as_deref());
            let storyboard = HybridStoryboard::starter_hybrid_template(&resolved_title);
            let saved_path = save_storyboard_atomic(&proj_dir, &storyboard)?;
            emit_json(&json!({
                "ok": true,
                "slug": parsed_slug.as_str(),
                "storyboard_rel": relative_display(&proj_dir, &saved_path),
                "shot_count": storyboard.shots.len(),
                "total_duration_ms": storyboard.total_duration_ms(),
                "storyboard": storyboard,
            }))
        }
        DirectorAction::Validate { slug } => {
            let parsed_slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_regular_project_dir(vault, &parsed_slug)?;
            let storyboard = load_storyboard(&proj_dir)?;
            let has_real_media = project_has_real_media_or_ui(&proj_dir);
            let report = validate_storyboard_in_project(&proj_dir, &storyboard);
            emit_json(&json!({
                "ok": report.ok,
                "slug": parsed_slug.as_str(),
                "storyboard_rel": STORYBOARD_REL_PATH,
                "project_has_real_media_or_ui": has_real_media,
                "report": report,
            }))
        }
        DirectorAction::PlanShots { slug } => {
            let parsed_slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_regular_project_dir(vault, &parsed_slug)?;
            let storyboard = load_storyboard(&proj_dir)?;
            let report = validate_storyboard_in_project(&proj_dir, &storyboard);
            let plans = compile_storyboard_directions(&storyboard);
            emit_json(&json!({
                "ok": report.ok,
                "slug": parsed_slug.as_str(),
                "title": storyboard.title,
                "storyboard_rel": STORYBOARD_REL_PATH,
                "shot_count": plans.len(),
                "total_duration_ms": storyboard.total_duration_ms(),
                "validation": report,
                "plans": plans,
            }))
        }
        DirectorAction::Assemble {
            slug,
            render_out,
            preset,
            nvenc,
        } => {
            let parsed_slug = ProjectSlug::parse(&slug)?;
            let proj_dir = require_regular_project_dir(vault, &parsed_slug)?;
            let parsed_preset = parse_director_export_preset(&preset)?;
            let storyboard = load_storyboard(&proj_dir)?;
            let result = assemble_storyboard_to_timeline(
                &proj_dir,
                &storyboard,
                &StoryboardAssemblyOptions {
                    render_out_rel: render_out,
                    preset: parsed_preset,
                    use_nvenc: nvenc,
                    actor: "vh-cli:director".to_owned(),
                },
            )?;
            let rendered_rel = result
                .rendered_output_path
                .as_deref()
                .map(|p| relative_display(&proj_dir, p));
            let _ = try_ipc_notify(
                vault,
                IpcRequest::TimelineUpdated {
                    slug: parsed_slug.clone(),
                    revision: result.timeline_revision,
                },
            );
            emit_json(&json!({
                "ok": true,
                "slug": parsed_slug.as_str(),
                "timeline_rel": relative_display(&proj_dir, &result.timeline_path),
                "timeline_revision": result.timeline_revision,
                "v1_clip_count": result.v1_clip_count,
                "v2_overlay_count": result.v2_overlay_count,
                "sounds_clip_count": result.sounds_clip_count,
                "caption_count": result.caption_count,
                "total_duration_ms": result.total_duration_ms,
                "rendered_output_rel": rendered_rel,
                "rendered_sha256": result.rendered_sha256.map(vh_core::ArtifactHash::to_hex),
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cli, Commands};
    use clap::Parser as _;

    #[test]
    fn director_cli_subcommands_parse_cleanly() {
        for argv in [
            vec!["clipnic", "director", "optics-presets", "--json"],
            vec![
                "clipnic",
                "director",
                "init",
                "--slug",
                "demo-film",
                "--title",
                "Launch",
            ],
            vec!["clipnic", "director", "validate", "--slug", "demo-film"],
            vec!["clipnic", "director", "plan-shots", "--slug", "demo-film"],
            vec![
                "clipnic",
                "director",
                "assemble",
                "--slug",
                "demo-film",
                "--render-out",
                "deliverables/cut.mp4",
                "--preset",
                "4k",
            ],
        ] {
            let parsed = Cli::try_parse_from(&argv)
                .unwrap_or_else(|e| panic!("failed to parse {argv:?}: {e}"));
            assert!(matches!(parsed.command, Commands::Director { .. }));
        }
    }

    #[test]
    fn director_init_validate_plan_and_preset_guard_work_on_temp_vault() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let slug = ProjectSlug::parse("hybrid-cli-demo").expect("slug");
        let proj_dir = vault.project_dir(&slug);
        std::fs::create_dir_all(&proj_dir).expect("create project dir");

        handle_director(
            &vault,
            DirectorAction::Init {
                slug: "hybrid-cli-demo".to_owned(),
                title: Some("CLI Showcase".to_owned()),
            },
        )
        .expect("init");

        let sb = load_storyboard(&proj_dir).expect("load initialized storyboard");
        assert_eq!(sb.title, "CLI Showcase");
        assert_eq!(sb.shots.len(), 4);

        handle_director(
            &vault,
            DirectorAction::Validate {
                slug: "hybrid-cli-demo".to_owned(),
            },
        )
        .expect("validate");

        handle_director(
            &vault,
            DirectorAction::PlanShots {
                slug: "hybrid-cli-demo".to_owned(),
            },
        )
        .expect("plan shots");

        assert!(parse_director_export_preset("1080p").is_ok());
        assert!(parse_director_export_preset("4k").is_ok());
        assert!(parse_director_export_preset("9x16").is_ok());
        assert!(parse_director_export_preset("wav").is_err());
        assert!(parse_director_export_preset("unknown").is_err());
    }
}
