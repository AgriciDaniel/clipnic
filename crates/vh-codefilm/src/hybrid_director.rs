//! Hybrid Multi-Engine Shot Compiler, Confined Storyboard Persistence, and
//! One-Click Multi-Track `vh-edl` Timeline Assembler.
//!
//! Deterministically translates per-shot `CameraOpticsSpec`, `VideoEngineKind`,
//! and `VisualCarrierKind` specifications into concrete engine execution plans,
//! persists `work/storyboard.json` atomically without following symlinks, and
//! assembles validated multi-engine beats onto `work/timeline.json` (V1, V2
//! transparent alpha overlays, SOUNDS, and T1 captions) with optional
//! `vh-edl` mastering (`yuv420p` + `-14 LUFS` + `+faststart`).

use crate::CodeFilmError;
use crate::huashu::confine_project_path;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};
use std::fs::{self, File};
use std::io::Read as _;
#[cfg(unix)]
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::path::{Component, Path, PathBuf};
use vh_core::{
    Aperture, ArtifactHash, CameraBody, CameraMotionPreset, CameraOpticsSpec, ConfinedPath,
    HybridStoryboard, LensMm, LightingWorld, MixedMediaPass, StoryboardShot,
    StoryboardValidationIssue, StoryboardValidationReport, ValidationSeverity, VideoEngineKind,
    VisualCarrierKind, validate_storyboard_anti_slop, validate_storyboard_rel_path,
};
use vh_edl::{ExportOptions, ExportPresetKind, compile_timeline_and_render_in_project};
use vh_media::probe_json_cancelable;
use vh_timeline::{
    AudioTrackClip, ClipColorGrade, ClipTransform, MotionPreset, OverlayClip, OverlayKind,
    ProjectTimeline, TimelineHistory, TimelineMarker, TimelineOp, TransitionKind,
};

/// Canonical project-relative path for the Hybrid Director storyboard JSON.
pub const STORYBOARD_REL_PATH: &str = "work/storyboard.json";

/// Maximum accepted byte size when loading `work/storyboard.json` (2 MiB).
const MAX_STORYBOARD_BYTES: u64 = 2 * 1024 * 1024;

/// Maximum directory traversal depth when scanning a project for real media/UI files.
const MAX_MEDIA_SCAN_DEPTH: usize = 3;

/// Maximum entries inspected while detecting existing real project media or UI assets.
const MAX_MEDIA_SCAN_ENTRIES: usize = 256;

/// Transparent V2 overlay export plan paired with a storyboard shot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlphaOverlayDirection {
    pub overlay_engine: VideoEngineKind,
    pub export_args: Vec<String>,
    pub compositing_notes: String,
}

/// Deterministic engine-specific execution recipe compiled from one `StoryboardShot`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShotDirectionPlan {
    pub shot_id: String,
    pub title: String,
    pub duration_ms: u64,
    pub engine: VideoEngineKind,
    pub carrier: VisualCarrierKind,
    pub optics_summary: String,
    pub prompt_or_recipe: String,
    pub execution_steps: Vec<String>,
    pub cost_fallback_ladder: Vec<String>,
    pub alpha_overlay: Option<AlphaOverlayDirection>,
    pub sfx_cue: Option<String>,
    pub design_brain_justification: String,
}

/// Configuration for assembling `work/storyboard.json` onto `work/timeline.json`
/// and optionally rendering a verified MP4 via `vh-edl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoryboardAssemblyOptions {
    pub render_out_rel: Option<PathBuf>,
    pub preset: ExportPresetKind,
    pub use_nvenc: bool,
    pub actor: String,
}

impl Default for StoryboardAssemblyOptions {
    fn default() -> Self {
        Self {
            render_out_rel: None,
            preset: ExportPresetKind::Youtube1080pFast,
            use_nvenc: false,
            actor: "HybridDirector".to_owned(),
        }
    }
}

/// Verified outcome of assembling a `HybridStoryboard` onto `work/timeline.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoryboardAssemblyResult {
    pub timeline_path: PathBuf,
    pub timeline_revision: u64,
    pub v1_clip_count: usize,
    pub v2_overlay_count: usize,
    pub sounds_clip_count: usize,
    pub caption_count: usize,
    pub total_duration_ms: u64,
    pub rendered_output_path: Option<PathBuf>,
    pub rendered_sha256: Option<ArtifactHash>,
    pub rendered_probe_json: Option<String>,
}

/// Canonical path to `work/storyboard.json` inside `project_dir`.
pub fn storyboard_file_path(project_dir: &Path) -> PathBuf {
    project_dir.join("work").join("storyboard.json")
}

fn camera_body_optics_phrase(body: CameraBody) -> &'static str {
    match body {
        CameraBody::ModernClean => {
            "modern clean digital cinema sensor, crisp tonal separation, zero artificial grain"
        }
        CameraBody::Film35mm => {
            "35mm motion-picture film stock, organic fine grain, smooth highlight roll-off"
        }
        CameraBody::AnamorphicCinema => {
            "anamorphic widescreen cinema optics, oval bokeh, restrained practical horizontal flare"
        }
        CameraBody::Super16mm => {
            "Super 16mm photochemical texture, tactile grain structure, warm midtone density"
        }
        CameraBody::HandheldDoc => {
            "documentary shoulder-mounted digital camera, honest natural exposure, grounded framing"
        }
        CameraBody::StudioMacro => {
            "precision macro bellows studio rig, crisp micro-texture detail, controlled plane of focus"
        }
    }
}

fn lens_optics_phrase(lens: LensMm) -> &'static str {
    match lens {
        LensMm::Mm16 => "16mm ultra-wide prime with expansive environmental context",
        LensMm::Mm24 => "24mm wide editorial prime with clean architectural verticals",
        LensMm::Mm35 => "35mm documentary prime with natural human perspective",
        LensMm::Mm50 => "50mm standard prime with balanced subject isolation",
        LensMm::Mm85 => "85mm portrait telephoto prime with flattering background compression",
        LensMm::Mm100Macro => "100mm macro prime capturing physical surface texture up close",
    }
}

fn aperture_optics_phrase(aperture: Aperture) -> &'static str {
    match aperture {
        Aperture::F1_4Shallow => "f/1.4 wide open, shallow depth of field isolating the primary subject",
        Aperture::F2_8Balanced => "f/2.8 balanced depth of field keeping subject sharp with gentle background falloff",
        Aperture::F8_0Deep => "f/8.0 deep focus keeping foreground interface, subject, and background legible",
    }
}

fn lighting_world_phrase(lighting: LightingWorld) -> &'static str {
    match lighting {
        LightingWorld::NaturalWindow => {
            "soft directional natural window daylight at 5600K with honest shadow falloff"
        }
        LightingWorld::TungstenStudio => {
            "motivated 3200K tungsten studio key light with controlled neutral fill"
        }
        LightingWorld::HighContrastEditorial => {
            "sculpted high-contrast editorial key lighting with clean specular edges and deep neutral blacks"
        }
        LightingWorld::OvercastSoft => {
            "even diffused overcast softbox illumination with zero harsh hotspots"
        }
        LightingWorld::GoldenHour => {
            "low-angle warm golden-hour practical key light with long directional shadows"
        }
        LightingWorld::DarkGraphiteScreen => {
            "pure-neutral dark graphite (#0C0C0E / #18181B) studio monitor illumination with calibrated UI contrast"
        }
    }
}

fn camera_motion_physical_phrase(motion: CameraMotionPreset) -> &'static str {
    match motion {
        CameraMotionPreset::LockedTripod => "locked tripod frame with zero drift",
        CameraMotionPreset::SlowDollyIn => "smooth mechanical track slow dolly-in advancing 10 percent toward the subject",
        CameraMotionPreset::PullOutReveal => "controlled track pull-out revealing the surrounding workspace context",
        CameraMotionPreset::CrashZoom => "decisive mechanical crash zoom punching in cleanly onto the focal detail",
        CameraMotionPreset::CraneUp => "steady vertical jib crane rise opening the frame cleanly",
        CameraMotionPreset::WhipPanLeft => "fast kinetic whip pan left linking directly into the next beat",
        CameraMotionPreset::WhipPanRight => "fast kinetic whip pan right linking directly into the next beat",
        CameraMotionPreset::OrbitalArc => "measured 15-degree dolly orbital arc around the central subject",
        CameraMotionPreset::HandheldMicro => "subtle restrained handheld micro-breathing without disorienting shake",
        CameraMotionPreset::FpvSweep => "continuous low-clearance FPV sweep gliding across the subject plane",
        CameraMotionPreset::Snorricam => "body-locked snorricam rig keeping the foreground subject pinned while the background shifts",
    }
}

fn gsap_recipe_for_motion(motion: CameraMotionPreset, dur_sec: f64) -> String {
    match motion {
        CameraMotionPreset::LockedTripod => format!(
            "gsap.set('#stage', {{ scale: 1.0, x: 0, y: 0 }}); stagger foreground elements with ease: 'power3.out' inside {dur_sec:.2}s"
        ),
        CameraMotionPreset::SlowDollyIn => format!(
            "gsap.fromTo('#stage', {{ scale: 1.0 }}, {{ scale: 1.10, duration: {dur_sec:.2}, ease: 'power1.inOut' }})"
        ),
        CameraMotionPreset::PullOutReveal => format!(
            "gsap.fromTo('#stage', {{ scale: 1.14 }}, {{ scale: 1.0, duration: {dur_sec:.2}, ease: 'power2.out' }})"
        ),
        CameraMotionPreset::CrashZoom => format!(
            "gsap.fromTo('#stage', {{ scale: 1.0 }}, {{ scale: 1.24, duration: {:.2}, ease: 'expo.inOut' }})",
            (dur_sec * 0.25).clamp(0.22, 0.45)
        ),
        CameraMotionPreset::CraneUp => format!(
            "gsap.fromTo('#stage', {{ y: 48, scale: 1.04 }}, {{ y: -24, scale: 1.10, duration: {dur_sec:.2}, ease: 'power2.inOut' }})"
        ),
        CameraMotionPreset::WhipPanLeft => {
            "gsap.fromTo('#stage', { x: 180, filter: 'blur(6px)' }, { x: 0, filter: 'blur(0px)', duration: 0.28, ease: 'power4.out' })".to_owned()
        }
        CameraMotionPreset::WhipPanRight => {
            "gsap.fromTo('#stage', { x: -180, filter: 'blur(6px)' }, { x: 0, filter: 'blur(0px)', duration: 0.28, ease: 'power4.out' })".to_owned()
        }
        CameraMotionPreset::OrbitalArc => format!(
            "gsap.fromTo('#camera-rig', {{ rotationY: -7, x: -32 }}, {{ rotationY: 7, x: 32, duration: {dur_sec:.2}, ease: 'sine.inOut' }})"
        ),
        CameraMotionPreset::HandheldMicro => format!(
            "deterministic micro-drift timeline over {dur_sec:.2}s (x: +/-4px, y: +/-3px, rotation: +/-0.35deg, ease: 'sine.inOut')"
        ),
        CameraMotionPreset::FpvSweep => format!(
            "gsap.fromTo('#stage', {{ scale: 1.05, rotationZ: -2.0, y: 24 }}, {{ scale: 1.20, rotationZ: 0, y: -12, duration: {dur_sec:.2}, ease: 'power3.inOut' }})"
        ),
        CameraMotionPreset::Snorricam => format!(
            "pin '#subject' at scale 1.06 while translating '#backdrop' y: -14 -> 14 over {dur_sec:.2}s with ease: 'sine.inOut'"
        ),
    }
}

fn remotion_camera_recipe(motion: CameraMotionPreset) -> &'static str {
    match motion {
        CameraMotionPreset::LockedTripod => {
            "fixed CameraMove (scale=1.0, translate=0) with fps-normalized spring() entrance on real UI callouts"
        }
        CameraMotionPreset::SlowDollyIn => {
            "clamped interpolate(frame, [0, durationInFrames], [1.0, 1.10], { extrapolateLeft: 'clamp', extrapolateRight: 'clamp' })"
        }
        CameraMotionPreset::PullOutReveal => {
            "clamped interpolate(frame, [0, durationInFrames], [1.14, 1.0], { extrapolateLeft: 'clamp', extrapolateRight: 'clamp' })"
        }
        CameraMotionPreset::CrashZoom => {
            "spring({ frame, fps, config: { damping: 16, stiffness: 220 } }) punching scale 1.0 -> 1.22 onto target UI region"
        }
        CameraMotionPreset::CraneUp => {
            "clamped interpolate(frame, [0, durationInFrames], [44, -20], { extrapolateLeft: 'clamp', extrapolateRight: 'clamp' }) on translateY"
        }
        CameraMotionPreset::WhipPanLeft => {
            "spring({ frame, fps, config: { damping: 18, stiffness: 260 } }) whip-panning translateX 180 -> 0"
        }
        CameraMotionPreset::WhipPanRight => {
            "spring({ frame, fps, config: { damping: 18, stiffness: 260 } }) whip-panning translateX -180 -> 0"
        }
        CameraMotionPreset::OrbitalArc => {
            "perspective(1200px) rotateY clamped -6deg -> +6deg across durationInFrames"
        }
        CameraMotionPreset::HandheldMicro => {
            "deterministic Math.sin(frame / fps * 2.1) * 3px subtle drift around scale 1.03"
        }
        CameraMotionPreset::FpvSweep => {
            "clamped interpolate scale 1.05 -> 1.18 with rotateZ -1.8deg -> 0deg across durationInFrames"
        }
        CameraMotionPreset::Snorricam => {
            "pinned foreground UI component at scale 1.04 over gently drifting background plate"
        }
    }
}

fn huashu_art_style_mapping(pass: MixedMediaPass, lighting: LightingWorld) -> (&'static str, &'static str) {
    match pass {
        MixedMediaPass::EditorialPaperCut => (
            "editorial paper-cut collage (07_paper_collage / scanned layered paper stock)",
            "Layered paper-cut silhouettes with crisp shadow registration and zero floating ornament cards",
        ),
        MixedMediaPass::RisographInk => (
            "risograph / ink / woodblock / bauhaus print (01_ink_wash, 04_ukiyo_woodblock, 05_bauhaus_grid)",
            "Two-tone ink register and carved woodblock or Bauhaus drafting lines anchored to real subject geometry",
        ),
        MixedMediaPass::KineticTypeOverlay => (
            "Canvas explainer grammar y5_kinetic_type",
            "High-contrast editorial kinetic typography timed to beats with strict 15-word max per frame",
        ),
        MixedMediaPass::FilmGrainHalation => (
            "painterly fine-art stock (02_oil_impasto / 09_postimp with film grain pass)",
            "Tactile painterly brushstrokes with controlled analog halation and organic grain",
        ),
        MixedMediaPass::SplitScreenComparison => (
            "split comparison Canvas grammar (05_bauhaus_grid / y2_kurzgesagt_cards)",
            "Side-by-side real before/after comparison anchored to actual project measurements",
        ),
        MixedMediaPass::None => match lighting {
            LightingWorld::HighContrastEditorial | LightingWorld::DarkGraphiteScreen => (
                "curated graphic modernist Canvas recipe (05_bauhaus_grid)",
                "Clean modernist drafting composition passing anti-slideshow qa.py",
            ),
            _ => (
                "curated painterly Canvas recipe (01_ink_wash / 03_watercolor_wash)",
                "Restrained ink and watercolor motion strokes passing anti-slideshow qa.py",
            ),
        },
    }
}

fn build_alpha_overlay_direction(shot: &StoryboardShot) -> Option<AlphaOverlayDirection> {
    let overlay_engine = shot.alpha_overlay_engine.or_else(|| {
        shot.alpha_overlay_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(|_| VideoEngineKind::HuashuMotion)
    })?;

    let out_target = shot
        .alpha_overlay_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || format!("work/overlays/{}-alpha.webm", shot.shot_id),
            ToOwned::to_owned,
        );

    let (export_args, compositing_notes) = match overlay_engine {
        VideoEngineKind::HuashuMotion => (
            vec![
                "om".to_owned(),
                "render".to_owned(),
                "--transparent".to_owned(),
                "--format".to_owned(),
                "webm".to_owned(),
                "--alpha".to_owned(),
                "--out".to_owned(),
                out_target,
            ],
            "Render transparent alpha WebM (VP9 yuva420p) or ProRes 4444 with GSAP 3.14 beat timing and composite onto V2 over the real carrier.".to_owned(),
        ),
        VideoEngineKind::HuashuArtMotion => (
            vec![
                "scripts/engine/render.py".to_owned(),
                "--alpha".to_owned(),
                "--out".to_owned(),
                out_target,
            ],
            "Render transparent Canvas alpha cutaway pass for V2 compositing while preserving real subject legibility underneath.".to_owned(),
        ),
        _ => (
            vec![
                "clipnic".to_owned(),
                "huashu-motion".to_owned(),
                "render".to_owned(),
                "--transparent".to_owned(),
                "--format".to_owned(),
                "webm".to_owned(),
                "--out-rel".to_owned(),
                out_target,
            ],
            format!(
                "Composite transparent {} V2 overlay over V1 real carrier with aligned start_ms and duration_ms.",
                overlay_engine.as_str()
            ),
        ),
    };

    Some(AlphaOverlayDirection {
        overlay_engine,
        export_args,
        compositing_notes,
    })
}

/// Deterministically compiles a single `StoryboardShot` into concrete engine-specific
/// execution instructions grounded in physical camera/optics grammar and Design Brain rules.
pub fn compile_shot_direction(shot: &StoryboardShot) -> ShotDirectionPlan {
    let dur_sec = (shot.duration_ms.max(100) as f64) / 1000.0;
    let optics = shot.optics;
    let optics_summary = optics.summary_line();
    let carrier_ref = shot
        .carrier_source_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("<assign project-relative real carrier>");

    let cost_fallback_ladder = vec![
        "1. Real camera or screen footage inside project inputs/ ($0).".to_owned(),
        "2. Real app UI capture via Playwright or Spectacle ($0).".to_owned(),
        "3. Directed agy Google AI Ultra hero plate + 2.5D Ken Burns / Huashu depth ($0).".to_owned(),
        "4. Tier 0 open-archive media (Wikimedia, Archive.org, NASA) with attribution ($0).".to_owned(),
        format!("5. {}", vh_core::paid_video::generated_motion_step()),
    ];

    let (prompt_or_recipe, execution_steps) = match shot.engine {
        VideoEngineKind::Hybrid => {
            let prompt = format!(
                "SUBJECT ({}): {}. OPTICS: {}, {}, {}. CAMERA RIG: {}. LIGHTING: {}. MIXED-MEDIA PASS: {}. NEGATIVE: no garbled UI text, no synthetic sine waves, no floating 3D cards, no purple/indigo neon glow.",
                shot.carrier.label(),
                shot.title,
                camera_body_optics_phrase(optics.camera_body),
                lens_optics_phrase(optics.lens_mm),
                aperture_optics_phrase(optics.aperture),
                camera_motion_physical_phrase(optics.camera_motion),
                lighting_world_phrase(optics.lighting_world),
                optics.mixed_media_pass.label(),
            );
            let steps = vec![
                format!("Prefer $0 real footage or real UI capture ({carrier_ref}) first."),
                "If generating a cinema hero plate, use agy ($0) with the exact optics prompt block and animate via subtle 2.5D Ken Burns on V1.".to_owned(),
                vh_core::paid_video::generated_motion_step(),
                format!("Deliver shot clip ({dur_sec:.2}s) to work/shots/{}.mp4 and inspect via 3x2 contact sheet.", shot.shot_id),
            ];
            (prompt, steps)
        }
        VideoEngineKind::HuashuMotion => {
            let gsap = gsap_recipe_for_motion(optics.camera_motion, dur_sec);
            let alpha_note = if shot.alpha_overlay_engine.is_some()
                || shot.alpha_overlay_path.is_some()
            {
                " Export V2 transparent overlay via `om render --transparent --format webm` (--alpha)."
            } else {
                ""
            };
            let recipe = format!(
                "GSAP 3.14 motion recipe for '{}' ({dur_sec:.2}s, carrier: {}): {}. Lighting palette: {}. Mixed-media finish: {}.{}",
                shot.title,
                shot.carrier.label(),
                gsap,
                lighting_world_phrase(optics.lighting_world),
                optics.mixed_media_pass.label(),
                alpha_note,
            );
            let steps = vec![
                format!("Anchor scene to real carrier '{}' ({carrier_ref}); forbid synthetic sine waves or floating cards.", shot.carrier.label()),
                format!("Implement GSAP 3.14 transform curve: {gsap}."),
                "Run `clipnic huashu-motion check` and `om still` frame review before final render.".to_owned(),
                "When building a V2 overlay, render with `--transparent --format webm` (VP9 yuva420p) or ProRes 4444 (`--alpha`).".to_owned(),
            ];
            (recipe, steps)
        }
        VideoEngineKind::Remotion21st => {
            let cam = remotion_camera_recipe(optics.camera_motion);
            let recipe = format!(
                "Remotion v4 + 21st.dev composition for '{}' ({dur_sec:.2}s, carrier: {} at {}): mount real product PNG/MP4 or curated 21st.dev component (`npx 21st` scanned by CaMeL) under {}. Palette: {}.",
                shot.title,
                shot.carrier.label(),
                carrier_ref,
                cam,
                lighting_world_phrase(optics.lighting_world),
            );
            let steps = vec![
                "Pull or select curated React/Tailwind UI component via `npx 21st` or local `BUNDLED_VIDEO_COMPONENTS`, then run CaMeL source scan (`scan_untrusted_source_tree`).".to_owned(),
                format!("Mount real product capture ({carrier_ref}) via `<Img />` or `<OffthreadVideo />` with zero lorem ipsum or placeholder boxes."),
                format!("Drive camera and callout timing via fps-normalized `spring()` and clamped `interpolate()`: {cam}."),
                "Render stills and verify typography sharpness before exporting MP4 for V1 timeline assembly.".to_owned(),
            ];
            (recipe, steps)
        }
        VideoEngineKind::HuashuArtMotion => {
            let (style_id, style_notes) =
                huashu_art_style_mapping(optics.mixed_media_pass, optics.lighting_world);
            let recipe = format!(
                "Huashu Art Motion mixed-media beat '{}' ({dur_sec:.2}s): style={style_id}. {style_notes}. Camera motion feel: {}.",
                shot.title,
                camera_motion_physical_phrase(optics.camera_motion),
            );
            let steps = vec![
                format!("Select curated art-history recipe or Canvas grammar: {style_id}."),
                format!("Direct a tight {dur_sec:.2}s tactile cutaway matching '{}' motion rhythm.", optics.camera_motion.label()),
                "Run `clipnic huashu-art lint` and `clipnic huashu-art qa` inside the offline bubblewrap sandbox (zero static-slide regressions).".to_owned(),
                "Export clean MP4 or `--alpha` clip and mount onto the unified `vh-edl` timeline.".to_owned(),
            ];
            (recipe, steps)
        }
        VideoEngineKind::HuashuDesign => {
            let recipe = format!(
                "Huashu Design real-data graphic for '{}' ({dur_sec:.2}s): carrier={} ({carrier_ref}). Lighting world: {}. Enforce `design_lint.py` and verified real numbers only.",
                shot.title,
                shot.carrier.label(),
                lighting_world_phrase(optics.lighting_world),
            );
            let steps = vec![
                format!("Bind every metric and chart directly to verified project JSON or real screenshot ({carrier_ref}); reject invented placeholder numbers."),
                "Run `clipnic huashu-design lint` (`design_lint.py`) verifying typography minimums, zero overlap, and offline-first zero-remote-origin HTML.".to_owned(),
                "Export crisp 1920x1080 PNG still or slide asset for V1 Ken Burns or V2 proof card compositing.".to_owned(),
            ];
            (recipe, steps)
        }
        VideoEngineKind::FFrames => {
            let recipe = format!(
                "FFrames native Rust (`svgr!`) real-data graphic for '{}' ({dur_sec:.2}s): carrier={} ({carrier_ref}). Motion: {}. Deterministic Skia frames driven strictly by verified metrics.",
                shot.title,
                shot.carrier.label(),
                camera_motion_physical_phrase(optics.camera_motion),
            );
            let steps = vec![
                format!("Feed verified project JSON metrics into `svgr!` composition (zero placeholder or synthetic curves; source: {carrier_ref})."),
                "Verify deterministic Rust compile and CaMeL scan (`clipnic fframes preflight` + contact sheet preview).".to_owned(),
                "Render yuv420p beat clip aligned to AudioMap downbeats for V1 assembly.".to_owned(),
            ];
            (recipe, steps)
        }
        VideoEngineKind::Sculta => {
            let recipe = format!(
                "Sculta pure-Rust 3D shot '{}' ({dur_sec:.2}s, carrier: {}): author watertight Sculta-Pipe under work/3d/, pass `sculta lint --json` (zero findings) and `--strict`, then either render zero-GPU animated MP4 (`clipnic sculta render-video`) or load the Y-up GLB into huashu-motion via `OM3.gltf` with studio PBR lighting.",
                shot.title,
                shot.carrier.label(),
            );
            let steps = vec![
                "Check `clipnic sculta doctor` (v0.4.7 external GPL-3.0-or-later CLI only; .blend bridge disabled).".to_owned(),
                "Lint with `--no-fs` and clear all `findings` (`PART_INTERSECTION`, `FLOATING_SHELL`) before strict export.".to_owned(),
                format!("Path 1 (fast CAD turntable/moving parts): run `clipnic sculta render-video` ({dur_sec:.2}s) or Path 2 (cinema PBR): export `scene.glb` and load via `OM3.gltf` in huashu-motion."),
                "Inspect `preview.png` and final frames via `studio_look_at_shot` before placing on V1.".to_owned(),
            ];
            (recipe, steps)
        }
        VideoEngineKind::TalkingHead => {
            let recipe = format!(
                "Talking-Head / real footage beat '{}' ({dur_sec:.2}s, source: {carrier_ref}): {}, {}, {}. Finishing chain: Maxine Eye Contact (blinks preserved), Studio Voice blend 25, -0.5 semitone voice EQ, -14 LUFS master.",
                shot.title,
                camera_body_optics_phrase(optics.camera_body),
                lens_optics_phrase(optics.lens_mm),
                lighting_world_phrase(optics.lighting_world),
            );
            let steps = vec![
                format!("Confine recorded camera source at {carrier_ref} inside project inputs/."),
                "Run `video-polish` finishing chain one NIM container at a time and stop containers immediately after completion.".to_owned(),
                "Preserve original audio sync, verify -14 LUFS master loudness, and trim silence heads/tails cleanly.".to_owned(),
            ];
            (recipe, steps)
        }
        _ => {
            let recipe = format!(
                "Shot '{}' ({dur_sec:.2}s, engine: {}, carrier: {}): {}.",
                shot.title,
                shot.engine.as_str(),
                shot.carrier.label(),
                optics_summary,
            );
            let steps = vec![
                format!("Verify real carrier at {carrier_ref} against Design Brain anti-slop gate."),
                "Render yuv420p beat clip and assemble onto work/timeline.json.".to_owned(),
            ];
            (recipe, steps)
        }
    };

    ShotDirectionPlan {
        shot_id: shot.shot_id.clone(),
        title: shot.title.clone(),
        duration_ms: shot.duration_ms,
        engine: shot.engine,
        carrier: shot.carrier,
        optics_summary,
        prompt_or_recipe,
        execution_steps,
        cost_fallback_ladder,
        alpha_overlay: build_alpha_overlay_direction(shot),
        sfx_cue: shot.sfx_cue.clone(),
        design_brain_justification: shot.design_brain_justification.clone(),
    }
}

/// Compiles deterministic per-shot direction plans for every beat in `storyboard`.
pub fn compile_storyboard_directions(storyboard: &HybridStoryboard) -> Vec<ShotDirectionPlan> {
    storyboard.shots.iter().map(compile_shot_direction).collect()
}

fn ensure_regular_project_dir(project_dir: &Path) -> Result<PathBuf, CodeFilmError> {
    let meta = fs::symlink_metadata(project_dir)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(CodeFilmError::SandboxRejected(
            "project_dir must be a regular non-symlink directory".to_owned(),
        ));
    }
    Ok(fs::canonicalize(project_dir)?)
}

fn reject_symlink_if_exists(path: &Path) -> Result<(), CodeFilmError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(CodeFilmError::SandboxRejected(
            "symlink rejected inside project".to_owned(),
        )),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CodeFilmError::Io(err)),
    }
}

#[cfg(unix)]
struct OwnedDirFd(libc::c_int);

#[cfg(unix)]
impl Drop for OwnedDirFd {
    fn drop(&mut self) {
        if self.0 >= 0 {
            // SAFETY: `self.0` is an exclusively owned file descriptor opened by `open`/`openat`.
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

#[cfg(unix)]
fn map_open_errno(err: std::io::Error, context: &str) -> CodeFilmError {
    if matches!(err.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) {
        return CodeFilmError::SandboxRejected(format!("{context} rejected symlink or non-directory"));
    }
    CodeFilmError::Io(err)
}

#[cfg(unix)]
fn open_work_dir_fd_nofollow(
    canon_root: &Path,
    create_if_missing: bool,
) -> Result<File, CodeFilmError> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;

    let root_cstr = CString::new(canon_root.as_os_str().as_bytes()).map_err(|_| {
        CodeFilmError::SandboxRejected("project_dir contains NUL byte".to_owned())
    })?;
    // SAFETY: `root_cstr` is a valid NUL-terminated path passed to POSIX `open`.
    let root_fd = unsafe {
        libc::open(
            root_cstr.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if root_fd < 0 {
        return Err(map_open_errno(std::io::Error::last_os_error(), "project_dir"));
    }
    let root_dir = OwnedDirFd(root_fd);

    let work_cstr = CString::new("work").map_err(|_| {
        CodeFilmError::SandboxRejected("invalid work directory name".to_owned())
    })?;
    if create_if_missing {
        // SAFETY: `root_dir.0` is a valid directory fd and `work_cstr` is NUL-terminated.
        let mk_rc = unsafe { libc::mkdirat(root_dir.0, work_cstr.as_ptr(), 0o755) };
        if mk_rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(CodeFilmError::Io(err));
            }
        }
    }

    // SAFETY: `root_dir.0` is a valid directory fd and `work_cstr` is NUL-terminated.
    let work_fd = unsafe {
        libc::openat(
            root_dir.0,
            work_cstr.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if work_fd < 0 {
        return Err(map_open_errno(
            std::io::Error::last_os_error(),
            "project work/ directory",
        ));
    }
    // SAFETY: openat returned a new descriptor owned by this function.
    Ok(unsafe { File::from_raw_fd(work_fd) })
}

#[cfg(unix)]
fn read_work_json_bounded_nofollow(
    canon_root: &Path,
    file_name: &str,
    max_bytes: u64,
) -> Result<String, CodeFilmError> {
    use std::ffi::CString;

    let work_dir = open_work_dir_fd_nofollow(canon_root, false)?;
    let name_cstr = CString::new(file_name).map_err(|_| {
        CodeFilmError::SandboxRejected("work file name contains NUL byte".to_owned())
    })?;
    // SAFETY: `work_dir.as_raw_fd()` is a valid directory fd opened with O_NOFOLLOW; `O_NOFOLLOW | O_NONBLOCK`
    // prevents following leaf symlinks or blocking on FIFOs before fstat.
    let fd = unsafe {
        libc::openat(
            work_dir.as_raw_fd(),
            name_cstr.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return Err(map_open_errno(
            std::io::Error::last_os_error(),
            &format!("work/{file_name}"),
        ));
    }
    // SAFETY: `fd` is a newly opened exclusively owned descriptor.
    let file = unsafe { File::from_raw_fd(fd) };
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "work/{file_name} must be a regular file"
        )));
    }
    if meta.len() > max_bytes {
        return Err(CodeFilmError::SandboxRejected(format!(
            "work/{file_name} exceeds {max_bytes} byte cap"
        )));
    }

    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1)).read_to_end(&mut buf)?;
    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(CodeFilmError::SandboxRejected(format!(
            "work/{file_name} exceeds {max_bytes} byte cap"
        )));
    }
    String::from_utf8(buf).map_err(|err| {
        CodeFilmError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err))
    })
}

#[cfg(not(unix))]
fn read_work_json_bounded_nofollow(
    canon_root: &Path,
    file_name: &str,
    max_bytes: u64,
) -> Result<String, CodeFilmError> {
    let work_dir = canon_root.join("work");
    let work_meta = fs::symlink_metadata(&work_dir)?;
    if work_meta.file_type().is_symlink() || !work_meta.is_dir() {
        return Err(CodeFilmError::SandboxRejected(
            "project work/ directory must be a regular non-symlink directory".to_owned(),
        ));
    }
    let path = work_dir.join(file_name);
    let file_meta = fs::symlink_metadata(&path)?;
    if file_meta.file_type().is_symlink() || !file_meta.is_file() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "work/{file_name} must be a regular non-symlink file"
        )));
    }
    let file = File::open(&path)?;
    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1)).read_to_end(&mut buf)?;
    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(CodeFilmError::SandboxRejected(format!(
            "work/{file_name} exceeds {max_bytes} byte cap"
        )));
    }
    String::from_utf8(buf).map_err(|err| {
        CodeFilmError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err))
    })
}

#[cfg(unix)]
fn write_work_file_atomic_nofollow(
    canon_root: &Path,
    dest_name: &str,
    contents: &[u8],
) -> Result<PathBuf, CodeFilmError> {
    use std::ffi::CString;

    let work_dir = open_work_dir_fd_nofollow(canon_root, true)?;
    let dest_cstr = CString::new(dest_name).map_err(|_| {
        CodeFilmError::SandboxRejected("destination file name contains NUL byte".to_owned())
    })?;

    // Check existing destination via fstatat(AT_SYMLINK_NOFOLLOW) on the pinned work dirfd.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `work_dir.as_raw_fd()` is a valid directory fd, `dest_cstr` is NUL-terminated, `st` is valid.
    let stat_rc = unsafe {
        libc::fstatat(
            work_dir.as_raw_fd(),
            dest_cstr.as_ptr(),
            &raw mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if stat_rc == 0 {
        let mode = st.st_mode & libc::S_IFMT;
        if mode == libc::S_IFLNK || mode != libc::S_IFREG {
            return Err(CodeFilmError::SandboxRejected(format!(
                "work/{dest_name} must be a regular non-symlink file"
            )));
        }
    } else {
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::NotFound {
            return Err(CodeFilmError::Io(err));
        }
    }

    vh_core::fs::write_private_atomic_at(&work_dir, Path::new(dest_name), contents)
        .map_err(|err| map_open_errno(err, "temporary storyboard file"))?;

    Ok(canon_root.join("work").join(dest_name))
}

#[cfg(not(unix))]
fn write_work_file_atomic_nofollow(
    canon_root: &Path,
    dest_name: &str,
    contents: &[u8],
) -> Result<PathBuf, CodeFilmError> {
    let work_dir = canon_root.join("work");
    match fs::symlink_metadata(&work_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(CodeFilmError::SandboxRejected(
                    "project work/ path must be a regular non-symlink directory".to_owned(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(&work_dir)?;
        }
        Err(err) => return Err(CodeFilmError::Io(err)),
    }
    let dest = work_dir.join(dest_name);
    reject_symlink_if_exists(&dest)?;
    vh_core::fs::write_atomic(&dest, contents)?;
    Ok(dest)
}

/// Strictly opens and parses `work/storyboard.json` inside `project_dir` using pinned
/// `O_DIRECTORY | O_NOFOLLOW` directory traversal on Unix, refusing symlinks, non-regular
/// files, and oversized payloads (> 2 MiB).
pub fn load_storyboard(project_dir: &Path) -> Result<HybridStoryboard, CodeFilmError> {
    let canon_root = ensure_regular_project_dir(project_dir)?;
    let raw = read_work_json_bounded_nofollow(&canon_root, "storyboard.json", MAX_STORYBOARD_BYTES)?;
    let parsed: HybridStoryboard = serde_json::from_str(&raw)?;
    Ok(parsed)
}

/// Atomically writes `storyboard` to strictly confined `work/storyboard.json` inside `project_dir`,
/// pinning the `work/` dirfd with `O_NOFOLLOW` on Unix and cleaning up temporary files on error.
pub fn save_storyboard_atomic(
    project_dir: &Path,
    storyboard: &HybridStoryboard,
) -> Result<PathBuf, CodeFilmError> {
    let canon_root = ensure_regular_project_dir(project_dir)?;
    let serialized = serde_json::to_string_pretty(storyboard)?;
    write_work_file_atomic_nofollow(
        &canon_root,
        "storyboard.json",
        serialized.as_bytes(),
    )
}

fn load_existing_timeline_bounded(
    canon_root: &Path,
) -> Result<Option<TimelineHistory>, CodeFilmError> {
    TimelineHistory::load_if_exists(canon_root)
        .map_err(|e| CodeFilmError::RenderFailed(e.to_string()))
}

fn is_real_media_or_ui_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "mp4" | "mov" | "mkv" | "webm"
            )
        })
}

fn is_still_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp"
            )
        })
}

fn is_audio_file_cue(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.contains('/') {
        return true;
    }
    Path::new(trimmed)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "wav" | "mp3" | "flac" | "ogg" | "aac" | "m4a" | "opus"
            )
        })
}

/// Scans standard confined project folders (`inputs`, `assets`, `deliverables`, `work`)
/// in FIFO order (scanning `inputs/` first) without following symlinks to check if real
/// footage or product UI assets exist on disk.
pub fn project_has_real_media_or_ui(project_dir: &Path) -> bool {
    let Ok(canon_root) = ensure_regular_project_dir(project_dir) else {
        return false;
    };
    let mut visited = 0usize;
    let mut queue: VecDeque<(PathBuf, usize)> = ["inputs", "assets", "deliverables", "work"]
        .iter()
        .map(|sub| (canon_root.join(sub), 0usize))
        .collect();

    while let Some((dir, depth)) = queue.pop_front() {
        if visited >= MAX_MEDIA_SCAN_ENTRIES {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            visited += 1;
            if visited > MAX_MEDIA_SCAN_ENTRIES {
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_file() && is_real_media_or_ui_file(&p) {
                return true;
            }
            if ft.is_dir() && depth < MAX_MEDIA_SCAN_DEPTH {
                queue.push_back((p, depth + 1));
            }
        }
    }
    false
}

/// Confines an existing project-relative regular file strictly inside `project_dir`,
/// rejecting symlinks at any segment, `..` traversal, absolute paths, and URL schemes.
fn confine_existing_regular_file(
    project_dir: &Path,
    raw_rel: &str,
) -> Result<(PathBuf, String), CodeFilmError> {
    validate_storyboard_rel_path(raw_rel).map_err(|reason| {
        CodeFilmError::SandboxRejected(format!("invalid project-relative path: {reason}"))
    })?;
    let trimmed = raw_rel.trim();
    let canon_root = ensure_regular_project_dir(project_dir)?;
    let rel_path = Path::new(trimmed);
    let confined = confine_project_path(&canon_root, rel_path).map_err(|err| match err {
        CodeFilmError::UrlBlocked(_) => {
            CodeFilmError::UrlBlocked(format!("blocked URL in asset path '{trimmed}'"))
        }
        CodeFilmError::Io(io_err) => CodeFilmError::Io(io_err),
        _ => CodeFilmError::SandboxRejected(format!(
            "asset path '{trimmed}' failed project confinement"
        )),
    })?;

    // Check every lexical segment under project_dir explicitly for symlinks.
    let mut cur = canon_root.clone();
    let mut norm_parts: Vec<String> = Vec::new();
    for comp in rel_path.components() {
        if let Component::Normal(seg) = comp {
            cur.push(seg);
            let meta = fs::symlink_metadata(&cur).map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    CodeFilmError::RenderFailed(format!(
                        "declared project asset does not exist: {trimmed}"
                    ))
                } else {
                    CodeFilmError::Io(err)
                }
            })?;
            if meta.file_type().is_symlink() {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "symlink asset rejected: {trimmed}"
                )));
            }
            norm_parts.push(seg.to_string_lossy().into_owned());
        }
    }
    let meta = fs::symlink_metadata(&confined)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "asset must be a regular non-symlink file: {trimmed}"
        )));
    }
    let canon_file = fs::canonicalize(&confined)?;
    if !canon_file.starts_with(&canon_root) {
        return Err(CodeFilmError::SandboxRejected(format!(
            "asset escapes project root: {trimmed}"
        )));
    }
    Ok((canon_file, norm_parts.join("/")))
}

/// Pure read-only pre-validation of `rel_out` inside `canon_root` before any timeline
/// or directory mutation occurs: enforces path safety, rejects symlinks along every existing
/// prefix segment, and rejects existing directories, FIFOs, sockets, or device nodes at the leaf.
fn prevalidate_output_path_in_project(
    canon_root: &Path,
    rel_out: &Path,
) -> Result<PathBuf, CodeFilmError> {
    let raw = rel_out.to_string_lossy();
    validate_storyboard_rel_path(&raw).map_err(|reason| {
        CodeFilmError::SandboxRejected(format!("invalid output path: {reason}"))
    })?;
    let trimmed = raw.trim();
    let rel = Path::new(trimmed);

    let mut cur = canon_root.to_path_buf();
    let comps: Vec<Component<'_>> = rel.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        if let Component::Normal(seg) = comp {
            cur.push(seg);
            let is_leaf = idx + 1 == comps.len();
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(CodeFilmError::SandboxRejected(format!(
                            "symlink rejected in output path: {trimmed}"
                        )));
                    }
                    if is_leaf {
                        if !meta.file_type().is_file() {
                            return Err(CodeFilmError::SandboxRejected(format!(
                                "output target exists and is not a regular file: {trimmed}"
                            )));
                        }
                    } else if !meta.is_dir() {
                        return Err(CodeFilmError::SandboxRejected(format!(
                            "output path parent is not a directory: {trimmed}"
                        )));
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                Err(err) => return Err(CodeFilmError::Io(err)),
            }
        }
    }
    Ok(rel.to_path_buf())
}

fn create_and_confine_output_path(
    canon_root: &Path,
    rel_out: &Path,
) -> Result<ConfinedPath, CodeFilmError> {
    let rel = prevalidate_output_path_in_project(canon_root, rel_out)?;
    let trimmed = rel.to_string_lossy();

    let mut cur = canon_root.to_path_buf();
    let comps: Vec<Component<'_>> = rel.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        if let Component::Normal(seg) = comp {
            cur.push(seg);
            let is_leaf = idx + 1 == comps.len();
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(CodeFilmError::SandboxRejected(format!(
                            "symlink rejected in output path: {trimmed}"
                        )));
                    }
                    if is_leaf {
                        if !meta.file_type().is_file() {
                            return Err(CodeFilmError::SandboxRejected(format!(
                                "output target exists and is not a regular file: {trimmed}"
                            )));
                        }
                    } else if !meta.is_dir() {
                        return Err(CodeFilmError::SandboxRejected(format!(
                            "output path parent is not a directory: {trimmed}"
                        )));
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    if !is_leaf {
                        fs::create_dir(&cur)?;
                    }
                }
                Err(err) => return Err(CodeFilmError::Io(err)),
            }
        }
    }

    Ok(ConfinedPath::new(canon_root, &rel)?)
}

/// Validates `storyboard` against Design Brain anti-slop rules AND verifies on-disk
/// confinement and existence of declared real assets inside `project_dir`.
pub fn validate_storyboard_in_project(
    project_dir: &Path,
    storyboard: &HybridStoryboard,
) -> StoryboardValidationReport {
    let has_real_media = project_has_real_media_or_ui(project_dir);
    let mut report = validate_storyboard_anti_slop(storyboard, has_real_media);

    if ensure_regular_project_dir(project_dir).is_err() {
        report.errors.push(StoryboardValidationIssue {
            code: "invalid_project_dir".to_owned(),
            severity: ValidationSeverity::Error,
            shot_id: None,
            message: "project directory does not exist or is a symlink".to_owned(),
        });
        report.ok = false;
        return report;
    }

    for (idx, shot) in storyboard.shots.iter().enumerate() {
        let fallback_id = format!("shot-index-{idx}");
        let shot_id = if shot.shot_id.trim().is_empty() {
            fallback_id.as_str()
        } else {
            shot.shot_id.trim()
        };

        if let Some(name) = shot
            .transition_in
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && TransitionKind::parse(name).is_none()
        {
            report.errors.push(StoryboardValidationIssue {
                code: "unknown_transition".to_owned(),
                severity: ValidationSeverity::Error,
                shot_id: Some(shot_id.to_owned()),
                message: format!(
                    "transition_in '{name}' is not a timeline transition (cut, fade, dissolve, wipe-left, wipe-right, slide-left, smooth-left, circle-open, fade-white, radial, diag-tl, zoom-in)"
                ),
            });
        }

        if let Some(carrier_rel) = shot
            .carrier_source_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && validate_storyboard_rel_path(carrier_rel).is_ok()
        {
            match confine_existing_regular_file(project_dir, carrier_rel) {
                Ok(_) => {}
                Err(CodeFilmError::RenderFailed(_)) => {
                    let code = if shot.carrier.requires_source_path() {
                        "missing_carrier_file_on_disk"
                    } else {
                        "missing_declared_asset_on_disk"
                    };
                    report.errors.push(StoryboardValidationIssue {
                        code: code.to_owned(),
                        severity: ValidationSeverity::Error,
                        shot_id: Some(shot_id.to_owned()),
                        message: format!(
                            "declared carrier_source_path '{carrier_rel}' does not exist in project"
                        ),
                    });
                    if shot.carrier.is_real_subject_carrier() {
                        report.verified_real_carriers =
                            report.verified_real_carriers.saturating_sub(1);
                    }
                }
                Err(err) => {
                    report.errors.push(StoryboardValidationIssue {
                        code: "path_confined_violation".to_owned(),
                        severity: ValidationSeverity::Error,
                        shot_id: Some(shot_id.to_owned()),
                        message: format!("carrier_source_path failed confinement: {err}"),
                    });
                    if shot.carrier.is_real_subject_carrier() {
                        report.verified_real_carriers =
                            report.verified_real_carriers.saturating_sub(1);
                    }
                }
            }
        }

        for (field, maybe_path) in [
            ("rendered_clip_path", shot.rendered_clip_path.as_deref()),
            ("alpha_overlay_path", shot.alpha_overlay_path.as_deref()),
        ] {
            if let Some(rel) = maybe_path.map(str::trim).filter(|s| !s.is_empty())
                && validate_storyboard_rel_path(rel).is_ok()
            {
                match confine_existing_regular_file(project_dir, rel) {
                    Ok(_) => {}
                    Err(CodeFilmError::RenderFailed(_)) => {
                        report.errors.push(StoryboardValidationIssue {
                            code: "missing_declared_asset_on_disk".to_owned(),
                            severity: ValidationSeverity::Error,
                            shot_id: Some(shot_id.to_owned()),
                            message: format!("declared {field} '{rel}' does not exist in project"),
                        });
                    }
                    Err(err) => {
                        report.errors.push(StoryboardValidationIssue {
                            code: "path_confined_violation".to_owned(),
                            severity: ValidationSeverity::Error,
                            shot_id: Some(shot_id.to_owned()),
                            message: format!("{field} failed confinement: {err}"),
                        });
                    }
                }
            }
        }

        if let Some(cue) = shot
            .sfx_cue
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && is_audio_file_cue(cue)
            && validate_storyboard_rel_path(cue).is_ok()
        {
            match confine_existing_regular_file(project_dir, cue) {
                Ok(_) => {}
                Err(CodeFilmError::RenderFailed(_)) => {
                    report.errors.push(StoryboardValidationIssue {
                        code: "missing_declared_asset_on_disk".to_owned(),
                        severity: ValidationSeverity::Error,
                        shot_id: Some(shot_id.to_owned()),
                        message: format!("declared sfx_cue file '{cue}' does not exist in project"),
                    });
                }
                Err(err) => {
                    report.errors.push(StoryboardValidationIssue {
                        code: "path_confined_violation".to_owned(),
                        severity: ValidationSeverity::Error,
                        shot_id: Some(shot_id.to_owned()),
                        message: format!("sfx_cue failed confinement: {err}"),
                    });
                }
            }
        }
    }

    report.ok = report.errors.is_empty();
    report
}

fn probe_duration_ms(path: &Path, cancelled: &dyn Fn() -> bool) -> Option<u64> {
    let raw = probe_json_cancelable(path, cancelled).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let sec = val
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(serde_json::Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| {
            val.get("streams")
                .and_then(serde_json::Value::as_array)
                .and_then(|arr| {
                    arr.iter().find_map(|st| {
                        st.get("duration")
                            .and_then(serde_json::Value::as_str)
                            .and_then(|s| s.parse::<f64>().ok())
                    })
                })
        })?;
    if !sec.is_finite() || sec <= 0.05 {
        return None;
    }
    Some((sec * 1000.0).round() as u64)
}

/// Maps the shot's camera optics to a timeline camera move. A shot with a `rendered_clip_path`
/// is already an animated render, so it gets no extra move; only stills and raw footage do.
fn map_optics_to_transform(optics: CameraOpticsSpec, is_rendered_clip: bool) -> ClipTransform {
    if is_rendered_clip {
        return ClipTransform::default();
    }
    match optics.camera_motion {
        CameraMotionPreset::LockedTripod => ClipTransform::default(),
        CameraMotionPreset::SlowDollyIn => ClipTransform {
            scale: 1.0,
            ken_burns_end_scale: Some(1.10),
            motion_preset: MotionPreset::SlowPushIn,
            ..ClipTransform::default()
        },
        CameraMotionPreset::PullOutReveal => ClipTransform {
            scale: 1.12,
            ken_burns_end_scale: Some(1.0),
            motion_preset: MotionPreset::SlowPullOut,
            ..ClipTransform::default()
        },
        CameraMotionPreset::CrashZoom => ClipTransform {
            scale: 1.0,
            ken_burns_end_scale: Some(1.22),
            motion_preset: MotionPreset::ProofPunchIn,
            ..ClipTransform::default()
        },
        CameraMotionPreset::CraneUp => ClipTransform {
            scale: 1.02,
            ken_burns_end_scale: Some(1.12),
            motion_preset: MotionPreset::StakesPush,
            ..ClipTransform::default()
        },
        CameraMotionPreset::WhipPanLeft => ClipTransform {
            scale: 1.12,
            ken_burns_end_scale: None,
            motion_preset: MotionPreset::DetailGlideLeft,
            ..ClipTransform::default()
        },
        CameraMotionPreset::WhipPanRight | CameraMotionPreset::OrbitalArc => ClipTransform {
            scale: 1.12,
            ken_burns_end_scale: None,
            motion_preset: MotionPreset::DetailGlideRight,
            ..ClipTransform::default()
        },
        CameraMotionPreset::HandheldMicro => ClipTransform {
            scale: 1.02,
            ken_burns_end_scale: Some(1.06),
            motion_preset: MotionPreset::SlowPushIn,
            ..ClipTransform::default()
        },
        CameraMotionPreset::FpvSweep => ClipTransform {
            scale: 1.04,
            ken_burns_end_scale: Some(1.18),
            motion_preset: MotionPreset::StakesPush,
            ..ClipTransform::default()
        },
        CameraMotionPreset::Snorricam => ClipTransform {
            scale: 1.06,
            ken_burns_end_scale: None,
            motion_preset: MotionPreset::ComprehensionHold,
            ..ClipTransform::default()
        },
    }
}

fn map_optics_to_color(optics: CameraOpticsSpec) -> ClipColorGrade {
    let mut grade = ClipColorGrade::default();
    match optics.lighting_world {
        LightingWorld::HighContrastEditorial => {
            grade.contrast = 1.06;
        }
        LightingWorld::GoldenHour => {
            grade.temperature = 0.06;
            grade.saturation = 1.05;
        }
        LightingWorld::TungstenStudio => {
            grade.temperature = 0.03;
        }
        LightingWorld::NaturalWindow
        | LightingWorld::OvercastSoft
        | LightingWorld::DarkGraphiteScreen => {}
    }
    match optics.mixed_media_pass {
        MixedMediaPass::FilmGrainHalation => {
            grade.contrast = (grade.contrast * 1.04).min(1.25);
            grade.saturation = 0.96;
            grade.temperature = (grade.temperature + 0.03).min(0.20);
        }
        MixedMediaPass::RisographInk => {
            grade.contrast = (grade.contrast * 1.10).min(1.30);
            grade.saturation = 1.10;
        }
        MixedMediaPass::EditorialPaperCut => {
            grade.contrast = (grade.contrast * 1.03).min(1.25);
            grade.saturation = 0.95;
            grade.temperature = (grade.temperature + 0.02).min(0.20);
        }
        MixedMediaPass::None
        | MixedMediaPass::KineticTypeOverlay
        | MixedMediaPass::SplitScreenComparison => {}
    }
    grade
}

/// Default length of a transition a shot asks for by name without `transition_ms`.
const DEFAULT_NAMED_TRANSITION_MS: u64 = 400;

fn has_rendered_clip(shot: &StoryboardShot) -> bool {
    shot.rendered_clip_path
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty())
}

/// How shot `idx` joins the previous one, as it lands on the timeline: `(kind, ms)` with `ms`
/// already clamped as the timeline stores it (0 for a cut).
///
/// An explicit `transition_in` on the shot wins. A rendered clip otherwise joins with a hard
/// cut, because its look and its motion are already in the render. Only stills and raw footage
/// still take a transition from their camera setting.
pub fn shot_transition(idx: usize, shot: &StoryboardShot) -> (TransitionKind, u64) {
    if idx == 0 {
        return (TransitionKind::Cut, 0);
    }
    let (kind, ms) = if let Some(name) = shot
        .transition_in
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        (
            TransitionKind::parse(name).unwrap_or(TransitionKind::Cut),
            shot.transition_ms.unwrap_or(DEFAULT_NAMED_TRANSITION_MS),
        )
    } else if has_rendered_clip(shot) {
        (TransitionKind::Cut, 0)
    } else {
        map_optics_to_transition(idx, shot.optics)
    };
    if kind == TransitionKind::Cut || ms == 0 {
        (TransitionKind::Cut, 0)
    } else {
        (kind, ms.clamp(50, 4_000))
    }
}

/// Start time of every beat given `(duration_ms, transition_in, transition_ms)` per beat, with
/// the same overlap rule as `ProjectTimeline::clip_start_ms`.
pub fn beat_start_times(beats: &[(u64, TransitionKind, u64)]) -> Vec<u64> {
    let mut starts = Vec::with_capacity(beats.len());
    let mut cursor = 0u64;
    for (idx, &(dur, kind, ms)) in beats.iter().enumerate() {
        let overlap = if idx == 0 || kind == TransitionKind::Cut || ms == 0 {
            0
        } else {
            ms.min(beats[idx - 1].0 / 2).min(dur / 2)
        };
        let start = cursor.saturating_sub(overlap);
        starts.push(start);
        cursor = start.saturating_add(dur);
    }
    starts
}

/// One beat's place in the cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BeatTiming {
    pub shot_id: String,
    pub start_ms: u64,
    pub duration_ms: u64,
}

/// Beat start times from planned durations, as assembly will place them when every clip
/// matches its planned length. Used to brief sound before the clips exist.
pub fn planned_beat_timing(storyboard: &HybridStoryboard) -> Vec<BeatTiming> {
    let beats: Vec<(u64, TransitionKind, u64)> = storyboard
        .shots
        .iter()
        .enumerate()
        .map(|(idx, shot)| {
            let (kind, ms) = shot_transition(idx, shot);
            (shot.duration_ms.max(100), kind, ms)
        })
        .collect();
    beat_start_times(&beats)
        .into_iter()
        .zip(storyboard.shots.iter())
        .map(|(start_ms, shot)| BeatTiming {
            shot_id: shot.shot_id.clone(),
            start_ms,
            duration_ms: shot.duration_ms.max(100),
        })
        .collect()
}

fn map_optics_to_transition(idx: usize, optics: CameraOpticsSpec) -> (TransitionKind, u64) {
    if idx == 0 {
        return (TransitionKind::Cut, 0);
    }
    match optics.camera_motion {
        CameraMotionPreset::WhipPanLeft => (TransitionKind::WipeLeft, 220),
        CameraMotionPreset::WhipPanRight => (TransitionKind::WipeRight, 220),
        _ => match optics.mixed_media_pass {
            MixedMediaPass::EditorialPaperCut => (TransitionKind::SlideLeft, 240),
            MixedMediaPass::FilmGrainHalation => (TransitionKind::Dissolve, 260),
            _ => (TransitionKind::Cut, 0),
        },
    }
}

struct PreparedShotAssembly {
    shot_id: String,
    label: String,
    v1_rel: PathBuf,
    duration_ms: u64,
    transform: ClipTransform,
    color: ClipColorGrade,
    transition_in: TransitionKind,
    transition_ms: u64,
    overlay: Option<(OverlayKind, String)>,
    sfx_audio: Option<(PathBuf, u64)>,
    caption_text: Option<String>,
}

/// Prepare an undoable assembly without writing the timeline or rendering.
pub fn prepare_storyboard_timeline(
    project_dir: &Path,
    storyboard: &HybridStoryboard,
    opts: &StoryboardAssemblyOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<TimelineHistory, CodeFilmError> {
    let canon_root = ensure_regular_project_dir(project_dir)?;
    let report = validate_storyboard_in_project(&canon_root, storyboard);
    if !report.ok {
        let reasons: Vec<String> = report
            .errors
            .iter()
            .map(|e| {
                if let Some(ref sid) = e.shot_id {
                    format!("[{sid}] {}: {}", e.code, e.message)
                } else {
                    format!("{}: {}", e.code, e.message)
                }
            })
            .collect();
        return Err(CodeFilmError::SandboxRejected(format!(
            "anti-slop validation rejected storyboard: {}",
            reasons.join("; ")
        )));
    }

    // Read-only pre-validation of render_out_rel BEFORE any disk read/write on work/timeline.json.
    if let Some(ref render_rel) = opts.render_out_rel {
        prevalidate_output_path_in_project(&canon_root, render_rel)?;
    }

    // Refuse symlinked work/ or work/timeline.json before loading or persisting timeline history.
    let work_dir = canon_root.join("work");
    reject_symlink_if_exists(&work_dir)?;
    reject_symlink_if_exists(&work_dir.join("timeline.json"))?;

    let mut prepared: Vec<PreparedShotAssembly> = Vec::with_capacity(storyboard.shots.len());
    for (idx, shot) in storyboard.shots.iter().enumerate() {
        if cancelled() {
            return Err(CodeFilmError::RenderFailed("cancelled".to_owned()));
        }
        let v1_source_raw = shot
            .rendered_clip_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                shot.carrier_source_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| {
                CodeFilmError::RenderFailed(format!(
                    "shot '{}' has neither rendered_clip_path nor carrier_source_path ready for assembly",
                    shot.shot_id
                ))
            })?;

        let (v1_abs, v1_norm_rel) = confine_existing_regular_file(&canon_root, v1_source_raw)?;
        let duration_ms = if is_still_image_ext(&v1_abs) {
            shot.duration_ms.max(100)
        } else if let Some(probed_ms) = probe_duration_ms(&v1_abs, cancelled) {
            probed_ms.min(shot.duration_ms.max(100)).max(100)
        } else {
            shot.duration_ms.max(100)
        };

        let overlay = if let Some(ov_raw) = shot
            .alpha_overlay_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (ov_abs, ov_norm_rel) = confine_existing_regular_file(&canon_root, ov_raw)?;
            let kind = if is_still_image_ext(&ov_abs) {
                OverlayKind::Image
            } else {
                OverlayKind::VideoPip
            };
            Some((kind, ov_norm_rel))
        } else {
            None
        };

        let sfx_audio = if let Some(cue) = shot
            .sfx_cue
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && is_audio_file_cue(cue)
        {
            let (sfx_abs, sfx_norm_rel) = confine_existing_regular_file(&canon_root, cue)?;
            let sfx_dur = probe_duration_ms(&sfx_abs, cancelled)
                .map_or(duration_ms, |probed| probed.min(duration_ms).max(100));
            Some((PathBuf::from(sfx_norm_rel), sfx_dur))
        } else {
            None
        };

        let rendered = has_rendered_clip(shot);
        let (transition_in, transition_ms) = shot_transition(idx, shot);
        prepared.push(PreparedShotAssembly {
            shot_id: shot.shot_id.clone(),
            label: format!("{} [{}]", shot.title, shot.engine.as_str()),
            v1_rel: PathBuf::from(v1_norm_rel),
            duration_ms,
            transform: map_optics_to_transform(shot.optics, rendered),
            color: if rendered {
                ClipColorGrade::default()
            } else {
                map_optics_to_color(shot.optics)
            },
            transition_in,
            transition_ms,
            overlay,
            sfx_audio,
            caption_text: shot
                .caption_text
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
        });
    }

    let mut history = match load_existing_timeline_bounded(&canon_root)? {
        Some(existing) => existing,
        None => TimelineHistory::new(ProjectTimeline {
            title: storyboard.title.clone(),
            ..ProjectTimeline::default()
        }),
    };

    if history.current.timeline.is_track_locked("V1") {
        return Err(CodeFilmError::SandboxRejected(
            "timeline track V1 is locked".to_owned(),
        ));
    }

    let actor = if opts.actor.trim().is_empty() {
        "HybridDirector"
    } else {
        opts.actor.trim()
    };

    // Precompute beat start timestamps accounting for transition overlaps.
    let start_times = beat_start_times(
        &prepared
            .iter()
            .map(|p| (p.duration_ms, p.transition_in, p.transition_ms))
            .collect::<Vec<_>>(),
    );

    // Single atomic TimelineHistory::apply_ops call (1 exact Undo step preserving prior revision!).
    let mut timeline_ops: Vec<TimelineOp> = Vec::new();
    timeline_ops.push(TimelineOp::SetCanvasSpec {
        width: storyboard.width,
        height: storyboard.height,
        fps: storyboard.fps,
    });

    for existing_clip in &history.current.timeline.video_clips {
        timeline_ops.push(TimelineOp::DeleteClip {
            clip_id: existing_clip.clip_id.clone(),
            ripple: false,
        });
    }
    for existing_ov in &history.current.timeline.overlays {
        timeline_ops.push(TimelineOp::RemoveOverlay {
            overlay_id: existing_ov.overlay_id.clone(),
        });
    }

    let mut new_audio_ids: BTreeSet<String> = BTreeSet::new();
    let mut new_caption_ids: BTreeSet<String> = BTreeSet::new();
    let mut new_marker_ids: BTreeSet<String> = BTreeSet::new();

    for (idx, item) in prepared.iter().enumerate() {
        let beat_start = start_times[idx];
        timeline_ops.push(TimelineOp::AddClip {
            asset_path: item.v1_rel.clone(),
            label: item.label.clone(),
            duration_ms: item.duration_ms,
            insert_at: None,
        });
        let marker_id = format!("beat-{}", item.shot_id);
        new_marker_ids.insert(marker_id.clone());
        timeline_ops.push(TimelineOp::SetMarker {
            marker: TimelineMarker {
                marker_id,
                timeline_ms: beat_start,
                label: item.label.clone(),
            },
        });
        if let Some((ov_kind, ref ov_rel)) = item.overlay {
            timeline_ops.push(TimelineOp::AddOverlay {
                overlay: OverlayClip {
                    overlay_id: format!("ov-{}", item.shot_id),
                    kind: ov_kind,
                    source_or_text: ov_rel.clone(),
                    start_ms: beat_start,
                    duration_ms: item.duration_ms,
                    x_norm: 0.0,
                    y_norm: 0.0,
                    scale: 1.0,
                    opacity: 1.0,
                },
            });
        }
        if let Some((ref sfx_rel, sfx_dur)) = item.sfx_audio {
            let track_id = format!("sfx-{}", item.shot_id);
            new_audio_ids.insert(track_id.clone());
            timeline_ops.push(TimelineOp::AddAudioBed {
                track: AudioTrackClip {
                    track_id,
                    asset_path: sfx_rel.clone(),
                    label: format!("SFX {}", item.shot_id),
                    start_ms: beat_start,
                    duration_ms: sfx_dur,
                    gain_db: -6.0,
                    duck_under_voice: false,
                    muted: false,
                },
            });
        }
        if let Some(ref cap_text) = item.caption_text {
            let cue_id = format!("cap-{}", item.shot_id);
            new_caption_ids.insert(cue_id.clone());
            timeline_ops.push(TimelineOp::UpdateCaption {
                cue_id,
                start_ms: beat_start,
                end_ms: beat_start.saturating_add(item.duration_ms),
                text: cap_text.clone(),
            });
        }
    }

    history
        .apply_ops(
            actor,
            &format!("Assemble Hybrid Storyboard ({} beats)", prepared.len()),
            &timeline_ops,
        )
        .map_err(|err| CodeFilmError::RenderFailed(format!("timeline assembly failed: {err}")))?;

    if history.current.timeline.video_clips.len() != prepared.len() {
        return Err(CodeFilmError::RenderFailed(format!(
            "assembled V1 clip count mismatch: expected {}, got {}",
            prepared.len(),
            history.current.timeline.video_clips.len()
        )));
    }

    // Finalize current revision in memory (undo_stack already holds the untouched prior snapshot):
    // update title, apply optics transforms/color/transitions onto newly created V1 clips, and
    // prune stale audio_tracks, captions, and markers from prior assemblies.
    history.current.timeline.title.clone_from(&storyboard.title);
    for (clip, item) in history
        .current
        .timeline
        .video_clips
        .iter_mut()
        .zip(prepared.iter())
    {
        clip.transform = item.transform.clone();
        clip.color = item.color.clone();
        clip.transition_in = item.transition_in;
        clip.transition_ms = item.transition_ms;
    }
    history
        .current
        .timeline
        .audio_tracks
        .retain(|a| new_audio_ids.contains(&a.track_id));
    history
        .current
        .timeline
        .captions
        .retain(|c| new_caption_ids.contains(&c.cue_id));
    history
        .current
        .timeline
        .markers
        .retain(|m| new_marker_ids.contains(&m.marker_id));

    Ok(history)
}

/// Persist the prepared history with the same path checks as direct assembly.
pub fn save_prepared_timeline(
    project_dir: &Path,
    history: &mut TimelineHistory,
) -> Result<PathBuf, CodeFilmError> {
    let canon_root = ensure_regular_project_dir(project_dir)?;
    history
        .save_atomic(&canon_root)
        .map_err(|e| CodeFilmError::RenderFailed(e.to_string()))
}

/// Validates `storyboard` against `project_dir`, assembles V1 clips, V2 transparent alpha
/// overlays, SOUNDS cues, and T1 captions onto `work/timeline.json` via `TimelineHistory::apply_ops`
/// (preserving 50-step Undo), and optionally renders a verified `yuv420p` + `-14 LUFS` + `+faststart`
/// master MP4 via `vh-edl::compile_timeline_and_render_in_project`.
pub fn assemble_storyboard_to_timeline(
    project_dir: &Path,
    storyboard: &HybridStoryboard,
    opts: &StoryboardAssemblyOptions,
) -> Result<StoryboardAssemblyResult, CodeFilmError> {
    let canon_root = ensure_regular_project_dir(project_dir)?;
    let mut history = prepare_storyboard_timeline(&canon_root, storyboard, opts, &|| false)?;
    let final_rev = history.current.revision;
    let timeline_path = save_prepared_timeline(&canon_root, &mut history)?;

    let mut rendered_output_path = None;
    let mut rendered_sha256 = None;
    let mut rendered_probe_json = None;

    if let Some(ref render_rel) = opts.render_out_rel {
        let confined_dest = create_and_confine_output_path(&canon_root, render_rel)?;
        let export_opts = ExportOptions {
            preset: opts.preset,
            use_nvenc: opts.use_nvenc,
            burn_captions_ass: None,
        };
        let (sha, probe) = compile_timeline_and_render_in_project(
            &history.current.timeline,
            &canon_root,
            &confined_dest,
            &export_opts,
            |_| {},
        )
        .map_err(|err| CodeFilmError::RenderFailed(format!("vh-edl render failed: {err}")))?;

        rendered_output_path = Some(confined_dest.as_path().to_path_buf());
        rendered_sha256 = Some(sha);
        rendered_probe_json = Some(probe);
    }

    Ok(StoryboardAssemblyResult {
        timeline_path,
        timeline_revision: final_rev,
        v1_clip_count: history.current.timeline.video_clips.len(),
        v2_overlay_count: history.current.timeline.overlays.len(),
        sounds_clip_count: history.current.timeline.audio_tracks.len(),
        caption_count: history.current.timeline.captions.len(),
        total_duration_ms: history.current.timeline.total_duration_ms(),
        rendered_output_path,
        rendered_sha256,
        rendered_probe_json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn compiles_shot_directions_across_all_engines_and_camera_motions() {
        let sb = HybridStoryboard::starter_hybrid_template("Clipnic Launch");
        let plans = compile_storyboard_directions(&sb);
        assert_eq!(plans.len(), 4);

        // Beat 1: Cinema plate ($0 ladder + physical optics)
        assert!(plans[0].prompt_or_recipe.contains("35mm"));
        assert!(plans[0].prompt_or_recipe.contains("50mm"));
        assert!(plans[0].prompt_or_recipe.contains("f/1.4"));
        assert_eq!(plans[0].cost_fallback_ladder.len(), 5);
        if let Some(date) = vh_core::paid_video::VEO_SHUT_DOWN {
            let plan = serde_json::to_string(&(&sb, &plans)).expect("plan as text");
            assert!(plan.contains(date) && plan.contains("offline for Google Flow"));
            for offer in ["paid API", "spend gate", "spend approval", "approval-gated"] {
                assert!(!plan.contains(offer), "a plan sends work to the paid call: {offer}");
            }
        }

        // Beat 2: Remotion + 21st.dev with Huashu Motion V2 alpha overlay
        assert!(plans[1].prompt_or_recipe.contains("21st.dev"));
        assert!(plans[1].prompt_or_recipe.contains("spring"));
        let alpha = plans[1]
            .alpha_overlay
            .as_ref()
            .expect("beat 2 alpha overlay direction");
        assert_eq!(alpha.overlay_engine, VideoEngineKind::HuashuMotion);
        assert!(alpha.export_args.iter().any(|a| a == "--alpha"));

        // Beat 3: Huashu Art Motion Risograph Ink cutaway
        assert!(plans[2].prompt_or_recipe.contains("01_ink_wash"));
        assert!(plans[2].prompt_or_recipe.contains("04_ukiyo_woodblock"));

        // Beat 4: Huashu Motion GSAP recipe
        assert!(plans[3].prompt_or_recipe.contains("GSAP 3.14"));
        assert!(plans[3].prompt_or_recipe.contains("power4.out"));

        // Verify all 11 camera motion presets compile deterministically for HuashuMotion & Remotion21st.
        for motion in CameraMotionPreset::ALL {
            let mut shot = sb.shots[3].clone();
            shot.optics.camera_motion = motion;
            let plan = compile_shot_direction(&shot);
            assert_ne!(plan.prompt_or_recipe, "");
            assert_ne!(plan.optics_summary, "");
        }

        // Verify HuashuDesign, FFrames, and TalkingHead branches.
        for engine in [
            VideoEngineKind::HuashuDesign,
            VideoEngineKind::FFrames,
            VideoEngineKind::TalkingHead,
        ] {
            let mut shot = sb.shots[0].clone();
            shot.engine = engine;
            let plan = compile_shot_direction(&shot);
            assert_eq!(plan.engine, engine);
            assert_ne!(plan.execution_steps.len(), 0);
        }
    }

    #[test]
    fn storyboard_persistence_and_confinement_block_symlinks_and_escapes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let project_dir = tmp.path().join("demo-proj");
        fs::create_dir_all(&project_dir).expect("create project_dir");

        let sb = HybridStoryboard::starter_hybrid_template("Confined Test");
        let saved = save_storyboard_atomic(&project_dir, &sb).expect("save storyboard");
        assert!(saved.is_file());
        let loaded = load_storyboard(&project_dir).expect("load storyboard");
        assert_eq!(loaded, sb);

        // Symlinked work/storyboard.json must be refused on load and save.
        #[cfg(unix)]
        {
            let outside = tmp.path().join("outside.json");
            fs::write(&outside, "{}").expect("write outside");
            let sym_proj = tmp.path().join("sym-proj");
            fs::create_dir_all(sym_proj.join("work")).expect("create work");
            std::os::unix::fs::symlink(&outside, sym_proj.join("work/storyboard.json"))
                .expect("symlink");
            assert!(matches!(
                load_storyboard(&sym_proj),
                Err(CodeFilmError::SandboxRejected(_))
            ));
            assert!(matches!(
                save_storyboard_atomic(&sym_proj, &sb),
                Err(CodeFilmError::SandboxRejected(_))
            ));
        }

        // Anti-slop violation must block assembly before touching timeline.json.
        let mut bad_sb = sb;
        bad_sb.shots[0].title = "Fake Sine Wave Banner".to_owned();
        let err = assemble_storyboard_to_timeline(
            &project_dir,
            &bad_sb,
            &StoryboardAssemblyOptions::default(),
        )
        .expect_err("slop storyboard must fail assembly");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
        assert!(!project_dir.join("work/timeline.json").exists());
    }

    #[test]
    fn live_ffmpeg_assembles_and_renders_two_shot_multi_engine_storyboard_with_alpha_and_captions() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let project_dir = tmp.path().join("hybrid-live");
        fs::create_dir_all(project_dir.join("inputs")).expect("inputs");
        fs::create_dir_all(project_dir.join("work")).expect("work");

        // 1. Real product capture PNG (Beat 1 V1 still image).
        let ui_png = project_dir.join("inputs/real-ui.png");
        let st1 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x18181B:s=640x360:d=1",
                "-frames:v",
                "1",
            ])
            .arg(&ui_png)
            .status()
            .expect("ffmpeg ui png");
        assert!(st1.success(), "failed to synthesize real-ui.png");

        // 2. Transparent RGBA alpha overlay PNG (Beat 1 V2 overlay).
        let alpha_png = project_dir.join("work/huashu-alpha.png");
        let st2 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x4C8DFF@0.65:s=240x80:d=1,format=rgba",
                "-frames:v",
                "1",
            ])
            .arg(&alpha_png)
            .status()
            .expect("ffmpeg alpha png");
        assert!(st2.success(), "failed to synthesize huashu-alpha.png");

        // 3. Rendered mixed-media MP4 clip with audio (Beat 2 V1 clip).
        let beat2_mp4 = project_dir.join("work/beat2-art.mp4");
        let st3 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=1.2:size=640x360:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=1.2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-preset",
                "veryfast",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
            ])
            .arg(&beat2_mp4)
            .status()
            .expect("ffmpeg beat2 mp4");
        assert!(st3.success(), "failed to synthesize beat2-art.mp4");

        // Build a clean 2-shot multi-engine storyboard.
        let sb = HybridStoryboard {
            schema_version: 1,
            title: "Live Hybrid Director Verification".to_owned(),
            fps: 30,
            width: 1920,
            height: 1080,
            default_cinema_cost_mode: "zero-dollar-first".to_owned(),
            reference_study_notes: vec![
                "Verified against real UI capture + risograph cutaway reference study.".to_owned(),
            ],
            shots: vec![
                StoryboardShot {
                    shot_id: "shot-01".to_owned(),
                    title: "Real App Capture with Huashu Alpha".to_owned(),
                    duration_ms: 1_200,
                    engine: VideoEngineKind::Remotion21st,
                    carrier: VisualCarrierKind::RealProductCapture,
                    carrier_source_path: Some("inputs/real-ui.png".to_owned()),
                    optics: CameraOpticsSpec {
                        camera_body: CameraBody::ModernClean,
                        lens_mm: LensMm::Mm35,
                        aperture: Aperture::F2_8Balanced,
                        camera_motion: CameraMotionPreset::SlowDollyIn,
                        lighting_world: LightingWorld::DarkGraphiteScreen,
                        mixed_media_pass: MixedMediaPass::KineticTypeOverlay,
                    },
                    alpha_overlay_engine: Some(VideoEngineKind::HuashuMotion),
                    alpha_overlay_path: Some("work/huashu-alpha.png".to_owned()),
                    rendered_clip_path: None,
                    sfx_cue: Some("click".to_owned()),
                    caption_text: Some("Beat 1 shows real product UI.".to_owned()),
                    direction: None,
                    transition_in: None,
                    transition_ms: None,
                    design_brain_justification:
                        "Grounds opening frame in an actual product UI PNG with a transparent Huashu Motion V2 overlay.".to_owned(),
                },
                StoryboardShot {
                    shot_id: "shot-02".to_owned(),
                    title: "Risograph Mixed-Media Cutaway".to_owned(),
                    duration_ms: 1_200,
                    engine: VideoEngineKind::HuashuArtMotion,
                    carrier: VisualCarrierKind::MixedMediaCutaway,
                    carrier_source_path: None,
                    optics: CameraOpticsSpec {
                        camera_body: CameraBody::Super16mm,
                        lens_mm: LensMm::Mm24,
                        aperture: Aperture::F2_8Balanced,
                        camera_motion: CameraMotionPreset::WhipPanRight,
                        lighting_world: LightingWorld::OvercastSoft,
                        mixed_media_pass: MixedMediaPass::RisographInk,
                    },
                    alpha_overlay_engine: None,
                    alpha_overlay_path: None,
                    rendered_clip_path: Some("work/beat2-art.mp4".to_owned()),
                    sfx_cue: Some("whoosh".to_owned()),
                    caption_text: Some("Beat 2 punches in with mixed media.".to_owned()),
                    direction: None,
                    transition_in: None,
                    transition_ms: None,
                    design_brain_justification:
                        "Delivers a tactile Risograph Ink cutaway clip verified on disk.".to_owned(),
                },
            ],
        };

        save_storyboard_atomic(&project_dir, &sb).expect("save storyboard");
        let validation = validate_storyboard_in_project(&project_dir, &sb);
        assert!(
            validation.ok,
            "expected valid storyboard: errors={:?}",
            validation.errors
        );
        assert_eq!(validation.verified_real_carriers, 1);

        let result = assemble_storyboard_to_timeline(
            &project_dir,
            &sb,
            &StoryboardAssemblyOptions {
                render_out_rel: Some(PathBuf::from("deliverables/hybrid-master.mp4")),
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: false,
                actor: "HybridDirectorTest".to_owned(),
            },
        )
        .expect("assemble and render hybrid storyboard");

        assert!(result.timeline_path.is_file());
        assert_eq!(result.v1_clip_count, 2);
        assert_eq!(result.v2_overlay_count, 1);
        assert_eq!(result.caption_count, 2);

        let history = TimelineHistory::load_if_exists(&project_dir)
            .expect("load timeline")
            .expect("timeline exists");
        assert!(history.can_undo(), "must preserve undo history");
        assert_eq!(history.current.timeline.video_clips.len(), 2);
        assert_eq!(history.current.timeline.overlays.len(), 1);
        assert_eq!(history.current.timeline.overlays[0].kind, OverlayKind::Image);
        assert_eq!(history.current.timeline.captions.len(), 2);

        let rendered_path = result
            .rendered_output_path
            .as_ref()
            .expect("rendered mp4 path");
        assert!(rendered_path.is_file());
        assert!(result.rendered_sha256.is_some());
        let probe = result
            .rendered_probe_json
            .as_deref()
            .expect("probe json");
        assert!(
            probe.contains("\"yuv420p\""),
            "expected yuv420p output in ffprobe: {probe}"
        );
    }

    #[test]
    fn reassembly_prunes_stale_tracks_in_one_undo_step_and_rejects_bad_render_out_without_mutating_timeline() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let project_dir = tmp.path().join("reassemble-proj");
        fs::create_dir_all(project_dir.join("inputs")).expect("inputs");
        fs::create_dir_all(project_dir.join("deliverables")).expect("deliverables");

        let img1 = project_dir.join("inputs/ui1.png");
        let img2 = project_dir.join("inputs/ui2.png");
        fs::write(&img1, b"png-1").expect("write ui1");
        fs::write(&img2, b"png-2").expect("write ui2");
        fs::write(project_dir.join("inputs/hit.wav"), b"wav").expect("write wav");

        let sb_v1 = HybridStoryboard {
            schema_version: 1,
            title: "Cut V1".to_owned(),
            fps: 30,
            width: 1920,
            height: 1080,
            default_cinema_cost_mode: "zero-dollar-first".to_owned(),
            reference_study_notes: vec!["Gate 2 ref".to_owned()],
            shots: vec![
                StoryboardShot {
                    shot_id: "shot-01".to_owned(),
                    title: "UI Shot 1".to_owned(),
                    duration_ms: 1_500,
                    engine: VideoEngineKind::Remotion21st,
                    carrier: VisualCarrierKind::RealProductCapture,
                    carrier_source_path: Some("inputs/ui1.png".to_owned()),
                    optics: CameraOpticsSpec::default(),
                    alpha_overlay_engine: None,
                    alpha_overlay_path: None,
                    rendered_clip_path: None,
                    sfx_cue: Some("inputs/hit.wav".to_owned()),
                    caption_text: Some("V1 shot one".to_owned()),
                    direction: None,
                    transition_in: None,
                    transition_ms: None,
                    design_brain_justification: "Real UI screenshot 1.".to_owned(),
                },
                StoryboardShot {
                    shot_id: "shot-02".to_owned(),
                    title: "UI Shot 2".to_owned(),
                    duration_ms: 1_500,
                    engine: VideoEngineKind::HuashuMotion,
                    carrier: VisualCarrierKind::RealProductCapture,
                    carrier_source_path: Some("inputs/ui2.png".to_owned()),
                    optics: CameraOpticsSpec::default(),
                    alpha_overlay_engine: None,
                    alpha_overlay_path: None,
                    rendered_clip_path: None,
                    sfx_cue: None,
                    caption_text: Some("V1 shot two".to_owned()),
                    direction: None,
                    transition_in: None,
                    transition_ms: None,
                    design_brain_justification: "Real UI screenshot 2.".to_owned(),
                },
            ],
        };

        // H2 + M3: hostile render_out (traversal or existing directory) must fail BEFORE writing work/timeline.json!
        for bad_out in ["../escape.mp4", "deliverables", "deliverables/a;b.mp4"] {
            let err = assemble_storyboard_to_timeline(
                &project_dir,
                &sb_v1,
                &StoryboardAssemblyOptions {
                    render_out_rel: Some(PathBuf::from(bad_out)),
                    ..StoryboardAssemblyOptions::default()
                },
            )
            .expect_err("bad render_out must fail closed");
            assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
            assert!(
                !project_dir.join("work/timeline.json").exists(),
                "work/timeline.json must not be created when render_out={bad_out:?} fails pre-validation"
            );
        }

        // First assembly: 2 clips, 1 audio bed, 2 captions, 2 markers.
        let r1 = assemble_storyboard_to_timeline(
            &project_dir,
            &sb_v1,
            &StoryboardAssemblyOptions::default(),
        )
        .expect("assemble v1");
        assert_eq!(r1.v1_clip_count, 2);
        assert_eq!(r1.sounds_clip_count, 1);
        assert_eq!(r1.caption_count, 2);

        // Second assembly drops shot-02 and drops the SFX cue and caption on shot-01.
        let mut sb_v2 = sb_v1;
        sb_v2.title = "Cut V2".to_owned();
        sb_v2.shots.truncate(1);
        sb_v2.shots[0].sfx_cue = None;
        sb_v2.shots[0].caption_text = None;

        let r2 = assemble_storyboard_to_timeline(
            &project_dir,
            &sb_v2,
            &StoryboardAssemblyOptions::default(),
        )
        .expect("assemble v2");
        assert_eq!(r2.v1_clip_count, 1);
        assert_eq!(r2.sounds_clip_count, 0);
        assert_eq!(r2.caption_count, 0);

        let mut hist = TimelineHistory::load_if_exists(&project_dir)
            .expect("load timeline")
            .expect("timeline exists");
        assert_eq!(hist.current.timeline.title, "Cut V2");
        assert_eq!(hist.current.timeline.audio_tracks.len(), 0);
        assert_eq!(hist.current.timeline.captions.len(), 0);
        assert_eq!(hist.current.timeline.markers.len(), 1);

        // Single Undo must revert cleanly to exact V1 state!
        hist.undo().expect("single undo to V1");
        assert_eq!(hist.current.timeline.title, "Cut V1");
        assert_eq!(hist.current.timeline.video_clips.len(), 2);
        assert_eq!(hist.current.timeline.audio_tracks.len(), 1);
        assert_eq!(hist.current.timeline.captions.len(), 2);
        assert_eq!(hist.current.timeline.markers.len(), 2);
    }

    #[test]
    fn camera_move_applies_to_stills_and_footage_but_not_rendered_clips() {
        let optics = CameraOpticsSpec {
            camera_motion: CameraMotionPreset::SlowDollyIn,
            ..CameraOpticsSpec::default()
        };
        let raw = map_optics_to_transform(optics, false);
        assert_eq!(raw.motion_preset, MotionPreset::SlowPushIn);
        assert_eq!(raw.ken_burns_end_scale, Some(1.10));
        assert_eq!(map_optics_to_transform(optics, true), ClipTransform::default());
    }

    fn rendered_clip_storyboard(project_dir: &Path) -> HybridStoryboard {
        let mut sb = HybridStoryboard::starter_hybrid_template("Rendered Join Test");
        let template = sb.shots[2].clone();
        sb.shots = (1..=3)
            .map(|i| {
                let id = format!("shot-0{i}");
                let rel = format!("work/shots/{id}/clip.mp4");
                fs::create_dir_all(project_dir.join(format!("work/shots/{id}"))).expect("mkdir");
                fs::write(project_dir.join(&rel), b"not probed").expect("clip");
                let mut shot = template.clone();
                shot.shot_id = id;
                shot.title = format!("Beat {i}");
                shot.duration_ms = 1_000;
                shot.caption_text = None;
                shot.sfx_cue = None;
                shot.alpha_overlay_engine = None;
                shot.rendered_clip_path = Some(rel);
                // Camera settings that used to pick a dissolve and a color grade.
                shot.optics.camera_motion = CameraMotionPreset::SlowDollyIn;
                shot.optics.mixed_media_pass = MixedMediaPass::FilmGrainHalation;
                shot.optics.lighting_world = LightingWorld::GoldenHour;
                shot
            })
            .collect();
        sb.shots[1].transition_in = Some("dissolve".to_owned());
        sb.shots[1].transition_ms = Some(400);
        sb
    }

    #[test]
    fn rendered_clips_hard_cut_without_optics_color_and_beats_match_the_timeline() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let project_dir = tmp.path().join("join-proj");
        fs::create_dir_all(&project_dir).expect("mkdir");
        let sb = rendered_clip_storyboard(&project_dir);

        let planned = planned_beat_timing(&sb);
        let starts: Vec<u64> = planned.iter().map(|b| b.start_ms).collect();
        assert_eq!(starts, vec![0, 600, 1_600], "400 ms dissolve overlaps beat two");

        assemble_storyboard_to_timeline(&project_dir, &sb, &StoryboardAssemblyOptions::default())
            .expect("assemble");
        let hist = TimelineHistory::load_if_exists(&project_dir)
            .expect("load")
            .expect("timeline");
        let tl = &hist.current.timeline;
        assert_eq!(tl.video_clips[1].transition_in, TransitionKind::Dissolve);
        assert_eq!(tl.video_clips[1].transition_ms, 400);
        assert_eq!(tl.video_clips[2].transition_in, TransitionKind::Cut, "no transition from camera");
        assert_eq!(tl.video_clips[2].transition_ms, 0);
        for (idx, clip) in tl.video_clips.iter().enumerate() {
            assert_eq!(clip.color, ClipColorGrade::default(), "no optics grade on a render");
            assert_eq!(clip.transform, ClipTransform::default());
            assert_eq!(tl.clip_start_ms(idx), planned[idx].start_ms, "beat {idx}");
            let marker = tl
                .markers
                .iter()
                .find(|m| m.marker_id == format!("beat-{}", planned[idx].shot_id))
                .expect("marker");
            assert_eq!(marker.timeline_ms, planned[idx].start_ms);
        }
        assert_eq!(tl.total_duration_ms(), 2_600);
    }

    #[test]
    fn unknown_transition_name_is_a_validation_error() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let project_dir = tmp.path().join("bad-transition");
        fs::create_dir_all(&project_dir).expect("mkdir");
        let mut sb = rendered_clip_storyboard(&project_dir);
        sb.shots[2].transition_in = Some("star-wipe".to_owned());
        let report = validate_storyboard_in_project(&project_dir, &sb);
        assert!(!report.ok);
        assert!(report.errors.iter().any(|e| e.code == "unknown_transition"));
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
    let h = load_existing_timeline_bounded(root).expect("load").expect("history");
    assert_eq!(h.undo_count(), 50);
}
