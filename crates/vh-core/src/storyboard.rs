//! Shot-by-shot Hybrid Director storyboard schema, physical camera/optics grammar,
//! and deterministic Design Brain anti-slop carrier validator.
//!
//! Enforces Design Brain Rule #1 (every beat is carried by a real subject, real UI,
//! real data, directed cinema plate, or intentional kinetic/mixed-media cutaway)
//! and rejects synthetic ornament phrases, missing real-asset paths, unsafe path
//! traversal or URL schemes, and monotonous single-engine promos.

use crate::VideoEngineKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::path::{Component, Path};

/// Current canonical schema version for `work/storyboard.json`.
pub const HYBRID_STORYBOARD_SCHEMA_VERSION: u32 = 1;

/// Maximum number of shots permitted in a single `HybridStoryboard`.
pub const MAX_STORYBOARD_SHOTS: usize = 500;

/// Maximum duration in milliseconds permitted for a single beat (1 hour).
pub const MAX_SHOT_DURATION_MS: u64 = 3_600_000;

/// Default cinema plate sourcing policy favoring $0 real/local/Ultra carriers first.
pub const DEFAULT_CINEMA_COST_MODE: &str = "zero-dollar-first";

/// Case-insensitive banned ornament phrases derived from Design Brain `SLOP-BANLIST.md`
/// and `art-direction-and-visual-assets.md`.
pub const SLOP_BANLIST_PHRASES: &[&str] = &[
    "sine wave",
    "df/dt",
    "floating 3d cards",
    "floating cards",
    "particle field",
    "starfield",
    "purple gradient",
    "indigo gradient",
    "neon glow",
    "placeholder diagram",
    "graticule",
    "gradient blob",
];

/// Compact slug and human label pair for CLI, MCP, and Studio UI preset pickers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpticsPresetEntry {
    pub slug: String,
    pub label: String,
}

impl OpticsPresetEntry {
    fn new(slug: &'static str, label: &'static str) -> Self {
        Self {
            slug: slug.to_owned(),
            label: label.to_owned(),
        }
    }
}

/// Complete catalog of camera, lens, aperture, motion, lighting, mixed-media,
/// and visual carrier presets exported for CLI/MCP/UI alignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraOpticsCatalog {
    pub camera_bodies: Vec<OpticsPresetEntry>,
    pub lenses: Vec<OpticsPresetEntry>,
    pub apertures: Vec<OpticsPresetEntry>,
    pub camera_motions: Vec<OpticsPresetEntry>,
    pub lighting_worlds: Vec<OpticsPresetEntry>,
    pub mixed_media_passes: Vec<OpticsPresetEntry>,
    pub visual_carriers: Vec<OpticsPresetEntry>,
}

/// Primary visual subject carrying a storyboard beat under Design Brain Rule #1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualCarrierKind {
    RealFootage,
    RealProductCapture,
    Real21stUiComponent,
    CinemaHeroPlate,
    RealDataGraphic,
    IntentionalKineticType,
    MixedMediaCutaway,
}

impl VisualCarrierKind {
    pub const ALL: [Self; 7] = [
        Self::RealFootage,
        Self::RealProductCapture,
        Self::Real21stUiComponent,
        Self::CinemaHeroPlate,
        Self::RealDataGraphic,
        Self::IntentionalKineticType,
        Self::MixedMediaCutaway,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RealFootage => "real-footage",
            Self::RealProductCapture => "real-product-capture",
            Self::Real21stUiComponent => "real-21st-ui-component",
            Self::CinemaHeroPlate => "cinema-hero-plate",
            Self::RealDataGraphic => "real-data-graphic",
            Self::IntentionalKineticType => "intentional-kinetic-type",
            Self::MixedMediaCutaway => "mixed-media-cutaway",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::RealFootage => "Real Footage",
            Self::RealProductCapture => "Real Product Capture",
            Self::Real21stUiComponent => "Real 21st.dev UI Component",
            Self::CinemaHeroPlate => "Cinema Hero Plate",
            Self::RealDataGraphic => "Real Data Graphic",
            Self::IntentionalKineticType => "Intentional Kinetic Type",
            Self::MixedMediaCutaway => "Mixed-Media Cutaway",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "real-footage" | "real_footage" | "footage" => Some(Self::RealFootage),
            "real-product-capture" | "real_product_capture" | "product-capture" | "capture" => {
                Some(Self::RealProductCapture)
            }
            "real-21st-ui-component" | "real_21st_ui_component" | "21st-ui" | "21st" => {
                Some(Self::Real21stUiComponent)
            }
            "cinema-hero-plate" | "cinema_hero_plate" | "cinema-plate" | "hero-plate" => {
                Some(Self::CinemaHeroPlate)
            }
            "real-data-graphic" | "real_data_graphic" | "data-graphic" | "data" => {
                Some(Self::RealDataGraphic)
            }
            "intentional-kinetic-type"
            | "intentional_kinetic_type"
            | "kinetic-type"
            | "kinetic" => Some(Self::IntentionalKineticType),
            "mixed-media-cutaway" | "mixed_media_cutaway" | "mixed-media" | "cutaway" => {
                Some(Self::MixedMediaCutaway)
            }
            _ => None,
        }
    }

    /// Returns `true` when this carrier mandates a concrete project-relative source path.
    pub const fn requires_source_path(self) -> bool {
        matches!(self, Self::RealFootage | Self::RealProductCapture)
    }

    /// Returns `true` when this carrier anchors the shot in real product UI or live footage.
    pub const fn is_real_ui_or_footage(self) -> bool {
        matches!(
            self,
            Self::RealFootage | Self::RealProductCapture | Self::Real21stUiComponent
        )
    }

    /// Returns `true` when this carrier represents a verified real or photographic/data subject.
    pub const fn is_real_subject_carrier(self) -> bool {
        matches!(
            self,
            Self::RealFootage
                | Self::RealProductCapture
                | Self::Real21stUiComponent
                | Self::CinemaHeroPlate
                | Self::RealDataGraphic
        )
    }
}

impl fmt::Display for VisualCarrierKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Physical camera sensor and film stock profile for shot direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CameraBody {
    #[default]
    ModernClean,
    Film35mm,
    AnamorphicCinema,
    Super16mm,
    HandheldDoc,
    StudioMacro,
}

impl CameraBody {
    pub const ALL: [Self; 6] = [
        Self::ModernClean,
        Self::Film35mm,
        Self::AnamorphicCinema,
        Self::Super16mm,
        Self::HandheldDoc,
        Self::StudioMacro,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ModernClean => "modern-clean",
            Self::Film35mm => "film-35mm",
            Self::AnamorphicCinema => "anamorphic-cinema",
            Self::Super16mm => "super-16mm",
            Self::HandheldDoc => "handheld-doc",
            Self::StudioMacro => "studio-macro",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ModernClean => "Modern Clean Digital",
            Self::Film35mm => "35mm Film",
            Self::AnamorphicCinema => "Anamorphic Cinema",
            Self::Super16mm => "Super 16mm",
            Self::HandheldDoc => "Handheld Documentary",
            Self::StudioMacro => "Studio Macro Rig",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "modern-clean" | "modern_clean" | "clean-digital" | "digital" => {
                Some(Self::ModernClean)
            }
            "film-35mm" | "film_35mm" | "film35mm" | "35mm" => Some(Self::Film35mm),
            "anamorphic-cinema" | "anamorphic_cinema" | "anamorphic" => {
                Some(Self::AnamorphicCinema)
            }
            "super-16mm" | "super_16mm" | "super16mm" | "16mm" => Some(Self::Super16mm),
            "handheld-doc" | "handheld_doc" | "handheld" | "doc" => Some(Self::HandheldDoc),
            "studio-macro" | "studio_macro" | "macro" => Some(Self::StudioMacro),
            _ => None,
        }
    }
}

impl fmt::Display for CameraBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Focal length choice locking field-of-view and perspective compression.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LensMm {
    #[serde(rename = "16mm", alias = "mm16", alias = "mm-16")]
    Mm16,
    #[serde(rename = "24mm", alias = "mm24", alias = "mm-24")]
    Mm24,
    #[default]
    #[serde(rename = "35mm", alias = "mm35", alias = "mm-35")]
    Mm35,
    #[serde(rename = "50mm", alias = "mm50", alias = "mm-50")]
    Mm50,
    #[serde(rename = "85mm", alias = "mm85", alias = "mm-85")]
    Mm85,
    #[serde(
        rename = "100mm-macro",
        alias = "mm100-macro",
        alias = "mm100_macro",
        alias = "100mm"
    )]
    Mm100Macro,
}

impl LensMm {
    pub const ALL: [Self; 6] = [
        Self::Mm16,
        Self::Mm24,
        Self::Mm35,
        Self::Mm50,
        Self::Mm85,
        Self::Mm100Macro,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mm16 => "16mm",
            Self::Mm24 => "24mm",
            Self::Mm35 => "35mm",
            Self::Mm50 => "50mm",
            Self::Mm85 => "85mm",
            Self::Mm100Macro => "100mm-macro",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Mm16 => "16mm Ultra-Wide",
            Self::Mm24 => "24mm Wide",
            Self::Mm35 => "35mm Editorial",
            Self::Mm50 => "50mm Standard",
            Self::Mm85 => "85mm Portrait",
            Self::Mm100Macro => "100mm Macro",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "16mm" | "mm16" | "mm-16" | "16" => Some(Self::Mm16),
            "24mm" | "mm24" | "mm-24" | "24" => Some(Self::Mm24),
            "35mm" | "mm35" | "mm-35" | "35" => Some(Self::Mm35),
            "50mm" | "mm50" | "mm-50" | "50" => Some(Self::Mm50),
            "85mm" | "mm85" | "mm-85" | "85" => Some(Self::Mm85),
            "100mm-macro" | "mm100-macro" | "mm100_macro" | "100mm" | "100" | "macro" => {
                Some(Self::Mm100Macro)
            }
            _ => None,
        }
    }
}

impl fmt::Display for LensMm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Depth-of-field aperture setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Aperture {
    #[serde(
        rename = "f1.4-shallow",
        alias = "f1-4-shallow",
        alias = "f1_4_shallow",
        alias = "f1.4"
    )]
    F1_4Shallow,
    #[default]
    #[serde(
        rename = "f2.8-balanced",
        alias = "f2-8-balanced",
        alias = "f2_8_balanced",
        alias = "f2.8"
    )]
    F2_8Balanced,
    #[serde(
        rename = "f8.0-deep",
        alias = "f8-0-deep",
        alias = "f8_0_deep",
        alias = "f8.0",
        alias = "f8"
    )]
    F8_0Deep,
}

impl Aperture {
    pub const ALL: [Self; 3] = [Self::F1_4Shallow, Self::F2_8Balanced, Self::F8_0Deep];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::F1_4Shallow => "f1.4-shallow",
            Self::F2_8Balanced => "f2.8-balanced",
            Self::F8_0Deep => "f8.0-deep",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::F1_4Shallow => "f/1.4 Shallow DOF",
            Self::F2_8Balanced => "f/2.8 Balanced",
            Self::F8_0Deep => "f/8.0 Deep Focus",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "f1.4-shallow" | "f1-4-shallow" | "f1_4_shallow" | "f/1.4" | "f1.4" | "shallow" => {
                Some(Self::F1_4Shallow)
            }
            "f2.8-balanced" | "f2-8-balanced" | "f2_8_balanced" | "f/2.8" | "f2.8"
            | "balanced" => Some(Self::F2_8Balanced),
            "f8.0-deep" | "f8-0-deep" | "f8_0_deep" | "f/8.0" | "f/8" | "f8.0" | "f8"
            | "deep" => Some(Self::F8_0Deep),
            _ => None,
        }
    }
}

impl fmt::Display for Aperture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Eleven mechanical camera motion presets translated across cinema plates,
/// GSAP transforms, Remotion camera moves, and `vh-edl` timeline motion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CameraMotionPreset {
    #[default]
    LockedTripod,
    SlowDollyIn,
    PullOutReveal,
    CrashZoom,
    CraneUp,
    WhipPanLeft,
    WhipPanRight,
    OrbitalArc,
    HandheldMicro,
    FpvSweep,
    Snorricam,
}

impl CameraMotionPreset {
    pub const ALL: [Self; 11] = [
        Self::LockedTripod,
        Self::SlowDollyIn,
        Self::PullOutReveal,
        Self::CrashZoom,
        Self::CraneUp,
        Self::WhipPanLeft,
        Self::WhipPanRight,
        Self::OrbitalArc,
        Self::HandheldMicro,
        Self::FpvSweep,
        Self::Snorricam,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LockedTripod => "locked-tripod",
            Self::SlowDollyIn => "slow-dolly-in",
            Self::PullOutReveal => "pull-out-reveal",
            Self::CrashZoom => "crash-zoom",
            Self::CraneUp => "crane-up",
            Self::WhipPanLeft => "whip-pan-left",
            Self::WhipPanRight => "whip-pan-right",
            Self::OrbitalArc => "orbital-arc",
            Self::HandheldMicro => "handheld-micro",
            Self::FpvSweep => "fpv-sweep",
            Self::Snorricam => "snorricam",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::LockedTripod => "Locked Tripod",
            Self::SlowDollyIn => "Slow Dolly-In",
            Self::PullOutReveal => "Pull-Out Reveal",
            Self::CrashZoom => "Crash Zoom",
            Self::CraneUp => "Crane Up",
            Self::WhipPanLeft => "Whip Pan Left",
            Self::WhipPanRight => "Whip Pan Right",
            Self::OrbitalArc => "Orbital Arc",
            Self::HandheldMicro => "Handheld Micro-Drift",
            Self::FpvSweep => "FPV Sweep",
            Self::Snorricam => "Snorricam Rig",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "locked-tripod" | "locked_tripod" | "tripod" | "locked" => Some(Self::LockedTripod),
            "slow-dolly-in" | "slow_dolly_in" | "dolly-in" | "dolly" => Some(Self::SlowDollyIn),
            "pull-out-reveal" | "pull_out_reveal" | "pull-out" => Some(Self::PullOutReveal),
            "crash-zoom" | "crash_zoom" | "crash" => Some(Self::CrashZoom),
            "crane-up" | "crane_up" | "crane" => Some(Self::CraneUp),
            "whip-pan-left" | "whip_pan_left" | "whip-left" => Some(Self::WhipPanLeft),
            "whip-pan-right" | "whip_pan_right" | "whip-right" => Some(Self::WhipPanRight),
            "orbital-arc" | "orbital_arc" | "orbital" | "orbit" => Some(Self::OrbitalArc),
            "handheld-micro" | "handheld_micro" | "handheld" => Some(Self::HandheldMicro),
            "fpv-sweep" | "fpv_sweep" | "fpv" => Some(Self::FpvSweep),
            "snorricam" => Some(Self::Snorricam),
            _ => None,
        }
    }
}

impl fmt::Display for CameraMotionPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Physical lighting environment anchoring color balance and contrast.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LightingWorld {
    #[default]
    NaturalWindow,
    TungstenStudio,
    HighContrastEditorial,
    OvercastSoft,
    GoldenHour,
    DarkGraphiteScreen,
}

impl LightingWorld {
    pub const ALL: [Self; 6] = [
        Self::NaturalWindow,
        Self::TungstenStudio,
        Self::HighContrastEditorial,
        Self::OvercastSoft,
        Self::GoldenHour,
        Self::DarkGraphiteScreen,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NaturalWindow => "natural-window",
            Self::TungstenStudio => "tungsten-studio",
            Self::HighContrastEditorial => "high-contrast-editorial",
            Self::OvercastSoft => "overcast-soft",
            Self::GoldenHour => "golden-hour",
            Self::DarkGraphiteScreen => "dark-graphite-screen",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::NaturalWindow => "Natural Window Daylight",
            Self::TungstenStudio => "Tungsten Studio Key",
            Self::HighContrastEditorial => "High-Contrast Editorial",
            Self::OvercastSoft => "Overcast Softbox",
            Self::GoldenHour => "Golden Hour Practical",
            Self::DarkGraphiteScreen => "Dark Graphite Screen",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "natural-window" | "natural_window" | "window" | "natural" => {
                Some(Self::NaturalWindow)
            }
            "tungsten-studio" | "tungsten_studio" | "tungsten" => Some(Self::TungstenStudio),
            "high-contrast-editorial" | "high_contrast_editorial" | "editorial" => {
                Some(Self::HighContrastEditorial)
            }
            "overcast-soft" | "overcast_soft" | "overcast" => Some(Self::OvercastSoft),
            "golden-hour" | "golden_hour" | "golden" => Some(Self::GoldenHour),
            "dark-graphite-screen" | "dark_graphite_screen" | "dark-graphite" | "graphite" => {
                Some(Self::DarkGraphiteScreen)
            }
            _ => None,
        }
    }
}

impl fmt::Display for LightingWorld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Optional stylized or tactile mixed-media finishing pass for high-retention beats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MixedMediaPass {
    #[default]
    None,
    EditorialPaperCut,
    RisographInk,
    KineticTypeOverlay,
    FilmGrainHalation,
    SplitScreenComparison,
}

impl MixedMediaPass {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::EditorialPaperCut,
        Self::RisographInk,
        Self::KineticTypeOverlay,
        Self::FilmGrainHalation,
        Self::SplitScreenComparison,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::EditorialPaperCut => "editorial-paper-cut",
            Self::RisographInk => "risograph-ink",
            Self::KineticTypeOverlay => "kinetic-type-overlay",
            Self::FilmGrainHalation => "film-grain-halation",
            Self::SplitScreenComparison => "split-screen-comparison",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None (Clean Pass)",
            Self::EditorialPaperCut => "Editorial Paper-Cut Collage",
            Self::RisographInk => "Risograph Ink Print",
            Self::KineticTypeOverlay => "Kinetic Type Overlay",
            Self::FilmGrainHalation => "Film Grain and Halation",
            Self::SplitScreenComparison => "Split-Screen Comparison",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Some(Self::None),
            "editorial-paper-cut" | "editorial_paper_cut" | "paper-cut" | "collage" => {
                Some(Self::EditorialPaperCut)
            }
            "risograph-ink" | "risograph_ink" | "risograph" | "ink" => Some(Self::RisographInk),
            "kinetic-type-overlay" | "kinetic_type_overlay" | "kinetic-type" => {
                Some(Self::KineticTypeOverlay)
            }
            "film-grain-halation" | "film_grain_halation" | "grain" | "halation" => {
                Some(Self::FilmGrainHalation)
            }
            "split-screen-comparison" | "split_screen_comparison" | "split-screen" | "split" => {
                Some(Self::SplitScreenComparison)
            }
            _ => None,
        }
    }
}

impl fmt::Display for MixedMediaPass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Complete physical optics and camera rig specification for a single beat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CameraOpticsSpec {
    #[serde(default)]
    pub camera_body: CameraBody,
    #[serde(default)]
    pub lens_mm: LensMm,
    #[serde(default)]
    pub aperture: Aperture,
    #[serde(default)]
    pub camera_motion: CameraMotionPreset,
    #[serde(default)]
    pub lighting_world: LightingWorld,
    #[serde(default)]
    pub mixed_media_pass: MixedMediaPass,
}

impl CameraOpticsSpec {
    /// Returns the complete preset catalog for CLI, MCP, and Studio UI controls.
    pub fn catalog() -> CameraOpticsCatalog {
        CameraOpticsCatalog {
            camera_bodies: CameraBody::ALL
                .iter()
                .map(|v| OpticsPresetEntry::new(v.as_str(), v.label()))
                .collect(),
            lenses: LensMm::ALL
                .iter()
                .map(|v| OpticsPresetEntry::new(v.as_str(), v.label()))
                .collect(),
            apertures: Aperture::ALL
                .iter()
                .map(|v| OpticsPresetEntry::new(v.as_str(), v.label()))
                .collect(),
            camera_motions: CameraMotionPreset::ALL
                .iter()
                .map(|v| OpticsPresetEntry::new(v.as_str(), v.label()))
                .collect(),
            lighting_worlds: LightingWorld::ALL
                .iter()
                .map(|v| OpticsPresetEntry::new(v.as_str(), v.label()))
                .collect(),
            mixed_media_passes: MixedMediaPass::ALL
                .iter()
                .map(|v| OpticsPresetEntry::new(v.as_str(), v.label()))
                .collect(),
            visual_carriers: VisualCarrierKind::ALL
                .iter()
                .map(|v| OpticsPresetEntry::new(v.as_str(), v.label()))
                .collect(),
        }
    }

    /// Concise single-line human summary for studio shot strips and prompt blocks.
    pub fn summary_line(self) -> String {
        format!(
            "{} | {} {} | {} | {} | pass: {}",
            self.camera_body.label(),
            self.lens_mm.as_str(),
            self.aperture.label(),
            self.camera_motion.label(),
            self.lighting_world.label(),
            self.mixed_media_pass.label(),
        )
    }
}

/// One directed beat inside a multi-engine `HybridStoryboard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardShot {
    pub shot_id: String,
    pub title: String,
    pub duration_ms: u64,
    pub engine: VideoEngineKind,
    pub carrier: VisualCarrierKind,
    #[serde(default)]
    pub carrier_source_path: Option<String>,
    #[serde(default)]
    pub optics: CameraOpticsSpec,
    #[serde(default)]
    pub alpha_overlay_engine: Option<VideoEngineKind>,
    #[serde(default)]
    pub alpha_overlay_path: Option<String>,
    #[serde(default)]
    pub rendered_clip_path: Option<String>,
    #[serde(default)]
    pub sfx_cue: Option<String>,
    #[serde(default)]
    pub caption_text: Option<String>,
    /// What happens on screen, in plain words. Given whole to the `clipnic produce` shot agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    /// How this shot joins the previous one, by timeline transition name (`cut`, `dissolve`,
    /// `fade`, ...). Absent on a rendered clip means a hard cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<String>,
    /// Length of `transition_in` in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_ms: Option<u64>,
    pub design_brain_justification: String,
}

fn default_schema_version() -> u32 {
    HYBRID_STORYBOARD_SCHEMA_VERSION
}

fn default_fps() -> u32 {
    30
}

fn default_width() -> u32 {
    1920
}

fn default_height() -> u32 {
    1080
}

fn default_cinema_cost_mode() -> String {
    DEFAULT_CINEMA_COST_MODE.to_owned()
}

/// Shot-by-shot multi-engine storyboard stored at `work/storyboard.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HybridStoryboard {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub title: String,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default = "default_cinema_cost_mode")]
    pub default_cinema_cost_mode: String,
    #[serde(default)]
    pub reference_study_notes: Vec<String>,
    pub shots: Vec<StoryboardShot>,
}

impl HybridStoryboard {
    /// Produces a 4-beat showcase starter template pairing a cinema hook,
    /// real product UI with transparent Huashu Motion V2 overlay, a tactile
    /// Huashu Art Motion mixed-media cutaway, and a real-data brand finale.
    pub fn starter_hybrid_template(title: &str) -> Self {
        let clean_title = sanitize_no_unicode_dashes(title.trim());
        let final_title = if clean_title.is_empty() {
            "Untitled Hybrid Cut".to_owned()
        } else {
            clean_title
        };

        Self {
            schema_version: HYBRID_STORYBOARD_SCHEMA_VERSION,
            title: final_title.clone(),
            fps: 30,
            width: 1920,
            height: 1080,
            default_cinema_cost_mode: DEFAULT_CINEMA_COST_MODE.to_owned(),
            reference_study_notes: vec![
                "Gate 2 study: lock physical lens, lighting world, and pacing against 4 to 8 real craft references before rendering.".to_owned(),
                format!(
                    "Cost policy: real footage and real UI captures first, $0 agy hero plates with 2.5D Ken Burns second. {}",
                    crate::paid_video::generated_motion_step()
                ),
            ],
            shots: vec![
                StoryboardShot {
                    shot_id: "shot-01".to_owned(),
                    title: format!("{final_title}: Cinema Hook Plate"),
                    duration_ms: 3_000,
                    engine: VideoEngineKind::Hybrid,
                    carrier: VisualCarrierKind::CinemaHeroPlate,
                    carrier_source_path: None,
                    optics: CameraOpticsSpec {
                        camera_body: CameraBody::Film35mm,
                        lens_mm: LensMm::Mm50,
                        aperture: Aperture::F1_4Shallow,
                        camera_motion: CameraMotionPreset::SlowDollyIn,
                        lighting_world: LightingWorld::HighContrastEditorial,
                        mixed_media_pass: MixedMediaPass::FilmGrainHalation,
                    },
                    alpha_overlay_engine: None,
                    alpha_overlay_path: None,
                    rendered_clip_path: None,
                    sfx_cue: Some("riser".to_owned()),
                    caption_text: Some(format!("{final_title} opens with real photographic craft.")),
                    direction: None,
                    transition_in: None,
                    transition_ms: None,
                    design_brain_justification: "Establishes physical camera light and subject scale with a directed $0 hero plate or real footage instead of abstract code ornament.".to_owned(),
                },
                StoryboardShot {
                    shot_id: "shot-02".to_owned(),
                    title: "Real Product UI Demo + Alpha Callout".to_owned(),
                    duration_ms: 3_500,
                    engine: VideoEngineKind::Remotion21st,
                    carrier: VisualCarrierKind::Real21stUiComponent,
                    carrier_source_path: None,
                    optics: CameraOpticsSpec {
                        camera_body: CameraBody::ModernClean,
                        lens_mm: LensMm::Mm35,
                        aperture: Aperture::F2_8Balanced,
                        camera_motion: CameraMotionPreset::LockedTripod,
                        lighting_world: LightingWorld::DarkGraphiteScreen,
                        mixed_media_pass: MixedMediaPass::KineticTypeOverlay,
                    },
                    alpha_overlay_engine: Some(VideoEngineKind::HuashuMotion),
                    alpha_overlay_path: None,
                    rendered_clip_path: None,
                    sfx_cue: Some("click".to_owned()),
                    caption_text: Some("Pixel-sharp product UI with transparent Huashu Motion V2 accents.".to_owned()),
                    direction: None,
                    transition_in: None,
                    transition_ms: None,
                    design_brain_justification: "Shows the real product interface via Remotion and 21st.dev components accented by a transparent Huashu Motion alpha callout.".to_owned(),
                },
                StoryboardShot {
                    shot_id: "shot-03".to_owned(),
                    title: "Tactile Risograph Mixed-Media Cutaway".to_owned(),
                    duration_ms: 2_000,
                    engine: VideoEngineKind::HuashuArtMotion,
                    carrier: VisualCarrierKind::MixedMediaCutaway,
                    carrier_source_path: None,
                    optics: CameraOpticsSpec {
                        camera_body: CameraBody::Super16mm,
                        lens_mm: LensMm::Mm24,
                        aperture: Aperture::F2_8Balanced,
                        camera_motion: CameraMotionPreset::CrashZoom,
                        lighting_world: LightingWorld::OvercastSoft,
                        mixed_media_pass: MixedMediaPass::RisographInk,
                    },
                    alpha_overlay_engine: None,
                    alpha_overlay_path: None,
                    rendered_clip_path: None,
                    sfx_cue: Some("whoosh".to_owned()),
                    caption_text: Some("Tactile ink cutaway resets pacing between UI beats.".to_owned()),
                    direction: None,
                    transition_in: None,
                    transition_ms: None,
                    design_brain_justification: "Uses an intentional Risograph Ink mixed-media cutaway to convey system transformation visually without slide-deck stagnation.".to_owned(),
                },
                StoryboardShot {
                    shot_id: "shot-04".to_owned(),
                    title: "Kinetic Brand Finale + Real Proof Card".to_owned(),
                    duration_ms: 2_500,
                    engine: VideoEngineKind::HuashuMotion,
                    carrier: VisualCarrierKind::RealDataGraphic,
                    carrier_source_path: None,
                    optics: CameraOpticsSpec {
                        camera_body: CameraBody::ModernClean,
                        lens_mm: LensMm::Mm50,
                        aperture: Aperture::F8_0Deep,
                        camera_motion: CameraMotionPreset::WhipPanRight,
                        lighting_world: LightingWorld::DarkGraphiteScreen,
                        mixed_media_pass: MixedMediaPass::SplitScreenComparison,
                    },
                    alpha_overlay_engine: None,
                    alpha_overlay_path: None,
                    rendered_clip_path: None,
                    sfx_cue: Some("impact".to_owned()),
                    caption_text: Some("Verified real metrics lock the closing brand frame.".to_owned()),
                    direction: None,
                    transition_in: None,
                    transition_ms: None,
                    design_brain_justification: "Grounds the closing kinetic brand lockup in verified real project proof metrics rather than invented numbers.".to_owned(),
                },
            ],
        }
    }

    /// Total planned duration in milliseconds across all storyboard shots.
    pub fn total_duration_ms(&self) -> u64 {
        self.shots
            .iter()
            .fold(0u64, |acc, s| acc.saturating_add(s.duration_ms))
    }
}

/// Severity classification for a storyboard validation finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ValidationSeverity {
    Error,
    Warning,
}

/// One structured error or warning produced by `validate_storyboard_anti_slop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardValidationIssue {
    pub code: String,
    pub severity: ValidationSeverity,
    pub shot_id: Option<String>,
    pub message: String,
}

/// Structured result of deterministic Design Brain anti-slop storyboard validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardValidationReport {
    pub ok: bool,
    pub errors: Vec<StoryboardValidationIssue>,
    pub warnings: Vec<StoryboardValidationIssue>,
    pub distinct_engines: Vec<String>,
    pub verified_real_carriers: usize,
}

fn contains_unicode_dash(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{2013}' | '\u{2014}'))
}

fn sanitize_no_unicode_dashes(text: &str) -> String {
    text.replace(['\u{2013}', '\u{2014}'], "-")
}

fn is_url_or_protocol_like(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if [
        "file:",
        "data:",
        "javascript:",
        "http:",
        "https:",
        "ftp:",
        "rtsp:",
        "rtmp:",
        "concat:",
        "pipe:",
        "fd:",
        "crypto:",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    if let Some(first_real_seg) = trimmed.split('/').find(|seg| !seg.is_empty() && *seg != ".")
        && first_real_seg.contains(':')
    {
        return true;
    }
    false
}

/// Validates that a project-relative storyboard path is non-empty, contains no control
/// characters or shell metacharacters, is not a URL/protocol specifier, is not absolute,
/// and contains no `..` parent traversal segments.
pub fn validate_storyboard_rel_path(raw: &str) -> Result<(), &'static str> {
    if raw
        .chars()
        .any(|c| c.is_control() || matches!(c, ';' | '|' | '&' | '$' | '`'))
    {
        return Err("path contains forbidden control or shell metacharacters");
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("path must not be empty");
    }
    if is_url_or_protocol_like(trimmed) {
        return Err("URL or protocol scheme is forbidden in local project path");
    }
    if trimmed.contains('\\') {
        return Err("backslashes are forbidden in project-relative path");
    }
    if trimmed.starts_with('/') {
        return Err("absolute paths are forbidden; use a project-relative path");
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err("absolute paths are forbidden; use a project-relative path");
    }
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::ParentDir => return Err("parent directory traversal '..' is forbidden"),
            Component::RootDir | Component::Prefix(_) => {
                return Err("absolute paths are forbidden; use a project-relative path");
            }
            Component::CurDir => {}
            Component::Normal(_) => has_normal = true,
        }
    }
    if !has_normal {
        return Err("path must point to a project-relative file");
    }
    Ok(())
}

fn is_safe_shot_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn normalize_for_slop_check(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = true;
    for ch in text.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_whitespace() || matches!(lower, '-' | '_') {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(lower);
            prev_space = false;
        }
    }
    out.trim_end().to_owned()
}

fn find_banned_slop_phrase(text: &str) -> Option<&'static str> {
    let normalized = normalize_for_slop_check(text);
    SLOP_BANLIST_PHRASES
        .iter()
        .copied()
        .find(|phrase| normalized.contains(phrase))
}

fn push_error(
    errors: &mut Vec<StoryboardValidationIssue>,
    code: &str,
    shot_id: Option<&str>,
    message: String,
) {
    errors.push(StoryboardValidationIssue {
        code: code.to_owned(),
        severity: ValidationSeverity::Error,
        shot_id: shot_id.map(str::to_owned),
        message,
    });
}

fn push_warning(
    warnings: &mut Vec<StoryboardValidationIssue>,
    code: &str,
    shot_id: Option<&str>,
    message: String,
) {
    warnings.push(StoryboardValidationIssue {
        code: code.to_owned(),
        severity: ValidationSeverity::Warning,
        shot_id: shot_id.map(str::to_owned),
        message,
    });
}

/// Validates a `HybridStoryboard` deterministically against Design Brain anti-slop rules,
/// real-carrier requirements and path safety invariants. A single-engine film is only a
/// warning: one visual world per film is the rule, whatever media the project holds.
pub fn validate_storyboard_anti_slop(
    storyboard: &HybridStoryboard,
    _project_has_real_media_or_ui: bool,
) -> StoryboardValidationReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    if storyboard.schema_version != HYBRID_STORYBOARD_SCHEMA_VERSION {
        push_error(
            &mut errors,
            "unsupported_schema_version",
            None,
            format!(
                "unsupported schema_version {} (expected {HYBRID_STORYBOARD_SCHEMA_VERSION})",
                storyboard.schema_version
            ),
        );
    }

    if storyboard.title.trim().is_empty() {
        push_error(
            &mut errors,
            "empty_title",
            None,
            "storyboard title must not be empty".to_owned(),
        );
    }
    if contains_unicode_dash(&storyboard.title) {
        push_error(
            &mut errors,
            "forbidden_unicode_dash",
            None,
            "storyboard title contains a forbidden em or en dash".to_owned(),
        );
    }
    if let Some(phrase) = find_banned_slop_phrase(&storyboard.title) {
        push_error(
            &mut errors,
            "slop_banlist_match",
            None,
            format!("storyboard title contains banned ornament phrase '{phrase}'"),
        );
    }

    if !(160..=7680).contains(&storyboard.width)
        || !(160..=4320).contains(&storyboard.height)
        || !storyboard.width.is_multiple_of(2)
        || !storyboard.height.is_multiple_of(2)
    {
        push_error(
            &mut errors,
            "invalid_dimensions",
            None,
            format!(
                "invalid canvas dimensions {}x{} (must be even and within 160..=7680 x 160..=4320)",
                storyboard.width, storyboard.height
            ),
        );
    }
    if !(1..=120).contains(&storyboard.fps) {
        push_error(
            &mut errors,
            "invalid_fps",
            None,
            format!("invalid fps {} (expected 1..=120)", storyboard.fps),
        );
    }

    if contains_unicode_dash(&storyboard.default_cinema_cost_mode) {
        push_error(
            &mut errors,
            "forbidden_unicode_dash",
            None,
            "default_cinema_cost_mode contains a forbidden em or en dash".to_owned(),
        );
    }

    let mut flagged_note_dash = false;
    for note in &storyboard.reference_study_notes {
        if !flagged_note_dash && contains_unicode_dash(note) {
            push_error(
                &mut errors,
                "forbidden_unicode_dash",
                None,
                "reference_study_notes contains a forbidden em or en dash".to_owned(),
            );
            flagged_note_dash = true;
        }
        if let Some(phrase) = find_banned_slop_phrase(note) {
            push_error(
                &mut errors,
                "slop_banlist_match",
                None,
                format!("reference_study_notes contains banned ornament phrase '{phrase}'"),
            );
            break;
        }
    }
    if storyboard.reference_study_notes.is_empty() {
        push_warning(
            &mut warnings,
            "missing_reference_study_notes",
            None,
            "add Design Brain Gate 2 reference_study_notes before rendering".to_owned(),
        );
    }

    if storyboard.shots.is_empty() {
        push_error(
            &mut errors,
            "empty_shots",
            None,
            "storyboard must contain at least one shot".to_owned(),
        );
    } else if storyboard.shots.len() > MAX_STORYBOARD_SHOTS {
        push_error(
            &mut errors,
            "too_many_shots",
            None,
            format!(
                "storyboard contains {} shots, exceeding maximum of {MAX_STORYBOARD_SHOTS}",
                storyboard.shots.len()
            ),
        );
    }

    let mut seen_ids = BTreeSet::new();
    let mut distinct_engine_set = BTreeSet::new();
    let mut verified_real_carriers = 0usize;
    let mut has_alpha_overlay = false;

    for (idx, shot) in storyboard.shots.iter().enumerate() {
        let fallback_id = format!("shot-index-{idx}");
        let label = if shot.shot_id.trim().is_empty() {
            fallback_id.as_str()
        } else {
            shot.shot_id.trim()
        };

        if !is_safe_shot_id(&shot.shot_id) {
            push_error(
                &mut errors,
                "invalid_shot_id",
                Some(label),
                "shot_id must be 1..=64 ASCII alphanumeric, '-', or '_' characters".to_owned(),
            );
        } else if !seen_ids.insert(shot.shot_id.trim().to_owned()) {
            push_error(
                &mut errors,
                "duplicate_shot_id",
                Some(label),
                format!("duplicate shot_id '{label}'"),
            );
        }

        if shot.title.trim().is_empty() {
            push_error(
                &mut errors,
                "empty_shot_title",
                Some(label),
                "shot title must not be empty".to_owned(),
            );
        }

        if shot.duration_ms == 0 || shot.duration_ms > MAX_SHOT_DURATION_MS {
            push_error(
                &mut errors,
                "invalid_duration_ms",
                Some(label),
                format!(
                    "shot duration_ms {} must be within 1..={MAX_SHOT_DURATION_MS}",
                    shot.duration_ms
                ),
            );
        } else if shot.duration_ms < 300 {
            push_warning(
                &mut warnings,
                "very_short_shot",
                Some(label),
                format!("shot duration {}ms is under 300ms", shot.duration_ms),
            );
        }

        if shot.design_brain_justification.trim().is_empty() {
            push_error(
                &mut errors,
                "missing_design_brain_justification",
                Some(label),
                "design_brain_justification must state what real subject carries this beat"
                    .to_owned(),
            );
        }

        for (field_name, field_text) in [
            ("title", Some(shot.title.as_str())),
            (
                "design_brain_justification",
                Some(shot.design_brain_justification.as_str()),
            ),
            ("caption_text", shot.caption_text.as_deref()),
        ] {
            if let Some(text) = field_text {
                if contains_unicode_dash(text) {
                    push_error(
                        &mut errors,
                        "forbidden_unicode_dash",
                        Some(label),
                        format!("{field_name} contains a forbidden em or en dash"),
                    );
                }
                if let Some(phrase) = find_banned_slop_phrase(text) {
                    push_error(
                        &mut errors,
                        "slop_banlist_match",
                        Some(label),
                        format!(
                            "{field_name} contains banned ornament phrase '{phrase}' (Design Brain SLOP-BANLIST)"
                        ),
                    );
                }
            }
        }

        let mut carrier_path_ok = true;
        if shot.carrier.requires_source_path() {
            match shot
                .carrier_source_path
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                None => {
                    carrier_path_ok = false;
                    push_error(
                        &mut errors,
                        "missing_carrier_source_path",
                        Some(label),
                        format!(
                            "carrier '{}' requires a project-relative carrier_source_path",
                            shot.carrier.as_str()
                        ),
                    );
                }
                Some(path) => {
                    if let Err(reason) = validate_storyboard_rel_path(path) {
                        carrier_path_ok = false;
                        push_error(
                            &mut errors,
                            "invalid_carrier_source_path",
                            Some(label),
                            format!("carrier_source_path rejected: {reason}"),
                        );
                    }
                }
            }
        } else if let Some(path) = shot
            .carrier_source_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            && let Err(reason) = validate_storyboard_rel_path(path)
        {
            carrier_path_ok = false;
            push_error(
                &mut errors,
                "invalid_carrier_source_path",
                Some(label),
                format!("carrier_source_path rejected: {reason}"),
            );
        }

        let mut alpha_path_valid = false;
        if let Some(alpha_path) = shot
            .alpha_overlay_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            if let Err(reason) = validate_storyboard_rel_path(alpha_path) {
                push_error(
                    &mut errors,
                    "invalid_alpha_overlay_path",
                    Some(label),
                    format!("alpha_overlay_path rejected: {reason}"),
                );
            } else {
                alpha_path_valid = true;
            }
        }

        if let Some(clip_path) = shot
            .rendered_clip_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            && let Err(reason) = validate_storyboard_rel_path(clip_path)
        {
            push_error(
                &mut errors,
                "invalid_rendered_clip_path",
                Some(label),
                format!("rendered_clip_path rejected: {reason}"),
            );
        }

        if let Some(cue) = shot
            .sfx_cue
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            if contains_unicode_dash(cue) {
                push_error(
                    &mut errors,
                    "forbidden_unicode_dash",
                    Some(label),
                    "sfx_cue contains a forbidden em or en dash".to_owned(),
                );
            }
            let looks_like_path_or_unsafe = cue.contains('/')
                || cue.contains('\\')
                || cue.contains(':')
                || cue.contains('.')
                || cue
                    .chars()
                    .any(|c| c.is_control() || matches!(c, ';' | '|' | '&' | '$' | '`'));
            if looks_like_path_or_unsafe && let Err(reason) = validate_storyboard_rel_path(cue) {
                push_error(
                    &mut errors,
                    "invalid_sfx_cue",
                    Some(label),
                    format!("sfx_cue rejected: {reason}"),
                );
            }
        }

        distinct_engine_set.insert(shot.engine.as_str().to_owned());
        if let Some(ov_engine) = shot.alpha_overlay_engine {
            distinct_engine_set.insert(ov_engine.as_str().to_owned());
            has_alpha_overlay = true;
        }
        if alpha_path_valid {
            has_alpha_overlay = true;
        }
        if shot.carrier.is_real_subject_carrier() && carrier_path_ok {
            verified_real_carriers += 1;
        }
    }

    let distinct_engines: Vec<String> = distinct_engine_set.into_iter().collect();

    if storyboard.shots.len() >= 3 && distinct_engines.len() == 1 && !has_alpha_overlay {
        let only_engine = distinct_engines
            .first()
            .map_or("unknown", String::as_str);
        push_warning(
            &mut warnings,
            "monotonous_single_engine",
            None,
            format!(
                "all {} shots use '{only_engine}'; one engine is fine when work/STYLE.md sets one visual world, so check the shots differ in what they show",
                storyboard.shots.len()
            ),
        );
    }

    StoryboardValidationReport {
        ok: errors.is_empty(),
        errors,
        warnings,
        distinct_engines,
        verified_real_carriers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_dimensions_default_to_full_hd() {
        let sb = HybridStoryboard::starter_hybrid_template("Canvas");
        let mut value = serde_json::to_value(sb).expect("serialize");
        let fields = value.as_object_mut().expect("storyboard object");
        fields.remove("width");
        fields.remove("height");
        let decoded: HybridStoryboard = serde_json::from_value(value).expect("deserialize");
        assert_eq!((decoded.width, decoded.height), (1920, 1080));
    }

    #[test]
    fn each_dimension_must_be_even_and_in_range() {
        let mut sb = HybridStoryboard::starter_hybrid_template("Canvas");
        for (width, height) in [
            (1919, 1080),
            (1920, 1079),
            (158, 1080),
            (7682, 1080),
            (1920, 158),
            (1920, 4322),
        ] {
            sb.width = width;
            sb.height = height;
            let report = validate_storyboard_anti_slop(&sb, true);
            assert!(!report.ok, "{width}x{height}");
            assert_eq!(
                report
                    .errors
                    .iter()
                    .map(|e| e.code.as_str())
                    .collect::<Vec<_>>(),
                ["invalid_dimensions"],
                "{width}x{height}"
            );
        }
    }

    #[test]
    fn storyboard_accepts_500_distinct_shots_and_rejects_501() {
        let mut sb = HybridStoryboard::starter_hybrid_template("Long cut");
        let mut shots =
            sb.shots
                .clone()
                .into_iter()
                .cycle()
                .enumerate()
                .map(|(index, mut shot)| {
                    shot.shot_id = format!("shot-{index}");
                    shot
                });
        sb.shots = shots.by_ref().take(500).collect();
        assert_eq!(sb.shots.len(), 500);
        let report = validate_storyboard_anti_slop(&sb, true);
        assert!(report.ok && report.errors.is_empty(), "{:?}", report.errors);

        sb.shots.push(shots.next().expect("next shot"));
        let report = validate_storyboard_anti_slop(&sb, true);
        assert!(!report.ok);
        assert_eq!(
            report
                .errors
                .iter()
                .map(|e| e.code.as_str())
                .collect::<Vec<_>>(),
            ["too_many_shots"]
        );
    }

    #[test]
    fn starter_hybrid_template_passes_anti_slop_validation_and_roundtrips_serde() {
        let sb = HybridStoryboard::starter_hybrid_template("Clipnic Showcase");
        assert_eq!(sb.schema_version, 1);
        assert_eq!(sb.shots.len(), 4);
        assert_eq!(sb.default_cinema_cost_mode, "zero-dollar-first");
        assert_eq!(sb.total_duration_ms(), 11_000);

        let report = validate_storyboard_anti_slop(&sb, true);
        assert!(
            report.ok,
            "starter template should pass validation: errors={:?}",
            report.errors
        );
        assert!(report.distinct_engines.len() >= 4);
        assert!(report.verified_real_carriers >= 3);

        let encoded = serde_json::to_string_pretty(&sb).expect("serialize storyboard");
        let decoded: HybridStoryboard = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, sb);
    }

    #[test]
    fn optics_presets_catalog_and_parsers_cover_all_variants() {
        let catalog = CameraOpticsSpec::catalog();
        assert_eq!(catalog.camera_bodies.len(), 6);
        assert_eq!(catalog.lenses.len(), 6);
        assert_eq!(catalog.apertures.len(), 3);
        assert_eq!(catalog.camera_motions.len(), 11);
        assert_eq!(catalog.lighting_worlds.len(), 6);
        assert_eq!(catalog.mixed_media_passes.len(), 6);
        assert_eq!(catalog.visual_carriers.len(), 7);

        for body in CameraBody::ALL {
            assert_eq!(CameraBody::parse(body.as_str()), Some(body));
            assert_ne!(body.label(), "");
        }
        for lens in LensMm::ALL {
            assert_eq!(LensMm::parse(lens.as_str()), Some(lens));
            assert_ne!(lens.label(), "");
        }
        for ap in Aperture::ALL {
            assert_eq!(Aperture::parse(ap.as_str()), Some(ap));
            assert_ne!(ap.label(), "");
        }
        for motion in CameraMotionPreset::ALL {
            assert_eq!(CameraMotionPreset::parse(motion.as_str()), Some(motion));
            assert_ne!(motion.label(), "");
        }
        for light in LightingWorld::ALL {
            assert_eq!(LightingWorld::parse(light.as_str()), Some(light));
            assert_ne!(light.label(), "");
        }
        for pass in MixedMediaPass::ALL {
            assert_eq!(MixedMediaPass::parse(pass.as_str()), Some(pass));
            assert_ne!(pass.label(), "");
        }
        for carrier in VisualCarrierKind::ALL {
            assert_eq!(VisualCarrierKind::parse(carrier.as_str()), Some(carrier));
            assert_ne!(carrier.label(), "");
        }
    }

    #[test]
    fn anti_slop_validator_rejects_banned_phrases_missing_paths_and_traversal() {
        let mut sb = HybridStoryboard::starter_hybrid_template("Bad Slop Demo");
        sb.shots[0].title = "Hero Sine Wave with Floating 3D Cards".to_owned();
        sb.shots[1].design_brain_justification = "Shows df/dt curve over purple gradient".to_owned();
        sb.shots[2].caption_text = Some("Neon glow placeholder diagram".to_owned());
        sb.shots[3].carrier = VisualCarrierKind::RealProductCapture;
        sb.shots[3].carrier_source_path = None;

        let report = validate_storyboard_anti_slop(&sb, true);
        assert!(!report.ok);
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.code == "slop_banlist_match" && e.shot_id.as_deref() == Some("shot-01"))
        );
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.code == "slop_banlist_match" && e.shot_id.as_deref() == Some("shot-02"))
        );
        assert!(
            report
                .errors
                .iter()
                .any(|e| e.code == "slop_banlist_match" && e.shot_id.as_deref() == Some("shot-03"))
        );
        assert!(report.errors.iter().any(|e| {
            e.code == "missing_carrier_source_path" && e.shot_id.as_deref() == Some("shot-04")
        }));

        // Traversal and URL schemes must be rejected.
        let mut hostile = HybridStoryboard::starter_hybrid_template("Hostile Paths");
        hostile.shots[0].carrier = VisualCarrierKind::RealFootage;
        hostile.shots[0].carrier_source_path = Some("../outside.mp4".to_owned());
        hostile.shots[1].carrier = VisualCarrierKind::RealProductCapture;
        hostile.shots[1].carrier_source_path = Some("https://evil.invalid/ui.png".to_owned());
        hostile.shots[2].alpha_overlay_path = Some("/etc/passwd".to_owned());
        hostile.shots[3].sfx_cue = Some("file:///etc/passwd".to_owned());

        let hostile_rep = validate_storyboard_anti_slop(&hostile, false);
        assert!(!hostile_rep.ok);
        assert!(
            hostile_rep
                .errors
                .iter()
                .any(|e| e.code == "invalid_carrier_source_path")
        );
        assert!(
            hostile_rep
                .errors
                .iter()
                .any(|e| e.code == "invalid_alpha_overlay_path")
        );
        assert!(
            hostile_rep
                .errors
                .iter()
                .any(|e| e.code == "invalid_sfx_cue")
        );
    }

    #[test]
    fn single_engine_film_is_only_a_warning_even_with_real_media() {
        let mut sb = HybridStoryboard::starter_hybrid_template("One Visual World");
        for shot in &mut sb.shots {
            shot.engine = VideoEngineKind::HuashuMotion;
            shot.carrier = VisualCarrierKind::IntentionalKineticType;
            shot.alpha_overlay_engine = None;
            shot.alpha_overlay_path = None;
        }
        for has_media in [true, false] {
            let rep = validate_storyboard_anti_slop(&sb, has_media);
            assert!(rep.ok, "has_media={has_media}: {:?}", rep.errors);
            let warning = rep
                .warnings
                .iter()
                .find(|w| w.code == "monotonous_single_engine")
                .expect("warning kept");
            assert!(!warning.message.contains("pair a complementary engine"));
        }
    }

    #[test]
    fn anti_slop_validator_rejects_empty_shots_zero_duration_and_missing_justification() {
        let mut sb = HybridStoryboard::starter_hybrid_template("Broken Beats");
        sb.shots.clear();
        let rep = validate_storyboard_anti_slop(&sb, false);
        assert!(!rep.ok);
        assert!(rep.errors.iter().any(|e| e.code == "empty_shots"));

        let mut sb2 = HybridStoryboard::starter_hybrid_template("Broken Beat Fields");
        sb2.shots[0].duration_ms = 0;
        sb2.shots[1].design_brain_justification = "   ".to_owned();
        let rep2 = validate_storyboard_anti_slop(&sb2, false);
        assert!(!rep2.ok);
        assert!(rep2.errors.iter().any(|e| e.code == "invalid_duration_ms"));
        assert!(
            rep2.errors
                .iter()
                .any(|e| e.code == "missing_design_brain_justification")
        );
    }

    #[test]
    fn hardening_blocks_dot_slash_protocols_control_chars_hyphen_slop_and_whitespace_shot_ids() {
        // M1: ./file: and ./subfile,...: and control characters before trim must be rejected.
        for bad in [
            "./file:/etc/passwd",
            "./subfile,,start,0,,:out.mp4",
            "\r\ninputs/ui.png\n",
            "inputs/ui\t.png",
            "inputs/ui\x1b.png",
        ] {
            assert!(
                validate_storyboard_rel_path(bad).is_err(),
                "expected rel path rejection for {bad:?}"
            );
        }

        // M2: hyphenated, underscored, and multi-space slop variants must be caught.
        let mut sb = HybridStoryboard::starter_hybrid_template("Normalized Slop");
        sb.shots[0].title = "Hero sine-wave with floating_3d_cards".to_owned();
        sb.shots[1].design_brain_justification = "Over purple   gradient neon-glow".to_owned();
        sb.shots[2].shot_id = " shot-03\n".to_owned();
        sb.shots[3].duration_ms = u64::MAX;
        let rep = validate_storyboard_anti_slop(&sb, false);
        assert!(!rep.ok);
        assert!(
            rep.errors
                .iter()
                .any(|e| e.code == "slop_banlist_match" && e.shot_id.as_deref() == Some("shot-01"))
        );
        assert!(
            rep.errors
                .iter()
                .any(|e| e.code == "slop_banlist_match" && e.shot_id.as_deref() == Some("shot-02"))
        );
        assert!(rep.errors.iter().any(|e| e.code == "invalid_shot_id"));
        assert!(rep.errors.iter().any(|e| e.code == "invalid_duration_ms"));
    }

    #[test]
    fn shot_direction_is_optional_and_roundtrips() {
        let mut sb = HybridStoryboard::starter_hybrid_template("Direction Test");
        let legacy = serde_json::to_string(&sb).expect("serialize");
        assert!(!legacy.contains("\"direction\""), "absent direction is not written");
        let parsed: HybridStoryboard = serde_json::from_str(&legacy).expect("legacy parses");
        assert_eq!(parsed.shots[0].direction, None);

        sb.shots[0].direction = Some("The logo draws itself in one stroke.".to_owned());
        let encoded = serde_json::to_string(&sb).expect("serialize");
        let decoded: HybridStoryboard = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(
            decoded.shots[0].direction.as_deref(),
            Some("The logo draws itself in one stroke.")
        );
    }
}
