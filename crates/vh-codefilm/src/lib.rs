pub mod contact_sheet;
pub mod fframes;
pub mod flow;
pub mod forensics;
pub mod huashu;
pub mod huashu_design;
pub mod huashu_motion;
pub mod hybrid_director;
pub mod motion_kit;
pub mod nuwa_darwin;
pub mod remotion_21st;
pub mod paid_jobs;
pub mod router;
pub mod sandbox;
pub mod sculta;
pub mod style_packs;

pub use contact_sheet::{ContactSheetArtifact, generate_contact_sheet};
pub use fframes::{FFramesAdapter, FFramesBackendConfig, FFramesPreset};
pub use flow::{
    FlowDoctorReport, FlowProjectManifest, FlowShotMode, FlowShotPacket, FlowValidationReport,
    PaidApiApprovalProof, approval_action_hash, check_before_paying,
    check_model_in_service, flow_doctor, flow_spend_is_off,
    flow_shot_action_hash, can_be_paid_for, flow_shot_for_target, generate_veo_official_api,
    import_flow_clip, init_flow_manifest, validate_flow_manifest,
};
pub use paid_jobs::{PaidJob, PaidJobState, PaidJobs, VeoFetch, fetch_paid_video, read_paid_jobs};
pub use forensics::{
    AudioCadenceSummary, ReaVideoAdapter, ReaVideoDoctorReport, ShotForensicSegment,
    VideoForensicsReport, build_shot_segments, fence_untrusted_text, parse_audio_cadence,
    parse_scene_cut_timestamps, render_video_md_blueprint,
};
pub use huashu::{
    HUASHU_ART_RECIPES, HUASHU_EXPLAINER_GRAMMARS, HuashuAdapter, HuashuArtFamily, HuashuArtRecipe,
    HuashuCanvasGrammar, HuashuCommandOutput, HuashuDoctorReport, HuashuExplainerGrammar,
    HuashuRenderSpecOptions, HuashuRenderStillsOptions, HuashuStyleEntry,
};
pub use huashu_design::{
    HuashuDesignAdapter, HuashuDesignDoctorReport, HuashuDesignSpecimen, check_html_remote_origins,
    looks_like_url_or_scheme, validate_design_asset_path, validate_offline_origin_allowlist,
    validate_ref_board_url,
};
pub use huashu_motion::{
    HuashuMotionAdapter, HuashuMotionDoctorReport, HuashuMotionRenderOptions,
    HuashuMotionSoundOptions, NON_MIT_EXCLUSIONS, ensure_signature_off,
    validate_motion_project_assets, validate_motion_target,
};
pub use hybrid_director::{
    AlphaOverlayDirection, BeatTiming, STORYBOARD_REL_PATH, ShotDirectionPlan,
    StoryboardAssemblyOptions, StoryboardAssemblyResult, assemble_storyboard_to_timeline,
    beat_start_times, compile_shot_direction, compile_storyboard_directions, load_storyboard,
    planned_beat_timing, project_has_real_media_or_ui, save_storyboard_atomic, shot_transition,
    storyboard_file_path, validate_storyboard_in_project,
};
pub use motion_kit::{
    BUNDLED_TRANSITION_PRESETS, BUNDLED_VIDEO_COMPONENTS, BundledMotionComponent,
    BundledTransitionPreset, write_motion_kit,
};
pub use nuwa_darwin::{
    DarwinAdapter, DarwinDoctorReport, NuwaAdapter, NuwaDoctorReport, NuwaHygieneFindings,
    scan_nuwa_target_hygiene, validate_darwin_key_outside_out, validate_darwin_screenshot_flags,
};
pub use remotion_21st::{
    Remotion21stAdapter, RemotionTemplateKind, StyleTeardownReport, TWENTY_FIRST_VIDEO_CATEGORIES,
    TwentyFirstSearchHit, VideoComponentCategory, extract_style_teardown,
    install_21st_component_scanned, search_21st_components,
};
pub use router::{EngineRecommendation, EngineRouter, ProductionIntent};
pub use sandbox::{
    SandboxScanReport, SecurityFinding, sandboxed_command, sanitized_command,
    scan_untrusted_source_tree,
};
pub use sculta::{
    SCULTA_ALLOWED_CAMERA_MOTIONS, ScultaAdapter, ScultaDoctorReport, ScultaEvalOptions,
    ScultaEvalResult, ScultaInspectResult, ScultaLintResult, ScultaReleaseAsset,
    ScultaVideoOptions, ScultaVideoResult,
};
pub use style_packs::{
    HuashuRailPairing, StyleCaptionTokens, StylePack, StylePaletteTokens, StyleSpringPhysics,
    StyleTypographyTokens, editorial_style_packs,
};

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;
use vh_core::{ArtifactHash, ConfinedPath, VideoEngineKind};

#[derive(Debug, Error)]
pub enum CodeFilmError {
    #[error("chrome/chromium binary not found for code-film capture")]
    BrowserMissing,

    #[error("code-film capture failed: {0}")]
    CaptureFailed(String),

    #[error("code-film render failed: {0}")]
    RenderFailed(String),

    #[error("sandbox policy rejected code-film tree: {0}")]
    SandboxRejected(String),

    #[error("untrusted url blocked by code-film sandbox: {0}")]
    UrlBlocked(String),

    #[error("media error: {0}")]
    Media(#[from] vh_media::MediaError),

    #[error("core path error: {0}")]
    Core(#[from] vh_core::CoreError),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesignTokenSet {
    pub bg_stage: String,
    pub bg_surface: String,
    pub text_primary: String,
    pub text_muted: String,
    pub accent_primary: String,
}

impl Default for DesignTokenSet {
    fn default() -> Self {
        Self {
            bg_stage: "#0C0C0E".to_owned(),
            bg_surface: "#18181B".to_owned(),
            text_primary: "#F0F1F3".to_owned(),
            text_muted: "#787B85".to_owned(),
            accent_primary: "#4C8DFF".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineDoctorReport {
    pub engine: VideoEngineKind,
    pub ready: bool,
    pub backend_label: String,
    pub licence_notice: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScaffoldRequest {
    pub project_root: PathBuf,
    pub composition_id: String,
    pub title: String,
    pub subtitle: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_secs: f32,
    pub tokens: DesignTokenSet,
}

#[derive(Debug, Clone)]
pub struct PreviewRequest {
    pub sandbox_dir: PathBuf,
    pub contact_sheet_dest: ConfinedPath,
}

#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub sandbox_dir: PathBuf,
    pub dest: ConfinedPath,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawRenderOutput {
    pub engine: VideoEngineKind,
    pub promoted_path: PathBuf,
    pub sha256: ArtifactHash,
    pub probe_json: String,
    pub contact_sheet: Option<ContactSheetArtifact>,
}

/// Deep module interface unifying `FFrames` (Rust) and Remotion + 21st.dev (React/TS)
/// so `vh-app`, `vh-cli`, and `vh-mcp` never duplicate engine-specific logic.
pub trait RenderAdapter: Send + Sync {
    fn kind(&self) -> VideoEngineKind;
    fn preflight(&self) -> Result<EngineDoctorReport, CodeFilmError>;
    fn scaffold_project(&self, req: &ScaffoldRequest) -> Result<PathBuf, CodeFilmError>;
    fn render_preview_stills(
        &self,
        req: &PreviewRequest,
    ) -> Result<ContactSheetArtifact, CodeFilmError>;
    fn render_master(&self, req: &RenderRequest) -> Result<RawRenderOutput, CodeFilmError>;
}

/// Discovers local Chrome/Chromium without ever downloading binaries.
pub fn find_browser() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut candidates = Vec::new();
    if let Ok(env_bin) = vh_core::compat::var("CLIPNIC_CHROME_BIN")
        && !env_bin.trim().is_empty()
    {
        candidates.push(PathBuf::from(env_bin));
    }
    if let Some(h) = home {
        candidates.push(h.join(".local/opt/chrome-stable/opt/google/chrome/chrome"));
        candidates.push(h.join(".local/bin/google-chrome"));
    }
    candidates.push(PathBuf::from("/usr/bin/chromium"));
    candidates.push(PathBuf::from("/usr/bin/google-chrome"));
    candidates.into_iter().find(|p| p.is_file())
}

/// Validates that a code-film entrypoint is a local regular HTML file strictly inside `film_root`.
pub fn validate_entrypoint(film_root: &Path, html_file: &Path) -> Result<ConfinedPath, CodeFilmError> {
    let raw = html_file.to_string_lossy().to_ascii_lowercase();
    if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("javascript:") {
        return Err(CodeFilmError::UrlBlocked(raw));
    }
    Ok(ConfinedPath::new(film_root, html_file)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn remote_urls_and_path_traversal_are_blocked() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            validate_entrypoint(tmp.path(), Path::new("https://evil.invalid/film.html")),
            Err(CodeFilmError::UrlBlocked(_))
        ));
        assert!(validate_entrypoint(tmp.path(), Path::new("../outside.html")).is_err());
    }

    #[test]
    fn engine_router_picks_expected_engines() {
        let rec_ff = EngineRouter::recommend(&ProductionIntent {
            needs_high_speed_vector_or_shader_motion: true,
            prompt_summary: "Beat-synced kinetic typography promo in fframes".to_owned(),
            ..Default::default()
        });
        assert_eq!(rec_ff.engine, VideoEngineKind::FFrames);

        let rec_rem = EngineRouter::recommend(&ProductionIntent {
            needs_react_ui_mockups_or_21st: true,
            prompt_summary: "SaaS product demo using 21st.dev video cursor spotlight".to_owned(),
            ..Default::default()
        });
        assert_eq!(rec_rem.engine, VideoEngineKind::Remotion21st);

        let rec_hyb = EngineRouter::recommend(&ProductionIntent {
            has_live_camera_or_screen: true,
            needs_alpha_overlays_over_footage: true,
            prompt_summary: "Talking head with animated lower thirds".to_owned(),
            ..Default::default()
        });
        assert_eq!(rec_hyb.engine, VideoEngineKind::Hybrid);
    }

    #[test]
    fn scaffolds_fframes_and_remotion_and_blocks_injected_code() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let req = ScaffoldRequest {
            project_root: tmp.path().to_path_buf(),
            composition_id: "launch-01".to_owned(),
            title: "Clipnic v6".to_owned(),
            subtitle: "Calm native desktop studio".to_owned(),
            width: 1920,
            height: 1080,
            fps: 30,
            duration_secs: 8.0,
            tokens: DesignTokenSet::default(),
        };

        let ff = FFramesAdapter::default();
        let ff_dir = ff.scaffold_project(&req).expect("scaffold fframes");
        assert!(ff_dir.join("Cargo.toml").is_file());
        assert!(ff_dir.join("src/theme.rs").is_file());
        assert!(scan_untrusted_source_tree(&ff_dir).expect("scan ff").clean);

        let rem = Remotion21stAdapter;
        let rem_dir = rem.scaffold_project(&req).expect("scaffold remotion");
        assert!(rem_dir.join("package.json").is_file());
        assert!(rem_dir.join("src/Composition.tsx").is_file());
        assert!(scan_untrusted_source_tree(&rem_dir).expect("scan rem").clean);

        // Inject malicious 21st component payload -> must be caught by CaMeL scanner.
        std::fs::write(
            rem_dir.join("src/components/21st/BadBlock.tsx"),
            "import { exec } from 'node:child_process'; export const Bad = () => null;\n",
        )
        .expect("write bad");
        let bad_scan = scan_untrusted_source_tree(&rem_dir).expect("scan bad");
        assert!(!bad_scan.clean);
        assert!(!bad_scan.findings.is_empty());

        let saas_dir = rem
            .scaffold_with_template(&req, RemotionTemplateKind::SaasMotionSystem)
            .expect("scaffold saas");
        assert!(saas_dir.join("src/components/Stage.tsx").is_file());
        assert!(saas_dir.join("src/components/mockups/BrowserWindow.tsx").is_file());
        assert!(saas_dir.join("src/components/mockups/CodeEditorWindow.tsx").is_file());
        assert!(saas_dir.join("src/animation/CameraMove.tsx").is_file());
        assert!(saas_dir.join("src/animation/CrossfadeTransition.tsx").is_file());
        assert!(saas_dir.join("src/DemoReel.tsx").is_file());
        assert!(scan_untrusted_source_tree(&saas_dir).expect("scan saas").clean);
    }

    #[test]
    fn extracts_style_teardown_frames_and_metadata() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let clip = tmp.path().join("ref.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin", "-y", "-v", "error", "-f", "lavfi", "-i",
                "testsrc2=duration=2:size=640x360:rate=30",
                "-c:v", "libx264", "-preset", "veryfast",
            ])
            .arg(&clip)
            .status()
            .expect("ffmpeg");
        assert!(st.success());

        let out_dir = tmp.path().join("teardown");
        let rep = extract_style_teardown(&clip, &out_dir).expect("teardown");
        assert_eq!(rep.width, 640);
        assert_eq!(rep.height, 360);
        assert!(rep.duration_sec >= 1.8);
        assert_eq!(rep.sample_frames.len(), 4);
    }

    #[test]
    fn motion_kit_and_fframes_presets_pass_camel_scan() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let req = ScaffoldRequest {
            project_root: tmp.path().to_path_buf(),
            composition_id: "kit-01".to_owned(),
            title: "Launch Metrics".to_owned(),
            subtitle: "100 percent native".to_owned(),
            width: 1920,
            height: 1080,
            fps: 30,
            duration_secs: 6.0,
            tokens: DesignTokenSet::default(),
        };

        let rem_dir = Remotion21stAdapter
            .scaffold_with_template(&req, RemotionTemplateKind::Minimal21st)
            .expect("remotion");
        for comp in BUNDLED_VIDEO_COMPONENTS {
            assert!(rem_dir.join("src/components/video").join(comp.file_name).is_file());
        }
        assert!(rem_dir.join("src/transitions/presets.ts").is_file());
        assert_eq!(BUNDLED_VIDEO_COMPONENTS.len(), 8);
        assert_eq!(BUNDLED_TRANSITION_PRESETS.len(), 6);
        assert!(scan_untrusted_source_tree(&rem_dir).expect("scan kit").clean);

        let ff = FFramesAdapter::default();
        for preset in [
            FFramesPreset::TitleCard,
            FFramesPreset::MetricCard,
            FFramesPreset::LowerThird,
            FFramesPreset::SplitCompare,
        ] {
            let mut p_req = req.clone();
            p_req.composition_id = format!("preset-{}", preset.as_str());
            let dir = ff.scaffold_with_preset(&p_req, preset).expect("ff preset");
            assert!(dir.join("src/lib.rs").is_file());
            assert!(scan_untrusted_source_tree(&dir).expect("scan ff").clean);
        }
    }

    #[test]
    fn flow_validation_and_paid_api_fail_closed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let manifest_path = init_flow_manifest(tmp.path(), "Flow Demo", &[]).expect("init flow");
        let raw = std::fs::read_to_string(&manifest_path).expect("read shots");
        let manifest: FlowProjectManifest = serde_json::from_str(&raw).expect("parse shots");
        let report = validate_flow_manifest(&manifest, tmp.path());
        assert!(report.ok);
        assert_eq!(report.shot_count, 1);

        let unapproved = PaidApiApprovalProof {
            approval_id: String::new(),
            approved: false,
        };
        let dest = ConfinedPath::new(tmp.path(), Path::new("out.mp4")).expect("dest");
        let hash = vh_core::ArtifactHash::of_slice(b"");
        let err =
            generate_veo_official_api(&unapproved, &manifest.shots[0], tmp.path(), hash, &dest)
                .expect_err("must fail closed");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
    }

    #[test]
    fn editorial_style_packs_are_complete() {
        let packs = editorial_style_packs();
        assert_eq!(packs.len(), 6);
        for expected in [
            "Porcelain Coral",
            "Porcelain Sage",
            "Porcelain Rose",
            "Graphite Coral",
            "Graphite Mint",
            "Graphite Rose",
        ] {
            assert!(
                packs.iter().any(|p| p.name == expected),
                "missing style pack {expected}"
            );
        }
    }

    #[test]
    fn live_huashu_best_one_doctors_are_ready_under_bwrap_when_installed() {
        if !crate::sandbox::bwrap_available_for_tests() {
            eprintln!("skipped: bwrap is not installed and project code is refused without it");
            return;
        }
        let motion = HuashuMotionAdapter::default();
        if motion.engine_root.is_dir() {
            let report = motion.doctor();
            assert!(
                report.ready,
                "HuashuMotionAdapter live doctor not ready: notes={:?}, out={:?}",
                report.notes,
                report.om_doctor_output
            );
        }

        let art = HuashuAdapter::default();
        if art.engine_root.is_dir() {
            let report = art.doctor();
            assert!(
                report.ready,
                "HuashuAdapter live doctor not ready: notes={:?}",
                report.notes
            );
        }

        let design = HuashuDesignAdapter::default();
        if design.engine_root.is_dir() {
            let report = design.doctor();
            assert!(
                report.ready,
                "HuashuDesignAdapter live doctor not ready: notes={:?}, caps={:?}",
                report.notes,
                report.capabilities_json
            );
            assert!(report.node_modules_present);
            assert!(report.capabilities_json.is_some());
        }

        let nuwa = NuwaAdapter::default();
        if nuwa.engine_root.is_dir() {
            let report = nuwa.doctor();
            assert!(
                report.ready,
                "NuwaAdapter live doctor not ready: notes={:?}",
                report.notes
            );
        }

        let darwin = DarwinAdapter::default();
        if darwin.engine_root.is_dir() {
            let report = darwin.doctor();
            assert!(
                report.ready,
                "DarwinAdapter live doctor not ready: notes={:?}",
                report.notes
            );
        }
    }
}
