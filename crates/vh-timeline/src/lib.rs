//! Multi-track non-destructive video timeline model, atomic operations, and
//! bounded 50-step Undo/Redo history for Clipnic.

mod store;
pub use store::{MAX_TIMELINE_BYTES, load_suggestion_batch, read_timeline_json};
pub mod edit_model;
pub mod source_cuts;
pub use source_cuts::{KeptSpan, MIN_KEPT_SPAN_MS, SourceCutOptions, SourceCutReport};

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Maximum number of prior timeline revisions retained in the undo stack.
pub const MAX_UNDO_STEPS: usize = 50;

#[derive(Debug, Error)]
pub enum TimelineError {
    #[error("timeline revision conflict: current revision {revision}, generation {generation}")]
    Conflict { revision: u64, generation: u64 },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("core validation error: {0}")]
    Core(#[from] vh_core::CoreError),

    #[error("clip or overlay not found: {0}")]
    ClipNotFound(String),

    #[error("invalid timeline operation: {0}")]
    InvalidOp(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransitionKind {
    #[default]
    Cut,
    Fade,
    Dissolve,
    WipeLeft,
    WipeRight,
    SlideLeft,
    SmoothLeft,
    CircleOpen,
    FadeWhite,
    Radial,
    DiagTl,
    ZoomIn,
}

impl TransitionKind {
    /// Human-readable label for timeline cards and menus.
    pub fn label(self) -> &'static str {
        match self {
            Self::Cut => "Cut",
            Self::Fade => "Fade",
            Self::Dissolve => "Dissolve",
            Self::WipeLeft => "Wipe Left",
            Self::WipeRight => "Wipe Right",
            Self::SlideLeft => "Slide Left",
            Self::SmoothLeft => "Smooth Left",
            Self::CircleOpen => "Circle Open",
            Self::FadeWhite => "Fade White",
            Self::Radial => "Radial",
            Self::DiagTl => "Diag TL",
            Self::ZoomIn => "Zoom In",
        }
    }

    /// Returns the matching `FFmpeg` `xfade` transition name, or `None` for hard cuts.
    pub fn ffmpeg_xfade_name(self) -> Option<&'static str> {
        match self {
            Self::Cut => None,
            Self::Fade => Some("fade"),
            Self::Dissolve => Some("dissolve"),
            Self::WipeLeft => Some("wipeleft"),
            Self::WipeRight => Some("wiperight"),
            Self::SlideLeft => Some("slideleft"),
            Self::SmoothLeft => Some("smoothleft"),
            Self::CircleOpen => Some("circleopen"),
            Self::FadeWhite => Some("fadewhite"),
            Self::Radial => Some("radial"),
            Self::DiagTl => Some("diagtl"),
            Self::ZoomIn => Some("zoomin"),
        }
    }

    /// Parses a transition kind from CLI or UI text (case-insensitive).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cut" | "none" => Some(Self::Cut),
            "fade" => Some(Self::Fade),
            "dissolve" => Some(Self::Dissolve),
            "wipe-left" | "wipeleft" => Some(Self::WipeLeft),
            "wipe-right" | "wiperight" => Some(Self::WipeRight),
            "slide-left" | "slideleft" => Some(Self::SlideLeft),
            "smooth-left" | "smoothleft" => Some(Self::SmoothLeft),
            "circle-open" | "circleopen" => Some(Self::CircleOpen),
            "fade-white" | "fadewhite" => Some(Self::FadeWhite),
            "radial" => Some(Self::Radial),
            "diag-tl" | "diagtl" => Some(Self::DiagTl),
            "zoom-in" | "zoomin" => Some(Self::ZoomIn),
            _ => None,
        }
    }
}

/// Editorial camera motion preset applied to a video clip during preview and render.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MotionPreset {
    #[default]
    None,
    SlowPushIn,
    SlowPullOut,
    ProofPunchIn,
    DetailGlideLeft,
    DetailGlideRight,
    StakesPush,
    ComprehensionHold,
}

impl MotionPreset {
    /// Human-readable label for inspector dropdowns and timelines.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::SlowPushIn => "Slow Push",
            Self::SlowPullOut => "Slow Pull",
            Self::ProofPunchIn => "Punch In",
            Self::DetailGlideLeft => "Glide Left",
            Self::DetailGlideRight => "Glide Right",
            Self::StakesPush => "Fast Push",
            Self::ComprehensionHold => "Hold",
        }
    }

    /// Parses a motion preset name (case-insensitive, kebab-case or compact).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Some(Self::None),
            "slow-push-in" | "slowpushin" => Some(Self::SlowPushIn),
            "slow-pull-out" | "slowpullout" => Some(Self::SlowPullOut),
            "proof-punch-in" | "proofpunchin" => Some(Self::ProofPunchIn),
            "detail-glide-left" | "detailglideleft" => Some(Self::DetailGlideLeft),
            "detail-glide-right" | "detailglideright" => Some(Self::DetailGlideRight),
            "stakes-push" | "stakespush" => Some(Self::StakesPush),
            "comprehension-hold" | "comprehensionhold" => Some(Self::ComprehensionHold),
            _ => None,
        }
    }
}

/// Interpolation curve for a `ClipKeyframe` segment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyframeEasing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Spring,
    Hold,
}

fn cubic_bezier_sample(param: f64, first_ctrl: f64, second_ctrl: f64) -> f64 {
    let inv = 1.0 - param;
    3.0 * inv * inv * param * first_ctrl
        + 3.0 * inv * param * param * second_ctrl
        + param * param * param
}

fn solve_cubic_bezier(target_x: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let clamped = target_x.clamp(0.0, 1.0);
    if clamped <= 0.0 {
        return 0.0;
    }
    if clamped >= 1.0 {
        return 1.0;
    }
    let mut low = 0.0_f64;
    let mut high = 1.0_f64;
    for _ in 0..64 {
        let mid = f64::midpoint(low, high);
        if cubic_bezier_sample(mid, x1, x2) < clamped {
            low = mid;
        } else {
            high = mid;
        }
    }
    let solved = f64::midpoint(low, high);
    cubic_bezier_sample(solved, y1, y2)
}

impl KeyframeEasing {
    /// Evaluates the easing curve at normalized `progress` in `[0.0, 1.0]`.
    pub fn evaluate(self, progress: f64) -> f64 {
        let unit = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self {
            Self::Linear => unit,
            Self::EaseIn => solve_cubic_bezier(unit, 0.42, 0.0, 1.0, 1.0),
            Self::EaseOut => solve_cubic_bezier(unit, 0.0, 0.0, 0.58, 1.0),
            Self::EaseInOut => solve_cubic_bezier(unit, 0.42, 0.0, 0.58, 1.0),
            Self::Spring => {
                if unit <= 0.0 {
                    0.0
                } else if unit >= 1.0 {
                    1.0
                } else {
                    let decay = 6.0_f64;
                    let freq = 12.0_f64;
                    let raw = 1.0 - (-decay * unit).exp() * (freq * unit).cos();
                    let norm = 1.0 - (-decay).exp() * freq.cos();
                    if norm.abs() > f64::EPSILON {
                        raw / norm
                    } else {
                        unit
                    }
                }
            }
            Self::Hold => {
                if unit >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

/// A single keyframed scalar value on a clip property at clip-local `time_ms`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipKeyframe {
    pub time_ms: u64,
    pub property: String,
    pub value: f32,
    pub easing: KeyframeEasing,
}

/// Evaluates `property` at clip-local `local_ms` across `keyframes`, returning `default_val`
/// when no keyframe targets `property`.
pub fn sample_keyframe_value(
    keyframes: &[ClipKeyframe],
    property: &str,
    local_ms: u64,
    default_val: f32,
) -> f32 {
    let mut matching: Vec<&ClipKeyframe> = keyframes
        .iter()
        .filter(|kf| kf.property == property)
        .collect();
    if matching.is_empty() {
        return default_val;
    }
    matching.sort_by_key(|kf| kf.time_ms);

    if local_ms <= matching[0].time_ms {
        return matching[0].value;
    }
    let last = matching[matching.len() - 1];
    if local_ms >= last.time_ms {
        return last.value;
    }

    let mut prev_kf = matching[0];
    let mut next_kf = last;
    for pair in matching.windows(2) {
        if pair[0].time_ms <= local_ms && local_ms <= pair[1].time_ms {
            prev_kf = pair[0];
            next_kf = pair[1];
            break;
        }
    }

    let span = next_kf.time_ms.saturating_sub(prev_kf.time_ms);
    if span == 0 {
        return next_kf.value;
    }
    let progress = (local_ms.saturating_sub(prev_kf.time_ms) as f64) / (span as f64);
    let eased = prev_kf.easing.evaluate(progress);
    let start_val = f64::from(prev_kf.value);
    let end_val = f64::from(next_kf.value);
    (start_val + (end_val - start_val) * eased) as f32
}

/// Number of linear sub-segments used per eased or spring keyframe span when
/// compiling and evaluating piecewise keyframe tracks across preview and export.
pub const KEYFRAME_EXPORT_SUBSTEPS: usize = 6;

fn finite_clamp_f32_shared(val: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if val.is_finite() {
        val.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

/// Interpolation behavior of a single piecewise keyframe segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KeyframePieceKind {
    /// Constant value across `[t0_sec, t1_sec]`.
    Constant(f64),
    /// Hold `v0` while `t < t1_sec`, stepping to `v1` at `t >= t1_sec`.
    Hold { v0: f64, v1: f64 },
    /// Linear ramp from `v0` at `t0_sec` to `v1` at `t1_sec`.
    Linear { v0: f64, v1: f64 },
}

/// One normalized piecewise segment over clip-local seconds `[t0_sec, t1_sec]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyframePiece {
    pub t0_sec: f64,
    pub t1_sec: f64,
    pub kind: KeyframePieceKind,
}

/// Normalized, clamped, deduplicated piecewise representation of one animated
/// clip property shared by Studio preview evaluation and `FFmpeg` export compilation.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeTrack {
    pub first_t_sec: f64,
    pub first_val: f64,
    pub last_val: f64,
    pub pieces: Vec<KeyframePiece>,
}

impl KeyframeTrack {
    /// Builds a piecewise track for `property` in `keyframes`, clamped to `[min_val, max_val]`.
    /// Returns `None` when no keyframe targets `property`.
    pub fn from_keyframes(
        keyframes: &[ClipKeyframe],
        property: &str,
        default_val: f32,
        min_val: f32,
        max_val: f32,
        sample_steps_per_eased_seg: usize,
    ) -> Option<Self> {
        let mut matching: Vec<&ClipKeyframe> = keyframes
            .iter()
            .filter(|kf| kf.property == property)
            .collect();
        if matching.is_empty() {
            return None;
        }
        matching.sort_by_key(|kf| kf.time_ms);

        let (lo, hi) = if min_val <= max_val {
            (f64::from(min_val), f64::from(max_val))
        } else {
            (f64::from(max_val), f64::from(min_val))
        };
        let fallback = if default_val.is_finite() {
            f64::from(default_val).clamp(lo, hi)
        } else {
            lo
        };
        let sanitize = |v: f32| -> f64 {
            if v.is_finite() {
                f64::from(v).clamp(lo, hi)
            } else {
                fallback
            }
        };

        // Deduplicate identical timestamps by keeping the last keyframe at each timestamp.
        let mut dedup: Vec<(f64, f64, KeyframeEasing)> = Vec::with_capacity(matching.len());
        for kf in matching {
            let t_sec = (kf.time_ms as f64) / 1000.0;
            let val = sanitize(kf.value);
            if let Some(last) = dedup.last_mut()
                && (last.0 - t_sec).abs() < 1e-9
            {
                last.1 = val;
                last.2 = kf.easing;
            } else {
                dedup.push((t_sec, val, kf.easing));
            }
        }

        let first_t_sec = dedup[0].0;
        let first_val = dedup[0].1;
        let last_val = dedup[dedup.len() - 1].1;

        if dedup.len() == 1 {
            return Some(Self {
                first_t_sec,
                first_val,
                last_val,
                pieces: Vec::new(),
            });
        }

        let steps = sample_steps_per_eased_seg.clamp(1, 32);
        let mut pieces: Vec<KeyframePiece> = Vec::new();

        for pair in dedup.windows(2) {
            let (t0, v0, easing) = pair[0];
            let (t1, v1, _) = pair[1];
            let dt = t1 - t0;
            if dt <= 1e-9 {
                continue;
            }
            match easing {
                KeyframeEasing::Hold => {
                    let kind = if (v1 - v0).abs() < 1e-6 {
                        KeyframePieceKind::Constant(v0)
                    } else {
                        KeyframePieceKind::Hold { v0, v1 }
                    };
                    pieces.push(KeyframePiece {
                        t0_sec: t0,
                        t1_sec: t1,
                        kind,
                    });
                }
                KeyframeEasing::Linear => {
                    let kind = if (v1 - v0).abs() < 1e-6 {
                        KeyframePieceKind::Constant(v0)
                    } else {
                        KeyframePieceKind::Linear { v0, v1 }
                    };
                    pieces.push(KeyframePiece {
                        t0_sec: t0,
                        t1_sec: t1,
                        kind,
                    });
                }
                KeyframeEasing::EaseIn
                | KeyframeEasing::EaseOut
                | KeyframeEasing::EaseInOut
                | KeyframeEasing::Spring => {
                    for s in 0..steps {
                        let p0 = (s as f64) / (steps as f64);
                        let p1 = ((s + 1) as f64) / (steps as f64);
                        let st0 = t0 + dt * p0;
                        let st1 = t0 + dt * p1;
                        let sdt = st1 - st0;
                        if sdt <= 1e-9 {
                            continue;
                        }
                        let sv0 = (v0 + (v1 - v0) * easing.evaluate(p0)).clamp(lo, hi);
                        let sv1 = (v0 + (v1 - v0) * easing.evaluate(p1)).clamp(lo, hi);
                        let kind = if (sv1 - sv0).abs() < 1e-6 {
                            KeyframePieceKind::Constant(sv0)
                        } else {
                            KeyframePieceKind::Linear { v0: sv0, v1: sv1 }
                        };
                        pieces.push(KeyframePiece {
                            t0_sec: st0,
                            t1_sec: st1,
                            kind,
                        });
                    }
                }
            }
        }

        Some(Self {
            first_t_sec,
            first_val,
            last_val,
            pieces,
        })
    }

    /// Evaluates the piecewise track at clip-local seconds `t_sec` using the exact same
    /// inclusive `between(t, t0, t1)` priority as the exported `FFmpeg` expression.
    pub fn evaluate(&self, t_sec: f64) -> f64 {
        if !t_sec.is_finite() {
            return self.first_val;
        }
        if self.pieces.is_empty() {
            return self.last_val;
        }
        if t_sec < self.first_t_sec {
            return self.first_val;
        }
        for piece in &self.pieces {
            if t_sec >= piece.t0_sec && t_sec <= piece.t1_sec {
                return match piece.kind {
                    KeyframePieceKind::Constant(v0) => v0,
                    KeyframePieceKind::Hold { v0, v1 } => {
                        if t_sec < piece.t1_sec {
                            v0
                        } else {
                            v1
                        }
                    }
                    KeyframePieceKind::Linear { v0, v1 } => {
                        let dt = piece.t1_sec - piece.t0_sec;
                        if dt <= 1e-9 {
                            v1
                        } else {
                            v0 + (v1 - v0) * (t_sec - piece.t0_sec) / dt
                        }
                    }
                };
            }
        }
        self.last_val
    }
}

/// Effective stage transform of a video clip at a specific clip-local timestamp,
/// combining base `ClipTransform`, motion presets / Ken Burns, and animated keyframes
/// (`scale`, `x_offset`, `y_offset`, `opacity`) with exact export parity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectiveClipTransform {
    pub scale: f32,
    pub x_offset: f32,
    pub y_offset: f32,
    pub opacity: f32,
}

impl Default for EffectiveClipTransform {
    fn default() -> Self {
        Self {
            scale: 1.0,
            x_offset: 0.0,
            y_offset: 0.0,
            opacity: 1.0,
        }
    }
}

impl EffectiveClipTransform {
    /// Returns `true` when this transform produces no zoom, pan, or opacity dimming.
    pub fn is_identity(self) -> bool {
        (self.scale - 1.0).abs() <= 0.0005
            && self.x_offset.abs() <= 0.0005
            && self.y_offset.abs() <= 0.0005
            && (self.opacity - 1.0).abs() <= 0.0005
    }
}

/// Evaluates `clip`'s effective stage transform at clip-local `local_ms` and timeline `fps`,
/// matching the precedence, clamping, easing, and motion curves compiled by `vh-edl`.
pub fn evaluate_clip_transform_at(
    clip: &VideoTrackClip,
    local_ms: u64,
    fps: u32,
) -> EffectiveClipTransform {
    let t_sec = (local_ms as f64) / 1000.0;

    let scale_kf = KeyframeTrack::from_keyframes(
        &clip.keyframes,
        "scale",
        clip.transform.scale,
        1.0,
        4.0,
        KEYFRAME_EXPORT_SUBSTEPS,
    );
    let x_off_kf = KeyframeTrack::from_keyframes(
        &clip.keyframes,
        "x_offset",
        clip.transform.x_offset,
        -1.0,
        1.0,
        KEYFRAME_EXPORT_SUBSTEPS,
    );
    let y_off_kf = KeyframeTrack::from_keyframes(
        &clip.keyframes,
        "y_offset",
        clip.transform.y_offset,
        -1.0,
        1.0,
        KEYFRAME_EXPORT_SUBSTEPS,
    );

    let (scale, x_offset, y_offset) =
        if scale_kf.is_some() || x_off_kf.is_some() || y_off_kf.is_some() {
            let s = scale_kf.map_or_else(
                || finite_clamp_f32_shared(clip.transform.scale, 1.0, 4.0, 1.0),
                |tr| tr.evaluate(t_sec) as f32,
            );
            let x = x_off_kf.map_or_else(
                || finite_clamp_f32_shared(clip.transform.x_offset, -1.0, 1.0, 0.0),
                |tr| tr.evaluate(t_sec) as f32,
            );
            let y = y_off_kf.map_or_else(
                || finite_clamp_f32_shared(clip.transform.y_offset, -1.0, 1.0, 0.0),
                |tr| tr.evaluate(t_sec) as f32,
            );
            (s, x, y)
        } else if clip.transform.ken_burns_end_scale.is_some()
            || clip.transform.motion_preset != MotionPreset::None
        {
            let in_s = (clip.source_in_ms as f64) / 1000.0;
            let out_s = ((clip.source_out_ms as f64) / 1000.0).max(in_s + 0.05);
            let speed = f64::from(finite_clamp_f32_shared(clip.speed, 0.25, 4.0, 1.0));
            let eff_dur = ((out_s - in_s).max(0.05)) / speed;
            let fps_f = f64::from(fps.clamp(24, 60));
            let total_frames = (eff_dur * fps_f).round().max(1.0);
            let progress = ((t_sec * fps_f) / total_frames).clamp(0.0, 1.0);
            let base_scale = f64::from(finite_clamp_f32_shared(clip.transform.scale, 1.0, 4.0, 1.0));

            if let Some(kb_end) = clip.transform.ken_burns_end_scale {
                let end_scale = f64::from(finite_clamp_f32_shared(kb_end, 1.0, 4.0, 1.0));
                let delta = end_scale - base_scale;
                let z = if delta.abs() < 0.002 {
                    base_scale
                } else {
                    base_scale + delta * progress
                };
                (z as f32, 0.0, 0.0)
            } else {
                match clip.transform.motion_preset {
                    MotionPreset::SlowPushIn => {
                        let end_scale = (base_scale + 0.12).min(4.0);
                        ((base_scale + (end_scale - base_scale) * progress) as f32, 0.0, 0.0)
                    }
                    MotionPreset::SlowPullOut => {
                        let start_scale = (base_scale + 0.12).min(4.0);
                        (
                            (start_scale - (start_scale - base_scale) * progress) as f32,
                            0.0,
                            0.0,
                        )
                    }
                    MotionPreset::ProofPunchIn => {
                        let end_scale = (base_scale + 0.18).min(4.0);
                        ((base_scale + (end_scale - base_scale) * progress) as f32, 0.0, 0.0)
                    }
                    MotionPreset::StakesPush => {
                        let end_scale = (base_scale + 0.15).min(4.0);
                        ((base_scale + (end_scale - base_scale) * progress) as f32, 0.0, 0.0)
                    }
                    MotionPreset::DetailGlideLeft => {
                        let zoom_val = base_scale.max(1.12);
                        (zoom_val as f32, (1.0 - 2.0 * progress) as f32, 0.0)
                    }
                    MotionPreset::DetailGlideRight => {
                        let zoom_val = base_scale.max(1.12);
                        (zoom_val as f32, (2.0 * progress - 1.0) as f32, 0.0)
                    }
                    MotionPreset::ComprehensionHold | MotionPreset::None => {
                        (base_scale as f32, 0.0, 0.0)
                    }
                }
            }
        } else {
            let s = finite_clamp_f32_shared(clip.transform.scale, 0.25, 4.0, 1.0);
            let x = finite_clamp_f32_shared(clip.transform.x_offset, -1.0, 1.0, 0.0);
            let y = finite_clamp_f32_shared(clip.transform.y_offset, -1.0, 1.0, 0.0);
            let needs_static = (s - 1.0).abs() > 0.01 || x.abs() > 0.005 || y.abs() > 0.005;
            if needs_static {
                (s, x, y)
            } else {
                (1.0, 0.0, 0.0)
            }
        };

    let opacity_kf = KeyframeTrack::from_keyframes(
        &clip.keyframes,
        "opacity",
        clip.transform.opacity,
        0.0,
        1.0,
        KEYFRAME_EXPORT_SUBSTEPS,
    );
    let opacity = opacity_kf.map_or_else(
        || {
            let op = finite_clamp_f32_shared(clip.transform.opacity, 0.0, 1.0, 1.0);
            if op < 0.995 { op } else { 1.0 }
        },
        |tr| tr.evaluate(t_sec) as f32,
    );

    EffectiveClipTransform {
        scale,
        x_offset,
        y_offset,
        opacity,
    }
}

/// Normalized fractional edge crop (`0.0..=0.45` per side) for a video clip.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipCrop {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

fn default_opacity() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipColorGrade {
    pub exposure: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub lut_path: Option<PathBuf>,
}

impl Default for ClipColorGrade {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            lut_path: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipTransform {
    pub scale: f32,
    pub x_offset: f32,
    pub y_offset: f32,
    pub ken_burns_end_scale: Option<f32>,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
    #[serde(default)]
    pub rotation_deg: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub crop: ClipCrop,
    #[serde(default)]
    pub motion_preset: MotionPreset,
}

impl Default for ClipTransform {
    fn default() -> Self {
        Self {
            scale: 1.0,
            x_offset: 0.0,
            y_offset: 0.0,
            ken_burns_end_scale: None,
            flip_x: false,
            flip_y: false,
            rotation_deg: 0.0,
            opacity: 1.0,
            crop: ClipCrop::default(),
            motion_preset: MotionPreset::None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipGenerationMeta {
    pub prompt: Option<String>,
    pub model: Option<String>,
    pub aspect_ratio: Option<String>,
    pub reference_assets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoTrackClip {
    pub clip_id: String,
    pub asset_path: PathBuf,
    pub label: String,
    pub source_in_ms: u64,
    pub source_out_ms: u64,
    pub speed: f32,
    pub transition_in: TransitionKind,
    pub transition_ms: u64,
    pub color: ClipColorGrade,
    pub transform: ClipTransform,
    pub gain_db: f32,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
    pub muted: bool,
    pub generation_meta: Option<ClipGenerationMeta>,
    #[serde(default)]
    pub keyframes: Vec<ClipKeyframe>,
    #[serde(default)]
    pub sync_link: Option<String>,
}

impl VideoTrackClip {
    /// Creates a default clip spanning `[0, duration_ms]` at `1.0x` speed.
    pub fn new(asset_path: PathBuf, label: String, duration_ms: u64) -> Self {
        Self {
            clip_id: format!("clip-{}", ulid::Ulid::new()),
            asset_path,
            label,
            source_in_ms: 0,
            source_out_ms: duration_ms.max(100),
            speed: 1.0,
            transition_in: TransitionKind::Cut,
            transition_ms: 0,
            color: ClipColorGrade::default(),
            transform: ClipTransform::default(),
            gain_db: 0.0,
            fade_in_ms: 0,
            fade_out_ms: 0,
            muted: false,
            generation_meta: None,
            keyframes: Vec::new(),
            sync_link: None,
        }
    }

    /// Returns playback duration in milliseconds after applying `speed`.
    pub fn effective_duration_ms(&self) -> u64 {
        let raw_ms = self.source_out_ms.saturating_sub(self.source_in_ms);
        let speed = if self.speed.is_finite() && self.speed > 0.05 {
            f64::from(self.speed)
        } else {
            1.0
        };
        ((raw_ms as f64) / speed).round().max(0.0) as u64
    }

    /// Evaluates this clip's effective stage transform at clip-local `local_ms` and `fps`.
    pub fn effective_transform_at(&self, local_ms: u64, fps: u32) -> EffectiveClipTransform {
        evaluate_clip_transform_at(self, local_ms, fps)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OverlayKind {
    VideoPip,
    Image,
    TextTitle,
    LowerThird,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayClip {
    pub overlay_id: String,
    pub kind: OverlayKind,
    pub source_or_text: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub x_norm: f32,
    pub y_norm: f32,
    pub scale: f32,
    pub opacity: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioTrackClip {
    pub track_id: String,
    pub asset_path: PathBuf,
    pub label: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub gain_db: f32,
    pub duck_under_voice: bool,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionClip {
    pub cue_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

fn default_track_visible() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackState {
    pub track_id: String,
    #[serde(default = "default_track_visible")]
    pub visible: bool,
    pub locked: bool,
    pub muted: bool,
    pub solo: bool,
}

impl TrackState {
    /// Creates a default visible, unlocked, unmuted, non-soloed track state.
    pub fn new(track_id: impl Into<String>) -> Self {
        Self {
            track_id: track_id.into(),
            visible: true,
            locked: false,
            muted: false,
            solo: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineMarker {
    pub marker_id: String,
    pub timeline_ms: u64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineScene {
    pub scene_id: String,
    pub title: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    #[serde(default)]
    pub notes: String,
}

fn default_scenes() -> Vec<TimelineScene> {
    vec![TimelineScene {
        scene_id: "main".to_owned(),
        title: "Main Scene".to_owned(),
        start_ms: 0,
        duration_ms: 0,
        notes: String::new(),
    }]
}

fn default_zoom_ramp_ms() -> u64 {
    250
}

/// Normalized target rectangle (`0.0..=1.0`) and timing window for smart zoom keyframe generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartZoomTarget {
    pub start_ms: u64,
    pub end_ms: u64,
    pub rect_x: f32,
    pub rect_y: f32,
    pub rect_w: f32,
    pub rect_h: f32,
    #[serde(default = "default_zoom_ramp_ms")]
    pub ramp_ms: u64,
    #[serde(default)]
    pub easing: KeyframeEasing,
}

/// Converts normalized `SmartZoomTarget` rectangles and timestamps into sorted `scale`,
/// `x_offset`, and `y_offset` `ClipKeyframe`s (baseline before ramp-in, centered and zoomed
/// during hold, returning to baseline after ramp-out).
pub fn build_smart_zoom_keyframes(targets: &[SmartZoomTarget]) -> Vec<ClipKeyframe> {
    let mut valid: Vec<&SmartZoomTarget> =
        targets.iter().filter(|t| t.end_ms > t.start_ms).collect();
    if valid.is_empty() {
        return Vec::new();
    }
    valid.sort_by_key(|t| (t.start_ms, t.end_ms));

    let mut out: Vec<ClipKeyframe> = Vec::with_capacity(valid.len() * 12);

    let push_triplet = |buf: &mut Vec<ClipKeyframe>,
                        time_ms: u64,
                        scale: f32,
                        x_off: f32,
                        y_off: f32,
                        easing: KeyframeEasing| {
        for (prop, val) in [("scale", scale), ("x_offset", x_off), ("y_offset", y_off)] {
            if let Some(existing) = buf
                .iter_mut()
                .find(|kf| kf.time_ms == time_ms && kf.property == prop)
            {
                existing.value = val;
                existing.easing = easing;
            } else {
                buf.push(ClipKeyframe {
                    time_ms,
                    property: prop.to_owned(),
                    value: val,
                    easing,
                });
            }
        }
    };

    for target in valid {
        let rx = if target.rect_x.is_finite() {
            target.rect_x.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ry = if target.rect_y.is_finite() {
            target.rect_y.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let rw = if target.rect_w.is_finite() {
            target.rect_w.clamp(0.01, 1.0)
        } else {
            1.0
        };
        let rh = if target.rect_h.is_finite() {
            target.rect_h.clamp(0.01, 1.0)
        } else {
            1.0
        };

        let scale = (1.0 / rw).min(1.0 / rh).clamp(1.0, 3.5);
        let cx = (rx + rw * 0.5).clamp(0.0, 1.0);
        let cy = (ry + rh * 0.5).clamp(0.0, 1.0);
        let (x_off, y_off) = if scale > 1.0001 {
            let half_slack = 0.5 * (1.0 - 1.0 / scale);
            (
                ((cx - 0.5) / half_slack).clamp(-1.0, 1.0),
                ((cy - 0.5) / half_slack).clamp(-1.0, 1.0),
            )
        } else {
            (0.0, 0.0)
        };

        let dur = target.end_ms - target.start_ms;
        let ramp = target.ramp_ms.min(dur / 2);

        if ramp > 0 {
            let hold_start = target.start_ms.saturating_add(ramp);
            let hold_end = target.end_ms.saturating_sub(ramp);
            push_triplet(&mut out, target.start_ms, 1.0, 0.0, 0.0, target.easing);
            if hold_end > hold_start {
                push_triplet(
                    &mut out,
                    hold_start,
                    scale,
                    x_off,
                    y_off,
                    KeyframeEasing::Linear,
                );
                push_triplet(&mut out, hold_end, scale, x_off, y_off, target.easing);
            } else {
                push_triplet(&mut out, hold_start, scale, x_off, y_off, target.easing);
            }
            push_triplet(
                &mut out,
                target.end_ms,
                1.0,
                0.0,
                0.0,
                KeyframeEasing::Linear,
            );
        } else {
            if target.start_ms > 0 && !out.iter().any(|kf| kf.time_ms < target.start_ms) {
                push_triplet(&mut out, 0, 1.0, 0.0, 0.0, KeyframeEasing::Hold);
            }
            push_triplet(
                &mut out,
                target.start_ms,
                scale,
                x_off,
                y_off,
                KeyframeEasing::Hold,
            );
            push_triplet(
                &mut out,
                target.end_ms,
                1.0,
                0.0,
                0.0,
                KeyframeEasing::Linear,
            );
        }
    }

    out.sort_by(|a, b| {
        a.time_ms
            .cmp(&b.time_ms)
            .then_with(|| a.property.cmp(&b.property))
    });
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectTimeline {
    pub schema_version: u32,
    pub title: String,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub video_clips: Vec<VideoTrackClip>,
    pub overlays: Vec<OverlayClip>,
    pub audio_tracks: Vec<AudioTrackClip>,
    pub captions: Vec<CaptionClip>,
    pub master_lufs: f64,
    #[serde(default)]
    pub tracks: Vec<TrackState>,
    #[serde(default)]
    pub markers: Vec<TimelineMarker>,
    #[serde(default = "default_scenes")]
    pub scenes: Vec<TimelineScene>,
}

impl Default for ProjectTimeline {
    fn default() -> Self {
        Self {
            schema_version: 1,
            title: "Untitled Timeline".to_owned(),
            fps: 30,
            width: 1920,
            height: 1080,
            video_clips: Vec::new(),
            overlays: Vec::new(),
            audio_tracks: Vec::new(),
            captions: Vec::new(),
            master_lufs: -14.0,
            tracks: Vec::new(),
            markers: Vec::new(),
            scenes: default_scenes(),
        }
    }
}

impl ProjectTimeline {
    /// Returns `true` when the named track (such as `"V1"`) is currently locked.
    pub fn is_track_locked(&self, track_id: &str) -> bool {
        self.tracks
            .iter()
            .any(|t| t.track_id.eq_ignore_ascii_case(track_id) && t.locked)
    }

    /// Returns `true` when the named track (such as `"V1"` or `"V2"`) is visible.
    /// Tracks without an explicit `TrackState` entry default to visible (`true`).
    pub fn is_track_visible(&self, track_id: &str) -> bool {
        self.tracks
            .iter()
            .find(|t| t.track_id.eq_ignore_ascii_case(track_id))
            .is_none_or(|t| t.visible)
    }

    /// Returns `true` when the named track is muted.
    pub fn is_track_muted(&self, track_id: &str) -> bool {
        self.tracks
            .iter()
            .any(|t| t.track_id.eq_ignore_ascii_case(track_id) && t.muted)
    }

    /// Returns `true` when the named track is soloed.
    pub fn is_track_solo(&self, track_id: &str) -> bool {
        self.tracks
            .iter()
            .any(|t| t.track_id.eq_ignore_ascii_case(track_id) && t.solo)
    }

    fn is_audio_track_state(&self, track_id: &str) -> bool {
        let clean = track_id.trim();
        if clean.is_empty() {
            return false;
        }
        if self
            .audio_tracks
            .iter()
            .any(|a| a.track_id.eq_ignore_ascii_case(clean))
        {
            return true;
        }
        let lower = clean.to_ascii_lowercase();
        lower == "a1"
            || lower == "a2"
            || lower == "sounds"
            || lower == "voice"
            || lower.starts_with('a')
    }

    /// Returns `true` when any audio track (`"A1"`, `"A2"`, `"SOUNDS"`, `"VOICE"`, or an audio bed track) is soloed.
    pub fn has_any_audio_solo(&self) -> bool {
        self.tracks
            .iter()
            .any(|t| t.solo && self.is_audio_track_state(&t.track_id))
    }

    /// Returns `true` when an audio track should be heard in preview and export:
    /// if any audio track is soloed, only soloed and unmuted tracks are audible;
    /// otherwise any unmuted track is audible.
    pub fn is_audio_track_audible(&self, track_id: &str) -> bool {
        if self.is_track_muted(track_id) {
            return false;
        }
        if self.has_any_audio_solo() {
            return self.is_track_solo(track_id);
        }
        true
    }

    fn require_v1_unlocked(&self) -> Result<(), TimelineError> {
        if self.is_track_locked("V1") {
            return Err(TimelineError::InvalidOp("track V1 is locked".to_owned()));
        }
        Ok(())
    }
    fn overlap_before(&self, idx: usize) -> u64 {
        #[cfg(test)]
        OVERLAPS.with(|n| n.set(n.get() + 1));
        if idx == 0 || idx >= self.video_clips.len() {
            return 0;
        }
        let cur = &self.video_clips[idx];
        if cur.transition_in == TransitionKind::Cut || cur.transition_ms == 0 {
            return 0;
        }
        let prev_dur = self.video_clips[idx - 1].effective_duration_ms();
        let cur_dur = cur.effective_duration_ms();
        cur.transition_ms.min(prev_dur / 2).min(cur_dur / 2)
    }

    /// Returns the timeline start timestamp in milliseconds for clip `idx`.
    pub fn clip_start_ms(&self, idx: usize) -> u64 {
        let mut cursor = 0u64;
        let limit = idx.min(self.video_clips.len());
        for i in 0..limit {
            let dur = self.video_clips[i].effective_duration_ms();
            let overlap = self.overlap_before(i);
            cursor = cursor.saturating_sub(overlap).saturating_add(dur);
        }
        if idx < self.video_clips.len() {
            cursor.saturating_sub(self.overlap_before(idx))
        } else {
            cursor
        }
    }

    fn video_spans(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.video_clips
            .iter()
            .enumerate()
            .scan(0u64, |cursor, (i, clip)| {
                let start = cursor.saturating_sub(self.overlap_before(i));
                *cursor = start.saturating_add(clip.effective_duration_ms());
                Some((start, *cursor))
            })
    }

    /// Returns total timeline duration in milliseconds across video, overlay, and audio tracks.
    pub fn total_duration_ms(&self) -> u64 {
        let video_end = self.video_spans().map(|(_, end)| end).max().unwrap_or(0);
        let overlay_end = self
            .overlays
            .iter()
            .map(|o| o.start_ms.saturating_add(o.duration_ms))
            .max()
            .unwrap_or(0);
        let audio_end = self
            .audio_tracks
            .iter()
            .map(|a| a.start_ms.saturating_add(a.duration_ms))
            .max()
            .unwrap_or(0);
        video_end.max(overlay_end).max(audio_end)
    }

    /// Returns the index of the video clip active at timeline timestamp `ms`.
    pub fn clip_index_at_ms(&self, ms: u64) -> Option<usize> {
        let mut matched = None;
        for (i, (start, end)) in self.video_spans().enumerate() {
            if ms >= start && ms < end {
                matched = Some(i);
            }
        }
        matched
    }

    /// Evaluates the active video clip's effective stage transform at timeline `playhead_ms`.
    /// Also handles the exact end boundary of the final clip so scrubbing to 100% keeps the
    /// clip's ending transform instead of snapping back to 1.00x.
    pub fn effective_transform_at_ms(&self, playhead_ms: u64) -> Option<(usize, EffectiveClipTransform)> {
        if let Some(idx) = self.clip_index_at_ms(playhead_ms) {
            let clip_start = self.clip_start_ms(idx);
            let local_ms = playhead_ms.saturating_sub(clip_start);
            let xf = self.video_clips[idx].effective_transform_at(local_ms, self.fps);
            return Some((idx, xf));
        }
        let last_idx = self.video_clips.len().checked_sub(1)?;
        let clip = &self.video_clips[last_idx];
        let start = self.clip_start_ms(last_idx);
        let dur = clip.effective_duration_ms();
        if playhead_ms == start.saturating_add(dur) {
            return Some((last_idx, clip.effective_transform_at(dur, self.fps)));
        }
        None
    }

    fn apply_one_op(&mut self, op: &TimelineOp) -> Result<(), TimelineError> {
        match op {
            TimelineOp::AddClip {
                asset_path,
                label,
                duration_ms,
                insert_at,
            } => {
                self.require_v1_unlocked()?;
                if *duration_ms == 0 {
                    return Err(TimelineError::InvalidOp(
                        "clip duration_ms must be greater than 0".to_owned(),
                    ));
                }
                let clip = VideoTrackClip::new(asset_path.clone(), label.clone(), *duration_ms);
                match insert_at {
                    Some(idx) if *idx <= self.video_clips.len() => {
                        self.video_clips.insert(*idx, clip);
                    }
                    Some(idx) => {
                        return Err(TimelineError::InvalidOp(format!(
                            "insert_at index {idx} out of bounds for {} clips",
                            self.video_clips.len()
                        )));
                    }
                    None => self.video_clips.push(clip),
                }
                Ok(())
            }
            TimelineOp::SplitAt { timeline_ms } => {
                self.require_v1_unlocked()?;
                let idx = self.clip_index_at_ms(*timeline_ms).ok_or_else(|| {
                    TimelineError::InvalidOp(format!(
                        "no clip spans timeline timestamp {timeline_ms}ms"
                    ))
                })?;
                let clip_start = self.clip_start_ms(idx);
                let offset_ms = timeline_ms.saturating_sub(clip_start);
                let orig = self.video_clips[idx].clone();
                let eff_dur = orig.effective_duration_ms();
                if offset_ms < 50 || eff_dur.saturating_sub(offset_ms) < 50 {
                    return Err(TimelineError::InvalidOp(format!(
                        "split timestamp {timeline_ms}ms is too close to clip boundary"
                    )));
                }
                let speed = if orig.speed.is_finite() && orig.speed > 0.05 {
                    f64::from(orig.speed)
                } else {
                    1.0
                };
                let delta_src = ((offset_ms as f64) * speed).round() as u64;
                let split_src_ms = orig
                    .source_in_ms
                    .saturating_add(delta_src)
                    .clamp(orig.source_in_ms + 1, orig.source_out_ms.saturating_sub(1));
                if split_src_ms <= orig.source_in_ms || split_src_ms >= orig.source_out_ms {
                    return Err(TimelineError::InvalidOp(
                        "unable to split clip with zero-length half".to_owned(),
                    ));
                }

                let (left_kfs, right_kfs) = split_clip_keyframes(&orig.keyframes, offset_ms);

                self.video_clips[idx].source_out_ms = split_src_ms;
                self.video_clips[idx].keyframes = left_kfs;
                let mut right = orig;
                right.clip_id = format!("clip-{}", ulid::Ulid::new());
                right.source_in_ms = split_src_ms;
                right.transition_in = TransitionKind::Cut;
                right.transition_ms = 0;
                // Keep existing names stable even when an earlier segment is split again.
                let mut base = right.label.as_str();
                while let Some((prefix, number)) = base
                    .strip_suffix(')')
                    .and_then(|s| s.rsplit_once(" (Part "))
                    && number.parse::<usize>().is_ok()
                {
                    base = prefix;
                }
                let mut part = 2;
                let mut label = format!("{base} (Part {part})");
                while self.video_clips.iter().any(|clip| clip.label == label) {
                    part += 1;
                    label = format!("{base} (Part {part})");
                }
                right.label = label;
                right.keyframes = right_kfs;
                self.video_clips.insert(idx + 1, right);
                Ok(())
            }
            TimelineOp::TrimClip {
                clip_id,
                source_in_ms,
                source_out_ms,
            } => {
                self.require_v1_unlocked()?;
                if source_out_ms <= source_in_ms {
                    return Err(TimelineError::InvalidOp(
                        "source_out_ms must be greater than source_in_ms".to_owned(),
                    ));
                }
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                let old_in = clip.source_in_ms;
                let speed = if clip.speed.is_finite() && clip.speed > 0.05 {
                    f64::from(clip.speed)
                } else {
                    1.0
                };
                clip.source_in_ms = *source_in_ms;
                clip.source_out_ms = *source_out_ms;
                let new_dur_ms = clip.effective_duration_ms();
                clip.keyframes = shift_keyframes_for_trim(
                    &clip.keyframes,
                    old_in,
                    *source_in_ms,
                    new_dur_ms,
                    speed,
                );
                Ok(())
            }
            TimelineOp::ReorderClip { from_idx, to_idx } => {
                self.require_v1_unlocked()?;
                let len = self.video_clips.len();
                if *from_idx >= len || *to_idx >= len {
                    return Err(TimelineError::InvalidOp(format!(
                        "reorder indices ({from_idx} -> {to_idx}) out of bounds for {len} clips"
                    )));
                }
                if from_idx != to_idx {
                    let clip = self.video_clips.remove(*from_idx);
                    self.video_clips.insert(*to_idx, clip);
                }
                Ok(())
            }
            TimelineOp::DeleteClip { clip_id, ripple } => {
                self.require_v1_unlocked()?;
                let pos = self
                    .video_clips
                    .iter()
                    .position(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                let removed = self.video_clips.remove(pos);
                if *ripple {
                    let shift_ms = removed.effective_duration_ms();
                    let cut_start = self.clip_start_ms(pos);
                    for ov in &mut self.overlays {
                        if ov.start_ms >= cut_start {
                            ov.start_ms = ov.start_ms.saturating_sub(shift_ms);
                        }
                    }
                    for cap in &mut self.captions {
                        if cap.start_ms >= cut_start {
                            cap.start_ms = cap.start_ms.saturating_sub(shift_ms);
                            cap.end_ms = cap.end_ms.saturating_sub(shift_ms);
                        }
                    }
                }
                Ok(())
            }
            TimelineOp::SetTransition {
                clip_id,
                kind,
                duration_ms,
            } => {
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                clip.transition_in = *kind;
                clip.transition_ms = if *kind == TransitionKind::Cut {
                    0
                } else {
                    (*duration_ms).clamp(50, 4_000)
                };
                Ok(())
            }
            TimelineOp::SetColor { clip_id, color } => {
                if !color.exposure.is_finite()
                    || !color.contrast.is_finite()
                    || !color.saturation.is_finite()
                    || !color.temperature.is_finite()
                {
                    return Err(TimelineError::InvalidOp(
                        "color grade parameters must be finite numbers".to_owned(),
                    ));
                }
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                clip.color = ClipColorGrade {
                    exposure: color.exposure.clamp(-1.0, 1.0),
                    contrast: color.contrast.clamp(0.0, 3.0),
                    saturation: color.saturation.clamp(0.0, 3.0),
                    temperature: color.temperature.clamp(-1.0, 1.0),
                    lut_path: color.lut_path.clone(),
                };
                Ok(())
            }
            TimelineOp::SetTransform { clip_id, transform } => {
                if !transform.scale.is_finite()
                    || !transform.x_offset.is_finite()
                    || !transform.y_offset.is_finite()
                    || !transform.rotation_deg.is_finite()
                    || !transform.opacity.is_finite()
                    || !transform.crop.top.is_finite()
                    || !transform.crop.right.is_finite()
                    || !transform.crop.bottom.is_finite()
                    || !transform.crop.left.is_finite()
                {
                    return Err(TimelineError::InvalidOp(
                        "transform parameters must be finite numbers".to_owned(),
                    ));
                }
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                clip.transform = ClipTransform {
                    scale: transform.scale.clamp(0.1, 5.0),
                    x_offset: transform.x_offset.clamp(-1.0, 1.0),
                    y_offset: transform.y_offset.clamp(-1.0, 1.0),
                    ken_burns_end_scale: transform
                        .ken_burns_end_scale
                        .filter(|v| v.is_finite())
                        .map(|v| v.clamp(0.1, 5.0)),
                    flip_x: transform.flip_x,
                    flip_y: transform.flip_y,
                    rotation_deg: transform.rotation_deg.clamp(-360.0, 360.0),
                    opacity: transform.opacity.clamp(0.0, 1.0),
                    crop: ClipCrop {
                        top: transform.crop.top.clamp(0.0, 0.45),
                        right: transform.crop.right.clamp(0.0, 0.45),
                        bottom: transform.crop.bottom.clamp(0.0, 0.45),
                        left: transform.crop.left.clamp(0.0, 0.45),
                    },
                    motion_preset: transform.motion_preset,
                };
                Ok(())
            }
            TimelineOp::SetAudio {
                clip_id,
                speed,
                gain_db,
                fade_in_ms,
                fade_out_ms,
                muted,
            } => {
                if !speed.is_finite() || !gain_db.is_finite() {
                    return Err(TimelineError::InvalidOp(
                        "audio speed and gain_db must be finite numbers".to_owned(),
                    ));
                }
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                clip.speed = speed.clamp(0.25, 4.0);
                clip.gain_db = gain_db.clamp(-60.0, 24.0);
                clip.fade_in_ms = *fade_in_ms;
                clip.fade_out_ms = *fade_out_ms;
                clip.muted = *muted;
                Ok(())
            }
            TimelineOp::AddOverlay { overlay } => {
                if overlay.duration_ms == 0 {
                    return Err(TimelineError::InvalidOp(
                        "overlay duration_ms must be greater than 0".to_owned(),
                    ));
                }
                if !overlay.x_norm.is_finite()
                    || !overlay.y_norm.is_finite()
                    || !overlay.scale.is_finite()
                    || !overlay.opacity.is_finite()
                {
                    return Err(TimelineError::InvalidOp(
                        "overlay numeric parameters must be finite numbers".to_owned(),
                    ));
                }
                if let Some(existing) = self
                    .overlays
                    .iter_mut()
                    .find(|o| o.overlay_id == overlay.overlay_id)
                {
                    existing.clone_from(overlay);
                } else {
                    self.overlays.push(overlay.clone());
                }
                Ok(())
            }
            TimelineOp::RemoveOverlay { overlay_id } => {
                let pos = self
                    .overlays
                    .iter()
                    .position(|o| o.overlay_id == *overlay_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(overlay_id.clone()))?;
                self.overlays.remove(pos);
                Ok(())
            }
            TimelineOp::AddAudioBed { track } => {
                if track.duration_ms == 0 {
                    return Err(TimelineError::InvalidOp(
                        "audio track duration_ms must be greater than 0".to_owned(),
                    ));
                }
                if !track.gain_db.is_finite() {
                    return Err(TimelineError::InvalidOp(
                        "audio track gain_db must be a finite number".to_owned(),
                    ));
                }
                if let Some(existing) = self
                    .audio_tracks
                    .iter_mut()
                    .find(|a| a.track_id == track.track_id)
                {
                    existing.clone_from(track);
                } else {
                    self.audio_tracks.push(track.clone());
                }
                Ok(())
            }
            TimelineOp::UpdateCaption {
                cue_id,
                start_ms,
                end_ms,
                text,
            } => {
                if end_ms <= start_ms {
                    return Err(TimelineError::InvalidOp(
                        "caption end_ms must be greater than start_ms".to_owned(),
                    ));
                }
                if let Some(existing) = self.captions.iter_mut().find(|c| c.cue_id == *cue_id) {
                    existing.start_ms = *start_ms;
                    existing.end_ms = *end_ms;
                    existing.text.clone_from(text);
                } else {
                    self.captions.push(CaptionClip {
                        cue_id: cue_id.clone(),
                        start_ms: *start_ms,
                        end_ms: *end_ms,
                        text: text.clone(),
                    });
                }
                self.captions.sort_by_key(|c| c.start_ms);
                Ok(())
            }
            TimelineOp::SlipClip {
                clip_id,
                delta_source_ms,
                source_total_ms,
            } => {
                self.require_v1_unlocked()?;
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                let (new_in, new_out) =
                    edit_model::preview_slip_clip(clip, *delta_source_ms, *source_total_ms);
                clip.source_in_ms = new_in;
                clip.source_out_ms = new_out;
                Ok(())
            }
            TimelineOp::SetTrackLock { track_id, locked } => {
                let clean_id = track_id.trim();
                if clean_id.is_empty() {
                    return Err(TimelineError::InvalidOp(
                        "track_id must not be empty".to_owned(),
                    ));
                }
                if let Some(existing) = self
                    .tracks
                    .iter_mut()
                    .find(|t| t.track_id.eq_ignore_ascii_case(clean_id))
                {
                    existing.locked = *locked;
                } else {
                    let mut state = TrackState::new(clean_id);
                    state.locked = *locked;
                    self.tracks.push(state);
                }
                Ok(())
            }
            TimelineOp::SetCanvasSpec { width, height, fps } => {
                if !(160..=7680).contains(width) {
                    return Err(TimelineError::InvalidOp(format!(
                        "canvas width {width} out of supported range 160..=7680"
                    )));
                }
                if !(160..=4320).contains(height) {
                    return Err(TimelineError::InvalidOp(format!(
                        "canvas height {height} out of supported range 160..=4320"
                    )));
                }
                if !(1..=120).contains(fps) {
                    return Err(TimelineError::InvalidOp(format!(
                        "canvas fps {fps} out of supported range 1..=120"
                    )));
                }
                self.width = *width;
                self.height = *height;
                self.fps = *fps;
                Ok(())
            }
            TimelineOp::SetTrackState {
                track_id,
                visible,
                locked,
                muted,
                solo,
            } => {
                let clean_id = track_id.trim();
                if clean_id.is_empty() {
                    return Err(TimelineError::InvalidOp(
                        "track_id must not be empty".to_owned(),
                    ));
                }
                if let Some(existing) = self
                    .tracks
                    .iter_mut()
                    .find(|t| t.track_id.eq_ignore_ascii_case(clean_id))
                {
                    if let Some(v) = visible {
                        existing.visible = *v;
                    }
                    if let Some(l) = locked {
                        existing.locked = *l;
                    }
                    if let Some(m) = muted {
                        existing.muted = *m;
                    }
                    if let Some(s) = solo {
                        existing.solo = *s;
                    }
                } else {
                    let mut state = TrackState::new(clean_id);
                    if let Some(v) = visible {
                        state.visible = *v;
                    }
                    if let Some(l) = locked {
                        state.locked = *l;
                    }
                    if let Some(m) = muted {
                        state.muted = *m;
                    }
                    if let Some(s) = solo {
                        state.solo = *s;
                    }
                    self.tracks.push(state);
                }
                Ok(())
            }
            TimelineOp::SetClipSyncLink { clip_id, sync_link } => {
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                clip.sync_link = sync_link
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                Ok(())
            }
            TimelineOp::SetMarker { marker } => {
                if marker.marker_id.trim().is_empty() {
                    return Err(TimelineError::InvalidOp(
                        "marker_id must not be empty".to_owned(),
                    ));
                }
                if let Some(existing) = self
                    .markers
                    .iter_mut()
                    .find(|m| m.marker_id == marker.marker_id)
                {
                    existing.clone_from(marker);
                } else {
                    self.markers.push(marker.clone());
                }
                self.markers.sort_by_key(|m| m.timeline_ms);
                Ok(())
            }
            TimelineOp::SetMotionPreset { clip_id, preset } => {
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                clip.transform.motion_preset = *preset;
                Ok(())
            }
            TimelineOp::SetKeyframes { clip_id, keyframes } => {
                for kf in keyframes {
                    if kf.property.trim().is_empty() || !kf.value.is_finite() {
                        return Err(TimelineError::InvalidOp(
                            "keyframes require non-empty property and finite value".to_owned(),
                        ));
                    }
                }
                let clip = self
                    .video_clips
                    .iter_mut()
                    .find(|c| c.clip_id == *clip_id)
                    .ok_or_else(|| TimelineError::ClipNotFound(clip_id.clone()))?;
                let mut sorted = keyframes.clone();
                sorted.sort_by(|a, b| {
                    a.time_ms
                        .cmp(&b.time_ms)
                        .then_with(|| a.property.cmp(&b.property))
                });
                clip.keyframes = sorted;
                Ok(())
            }
        }
    }
}

fn split_clip_keyframes(
    keyframes: &[ClipKeyframe],
    offset_ms: u64,
) -> (Vec<ClipKeyframe>, Vec<ClipKeyframe>) {
    if keyframes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut left: Vec<ClipKeyframe> = keyframes
        .iter()
        .filter(|kf| kf.time_ms <= offset_ms)
        .cloned()
        .collect();
    let mut right: Vec<ClipKeyframe> = keyframes
        .iter()
        .filter(|kf| kf.time_ms >= offset_ms)
        .map(|kf| ClipKeyframe {
            time_ms: kf.time_ms.saturating_sub(offset_ms),
            property: kf.property.clone(),
            value: kf.value,
            easing: kf.easing,
        })
        .collect();

    let props: BTreeSet<&str> = keyframes.iter().map(|kf| kf.property.as_str()).collect();
    for prop in props {
        let has_before = keyframes
            .iter()
            .any(|kf| kf.property == prop && kf.time_ms < offset_ms);
        let has_after = keyframes
            .iter()
            .any(|kf| kf.property == prop && kf.time_ms > offset_ms);
        let has_exact = keyframes
            .iter()
            .any(|kf| kf.property == prop && kf.time_ms == offset_ms);
        if has_before && has_after && !has_exact {
            let boundary_val = sample_keyframe_value(keyframes, prop, offset_ms, 0.0);
            let boundary_easing = keyframes
                .iter()
                .filter(|kf| kf.property == prop && kf.time_ms < offset_ms)
                .max_by_key(|kf| kf.time_ms)
                .map_or(KeyframeEasing::Linear, |kf| kf.easing);
            left.push(ClipKeyframe {
                time_ms: offset_ms,
                property: prop.to_owned(),
                value: boundary_val,
                easing: boundary_easing,
            });
            right.push(ClipKeyframe {
                time_ms: 0,
                property: prop.to_owned(),
                value: boundary_val,
                easing: boundary_easing,
            });
        }
    }

    left.sort_by(|a, b| {
        a.time_ms
            .cmp(&b.time_ms)
            .then_with(|| a.property.cmp(&b.property))
    });
    right.sort_by(|a, b| {
        a.time_ms
            .cmp(&b.time_ms)
            .then_with(|| a.property.cmp(&b.property))
    });
    (left, right)
}

fn shift_keyframes_for_trim(
    keyframes: &[ClipKeyframe],
    old_in_ms: u64,
    new_in_ms: u64,
    new_dur_ms: u64,
    speed: f64,
) -> Vec<ClipKeyframe> {
    if keyframes.is_empty() {
        return Vec::new();
    }
    let mut shifted = Vec::with_capacity(keyframes.len());
    if new_in_ms >= old_in_ms {
        let trim_shift = (((new_in_ms - old_in_ms) as f64) / speed).round() as u64;
        for kf in keyframes {
            if kf.time_ms >= trim_shift {
                let adjusted = kf.time_ms - trim_shift;
                if adjusted <= new_dur_ms {
                    shifted.push(ClipKeyframe {
                        time_ms: adjusted,
                        property: kf.property.clone(),
                        value: kf.value,
                        easing: kf.easing,
                    });
                }
            }
        }
    } else {
        let extend_shift = (((old_in_ms - new_in_ms) as f64) / speed).round() as u64;
        for kf in keyframes {
            let adjusted = kf.time_ms.saturating_add(extend_shift);
            if adjusted <= new_dur_ms {
                shifted.push(ClipKeyframe {
                    time_ms: adjusted,
                    property: kf.property.clone(),
                    value: kf.value,
                    easing: kf.easing,
                });
            }
        }
    }
    shifted.sort_by(|a, b| {
        a.time_ms
            .cmp(&b.time_ms)
            .then_with(|| a.property.cmp(&b.property))
    });
    shifted
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TimelineOp {
    AddClip {
        asset_path: PathBuf,
        label: String,
        duration_ms: u64,
        insert_at: Option<usize>,
    },
    SplitAt {
        timeline_ms: u64,
    },
    TrimClip {
        clip_id: String,
        source_in_ms: u64,
        source_out_ms: u64,
    },
    ReorderClip {
        from_idx: usize,
        to_idx: usize,
    },
    DeleteClip {
        clip_id: String,
        ripple: bool,
    },
    SetTransition {
        clip_id: String,
        kind: TransitionKind,
        duration_ms: u64,
    },
    SetColor {
        clip_id: String,
        color: ClipColorGrade,
    },
    SetTransform {
        clip_id: String,
        transform: ClipTransform,
    },
    SetAudio {
        clip_id: String,
        speed: f32,
        gain_db: f32,
        fade_in_ms: u64,
        fade_out_ms: u64,
        muted: bool,
    },
    AddOverlay {
        overlay: OverlayClip,
    },
    RemoveOverlay {
        overlay_id: String,
    },
    AddAudioBed {
        track: AudioTrackClip,
    },
    UpdateCaption {
        cue_id: String,
        start_ms: u64,
        end_ms: u64,
        text: String,
    },
    SlipClip {
        clip_id: String,
        delta_source_ms: i64,
        source_total_ms: Option<u64>,
    },
    SetTrackLock {
        track_id: String,
        locked: bool,
    },
    SetMarker {
        marker: TimelineMarker,
    },
    SetMotionPreset {
        clip_id: String,
        preset: MotionPreset,
    },
    SetKeyframes {
        clip_id: String,
        keyframes: Vec<ClipKeyframe>,
    },
    SetCanvasSpec {
        width: u32,
        height: u32,
        fps: u32,
    },
    SetTrackState {
        track_id: String,
        visible: Option<bool>,
        locked: Option<bool>,
        muted: Option<bool>,
        solo: Option<bool>,
    },
    SetClipSyncLink {
        clip_id: String,
        sync_link: Option<String>,
    },
}

/// A proposed bundle of timeline edits (for example from an AI assistant) that can be reviewed
/// and applied wholly or partially as a single atomic undo revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineSuggestionBatch {
    pub id: String,
    pub author: String,
    pub summary: String,
    pub ops: Vec<TimelineOp>,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineRevision {
    /// Display attribution supplied by the local helper process, never used for authorization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<String>,
    pub revision: u64,
    pub actor: String,
    pub summary: String,
    pub timestamp: String,
    pub timeline: ProjectTimeline,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineHistory {
    #[serde(default)]
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history_slot: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeline_id: Option<String>,
    #[serde(skip)]
    base: Option<(u64, u64)>,
    pub current: TimelineRevision,
    #[serde(default)]
    undo_stack: Vec<TimelineRevision>,
    #[serde(default)]
    redo_stack: Vec<TimelineRevision>,
}

impl TimelineHistory {
    /// Creates a new timeline history starting at revision `1`.
    pub fn new(timeline: ProjectTimeline) -> Self {
        Self {
            generation: 1,
            history_slot: None,
            timeline_id: Some(ulid::Ulid::new().to_string()),
            base: None,
            current: TimelineRevision {
                revision: 1,
                helper: None,
                actor: "Studio".to_owned(),
                summary: "Initial timeline".to_owned(),
                timestamp: jiff::Timestamp::now().to_string(),
                timeline,
            },
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Canonical timeline JSON file inside `project_dir/work/timeline.json`.
    pub fn timeline_file(project_dir: &Path) -> PathBuf {
        project_dir.join("work").join("timeline.json")
    }

    /// Validates and applies a batch of `TimelineOp`s atomically on a cloned timeline.
    /// If any op fails, the current state and undo/redo stacks remain untouched.
    pub fn apply_ops(
        &mut self,
        actor: &str,
        summary: &str,
        ops: &[TimelineOp],
    ) -> Result<u64, TimelineError> {
        if ops.is_empty() {
            return Err(TimelineError::InvalidOp(
                "ops batch must not be empty".to_owned(),
            ));
        }
        let mut next_timeline = self.current.timeline.clone();
        for op in ops {
            next_timeline.apply_one_op(op)?;
        }
        Ok(self.commit_timeline(actor, summary, next_timeline))
    }

    /// Records `next_timeline` as a new revision (one undo step), for edits computed outside
    /// `TimelineOp`, such as [`ProjectTimeline::plan_source_cuts`]. Returns the new revision.
    pub fn commit_timeline(
        &mut self,
        actor: &str,
        summary: &str,
        next_timeline: ProjectTimeline,
    ) -> u64 {
        let prior = self.current.clone();
        self.undo_stack.push(prior);
        if self.undo_stack.len() > MAX_UNDO_STEPS {
            let overflow = self.undo_stack.len() - MAX_UNDO_STEPS;
            self.undo_stack.drain(0..overflow);
        }
        self.redo_stack.clear();

        self.generation = self.generation.max(self.current.revision).saturating_add(1);
        let next_rev = self.generation;
        self.current = TimelineRevision {
            helper: std::env::var("CLIPNIC_TIMELINE_HELPER").ok().filter(|id| {
                !id.is_empty()
                    && id.len() <= 64
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            }),
            revision: next_rev,
            actor: actor.to_owned(),
            summary: summary.to_owned(),
            timestamp: jiff::Timestamp::now().to_string(),
            timeline: next_timeline,
        };
        next_rev
    }

    /// Applies all operations in `batch` (when `accepted_indices` is `None`) or the selected
    /// subset in order, collapsing all accepted ops into one atomic undo revision attributed
    /// to `batch.author`. Rejects empty selections or out-of-bounds indices without mutating state.
    pub fn apply_suggestion_batch(
        &mut self,
        batch: &TimelineSuggestionBatch,
        accepted_indices: Option<&[usize]>,
    ) -> Result<u64, TimelineError> {
        let selected: Vec<TimelineOp> = match accepted_indices {
            None => {
                if batch.ops.is_empty() {
                    return Err(TimelineError::InvalidOp(
                        "suggestion batch has no ops to apply".to_owned(),
                    ));
                }
                batch.ops.clone()
            }
            Some(indices) => {
                if indices.is_empty() {
                    return Err(TimelineError::InvalidOp(
                        "accepted_indices must not be empty".to_owned(),
                    ));
                }
                let mut chosen = Vec::with_capacity(indices.len());
                for &idx in indices {
                    let op = batch.ops.get(idx).ok_or_else(|| {
                        TimelineError::InvalidOp(format!(
                            "suggestion op index {idx} out of bounds for {} ops",
                            batch.ops.len()
                        ))
                    })?;
                    chosen.push(op.clone());
                }
                chosen
            }
        };

        let summary = format!("[batch:{}] {}", batch.id, batch.summary);
        self.apply_ops(&batch.author, &summary, &selected)
    }

    /// Restores the most recent revision from the undo stack, pushing current onto redo.
    pub fn undo(&mut self) -> Option<u64> {
        let prev = self.undo_stack.pop()?;
        self.generation = self.generation.saturating_add(1);
        let cur = std::mem::replace(&mut self.current, prev);
        self.redo_stack.push(cur);
        Some(self.current.revision)
    }

    /// Reapplies the most recent undone revision from the redo stack.
    pub fn redo(&mut self) -> Option<u64> {
        let next = self.redo_stack.pop()?;
        self.generation = self.generation.saturating_add(1);
        let cur = std::mem::replace(&mut self.current, next);
        self.undo_stack.push(cur);
        Some(self.current.revision)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_count(&self) -> usize {
        self.undo_stack.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(time_ms: u64, property: &str, value: f32, easing: KeyframeEasing) -> ClipKeyframe {
        ClipKeyframe {
            time_ms,
            property: property.into(),
            value,
            easing,
        }
    }

    #[test]
    fn double_speed_trim_and_extension_shift_local_keys() {
        use KeyframeEasing::{EaseIn, EaseOut, Hold};
        let keys = [
            key(400, "scale", 1.0, EaseIn),
            key(500, "scale", 1.25, Hold),
            key(900, "scale", 1.5, EaseOut),
        ];
        let trimmed = shift_keyframes_for_trim(&keys, 0, 1000, 400, 2.0);
        assert_eq!(
            trimmed,
            [key(0, "scale", 1.25, Hold), key(400, "scale", 1.5, EaseOut)]
        );
        assert_eq!(
            shift_keyframes_for_trim(&trimmed, 1000, 0, 900, 2.0),
            keys[1..]
        );
    }

    #[test]
    fn split_keeps_exact_key_on_both_sides_and_interpolates_other_property() {
        use KeyframeEasing::{EaseIn, Hold, Linear};
        let keys = [
            key(0, "scale", 1.0, Linear),
            key(0, "x", 0.0, Linear),
            key(500, "scale", 1.25, Hold),
            key(1000, "scale", 2.0, EaseIn),
            key(1000, "x", 1.0, EaseIn),
        ];
        let (left, right) = split_clip_keyframes(&keys, 500);
        assert_eq!(
            left,
            [
                keys[0].clone(),
                keys[1].clone(),
                keys[2].clone(),
                key(500, "x", 0.5, Linear)
            ]
        );
        assert_eq!(
            right,
            [
                key(0, "scale", 1.25, Hold),
                key(0, "x", 0.5, Linear),
                key(500, "scale", 2.0, EaseIn),
                key(500, "x", 1.0, EaseIn)
            ]
        );
    }

    #[test]
    fn dissolve_overlaps_adjacent_clips() {
        let mut timeline = ProjectTimeline::default();
        let first = VideoTrackClip::new("a.mp4".into(), "A".into(), 2000);
        let mut second = VideoTrackClip::new("b.mp4".into(), "B".into(), 2000);
        second.transition_in = TransitionKind::Dissolve;
        second.transition_ms = 400;
        timeline.video_clips = vec![first, second];
        assert_eq!(timeline.clip_start_ms(1), 1600);
        assert_eq!(timeline.total_duration_ms(), 3600);
    }

    #[test]
    fn transition_and_motion_names_accept_canonical_and_compact_forms() {
        use MotionPreset as M;
        use TransitionKind as T;
        for (name, expected) in [
            ("cut", T::Cut),
            ("none", T::Cut),
            ("fade", T::Fade),
            ("dissolve", T::Dissolve),
            ("wipe-left", T::WipeLeft),
            ("wipe-right", T::WipeRight),
            ("slide-left", T::SlideLeft),
            ("smooth-left", T::SmoothLeft),
            ("circle-open", T::CircleOpen),
            ("fade-white", T::FadeWhite),
            ("radial", T::Radial),
            ("diag-tl", T::DiagTl),
            ("zoom-in", T::ZoomIn),
        ] {
            assert_eq!(T::parse(name), Some(expected), "{name}");
            assert_eq!(T::parse(&name.replace('-', "")), Some(expected), "{name}");
        }
        for (name, expected) in [
            ("none", M::None),
            ("off", M::None),
            ("slow-push-in", M::SlowPushIn),
            ("slow-pull-out", M::SlowPullOut),
            ("proof-punch-in", M::ProofPunchIn),
            ("detail-glide-left", M::DetailGlideLeft),
            ("detail-glide-right", M::DetailGlideRight),
            ("stakes-push", M::StakesPush),
            ("comprehension-hold", M::ComprehensionHold),
        ] {
            assert_eq!(M::parse(name), Some(expected), "{name}");
            assert_eq!(M::parse(&name.replace('-', "")), Some(expected), "{name}");
        }
    }

    #[test]
    fn repeated_splits_use_distinct_part_numbers() {
        let mut timeline = ProjectTimeline::default();
        timeline
            .video_clips
            .push(VideoTrackClip::new("a.mp4".into(), "Opener".into(), 4000));
        let mut hist = TimelineHistory::new(timeline);
        for timeline_ms in [2000, 3000, 1000] {
            hist.apply_ops("test", "split", &[TimelineOp::SplitAt { timeline_ms }])
                .expect("split");
        }
        let labels: Vec<_> = hist
            .current
            .timeline
            .video_clips
            .iter()
            .map(|c| c.label.as_str())
            .collect();
        assert_eq!(
            labels,
            [
                "Opener",
                "Opener (Part 4)",
                "Opener (Part 2)",
                "Opener (Part 3)"
            ]
        );
    }

    #[test]
    fn ops_split_trim_reorder_transition_color_transform_audio_overlay_and_delete() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let c1 = tmp.path().join("a.mp4");
        let c2 = tmp.path().join("b.mp4");

        let mut hist = TimelineHistory::load_or_init(
            tmp.path(),
            "Demo Edit",
            &[(c1.clone(), "Opening".into(), 4_000)],
        )
        .expect("init");
        assert_eq!(hist.current.timeline.video_clips.len(), 1);
        assert_eq!(hist.current.timeline.total_duration_ms(), 4_000);

        let rev2 = hist
            .apply_ops(
                "Editor",
                "Add second clip",
                &[TimelineOp::AddClip {
                    asset_path: c2,
                    label: "B-Roll".into(),
                    duration_ms: 3_000,
                    insert_at: None,
                }],
            )
            .expect("add clip");
        assert_eq!(rev2, 2);
        assert_eq!(hist.current.timeline.total_duration_ms(), 7_000);

        // Split first clip at 2000ms -> 3 clips total.
        hist.apply_ops(
            "Editor",
            "Split opening at 2s",
            &[TimelineOp::SplitAt { timeline_ms: 2_000 }],
        )
        .expect("split");
        assert_eq!(hist.current.timeline.video_clips.len(), 3);
        assert_eq!(hist.current.timeline.video_clips[0].source_out_ms, 2_000);
        assert_eq!(hist.current.timeline.video_clips[1].source_in_ms, 2_000);
        assert_eq!(hist.current.timeline.video_clips[1].source_out_ms, 4_000);

        let id0 = hist.current.timeline.video_clips[0].clip_id.clone();
        let id1 = hist.current.timeline.video_clips[1].clip_id.clone();
        let id2 = hist.current.timeline.video_clips[2].clip_id.clone();

        // Trim, set transition, color, transform, audio, overlay, reorder.
        hist.apply_ops(
            "Editor",
            "Grade and transition",
            &[
                TimelineOp::TrimClip {
                    clip_id: id0.clone(),
                    source_in_ms: 200,
                    source_out_ms: 1_800,
                },
                TimelineOp::SetTransition {
                    clip_id: id1.clone(),
                    kind: TransitionKind::Fade,
                    duration_ms: 400,
                },
                TimelineOp::SetColor {
                    clip_id: id1.clone(),
                    color: ClipColorGrade {
                        exposure: 0.15,
                        contrast: 1.1,
                        saturation: 1.05,
                        temperature: 0.05,
                        lut_path: None,
                    },
                },
                TimelineOp::SetTransform {
                    clip_id: id1.clone(),
                    transform: ClipTransform {
                        scale: 1.1,
                        x_offset: 0.0,
                        y_offset: 0.0,
                        ken_burns_end_scale: Some(1.2),
                        ..ClipTransform::default()
                    },
                },
                TimelineOp::SetAudio {
                    clip_id: id1.clone(),
                    speed: 1.0,
                    gain_db: -2.0,
                    fade_in_ms: 100,
                    fade_out_ms: 150,
                    muted: false,
                },
                TimelineOp::AddOverlay {
                    overlay: OverlayClip {
                        overlay_id: "ov-1".into(),
                        kind: OverlayKind::LowerThird,
                        source_or_text: "Daniel Agrici".into(),
                        start_ms: 500,
                        duration_ms: 2_000,
                        x_norm: 0.05,
                        y_norm: 0.82,
                        scale: 1.0,
                        opacity: 0.95,
                    },
                },
                TimelineOp::ReorderClip {
                    from_idx: 2,
                    to_idx: 1,
                },
            ],
        )
        .expect("batch ops");

        assert_eq!(hist.current.timeline.video_clips[1].clip_id, id2);
        assert_eq!(hist.current.timeline.video_clips[2].clip_id, id1);
        assert_eq!(hist.current.timeline.overlays.len(), 1);
        assert_eq!(
            hist.current.timeline.video_clips[2].transition_in,
            TransitionKind::Fade
        );

        // Delete clip with ripple and verify failed op does not corrupt state.
        let before_err = hist.current.clone();
        assert!(
            hist.apply_ops(
                "Editor",
                "Bad trim",
                &[TimelineOp::TrimClip {
                    clip_id: id0.clone(),
                    source_in_ms: 900,
                    source_out_ms: 400,
                }],
            )
            .is_err()
        );
        assert_eq!(hist.current, before_err);

        hist.apply_ops(
            "Editor",
            "Delete first clip",
            &[TimelineOp::DeleteClip {
                clip_id: id0,
                ripple: true,
            }],
        )
        .expect("delete");
        assert_eq!(hist.current.timeline.video_clips.len(), 2);

        // Atomic save and reload.
        let saved = hist.save_atomic(tmp.path()).expect("save");
        assert!(saved.is_file());
        let reloaded = TimelineHistory::load_or_init(tmp.path(), "Ignored", &[]).expect("reload");
        assert_eq!(reloaded.current, hist.current);
    }

    #[test]
    fn undo_redo_history_caps_at_fifty_steps() {
        let mut hist = TimelineHistory::new(ProjectTimeline::default());
        for i in 0..60u64 {
            hist.apply_ops(
                "Bot",
                &format!("Add clip {i}"),
                &[TimelineOp::AddClip {
                    asset_path: PathBuf::from(format!("clip-{i}.mp4")),
                    label: format!("Clip {i}"),
                    duration_ms: 1_000,
                    insert_at: None,
                }],
            )
            .expect("apply");
        }
        assert_eq!(hist.undo_count(), MAX_UNDO_STEPS);
        assert_eq!(hist.current.timeline.video_clips.len(), 60);

        let rev_after_undo = hist.undo().expect("undo");
        assert_eq!(rev_after_undo, 60);
        assert_eq!(hist.current.timeline.video_clips.len(), 59);
        assert!(hist.can_redo());

        let rev_after_redo = hist.redo().expect("redo");
        assert_eq!(rev_after_redo, 61);
        assert_eq!(hist.current.timeline.video_clips.len(), 60);
        assert!(!hist.can_redo());
    }

    #[test]
    fn cubic_bezier_spring_hold_and_keyframe_sampling() {
        assert!((KeyframeEasing::Linear.evaluate(0.25) - 0.25).abs() < 1e-9);
        assert!((KeyframeEasing::EaseIn.evaluate(0.0)).abs() < 1e-9);
        assert!((KeyframeEasing::EaseIn.evaluate(1.0) - 1.0).abs() < 1e-9);
        assert!(KeyframeEasing::EaseIn.evaluate(0.5) < 0.5);
        assert!(KeyframeEasing::EaseOut.evaluate(0.5) > 0.5);
        assert!((KeyframeEasing::EaseInOut.evaluate(0.5) - 0.5).abs() < 1e-3);

        assert!((KeyframeEasing::Spring.evaluate(0.0)).abs() < 1e-9);
        assert!((KeyframeEasing::Spring.evaluate(1.0) - 1.0).abs() < 1e-9);
        assert!(
            KeyframeEasing::Spring.evaluate(0.26) > 1.0,
            "under-damped spring should slightly overshoot before settling"
        );

        assert!((KeyframeEasing::Spring.evaluate(0.9) - 1.0).abs() < 0.005);
        assert!((KeyframeEasing::Hold.evaluate(0.0)).abs() < 1e-9);
        assert!((KeyframeEasing::Hold.evaluate(0.99)).abs() < 1e-9);
        assert!((KeyframeEasing::Hold.evaluate(1.0) - 1.0).abs() < 1e-9);

        let kfs = vec![
            ClipKeyframe {
                time_ms: 0,
                property: "scale".to_owned(),
                value: 1.0,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 1_000,
                property: "scale".to_owned(),
                value: 2.0,
                easing: KeyframeEasing::Hold,
            },
            ClipKeyframe {
                time_ms: 2_000,
                property: "scale".to_owned(),
                value: 3.0,
                easing: KeyframeEasing::Linear,
            },
        ];
        assert!((sample_keyframe_value(&kfs, "scale", 500, 1.0) - 1.5).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "scale", 1_500, 1.0) - 2.0).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "scale", 2_000, 1.0) - 3.0).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "opacity", 500, 0.8) - 0.8).abs() < 1e-4);

        for (raw, expected) in [
            ("fadewhite", TransitionKind::FadeWhite),
            ("radial", TransitionKind::Radial),
            ("diag-tl", TransitionKind::DiagTl),
            ("zoom-in", TransitionKind::ZoomIn),
        ] {
            assert_eq!(TransitionKind::parse(raw), Some(expected));
            assert!(expected.ffmpeg_xfade_name().is_some());
            assert_ne!(expected.label().len(), 0);
        }
        assert_eq!(
            MotionPreset::parse("slow-push-in"),
            Some(MotionPreset::SlowPushIn)
        );
        assert_eq!(MotionPreset::ComprehensionHold.label(), "Hold");
    }

    #[test]
    fn slip_track_lock_marker_motion_preset_and_keyframe_splitting() {
        let mut hist = TimelineHistory::new(ProjectTimeline::default());
        hist.apply_ops(
            "Editor",
            "Seed clip",
            &[TimelineOp::AddClip {
                asset_path: PathBuf::from("inputs/a.mp4"),
                label: "Main".into(),
                duration_ms: 4_000,
                insert_at: None,
            }],
        )
        .expect("add clip");
        let clip_id = hist.current.timeline.video_clips[0].clip_id.clone();

        // Trim into middle window [1000..3000], then slip +500 -> [1500..3500], then clamp at 4000.
        hist.apply_ops(
            "Editor",
            "Trim and set motion, keyframes, marker",
            &[
                TimelineOp::TrimClip {
                    clip_id: clip_id.clone(),
                    source_in_ms: 1_000,
                    source_out_ms: 3_000,
                },
                TimelineOp::SlipClip {
                    clip_id: clip_id.clone(),
                    delta_source_ms: 500,
                    source_total_ms: Some(4_000),
                },
                TimelineOp::SetMotionPreset {
                    clip_id: clip_id.clone(),
                    preset: MotionPreset::SlowPushIn,
                },
                TimelineOp::SetMarker {
                    marker: TimelineMarker {
                        marker_id: "m1".into(),
                        timeline_ms: 1_000,
                        label: "Beat Drop".into(),
                    },
                },
                TimelineOp::SetKeyframes {
                    clip_id: clip_id.clone(),
                    keyframes: vec![
                        ClipKeyframe {
                            time_ms: 0,
                            property: "scale".into(),
                            value: 1.0,
                            easing: KeyframeEasing::Linear,
                        },
                        ClipKeyframe {
                            time_ms: 2_000,
                            property: "scale".into(),
                            value: 2.0,
                            easing: KeyframeEasing::Linear,
                        },
                    ],
                },
            ],
        )
        .expect("ops");

        let clip = &hist.current.timeline.video_clips[0];
        assert_eq!(clip.source_in_ms, 1_500);
        assert_eq!(clip.source_out_ms, 3_500);
        assert_eq!(clip.transform.motion_preset, MotionPreset::SlowPushIn);
        assert_eq!(hist.current.timeline.markers.len(), 1);

        // Split at 1000ms -> keyframes split cleanly with boundary sample 1.5 on both halves.
        hist.apply_ops(
            "Editor",
            "Split midpoint",
            &[TimelineOp::SplitAt { timeline_ms: 1_000 }],
        )
        .expect("split");
        assert_eq!(hist.current.timeline.video_clips.len(), 2);
        let left_kfs = &hist.current.timeline.video_clips[0].keyframes;
        let right_kfs = &hist.current.timeline.video_clips[1].keyframes;
        assert_eq!(left_kfs.len(), 2);
        assert_eq!(right_kfs.len(), 2);
        assert!((sample_keyframe_value(left_kfs, "scale", 1_000, 0.0) - 1.5).abs() < 1e-4);
        assert!((sample_keyframe_value(right_kfs, "scale", 0, 0.0) - 1.5).abs() < 1e-4);
        assert!((sample_keyframe_value(right_kfs, "scale", 1_000, 0.0) - 2.0).abs() < 1e-4);

        // Lock V1 track -> refuse V1 clip mutations.
        hist.apply_ops(
            "Editor",
            "Lock V1",
            &[TimelineOp::SetTrackLock {
                track_id: "V1".into(),
                locked: true,
            }],
        )
        .expect("lock");
        assert!(hist.current.timeline.is_track_locked("V1"));

        let err = hist
            .apply_ops(
                "Editor",
                "Try slip while locked",
                &[TimelineOp::SlipClip {
                    clip_id: clip_id.clone(),
                    delta_source_ms: 100,
                    source_total_ms: Some(4_000),
                }],
            )
            .expect_err("locked track must refuse slip");
        assert!(err.to_string().contains("track V1 is locked"));

        // Unlock V1 -> clip mutations work again.
        hist.apply_ops(
            "Editor",
            "Unlock V1",
            &[TimelineOp::SetTrackLock {
                track_id: "V1".into(),
                locked: false,
            }],
        )
        .expect("unlock");
        hist.apply_ops(
            "Editor",
            "Slip after unlock",
            &[TimelineOp::SlipClip {
                clip_id,
                delta_source_ms: 5_000,
                source_total_ms: Some(4_000),
            }],
        )
        .expect("slip after unlock");
        assert_eq!(hist.current.timeline.video_clips[0].source_in_ms, 3_000);
        assert_eq!(hist.current.timeline.video_clips[0].source_out_ms, 4_000);
    }

    #[test]
    fn edit_model_magnetic_snapping_trim_and_slip_preview() {
        let mut timeline = ProjectTimeline::default();
        let mut first_clip = VideoTrackClip::new(PathBuf::from("a.mp4"), "A".into(), 3_000);
        first_clip.source_in_ms = 500;
        first_clip.source_out_ms = 2_500;
        let second_clip = VideoTrackClip::new(PathBuf::from("b.mp4"), "B".into(), 2_000);
        timeline.video_clips.push(first_clip.clone());
        timeline.video_clips.push(second_clip);
        timeline.markers.push(TimelineMarker {
            marker_id: "m-snap".into(),
            timeline_ms: 2_350,
            label: "Cue".into(),
        });

        let points = edit_model::build_snap_points_ms(&timeline, 1_200, Some(&first_clip.clip_id));
        assert!(points.contains(&0));
        assert!(points.contains(&1_200));
        assert!(points.contains(&2_350));
        assert!(points.contains(&4_000));

        let (snapped, hit) = edit_model::snap_timeline_ms(2_330, &points, 40);
        assert_eq!(snapped, 2_350);
        assert_eq!(hit, Some(2_350));

        let (unsnapped, miss) = edit_model::snap_timeline_ms(2_500, &points, 40);
        assert_eq!(unsnapped, 2_500);
        assert_eq!(miss, None);

        // Preview right-edge trim of first_clip (start=0, end=2000) dragged +330ms -> snaps to marker at 2350ms.
        let right_prev = edit_model::preview_trim_edge(
            &first_clip,
            0,
            edit_model::TrimEdge::Right,
            330,
            Some(4_000),
            &points,
            40,
            true,
        );
        assert!(right_prev.valid);
        assert_eq!(right_prev.snapped_ms, Some(2_350));
        assert_eq!(right_prev.source_in_ms, 500);
        assert_eq!(right_prev.source_out_ms, 2_850);

        // Slip clamped at source bounds.
        assert_eq!(
            edit_model::preview_slip_clip(&first_clip, -1_000, Some(4_000)),
            (0, 2_000)
        );
        assert_eq!(
            edit_model::preview_slip_clip(&first_clip, 3_000, Some(4_000)),
            (2_000, 4_000)
        );

        // Legacy timeline JSON without v10 fields deserializes with defaults.
        let legacy_json = r#"{
            "schema_version": 1,
            "title": "Legacy",
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "video_clips": [{
                "clip_id": "c-legacy",
                "asset_path": "a.mp4",
                "label": "Old",
                "source_in_ms": 0,
                "source_out_ms": 1000,
                "speed": 1.0,
                "transition_in": "cut",
                "transition_ms": 0,
                "color": {"exposure": 0.0, "contrast": 1.0, "saturation": 1.0, "temperature": 0.0, "lut_path": null},
                "transform": {"scale": 1.0, "x_offset": 0.0, "y_offset": 0.0, "ken_burns_end_scale": null},
                "gain_db": 0.0,
                "fade_in_ms": 0,
                "fade_out_ms": 0,
                "muted": false,
                "generation_meta": null
            }],
            "overlays": [],
            "audio_tracks": [],
            "captions": [],
            "master_lufs": -14.0
        }"#;
        let parsed: ProjectTimeline = serde_json::from_str(legacy_json).expect("legacy json");
        assert_eq!(parsed.video_clips.len(), 1);
        assert!((parsed.video_clips[0].transform.opacity - 1.0).abs() < 1e-6);
        assert_eq!(
            parsed.video_clips[0].transform.motion_preset,
            MotionPreset::None
        );
        assert_eq!(parsed.video_clips[0].sync_link, None);
        assert_eq!(parsed.tracks.len(), 0);
        assert_eq!(parsed.markers.len(), 0);
        assert_eq!(parsed.scenes.len(), 1);
        assert_eq!(parsed.scenes[0].scene_id, "main");
        assert_eq!(parsed.scenes[0].title, "Main Scene");
        assert!(parsed.is_track_visible("V1"));
        assert!(parsed.is_audio_track_audible("A1"));

        // Legacy TrackState JSON without visible defaults to visible = true.
        let legacy_track_json = r#"{"track_id":"V1","locked":false,"muted":true,"solo":false}"#;
        let parsed_track: TrackState =
            serde_json::from_str(legacy_track_json).expect("legacy track state");
        assert!(parsed_track.visible);
        assert!(parsed_track.muted);
    }

    #[test]
    fn track_state_visibility_mute_solo_canvas_spec_and_sync_link_split() {
        let mut hist = TimelineHistory::new(ProjectTimeline::default());
        hist.apply_ops(
            "Editor",
            "Seed clip",
            &[TimelineOp::AddClip {
                asset_path: PathBuf::from("inputs/talk.mp4"),
                label: "Intro".into(),
                duration_ms: 4_000,
                insert_at: None,
            }],
        )
        .expect("add clip");
        let clip_id = hist.current.timeline.video_clips[0].clip_id.clone();

        // SetCanvasSpec validates bounds and updates width/height/fps.
        assert!(
            hist.apply_ops(
                "Editor",
                "Bad width",
                &[TimelineOp::SetCanvasSpec {
                    width: 64,
                    height: 1080,
                    fps: 30,
                }],
            )
            .is_err()
        );
        assert!(
            hist.apply_ops(
                "Editor",
                "Bad fps",
                &[TimelineOp::SetCanvasSpec {
                    width: 1920,
                    height: 1080,
                    fps: 240,
                }],
            )
            .is_err()
        );
        hist.apply_ops(
            "Editor",
            "Switch to vertical 60fps",
            &[TimelineOp::SetCanvasSpec {
                width: 1080,
                height: 1920,
                fps: 60,
            }],
        )
        .expect("canvas spec");
        assert_eq!(hist.current.timeline.width, 1080);
        assert_eq!(hist.current.timeline.height, 1920);
        assert_eq!(hist.current.timeline.fps, 60);

        // SetClipSyncLink + SplitAt preserves sync_link on both halves.
        hist.apply_ops(
            "Editor",
            "Link VO and split",
            &[
                TimelineOp::SetClipSyncLink {
                    clip_id,
                    sync_link: Some("vo-take-3".into()),
                },
                TimelineOp::SplitAt { timeline_ms: 2_000 },
            ],
        )
        .expect("link and split");
        assert_eq!(hist.current.timeline.video_clips.len(), 2);
        assert_eq!(
            hist.current.timeline.video_clips[0].sync_link.as_deref(),
            Some("vo-take-3")
        );
        assert_eq!(
            hist.current.timeline.video_clips[1].sync_link.as_deref(),
            Some("vo-take-3")
        );

        // TrackState defaults and solo/mute/visibility rules.
        let default_track = TrackState::new("V2");
        assert!(default_track.visible);
        assert!(!default_track.locked);
        assert!(!default_track.muted);
        assert!(!default_track.solo);

        hist.apply_ops(
            "Editor",
            "Hide V2, solo A1, mute A2",
            &[
                TimelineOp::SetTrackState {
                    track_id: "V2".into(),
                    visible: Some(false),
                    locked: None,
                    muted: None,
                    solo: Some(true),
                },
                TimelineOp::SetTrackState {
                    track_id: "A1".into(),
                    visible: None,
                    locked: None,
                    muted: Some(false),
                    solo: Some(true),
                },
                TimelineOp::SetTrackState {
                    track_id: "A2".into(),
                    visible: None,
                    locked: None,
                    muted: Some(false),
                    solo: Some(false),
                },
            ],
        )
        .expect("track state");

        let tl = &hist.current.timeline;
        assert!(tl.is_track_visible("V1"));
        assert!(!tl.is_track_visible("V2"));
        assert!(tl.has_any_audio_solo());
        assert!(tl.is_audio_track_audible("A1"));
        assert!(!tl.is_audio_track_audible("A2"));

        // Muting a soloed track makes it inaudible.
        hist.apply_ops(
            "Editor",
            "Mute soloed A1",
            &[TimelineOp::SetTrackState {
                track_id: "A1".into(),
                visible: None,
                locked: None,
                muted: Some(true),
                solo: None,
            }],
        )
        .expect("mute A1");
        assert!(!hist.current.timeline.is_audio_track_audible("A1"));
        assert!(!hist.current.timeline.is_audio_track_audible("A2"));
    }

    #[test]
    fn suggestion_batch_applies_atomically_with_subset_and_rejects_bad_indices() {
        let mut hist = TimelineHistory::new(ProjectTimeline::default());
        let batch = TimelineSuggestionBatch {
            id: "sug-42".into(),
            author: "DirectorAI".into(),
            summary: "Add two clips and marker".into(),
            ops: vec![
                TimelineOp::AddClip {
                    asset_path: PathBuf::from("a.mp4"),
                    label: "A".into(),
                    duration_ms: 2_000,
                    insert_at: None,
                },
                TimelineOp::AddClip {
                    asset_path: PathBuf::from("b.mp4"),
                    label: "B".into(),
                    duration_ms: 3_000,
                    insert_at: None,
                },
                TimelineOp::SetMarker {
                    marker: TimelineMarker {
                        marker_id: "m1".into(),
                        timeline_ms: 1_000,
                        label: "Hook".into(),
                    },
                },
            ],
            created_ms: 1_700_000_000_000,
        };

        // Empty selection and out-of-bounds indices fail cleanly without mutating state.
        let before = hist.current.clone();
        assert!(hist.apply_suggestion_batch(&batch, Some(&[])).is_err());
        assert!(hist.apply_suggestion_batch(&batch, Some(&[0, 9])).is_err());
        assert_eq!(hist.current, before);
        assert_eq!(hist.undo_count(), 0);

        // Partial acceptance applies only selected ops in one atomic undo revision.
        let rev = hist
            .apply_suggestion_batch(&batch, Some(&[0, 2]))
            .expect("partial batch");
        assert_eq!(rev, 2);
        assert_eq!(hist.current.actor, "DirectorAI");
        assert_eq!(
            hist.current.summary,
            "[batch:sug-42] Add two clips and marker"
        );
        assert_eq!(hist.current.timeline.video_clips.len(), 1);
        assert_eq!(hist.current.timeline.markers.len(), 1);
        assert_eq!(hist.undo_count(), 1);

        // Single undo reverts the whole batch cleanly.
        hist.undo().expect("undo batch");
        assert_eq!(hist.current.timeline.video_clips.len(), 0);
        assert_eq!(hist.current.timeline.markers.len(), 0);

        // Full acceptance (None) applies all 3 ops as one revision.
        let rev_full = hist
            .apply_suggestion_batch(&batch, None)
            .expect("full batch");
        assert_eq!(rev_full, 4); // Discarded edit and undo consumed separate generations.
        assert_eq!(hist.current.timeline.video_clips.len(), 2);
        assert_eq!(hist.current.timeline.markers.len(), 1);
        assert_eq!(hist.undo_count(), 1);
    }

    #[test]
    fn smart_zoom_keyframes_ramp_hold_clamp_and_center() {
        let targets = vec![
            SmartZoomTarget {
                start_ms: 1_000,
                end_ms: 4_000,
                rect_x: 0.0,
                rect_y: 0.0,
                rect_w: 0.5,
                rect_h: 0.5,
                ramp_ms: 300,
                easing: KeyframeEasing::EaseInOut,
            },
            SmartZoomTarget {
                start_ms: 5_000,
                end_ms: 7_000,
                rect_x: 0.85,
                rect_y: 0.85,
                rect_w: 0.1,
                rect_h: 0.1,
                ramp_ms: 250,
                easing: KeyframeEasing::Linear,
            },
        ];

        let kfs = build_smart_zoom_keyframes(&targets);
        assert_ne!(kfs.len(), 0);

        // Before first ramp-in: baseline (1.0, 0.0, 0.0).
        assert!((sample_keyframe_value(&kfs, "scale", 500, 1.0) - 1.0).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "x_offset", 500, 0.0)).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "y_offset", 500, 0.0)).abs() < 1e-4);

        // During first hold [1300..3700]: zoomed 2.0x centered on top-left quadrant (-1.0, -1.0).
        assert!((sample_keyframe_value(&kfs, "scale", 2_500, 1.0) - 2.0).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "x_offset", 2_500, 0.0) - (-1.0)).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "y_offset", 2_500, 0.0) - (-1.0)).abs() < 1e-4);

        // Between targets (4500ms): back to baseline.
        assert!((sample_keyframe_value(&kfs, "scale", 4_500, 1.0) - 1.0).abs() < 1e-4);

        // Second target clamps scale to 3.5 and offsets to +1.0.
        assert!((sample_keyframe_value(&kfs, "scale", 6_000, 1.0) - 3.5).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "x_offset", 6_000, 0.0) - 1.0).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "y_offset", 6_000, 0.0) - 1.0).abs() < 1e-4);

        // After second ramp-out (7500ms): back to baseline.
        assert!((sample_keyframe_value(&kfs, "scale", 7_500, 1.0) - 1.0).abs() < 1e-4);
        assert!((sample_keyframe_value(&kfs, "x_offset", 7_500, 0.0)).abs() < 1e-4);
    }

    #[test]
    fn rejects_non_finite_overlay_and_audio_bed_floats_and_excludes_caption_track_from_audio_solo()
    {
        let mut hist = TimelineHistory::new(ProjectTimeline::default());
        let base_overlay = OverlayClip {
            overlay_id: "ov-nan".into(),
            kind: OverlayKind::TextTitle,
            source_or_text: "Hello".into(),
            start_ms: 0,
            duration_ms: 1_000,
            x_norm: 0.1,
            y_norm: 0.2,
            scale: 1.0,
            opacity: 1.0,
        };

        let bad_overlays = [
            OverlayClip {
                x_norm: f32::NAN,
                ..base_overlay.clone()
            },
            OverlayClip {
                y_norm: f32::INFINITY,
                ..base_overlay.clone()
            },
            OverlayClip {
                scale: f32::NEG_INFINITY,
                ..base_overlay.clone()
            },
            OverlayClip {
                opacity: f32::NAN,
                ..base_overlay
            },
        ];

        for bad in bad_overlays {
            let err = hist
                .apply_ops(
                    "Editor",
                    "Bad overlay float",
                    &[TimelineOp::AddOverlay { overlay: bad }],
                )
                .expect_err("non-finite overlay float must fail");
            assert!(matches!(err, TimelineError::InvalidOp(_)));
        }
        assert_eq!(hist.current.timeline.overlays.len(), 0);

        for bad_gain in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let err = hist
                .apply_ops(
                    "Editor",
                    "Bad audio gain",
                    &[TimelineOp::AddAudioBed {
                        track: AudioTrackClip {
                            track_id: "bed-nan".into(),
                            asset_path: PathBuf::from("music.wav"),
                            label: "Music".into(),
                            start_ms: 0,
                            duration_ms: 2_000,
                            gain_db: bad_gain,
                            duck_under_voice: false,
                            muted: false,
                        },
                    }],
                )
                .expect_err("non-finite audio gain_db must fail");
            assert!(matches!(err, TimelineError::InvalidOp(_)));
        }
        assert_eq!(hist.current.timeline.audio_tracks.len(), 0);

        // P3-8: Soloing caption track C1 must NOT be treated as an audio track solo.
        hist.apply_ops(
            "Editor",
            "Solo C1 caption track",
            &[TimelineOp::SetTrackState {
                track_id: "C1".into(),
                visible: None,
                locked: None,
                muted: None,
                solo: Some(true),
            }],
        )
        .expect("set C1 state");
        assert!(!hist.current.timeline.has_any_audio_solo());
        assert!(hist.current.timeline.is_audio_track_audible("A1"));
        assert!(hist.current.timeline.is_audio_track_audible("A2"));

        // Soloing a real audio bed track_id (or A1/A2/A3) DOES trigger audio solo.
        hist.apply_ops(
            "Editor",
            "Add and solo custom audio bed",
            &[
                TimelineOp::AddAudioBed {
                    track: AudioTrackClip {
                        track_id: "bed-1".into(),
                        asset_path: PathBuf::from("bed.wav"),
                        label: "Bed".into(),
                        start_ms: 0,
                        duration_ms: 2_000,
                        gain_db: -12.0,
                        duck_under_voice: false,
                        muted: false,
                    },
                },
                TimelineOp::SetTrackState {
                    track_id: "bed-1".into(),
                    visible: None,
                    locked: None,
                    muted: None,
                    solo: Some(true),
                },
            ],
        )
        .expect("solo bed-1");
        assert!(hist.current.timeline.has_any_audio_solo());
        assert!(hist.current.timeline.is_audio_track_audible("bed-1"));
        assert!(!hist.current.timeline.is_audio_track_audible("A1"));
    }

    #[test]
    fn load_if_exists_never_creates_missing_project_dirs_and_loads_existing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing_proj = tmp.path().join("deleted-project");

        let loaded = TimelineHistory::load_if_exists(&missing_proj).expect("load missing");
        assert!(loaded.is_none());
        assert!(
            !missing_proj.exists(),
            "load_if_exists must not resurrect deleted project directories"
        );

        let created = TimelineHistory::load_or_init(&missing_proj, "Restored", &[]).expect("init");
        assert_eq!(created.current.timeline.title, "Restored");

        let loaded_again = TimelineHistory::load_if_exists(&missing_proj)
            .expect("load existing")
            .expect("timeline present");
        assert_eq!(loaded_again.current.timeline.title, "Restored");
    }
}

#[cfg(test)]
mod store_tests {
    use super::*;

    #[test]
    fn stale_after_undo_redo_and_discarded_branch() -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let mut a = TimelineHistory::load_or_init(dir.path(), "test", &[])?;
        let edit =
            |h: &mut TimelineHistory| h.commit_timeline("test", "edit", ProjectTimeline::default());
        let discarded = edit(&mut a);
        a.save_atomic(dir.path())?;
        let mut stale = a.clone();
        a.undo();
        a.save_atomic(dir.path())?;
        a.redo();
        a.save_atomic(dir.path())?;
        edit(&mut stale);
        assert!(stale.save_atomic(dir.path()).is_err());
        a.undo();
        assert!(edit(&mut a) > discarded);
        Ok(())
    }

    #[test]
    fn compact_migration_with_fifty_large_snapshots() -> Result<(), TimelineError> {
        let dir = tempfile::tempdir()?;
        let path = TimelineHistory::timeline_file(dir.path());
        std::fs::create_dir(dir.path().join("work"))?;
        let mut timeline = ProjectTimeline::default();
        for i in 0..300 {
            timeline.video_clips.push(VideoTrackClip::new(
                format!("{i}.mp4").into(),
                "clip".into(),
                1000,
            ));
        }
        let mut h = TimelineHistory::new(timeline);
        for _ in 0..50 {
            h.commit_timeline("test", "edit", h.current.timeline.clone());
        }
        h.undo();
        let mut old = serde_json::to_value(&h)?;
        old.as_object_mut().expect("history").remove("generation");
        std::fs::write(&path, serde_json::to_vec_pretty(&old)?)?;
        let mut migrated = TimelineHistory::load_or_init(dir.path(), "", &[])?;
        migrated.save_atomic(dir.path())?;
        let raw = std::fs::read(&path)?;
        eprintln!("current bytes {}", raw.len());
        assert!(raw.len() < 1024 * 1024);
        assert!(
            serde_json::from_slice::<serde_json::Value>(&raw)?
                .get("undo_stack")
                .is_none()
        );
        let mut reloaded = TimelineHistory::load_or_init(dir.path(), "", &[])?;
        assert_eq!(reloaded.redo(), Some(51));
        assert_eq!(reloaded.undo_count(), 50);
        assert_eq!(reloaded.current.timeline.video_clips.len(), 300);
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    static OVERLAPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn council_linear() {
    for n in [1000, 5000] {
        let t = ProjectTimeline {
            video_clips: vec![VideoTrackClip::new("a".into(), "a".into(), 100); n],
            ..Default::default()
        };
        OVERLAPS.with(|c| c.set(0));
        assert_eq!(t.total_duration_ms(), n as u64 * 100);
        assert_eq!(t.clip_index_at_ms(n as u64 * 100), None);
        let count = OVERLAPS.with(std::cell::Cell::get);
        eprintln!("{n} cuts: {count} overlap evaluations");
        assert!(count <= 2 * n);
    }
}
#[test]
fn council_differential() {
    let mut seed = 42u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed >> 32
    };
    for case in 0..100 {
        let mut t = ProjectTimeline::default();
        for _ in 0..if case == 0 { 0 } else { random() % 30 } {
            let mut c = VideoTrackClip::new("a".into(), "a".into(), random() % 5000);
            c.speed = [0.5, 1., 1.5, 2.][random() as usize % 4];
            if random() & 1 == 0 {
                c.transition_in = TransitionKind::Dissolve;
                c.transition_ms = random() % 2000;
            }
            t.video_clips.push(c);
        }
        let spans: Vec<_> = t
            .video_clips
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let start = t.clip_start_ms(i);
                (start, start.saturating_add(c.effective_duration_ms()))
            })
            .collect();
        let mut total = spans.iter().map(|s| s.1).max().unwrap_or(0);
        if case % 3 == 1 {
            let start_ms = random() % 50000;
            t.audio_tracks.push(AudioTrackClip {
                track_id: "audio".into(),
                asset_path: "a.wav".into(),
                label: "a".into(),
                start_ms,
                duration_ms: 1000,
                gain_db: 0.,
                duck_under_voice: false,
                muted: false,
            });
            total = total.max(start_ms + 1000);
        }
        if case % 3 == 2 {
            let start_ms = random() % 50000;
            t.overlays.push(OverlayClip {
                overlay_id: "overlay".into(),
                kind: OverlayKind::TextTitle,
                source_or_text: "t".into(),
                start_ms,
                duration_ms: 2000,
                x_norm: 0.,
                y_norm: 0.,
                scale: 1.,
                opacity: 1.,
            });
            total = total.max(start_ms + 2000);
        }
        assert_eq!(t.total_duration_ms(), total);
        for ms in spans
            .iter()
            .flat_map(|&(a, b)| [a, b.saturating_sub(1), b])
            .chain([0, total, random() % (total + 1)])
        {
            assert_eq!(
                t.clip_index_at_ms(ms),
                spans.iter().rposition(|&(a, b)| a <= ms && ms < b)
            );
        }
    }
}
