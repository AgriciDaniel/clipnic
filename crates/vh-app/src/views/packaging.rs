//! Studio Packaging tab: full `YouTube` Pro Packaging Studio.
//!
//! Includes 4 thumbnail style modes, portrait plate and reference slot controls,
//! expression/composition/logo pickers, automated `360px` phone-glance and `60px+`
//! text-to-face gap QC, A/B/C title psychology scoring and character-limit linting,
//! live `YouTube` feed preview (`Home Grid` / `Mobile` x `Dark` / `Light`), and
//! Description / Auto-Chapters / Tags / Pinned Comment export tools.

use crate::assets::icon_svg;
use crate::state::StudioApp;
use crate::theme::{DISPLAY_FONT, MONO_FONT, Palette, score_dot_color};
use crate::views::primitives::{
    borderless_pill, card_surface, primary_button, quiet_dot_badge, quiet_meta_chip,
    scrollable_pane, subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use vh_core::{AgentId, ProjectSlug, SceneCard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbnailStyleMode {
    LightStudioComposite,
    ProofScreenshot,
    DarkEditorial,
    CleanMinimal,
}

impl ThumbnailStyleMode {
    pub const ALL: [Self; 4] = [
        Self::LightStudioComposite,
        Self::ProofScreenshot,
        Self::DarkEditorial,
        Self::CleanMinimal,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::LightStudioComposite => "light-studio-composite",
            Self::ProofScreenshot => "proof-screenshot",
            Self::DarkEditorial => "dark-editorial",
            Self::CleanMinimal => "clean-minimal",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LightStudioComposite => "Light Studio Composite",
            Self::ProofScreenshot => "Proof Screenshot",
            Self::DarkEditorial => "Dark Editorial",
            Self::CleanMinimal => "Clean Minimal",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::LightStudioComposite => "House default",
            Self::ProofScreenshot => "Real metrics",
            Self::DarkEditorial => "On request",
            Self::CleanMinimal => "$0 agy art",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::LightStudioComposite => {
                "Warm #F3F1EC studio plate, Inter Display Bold + Instrument Serif kicker, approved portrait plate, bare logos."
            }
            Self::ProofScreenshot => {
                "Real Search Console, PageSpeed, or GitHub tilted cards with thin highlight loop and zero fake charts."
            }
            Self::DarkEditorial => {
                "Near-black studio canvas with high-contrast ivory type and a single purposeful accent."
            }
            Self::CleanMinimal => {
                "$0 agy text-free creative art base with exact typographic composite and clean negative space."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortraitPlate {
    DanielStudioA,
    DanielStudioB,
    ScreenProofOnly,
    None,
}

impl PortraitPlate {
    pub const ALL: [Self; 4] = [
        Self::DanielStudioA,
        Self::DanielStudioB,
        Self::ScreenProofOnly,
        Self::None,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DanielStudioA => "Daniel Studio A",
            Self::DanielStudioB => "Daniel Studio B",
            Self::ScreenProofOnly => "Screen Proof Only",
            Self::None => "None",
        }
    }

    pub fn has_face(self) -> bool {
        matches!(self, Self::DanielStudioA | Self::DanielStudioB)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceRole {
    Subject,
    Style,
    Background,
    Composition,
}

impl ReferenceRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Style => "style",
            Self::Background => "background",
            Self::Composition => "composition",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Subject => Self::Style,
            Self::Style => Self::Background,
            Self::Background => Self::Composition,
            Self::Composition => Self::Subject,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceSlot {
    pub label: String,
    pub role: ReferenceRole,
    pub rights_cleared: bool,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpressionPose {
    Laugh,
    Tilt,
    Peek,
    Grin,
    Skeptic,
}

impl ExpressionPose {
    pub const ALL: [Self; 5] = [
        Self::Laugh,
        Self::Tilt,
        Self::Peek,
        Self::Grin,
        Self::Skeptic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Laugh => "laugh",
            Self::Tilt => "tilt",
            Self::Peek => "peek",
            Self::Grin => "grin",
            Self::Skeptic => "skeptic",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositionLayout {
    RuleOfThirdsLeft,
    RuleOfThirdsRight,
    SplitProof,
    CenterHero,
}

impl CompositionLayout {
    pub const ALL: [Self; 4] = [
        Self::RuleOfThirdsLeft,
        Self::RuleOfThirdsRight,
        Self::SplitProof,
        Self::CenterHero,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::RuleOfThirdsLeft => "Rule of Thirds Left",
            Self::RuleOfThirdsRight => "Rule of Thirds Right",
            Self::SplitProof => "Split Proof",
            Self::CenterHero => "Center Hero",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextPosition {
    Left,
    TopLeft,
    Right,
}

impl TextPosition {
    pub const ALL: [Self; 3] = [Self::Left, Self::TopLeft, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::TopLeft => "Top Left",
            Self::Right => "Right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogoSlot {
    Claude,
    Codex,
    Antigravity,
    YouTube,
    FFmpeg,
    Rust,
}

impl LogoSlot {
    pub const ALL: [Self; 6] = [
        Self::Claude,
        Self::Codex,
        Self::Antigravity,
        Self::YouTube,
        Self::FFmpeg,
        Self::Rust,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::YouTube => "YouTube",
            Self::FFmpeg => "FFmpeg",
            Self::Rust => "Rust",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Claude => "CL",
            Self::Codex => "CX",
            Self::Antigravity => "AGY",
            Self::YouTube => "YT",
            Self::FFmpeg => "FF",
            Self::Rust => "RS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleSlot {
    A,
    B,
    C,
}

impl TitleSlot {
    pub fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedPreviewMode {
    HomeGrid,
    Mobile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedPreviewTheme {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataTab {
    Description,
    Chapters,
    Tags,
    PinnedComment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinnedCommentPreset {
    Question,
    ResourceTimestamp,
    BehindTheScenes,
}

impl PinnedCommentPreset {
    pub const ALL: [Self; 3] = [
        Self::Question,
        Self::ResourceTimestamp,
        Self::BehindTheScenes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Question => "Question",
            Self::ResourceTimestamp => "Resource + Timestamp",
            Self::BehindTheScenes => "Behind the Scenes",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PackagingDraft {
    pub style: ThumbnailStyleMode,
    pub portrait_plate: PortraitPlate,
    pub ref_slots: [ReferenceSlot; 3],
    pub expression: ExpressionPose,
    pub composition: CompositionLayout,
    pub text_position: TextPosition,
    pub bare_logos: Vec<LogoSlot>,
    pub kicker_idx: usize,
    pub headline_idx: usize,
    pub title_c_idx: usize,
    pub favorite_slot: TitleSlot,
    pub feed_mode: FeedPreviewMode,
    pub feed_theme: FeedPreviewTheme,
    pub mobile_variant: TitleSlot,
    pub metadata_tab: MetadataTab,
    pub pinned_preset: PinnedCommentPreset,
    pub disabled_tags: HashSet<String>,
}

impl PackagingDraft {
    pub fn default_for_project() -> Self {
        Self {
            style: ThumbnailStyleMode::LightStudioComposite,
            portrait_plate: PortraitPlate::DanielStudioA,
            ref_slots: [
                ReferenceSlot {
                    label: "Studio Portrait Plate".to_owned(),
                    role: ReferenceRole::Subject,
                    rights_cleared: true,
                    active: true,
                },
                ReferenceSlot {
                    label: "Real Proof Screenshot".to_owned(),
                    role: ReferenceRole::Composition,
                    rights_cleared: true,
                    active: true,
                },
                ReferenceSlot {
                    label: "Light Paper Texture".to_owned(),
                    role: ReferenceRole::Background,
                    rights_cleared: true,
                    active: false,
                },
            ],
            expression: ExpressionPose::Skeptic,
            composition: CompositionLayout::RuleOfThirdsRight,
            text_position: TextPosition::Left,
            bare_logos: vec![LogoSlot::Claude, LogoSlot::Rust],
            kicker_idx: 0,
            headline_idx: 0,
            title_c_idx: 0,
            favorite_slot: TitleSlot::A,
            feed_mode: FeedPreviewMode::HomeGrid,
            feed_theme: FeedPreviewTheme::Dark,
            mobile_variant: TitleSlot::A,
            metadata_tab: MetadataTab::Description,
            pinned_preset: PinnedCommentPreset::Question,
            disabled_tags: HashSet::new(),
        }
    }
}

#[derive(Default)]
struct PackagingStore {
    by_slug: HashMap<String, PackagingDraft>,
}

static PACKAGING_STORE: OnceLock<Mutex<PackagingStore>> = OnceLock::new();

fn packaging_store() -> &'static Mutex<PackagingStore> {
    PACKAGING_STORE.get_or_init(|| Mutex::new(PackagingStore::default()))
}

fn read_draft(slug_key: &str) -> PackagingDraft {
    let mut guard = packaging_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard
        .by_slug
        .entry(slug_key.to_owned())
        .or_insert_with(PackagingDraft::default_for_project)
        .clone()
}

fn mutate_draft(slug_key: &str, f: impl FnOnce(&mut PackagingDraft)) {
    let mut guard = packaging_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = guard
        .by_slug
        .entry(slug_key.to_owned())
        .or_insert_with(PackagingDraft::default_for_project);
    f(entry);
}

/// Refreshes cached packaging draft state when an external CLI or MCP call updates
/// `PACKAGING.md` for `slug_key`.
pub fn invalidate_packaging_draft(slug_key: &str) {
    let mut guard = packaging_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.by_slug.remove(slug_key);
}

const KICKER_PRESETS: [&str; 5] = [
    "Real benchmark, zero hype",
    "Tested live on one machine",
    "Before vs after the rebuild",
    "Local GPU workflow proof",
    "What actually shipped today",
];

const HEADLINE_PRESETS: [&str; 6] = [
    "ZERO BLOAT",
    "4K IN 11 SEC",
    "STOP GUESSING",
    "BUILT LOCAL",
    "REAL PROOF",
    "FASTER CUTS",
];

fn title_c_presets(proj_title: &str) -> [String; 4] {
    let short_topic = trim_title_topic(proj_title, 26);
    [
        format!("Inside {short_topic}: What Actually Worked"),
        format!("I Rebuilt {short_topic} Locally (Full Test)"),
        format!("Why {short_topic} Beats Cloud Tools in 2026"),
        format!("Testing {short_topic} Live: Real Numbers"),
    ]
}

fn trim_title_topic(raw: &str, max_chars: usize) -> String {
    let cleaned = raw.trim();
    if cleaned.is_empty() {
        return "My Video Studio".to_owned();
    }
    let count = cleaned.chars().count();
    if count <= max_chars {
        cleaned.to_owned()
    } else {
        let mut out: String = cleaned.chars().take(max_chars.saturating_sub(1)).collect();
        while out.ends_with(' ') {
            out.pop();
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleLengthStatus {
    Empty,
    Optimal,
    LongWarn,
    HardFail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleAngle {
    ArtifactTurn,
    VerifiedStakes,
    ContrastBenchmark,
    CuriosityGap,
    Neutral,
}

impl TitleAngle {
    pub fn label(self) -> &'static str {
        match self {
            Self::ArtifactTurn => "Artifact + Turn",
            Self::VerifiedStakes => "Verified Stakes",
            Self::ContrastBenchmark => "Contrast / Benchmark",
            Self::CuriosityGap => "Curiosity Gap",
            Self::Neutral => "Informational",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleScoreReport {
    pub char_count: usize,
    pub length_status: TitleLengthStatus,
    pub score: u8,
    pub angle: TitleAngle,
    pub overlap_pct: u8,
    pub verbatim_warning: bool,
    pub clickbait_flags: Vec<String>,
    pub notes: Vec<String>,
}

const CLICKBAIT_PHRASES: [&str; 9] = [
    "YOU WON'T BELIEVE",
    "MIND-BLOWING",
    "MIND BLOWING",
    "SHOCKING",
    "INSANE",
    "UNBELIEVABLE",
    "GONE WRONG",
    "SECRET THEY",
    "DESTROYS EVERYTHING",
];

const ALLOWED_TECH_ACRONYMS: [&str; 22] = [
    "HTML", "CSS", "CUDA", "NVENC", "LUFS", "GPU", "CPU", "API", "CLI", "MCP", "AI", "SEO", "SQL",
    "JSON", "JPEG", "HDR", "4K", "8K", "FPS", "FFMPEG", "RUST", "GPUI",
];

const STOP_WORDS: [&str; 18] = [
    "a", "an", "the", "to", "of", "in", "on", "at", "for", "and", "or", "is", "are", "my", "your",
    "this", "that", "with",
];

fn tokenize_content_words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|w| w.len() >= 2 && !STOP_WORDS.contains(&w.as_str()))
        .collect()
}

/// Computes `YouTube` title psychology score (`0..=100`), mobile fold character lint,
/// clickbait slop detection, angle classification, and non-verbatim thumbnail overlap check.
pub fn score_youtube_title(title: &str, thumb_headline: &str) -> TitleScoreReport {
    let trimmed = title.trim();
    let char_count = trimmed.chars().count();
    if char_count == 0 {
        return TitleScoreReport {
            char_count: 0,
            length_status: TitleLengthStatus::Empty,
            score: 0,
            angle: TitleAngle::Neutral,
            overlap_pct: 0,
            verbatim_warning: false,
            clickbait_flags: Vec::new(),
            notes: vec!["Add a concrete title under 60 chars".to_owned()],
        };
    }

    let mut score: i32 = 72;
    let mut notes = Vec::new();
    let mut clickbait_flags = Vec::new();

    let length_status = if char_count <= 60 {
        if char_count >= 24 {
            score += 12;
        } else if char_count >= 12 {
            score += 4;
        } else {
            score -= 10;
            notes.push("Too terse: add a concrete outcome".to_owned());
        }
        TitleLengthStatus::Optimal
    } else if char_count <= 100 {
        score -= if char_count <= 75 { 8 } else { 18 };
        notes.push("Clips past 60-char mobile fold".to_owned());
        TitleLengthStatus::LongWarn
    } else {
        score -= 35;
        notes.push("Exceeds YouTube 100-char title limit".to_owned());
        TitleLengthStatus::HardFail
    };

    // Clickbait phrase detection.
    let upper = trimmed.to_ascii_uppercase();
    for phrase in CLICKBAIT_PHRASES {
        if upper.contains(phrase) {
            clickbait_flags.push(format!("Hype phrase: {phrase}"));
        }
    }

    // ALL-CAPS hype word detection (excluding known technical acronyms).
    let mut all_caps_hits = 0usize;
    for raw_word in trimmed.split_whitespace() {
        let letters: String = raw_word
            .chars()
            .filter(char::is_ascii_alphabetic)
            .collect();
        if letters.len() >= 4
            && letters.chars().all(|c| c.is_ascii_uppercase())
            && !ALLOWED_TECH_ACRONYMS.contains(&letters.as_str())
        {
            all_caps_hits += 1;
        }
    }
    if all_caps_hits > 0 {
        clickbait_flags.push(format!("{all_caps_hits} ALL-CAPS hype word(s)"));
    }

    // Punctuation spam and emoji spam detection.
    let bang_count = trimmed.chars().filter(|&c| c == '!').count();
    if trimmed.contains("!!!") || trimmed.contains("???") || bang_count >= 2 {
        clickbait_flags.push("Excessive punctuation (!! / ??)".to_owned());
    }
    let emoji_count = trimmed
        .chars()
        .filter(|&c| u32::from(c) >= 0x1F300)
        .count();
    if emoji_count >= 2 {
        clickbait_flags.push(format!("Emoji spam ({emoji_count})"));
    }

    score -= i32::try_from(clickbait_flags.len()).unwrap_or(10) * 15;

    // Non-verbatim thumbnail complement check.
    let title_words = tokenize_content_words(trimmed);
    let thumb_words = tokenize_content_words(thumb_headline);
    let overlap_pct = if thumb_words.is_empty() {
        0u8
    } else {
        let shared = thumb_words.intersection(&title_words).count();
        ((shared * 100) / thumb_words.len()).min(100) as u8
    };
    let verbatim_warning = overlap_pct > 65;
    if verbatim_warning {
        score -= 20;
        notes.push(format!(
            "Repeats thumbnail text ({overlap_pct}% overlap)"
        ));
    } else if !thumb_words.is_empty() {
        score += 4;
    }

    // Specificity and angle classification.
    let lower = trimmed.to_ascii_lowercase();
    let has_number = trimmed.chars().any(|c| c.is_ascii_digit());
    let has_contrast = ["vs", "instead", "without", "beats", "stopped", "never"]
        .iter()
        .any(|k| lower.contains(k));
    let has_artifact = [
        "built",
        "rebuilt",
        "inside",
        "shipped",
        "workflow",
        "test",
        "benchmark",
        "real",
        "local",
    ]
    .iter()
    .any(|k| lower.contains(k));
    let has_curiosity = ["why ", "how ", "what ", "actually", "truth"]
        .iter()
        .any(|k| lower.contains(k));

    let angle = if has_contrast {
        score += 6;
        TitleAngle::ContrastBenchmark
    } else if has_artifact && has_number {
        score += 10;
        TitleAngle::VerifiedStakes
    } else if has_artifact {
        score += 6;
        TitleAngle::ArtifactTurn
    } else if has_curiosity {
        score += 5;
        TitleAngle::CuriosityGap
    } else {
        TitleAngle::Neutral
    };

    if has_number && angle != TitleAngle::VerifiedStakes {
        score += 4;
    }

    TitleScoreReport {
        char_count,
        length_status,
        score: score.clamp(0, 100) as u8,
        angle,
        overlap_pct,
        verbatim_warning,
        clickbait_flags,
        notes,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbnailQcReport {
    pub phone_glance_ok: bool,
    pub phone_glance_detail: String,
    pub text_face_gap_ok: bool,
    pub text_face_gap_detail: String,
    pub duration_safe_zone_ok: bool,
    pub duration_safe_zone_detail: String,
    pub complement_ok: bool,
    pub complement_detail: String,
    pub rights_cleared_ok: bool,
    pub rights_cleared_detail: String,
}

/// Evaluates automated thumbnail QC constraints (`360px` phone glance, `>=60px` text-to-face
/// gap, bottom-right duration safe zone, non-verbatim complement, and reference rights).
pub fn evaluate_thumbnail_qc(
    draft: &PackagingDraft,
    kicker: &str,
    headline: &str,
    active_title: &str,
) -> ThumbnailQcReport {
    let headline_words = headline.split_whitespace().count();
    let headline_chars = headline.chars().count();
    let kicker_chars = kicker.chars().count();
    let phone_glance_ok = (1..=4).contains(&headline_words)
        && headline_chars <= 40
        && kicker_chars <= 80;
    let phone_glance_detail = if phone_glance_ok {
        format!("{headline_words}w / {headline_chars}ch OK")
    } else {
        format!("Keep headline 1-4w ({headline_words}w)")
    };

    let text_face_gap_ok = !draft.portrait_plate.has_face()
        || matches!(
            (draft.composition, draft.text_position),
            (
                CompositionLayout::RuleOfThirdsRight,
                TextPosition::Left | TextPosition::TopLeft
            ) | (CompositionLayout::RuleOfThirdsLeft, TextPosition::Right)
                | (CompositionLayout::SplitProof, _)
        );
    let text_face_gap_detail = if text_face_gap_ok {
        "60px+ gap clear".to_owned()
    } else {
        "Text overlaps face zone".to_owned()
    };

    let duration_safe_zone_ok = !(draft.text_position == TextPosition::Right
        && (draft.bare_logos.len() >= 3 || draft.composition == CompositionLayout::CenterHero));
    let duration_safe_zone_detail = if duration_safe_zone_ok {
        "Bottom-right clear".to_owned()
    } else {
        "Crowds duration pill".to_owned()
    };

    let title_report = score_youtube_title(active_title, headline);
    let complement_ok = !title_report.verbatim_warning;
    let complement_detail = if complement_ok {
        format!("{}% overlap (good)", title_report.overlap_pct)
    } else {
        format!("{}% verbatim overlap", title_report.overlap_pct)
    };

    let uncleared = draft
        .ref_slots
        .iter()
        .filter(|s| s.active && !s.rights_cleared)
        .count();
    let rights_cleared_ok = uncleared == 0;
    let rights_cleared_detail = if rights_cleared_ok {
        "All refs cleared".to_owned()
    } else {
        format!("{uncleared} ref uncleared")
    };

    ThumbnailQcReport {
        phone_glance_ok,
        phone_glance_detail,
        text_face_gap_ok,
        text_face_gap_detail,
        duration_safe_zone_ok,
        duration_safe_zone_detail,
        complement_ok,
        complement_detail,
        rights_cleared_ok,
        rights_cleared_detail,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterReport {
    pub formatted_text: String,
    pub chapter_count: usize,
    pub starts_at_zero: bool,
    pub all_gaps_gte_10s: bool,
    pub has_min_three: bool,
    pub warnings: Vec<String>,
}

/// Formats `YouTube` chapter timestamps from `SceneCard` items and validates `0:00` start
/// plus minimum `>=10s` spacing between consecutive chapters.
pub fn build_and_validate_chapters(scenes: &[SceneCard], total_duration_ms: u64) -> ChapterReport {
    if scenes.is_empty() {
        return ChapterReport {
            formatted_text: "0:00 Intro".to_owned(),
            chapter_count: 1,
            starts_at_zero: true,
            all_gaps_gte_10s: true,
            has_min_three: false,
            warnings: vec!["Add at least 3 chapters (10s+ apart) for YouTube chapter markers".to_owned()],
        };
    }

    let mut sorted: Vec<&SceneCard> = scenes.iter().collect();
    sorted.sort_by_key(|s| s.start_ms);

    let starts_at_zero = sorted.first().is_some_and(|s| s.start_ms < 1000);
    let mut all_gaps_gte_10s = true;
    let mut warnings = Vec::new();

    if !starts_at_zero {
        warnings.push("First chapter must start at 0:00".to_owned());
    }

    let mut lines = Vec::with_capacity(sorted.len());
    let mut prev_sec: Option<u64> = None;

    for sc in &sorted {
        let sec = sc.start_ms / 1000;
        if let Some(prev) = prev_sec
            && sec.saturating_sub(prev) < 10
        {
            all_gaps_gte_10s = false;
            warnings.push(format!(
                "Chapter '{}' is under 10s after previous marker",
                sc.title
            ));
        }
        prev_sec = Some(sec);
        let stamp = format_chapter_stamp(sec, total_duration_ms >= 3_600_000);
        lines.push(format!("{stamp} {}", sc.title.trim()));
    }

    let has_min_three = sorted.len() >= 3;
    if !has_min_three {
        warnings.push("YouTube requires at least 3 chapters to activate timeline segments".to_owned());
    }

    ChapterReport {
        formatted_text: lines.join("\n"),
        chapter_count: sorted.len(),
        starts_at_zero,
        all_gaps_gte_10s,
        has_min_three,
        warnings,
    }
}

pub fn format_chapter_stamp(total_sec: u64, force_hours: bool) -> String {
    let hours = total_sec / 3600;
    let mins = (total_sec % 3600) / 60;
    let secs = total_sec % 60;
    if hours > 0 || force_hours {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub fn format_youtube_duration(duration_ms: u64) -> String {
    let total_sec = (duration_ms / 1000).max(1);
    format_chapter_stamp(total_sec, false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagReport {
    pub active_tags: Vec<String>,
    pub joined: String,
    pub total_chars: usize,
    pub within_500_limit: bool,
    pub within_target_count: bool,
}

/// Builds 22 curated `YouTube` tags from project title, style mode, and selected logos.
pub fn build_default_tags(
    proj_title: &str,
    style: ThumbnailStyleMode,
    logos: &[LogoSlot],
) -> Vec<String> {
    let mut tags = Vec::new();
    let mut seen = HashSet::new();

    let mut push_tag = |raw: &str, max_len: usize| {
        if tags.len() >= max_len {
            return;
        }
        let cleaned = raw.trim().to_ascii_lowercase();
        if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
            let display = cleaned
                .split(' ')
                .map(|word| if word == "clipnic" { "Clipnic" } else { word })
                .collect::<Vec<_>>()
                .join(" ");
            tags.push(display);
        }
    };

    let topic_words: Vec<String> = proj_title
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|w| w.len() >= 3 && !STOP_WORDS.contains(&w.as_str()))
        .take(4)
        .collect();
    if !topic_words.is_empty() {
        push_tag(&topic_words.join(" "), 24);
    }
    for w in &topic_words {
        push_tag(&format!("{w} workflow"), 24);
    }
    for logo in logos {
        push_tag(logo.label(), 24);
        push_tag(&format!("{} tutorial", logo.label()), 24);
    }

    match style {
        ThumbnailStyleMode::ProofScreenshot => push_tag("real benchmark", 24),
        ThumbnailStyleMode::LightStudioComposite => push_tag("creator studio", 24),
        ThumbnailStyleMode::DarkEditorial => push_tag("editorial breakdown", 24),
        ThumbnailStyleMode::CleanMinimal => push_tag("minimal design", 24),
    }

    let base_tags = [
        "ai video editing",
        "youtube packaging",
        "video production",
        "local ai tools",
        "creator workflow",
        "Clipnic",
        "ffmpeg pipeline",
        "rust desktop app",
        "claude code",
        "codex workflow",
        "youtube thumbnails",
        "content creation",
        "automation",
        "indie creator",
        "audio mastering",
        "14 lufs audio",
        "post production",
        "screen recording",
        "ai marketing",
        "daniel agrici",
    ];
    for t in base_tags {
        push_tag(t, 22);
    }

    tags.truncate(24);
    tags
}

/// Evaluates `YouTube` tag character budget (`<500` chars) and `20-25` target count.
pub fn evaluate_tags(tags: &[String]) -> TagReport {
    let active_tags: Vec<String> = tags
        .iter()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();
    let joined = active_tags.join(", ");
    let total_chars = joined.chars().count();
    TagReport {
        within_500_limit: total_chars <= 500,
        within_target_count: (20..=25).contains(&active_tags.len()),
        active_tags,
        joined,
        total_chars,
    }
}

fn build_description_text(
    proj_title: &str,
    lead_title: &str,
    scenes: &[SceneCard],
    chapters: &ChapterReport,
) -> String {
    let lead = if lead_title.trim().is_empty() {
        proj_title
    } else {
        lead_title.trim()
    };
    let bullets = if scenes.is_empty() {
        "- Real workflow walkthrough from first frame to final export\n- Exact settings, audio mastering (-14 LUFS), and packaging checks\n- Honest takeaways and what to test next".to_owned()
    } else {
        scenes
            .iter()
            .take(5)
            .map(|sc| format!("- {}: {}", sc.title.trim(), sc.summary.trim()))
            .collect::<Vec<_>>()
            .join("\n")
    };

    format!(
        "{lead}\n\
         Here is the exact local-first workflow, real measurements, and packaging system behind this build.\n\
         Drop a comment if you want the full checklist or templates for your own channel.\n\n\
         In this video:\n\
         {bullets}\n\n\
         Chapters:\n\
         {}\n\n\
         Key questions answered:\n\
         1. What actually changed in the real benchmark?\n\
         2. How do you keep audio, framing, and packaging consistent?\n\
         3. Where does local rendering beat cloud tools today?",
        chapters.formatted_text
    )
}

fn build_pinned_comment(proj_title: &str, preset: PinnedCommentPreset, chapters: &ChapterReport) -> String {
    match preset {
        PinnedCommentPreset::Question => format!(
            "Quick question on {proj_title}: which part of this workflow would save you the most time right now, the edit pass or the packaging studio?"
        ),
        PinnedCommentPreset::ResourceTimestamp => {
            let first_marker = chapters
                .formatted_text
                .lines()
                .nth(1)
                .unwrap_or("0:00 Intro");
            format!(
                "Jump straight to the key breakdown at {first_marker}. Reply with your current setup if you want me to test it in the next video."
            )
        }
        PinnedCommentPreset::BehindTheScenes => format!(
            "Behind the scenes on {proj_title}: mastered locally to -14 LUFS, zero fake charts in the thumbnail, and verified at 360px phone scale before upload."
        ),
    }
}

fn build_structured_specialist_brief(
    specialist_cmd: &str,
    proj_title: &str,
    draft: &PackagingDraft,
    kicker: &str,
    headline: &str,
    titles: (&str, &str, &str),
    qc: &ThumbnailQcReport,
) -> String {
    let logos = if draft.bare_logos.is_empty() {
        "None".to_owned()
    } else {
        draft
            .bare_logos
            .iter()
            .copied()
            .map(LogoSlot::label)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let refs = draft
        .ref_slots
        .iter()
        .filter(|r| r.active)
        .map(|r| {
            format!(
                "{} [role={}, rights_cleared={}]",
                r.label,
                r.role.label(),
                r.rights_cleared
            )
        })
        .collect::<Vec<_>>()
        .join("; ");

    format!(
        "{specialist_cmd} Project: '{proj_title}'\n\
         Style Mode: {} ({})\n\
         Portrait Plate: {} | Expression: {} | Composition: {} | Text Position: {}\n\
         Bare Logos (max 3): {logos}\n\
         Reference Slots: {}\n\
         Thumbnail Kicker: '{kicker}' | Headline: '{headline}'\n\
         Titles -> A: '{}' | B: '{}' | C: '{}' (Fav: {})\n\
         QC Status -> Phone 360px: {} | Face Gap: {} | Duration Safe: {} | Complement: {} | Export Target: under 2 MB JPEG 4K",
        draft.style.label(),
        draft.style.badge(),
        draft.portrait_plate.label(),
        draft.expression.label(),
        draft.composition.label(),
        draft.text_position.label(),
        if refs.is_empty() { "None" } else { &refs },
        titles.0,
        titles.1,
        titles.2,
        draft.favorite_slot.label(),
        qc.phone_glance_detail,
        qc.text_face_gap_detail,
        qc.duration_safe_zone_detail,
        qc.complement_detail,
    )
}

fn resolve_display_titles(
    app: &StudioApp,
    proj_title: &str,
    draft: &PackagingDraft,
    cx: &Context<StudioApp>,
) -> (String, String, String) {
    let raw_title_a = if app.pending_pkg_inputs_reset {
        String::new()
    } else {
        app.pkg_title_a_input.read(cx).value().to_string()
    };
    let raw_title_b = if app.pending_pkg_inputs_reset {
        String::new()
    } else {
        app.pkg_title_alt_input.read(cx).value().to_string()
    };
    let c_presets = title_c_presets(proj_title);
    let title_c = c_presets[draft.title_c_idx % c_presets.len()].clone();

    let display_title_a = if raw_title_a.trim().is_empty() {
        format!(
            "How I Built {} Locally in 11 Seconds",
            trim_title_topic(proj_title, 22)
        )
    } else {
        raw_title_a
    };
    let display_title_b = if raw_title_b.trim().is_empty() {
        format!(
            "{} vs Cloud Video Editors (Real Test)",
            trim_title_topic(proj_title, 22)
        )
    } else {
        raw_title_b
    };

    (display_title_a, display_title_b, title_c)
}

/// Builds the complete `YouTube` packaging markdown document shared by both
/// "Copy Markdown" and "Save Packaging Pack" (`deliverables/PACKAGING.md`).
pub fn build_full_packaging_markdown(
    proj_title: &str,
    draft: &PackagingDraft,
    display_title_a: &str,
    display_title_b: &str,
    title_c: &str,
    scenes: &[SceneCard],
    duration_ms: u64,
) -> String {
    let kicker = KICKER_PRESETS[draft.kicker_idx % KICKER_PRESETS.len()];
    let headline = HEADLINE_PRESETS[draft.headline_idx % HEADLINE_PRESETS.len()];

    let score_a = score_youtube_title(display_title_a, headline);
    let score_b = score_youtube_title(display_title_b, headline);
    let score_c = score_youtube_title(title_c, headline);

    let active_fav_title = match draft.favorite_slot {
        TitleSlot::A => display_title_a,
        TitleSlot::B => display_title_b,
        TitleSlot::C => title_c,
    };

    let chapters = build_and_validate_chapters(scenes, duration_ms);
    let all_tags = build_default_tags(proj_title, draft.style, &draft.bare_logos);
    let active_tag_list: Vec<String> = all_tags
        .iter()
        .filter(|t| !draft.disabled_tags.contains(*t))
        .cloned()
        .collect();
    let tag_report = evaluate_tags(&active_tag_list);

    let description_text = build_description_text(proj_title, active_fav_title, scenes, &chapters);
    let pinned_comment_text = build_pinned_comment(proj_title, draft.pinned_preset, &chapters);

    let bare_logos = if draft.bare_logos.is_empty() {
        "None".to_owned()
    } else {
        draft
            .bare_logos
            .iter()
            .copied()
            .map(LogoSlot::label)
            .collect::<Vec<_>>()
            .join(", ")
    };

    format!(
        "# YouTube Pro Packaging: {proj_title}\n\n\
         ## Thumbnail Brief\n\
         - Style Mode: {} ({})\n\
         - Portrait Plate: {} | Expression: {}\n\
         - Composition: {} | Text Position: {}\n\
         - Bare Logos: {bare_logos}\n\
         - Kicker: {kicker}\n\
         - Headline: {headline}\n\n\
         ## A/B/C Titles\n\
         - A{}: {display_title_a} ({}/100, {} chars)\n\
         - B{}: {display_title_b} ({}/100, {} chars)\n\
         - C{}: {title_c} ({}/100, {} chars)\n\n\
         ## Description\n\n{description_text}\n\n\
         ## Chapters\n{}\n\n\
         ## Tags ({}/500 chars)\n{}\n\n\
         ## Pinned Comment\n{pinned_comment_text}\n",
        draft.style.label(),
        draft.style.badge(),
        draft.portrait_plate.label(),
        draft.expression.label(),
        draft.composition.label(),
        draft.text_position.label(),
        if draft.favorite_slot == TitleSlot::A {
            " [FAV]"
        } else {
            ""
        },
        score_a.score,
        score_a.char_count,
        if draft.favorite_slot == TitleSlot::B {
            " [FAV]"
        } else {
            ""
        },
        score_b.score,
        score_b.char_count,
        if draft.favorite_slot == TitleSlot::C {
            " [FAV]"
        } else {
            ""
        },
        score_c.score,
        score_c.char_count,
        chapters.formatted_text,
        tag_report.total_chars,
        tag_report.joined,
    )
}

/// Builds the complete `YouTube` packaging markdown for the active app state and project slug.
pub fn build_full_packaging_markdown_for_app(
    app: &StudioApp,
    slug: &ProjectSlug,
    cx: &Context<StudioApp>,
) -> String {
    let slug_key = slug.to_string();
    let proj_title = app
        .projects
        .iter()
        .find(|pr| &pr.slug == slug)
        .map_or_else(|| "Active Film".to_owned(), |pr| pr.title.clone());
    let draft = read_draft(&slug_key);
    let (display_title_a, display_title_b, title_c) =
        resolve_display_titles(app, &proj_title, &draft, cx);
    let total_dur_ms = app.effective_total_duration_ms();
    build_full_packaging_markdown(
        &proj_title,
        &draft,
        &display_title_a,
        &display_title_b,
        &title_c,
        &app.scenes,
        total_dur_ms,
    )
}

pub fn render_packaging_tab(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let slug_key = app
        .selected_slug
        .as_ref()
        .map_or_else(|| "default".to_owned(), ToString::to_string);
    let proj_title = app
        .selected_slug
        .as_ref()
        .and_then(|s| app.projects.iter().find(|pr| &pr.slug == s))
        .map_or_else(|| "Active Film".to_owned(), |pr| pr.title.clone());

    let draft = read_draft(&slug_key);
    let kicker = KICKER_PRESETS[draft.kicker_idx % KICKER_PRESETS.len()];
    let headline = HEADLINE_PRESETS[draft.headline_idx % HEADLINE_PRESETS.len()];

    let (display_title_a, display_title_b, title_c) =
        resolve_display_titles(app, &proj_title, &draft, cx);

    let score_a = score_youtube_title(&display_title_a, headline);
    let score_b = score_youtube_title(&display_title_b, headline);
    let score_c = score_youtube_title(&title_c, headline);

    let active_fav_title = match draft.favorite_slot {
        TitleSlot::A => display_title_a.as_str(),
        TitleSlot::B => display_title_b.as_str(),
        TitleSlot::C => title_c.as_str(),
    };
    let qc = evaluate_thumbnail_qc(&draft, kicker, headline, active_fav_title);

    let total_dur_ms = app.effective_total_duration_ms();
    let duration_badge = format_youtube_duration(total_dur_ms);
    let chapters = build_and_validate_chapters(&app.scenes, total_dur_ms);

    let all_tags = build_default_tags(&proj_title, draft.style, &draft.bare_logos);
    let active_tag_list: Vec<String> = all_tags
        .iter()
        .filter(|t| !draft.disabled_tags.contains(*t))
        .cloned()
        .collect();
    let tag_report = evaluate_tags(&active_tag_list);

    let description_text =
        build_description_text(&proj_title, active_fav_title, &app.scenes, &chapters);
    let pinned_comment_text = build_pinned_comment(&proj_title, draft.pinned_preset, &chapters);

    let full_markdown_package = build_full_packaging_markdown(
        &proj_title,
        &draft,
        &display_title_a,
        &display_title_b,
        &title_c,
        &app.scenes,
        total_dur_ms,
    );

    let pixel_prompt = build_structured_specialist_brief(
        "/video-thumbnail Generate 3 production-ready thumbnail concepts and composite exact typography.",
        &proj_title,
        &draft,
        kicker,
        headline,
        (&display_title_a, &display_title_b, &title_c),
        &qc,
    );
    let lens_prompt = build_structured_specialist_brief(
        "Critique this YouTube packaging brief as a strict viewer at 360px phone scale and desktop Home Grid. Flag any clutter, weak contrast, title-thumbnail redundancy, or clickbait phrasing.",
        &proj_title,
        &draft,
        kicker,
        headline,
        (&display_title_a, &display_title_b, &title_c),
        &qc,
    );
    let jpeg_export_prompt = build_structured_specialist_brief(
        "/video-thumbnail Export the winning 4K composite as an upload-ready under 2 MB JPEG, verify 60px+ text-to-face gap, and save under deliverables/.",
        &proj_title,
        &draft,
        kicker,
        headline,
        (&display_title_a, &display_title_b, &title_c),
        &qc,
    );

    let copy_full_md = full_markdown_package.clone();

    let content = div()
        .p(px(24.0))
        .v_flex()
        .gap(px(18.0))
        .w_full()
        // Header row
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .w_full()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(20.0))
                                .font_semibold()
                                .text_color(p.text)
                                .truncate()
                                .child("YouTube Pro Packaging Studio"),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(format!(
                                    "{proj_title} · 4 thumbnail modes · A/B/C psychology · live feed preview"
                                )),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .flex_shrink_0()
                        .gap(px(8.0))
                        .child(
                            subtle_button("pkg-copy-full-md", p)
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_full_md.clone(),
                                    ));
                                    this.show_notice("Copied full YouTube packaging markdown");
                                    cx.notify();
                                }))
                                .child(icon_svg("icons/copy.svg", 13.0, p.text_secondary))
                                .child("Copy Markdown"),
                        )
                        .child(
                            primary_button("pkg-export-pack", p)
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.export_youtube_packaging_pack(cx);
                                }))
                                .child("Save Packaging Pack"),
                        ),
                ),
        )
        // 1. 4 Thumbnail Style Modes
        .child(render_style_modes_row(&slug_key, draft.style, p, cx))
        // 2. Thumbnail Brief & Composition Controls + Automated QC
        .child(render_thumbnail_brief_card(
            &slug_key,
            &draft,
            kicker,
            headline,
            &duration_badge,
            &qc,
            pixel_prompt,
            lens_prompt,
            jpeg_export_prompt,
            p,
            cx,
        ))
        // 3. A/B/C Title Psychology Scorer & Character-Limit Lint
        .child(render_title_scorer_card(
            app,
            &slug_key,
            &draft,
            (&display_title_a, &display_title_b, &title_c),
            (&score_a, &score_b, &score_c),
            p,
            cx,
        ))
        // 4. Live YouTube Feed Preview Switcher (Home Grid | Mobile x Dark | Light)
        .child(render_feed_preview_card(
            &slug_key,
            &draft,
            kicker,
            headline,
            (&display_title_a, &display_title_b, &title_c),
            &duration_badge,
            p,
            cx,
        ))
        // 5. Description, Auto-Chapters, Tags & Pinned Comment Builder
        .child(render_metadata_builder_card(
            &slug_key,
            &draft,
            &description_text,
            &chapters,
            &all_tags,
            &tag_report,
            &pinned_comment_text,
            total_dur_ms,
            app.scenes.len(),
            p,
            cx,
        ));

    scrollable_pane("packaging-main-scroll", content)
}

fn render_style_modes_row(
    slug_key: &str,
    active_style: ThumbnailStyleMode,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let is_dark = p.canvas.l < 0.5;
    let dot_ring: Hsla = if is_dark {
        rgba(0xff_ffff33).into()
    } else {
        rgba(0x00_000024).into()
    };

    div()
        .h_flex()
        .flex_wrap()
        .items_stretch()
        .w_full()
        .gap(px(10.0))
        .children(ThumbnailStyleMode::ALL.into_iter().map(|mode| {
            let is_active = mode == active_style;
            let slug_for_click = slug_key.to_owned();
            let swatch_bg: Hsla = match mode {
                ThumbnailStyleMode::LightStudioComposite => rgb(0xf3_f1ec).into(),
                ThumbnailStyleMode::ProofScreenshot => rgb(0x1b_212c).into(),
                ThumbnailStyleMode::DarkEditorial => rgb(0x11_1115).into(),
                ThumbnailStyleMode::CleanMinimal => rgb(0xee_ede9).into(),
            };
            card_surface(p)
                .id(SharedString::from(format!("pkg-style-{}", mode.id())))
                .min_w(px(165.0))
                .flex_1()
                .p(px(14.0))
                .v_flex()
                .justify_between()
                .gap(px(10.0))
                .cursor_pointer()
                .when(is_active, |el| {
                    el.bg(p.surface_elevated)
                        .border_color(p.primary.opacity(0.65))
                })
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(move |_this, _, _w, cx| {
                    mutate_draft(&slug_for_click, |d| {
                        d.style = mode;
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .v_flex()
                        .justify_start()
                        .gap(px(7.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .w_full()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(13.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child(mode.label()),
                                )
                                .child(
                                    div()
                                        .size(px(10.0))
                                        .rounded_full()
                                        .bg(swatch_bg)
                                        .border_1()
                                        .border_color(dot_ring)
                                        .flex_shrink_0(),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(17.0))
                                .text_color(p.text_secondary)
                                .child(mode.summary()),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_start()
                        .pt(px(2.0))
                        .child(if is_active {
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(7.5))
                                .py(px(2.5))
                                .rounded_full()
                                .bg(p.primary)
                                .text_size(px(10.5))
                                .font_medium()
                                .text_color(p.primary_fg)
                                .child(mode.badge())
                        } else {
                            quiet_meta_chip(mode.badge(), p)
                        }),
                )
        }))
}

fn render_live_thumbnail_preview(
    draft: &PackagingDraft,
    kicker: &str,
    headline: &str,
    duration_badge: &str,
    qc: &ThumbnailQcReport,
    p: Palette,
) -> Div {
    let (canvas_bg, headline_color, kicker_color, accent_color, bezel_border) = match draft.style {
        ThumbnailStyleMode::LightStudioComposite => (
            Hsla::from(rgb(0xf3_f1ec)),
            Hsla::from(rgb(0x14_171c)),
            Hsla::from(rgb(0x4b_5563)),
            Hsla::from(rgb(0xd9_4826)),
            Hsla::from(rgba(0x00_000024)),
        ),
        ThumbnailStyleMode::ProofScreenshot => (
            Hsla::from(rgb(0x16_1920)),
            Hsla::from(rgb(0xf4_f4f6)),
            Hsla::from(rgb(0x9c_a3af)),
            Hsla::from(rgb(0x34_d399)),
            Hsla::from(rgba(0xff_ffff1c)),
        ),
        ThumbnailStyleMode::DarkEditorial => (
            Hsla::from(rgb(0x11_1115)),
            Hsla::from(rgb(0xf5_f3ef)),
            Hsla::from(rgb(0xa1_a1aa)),
            Hsla::from(rgb(0xf5_b82e)),
            Hsla::from(rgba(0xff_ffff1f)),
        ),
        ThumbnailStyleMode::CleanMinimal => (
            Hsla::from(rgb(0xf0_efea)),
            Hsla::from(rgb(0x11_1317)),
            Hsla::from(rgb(0x52_5866)),
            Hsla::from(rgb(0x25_63eb)),
            Hsla::from(rgba(0x00_00001c)),
        ),
    };

    let text_align_right = draft.text_position == TextPosition::Right;
    let text_align_top = draft.text_position == TextPosition::TopLeft;
    let show_proof_card = draft.style == ThumbnailStyleMode::ProofScreenshot
        || draft.portrait_plate == PortraitPlate::ScreenProofOnly
        || draft.composition == CompositionLayout::SplitProof;
    let show_portrait_block = draft.portrait_plate.has_face();
    let duration_label = if duration_badge == "0:01" || duration_badge.is_empty() {
        "12:34"
    } else {
        duration_badge
    };
    let safe_zone_border = if qc.duration_safe_zone_ok {
        headline_color.opacity(0.28)
    } else {
        p.dot_amber.opacity(0.85)
    };
    let safe_zone_bg = if qc.duration_safe_zone_ok {
        transparent_black()
    } else {
        p.dot_amber.opacity(0.14)
    };

    let text_block = div()
        .v_flex()
        .gap(px(5.0))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(10.5))
                .font_medium()
                .text_color(kicker_color)
                .truncate()
                .child(kicker.to_owned()),
        )
        .child(
            div()
                .font_family(DISPLAY_FONT)
                .text_size(px(21.0))
                .line_height(px(23.0))
                .font_semibold()
                .text_color(headline_color)
                .child(headline.to_owned()),
        )
        .child(div().w(px(36.0)).h(px(3.0)).rounded_full().bg(accent_color))
        .when(!draft.bare_logos.is_empty(), |el| {
            el.child(
                div()
                    .h_flex()
                    .gap(px(4.0))
                    .pt(px(3.0))
                    .children(draft.bare_logos.iter().take(3).map(|logo| {
                        div()
                            .px(px(5.5))
                            .py(px(1.5))
                            .rounded(px(4.0))
                            .bg(headline_color.opacity(0.10))
                            .font_family(MONO_FONT)
                            .text_size(px(9.0))
                            .font_semibold()
                            .text_color(headline_color)
                            .child(logo.short_tag())
                    })),
            )
        });

    let plate_tag = match draft.portrait_plate {
        PortraitPlate::DanielStudioA => "Studio A",
        PortraitPlate::DanielStudioB => "Studio B",
        PortraitPlate::ScreenProofOnly => "Proof",
        PortraitPlate::None => "None",
    };

    let subject_side: AnyElement = if show_proof_card {
        div()
            .w(px(110.0))
            .flex_shrink_0()
            .p(px(8.0))
            .rounded(px(9.0))
            .bg(rgb(0x1e_232d))
            .border_1()
            .border_color(accent_color.opacity(0.75))
            .v_flex()
            .gap(px(4.0))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(8.5))
                    .text_color(rgb(0x9c_a3af))
                    .child("REAL PROOF"),
            )
            .child(
                div()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(15.0))
                    .font_semibold()
                    .text_color(accent_color)
                    .child("98 / 100"),
            )
            .child(
                div()
                    .w_full()
                    .h(px(4.0))
                    .rounded_full()
                    .bg(rgba(0xff_ffff1c))
                    .child(div().w(relative(0.88)).h_full().rounded_full().bg(accent_color)),
            )
            .into_any_element()
    } else if show_portrait_block {
        div()
            .w(px(92.0))
            .h(px(124.0))
            .flex_shrink_0()
            .rounded(px(10.0))
            .bg(headline_color.opacity(0.09))
            .border_1()
            .border_color(headline_color.opacity(0.18))
            .v_flex()
            .items_center()
            .justify_center()
            .gap(px(5.0))
            .child(
                div()
                    .size(px(38.0))
                    .rounded_full()
                    .bg(headline_color.opacity(0.16))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.5))
                    .font_semibold()
                    .text_color(headline_color)
                    .child("DA"),
            )
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(8.5))
                    .text_color(headline_color.opacity(0.75))
                    .child(plate_tag),
            )
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(8.5))
                    .text_color(kicker_color)
                    .child(draft.expression.label()),
            )
            .into_any_element()
    } else {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(headline_color.opacity(0.07))
            .font_family(MONO_FONT)
            .text_size(px(9.0))
            .text_color(kicker_color)
            .child("Clean space")
            .into_any_element()
    };

    let stage_row = div()
        .size_full()
        .px(px(16.0))
        .py(px(14.0))
        .h_flex()
        .when(text_align_top, Styled::items_start)
        .when(!text_align_top, Styled::items_center)
        .justify_between()
        .gap(px(12.0));
    let stage_row = if text_align_right {
        stage_row.child(subject_side).child(text_block)
    } else {
        stage_row.child(text_block).child(subject_side)
    };

    div()
        .w_full()
        .p(px(10.0))
        .rounded(px(12.0))
        .bg(p.well)
        .border_1()
        .border_color(p.hairline_strong)
        .v_flex()
        .gap(px(8.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(control_group_label("Live 16:9 Composite Preview", p))
                .child(quiet_meta_chip(
                    format!("{} · Slot {}", draft.style.label(), draft.favorite_slot.label()),
                    p,
                )),
        )
        .child(
            div()
                .w_full()
                .h(px(230.0))
                .rounded(px(10.0))
                .overflow_hidden()
                .relative()
                .bg(canvas_bg)
                .border_1()
                .border_color(bezel_border)
                .shadow_sm()
                .child(stage_row)
                // YouTube bottom-right duration safe-zone outline + pill
                .child(
                    div()
                        .absolute()
                        .bottom(px(7.0))
                        .right(px(7.0))
                        .p(px(3.0))
                        .rounded(px(6.0))
                        .bg(safe_zone_bg)
                        .border_1()
                        .border_color(safe_zone_border)
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(rgba(0x00_0000de))
                                .font_family(MONO_FONT)
                                .text_size(px(10.0))
                                .font_semibold()
                                .text_color(rgb(0xff_ffff))
                                .child(duration_label.to_owned()),
                        ),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_thumbnail_brief_card(
    slug_key: &str,
    draft: &PackagingDraft,
    kicker: &str,
    headline: &str,
    duration_badge: &str,
    qc: &ThumbnailQcReport,
    pixel_prompt: String,
    lens_prompt: String,
    jpeg_export_prompt: String,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let kicker_len = kicker.chars().count();
    let headline_words = headline.split_whitespace().count();
    let headline_len = headline.chars().count();

    let slug_kicker = slug_key.to_owned();
    let slug_headline = slug_key.to_owned();

    card_surface(p)
        .w_full()
        .p(px(16.0))
        .v_flex()
        .gap(px(14.0))
        // Card header + specialist actions
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .v_flex()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_semibold()
                                .text_color(p.text)
                                .truncate()
                                .child("Thumbnail Brief & Automated QC"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(format!(
                                    "Active mode: {} · headline complements title, never repeats verbatim",
                                    draft.style.label()
                                )),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .max_w_full()
                        .gap(px(8.0))
                        .child(
                            subtle_button("pkg-critique-lens", p)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.new_conv_project = this.selected_slug.clone();
                                    this.start_chat_with_specialist(
                                        AgentId::new("lens"),
                                        Some(lens_prompt.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icon_svg("icons/eye.svg", 13.0, p.text_secondary))
                                .child("Critique with Lens"),
                        )
                        .child(
                            subtle_button("pkg-jpeg-export", p)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.new_conv_project = this.selected_slug.clone();
                                    this.start_chat_with_specialist(
                                        AgentId::new("screen-editor"),
                                        Some(jpeg_export_prompt.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icon_svg("icons/download.svg", 13.0, p.text_secondary))
                                .child("Under 2 MB JPEG"),
                        )
                        .child(
                            primary_button("pkg-generate-pixel", p)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.new_conv_project = this.selected_slug.clone();
                                    this.start_chat_with_specialist(
                                        AgentId::new("screen-editor"),
                                        Some(pixel_prompt.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icon_svg("icons/sparkles.svg", 13.0, p.primary_fg))
                                .child("Generate with Pixel"),
                        ),
                ),
        )
        // Automated QC strip
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .gap(px(8.0))
                .p(px(10.0))
                .rounded(px(10.0))
                .bg(p.well)
                .child(quiet_dot_badge(
                    format!("360px 4s glance: {}", qc.phone_glance_detail),
                    if qc.phone_glance_ok {
                        p.dot_green
                    } else {
                        p.dot_amber
                    },
                    p,
                ))
                .child(quiet_dot_badge(
                    format!("Text-face gap: {}", qc.text_face_gap_detail),
                    if qc.text_face_gap_ok {
                        p.dot_green
                    } else {
                        p.dot_rose
                    },
                    p,
                ))
                .child(quiet_dot_badge(
                    format!("Duration zone: {}", qc.duration_safe_zone_detail),
                    if qc.duration_safe_zone_ok {
                        p.dot_green
                    } else {
                        p.dot_amber
                    },
                    p,
                ))
                .child(quiet_dot_badge(
                    format!("Complement: {}", qc.complement_detail),
                    if qc.complement_ok {
                        p.dot_green
                    } else {
                        p.dot_rose
                    },
                    p,
                ))
                .child(quiet_dot_badge(
                    format!("Refs: {}", qc.rights_cleared_detail),
                    if qc.rights_cleared_ok {
                        p.dot_green
                    } else {
                        p.dot_amber
                    },
                    p,
                )),
        )
        // Two-column controls grid (top-aligned to eliminate empty space above left controls)
        .child(
            div()
                .h_flex()
                .items_start()
                .w_full()
                .gap(px(14.0))
                // Left column: Live 16:9 Preview, Portrait Plate, Expression, Composition, Text Position
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(10.0))
                        .child(render_live_thumbnail_preview(
                            draft,
                            kicker,
                            headline,
                            duration_badge,
                            qc,
                            p,
                        ))
                        .child(control_group_label("Approved Portrait Plate", p))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(PortraitPlate::ALL.into_iter().map(|plate| {
                                    let active = draft.portrait_plate == plate;
                                    let slug_c = slug_key.to_owned();
                                    pill_toggle(
                                        format!("pkg-plate-{}", plate.label()),
                                        plate.label(),
                                        active,
                                        p,
                                    )
                                    .on_click(cx.listener(move |_this, _, _w, cx| {
                                        mutate_draft(&slug_c, |d| d.portrait_plate = plate);
                                        cx.notify();
                                    }))
                                })),
                        )
                        .child(control_group_label("Expression / Pose", p))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(ExpressionPose::ALL.into_iter().map(|pose| {
                                    let active = draft.expression == pose;
                                    let slug_c = slug_key.to_owned();
                                    pill_toggle(
                                        format!("pkg-pose-{}", pose.label()),
                                        pose.label(),
                                        active,
                                        p,
                                    )
                                    .on_click(cx.listener(move |_this, _, _w, cx| {
                                        mutate_draft(&slug_c, |d| d.expression = pose);
                                        cx.notify();
                                    }))
                                })),
                        )
                        .child(control_group_label("Composition", p))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(CompositionLayout::ALL.into_iter().map(|comp| {
                                    let active = draft.composition == comp;
                                    let slug_c = slug_key.to_owned();
                                    pill_toggle(
                                        format!("pkg-comp-{}", comp.label()),
                                        comp.label(),
                                        active,
                                        p,
                                    )
                                    .on_click(cx.listener(move |_this, _, _w, cx| {
                                        mutate_draft(&slug_c, |d| d.composition = comp);
                                        cx.notify();
                                    }))
                                })),
                        )
                        .child(control_group_label("Text Position", p))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(TextPosition::ALL.into_iter().map(|pos| {
                                    let active = draft.text_position == pos;
                                    let slug_c = slug_key.to_owned();
                                    pill_toggle(
                                        format!("pkg-tpos-{}", pos.label()),
                                        pos.label(),
                                        active,
                                        p,
                                    )
                                    .on_click(cx.listener(move |_this, _, _w, cx| {
                                        mutate_draft(&slug_c, |d| d.text_position = pos);
                                        cx.notify();
                                    }))
                                })),
                        ),
                )
                // Right column: Kicker, Headline, Bare Logos (max 3), Reference Slots (max 3)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(10.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(control_group_label("Kicker (max 80 chars)", p))
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(if kicker_len > 80 {
                                            p.dot_rose
                                        } else {
                                            p.text_muted
                                        })
                                        .child(format!("{kicker_len}/80")),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(9.0))
                                .bg(p.well)
                                .border_1()
                                .border_color(p.hairline)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.5))
                                        .text_color(p.text_secondary)
                                        .truncate()
                                        .child(kicker.to_owned()),
                                )
                                .child(
                                    subtle_button("pkg-cycle-kicker", p)
                                        .py(px(3.0))
                                        .px(px(8.0))
                                        .on_click(cx.listener(move |_this, _, _w, cx| {
                                            mutate_draft(&slug_kicker, |d| {
                                                d.kicker_idx =
                                                    (d.kicker_idx + 1) % KICKER_PRESETS.len();
                                            });
                                            cx.notify();
                                        }))
                                        .child("Next preset"),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(control_group_label("Headline (1-4 words, max 40 chars)", p))
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(if headline_words > 4 || headline_len > 40 {
                                            p.dot_amber
                                        } else {
                                            p.text_muted
                                        })
                                        .child(format!("{headline_words}w · {headline_len}/40")),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(9.0))
                                .bg(p.well)
                                .border_1()
                                .border_color(p.hairline)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .font_family(DISPLAY_FONT)
                                        .text_size(px(13.5))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child(headline.to_owned()),
                                )
                                .child(
                                    subtle_button("pkg-cycle-headline", p)
                                        .py(px(3.0))
                                        .px(px(8.0))
                                        .on_click(cx.listener(move |_this, _, _w, cx| {
                                            mutate_draft(&slug_headline, |d| {
                                                d.headline_idx =
                                                    (d.headline_idx + 1) % HEADLINE_PRESETS.len();
                                            });
                                            cx.notify();
                                        }))
                                        .child("Next preset"),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(control_group_label("Bare Logo Slots (max 3)", p))
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(p.text_muted)
                                        .child(format!("{}/3 selected", draft.bare_logos.len())),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(LogoSlot::ALL.into_iter().map(|logo| {
                                    let active = draft.bare_logos.contains(&logo);
                                    let slug_c = slug_key.to_owned();
                                    pill_toggle(
                                        format!("pkg-logo-{}", logo.label()),
                                        logo.label(),
                                        active,
                                        p,
                                    )
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        let mut rejected = false;
                                        mutate_draft(&slug_c, |d| {
                                            if let Some(pos) =
                                                d.bare_logos.iter().position(|&l| l == logo)
                                            {
                                                d.bare_logos.remove(pos);
                                            } else if d.bare_logos.len() < 3 {
                                                d.bare_logos.push(logo);
                                            } else {
                                                rejected = true;
                                            }
                                        });
                                        if rejected {
                                            this.show_notice("Max 3 bare logos per thumbnail");
                                        }
                                        cx.notify();
                                    }))
                                })),
                        )
                        .child(control_group_label(
                            "Reference Image Slots (max 3, role + rights)",
                            p,
                        ))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(6.0))
                                .children(draft.ref_slots.iter().enumerate().map(|(idx, slot)| {
                                    let slug_toggle = slug_key.to_owned();
                                    let slug_role = slug_key.to_owned();
                                    let slug_rights = slug_key.to_owned();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .bg(if slot.active {
                                            p.surface_elevated
                                        } else {
                                            p.well
                                        })
                                        .border_1()
                                        .border_color(p.hairline)
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "pkg-ref-active-{idx}"
                                                )))
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .flex_1()
                                                .min_w_0()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |_this, _, _w, cx| {
                                                    mutate_draft(&slug_toggle, |d| {
                                                        d.ref_slots[idx].active =
                                                            !d.ref_slots[idx].active;
                                                    });
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .size(px(7.0))
                                                        .rounded_full()
                                                        .bg(if slot.active {
                                                            p.dot_green
                                                        } else {
                                                            p.text_muted.opacity(0.4)
                                                        })
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(if slot.active {
                                                            p.text
                                                        } else {
                                                            p.text_muted
                                                        })
                                                        .truncate()
                                                        .child(format!(
                                                            "Slot {}: {}",
                                                            idx + 1,
                                                            slot.label
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .flex_shrink_0()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "pkg-ref-role-{idx}"
                                                        )))
                                                        .flex_shrink_0()
                                                        .rounded(px(6.0))
                                                        .cursor_pointer()
                                                        .hover(move |s| s.bg(p.surface_hover))
                                                        .on_click(cx.listener(
                                                            move |_this, _, _w, cx| {
                                                                mutate_draft(&slug_role, |d| {
                                                                    d.ref_slots[idx].role = d
                                                                        .ref_slots[idx]
                                                                        .role
                                                                        .next();
                                                                });
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(quiet_meta_chip(
                                                            slot.role.label(),
                                                            p,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "pkg-ref-rights-{idx}"
                                                        )))
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .px(px(8.5))
                                                        .py(px(3.5))
                                                        .rounded(px(7.0))
                                                        .cursor_pointer()
                                                        .border_1()
                                                        .border_color(if slot.rights_cleared {
                                                            p.hairline_strong
                                                        } else {
                                                            p.dot_amber.opacity(0.70)
                                                        })
                                                        .bg(if slot.rights_cleared {
                                                            p.surface_active
                                                        } else {
                                                            p.dot_amber.opacity(0.12)
                                                        })
                                                        .text_size(px(11.0))
                                                        .font_medium()
                                                        .text_color(if slot.rights_cleared {
                                                            p.text
                                                        } else {
                                                            p.warning_text
                                                        })
                                                        .hover(move |s| s.bg(p.surface_hover))
                                                        .on_click(cx.listener(
                                                            move |_this, _, _w, cx| {
                                                                mutate_draft(&slug_rights, |d| {
                                                                    d.ref_slots[idx]
                                                                        .rights_cleared =
                                                                        !d.ref_slots[idx]
                                                                            .rights_cleared;
                                                                });
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(if slot.rights_cleared {
                                                            "Rights OK"
                                                        } else {
                                                            "Needs rights"
                                                        }),
                                                ),
                                        )
                                })),
                        ),
                ),
        )
}

#[derive(IntoElement)]
struct TitleInput {
    input: Entity<gpui_kit::component::input::InputState>,
    preview: String,
}

impl RenderOnce for TitleInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.input.read(cx);
        if state.value().trim().is_empty()
            && state.presentation().placeholder().as_ref() != self.preview.as_str()
        {
            self.input.update(cx, |state, cx| {
                state.set_placeholder(self.preview, window, cx);
            });
        }
        Input::new(&self.input).appearance(false)
    }
}

fn render_title_scorer_card(
    app: &StudioApp,
    slug_key: &str,
    draft: &PackagingDraft,
    titles: (&str, &str, &str),
    scores: (&TitleScoreReport, &TitleScoreReport, &TitleScoreReport),
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let slug_fav_a = slug_key.to_owned();
    let slug_fav_b = slug_key.to_owned();
    let slug_fav_c = slug_key.to_owned();
    let slug_cycle_c = slug_key.to_owned();
    let title_c_for_promote = titles.2.to_owned();

    card_surface(p)
        .w_full()
        .p(px(16.0))
        .v_flex()
        .gap(px(12.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_semibold()
                                .text_color(p.text)
                                .truncate()
                                .child("A/B/C Title Psychology Scorer & Fold Lint"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child("Target max 60 chars for mobile fold · flags clickbait slop & over 65% thumbnail repetition"),
                        ),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(11.0))
                        .text_color(p.text_muted)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child(format!("Favorite: Slot {}", draft.favorite_slot.label())),
                ),
        )
        // Slot A (Primary editable input)
        .child(render_title_slot_row(
            "A",
            "Primary / Outcome",
            draft.favorite_slot == TitleSlot::A,
            scores.0,
            div()
                .flex_1()
                .min_w_0()
                .child(TitleInput { input: app.pkg_title_a_input.clone(), preview: titles.0.to_owned() })
                .into_any_element(),
            None,
            p,
            cx.listener(move |_this, _, _w, cx| {
                mutate_draft(&slug_fav_a, |d| d.favorite_slot = TitleSlot::A);
                cx.notify();
            }),
        ))
        // Slot B (Contrast / Benchmark editable input)
        .child(render_title_slot_row(
            "B",
            "Contrast / Benchmark",
            draft.favorite_slot == TitleSlot::B,
            scores.1,
            div()
                .flex_1()
                .min_w_0()
                .child(TitleInput { input: app.pkg_title_alt_input.clone(), preview: titles.1.to_owned() })
                .into_any_element(),
            None,
            p,
            cx.listener(move |_this, _, _w, cx| {
                mutate_draft(&slug_fav_b, |d| d.favorite_slot = TitleSlot::B);
                cx.notify();
            }),
        ))
        // Slot C (Curiosity / Artifact + Turn with preset cycler & promote to A)
        .child(render_title_slot_row(
            "C",
            "Curiosity / Artifact + Turn",
            draft.favorite_slot == TitleSlot::C,
            scores.2,
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .text_color(p.text)
                .truncate()
                .child(titles.2.to_owned())
                .into_any_element(),
            Some(
                div()
                    .h_flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .child(
                        subtle_button("pkg-title-c-next", p)
                            .py(px(3.0))
                            .px(px(8.0))
                            .on_click(cx.listener(move |_this, _, _w, cx| {
                                mutate_draft(&slug_cycle_c, |d| {
                                    d.title_c_idx = (d.title_c_idx + 1) % 4;
                                });
                                cx.notify();
                            }))
                            .child("Next angle"),
                    )
                    .child(
                        subtle_button("pkg-title-c-promote", p)
                            .py(px(3.0))
                            .px(px(8.0))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let promoted = title_c_for_promote.clone();
                                this.pkg_title_a_input.update(cx, |st, cx| {
                                    st.set_value(promoted, window, cx);
                                });
                                this.show_notice("Copied Slot C into Title A");
                                cx.notify();
                            }))
                            .child("Use as A"),
                    )
                    .into_any_element(),
            ),
            p,
            cx.listener(move |_this, _, _w, cx| {
                mutate_draft(&slug_fav_c, |d| d.favorite_slot = TitleSlot::C);
                cx.notify();
            }),
        ))
}

fn title_subtitle(subtitle: &str, angle: TitleAngle) -> String {
    if subtitle.contains(angle.label()) {
        subtitle.to_owned()
    } else {
        format!("{subtitle} · {}", angle.label())
    }
}

#[core::prelude::v1::test]
fn view_regression_title_subtitle() {
    assert_eq!(title_subtitle("Contrast / Benchmark", TitleAngle::ContrastBenchmark), "Contrast / Benchmark");
    assert_eq!(title_subtitle("Curiosity / Artifact + Turn", TitleAngle::ArtifactTurn), "Curiosity / Artifact + Turn");
    assert_eq!(title_subtitle("Primary / Outcome", TitleAngle::Neutral), "Primary / Outcome · Informational");
}

#[allow(clippy::too_many_arguments)]
fn render_title_slot_row(
    slot_code: &'static str,
    subtitle: &'static str,
    is_fav: bool,
    report: &TitleScoreReport,
    input_el: AnyElement,
    extra_actions: Option<AnyElement>,
    p: Palette,
    on_fav: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let len_color = match report.length_status {
        TitleLengthStatus::Optimal => p.dot_green,
        TitleLengthStatus::LongWarn | TitleLengthStatus::Empty => p.dot_amber,
        TitleLengthStatus::HardFail => p.dot_rose,
    };

    div()
        .v_flex()
        .gap(px(6.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(p.well)
        .border_1()
        .border_color(if is_fav {
            p.primary.opacity(0.45)
        } else {
            p.hairline
        })
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(8.0))
                .w_full()
                .child(
                    div()
                        .id(SharedString::from(format!("pkg-fav-{slot_code}")))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .when(is_fav, |el| {
                            el.bg(p.primary)
                                .border_1()
                                .border_color(p.hairline_strong)
                                .text_color(p.primary_fg)
                        })
                        .when(!is_fav, |el| {
                            el.bg(transparent_black())
                                .text_color(p.text_secondary)
                                .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
                        })
                        .font_family(MONO_FONT)
                        .text_size(px(11.0))
                        .font_semibold()
                        .on_click(on_fav)
                        .child(if is_fav {
                            format!("{slot_code} · FAV")
                        } else {
                            slot_code.to_owned()
                        }),
                )
                .child(input_el)
                .when_some(extra_actions, ParentElement::child)
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(11.0))
                        .text_color(len_color)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child(format!("{}/60", report.char_count)),
                )
                .child(quiet_dot_badge(
                    format!("{}/100", report.score),
                    score_dot_color(report.score, p),
                    p,
                )),
        )
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.text_muted)
                        .child(title_subtitle(subtitle, report.angle)),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(if report.verbatim_warning {
                            p.dot_rose
                        } else {
                            p.text_muted
                        })
                        .child(format!(
                            "Thumb overlap: {}%{}",
                            report.overlap_pct,
                            if report.verbatim_warning {
                                " (too repetitive)"
                            } else {
                                ""
                            }
                        )),
                )
                .children(report.clickbait_flags.iter().map(|flag| {
                    quiet_dot_badge(flag.clone(), p.dot_rose, p)
                }))
                .children(report.notes.iter().map(|note| {
                    quiet_dot_badge(note.clone(), p.dot_amber, p)
                })),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_feed_preview_card(
    slug_key: &str,
    draft: &PackagingDraft,
    kicker: &str,
    headline: &str,
    titles: (&str, &str, &str),
    duration_badge: &str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let yt_dark = draft.feed_theme == FeedPreviewTheme::Dark;
    let feed_bg: Hsla = if yt_dark {
        rgb(0x0f_0f0f).into()
    } else {
        rgb(0xff_ffff).into()
    };
    let feed_title_color: Hsla = if yt_dark {
        rgb(0xf1_f1f1).into()
    } else {
        rgb(0x0f_0f0f).into()
    };
    let feed_meta_color: Hsla = if yt_dark {
        rgb(0xaa_aaaa).into()
    } else {
        rgb(0x60_6060).into()
    };
    let feed_border: Hsla = if yt_dark {
        rgba(0xff_ffff14).into()
    } else {
        rgb(0xe5_e7eb).into()
    };

    let slug_home = slug_key.to_owned();
    let slug_mobile = slug_key.to_owned();
    let slug_dark = slug_key.to_owned();
    let slug_light = slug_key.to_owned();

    let variants = [
        (TitleSlot::A, titles.0, draft.favorite_slot == TitleSlot::A),
        (TitleSlot::B, titles.1, draft.favorite_slot == TitleSlot::B),
        (TitleSlot::C, titles.2, draft.favorite_slot == TitleSlot::C),
    ];

    let feed_body: AnyElement = match draft.feed_mode {
        FeedPreviewMode::HomeGrid => div()
            .h_flex()
            .w_full()
            .gap(px(14.0))
            .children(variants.into_iter().map(|(slot, title, is_fav)| {
                render_youtube_feed_card(
                    slot,
                    title,
                    is_fav,
                    draft,
                    kicker,
                    headline,
                    duration_badge,
                    154.0,
                    feed_title_color,
                    feed_meta_color,
                )
                .flex_1()
                .min_w_0()
            }))
            .into_any_element(),
        FeedPreviewMode::Mobile => {
            let active_variant = variants
                .into_iter()
                .find(|(s, _, _)| *s == draft.mobile_variant)
                .unwrap_or((TitleSlot::A, titles.0, true));
            div()
                .v_flex()
                .w_full()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .children([TitleSlot::A, TitleSlot::B, TitleSlot::C].into_iter().map(
                            |slot| {
                                let slug_m = slug_key.to_owned();
                                pill_toggle(
                                    format!("pkg-mobile-var-{}", slot.label()),
                                    format!("Variant {}", slot.label()),
                                    draft.mobile_variant == slot,
                                    p,
                                )
                                .on_click(cx.listener(move |_this, _, _w, cx| {
                                    mutate_draft(&slug_m, |d| d.mobile_variant = slot);
                                    cx.notify();
                                }))
                            },
                        )),
                )
                .child(
                    div()
                        .w(px(360.0))
                        .p(px(10.0))
                        .rounded(px(16.0))
                        .bg(feed_bg)
                        .border_1()
                        .border_color(feed_border)
                        .shadow_sm()
                        .v_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .px(px(4.0))
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(10.0))
                                        .text_color(feed_meta_color)
                                        .child("360px Mobile Phone Glance Test (4s)"),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(10.0))
                                        .text_color(feed_meta_color)
                                        .child("16:9"),
                                ),
                        )
                        .child(render_youtube_feed_card(
                            active_variant.0,
                            active_variant.1,
                            active_variant.2,
                            draft,
                            kicker,
                            headline,
                            duration_badge,
                            191.0,
                            feed_title_color,
                            feed_meta_color,
                        )),
                )
                .into_any_element()
        }
    };

    card_surface(p)
        .w_full()
        .p(px(16.0))
        .v_flex()
        .gap(px(12.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_semibold()
                                .text_color(p.text)
                                .truncate()
                                .child("Live YouTube Feed Preview"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child("Check thumbnail + title pairing side by side on YouTube Dark & Light surfaces"),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .flex_shrink_0()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.0))
                                .p(px(3.0))
                                .rounded(px(9.0))
                                .bg(p.well)
                                .child(
                                    pill_toggle(
                                        "pkg-feed-home",
                                        "Home Grid",
                                        draft.feed_mode == FeedPreviewMode::HomeGrid,
                                        p,
                                    )
                                    .on_click(cx.listener(move |_this, _, _w, cx| {
                                        mutate_draft(&slug_home, |d| {
                                            d.feed_mode = FeedPreviewMode::HomeGrid;
                                        });
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    pill_toggle(
                                        "pkg-feed-mobile",
                                        "Mobile 360px",
                                        draft.feed_mode == FeedPreviewMode::Mobile,
                                        p,
                                    )
                                    .on_click(cx.listener(move |_this, _, _w, cx| {
                                        mutate_draft(&slug_mobile, |d| {
                                            d.feed_mode = FeedPreviewMode::Mobile;
                                        });
                                        cx.notify();
                                    })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.0))
                                .p(px(3.0))
                                .rounded(px(9.0))
                                .bg(p.well)
                                .child(
                                    pill_toggle(
                                        "pkg-feed-dark",
                                        "Dark",
                                        draft.feed_theme == FeedPreviewTheme::Dark,
                                        p,
                                    )
                                    .on_click(cx.listener(move |_this, _, _w, cx| {
                                        mutate_draft(&slug_dark, |d| {
                                            d.feed_theme = FeedPreviewTheme::Dark;
                                        });
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    pill_toggle(
                                        "pkg-feed-light",
                                        "Light",
                                        draft.feed_theme == FeedPreviewTheme::Light,
                                        p,
                                    )
                                    .on_click(cx.listener(move |_this, _, _w, cx| {
                                        mutate_draft(&slug_light, |d| {
                                            d.feed_theme = FeedPreviewTheme::Light;
                                        });
                                        cx.notify();
                                    })),
                                ),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .p(px(16.0))
                .rounded(px(12.0))
                .bg(feed_bg)
                .border_1()
                .border_color(feed_border)
                .child(feed_body),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_youtube_feed_card(
    slot: TitleSlot,
    title: &str,
    is_fav: bool,
    draft: &PackagingDraft,
    kicker: &str,
    headline: &str,
    duration_badge: &str,
    thumb_height_px: f32,
    title_color: Hsla,
    meta_color: Hsla,
) -> Div {
    let (canvas_bg, headline_color, kicker_color, accent_color) = match draft.style {
        ThumbnailStyleMode::LightStudioComposite => (
            Hsla::from(rgb(0xf3_f1ec)),
            Hsla::from(rgb(0x14_171c)),
            Hsla::from(rgb(0x4b_5563)),
            Hsla::from(rgb(0xd9_4826)),
        ),
        ThumbnailStyleMode::ProofScreenshot => (
            Hsla::from(rgb(0x16_1920)),
            Hsla::from(rgb(0xf4_f4f6)),
            Hsla::from(rgb(0x9c_a3af)),
            Hsla::from(rgb(0x34_d399)),
        ),
        ThumbnailStyleMode::DarkEditorial => (
            Hsla::from(rgb(0x0d_0e12)),
            Hsla::from(rgb(0xf5_f3ef)),
            Hsla::from(rgb(0xa1_a1aa)),
            Hsla::from(rgb(0xf5_b82e)),
        ),
        ThumbnailStyleMode::CleanMinimal => (
            Hsla::from(rgb(0xe8_e5de)),
            Hsla::from(rgb(0x11_1317)),
            Hsla::from(rgb(0x52_5866)),
            Hsla::from(rgb(0x25_63eb)),
        ),
    };

    let variant_headline = match slot {
        TitleSlot::A => headline.to_owned(),
        TitleSlot::B => HEADLINE_PRESETS[(draft.headline_idx + 1) % HEADLINE_PRESETS.len()].to_owned(),
        TitleSlot::C => HEADLINE_PRESETS[(draft.headline_idx + 2) % HEADLINE_PRESETS.len()].to_owned(),
    };

    let text_align_right = draft.text_position == TextPosition::Right;
    let show_portrait_block = draft.portrait_plate.has_face();
    let show_proof_card = draft.style == ThumbnailStyleMode::ProofScreenshot
        || draft.portrait_plate == PortraitPlate::ScreenProofOnly
        || draft.composition == CompositionLayout::SplitProof;

    let text_block = div()
        .v_flex()
        .gap(px(4.0))
        .max_w(px(195.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_medium()
                .text_color(kicker_color)
                .truncate()
                .child(kicker.to_owned()),
        )
        .child(
            div()
                .font_family(DISPLAY_FONT)
                .text_size(px(19.0))
                .line_height(px(21.0))
                .font_semibold()
                .text_color(headline_color)
                .child(variant_headline),
        )
        .child(div().w(px(34.0)).h(px(3.0)).rounded_full().bg(accent_color))
        .when(!draft.bare_logos.is_empty(), |el| {
            el.child(
                div()
                    .h_flex()
                    .gap(px(4.0))
                    .pt(px(3.0))
                    .children(draft.bare_logos.iter().take(3).map(|logo| {
                        div()
                            .px(px(5.0))
                            .py(px(1.5))
                            .rounded(px(4.0))
                            .bg(headline_color.opacity(0.10))
                            .font_family(MONO_FONT)
                            .text_size(px(9.0))
                            .font_semibold()
                            .text_color(headline_color)
                            .child(logo.short_tag())
                    })),
            )
        });

    let visual_side = if show_proof_card {
        div()
            .w(px(104.0))
            .p(px(7.0))
            .rounded(px(8.0))
            .bg(rgb(0x1e_232d))
            .border_1()
            .border_color(accent_color.opacity(0.75))
            .v_flex()
            .gap(px(4.0))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(8.5))
                    .text_color(rgb(0x9c_a3af))
                    .child("REAL PROOF"),
            )
            .child(
                div()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(14.0))
                    .font_semibold()
                    .text_color(accent_color)
                    .child("98 / 100"),
            )
            .child(
                div()
                    .w_full()
                    .h(px(4.0))
                    .rounded_full()
                    .bg(rgba(0xff_ffff1c))
                    .child(div().w(relative(0.86)).h_full().rounded_full().bg(accent_color)),
            )
            .into_any_element()
    } else if show_portrait_block {
        div()
            .w(px(86.0))
            .h(px(108.0))
            .rounded(px(10.0))
            .bg(headline_color.opacity(0.10))
            .border_1()
            .border_color(headline_color.opacity(0.18))
            .v_flex()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .child(
                div()
                    .size(px(34.0))
                    .rounded_full()
                    .bg(headline_color.opacity(0.18))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .font_semibold()
                    .text_color(headline_color)
                    .child("DA"),
            )
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(8.5))
                    .text_color(kicker_color)
                    .child(draft.expression.label()),
            )
            .into_any_element()
    } else {
        div().w(px(12.0)).into_any_element()
    };

    let thumb_row = div()
        .size_full()
        .px(px(14.0))
        .py(px(12.0))
        .h_flex()
        .items_center()
        .justify_between()
        .gap(px(10.0));
    let thumb_row = if text_align_right {
        thumb_row.child(visual_side).child(text_block)
    } else {
        thumb_row.child(text_block).child(visual_side)
    };

    div()
        .v_flex()
        .gap(px(9.0))
        // 16:9 simulated thumbnail
        .child(
            div()
                .w_full()
                .h(px(thumb_height_px))
                .rounded(px(11.0))
                .overflow_hidden()
                .relative()
                .bg(canvas_bg)
                .border_1()
                .border_color(rgba(0x00_000018))
                .child(thumb_row)
                // Top-left variant chip
                .child(
                    div()
                        .absolute()
                        .top(px(7.0))
                        .left(px(7.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(rgba(0x0c_0c0ecc))
                        .font_family(MONO_FONT)
                        .text_size(px(9.5))
                        .font_semibold()
                        .text_color(rgb(0xf4_f4f6))
                        .child(if is_fav {
                            format!("{} · FAV", slot.label())
                        } else {
                            slot.label().to_owned()
                        }),
                )
                // Bottom-right YouTube duration pill
                .child(
                    div()
                        .absolute()
                        .bottom(px(7.0))
                        .right(px(7.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(rgba(0x00_0000d9))
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .font_semibold()
                        .text_color(rgb(0xff_ffff))
                        .child(duration_badge.to_owned()),
                ),
        )
        // YouTube metadata row (avatar + 2-line title clamp + channel stats)
        .child(
            div()
                .h_flex()
                .items_start()
                .gap(px(10.0))
                .w_full()
                .child(
                    div()
                        .size(px(32.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(rgb(0x23_262e))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.0))
                        .font_semibold()
                        .text_color(rgb(0xf4_f4f6))
                        .child("DA"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .line_height(px(18.0))
                                .max_h(px(36.0))
                                .overflow_hidden()
                                .font_semibold()
                                .text_color(title_color)
                                .child(title.to_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(meta_color)
                                .truncate()
                                .child("Daniel Agrici · 14K views · 2 hours ago"),
                        ),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_metadata_builder_card(
    slug_key: &str,
    draft: &PackagingDraft,
    description_text: &str,
    chapters: &ChapterReport,
    all_tags: &[String],
    tag_report: &TagReport,
    pinned_comment_text: &str,
    total_dur_ms: u64,
    scene_count: usize,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let copy_desc = description_text.to_owned();
    let copy_chapters = chapters.formatted_text.clone();
    let copy_tags = tag_report.joined.clone();
    let copy_pinned = pinned_comment_text.to_owned();

    let tab_items = [
        (MetadataTab::Description, "Description"),
        (MetadataTab::Chapters, "Auto-Chapters"),
        (MetadataTab::Tags, "Tags (20-25)"),
        (MetadataTab::PinnedComment, "Pinned Comment"),
    ];

    let tab_body: AnyElement = match draft.metadata_tab {
        MetadataTab::Description => div()
            .v_flex()
            .gap(px(10.0))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(p.text_muted)
                            .truncate()
                            .child("Above-the-fold lines 1-3 hook + In this video bullets + embedded chapters"),
                    )
                    .child(
                        subtle_button("pkg-copy-desc", p)
                            .py(px(4.0))
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_desc.clone()));
                                this.show_notice("Copied YouTube description");
                                cx.notify();
                            }))
                            .child("Copy Description"),
                    ),
            )
            .child(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(p.well)
                    .font_family(MONO_FONT)
                    .text_size(px(12.0))
                    .line_height(px(19.0))
                    .text_color(p.text_secondary)
                    .child(description_text.to_owned()),
            )
            .into_any_element(),
        MetadataTab::Chapters => {
            let chapters_ok =
                chapters.starts_at_zero && chapters.all_gaps_gte_10s && chapters.has_min_three;
            div()
                .v_flex()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.0))
                                .child(quiet_dot_badge(
                                    if chapters_ok {
                                        "0:00 start · 10s+ gaps OK".to_owned()
                                    } else {
                                        format!("{} chapter lint note(s)", chapters.warnings.len())
                                    },
                                    if chapters_ok {
                                        p.dot_green
                                    } else {
                                        p.dot_amber
                                    },
                                    p,
                                ))
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "Runtime {} · {scene_count} scenes",
                                            format_youtube_duration(total_dur_ms)
                                        )),
                                ),
                        )
                        .child(
                            subtle_button("pkg-copy-chapters", p)
                                .py(px(4.0))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_chapters.clone(),
                                    ));
                                    this.show_notice("Copied YouTube chapters");
                                    cx.notify();
                                }))
                                .child("Copy Chapters"),
                        ),
                )
                .child(
                    div()
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(p.well)
                        .font_family(MONO_FONT)
                        .text_size(px(12.0))
                        .line_height(px(19.0))
                        .text_color(p.text_secondary)
                        .child(chapters.formatted_text.clone()),
                )
                .when(!chapters.warnings.is_empty(), |el| {
                    el.child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(chapters.warnings.iter().map(|w| {
                                quiet_dot_badge(w.clone(), p.dot_amber, p)
                            })),
                    )
                })
                .into_any_element()
        }
        MetadataTab::Tags => {
            let slug_reset = slug_key.to_owned();
            div()
                .v_flex()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.0))
                                .child(quiet_dot_badge(
                                    format!("{}/500 chars", tag_report.total_chars),
                                    if !tag_report.within_500_limit {
                                        p.dot_rose
                                    } else if tag_report.total_chars > 460 {
                                        p.dot_amber
                                    } else {
                                        p.dot_green
                                    },
                                    p,
                                ))
                                .child(quiet_dot_badge(
                                    format!("{} active tags (target 20-25)", tag_report.active_tags.len()),
                                    if tag_report.within_target_count {
                                        p.dot_green
                                    } else {
                                        p.dot_amber
                                    },
                                    p,
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_shrink_0()
                                .gap(px(6.0))
                                .child(
                                    subtle_button("pkg-reset-tags", p)
                                        .py(px(4.0))
                                        .on_click(cx.listener(move |_this, _, _w, cx| {
                                            mutate_draft(&slug_reset, |d| {
                                                d.disabled_tags.clear();
                                            });
                                            cx.notify();
                                        }))
                                        .child("Reset All"),
                                )
                                .child(
                                    subtle_button("pkg-copy-tags", p)
                                        .py(px(4.0))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_tags.clone(),
                                            ));
                                            this.show_notice("Copied YouTube tags");
                                            cx.notify();
                                        }))
                                        .child("Copy Tags"),
                                ),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(p.well)
                        .children(all_tags.iter().enumerate().map(|(idx, tag)| {
                            let active = !draft.disabled_tags.contains(tag);
                            let tag_c = tag.clone();
                            let slug_t = slug_key.to_owned();
                            pill_toggle(format!("pkg-tag-{idx}"), tag.clone(), active, p)
                                .on_click(cx.listener(move |_this, _, _w, cx| {
                                    mutate_draft(&slug_t, |d| {
                                        if !d.disabled_tags.remove(&tag_c) {
                                            d.disabled_tags.insert(tag_c.clone());
                                        }
                                    });
                                    cx.notify();
                                }))
                        })),
                )
                .into_any_element()
        }
        MetadataTab::PinnedComment => div()
            .v_flex()
            .gap(px(10.0))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(PinnedCommentPreset::ALL.into_iter().map(|preset| {
                                let slug_p = slug_key.to_owned();
                                pill_toggle(
                                    format!("pkg-pin-{}", preset.label()),
                                    preset.label(),
                                    draft.pinned_preset == preset,
                                    p,
                                )
                                .on_click(cx.listener(move |_this, _, _w, cx| {
                                    mutate_draft(&slug_p, |d| d.pinned_preset = preset);
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(
                        subtle_button("pkg-copy-pinned", p)
                            .py(px(4.0))
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_pinned.clone(),
                                ));
                                this.show_notice("Copied pinned comment");
                                cx.notify();
                            }))
                            .child("Copy Pinned Comment"),
                    ),
            )
            .child(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(p.well)
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.text)
                    .child(pinned_comment_text.to_owned()),
            )
            .into_any_element(),
    };

    card_surface(p)
        .w_full()
        .p(px(16.0))
        .v_flex()
        .gap(px(12.0))
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.5))
                        .font_semibold()
                        .text_color(p.text)
                        .truncate()
                        .child("Description, Chapters, Tags & Pinned Comment"),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_shrink_0()
                        .gap(px(4.0))
                        .p(px(3.0))
                        .rounded(px(9.0))
                        .bg(p.well)
                        .children(tab_items.into_iter().map(|(tab, label)| {
                            let slug_tab = slug_key.to_owned();
                            pill_toggle(
                                format!("pkg-meta-tab-{label}"),
                                label,
                                draft.metadata_tab == tab,
                                p,
                            )
                            .on_click(cx.listener(move |_this, _, _w, cx| {
                                mutate_draft(&slug_tab, |d| d.metadata_tab = tab);
                                cx.notify();
                            }))
                        })),
                ),
        )
        .child(tab_body)
}

fn control_group_label(text: &'static str, p: Palette) -> Div {
    div()
        .text_size(px(11.0))
        .font_semibold()
        .text_color(p.text_muted)
        .child(text)
}

fn pill_toggle(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    p: Palette,
) -> Stateful<Div> {
    borderless_pill(id.into(), active, p)
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(7.0))
        .text_size(px(11.5))
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_core::SceneStatus;

    fn make_scene(id: &str, title: &str, start_ms: u64, duration_ms: u64) -> SceneCard {
        SceneCard {
            scene_id: id.to_owned(),
            project_slug: ProjectSlug::parse("hello-clipnic").unwrap(),
            title: title.to_owned(),
            summary: format!("Summary for {title}"),
            acceptance_criteria: Vec::new(),
            start_ms,
            duration_ms,
            status: SceneStatus::Approved,
        }
    }

    #[::core::prelude::v1::test]
    fn score_title_optimal_non_verbatim_high_score() {
        let rep = score_youtube_title(
            "I Rebuilt My 4K Video Workflow Locally in Rust",
            "ZERO BLOAT",
        );
        assert_eq!(rep.length_status, TitleLengthStatus::Optimal);
        assert!(rep.char_count <= 60);
        assert!(!rep.verbatim_warning);
        assert_eq!(rep.clickbait_flags, Vec::<String>::new());
        assert!(rep.score >= 85, "expected high score, got {}", rep.score);
        assert_eq!(rep.angle, TitleAngle::VerifiedStakes);
    }

    #[::core::prelude::v1::test]
    fn score_title_length_warn_and_hard_fail() {
        let warn = score_youtube_title(
            "Building a Local Rust Video Editor That Replaces Cloud Render Pipelines Fast",
            "ZERO BLOAT",
        );
        assert_eq!(warn.length_status, TitleLengthStatus::LongWarn);
        assert!(warn.char_count > 60 && warn.char_count <= 100);

        let hard_fail = score_youtube_title(
            "This Is An Intentionally Very Long YouTube Title That Keeps Going Well Past The One Hundred Character Hard Platform Limit",
            "ZERO BLOAT",
        );
        assert_eq!(hard_fail.length_status, TitleLengthStatus::HardFail);
        assert!(hard_fail.char_count > 100);
        assert!(hard_fail.score < warn.score);
    }

    #[::core::prelude::v1::test]
    fn score_title_detects_clickbait_slop() {
        let rep = score_youtube_title(
            "INSANE!! YOU WON'T BELIEVE This SHOCKING Editor 🔥🔥",
            "REAL PROOF",
        );
        assert_ne!(rep.clickbait_flags, Vec::<String>::new());
        assert!(rep.clickbait_flags.len() >= 3);
        assert!(rep.score < 50, "expected clickbait penalty, got {}", rep.score);
    }

    #[::core::prelude::v1::test]
    fn score_title_allows_legit_tech_acronyms() {
        let rep = score_youtube_title(
            "4K NVENC Export With -14 LUFS Audio and MCP CLI",
            "BUILT LOCAL",
        );
        assert!(
            rep.clickbait_flags.is_empty(),
            "unexpected clickbait flags: {:?}",
            rep.clickbait_flags
        );
    }

    #[::core::prelude::v1::test]
    fn score_title_flags_verbatim_overlap_with_thumbnail() {
        let redundant = score_youtube_title("Zero Bloat Faster Cuts", "ZERO BLOAT FASTER CUTS");
        assert!(redundant.verbatim_warning);
        assert!(redundant.overlap_pct > 65);

        let complementary = score_youtube_title(
            "Why Local GPU Pipelines Beat Cloud Renders",
            "ZERO BLOAT",
        );
        assert!(!complementary.verbatim_warning);
        assert_eq!(complementary.overlap_pct, 0);
        assert!(complementary.score > redundant.score);
    }

    #[::core::prelude::v1::test]
    fn chapters_validate_zero_start_and_ten_second_gaps() {
        let valid_scenes = vec![
            make_scene("s1", "Intro", 0, 12_000),
            make_scene("s2", "Benchmark", 12_000, 18_000),
            make_scene("s3", "Export", 30_000, 15_000),
        ];
        let rep = build_and_validate_chapters(&valid_scenes, 45_000);
        assert!(rep.starts_at_zero);
        assert!(rep.all_gaps_gte_10s);
        assert!(rep.has_min_three);
        assert_eq!(rep.warnings, Vec::<String>::new());
        assert_eq!(rep.formatted_text, "0:00 Intro\n0:12 Benchmark\n0:30 Export");

        let bad_scenes = vec![
            make_scene("s1", "Late Start", 5_000, 4_000),
            make_scene("s2", "Too Close", 9_000, 10_000),
        ];
        let bad_rep = build_and_validate_chapters(&bad_scenes, 25_000);
        assert!(!bad_rep.starts_at_zero);
        assert!(!bad_rep.all_gaps_gte_10s);
        assert!(!bad_rep.has_min_three);
        assert!(bad_rep.warnings.len() >= 3);
    }

    #[::core::prelude::v1::test]
    fn tags_counter_enforces_500_char_limit() {
        let default_tags = build_default_tags(
            "Clipnic Studio Rebuild",
            ThumbnailStyleMode::LightStudioComposite,
            &[LogoSlot::Claude, LogoSlot::Rust],
        );
        assert!(default_tags.iter().any(|tag| tag == "Clipnic"));
        assert!(default_tags.iter().any(|tag| tag == "Clipnic workflow"));
        let rep = evaluate_tags(&default_tags);
        assert!(rep.within_500_limit);
        assert!(rep.within_target_count);

        let oversized: Vec<String> = (0..30)
            .map(|i| format!("extremely long youtube metadata tag number {i:02}"))
            .collect();
        let over_rep = evaluate_tags(&oversized);
        assert!(!over_rep.within_500_limit);
        assert!(over_rep.total_chars > 500);
    }

    #[::core::prelude::v1::test]
    fn thumbnail_qc_checks_gap_safe_zone_and_rights() {
        let mut draft = PackagingDraft::default_for_project();
        let ok = evaluate_thumbnail_qc(
            &draft,
            "Real benchmark, zero hype",
            "ZERO BLOAT",
            "Why Local GPU Rendering Beats Cloud",
        );
        assert!(ok.phone_glance_ok);
        assert!(ok.text_face_gap_ok);
        assert!(ok.duration_safe_zone_ok);
        assert!(ok.complement_ok);
        assert!(ok.rights_cleared_ok);

        // Colliding composition + text position + 3 logos + uncleared reference
        draft.composition = CompositionLayout::CenterHero;
        draft.text_position = TextPosition::Right;
        draft.bare_logos = vec![LogoSlot::Claude, LogoSlot::Codex, LogoSlot::Rust];
        draft.ref_slots[0].rights_cleared = false;
        let bad = evaluate_thumbnail_qc(
            &draft,
            "Real benchmark, zero hype",
            "ZERO BLOAT",
            "Zero Bloat",
        );
        assert!(!bad.text_face_gap_ok);
        assert!(!bad.duration_safe_zone_ok);
        assert!(!bad.complement_ok);
        assert!(!bad.rights_cleared_ok);
    }

    #[::core::prelude::v1::test]
    fn full_packaging_markdown_includes_all_fields_and_uses_favorite_title() {
        let mut draft = PackagingDraft::default_for_project();
        draft.style = ThumbnailStyleMode::ProofScreenshot;
        draft.portrait_plate = PortraitPlate::DanielStudioB;
        draft.expression = ExpressionPose::Grin;
        draft.composition = CompositionLayout::SplitProof;
        draft.text_position = TextPosition::TopLeft;
        draft.bare_logos = vec![LogoSlot::Claude, LogoSlot::Codex];
        draft.kicker_idx = 1;
        draft.headline_idx = 2;
        draft.favorite_slot = TitleSlot::B;
        draft.pinned_preset = PinnedCommentPreset::BehindTheScenes;

        let scenes = vec![
            make_scene("s1", "Intro", 0, 15_000),
            make_scene("s2", "Benchmark", 15_000, 20_000),
            make_scene("s3", "Final Export", 35_000, 25_000),
        ];

        let title_a = "First Candidate Title Local Build";
        let title_b = "Why Local GPU Editing Beats Cloud Renders";
        let title_c = "Inside Studio Rebuild: Real Numbers";

        let md = build_full_packaging_markdown(
            "Studio Rebuild",
            &draft,
            title_a,
            title_b,
            title_c,
            &scenes,
            60_000,
        );

        assert!(md.contains("Style Mode: Proof Screenshot (Real metrics)"));
        assert!(md.contains("Portrait Plate: Daniel Studio B | Expression: grin"));
        assert!(md.contains("Composition: Split Proof | Text Position: Top Left"));
        assert!(md.contains("Bare Logos: Claude, Codex"));
        assert!(md.contains(&format!("Kicker: {}", KICKER_PRESETS[1])));
        assert!(md.contains(&format!("Headline: {}", HEADLINE_PRESETS[2])));

        assert!(md.contains(&format!("- A: {title_a} (")));
        assert!(md.contains(&format!("- B [FAV]: {title_b} (")));
        assert!(md.contains(&format!("- C: {title_c} (")));

        // Description must lead with the selected favorite title (Title B), not Title A.
        assert!(md.contains(&format!("## Description\n\n{title_b}\n")));
        assert!(!md.contains(&format!("## Description\n\n{title_a}\n")));

        // Explicit Chapters, Tags, and Pinned Comment sections must be present.
        assert!(md.contains("## Chapters\n0:00 Intro\n0:15 Benchmark\n0:35 Final Export\n"));
        assert!(md.contains("## Tags ("));
        assert!(md.contains("/500 chars)\n"));
        assert!(md.contains("real benchmark"));
        assert!(md.contains("## Pinned Comment\nBehind the scenes on Studio Rebuild"));
        assert!(!md.contains('\u{2013}') && !md.contains('\u{2014}'));
    }
}
