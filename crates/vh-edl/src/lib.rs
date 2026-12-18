mod captions;
mod paths;
mod probe;

pub use captions::render_timeline_captions_ass;
pub use paths::{resolve_edl_paths, resolve_timeline_paths};
pub use probe::probe_has_audio_stream;

use probe::{
    ChildKillGuard, InputFacts, MAX_ERROR_TAIL_CHARS, MAX_FFMPEG_RENDER_SECS,
    format_ffmpeg_error_tail, probe_inputs_concurrently, run_command_bounded, run_progress_child,
};
use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use thiserror::Error;
use vh_core::{ArtifactHash, ConfinedPath};
use vh_media::{MediaError, promote_atomic, reject_url_or_symlink, verify_full_decode};
use vh_timeline::{
    KEYFRAME_EXPORT_SUBSTEPS, MotionPreset, OverlayKind, ProjectTimeline, TransitionKind,
};

#[derive(Debug, Error)]
pub enum EdlError {
    #[error("media error: {0}")]
    Media(#[from] MediaError),

    #[error("core path error: {0}")]
    Core(#[from] vh_core::CoreError),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Cannot deliver {0}: source SHA-256 differs from the recorded artifact")]
    StaleArtifact(String),

    #[error("Cannot deliver {0}: ready ones/ already contains a different file with that name")]
    DeliveryConflict(String),

    #[error("edl has no clips to render")]
    EmptyTimeline,

    #[error("ffmpeg concat/assembly failed: {0}")]
    AssembleFailed(String),

    #[error("ffmpeg render timed out after {timeout_ms}ms: {stderr}")]
    RenderTimeout { timeout_ms: u64, stderr: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineClip {
    pub clip_id: String,
    pub source_path: PathBuf,
    pub video_in_sec: f64,
    pub video_out_sec: f64,
    /// Optional J-cut / L-cut audio offsets relative to video in/out.
    pub audio_in_sec: f64,
    pub audio_out_sec: f64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlayTrack {
    pub overlay_id: String,
    pub source_path: PathBuf,
    pub start_sec: f64,
    pub end_sec: f64,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdlTransitionKind {
    #[default]
    Cut,
    Fade,
    Dissolve,
    WipeLeft,
    WipeRight,
    SlideLeft,
    SmoothLeft,
    CircleOpen,
}

impl EdlTransitionKind {
    /// Returns the `FFmpeg` `xfade` transition name, or `None` for hard cuts.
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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditDecisionList {
    pub schema_version: u32,
    pub clips: Vec<TimelineClip>,
    pub music_bed: Option<PathBuf>,
    pub music_duck_db: f64,
    #[serde(default)]
    pub overlays: Vec<OverlayTrack>,
    #[serde(default)]
    pub crossfade_sec: f64,
    #[serde(default)]
    pub transition: EdlTransitionKind,
}

impl Default for EditDecisionList {
    fn default() -> Self {
        Self {
            schema_version: 1,
            clips: Vec::new(),
            music_bed: None,
            music_duck_db: -22.0,
            overlays: Vec::new(),
            crossfade_sec: 0.0,
            transition: EdlTransitionKind::Cut,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliverySummary {
    pub ready_dir: PathBuf,
    pub handoff_md: PathBuf,
    pub delivered_mp4s: Vec<PathBuf>,
    #[serde(default)]
    pub has_unmeasured: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportPresetKind {
    Youtube4kMaster,
    Youtube1080pFast,
    VerticalShort9x16,
    AudioWavMaster,
    ResolveFcpxml,
    OtioJson,
    KdenliveMlt,
}

impl ExportPresetKind {
    /// Human-readable label for export dialogs and CLI output.
    pub fn label(self) -> &'static str {
        match self {
            Self::Youtube4kMaster => "YouTube 4K Master (2160p)",
            Self::Youtube1080pFast => "YouTube 1080p Fast",
            Self::VerticalShort9x16 => "Vertical Short 9:16 (1080x1920)",
            Self::AudioWavMaster => "Audio WAV Master (48kHz Stereo)",
            Self::ResolveFcpxml => "DaVinci Resolve FCPXML 1.10",
            Self::OtioJson => "OpenTimelineIO JSON",
            Self::KdenliveMlt => "Kdenlive Project (.kdenlive)",
        }
    }

    /// Canonical file extension (without leading dot) for this export preset.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Youtube4kMaster | Self::Youtube1080pFast | Self::VerticalShort9x16 => "mp4",
            Self::AudioWavMaster => "wav",
            Self::ResolveFcpxml => "fcpxml",
            Self::OtioJson => "otio",
            Self::KdenliveMlt => "kdenlive",
        }
    }

    /// Parses an export preset name from CLI flags or UI controls.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "youtube-4k-master" | "4k" | "youtube-4k" => Some(Self::Youtube4kMaster),
            "youtube-1080p-fast" | "1080p" | "fast" => Some(Self::Youtube1080pFast),
            "vertical-short-9x16" | "short" | "9x16" => Some(Self::VerticalShort9x16),
            "audio-wav-master" | "wav" | "audio" => Some(Self::AudioWavMaster),
            "resolve-fcpxml" | "fcpxml" | "resolve" => Some(Self::ResolveFcpxml),
            "otio-json" | "otio" => Some(Self::OtioJson),
            "kdenlive" | "mlt" | "kdenlive-mlt" => Some(Self::KdenliveMlt),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportOptions {
    pub preset: ExportPresetKind,
    pub use_nvenc: bool,
    pub burn_captions_ass: Option<PathBuf>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            preset: ExportPresetKind::Youtube1080pFast,
            use_nvenc: false,
            burn_captions_ass: None,
        }
    }
}

/// Checks if the local `FFmpeg` binary advertises `h264_nvenc` hardware encoding.
pub fn nvenc_available() -> bool {
    vh_media::has_nvenc_encoder()
}

fn finite_clamp_f32(val: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if val.is_finite() {
        val.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

fn finite_non_neg_f64(val: f64, fallback: f64) -> f64 {
    if val.is_finite() {
        val.max(0.0)
    } else {
        fallback.max(0.0)
    }
}

/// RAII guard for temporary `.vh-stage-*` render artifacts so failed encodes, timeouts,
/// promotion errors (`TargetExists`), or panics never leave orphaned staged files on disk.
struct StagedFileGuard {
    path: PathBuf,
    armed: bool,
}

impl StagedFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn remove_now(&self) {
        let _ = std::fs::remove_file(&self.path);
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for StagedFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn validate_ffmpeg_filter_path(path: &Path) -> Result<(), EdlError> {
    let Some(raw) = path.to_str() else {
        return Err(EdlError::AssembleFailed(
            "filter path must be valid UTF-8".to_owned(),
        ));
    };
    if raw.contains('\0') || raw.contains('\r') || raw.contains('\n') {
        return Err(EdlError::AssembleFailed(
            "filter path must not contain NUL or newline control characters".to_owned(),
        ));
    }
    Ok(())
}

fn escape_drawtext(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        match ch {
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_ascii_control() => {}
            '\\' => out.push_str("\\\\"),
            ':' => out.push_str("\\:"),
            '%' => out.push_str("\\%"),
            // FFmpeg filtergraph parses quotes across two levels (graphparser + av_opt),
            // so `'\\\''` inside outer single quotes delivers a literal `'` to drawtext.
            '\'' => out.push_str("'\\\\\\''"),
            _ => out.push(ch),
        }
    }
    out
}

fn append_atempo_chain(filter: &mut String, speed: f64) {
    let mut rem = speed.clamp(0.25, 4.0);
    while rem > 2.0 {
        filter.push_str(",atempo=2.0");
        rem /= 2.0;
    }
    while rem < 0.5 {
        filter.push_str(",atempo=0.5");
        rem /= 0.5;
    }
    if (rem - 1.0).abs() > 0.01 {
        let _ = write!(filter, ",atempo={rem:.4}");
    }
}

fn ceil_even(val: u32) -> u32 {
    val.saturating_add(1) & !1
}

/// Replaces standalone occurrences of the variable `t` in an `FFmpeg` expression with `replacement`,
/// without touching identifiers that contain `t` such as `between` or `lt`.
fn substitute_time_var(expr: &str, replacement: &str) -> String {
    let bytes = expr.as_bytes();
    let mut out = String::with_capacity(expr.len() + 32);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b't' {
            let prev_is_ident = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let next_is_ident = i + 1 < bytes.len()
                && (bytes[i + 1].is_ascii_alphanumeric() || bytes[i + 1] == b'_');
            if !prev_is_ident && !next_is_ident {
                out.push_str(replacement);
                i += 1;
                continue;
            }
        }
        let ch = expr[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Formats a finite `f64` in fixed-point decimal with up to `decimals` fractional digits,
/// trimming trailing zeros and any trailing decimal point (never scientific notation, never `-0`).
fn fmt_compact_f64(val: f64, decimals: usize) -> String {
    if !val.is_finite() {
        return "0".to_owned();
    }
    let mut s = format!("{val:.decimals$}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s.clear();
        s.push('0');
    }
    s
}

fn write_keyframe_piece_leaf(piece: &vh_timeline::KeyframePiece, out: &mut String) {
    match piece.kind {
        // Inside the outer `if(lt(t,last_t),tree,last_val)` and binary splits on `lt(t,mid_t)`,
        // a `Hold` leaf is only reached while `t < piece.t1_sec`, so it always evaluates to `v0`.
        vh_timeline::KeyframePieceKind::Constant(v0)
        | vh_timeline::KeyframePieceKind::Hold { v0, .. } => {
            out.push_str(&fmt_compact_f64(v0, 6));
        }
        vh_timeline::KeyframePieceKind::Linear { v0, v1 } => {
            let dt = piece.t1_sec - piece.t0_sec;
            if !dt.is_finite() || dt <= 1e-9 {
                out.push_str(&fmt_compact_f64(v1, 6));
                return;
            }
            let dv = v1 - v0;
            if !dv.is_finite() || dv.abs() < 1e-6 {
                out.push_str(&fmt_compact_f64(v0, 6));
                return;
            }
            let slope = dv / dt;
            if !slope.is_finite() {
                out.push_str(&fmt_compact_f64(v1, 6));
                return;
            }
            // Choose enough fractional digits so `|slope_err * dt| <= 1e-6` from sub-ms to hours.
            let slope_decimals = ((5e5 * dt).log10().ceil() as i32).clamp(4, 12) as usize;
            let v0_s = fmt_compact_f64(v0, 6);
            let abs_slope_s = fmt_compact_f64(slope.abs(), slope_decimals);
            if abs_slope_s == "0" {
                out.push_str(&v0_s);
                return;
            }
            let t0_s = fmt_compact_f64(piece.t0_sec, 8);
            out.push_str(&v0_s);
            out.push(if slope < 0.0 { '-' } else { '+' });
            out.push_str(&abs_slope_s);
            if t0_s == "0" {
                out.push_str("*t");
            } else {
                out.push_str("*(t-");
                out.push_str(&t0_s);
                out.push(')');
            }
        }
    }
}

fn write_keyframe_piece_tree(pieces: &[vh_timeline::KeyframePiece], out: &mut String) {
    if pieces.len() == 1 {
        write_keyframe_piece_leaf(&pieces[0], out);
        return;
    }
    let mid = pieces.len() / 2;
    let mid_t = fmt_compact_f64(pieces[mid].t0_sec, 8);
    out.push_str("if(lt(t,");
    out.push_str(&mid_t);
    out.push_str("),");
    write_keyframe_piece_tree(&pieces[..mid], out);
    out.push(',');
    write_keyframe_piece_tree(&pieces[mid..], out);
    out.push(')');
}

/// Generates a deterministic `FFmpeg` expression over `t` (clip-local seconds) using a balanced
/// binary decision tree (`if(lt(t,mid),left,right)`) over piecewise segments for `property` in
/// `keyframes`, clamped to `[min_val, max_val]`.
/// Returns `None` when no keyframe targets `property`.
pub fn build_keyframe_piecewise_expr(
    keyframes: &[vh_timeline::ClipKeyframe],
    property: &str,
    default_val: f32,
    min_val: f32,
    max_val: f32,
    sample_steps_per_eased_seg: usize,
) -> Option<String> {
    let track = vh_timeline::KeyframeTrack::from_keyframes(
        keyframes,
        property,
        default_val,
        min_val,
        max_val,
        sample_steps_per_eased_seg,
    )?;

    // Coalesce adjacent Constant pieces with matching values so flat spans stay compact.
    let mut compact: Vec<vh_timeline::KeyframePiece> = Vec::with_capacity(track.pieces.len());
    for piece in track.pieces {
        if let (
            Some(vh_timeline::KeyframePiece {
                t1_sec,
                kind: vh_timeline::KeyframePieceKind::Constant(prev_v),
                ..
            }),
            vh_timeline::KeyframePieceKind::Constant(cur_v),
        ) = (compact.last_mut(), piece.kind)
            && (*prev_v - cur_v).abs() < 1e-7
        {
            *t1_sec = piece.t1_sec;
            continue;
        }
        compact.push(piece);
    }

    if compact.is_empty() {
        return Some(fmt_compact_f64(track.last_val, 6));
    }
    if compact.len() == 1
        && let vh_timeline::KeyframePieceKind::Constant(v) = compact[0].kind
        && (v - track.first_val).abs() < 1e-7
        && (v - track.last_val).abs() < 1e-7
    {
        return Some(fmt_compact_f64(v, 6));
    }

    let first_t = fmt_compact_f64(track.first_t_sec, 8);
    let first_v = fmt_compact_f64(track.first_val, 6);
    let last_t = fmt_compact_f64(compact[compact.len() - 1].t1_sec, 8);
    let last_v = fmt_compact_f64(track.last_val, 6);

    let mut out = String::with_capacity(compact.len().saturating_mul(36).saturating_add(64));
    out.push_str("if(lt(t,");
    out.push_str(&first_t);
    out.push_str("),");
    out.push_str(&first_v);
    out.push_str(",if(lt(t,");
    out.push_str(&last_t);
    out.push_str("),");
    write_keyframe_piece_tree(&compact, &mut out);
    out.push(',');
    out.push_str(&last_v);
    out.push_str("))");
    Some(out)
}

fn clamp_master_lufs(raw: f64) -> f64 {
    if raw.is_finite() {
        raw.clamp(-30.0, -5.0)
    } else {
        -14.0
    }
}

/// Master true peak ceiling handed to loudnorm, in dBTP. The delivery target is -14 LUFS with
/// true peak at or below -1.5 dBTP in the encoded file; AAC encoding adds a few hundredths of a
/// dB of overshoot (measured -1.494 dBTP from a -1.5 ceiling), so loudnorm aims 0.5 dB lower.
const MASTER_TRUE_PEAK_DB: f64 = -2.0;

/// Lowest loudness range loudnorm is asked to hold. A measured range above this is kept as the
/// target so the second pass can stay linear (one gain for the whole mix).
const MASTER_MIN_LRA: f64 = 11.0;

/// Values from a first loudnorm pass, fed to the second pass for linear normalization.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LoudnormMeasurement {
    input_i: f64,
    input_tp: f64,
    input_lra: f64,
    input_thresh: f64,
    target_offset: f64,
}

/// Most peak reduction the master limiter may apply, in dB above the true peak ceiling. When a
/// mix needs more than this to reach the target, it gets exactly this much and lands quieter.
const MASTER_MAX_LIMITING_DB: f64 = 8.0;

/// Limiter timing at 192 kHz, chosen by measurement on speech: 1 ms lookahead and a 20 ms
/// release lose about 0.3 dB less loudness than the 5/50 ms defaults without very fast release
/// distortion on low voices.
const MASTER_LIMITER_ATTACK_MS: f64 = 1.0;
const MASTER_LIMITER_RELEASE_MS: f64 = 20.0;

/// Gain correction rounds used to land the limited master on the target.
const MASTER_LIMITER_ROUNDS: usize = 4;

/// How the master audio is loudness-normalized in a compiled graph.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LoudnormStage {
    /// No loudnorm (pure digital silence, where loudnorm would produce NaN).
    Off,
    /// One-pass dynamic loudnorm. Only used by graph text builders, never for the final master.
    Single,
    /// First pass of the final master: measure and print JSON, output is discarded.
    Measure,
    /// Final master with room for the gain: linear normalization from measured values.
    Apply(LoudnormMeasurement),
    /// Final master without room for the gain: the gain, then an oversampled peak limiter at the
    /// true peak ceiling. With `measure`, loudnorm measures the limited result instead.
    Limit { gain_db: f64, measure: bool },
    /// Final master needing more than `MASTER_MAX_LIMITING_DB` of limiting: dynamic loudnorm
    /// (with measured values when given, one pass otherwise), then the limiter at gain 0 as the
    /// peak ceiling only. With `measure`, loudnorm measures the result instead.
    Dynamic {
        measured: Option<LoudnormMeasurement>,
        measure: bool,
    },
}

/// How the final master's loudness was set, added to the render result as
/// `vh_master_loudness` in the returned probe JSON.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MasterLoudnessReport {
    /// `linear`, `limited`, `dynamic` (needed more than the limiting cap from the start, so
    /// loudnorm rides the gain), `limited_capped` (the limiter's gain correction reached the cap,
    /// so quieter than the target) or `off` (digital silence).
    mode: &'static str,
    target_lufs: f64,
    measured_lufs: f64,
    measured_true_peak_db: f64,
    gain_db: f64,
    /// Peak reduction asked of the limiter: measured true peak plus gain above the ceiling.
    limiting_db: f64,
    /// Loudness of the processed mix measured before encoding.
    result_lufs: f64,
}

/// Ceiling of the master peak limiter, in dBFS at 192 kHz. Measured on speech and noise bursts:
/// AAC 320k lifts the limiter's peak by up to about 0.4 dB in a full render (one render measured
/// -1.5 dBTP from a -2.0 ceiling), so the limiter sits 0.3 dB under the loudnorm ceiling.
const MASTER_LIMITER_CEILING_DB: f64 = MASTER_TRUE_PEAK_DB - 0.3;

fn limiter_chain(gain_db: f64) -> String {
    let limit = 10f64.powf(MASTER_LIMITER_CEILING_DB / 20.0);
    format!(
        "volume={gain_db:.2}dB,aresample=192000,alimiter=limit={limit:.6}:attack={MASTER_LIMITER_ATTACK_MS}:release={MASTER_LIMITER_RELEASE_MS}:level=false:latency=1,aresample=48000"
    )
}

fn loudnorm_filter(stage: LoudnormStage, target_lufs: f64) -> Option<String> {
    let tp = MASTER_TRUE_PEAK_DB;
    match stage {
        LoudnormStage::Off => None,
        LoudnormStage::Single => Some(format!(
            "loudnorm=I={target_lufs:.1}:TP={tp:.1}:LRA={MASTER_MIN_LRA:.0}"
        )),
        LoudnormStage::Measure => Some(format!(
            "loudnorm=I={target_lufs:.1}:TP={tp:.1}:LRA={MASTER_MIN_LRA:.0}:print_format=json"
        )),
        LoudnormStage::Apply(m) => {
            let lra = m.input_lra.clamp(MASTER_MIN_LRA, 50.0);
            Some(format!(
                "loudnorm=I={target_lufs:.1}:TP={tp:.1}:LRA={lra:.1}:measured_I={:.2}:measured_TP={:.2}:measured_LRA={:.2}:measured_thresh={:.2}:offset={:.2}:linear=true",
                m.input_i, m.input_tp, m.input_lra, m.input_thresh, m.target_offset
            ))
        }
        LoudnormStage::Dynamic { measured, measure } => {
            let dynamic = match measured {
                Some(m) => format!(
                    "loudnorm=I={target_lufs:.1}:TP={tp:.1}:LRA={MASTER_MIN_LRA:.0}:measured_I={:.2}:measured_TP={:.2}:measured_LRA={:.2}:measured_thresh={:.2}:offset={:.2}:linear=false",
                    m.input_i, m.input_tp, m.input_lra, m.input_thresh, m.target_offset
                ),
                None => format!("loudnorm=I={target_lufs:.1}:TP={tp:.1}:LRA={MASTER_MIN_LRA:.0}"),
            };
            let ceiling = limiter_chain(0.0);
            Some(if measure {
                format!(
                    "{dynamic},{ceiling},loudnorm=I={target_lufs:.1}:TP={tp:.1}:LRA={MASTER_MIN_LRA:.0}:print_format=json"
                )
            } else {
                format!("{dynamic},{ceiling}")
            })
        }
        LoudnormStage::Limit { gain_db, measure } => {
            let chain = limiter_chain(gain_db);
            Some(if measure {
                format!(
                    "{chain},loudnorm=I={target_lufs:.1}:TP={tp:.1}:LRA={MASTER_MIN_LRA:.0}:print_format=json"
                )
            } else {
                chain
            })
        }
    }
}

/// Reads the JSON block loudnorm prints at the end of a `print_format=json` run. Returns `None`
/// when it is missing or any value is not finite (for example `-inf` on digital silence).
fn parse_loudnorm_measurement(stderr: &str) -> Option<LoudnormMeasurement> {
    let start = stderr.rfind("\"input_i\"").and_then(|i| stderr[..i].rfind('{'))?;
    let end = start + stderr[start..].find('}')?;
    let v: serde_json::Value = serde_json::from_str(&stderr[start..=end]).ok()?;
    let num = |key: &str| -> Option<f64> {
        v[key]
            .as_str()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|x| x.is_finite())
    };
    Some(LoudnormMeasurement {
        input_i: num("input_i")?,
        input_tp: num("input_tp")?,
        input_lra: num("input_lra")?,
        input_thresh: num("input_thresh")?,
        target_offset: num("target_offset")?,
    })
}

fn target_dimensions_for_preset(preset: ExportPresetKind) -> (u32, u32) {
    match preset {
        ExportPresetKind::Youtube4kMaster => (3840, 2160),
        ExportPresetKind::VerticalShort9x16 => (1080, 1920),
        _ => (1920, 1080),
    }
}

fn is_audio_track_lane_id(timeline: &ProjectTimeline, track_id: &str) -> bool {
    let clean = track_id.trim();
    if clean.is_empty() {
        return false;
    }
    if timeline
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

fn has_any_audio_solo(timeline: &ProjectTimeline) -> bool {
    timeline
        .tracks
        .iter()
        .any(|t| t.solo && is_audio_track_lane_id(timeline, &t.track_id))
}

fn is_a1_audible(timeline: &ProjectTimeline) -> bool {
    if timeline.is_track_muted("A1") {
        return false;
    }
    if has_any_audio_solo(timeline) {
        timeline.is_track_solo("A1")
    } else {
        true
    }
}

fn is_sounds_lane_audible(timeline: &ProjectTimeline) -> bool {
    if timeline.is_track_muted("A2") || timeline.is_track_muted("SOUNDS") {
        return false;
    }
    if has_any_audio_solo(timeline) {
        timeline.is_track_solo("A2") || timeline.is_track_solo("SOUNDS")
    } else {
        true
    }
}

fn is_voice_audio_clip(track_id: &str) -> bool {
    let lower = track_id.trim().to_ascii_lowercase();
    lower == "voice"
        || lower.starts_with("vo-")
        || lower.starts_with("vo_")
        || lower.starts_with("voice-")
        || lower.starts_with("voice_")
}

fn is_audio_bed_audible(timeline: &ProjectTimeline, track: &vh_timeline::AudioTrackClip) -> bool {
    if track.muted || timeline.is_track_muted(&track.track_id) {
        return false;
    }
    let is_voice = is_voice_audio_clip(&track.track_id);
    if is_voice {
        if timeline.is_track_muted("VOICE") {
            return false;
        }
    } else if timeline.is_track_muted("A2") || timeline.is_track_muted("SOUNDS") {
        return false;
    }
    if has_any_audio_solo(timeline) {
        if timeline.is_track_solo(&track.track_id) {
            return true;
        }
        if is_voice {
            timeline.is_track_solo("VOICE")
        } else {
            timeline.is_track_solo("A2") || timeline.is_track_solo("SOUNDS")
        }
    } else {
        true
    }
}

/// Media overlay input descriptor emitted alongside a compiled `ProjectTimeline` filtergraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledMediaOverlayInput {
    pub path: PathBuf,
    pub is_image: bool,
    pub duration_ms: u64,
}

/// Compiled `FFmpeg` `-filter_complex` graph and input inventory for a `ProjectTimeline`.
#[derive(Debug, Clone)]
pub struct CompiledTimelineGraph {
    pub filter_complex: String,
    pub video_map: String,
    pub audio_map: String,
    pub media_overlay_inputs: Vec<CompiledMediaOverlayInput>,
    pub audio_bed_paths: Vec<PathBuf>,
    pub has_non_silent_audio: bool,
    /// The V1 inputs, in input-index order (they come before overlays and beds). Several clips
    /// can share one input. Whoever runs `filter_complex` must open them as described here.
    pub clip_inputs: Vec<TimelineClipInput>,
}

/// One `-i` input feeding V1 clips.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineClipInput {
    pub path: PathBuf,
    /// `(-ss, -t)` in seconds placed before `-i`; the graph's trims are written against it.
    /// `None` for a still image.
    pub window: Option<(f64, f64)>,
    /// For a still image: `-loop 1 -framerate {fps} -t {secs}`.
    pub still_loop_secs: Option<f64>,
}

/// Pre-roll kept before a clip's in point when seeking its input, so the decoder settles before
/// the frame-exact trim.
const INPUT_SEEK_PREROLL_MS: u64 = 1_000;
/// Extra read past a clip's out point, so trims never hit the input's own end early.
const INPUT_READ_TAIL_MS: u64 = 1_000;

/// A gap between consecutive spans of one file longer than this starts a new input (seeking
/// past the gap is cheaper than decoding through it).
const INPUT_SHARE_MAX_GAP_MS: u64 = 10_000;

const VERTICAL_CROP: &str =
    "crop=w='min(iw,ih*9/16)':h='min(ih,iw*16/9)',scale=1080:1920:flags=lanczos,setsar=1";

/// V1 clips that share one decoded input: consecutive clips of the same file in rising,
/// non-overlapping order with short gaps. `seek_ms`/`read_ms` are whole milliseconds, so trims
/// written against the seek select the same frames as trimming from the file start.
struct ClipInputGroup {
    first_clip: usize,
    members: usize,
    seek_ms: u64,
    read_ms: u64,
    still: bool,
}

fn clip_out_ms(clip: &vh_timeline::VideoTrackClip) -> u64 {
    clip.source_out_ms.max(clip.source_in_ms + 50)
}

/// Groups V1 clips into inputs. Returns the groups and, per clip, its group index.
fn plan_clip_inputs(clips: &[vh_timeline::VideoTrackClip]) -> (Vec<ClipInputGroup>, Vec<usize>) {
    let mut groups: Vec<ClipInputGroup> = Vec::new();
    let mut clip_group = Vec::with_capacity(clips.len());
    for (i, clip) in clips.iter().enumerate() {
        let still = paths::is_still_image_path(&clip.asset_path);
        let joins_previous = !still
            && groups.last().is_some_and(|g| {
                let prev = &clips[i - 1];
                !g.still
                    && prev.asset_path == clip.asset_path
                    && clip.source_in_ms >= clip_out_ms(prev)
                    && clip.source_in_ms - clip_out_ms(prev) <= INPUT_SHARE_MAX_GAP_MS
            });
        if joins_previous && let Some(g) = groups.last_mut() {
            g.members += 1;
            g.read_ms = clip_out_ms(clip) - g.seek_ms + INPUT_READ_TAIL_MS;
        } else {
            let seek_ms = if still {
                0
            } else {
                clip.source_in_ms.saturating_sub(INPUT_SEEK_PREROLL_MS)
            };
            groups.push(ClipInputGroup {
                first_clip: i,
                members: 1,
                seek_ms,
                read_ms: clip_out_ms(clip) - seek_ms + INPUT_READ_TAIL_MS,
                still,
            });
        }
        clip_group.push(groups.len() - 1);
    }
    (groups, clip_group)
}

/// Whole frames each V1 clip occupies in the output. Boundaries come from the running sum of
/// planned durations, so rounding never accumulates across joins; every clip gets at least one
/// frame.
fn clip_frame_counts(eff_durs: &[f64], fps: u32) -> Vec<u64> {
    let fps_f = f64::from(fps);
    let mut counts = Vec::with_capacity(eff_durs.len());
    let mut cum = 0.0_f64;
    let mut prev_end = 0_u64;
    for &d in eff_durs {
        cum += d;
        let end = ((cum * fps_f).round() as u64).max(prev_end + 1);
        counts.push(end - prev_end);
        prev_end = end;
    }
    counts
}

/// Audio samples at 48 kHz matching `frames` video frames that start `start_frame` frames into
/// the output, from cumulative boundaries so non-integer samples per frame never accumulate.
fn samples_for_frames(start_frame: u64, frames: u64, fps: u32) -> u64 {
    let at = |f: u64| ((f as f64) * 48_000.0 / f64::from(fps)).round() as u64;
    at(start_frame + frames) - at(start_frame)
}

/// Compiles `timeline` and `opts` into a deterministic `FFmpeg` filtergraph using explicit
/// per-clip audio stream presence flags (`clip_has_audio`).
///
/// - Clips where `!clip_has_audio[i]`, still-image V1 clips, or `clip.muted` synthesize silent
///   `anullsrc=r=48000:cl=stereo:d=...[a{i}]` instead of referencing a non-existent `[{i}:a]`.
/// - `V2` `OverlayKind::Image` overlays use `eof_action=repeat` so they persist across their full
///   `[start_s, end_s]` window.
/// - Video outputs ALWAYS terminate with `format=yuv420p[vout]` AFTER color grading, transitions,
///   overlays, and caption burn-in.
/// - Non-silent audio mixes pass through one-pass `loudnorm=I={master_lufs}:TP=-1.5:LRA=11` before
///   `[aout]`, while pure-silence timelines safely bypass `loudnorm` to avoid `-inf` LUFS NaN
///   crashes. The final render (`compile_timeline_and_render_in_project`) instead measures first
///   and applies a linear second pass.
pub fn compile_timeline_graph_with_probe(
    timeline: &ProjectTimeline,
    clip_has_audio: &[bool],
    opts: &ExportOptions,
) -> Result<CompiledTimelineGraph, EdlError> {
    compile_timeline_graph_inner(timeline, clip_has_audio, opts, LoudnormStage::Single)
}

fn compile_timeline_graph_inner(
    timeline: &ProjectTimeline,
    clip_has_audio: &[bool],
    opts: &ExportOptions,
    loudnorm: LoudnormStage,
) -> Result<CompiledTimelineGraph, EdlError> {
    let audio_only = opts.preset == ExportPresetKind::AudioWavMaster;
    if timeline.video_clips.is_empty() && (!audio_only || timeline.audio_tracks.is_empty()) {
        return Err(EdlError::EmptyTimeline);
    }

    let v1_visible = timeline.is_track_visible("V1");
    let v2_visible = timeline.is_track_visible("V2");
    let t1_visible = timeline.is_track_visible("T1");
    let a1_audible = is_a1_audible(timeline);

    let mut media_overlay_refs: Vec<(usize, &vh_timeline::OverlayClip)> = Vec::new();
    let mut media_overlay_inputs: Vec<CompiledMediaOverlayInput> = Vec::new();
    let (input_groups, clip_group) = plan_clip_inputs(&timeline.video_clips);
    let uses_video_input = !audio_only && v1_visible;
    let clip_uses_audio_input: Vec<bool> = timeline
        .video_clips
        .iter()
        .enumerate()
        .map(|(i, clip)| {
            !paths::is_still_image_path(&clip.asset_path)
                && clip_has_audio.get(i).copied().unwrap_or(true)
                && !clip.muted
        })
        .collect();
    // A long chain of acrossfades can request sound well ahead of the picture.
    // Give those groups an independent audio reader so FFmpeg can advance it
    // without decoding and queueing the corresponding video frames.
    let mut audio_readers = Vec::new();
    let mut audio_indices = Vec::new();
    for (g, group) in input_groups.iter().enumerate() {
        let separate = uses_video_input
            && group.members > 1
            && (group.members >= 8 || group.read_ms > 30_000)
            && (group.first_clip..group.first_clip + group.members)
                .any(|i| clip_uses_audio_input[i]);
        if separate {
            audio_indices.push(input_groups.len() + audio_readers.len());
            audio_readers.push(group);
        } else {
            audio_indices.push(g);
        }
    }
    let mut next_input_idx = input_groups.len() + audio_readers.len();
    if !audio_only && v2_visible {
        for ov in &timeline.overlays {
            if matches!(ov.kind, OverlayKind::Image | OverlayKind::VideoPip)
                && !ov.source_or_text.trim().is_empty()
            {
                media_overlay_refs.push((next_input_idx, ov));
                media_overlay_inputs.push(CompiledMediaOverlayInput {
                    path: PathBuf::from(ov.source_or_text.trim()),
                    is_image: ov.kind == OverlayKind::Image,
                    duration_ms: ov.duration_ms,
                });
                next_input_idx += 1;
            }
        }
    }

    let mut active_audio_beds: Vec<(usize, &vh_timeline::AudioTrackClip)> = Vec::new();
    let mut audio_bed_paths: Vec<PathBuf> = Vec::new();
    for track in &timeline.audio_tracks {
        if is_audio_bed_audible(timeline, track) {
            active_audio_beds.push((next_input_idx, track));
            audio_bed_paths.push(track.asset_path.clone());
            next_input_idx += 1;
        }
    }

    let (target_w, target_h) = target_dimensions_for_preset(opts.preset);
    let fps = timeline.fps.clamp(24, 60);

    let mut filter = String::new();
    let mut has_non_silent_audio = !active_audio_beds.is_empty();

    let planned_durs: Vec<f64> = timeline
        .video_clips
        .iter()
        .map(|clip| {
            let in_s = (clip.source_in_ms as f64) / 1000.0;
            let out_s = ((clip.source_out_ms as f64) / 1000.0).max(in_s + 0.05);
            let speed = f64::from(finite_clamp_f32(clip.speed, 0.25, 4.0, 1.0));
            ((out_s - in_s).max(0.05)) / speed
        })
        .collect();
    // Every clip's picture and sound are cut to the same whole number of frames, so sound and
    // picture cannot drift apart at joins however the spans were split.
    let clip_frames = clip_frame_counts(&planned_durs, fps);
    let mut frame_cursor = 0_u64;

    let mut video_input_labels: Vec<String> = Vec::with_capacity(timeline.video_clips.len());
    let mut audio_input_labels: Vec<String> = Vec::with_capacity(timeline.video_clips.len());
    for (g, group) in input_groups.iter().enumerate() {
        let members = group.first_clip..group.first_clip + group.members;
        if uses_video_input && group.members > 1 {
            let _ = write!(filter, "[{g}:v]split={}", group.members);
            for k in 0..group.members {
                let _ = write!(filter, "[gv{g}_{k}]");
            }
            filter.push_str(";\n");
        }
        for k in 0..group.members {
            video_input_labels.push(if group.members > 1 {
                format!("[gv{g}_{k}]")
            } else {
                format!("[{g}:v]")
            });
        }
        let audio_index = audio_indices[g];
        let audio_users = members.clone().filter(|&i| clip_uses_audio_input[i]).count();
        if audio_users > 1 {
            let _ = write!(filter, "[{audio_index}:a]asplit={audio_users}");
            for k in 0..audio_users {
                let _ = write!(filter, "[ga{g}_{k}]");
            }
            filter.push_str(";\n");
        }
        let mut k = 0;
        for i in members {
            if clip_uses_audio_input[i] && audio_users > 1 {
                audio_input_labels.push(format!("[ga{g}_{k}]"));
                k += 1;
            } else {
                audio_input_labels.push(format!("[{audio_index}:a]"));
            }
        }
    }

    for (i, clip) in timeline.video_clips.iter().enumerate() {
        let seek_s = (input_groups[clip_group[i]].seek_ms as f64) / 1000.0;
        let v_in = &video_input_labels[i];
        let a_in = &audio_input_labels[i];
        let in_s = (clip.source_in_ms as f64) / 1000.0 - seek_s;
        let out_s = ((clip.source_out_ms.max(clip.source_in_ms + 50) as f64) / 1000.0) - seek_s;
        let speed = f64::from(finite_clamp_f32(clip.speed, 0.25, 4.0, 1.0));
        let eff_dur = planned_durs[i];
        let n_frames = clip_frames[i];
        let n_samples = samples_for_frames(frame_cursor, n_frames, fps);
        frame_cursor += n_frames;

        if !audio_only {
            if v1_visible {
                let exp = finite_clamp_f32(clip.color.exposure, -1.0, 1.0, 0.0);
                let con = finite_clamp_f32(clip.color.contrast, 0.0, 3.0, 1.0);
                let sat = finite_clamp_f32(clip.color.saturation, 0.0, 3.0, 1.0);
                let _ = write!(
                    filter,
                    "{v_in}trim=start={in_s:.3}:end={out_s:.3},setpts=(PTS-STARTPTS)/{speed:.4}"
                );
                if (exp, con, sat) != (0.0, 1.0, 1.0) {
                    let _ = write!(
                        filter,
                        ",eq=brightness={exp:.3}:contrast={con:.3}:saturation={sat:.3}"
                    );
                }
                let temp = finite_clamp_f32(clip.color.temperature, -0.35, 0.35, 0.0);
                if temp.abs() > 0.01 {
                    let inv_temp = -temp;
                    let _ = write!(filter, ",colorbalance=rs={temp:.3}:bs={inv_temp:.3}");
                }
                if let Some(ref lut) = clip.color.lut_path {
                    validate_ffmpeg_filter_path(lut)?;
                    let _ = write!(filter, ",lut3d='{}'", escape_ffmpeg_filter_path(lut));
                }
                let crop_top = finite_clamp_f32(clip.transform.crop.top, 0.0, 0.45, 0.0);
                let crop_right = finite_clamp_f32(clip.transform.crop.right, 0.0, 0.45, 0.0);
                let crop_bottom = finite_clamp_f32(clip.transform.crop.bottom, 0.0, 0.45, 0.0);
                let crop_left = finite_clamp_f32(clip.transform.crop.left, 0.0, 0.45, 0.0);
                if crop_top > 0.005
                    || crop_right > 0.005
                    || crop_bottom > 0.005
                    || crop_left > 0.005
                {
                    let keep_w = (1.0 - crop_left - crop_right).max(0.1);
                    let keep_h = (1.0 - crop_top - crop_bottom).max(0.1);
                    let _ = write!(
                        filter,
                        ",crop=w=iw*{keep_w:.4}:h=ih*{keep_h:.4}:x=iw*{crop_left:.4}:y=ih*{crop_top:.4}"
                    );
                }
                if clip.transform.flip_x {
                    filter.push_str(",hflip");
                }
                if clip.transform.flip_y {
                    filter.push_str(",vflip");
                }
                let rot_deg = finite_clamp_f32(clip.transform.rotation_deg, -360.0, 360.0, 0.0);
                if rot_deg.abs() > 0.1 {
                    let radians = f64::from(rot_deg).to_radians();
                    let _ = write!(filter, ",rotate={radians:.5}:fillcolor=black");
                }
                if opts.preset == ExportPresetKind::VerticalShort9x16 {
                    filter.push(',');
                    filter.push_str(VERTICAL_CROP);
                } else {
                    let _ = write!(
                        filter,
                        ",scale={target_w}:{target_h}:force_original_aspect_ratio=decrease,pad={target_w}:{target_h}:(ow-iw)/2:(oh-ih)/2,setsar=1"
                    );
                }

                let scale_kf = build_keyframe_piecewise_expr(
                    &clip.keyframes,
                    "scale",
                    clip.transform.scale,
                    1.0,
                    4.0,
                    KEYFRAME_EXPORT_SUBSTEPS,
                );
                let x_off_kf = build_keyframe_piecewise_expr(
                    &clip.keyframes,
                    "x_offset",
                    clip.transform.x_offset,
                    -1.0,
                    1.0,
                    KEYFRAME_EXPORT_SUBSTEPS,
                );
                let y_off_kf = build_keyframe_piecewise_expr(
                    &clip.keyframes,
                    "y_offset",
                    clip.transform.y_offset,
                    -1.0,
                    1.0,
                    KEYFRAME_EXPORT_SUBSTEPS,
                );
                if scale_kf.is_some() || x_off_kf.is_some() || y_off_kf.is_some() {
                    let time_var = format!("(on/{fps})");
                    let z_expr = scale_kf.map_or_else(
                        || format!("{:.4}", finite_clamp_f32(clip.transform.scale, 1.0, 4.0, 1.0)),
                        |e| substitute_time_var(&e, &time_var),
                    );
                    let x_off_expr = x_off_kf.map_or_else(
                        || {
                            format!(
                                "{:.4}",
                                finite_clamp_f32(clip.transform.x_offset, -1.0, 1.0, 0.0)
                            )
                        },
                        |e| substitute_time_var(&e, &time_var),
                    );
                    let y_off_expr = y_off_kf.map_or_else(
                        || {
                            format!(
                                "{:.4}",
                                finite_clamp_f32(clip.transform.y_offset, -1.0, 1.0, 0.0)
                            )
                        },
                        |e| substitute_time_var(&e, &time_var),
                    );
                    let horiz_expr = format!("(iw-iw/zoom)*(0.5+0.5*({x_off_expr}))");
                    let vert_expr = format!("(ih-ih/zoom)*(0.5+0.5*({y_off_expr}))");
                    let _ = write!(
                        filter,
                        ",fps={fps},zoompan=z='{z_expr}':x='{horiz_expr}':y='{vert_expr}':d=1:s={target_w}x{target_h}:fps={fps}"
                    );
                } else {
                    append_transform_and_motion_filter(
                        &mut filter,
                        &clip.transform,
                        target_w,
                        target_h,
                        fps,
                        eff_dur,
                    );
                }

                let opacity_kf = build_keyframe_piecewise_expr(
                    &clip.keyframes,
                    "opacity",
                    clip.transform.opacity,
                    0.0,
                    1.0,
                    KEYFRAME_EXPORT_SUBSTEPS,
                );
                if let Some(op_expr) = opacity_kf {
                    let op_t = substitute_time_var(&op_expr, "T");
                    let _ = write!(
                        filter,
                        ",format=yuv420p,geq=lum='lum(X,Y)*({op_t})':cb='128+(cb(X,Y)-128)*({op_t})':cr='128+(cr(X,Y)-128)*({op_t})'"
                    );
                } else {
                    let opacity = finite_clamp_f32(clip.transform.opacity, 0.0, 1.0, 1.0);
                    if opacity < 0.995 {
                        let _ = write!(
                            filter,
                            ",lutrgb=r='val*{opacity:.3}':g='val*{opacity:.3}':b='val*{opacity:.3}'"
                        );
                    }
                }
                // Transforms, keyframes and zoompan can leave a non-square SAR; concat and xfade
                // need every clip at SAR 1:1.
                let _ = writeln!(
                    filter,
                    ",setsar=1,format=yuv420p,fps={fps},tpad=stop=-1:stop_mode=clone,trim=end_frame={n_frames}[v{i}];"
                );
            } else {
                let _ = writeln!(
                    filter,
                    "color=c=black:s={target_w}x{target_h}:r={fps},format=yuv420p,trim=end_frame={n_frames}[v{i}];"
                );
            }
        }

        let is_image = paths::is_still_image_path(&clip.asset_path);
        let has_audio = !is_image && clip_has_audio.get(i).copied().unwrap_or(true);
        if !has_audio || clip.muted {
            let _ = writeln!(
                filter,
                "anullsrc=r=48000:cl=stereo,atrim=end_sample={n_samples}[a{i}];"
            );
        } else if !a1_audible {
            let _ = write!(
                filter,
                "{a_in}atrim=start={in_s:.3}:end={out_s:.3},asetpts=PTS-STARTPTS"
            );
            if (speed - 1.0).abs() > 0.05 {
                append_atempo_chain(&mut filter, speed);
            }
            filter.push_str(",volume=0");
            let _ = writeln!(
                filter,
                ",aresample=48000,aformat=channel_layouts=stereo,apad,atrim=end_sample={n_samples}[a{i}];"
            );
        } else {
            has_non_silent_audio = true;
            let _ = write!(
                filter,
                "{a_in}atrim=start={in_s:.3}:end={out_s:.3},asetpts=PTS-STARTPTS"
            );
            if (speed - 1.0).abs() > 0.05 {
                append_atempo_chain(&mut filter, speed);
            }
            let gain_db_kf = build_keyframe_piecewise_expr(
                &clip.keyframes,
                "gain_db",
                clip.gain_db,
                -60.0,
                24.0,
                KEYFRAME_EXPORT_SUBSTEPS,
            );
            let volume_kf = build_keyframe_piecewise_expr(
                &clip.keyframes,
                "volume",
                1.0,
                0.0,
                4.0,
                KEYFRAME_EXPORT_SUBSTEPS,
            );
            if let Some(db_expr) = gain_db_kf {
                let _ = write!(filter, ",volume='pow(10,({db_expr})/20)':eval=frame");
            } else {
                let gain_db = finite_clamp_f32(clip.gain_db, -60.0, 24.0, 0.0);
                if gain_db.abs() > 0.05 {
                    let _ = write!(filter, ",volume={gain_db:.1}dB");
                }
            }
            if let Some(vol_expr) = volume_kf {
                let _ = write!(filter, ",volume='{vol_expr}':eval=frame");
            }
            if clip.fade_in_ms >= 20 {
                let fi = ((clip.fade_in_ms as f64) / 1000.0).min(eff_dur * 0.45);
                let _ = write!(filter, ",afade=t=in:st=0:d={fi:.3}");
            }
            if clip.fade_out_ms >= 20 {
                let fo = ((clip.fade_out_ms as f64) / 1000.0).min(eff_dur * 0.45);
                let st = (eff_dur - fo).max(0.0);
                let _ = write!(filter, ",afade=t=out:st={st:.3}:d={fo:.3}");
            }
            let _ = writeln!(
                filter,
                ",aresample=48000,aformat=channel_layouts=stereo,apad,atrim=end_sample={n_samples}[a{i}];"
            );
        }
    }

    let mut output_frames = frame_cursor;
    let n_clips = timeline.video_clips.len();
    if n_clips == 0 && active_audio_beds.is_empty() {
        let silent_dur = (timeline.total_duration_ms().max(100) as f64) / 1000.0;
        let _ = writeln!(
            filter,
            "anullsrc=r=48000:cl=stereo:d={silent_dur:.3}[adial];"
        );
    } else if n_clips == 1 {
        if !audio_only {
            let _ = writeln!(filter, "[v0]null[vbase];");
        }
        let _ = writeln!(filter, "[a0]anull[adial];");
    } else if n_clips >= 2 {
        let mut prev_v = String::from("[v0]");
        let mut prev_a = String::from("[a0]");
        let fps_f = f64::from(fps);
        // Joins are counted in whole frames; every clip's sound already matches its frames.
        let mut acc_f = clip_frames[0];
        for (i, &dur_f) in clip_frames.iter().enumerate().take(n_clips).skip(1) {
            let clip = &timeline.video_clips[i];
            let acc_dur = (acc_f as f64) / fps_f;
            let dur_i = (dur_f as f64) / fps_f;
            let is_last = i + 1 == n_clips;
            let next_v = if is_last {
                String::from("[vbase]")
            } else {
                format!("[vx{i}]")
            };
            let next_a = if is_last {
                String::from("[adial]")
            } else {
                format!("[ax{i}]")
            };
            let wants_xfade = clip.transition_in != TransitionKind::Cut
                && clip.transition_ms >= 50
                && acc_dur > 0.12
                && dur_i > 0.12;
            if wants_xfade {
                let fade_s = ((clip.transition_ms as f64) / 1000.0)
                    .min(acc_dur * 0.45)
                    .min(dur_i * 0.45)
                    .max(0.05);
                let fade_f = ((fade_s * fps_f).round() as u64).clamp(1, acc_f.min(dur_f) - 1);
                let fade_d = (fade_f as f64) / fps_f;
                let offset = ((acc_f - fade_f) as f64) / fps_f;
                let fade_samples = samples_for_frames(0, fade_f, fps);
                if !audio_only {
                    let xfade_name = clip.transition_in.ffmpeg_xfade_name().unwrap_or("fade");
                    let _ = writeln!(
                        filter,
                        "{prev_v}[v{i}]xfade=transition={xfade_name}:duration={fade_d:.6}:offset={offset:.6}{next_v};"
                    );
                }
                let _ = writeln!(
                    filter,
                    "{prev_a}[a{i}]acrossfade=ns={fade_samples}:c1=tri:c2=tri{next_a};"
                );
                output_frames -= fade_f;
                acc_f = acc_f + dur_f - fade_f;
            } else {
                if !audio_only {
                    // concat outputs timebase 1/1000000; a later xfade needs the clips' 1/fps.
                    let _ = writeln!(
                        filter,
                        "{prev_v}[v{i}]concat=n=2:v=1:a=0,settb=1/{fps}{next_v};"
                    );
                }
                if acc_dur > 0.08 && dur_i > 0.08 {
                    let _ = writeln!(
                        filter,
                        "{prev_a}[a{i}]acrossfade=d=0.020:o=0:c1=tri:c2=tri{next_a};"
                    );
                } else {
                    let _ = writeln!(filter, "{prev_a}[a{i}]concat=n=2:v=0:a=1{next_a};");
                }
                acc_f += dur_f;
            }
            prev_v = next_v;
            prev_a = next_a;
        }
    }

    let mut current_v = String::from("[vbase]");
    if !audio_only {
        if v2_visible {
            let mut ov_step = 0usize;
            for &(in_idx, ov) in &media_overlay_refs {
                let start_s = (ov.start_ms as f64) / 1000.0;
                let end_s = ((ov.start_ms.saturating_add(ov.duration_ms)) as f64) / 1000.0;
                let scale = finite_clamp_f32(ov.scale, 0.05, 4.0, 1.0);
                let x_n = finite_clamp_f32(ov.x_norm, 0.0, 1.0, 0.0);
                let y_n = finite_clamp_f32(ov.y_norm, 0.0, 1.0, 0.0);
                let opacity = finite_clamp_f32(ov.opacity, 0.0, 1.0, 1.0);
                let opacity_clause = if opacity < 0.995 {
                    format!(",colorchannelmixer=aa={opacity:.3}")
                } else {
                    String::new()
                };
                let eof_action = if ov.kind == OverlayKind::Image {
                    "repeat"
                } else {
                    "pass"
                };
                let next_v = format!("[vov{ov_step}]");
                let _ = writeln!(
                    filter,
                    "[{in_idx}:v]format=rgba{opacity_clause},scale=iw*{scale:.3}:ih*{scale:.3},setpts=PTS-STARTPTS+{start_s:.3}/TB[ovm{ov_step}];{current_v}[ovm{ov_step}]overlay=x='W*{x_n:.3}':y='H*{y_n:.3}':enable='between(t,{start_s:.3},{end_s:.3})':eof_action={eof_action}{next_v};"
                );
                current_v = next_v;
                ov_step += 1;
            }

            for ov in &timeline.overlays {
                if matches!(ov.kind, OverlayKind::TextTitle | OverlayKind::LowerThird)
                    && !ov.source_or_text.trim().is_empty()
                {
                    let start_s = (ov.start_ms as f64) / 1000.0;
                    let end_s = ((ov.start_ms.saturating_add(ov.duration_ms)) as f64) / 1000.0;
                    let base_size = if ov.kind == OverlayKind::TextTitle {
                        52.0_f32
                    } else {
                        34.0_f32
                    };
                    let font_size =
                        (base_size * finite_clamp_f32(ov.scale, 0.5, 2.5, 1.0)).round() as u32;
                    let x_n = finite_clamp_f32(ov.x_norm, 0.0, 0.95, 0.05);
                    let y_n = finite_clamp_f32(ov.y_norm, 0.0, 0.95, 0.8);
                    let alpha = finite_clamp_f32(ov.opacity, 0.1, 1.0, 1.0);
                    let text = escape_drawtext(ov.source_or_text.trim());
                    let next_v = format!("[vov{ov_step}]");
                    let _ = writeln!(
                        filter,
                        "{current_v}drawtext=text='{text}':expansion=none:fontsize={font_size}:fontcolor=white@{alpha:.2}:x='w*{x_n:.3}':y='h*{y_n:.3}':box=1:boxcolor=black@0.55:boxborderw=10:enable='between(t,{start_s:.3},{end_s:.3})'{next_v};"
                    );
                    current_v = next_v;
                    ov_step += 1;
                }
            }
        }

        if t1_visible
            && let Some(ref ass) = opts.burn_captions_ass
        {
            validate_ffmpeg_filter_path(ass)?;
            let _ = writeln!(
                filter,
                "{current_v}ass='{}'[vcap];",
                escape_ffmpeg_filter_path(ass)
            );
            current_v = String::from("[vcap]");
        }

        let _ = writeln!(filter, "{current_v}format=yuv420p[vout];");
        current_v = String::from("[vout]");
    }

    let raw_audio_map = if active_audio_beds.is_empty() {
        String::from("[adial]")
    } else {
        let duck_count = active_audio_beds
            .iter()
            .filter(|(_, t)| t.duck_under_voice && n_clips > 0)
            .count();
        let mut mix_inputs = String::new();
        let mut mix_count = 0usize;

        if duck_count > 0 {
            let split_count = 1 + duck_count;
            let _ = write!(
                filter,
                "[adial]aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,asplit={split_count}[adial_out]"
            );
            if duck_count == 1 {
                filter.push_str("[adial_sc];\n");
            } else {
                for sc_idx in 0..duck_count {
                    let _ = write!(filter, "[adial_sc{sc_idx}]");
                }
                filter.push_str(";\n");
            }
            mix_inputs.push_str("[adial_out]");
            mix_count += 1;

            let mut sc_cursor = 0usize;
            for (k, &(in_idx, track)) in active_audio_beds.iter().enumerate() {
                let dur_s = ((track.duration_ms as f64) / 1000.0).max(0.05);
                let gain = finite_clamp_f32(track.gain_db, -60.0, 24.0, 0.0);
                let bed_label = if active_audio_beds.len() == 1 && track.duck_under_voice {
                    String::from("[abed]")
                } else {
                    format!("[abed{k}]")
                };
                let _ = writeln!(
                    filter,
                    "[{in_idx}:a]atrim=start=0:end={dur_s:.3},asetpts=PTS-STARTPTS,aresample=48000,aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,adelay={}:all=1,volume={gain:.1}dB{bed_label};",
                    track.start_ms
                );
                if track.duck_under_voice {
                    let sc_label = if duck_count == 1 {
                        String::from("[adial_sc]")
                    } else {
                        format!("[adial_sc{sc_cursor}]")
                    };
                    let duck_label = if active_audio_beds.len() == 1 {
                        String::from("[abed_duck]")
                    } else {
                        format!("[abed_duck{k}]")
                    };
                    sc_cursor += 1;
                    let _ = writeln!(
                        filter,
                        "{bed_label}{sc_label}sidechaincompress=threshold=0.03:ratio=4:attack=20:release=250{duck_label};"
                    );
                    mix_inputs.push_str(&duck_label);
                } else {
                    mix_inputs.push_str(&bed_label);
                }
                mix_count += 1;
            }
            let _ = writeln!(
                filter,
                "{mix_inputs}amix=inputs={mix_count}:duration=first:dropout_transition=2[amix_out];"
            );
        } else {
            if n_clips > 0 {
                mix_inputs.push_str("[adial]");
                mix_count += 1;
            }
            for (k, &(in_idx, track)) in active_audio_beds.iter().enumerate() {
                let dur_s = ((track.duration_ms as f64) / 1000.0).max(0.05);
                let gain = finite_clamp_f32(track.gain_db, -60.0, 24.0, 0.0);
                let _ = writeln!(
                    filter,
                    "[{in_idx}:a]atrim=start=0:end={dur_s:.3},asetpts=PTS-STARTPTS,aresample=48000,aformat=channel_layouts=stereo,adelay={}:all=1,volume={gain:.1}dB[abed{k}];",
                    track.start_ms
                );
                let _ = write!(mix_inputs, "[abed{k}]");
                mix_count += 1;
            }
            let duration_mode = if n_clips > 0 { "first" } else { "longest" };
            let _ = writeln!(
                filter,
                "{mix_inputs}amix=inputs={mix_count}:duration={duration_mode}:dropout_transition=2[amix_out];"
            );
        }
        String::from("[amix_out]")
    };

    let loudnorm_clause = if has_non_silent_audio {
        loudnorm_filter(loudnorm, clamp_master_lufs(timeline.master_lufs))
    } else {
        None
    };
    let audio_map = if let Some(ln) = loudnorm_clause {
        // Dynamic loudnorm can flush a partial block as a full block.
        let trim = if output_frames > 0 {
            format!(
                ",atrim=end_sample={}",
                samples_for_frames(0, output_frames, fps)
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            filter,
            "{raw_audio_map}{ln},aresample=48000,aformat=channel_layouts=stereo{trim},asettb=1/48000,asetpts=N[aout]"
        );
        String::from("[aout]")
    } else {
        raw_audio_map
    };

    let filter_clean = filter
        .trim_end_matches(|c: char| c == ';' || c.is_whitespace())
        .to_owned();

    Ok(CompiledTimelineGraph {
        filter_complex: filter_clean,
        video_map: current_v,
        audio_map,
        media_overlay_inputs,
        audio_bed_paths,
        has_non_silent_audio,
        clip_inputs: input_groups
            .iter()
            .chain(audio_readers)
            .map(|g| {
                let clip = &timeline.video_clips[g.first_clip];
                TimelineClipInput {
                    path: clip.asset_path.clone(),
                    window: (!g.still)
                        .then(|| ((g.seek_ms as f64) / 1000.0, (g.read_ms as f64) / 1000.0)),
                    still_loop_secs: g.still.then(|| {
                        let in_s = (clip.source_in_ms as f64) / 1000.0;
                        let out_s = (clip.source_out_ms as f64) / 1000.0;
                        out_s.max(in_s + 0.05) + 0.05
                    }),
                }
            })
            .collect(),
    })
}

/// Compiles `timeline` and `opts` into a `CompiledTimelineGraph`, automatically probing audio
/// stream presence for existing on-disk clips while defaulting synthetic non-existent video paths
/// to audible and still-image extensions to silent.
pub fn compile_timeline_graph(
    timeline: &ProjectTimeline,
    opts: &ExportOptions,
) -> Result<CompiledTimelineGraph, EdlError> {
    let clip_paths: Vec<&Path> = timeline
        .video_clips
        .iter()
        .map(|clip| clip.asset_path.as_path())
        .collect();
    let facts = probe_inputs_concurrently(&clip_paths, &|| false);
    let clip_has_audio: Vec<bool> = clip_paths
        .iter()
        .zip(&facts)
        .map(|(path, f)| {
            if paths::is_still_image_path(path) {
                false
            } else if path.is_file() {
                f.has_audio
            } else {
                true
            }
        })
        .collect();
    compile_timeline_graph_with_probe(timeline, &clip_has_audio, opts)
}

/// Builds the deterministic `FFmpeg` `-filter_complex` string for `timeline` and `opts`
/// without invoking `FFmpeg`, supporting fast verification of keyframe, track state,
/// and crossfade filter generation.
pub fn build_timeline_filter_graph(
    timeline: &ProjectTimeline,
    opts: &ExportOptions,
) -> Result<String, EdlError> {
    let compiled = compile_timeline_graph(timeline, opts)?;
    Ok(compiled.filter_complex)
}

/// Builds the deterministic `FFmpeg` `-filter_complex` string for `timeline` using explicit
/// per-clip `clip_has_audio` flags without spawning `ffprobe` or `FFmpeg`.
pub fn build_timeline_filter_graph_with_probe(
    timeline: &ProjectTimeline,
    clip_has_audio: &[bool],
    opts: &ExportOptions,
) -> Result<String, EdlError> {
    let compiled = compile_timeline_graph_with_probe(timeline, clip_has_audio, opts)?;
    Ok(compiled.filter_complex)
}

fn append_transform_and_motion_filter(
    filter: &mut String,
    transform: &vh_timeline::ClipTransform,
    target_w: u32,
    target_h: u32,
    fps: u32,
    eff_dur: f64,
) {
    let has_motion =
        transform.ken_burns_end_scale.is_some() || transform.motion_preset != MotionPreset::None;
    if has_motion {
        let total_frames = (eff_dur * f64::from(fps)).round().max(1.0);
        let base_scale = f64::from(finite_clamp_f32(transform.scale, 1.0, 4.0, 1.0));
        let center_x = "iw/2-(iw/zoom/2)".to_owned();
        let center_y = "ih/2-(ih/zoom/2)".to_owned();

        let (zoom_expr, horiz_expr, vert_expr) = if let Some(kb_end) = transform.ken_burns_end_scale {
            let end_scale = f64::from(finite_clamp_f32(kb_end, 1.0, 4.0, 1.0));
            let delta = end_scale - base_scale;
            let expr = if delta.abs() < 0.002 {
                format!("{base_scale:.3}")
            } else if delta > 0.0 {
                format!("min({end_scale:.3}\\,{base_scale:.3}+{delta:.3}*on/{total_frames:.1})")
            } else {
                format!("max({end_scale:.3}\\,{base_scale:.3}{delta:.3}*on/{total_frames:.1})")
            };
            (expr, center_x, center_y)
        } else {
            match transform.motion_preset {
                MotionPreset::SlowPushIn => {
                    let end_scale = (base_scale + 0.12).min(4.0);
                    let delta = end_scale - base_scale;
                    (
                        format!(
                            "min({end_scale:.3}\\,{base_scale:.3}+{delta:.3}*on/{total_frames:.1})"
                        ),
                        center_x,
                        center_y,
                    )
                }
                MotionPreset::SlowPullOut => {
                    let start_scale = (base_scale + 0.12).min(4.0);
                    let delta = start_scale - base_scale;
                    (
                        format!(
                            "max({base_scale:.3}\\,{start_scale:.3}-{delta:.3}*on/{total_frames:.1})"
                        ),
                        center_x,
                        center_y,
                    )
                }
                MotionPreset::ProofPunchIn => {
                    let end_scale = (base_scale + 0.18).min(4.0);
                    let delta = end_scale - base_scale;
                    (
                        format!(
                            "min({end_scale:.3}\\,{base_scale:.3}+{delta:.3}*on/{total_frames:.1})"
                        ),
                        center_x,
                        center_y,
                    )
                }
                MotionPreset::StakesPush => {
                    let end_scale = (base_scale + 0.15).min(4.0);
                    let delta = end_scale - base_scale;
                    (
                        format!(
                            "min({end_scale:.3}\\,{base_scale:.3}+{delta:.3}*on/{total_frames:.1})"
                        ),
                        center_x,
                        center_y,
                    )
                }
                MotionPreset::DetailGlideLeft => {
                    let zoom_val = base_scale.max(1.12);
                    (
                        format!("{zoom_val:.3}"),
                        format!("(iw-iw/zoom)*(1-min(1\\,on/{total_frames:.1}))"),
                        center_y,
                    )
                }
                MotionPreset::DetailGlideRight => {
                    let zoom_val = base_scale.max(1.12);
                    (
                        format!("{zoom_val:.3}"),
                        format!("(iw-iw/zoom)*min(1\\,on/{total_frames:.1})"),
                        center_y,
                    )
                }
                MotionPreset::ComprehensionHold | MotionPreset::None => {
                    (format!("{base_scale:.3}"), center_x, center_y)
                }
            }
        };

        let _ = write!(
            filter,
            ",fps={fps},zoompan=z='{zoom_expr}':x='{horiz_expr}':y='{vert_expr}':d=1:s={target_w}x{target_h}:fps={fps}"
        );
        return;
    }

    let scale = finite_clamp_f32(transform.scale, 0.25, 4.0, 1.0);
    let x_off_f = finite_clamp_f32(transform.x_offset, -1.0, 1.0, 0.0);
    let y_off_f = finite_clamp_f32(transform.y_offset, -1.0, 1.0, 0.0);
    let needs_static =
        (scale - 1.0).abs() > 0.01 || x_off_f.abs() > 0.005 || y_off_f.abs() > 0.005;
    if !needs_static {
        return;
    }

    let x_off = f64::from(x_off_f);
    let y_off = f64::from(y_off_f);
    if scale >= 1.0 {
        let scaled_w = ceil_even((f64::from(target_w) * f64::from(scale)).round() as u32).max(target_w);
        let scaled_h = ceil_even((f64::from(target_h) * f64::from(scale)).round() as u32).max(target_h);
        let slack_w = scaled_w.saturating_sub(target_w);
        let slack_h = scaled_h.saturating_sub(target_h);
        let crop_x = ((f64::from(slack_w) * 0.5) + x_off * f64::from(slack_w) * 0.5)
            .round()
            .clamp(0.0, f64::from(slack_w)) as u32;
        let crop_y = ((f64::from(slack_h) * 0.5) + y_off * f64::from(slack_h) * 0.5)
            .round()
            .clamp(0.0, f64::from(slack_h)) as u32;
        let _ = write!(
            filter,
            ",scale={scaled_w}:{scaled_h}:flags=lanczos,crop={target_w}:{target_h}:{crop_x}:{crop_y}"
        );
    } else {
        let scaled_w = (((f64::from(target_w) * f64::from(scale)).round() as u32) & !1).clamp(2, target_w);
        let scaled_h = (((f64::from(target_h) * f64::from(scale)).round() as u32) & !1).clamp(2, target_h);
        let pad_slack_w = target_w.saturating_sub(scaled_w);
        let pad_slack_h = target_h.saturating_sub(scaled_h);
        let pad_x = ((f64::from(pad_slack_w) * 0.5) + x_off * f64::from(pad_slack_w) * 0.5)
            .round()
            .clamp(0.0, f64::from(pad_slack_w)) as u32;
        let pad_y = ((f64::from(pad_slack_h) * 0.5) + y_off * f64::from(pad_slack_h) * 0.5)
            .round()
            .clamp(0.0, f64::from(pad_slack_h)) as u32;
        let _ = write!(
            filter,
            ",scale={scaled_w}:{scaled_h}:flags=lanczos,pad={target_w}:{target_h}:{pad_x}:{pad_y}:black"
        );
    }
}

fn timeline_to_edl(timeline: &ProjectTimeline) -> EditDecisionList {
    let clips = timeline
        .video_clips
        .iter()
        .map(|c| TimelineClip {
            clip_id: c.clip_id.clone(),
            source_path: c.asset_path.clone(),
            video_in_sec: (c.source_in_ms as f64) / 1000.0,
            video_out_sec: (c.source_out_ms as f64) / 1000.0,
            audio_in_sec: (c.source_in_ms as f64) / 1000.0,
            audio_out_sec: (c.source_out_ms as f64) / 1000.0,
            label: c.label.clone(),
        })
        .collect();
    EditDecisionList {
        schema_version: 1,
        clips,
        music_bed: timeline
            .audio_tracks
            .first()
            .map(|a| a.asset_path.clone()),
        music_duck_db: timeline
            .audio_tracks
            .first()
            .map_or(-22.0, |a| f64::from(a.gain_db)),
        overlays: Vec::new(),
        crossfade_sec: 0.0,
        transition: EdlTransitionKind::Cut,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimelineVideoEncoder {
    Nvenc,
    Libx264Primary,
    Libx264Fallback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NvencAttemptOutcome<T> {
    value: T,
    fell_back_to_libx264: bool,
    nvenc_failure: Option<String>,
}

fn is_loudnorm_silence_error(err: &EdlError) -> bool {
    match err {
        EdlError::AssembleFailed(msg) => {
            msg.contains("NaN/+-Inf") || msg.contains("near) NaN")
        }
        _ => false,
    }
}

fn execute_with_nvenc_fallback<T, FExec, FCleanup>(
    try_nvenc: bool,
    mut exec_encoder: FExec,
    mut cleanup_staged: FCleanup,
) -> Result<NvencAttemptOutcome<T>, EdlError>
where
    FExec: FnMut(TimelineVideoEncoder) -> Result<T, EdlError>,
    FCleanup: FnMut(),
{
    if !try_nvenc {
        let value = exec_encoder(TimelineVideoEncoder::Libx264Primary)?;
        return Ok(NvencAttemptOutcome {
            value,
            fell_back_to_libx264: false,
            nvenc_failure: None,
        });
    }

    match exec_encoder(TimelineVideoEncoder::Nvenc) {
        Ok(value) => Ok(NvencAttemptOutcome {
            value,
            fell_back_to_libx264: false,
            nvenc_failure: None,
        }),
        Err(EdlError::RenderTimeout { timeout_ms, stderr }) => {
            cleanup_staged();
            Err(EdlError::RenderTimeout { timeout_ms, stderr })
        }
        Err(nvenc_err) if is_loudnorm_silence_error(&nvenc_err) => {
            cleanup_staged();
            Err(nvenc_err)
        }
        Err(nvenc_err) => {
            cleanup_staged();
            let nvenc_msg = format_ffmpeg_error_tail(&nvenc_err.to_string(), 240);
            eprintln!(
                "vh-edl: h264_nvenc failed ({nvenc_msg}); retrying with software libx264 fallback"
            );
            match exec_encoder(TimelineVideoEncoder::Libx264Fallback) {
                Ok(value) => Ok(NvencAttemptOutcome {
                    value,
                    fell_back_to_libx264: true,
                    nvenc_failure: Some(nvenc_msg),
                }),
                Err(EdlError::RenderTimeout { timeout_ms, stderr }) => {
                    cleanup_staged();
                    Err(EdlError::RenderTimeout { timeout_ms, stderr })
                }
                Err(sw_err) => {
                    cleanup_staged();
                    let sw_msg =
                        format_ffmpeg_error_tail(&sw_err.to_string(), MAX_ERROR_TAIL_CHARS);
                    Err(EdlError::AssembleFailed(format!(
                        "nvenc failed ({nvenc_msg}); libx264 fallback failed ({sw_msg})"
                    )))
                }
            }
        }
    }
}

/// Forces the `libvpx` / `libvpx-vp9` decoder for VP8 / VP9 inputs that carry alpha; the native
/// decoders drop it.
fn push_video_decoder(cmd: &mut Command, path: &Path, facts: &HashMap<PathBuf, InputFacts>) {
    if let Some(decoder) = facts.get(path).and_then(|f| f.alpha_decoder) {
        cmd.args(["-c:v", decoder]);
    }
}

/// Adds every `-i` input of `compiled`, in the order its filter graph indexes them.
fn push_timeline_inputs(
    cmd: &mut Command,
    timeline: &ProjectTimeline,
    compiled: &CompiledTimelineGraph,
    facts: &HashMap<PathBuf, InputFacts>,
) {
    let fps_str = timeline.fps.clamp(24, 60).to_string();
    for input in &compiled.clip_inputs {
        if timeline.video_clips.len() >= 32 {
            cmd.args(["-threads:v", "2"]);
        }
        cmd.args(["-protocol_whitelist", "file"]);
        push_video_decoder(cmd, &input.path, facts);
        // Seek on the input side: decoding starts just before the group's first span instead
        // of at the start of the recording. The graph's trims are written against this seek.
        if let Some((seek_s, read_s)) = input.window {
            if seek_s > 0.0 {
                cmd.args(["-ss", &format!("{seek_s:.3}")]);
            }
            cmd.args(["-t", &format!("{read_s:.3}")]);
        }
        if let Some(dur_s) = input.still_loop_secs {
            cmd.args(["-loop", "1", "-framerate", &fps_str, "-t", &format!("{dur_s:.3}")]);
        }
        cmd.arg("-i").arg(&input.path);
    }

    for ov_in in &compiled.media_overlay_inputs {
        cmd.args(["-protocol_whitelist", "file"]);
        push_video_decoder(cmd, &ov_in.path, facts);
        if ov_in.is_image {
            let ov_dur_s = ((ov_in.duration_ms as f64) / 1000.0).max(0.05) + 0.1;
            cmd.args([
                "-loop",
                "1",
                "-framerate",
                &fps_str,
                "-t",
                &format!("{ov_dur_s:.3}"),
            ]);
        }
        cmd.arg("-i").arg(&ov_in.path);
    }

    for p in &compiled.audio_bed_paths {
        cmd.args(["-protocol_whitelist", "file"]).arg("-i").arg(p);
    }
}

/// Single `execve` argv strings are capped at 128 KiB on Linux (`MAX_ARG_STRLEN`).
/// Above 64 KiB, write the filtergraph to a temporary file so dense keyframe timelines
/// never fail to spawn with `E2BIG`.
const MAX_INLINE_FILTER_COMPLEX_BYTES: usize = 64 * 1024;

/// Returns `-/filter_complex` on `FFmpeg` 7+ (`FFmpeg` 9 removed `-filter_complex_script`)
/// and falls back to `-filter_complex_script` on `FFmpeg` < 7.
fn ffmpeg_filter_complex_file_flag() -> &'static str {
    static FLAG: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    FLAG.get_or_init(|| {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-version"]);
        if let Ok((status, stdout, _stderr)) =
            run_command_bounded(&mut cmd, Duration::from_secs(5), 4096)
            && status.success()
            && let Some(first_line) = stdout.lines().next()
            && let Some(rest) = first_line.strip_prefix("ffmpeg version ")
            && let Some(major_str) = rest.trim_start_matches('n').split(['.', '-']).next()
            && let Ok(major) = major_str.parse::<u32>()
            && major < 7
        {
            return "-filter_complex_script";
        }
        "-/filter_complex"
    })
}

fn attach_filter_complex(
    cmd: &mut Command,
    filter_complex: &str,
) -> Result<Option<tempfile::NamedTempFile>, EdlError> {
    use std::io::Write as _;
    if filter_complex.len() <= MAX_INLINE_FILTER_COMPLEX_BYTES {
        cmd.args(["-filter_complex", filter_complex]);
        return Ok(None);
    }
    let mut script = tempfile::Builder::new()
        .prefix(".vh-fg-")
        .suffix(".fg")
        .tempfile()?;
    script.write_all(filter_complex.as_bytes())?;
    script.flush()?;
    cmd.arg(ffmpeg_filter_complex_file_flag())
        .arg(script.path());
    Ok(Some(script))
}

fn build_timeline_ffmpeg_command(
    timeline: &ProjectTimeline,
    compiled: &CompiledTimelineGraph,
    facts: &HashMap<PathBuf, InputFacts>,
    audio_only: bool,
    encoder: TimelineVideoEncoder,
    staged: &Path,
) -> Result<(Command, Option<tempfile::NamedTempFile>), EdlError> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-y",
        "-v",
        "error",
        "-progress",
        "pipe:1",
        "-nostats",
    ]);
    // Bound filter frame pools on dense timelines, independently of CPU count.
    if !audio_only && timeline.video_clips.len() >= 32 {
        cmd.args(["-filter_complex_threads", "2"]);
    }
    push_timeline_inputs(&mut cmd, timeline, compiled, facts);
    let fg_script = attach_filter_complex(&mut cmd, compiled.filter_complex.as_str())?;
    if audio_only {
        cmd.args([
            "-map",
            &compiled.audio_map,
            "-vn",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
        ]);
    } else {
        cmd.args(["-map", &compiled.video_map, "-map", &compiled.audio_map]);
        match encoder {
            TimelineVideoEncoder::Nvenc => {
                cmd.args([
                    "-c:v",
                    "h264_nvenc",
                    "-preset",
                    "p4",
                    "-cq",
                    "18",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ]);
            }
            TimelineVideoEncoder::Libx264Primary => {
                cmd.args([
                    "-c:v",
                    "libx264",
                    "-crf",
                    "14",
                    "-preset",
                    "veryfast",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ]);
            }
            TimelineVideoEncoder::Libx264Fallback => {
                cmd.args([
                    "-c:v",
                    "libx264",
                    "-preset",
                    "medium",
                    "-crf",
                    "18",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ]);
            }
        }
        cmd.args(["-c:a", "aac", "-b:a", "320k", "-ar", "48000", "-ac", "2"]);
    }

    cmd.arg(staged)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok((cmd, fg_script))
}

/// Renders only the audio mix of `stage` (`Measure`, or `Limit` with `measure`) through
/// `loudnorm=...:print_format=json` into the null muxer and returns the measured values.
/// Returns `Ok(None)` when the mix is digital silence or loudnorm printed no usable result.
fn measure_timeline_loudness(
    timeline: &ProjectTimeline,
    clip_has_audio: &[bool],
    facts: &HashMap<PathBuf, InputFacts>,
    stage: LoudnormStage,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<LoudnormMeasurement>, EdlError> {
    let audio_opts = ExportOptions {
        preset: ExportPresetKind::AudioWavMaster,
        use_nvenc: false,
        burn_captions_ass: None,
    };
    let graph =
        compile_timeline_graph_inner(timeline, clip_has_audio, &audio_opts, stage)?;
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-nostats", "-v", "info"]);
    push_timeline_inputs(&mut cmd, timeline, &graph, facts);
    let _fg_script = attach_filter_complex(&mut cmd, graph.filter_complex.as_str())?;
    cmd.args(["-map", &graph.audio_map, "-f", "null", "-"]);
    let (status, _stdout, stderr) = probe::run_command_cancelable(
        &mut cmd,
        Duration::from_secs(MAX_FFMPEG_RENDER_SECS),
        4096,
        cancelled,
    )?;
    if !status.success() {
        let err = EdlError::AssembleFailed(format_ffmpeg_error_tail(&stderr, MAX_ERROR_TAIL_CHARS));
        if is_loudnorm_silence_error(&err) {
            return Ok(None);
        }
        return Err(err);
    }
    Ok(parse_loudnorm_measurement(&stderr))
}

/// Decides the final master's loudness stage. Linear when the measured true peak leaves room for
/// the gain; otherwise gain plus a 192 kHz peak limiter, with the gain corrected over a few
/// measured rounds (limiting costs loudness), never asking more than `MASTER_MAX_LIMITING_DB` of
/// peak reduction. Returns `Off` for digital silence.
fn plan_master_loudness(
    timeline: &ProjectTimeline,
    clip_has_audio: &[bool],
    facts: &HashMap<PathBuf, InputFacts>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(LoudnormStage, MasterLoudnessReport), EdlError> {
    let target = clamp_master_lufs(timeline.master_lufs);
    let mut report = MasterLoudnessReport {
        mode: "off",
        target_lufs: target,
        measured_lufs: f64::NEG_INFINITY,
        measured_true_peak_db: f64::NEG_INFINITY,
        gain_db: 0.0,
        limiting_db: 0.0,
        result_lufs: f64::NEG_INFINITY,
    };
    let Some(m) = measure_timeline_loudness(
        timeline,
        clip_has_audio,
        facts,
        LoudnormStage::Measure,
        cancelled,
    )?
    else {
        return Ok((LoudnormStage::Off, report));
    };
    report.measured_lufs = m.input_i;
    report.measured_true_peak_db = m.input_tp;
    let wanted_gain = target - m.input_i;
    if m.input_tp + wanted_gain <= MASTER_TRUE_PEAK_DB {
        report.mode = "linear";
        report.gain_db = wanted_gain;
        report.result_lufs = target;
        return Ok((LoudnormStage::Apply(m), report));
    }

    let max_gain = MASTER_LIMITER_CEILING_DB + MASTER_MAX_LIMITING_DB - m.input_tp;
    if wanted_gain > max_gain {
        // More limiting than the cap allows: let loudnorm ride the gain dynamically, with the
        // limiter only as the peak ceiling. Measured values and one pass can each come out
        // louder depending on the material, so both are measured and the louder one is kept.
        let mut best: Option<(LoudnormStage, f64)> = None;
        for measured in [Some(m), None] {
            let probe = LoudnormStage::Dynamic {
                measured,
                measure: true,
            };
            if let Some(got) =
                measure_timeline_loudness(timeline, clip_has_audio, facts, probe, cancelled)?
                && best.as_ref().is_none_or(|(_, l)| got.input_i > *l)
            {
                best = Some((
                    LoudnormStage::Dynamic {
                        measured,
                        measure: false,
                    },
                    got.input_i,
                ));
            }
        }
        if let Some((stage, result)) = best {
            report.mode = "dynamic";
            report.gain_db = wanted_gain;
            report.limiting_db = 0.0;
            report.result_lufs = result;
            return Ok((stage, report));
        }
    }
    let mut gain = wanted_gain.min(max_gain);
    let mut prev: Option<(f64, f64)> = None;
    let mut result = f64::NEG_INFINITY;
    for _ in 0..MASTER_LIMITER_ROUNDS {
        let stage = LoudnormStage::Limit {
            gain_db: gain,
            measure: true,
        };
        let Some(got) =
            measure_timeline_loudness(timeline, clip_has_audio, facts, stage, cancelled)?
        else {
            break;
        };
        result = got.input_i;
        let miss = target - result;
        if miss.abs() <= 0.15 || (miss > 0.0 && gain >= max_gain - 0.01) {
            break;
        }
        // Secant step on (gain, loudness); the first step assumes one dB per dB.
        let slope = prev
            .map(|(g0, l0)| (result - l0) / (gain - g0))
            .filter(|s| s.is_finite() && *s > 0.1)
            .unwrap_or(1.0);
        prev = Some((gain, result));
        gain = (gain + miss / slope).min(max_gain);
    }
    report.gain_db = gain;
    report.limiting_db = m.input_tp + gain - MASTER_LIMITER_CEILING_DB;
    report.result_lufs = result;
    report.mode = if gain >= max_gain - 0.01 && target - result > 0.5 {
        eprintln!(
            "vh-edl: master needs more than {MASTER_MAX_LIMITING_DB} dB of limiting to reach {target:.1} LUFS; landing at {result:.1} LUFS"
        );
        "limited_capped"
    } else {
        "limited"
    };
    Ok((
        LoudnormStage::Limit {
            gain_db: gain,
            measure: false,
        },
        report,
    ))
}

/// Adds `report` to the render's ffprobe JSON as `vh_master_loudness`.
fn attach_loudness_report(probe: String, report: Option<&MasterLoudnessReport>) -> String {
    let Some(report) = report else {
        return probe;
    };
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&probe) else {
        return probe;
    };
    let Some(obj) = v.as_object_mut() else {
        return probe;
    };
    let finite = |x: f64| if x.is_finite() { serde_json::json!(x) } else { serde_json::Value::Null };
    obj.insert(
        "vh_master_loudness".to_owned(),
        serde_json::json!({
            "mode": report.mode,
            "target_lufs": finite(report.target_lufs),
            "measured_lufs": finite(report.measured_lufs),
            "measured_true_peak_db": finite(report.measured_true_peak_db),
            "gain_db": finite(report.gain_db),
            "limiting_db": finite(report.limiting_db),
            "result_lufs": finite(report.result_lufs),
        }),
    );
    serde_json::to_string(&v).unwrap_or(probe)
}

/// Compiles a multi-track `ProjectTimeline` against an explicit `project_dir` (resolving relative
/// asset, overlay, audio bed, LUT, and caption paths inside `project_dir`), probing per-clip audio
/// streams, burning `timeline.captions` when enabled, applying master loudness normalization,
/// enforcing `yuv420p` + `+faststart`, falling back automatically from NVENC to `libx264` on
/// hardware encode errors, verifying full decode, and promoting atomically to `dest`.
pub fn compile_timeline_and_render_in_project<F: FnMut(f32)>(
    timeline: &ProjectTimeline,
    project_dir: &Path,
    dest: &ConfinedPath,
    opts: &ExportOptions,
    on_progress: F,
) -> Result<(ArtifactHash, String), EdlError> {
    render_timeline_cancelable(timeline, project_dir, dest, opts, on_progress, &|| false)
}

/// Reject occupied names before probing inputs. Publication still has to
/// refuse concurrent writers atomically.
pub fn check_render_destination(dest: &ConfinedPath) -> Result<(), EdlError> {
    match std::fs::symlink_metadata(dest.as_path()) {
        Ok(_) => Err(MediaError::TargetExists(dest.as_path().to_owned()).into()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn publish_interchange(dest: &ConfinedPath, body: &[u8]) -> Result<(), EdlError> {
    use std::io::Write as _;
    let path = dest.as_path();
    let parent = path.parent().ok_or_else(|| std::io::Error::other("missing parent"))?;
    let mut stage = tempfile::NamedTempFile::new_in(parent)?;
    stage.write_all(body)?;
    stage.as_file().sync_all()?;
    if let Err(error) = stage.persist_noclobber(path) {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            return Err(MediaError::TargetExists(path.to_owned()).into());
        }
        return Err(error.error.into());
    }
    Ok(())
}

/// Timeline media export with a per-render stop check shared by all input probes.
pub fn render_timeline_cancelable<F: FnMut(f32)>(
    timeline: &ProjectTimeline,
    project_dir: &Path,
    dest: &ConfinedPath,
    opts: &ExportOptions,
    on_progress: F,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<(ArtifactHash, String), EdlError> {
    render_timeline_with_guard(
        timeline,
        project_dir,
        dest,
        opts,
        &vh_media::GuardConfig::default(),
        on_progress,
        cancelled,
    )
}

/// Cancelable timeline export using the caller's dispatch-time memory thresholds.
pub fn render_timeline_with_guard<F: FnMut(f32)>(
    timeline: &ProjectTimeline,
    project_dir: &Path,
    dest: &ConfinedPath,
    opts: &ExportOptions,
    guard: &vh_media::GuardConfig,
    mut on_progress: F,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<(ArtifactHash, String), EdlError> {
    if cancelled() {
        return Err(EdlError::Io(std::io::ErrorKind::Interrupted.into()));
    }
    check_render_destination(dest)?;
    if matches!(
        opts.preset,
        ExportPresetKind::ResolveFcpxml | ExportPresetKind::OtioJson
    ) {
        let written = export_timeline_interchange(
            &timeline.title,
            timeline,
            project_dir,
            &[],
            &[],
            opts.preset,
            dest,
        )?;
        let sha = vh_media::sha256_file(&written)?;
        on_progress(1.0);
        let format = if opts.preset == ExportPresetKind::ResolveFcpxml {
            "fcpxml-1.10"
        } else {
            "otio-timeline-1"
        };
        return Ok((sha, serde_json::json!({"format":format}).to_string()));
    }
    if opts.preset == ExportPresetKind::KdenliveMlt {
        let written =
            export_kdenlive_mlt_in_project(&timeline.title, timeline, project_dir, &[], dest)?;
        let sha = vh_media::sha256_file(&written.path)?;
        on_progress(1.0);
        let mut probe = serde_json::json!({"format": "kdenlive-mlt"});
        if let Some(warning) = written.warning {
            probe["warning"] = warning.into();
        }
        return Ok((sha, probe.to_string()));
    }

    let audio_only = opts.preset == ExportPresetKind::AudioWavMaster;
    if timeline.video_clips.is_empty() && (!audio_only || timeline.audio_tracks.is_empty()) {
        return Err(EdlError::EmptyTimeline);
    }

    let resolved_tl = paths::resolve_and_validate_timeline_paths(timeline, project_dir, true)?;

    let (target_w, target_h) = target_dimensions_for_preset(opts.preset);
    let mut effective_opts = opts.clone();
    let mut _temp_captions_guard: Option<captions::TempCaptionsFile> = None;

    if !audio_only && resolved_tl.is_track_visible("T1") {
        if let Some(ref ass) = opts.burn_captions_ass {
            let resolved_ass = paths::resolve_and_validate_path(ass, project_dir, true)?;
            validate_ffmpeg_filter_path(&resolved_ass)?;
            effective_opts.burn_captions_ass = Some(resolved_ass);
        } else if !resolved_tl.captions.is_empty() {
            let created =
                captions::create_temp_captions_ass(&resolved_tl.captions, target_w, target_h)?;
            if let Some(ref temp_ass) = created {
                validate_ffmpeg_filter_path(temp_ass.path())?;
                effective_opts.burn_captions_ass = Some(temp_ass.path().to_path_buf());
            }
            _temp_captions_guard = created;
        }
    } else {
        effective_opts.burn_captions_ass = None;
    }

    // Probe every clip, media overlay and audio bed at once: one ffprobe each, run concurrently.
    let mut probe_paths: Vec<&Path> = Vec::new();
    probe_paths.extend(resolved_tl.video_clips.iter().map(|c| c.asset_path.as_path()));
    probe_paths.extend(
        resolved_tl
            .overlays
            .iter()
            .filter(|ov| ov.kind == OverlayKind::VideoPip)
            .map(|ov| Path::new(ov.source_or_text.trim())),
    );
    probe_paths.extend(resolved_tl.audio_tracks.iter().map(|t| t.asset_path.as_path()));
    probe_paths.sort_unstable();
    probe_paths.dedup();
    let facts: HashMap<PathBuf, InputFacts> = probe_paths
        .iter()
        .map(|p| p.to_path_buf())
        .zip(probe_inputs_concurrently(&probe_paths, cancelled))
        .collect();
    if cancelled() {
        return Err(EdlError::Io(std::io::ErrorKind::Interrupted.into()));
    }
    let has_audio = |p: &Path| facts.get(p).is_some_and(|f| f.has_audio);

    let clip_has_audio: Vec<bool> = resolved_tl
        .video_clips
        .iter()
        .map(|clip| has_audio(&clip.asset_path))
        .collect();

    let mut compiled = compile_timeline_graph_inner(
        &resolved_tl,
        &clip_has_audio,
        &effective_opts,
        LoudnormStage::Off,
    )?;

    for bed_path in &compiled.audio_bed_paths {
        if !bed_path.is_file() {
            return Err(EdlError::AssembleFailed(format!(
                "audio track file not found: {}",
                bed_path.display()
            )));
        }
        if !has_audio(bed_path) {
            return Err(EdlError::AssembleFailed(format!(
                "audio track has no audio stream: {}",
                bed_path.display()
            )));
        }
    }

    let parent = dest.as_path().parent().ok_or_else(|| {
        EdlError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    if !audio_only {
        vh_media::qc::check_free_disk_space_cancelable(parent, 1_073_741_824, cancelled)?;
    }

    let ram = vh_media::guard_telemetry(guard);
    if ram.status == "critical" {
        return Err(EdlError::Media(vh_media::MediaError::MemoryCritical {
            available_mb: ram.available_ram_mb,
            critical_mb: ram.critical_mb,
        }));
    }

    // Final master loudness: measure the mix first, then normalize (linear, or gain plus limiter).
    let mut loudness_report = None;
    if compiled.has_non_silent_audio {
        let (stage, report) =
            plan_master_loudness(&resolved_tl, &clip_has_audio, &facts, cancelled)?;
        if stage == LoudnormStage::Off {
            eprintln!(
                "vh-edl: loudness measurement found digital silence or no result; rendering without loudnorm"
            );
        }
        loudness_report = Some(report);
        compiled =
            compile_timeline_graph_inner(&resolved_tl, &clip_has_audio, &effective_opts, stage)?;
    }

    let work_id = ulid::Ulid::new();
    let mut staged_guard = StagedFileGuard::new(parent.join(format!(
        ".vh-stage-tl-{work_id}.{}",
        opts.preset.extension()
    )));
    let total_us = (resolved_tl.total_duration_ms().max(100) as f64) * 1000.0;
    let try_nvenc = !audio_only && opts.use_nvenc && nvenc_available();

    let run_render_pass = |graph: &CompiledTimelineGraph,
                           progress_cb: &mut F|
     -> Result<NvencAttemptOutcome<vh_core::DecodedArtifact>, EdlError> {
        execute_with_nvenc_fallback(
            try_nvenc,
            |encoder| {
                let (mut cmd, _fg_script) = build_timeline_ffmpeg_command(
                    &resolved_tl,
                    graph,
                    &facts,
                    audio_only,
                    encoder,
                    staged_guard.path(),
                )?;
                let guard = ChildKillGuard::spawn(&mut cmd, cancelled)?;
                let (status, stderr_text) = run_progress_child(
                    guard,
                    Duration::from_secs(MAX_FFMPEG_RENDER_SECS),
                    |line| {
                        if let Some(val) = line.strip_prefix("out_time_us=")
                            && let Ok(micros) = val.trim().parse::<u64>()
                        {
                            let frac = ((micros as f64) / total_us).clamp(0.0, 0.99) as f32;
                            progress_cb(frac);
                        }
                    },
                )?;
                if !status.success() {
                    staged_guard.remove_now();
                    return Err(EdlError::AssembleFailed(format_ffmpeg_error_tail(
                        &stderr_text,
                        MAX_ERROR_TAIL_CHARS,
                    )));
                }
                match vh_media::verify_full_decode_cancelable(staged_guard.path(), cancelled) {
                    Ok(decoded) => Ok(decoded),
                    Err(e) => {
                        staged_guard.remove_now();
                        Err(EdlError::Media(e))
                    }
                }
            },
            || staged_guard.remove_now(),
        )
    };

    let outcome = match run_render_pass(&compiled, &mut on_progress) {
        Ok(res) => res,
        Err(err) if compiled.has_non_silent_audio && is_loudnorm_silence_error(&err) => {
            staged_guard.remove_now();
            eprintln!(
                "vh-edl: loudnorm hit all-zero digital silence (-inf LUFS); retrying without loudnorm"
            );
            let fallback_graph = compile_timeline_graph_inner(
                &resolved_tl,
                &clip_has_audio,
                &effective_opts,
                LoudnormStage::Off,
            )?;
            run_render_pass(&fallback_graph, &mut on_progress)?
        }
        Err(err) => return Err(err),
    };

    if outcome.fell_back_to_libx264
        && let Some(ref reason) = outcome.nvenc_failure
    {
        eprintln!("vh-edl: software libx264 fallback succeeded after NVENC error: {reason}");
    }

    let decoded = outcome.value;
    let probe = attach_loudness_report(
        decoded.ffprobe_json().to_owned(),
        loudness_report.as_ref(),
    );
    if cancelled() {
        return Err(EdlError::Io(std::io::ErrorKind::Interrupted.into()));
    }
    let sha = promote_atomic(decoded, dest)?;
    staged_guard.disarm();
    on_progress(1.0);
    Ok((sha, probe))
}

/// Compiles a multi-track `ProjectTimeline` (per-clip speed, color grade, optional LUT,
/// transitions, text/image/picture-in-picture overlays, audio beds, and optional `.ass` captions) into
/// `dest` with live `FFmpeg` `-progress pipe:1` callbacks, full decode verification, and
/// crash-safe atomic promotion. Infers the owning `project_dir` from `dest` so relative timeline
/// asset paths resolve cleanly.
pub fn compile_timeline_and_render<F: FnMut(f32)>(
    timeline: &ProjectTimeline,
    dest: &ConfinedPath,
    opts: &ExportOptions,
    on_progress: F,
) -> Result<(ArtifactHash, String), EdlError> {
    let project_dir = paths::infer_project_dir(dest.as_path()).ok_or_else(|| {
        EdlError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    compile_timeline_and_render_in_project(timeline, &project_dir, dest, opts, on_progress)
}

/// Compiles a multi-clip `EditDecisionList` against an explicit `project_dir`, normalizing every
/// clip to a uniform resolution, SAR 1:1, 30fps `yuv420p` video stream and 48kHz stereo audio
/// stream (synthesizing `anullsrc` for silent or image clips), and promoting atomically to `dest`.
pub fn render_edl_and_promote_in_project(
    edl: &EditDecisionList,
    project_dir: &Path,
    dest: &ConfinedPath,
) -> Result<(ArtifactHash, String), EdlError> {
    if edl.clips.is_empty() {
        return Err(EdlError::EmptyTimeline);
    }
    let resolved = paths::resolve_and_validate_edl_paths(edl, project_dir, true)?;
    let parent = dest.as_path().parent().ok_or_else(|| {
        EdlError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    let work_id = ulid::Ulid::new();

    let (raw_w, raw_h) = resolved
        .clips
        .first()
        .and_then(|c| probe::probe_video_dimensions(&c.source_path))
        .unwrap_or((1920, 1080));
    let norm_w = ceil_even(raw_w.max(2));
    let norm_h = ceil_even(raw_h.max(2));

    let clip_is_image: Vec<bool> = resolved
        .clips
        .iter()
        .map(|clip| paths::is_still_image_path(&clip.source_path))
        .collect();
    let clip_has_audio: Vec<bool> = resolved
        .clips
        .iter()
        .enumerate()
        .map(|(i, clip)| !clip_is_image[i] && probe_has_audio_stream(&clip.source_path))
        .collect();

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-y", "-v", "error"]);
    for (i, clip) in resolved.clips.iter().enumerate() {
        cmd.args(["-protocol_whitelist", "file"]);
        if clip_is_image[i] {
            let v_in = finite_non_neg_f64(clip.video_in_sec, 0.0);
            let v_out = finite_non_neg_f64(clip.video_out_sec, v_in + 0.05).max(v_in + 0.05);
            let dur_s = v_out + 0.05;
            cmd.args(["-loop", "1", "-framerate", "30", "-t", &format!("{dur_s:.3}")]);
        }
        cmd.arg("-i").arg(&clip.source_path);
    }
    let music_idx = if let Some(ref music) = resolved.music_bed {
        if !music.is_file() {
            return Err(EdlError::AssembleFailed(format!(
                "music bed file not found: {}",
                music.display()
            )));
        }
        if !probe_has_audio_stream(music) {
            return Err(EdlError::AssembleFailed(format!(
                "music bed has no audio stream: {}",
                music.display()
            )));
        }
        cmd.args(["-protocol_whitelist", "file"]).arg("-i").arg(music);
        Some(resolved.clips.len())
    } else {
        None
    };
    let overlay_start_idx = resolved.clips.len() + usize::from(music_idx.is_some());
    for ov in &resolved.overlays {
        cmd.args(["-protocol_whitelist", "file"]);
        if paths::is_still_image_path(&ov.source_path) {
            let ov_start = finite_non_neg_f64(ov.start_sec, 0.0);
            let ov_end = finite_non_neg_f64(ov.end_sec, ov_start).max(ov_start);
            let ov_dur_s = (ov_end - ov_start).max(0.05) + 0.1;
            cmd.args([
                "-loop",
                "1",
                "-framerate",
                "30",
                "-t",
                &format!("{ov_dur_s:.3}"),
            ]);
        }
        cmd.arg("-i").arg(&ov.source_path);
    }

    let mut filter = String::new();
    let clip_durs: Vec<f64> = resolved
        .clips
        .iter()
        .enumerate()
        .map(|(i, clip)| {
            let v_in = finite_non_neg_f64(clip.video_in_sec, 0.0);
            let v_out = finite_non_neg_f64(clip.video_out_sec, v_in + 0.05).max(v_in + 0.05);
            let v_dur = v_out - v_in;
            if clip_has_audio[i] {
                let a_in = finite_non_neg_f64(clip.audio_in_sec, 0.0);
                let a_out = finite_non_neg_f64(clip.audio_out_sec, a_in);
                let a_dur = (a_out - a_in).max(0.0);
                if a_dur > 0.05 {
                    return v_dur.min(a_dur);
                }
            }
            v_dur
        })
        .collect();
    let min_clip_dur = clip_durs.iter().copied().fold(f64::INFINITY, f64::min);
    let crossfade_sec = finite_non_neg_f64(resolved.crossfade_sec, 0.0);
    let use_xfade =
        resolved.clips.len() >= 2 && crossfade_sec > 0.05 && min_clip_dur > 0.12;

    for (i, clip) in resolved.clips.iter().enumerate() {
        let v_in = finite_non_neg_f64(clip.video_in_sec, 0.0);
        let v_out = finite_non_neg_f64(clip.video_out_sec, v_in + 0.05).max(v_in + 0.05);
        let v_dur = v_out - v_in;
        let _ = writeln!(
            filter,
            "[{i}:v]trim=start={v_in:.3}:end={v_out:.3},setpts=PTS-STARTPTS,scale={norm_w}:{norm_h}:force_original_aspect_ratio=decrease,pad={norm_w}:{norm_h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30,format=yuv420p[v{i}];"
        );
        let a_in = finite_non_neg_f64(clip.audio_in_sec, 0.0);
        let a_out = finite_non_neg_f64(clip.audio_out_sec, a_in);
        if clip_has_audio[i] && (a_out - a_in) > 0.05 {
            let _ = writeln!(
                filter,
                "[{i}:a]atrim=start={a_in:.3}:end={a_out:.3},asetpts=PTS-STARTPTS,aresample=48000,aformat=channel_layouts=stereo[a{i}];"
            );
        } else {
            let _ = writeln!(filter, "anullsrc=r=48000:cl=stereo:d={v_dur:.3}[a{i}];");
        }
    }

    if use_xfade {
        let xfade_name = resolved.transition.ffmpeg_xfade_name().unwrap_or("fade");
        let fade_d = crossfade_sec.min(min_clip_dur * 0.45);
        let n = resolved.clips.len();
        let mut prev_v = String::from("[v0]");
        let mut prev_a = String::from("[a0]");
        let mut acc_dur = clip_durs[0];
        for (i, &dur_i) in clip_durs.iter().enumerate().skip(1) {
            let offset = (acc_dur - fade_d).max(0.0);
            let is_last = i + 1 == n;
            let next_v = if is_last {
                String::from("[vbase]")
            } else {
                format!("[vx{i}]")
            };
            let next_a = if is_last {
                String::from("[adial]")
            } else {
                format!("[ax{i}]")
            };
            let _ = writeln!(
                filter,
                "{prev_v}[v{i}]xfade=transition={xfade_name}:duration={fade_d:.3}:offset={offset:.3}{next_v};"
            );
            let _ = writeln!(
                filter,
                "{prev_a}[a{i}]acrossfade=d={fade_d:.3}:c1=tri:c2=tri{next_a};"
            );
            acc_dur = (acc_dur + dur_i - fade_d).max(0.0);
            prev_v = next_v;
            prev_a = next_a;
        }
    } else {
        let mut concat_inputs = String::new();
        for i in 0..resolved.clips.len() {
            let _ = write!(concat_inputs, "[v{i}][a{i}]");
        }
        let n = resolved.clips.len();
        let _ = writeln!(filter, "{concat_inputs}concat=n={n}:v=1:a=1[vbase][adial];");
    }

    let mut current_v = String::from("[vbase]");
    for (k, ov) in resolved.overlays.iter().enumerate() {
        let in_idx = overlay_start_idx + k;
        let next_v = format!("[vov{k}]");
        let eof_action = if paths::is_still_image_path(&ov.source_path) {
            "repeat"
        } else {
            "pass"
        };
        let ov_start = finite_non_neg_f64(ov.start_sec, 0.0);
        let ov_end = finite_non_neg_f64(ov.end_sec, ov_start).max(ov_start);
        let _ = writeln!(
            filter,
            "[{in_idx}:v]format=rgba,setpts=PTS-STARTPTS+{ov_start:.3}/TB[ov{k}];{current_v}[ov{k}]overlay=x={}:y={}:enable='between(t,{ov_start:.3},{ov_end:.3})':eof_action={eof_action}{next_v};",
            ov.x,
            ov.y,
        );
        current_v = next_v;
    }

    let _ = writeln!(filter, "{current_v}format=yuv420p[vout];");
    current_v = String::from("[vout]");

    let audio_map = if let Some(m_idx) = music_idx {
        let duck_db = if resolved.music_duck_db.is_finite() {
            resolved.music_duck_db.clamp(-60.0, 24.0)
        } else {
            -22.0
        };
        let _ = writeln!(
            filter,
            "[{m_idx}:a]aresample=48000,aformat=channel_layouts=stereo,volume={duck_db:.1}dB[amus];[adial][amus]amix=inputs=2:duration=first:dropout_transition=2[aout]"
        );
        "[aout]"
    } else {
        "[adial]"
    };

    let filter_clean = filter.trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    let mut staged_guard =
        StagedFileGuard::new(parent.join(format!(".vh-stage-edl-{work_id}.mp4")));
    let _fg_script = attach_filter_complex(&mut cmd, filter_clean)?;
    cmd.args(["-map", &current_v, "-map", audio_map])
        .args([
            "-c:v",
            "libx264",
            "-crf",
            "12",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "-c:a",
            "aac",
            "-b:a",
            "320k",
            "-ar",
            "48000",
            "-ac",
            "2",
        ])
        .arg(staged_guard.path());

    let (status, _stdout, stderr_text) = run_command_bounded(
        &mut cmd,
        Duration::from_secs(MAX_FFMPEG_RENDER_SECS),
        4096,
    )?;
    if !status.success() {
        return Err(EdlError::AssembleFailed(format_ffmpeg_error_tail(
            &stderr_text,
            MAX_ERROR_TAIL_CHARS,
        )));
    }

    let decoded = verify_full_decode(staged_guard.path())?;
    let probe = decoded.ffprobe_json().to_owned();
    let sha = promote_atomic(decoded, dest)?;
    staged_guard.disarm();
    Ok((sha, probe))
}

/// Compiles a multi-clip `EditDecisionList` (with independent video/audio trim bounds and
/// optional ducked music bed) into a single promoted MP4 verified by full decode + SHA-256.
/// Infers `project_dir` from `dest` so relative clip paths resolve cleanly.
pub fn render_edl_and_promote(
    edl: &EditDecisionList,
    dest: &ConfinedPath,
) -> Result<(ArtifactHash, String), EdlError> {
    let project_dir = paths::infer_project_dir(dest.as_path()).ok_or_else(|| {
        EdlError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    render_edl_and_promote_in_project(edl, &project_dir, dest)
}

/// Private copies survive only until publication or cancellation.
pub struct StagedDelivery {
    files: Vec<(tempfile::NamedTempFile, PathBuf, ArtifactHash)>,
    handoff: tempfile::NamedTempFile,
    summary: DeliverySummary,
}

impl StagedDelivery {
    pub fn publish(self) -> Result<DeliverySummary, EdlError> {
        let Self {
            files,
            handoff,
            summary,
        } = self;
        reject_url_or_symlink(&summary.ready_dir)?;
        // Serialize commits so a second delivery cannot reuse a file about to be rolled back.
        #[cfg(unix)]
        let directory = std::fs::File::open(&summary.ready_dir)?;
        #[cfg(unix)]
        directory.lock()?;
        let mut pending = Vec::new();
        let mut names = HashMap::new();
        for (copy, dst, sha) in &files {
            reject_url_or_symlink(dst)?;
            let conflict = || {
                EdlError::DeliveryConflict(
                    dst.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                )
            };
            if let Some(previous) = names.insert(dst, sha) {
                if previous != sha {
                    return Err(conflict());
                }
            } else if dst.try_exists()? {
                if !dst.is_file() || vh_media::sha256_file(dst)? != *sha {
                    return Err(conflict());
                }
            } else {
                pending.push((copy, dst));
            }
        }
        let mut published = Vec::new();
        let commit = || -> Result<(), EdlError> {
            for (copy, dst) in pending {
                vh_core::fs::publish_noreplace(copy.path(), dst)?;
                published.push(dst);
            }
            reject_url_or_symlink(&summary.handoff_md)?;
            handoff.persist(&summary.handoff_md).map_err(|e| e.error)?;
            Ok(())
        };
        if let Err(error) = commit() {
            let mut rollback_error = None;
            for dst in published {
                if let Err(e) = std::fs::remove_file(dst) {
                    rollback_error = Some(e);
                }
            }
            if let Some(e) = rollback_error {
                return Err(std::io::Error::other(format!(
                    "{error}. Delivery rollback failed: {e}"
                ))
                .into());
            }
            return Err(error);
        }
        Ok(summary)
    }
}

/// Measure only the verified private copies. Call publish after the final cancellation check.
pub fn stage_delivery(
    project_dir: &Path,
    project_title: &str,
    mp4s: &[(PathBuf, ArtifactHash)],
    caveats: &str,
    mut measure: impl FnMut(&Path) -> Option<f64>,
) -> Result<StagedDelivery, EdlError> {
    let ready_dir = project_dir.join("ready ones");
    let handoff_md = project_dir.join("HANDOFF.md");
    reject_url_or_symlink(&handoff_md)?;
    reject_url_or_symlink(&ready_dir)?;
    std::fs::create_dir_all(&ready_dir)?;
    let mut files = Vec::new();
    let mut has_unmeasured = false;
    let mut md = format!(
        "# Delivery Handoff: {project_title}\n\n- **Exported at**: `{}`\n- **Delivery folder**: `ready ones/` (MP4s only; WAVs and intermediates retained in project folder)\n\n## Verified Deliverables\n\n",
        jiff::Timestamp::now()
    );

    for (src, sha) in mp4s {
        reject_url_or_symlink(src)?;
        let confined = ConfinedPath::new(project_dir, &std::path::absolute(src)?)?;
        let fname = src
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| vh_core::CoreError::PathConfined(src.clone()))?;
        let dst = ready_dir.join(fname);
        reject_url_or_symlink(&dst)?;
        let copy = tempfile::NamedTempFile::new_in(&ready_dir)?;
        std::fs::copy(confined.as_path(), copy.path())?;
        if vh_media::sha256_file(copy.path())? != *sha {
            return Err(EdlError::StaleArtifact(fname.to_owned()));
        }
        let lufs = measure(copy.path()).filter(|value| value.is_finite());
        has_unmeasured |= lufs.is_none();
        let loudness = lufs.map_or_else(
            || "not measured".to_owned(),
            |value| format!("{value:.1} LUFS"),
        );
        let _ = writeln!(
            md,
            "- `{fname}` | sha256:`{}` | stereo loudness: `{loudness}`",
            sha.short_hex()
        );
        files.push((copy, dst, *sha));
    }
    let _ = writeln!(md, "\n## Notes & Caveats\n\n{caveats}\n");
    let handoff = tempfile::NamedTempFile::new_in(project_dir)?;
    std::fs::write(handoff.path(), md)?;
    let summary = DeliverySummary {
        ready_dir,
        handoff_md,
        delivered_mp4s: files.iter().map(|(_, dst, _)| dst.clone()).collect(),
        has_unmeasured,
    };
    Ok(StagedDelivery {
        files,
        handoff,
        summary,
    })
}

pub fn export_ready_ones_and_handoff(
    project_dir: &Path,
    project_title: &str,
    mp4s: &[(PathBuf, ArtifactHash)],
    caveats: &str,
    measure: impl FnMut(&Path) -> Option<f64>,
) -> Result<DeliverySummary, EdlError> {
    stage_delivery(project_dir, project_title, mp4s, caveats, measure)?.publish()
}

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn escape_ffmpeg_filter_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        if ch.is_ascii_control() {
            continue;
        }
        match ch {
            '\\' => out.push_str("\\\\"),
            ':' => out.push_str("\\:"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            // Two-level FFmpeg filtergraph quote escaping (`'\\\''` inside `'...'`).
            '\'' => out.push_str("'\\\\\\''"),
            _ => out.push(ch),
        }
    }
    out
}

fn secs_to_fcpxml_rational(secs: f64) -> String {
    let safe_secs = if secs.is_finite() {
        secs.clamp(0.0, 86_400.0 * 365.0)
    } else {
        0.0
    };
    format!("{}/3000s", (safe_secs * 3000.0).round() as u64)
}

// Both formats place a dissolve around an edit point. Reserve the media
// handles from the two clip bodies so the overlap counts exactly once.
struct InterchangeTiming {
    speed: f64,
    duration: f64,
    head: f64,
    tail: f64,
    dissolve: f64,
}

impl InterchangeTiming {
    fn body(&self) -> f64 {
        self.duration - self.head - self.tail
    }
}

fn interchange_timing(
    edl: &EditDecisionList,
    timeline: Option<&ProjectTimeline>,
) -> Result<Vec<InterchangeTiming>, EdlError> {
    let mut timings: Vec<InterchangeTiming> = Vec::with_capacity(edl.clips.len());
    for (i, clip) in edl.clips.iter().enumerate() {
        let mut speed = 1.0;
        let mut duration = (clip.video_out_sec - clip.video_in_sec).max(0.0);
        let mut dissolve = 0.0;
        if let Some(tl) = timeline {
            let c = &tl.video_clips[i];
            speed = f64::from(c.speed);
            if !speed.is_finite() || speed <= 0.05 || c.effective_duration_ms() == 0 {
                return Err(EdlError::AssembleFailed(format!(
                    "Invalid speed or duration for {}",
                    clip.label
                )));
            }
            duration = c.effective_duration_ms() as f64 / 1000.0;
            if c.transition_in != TransitionKind::Cut && c.transition_ms > 0 {
                if i == 0 || c.transition_in != TransitionKind::Dissolve {
                    return Err(EdlError::AssembleFailed(format!(
                        "Cannot export {} transition before {}. Use a cut or a dissolve between clips.",
                        c.transition_in.label(),
                        clip.label
                    )));
                }
                // Match ProjectTimeline::overlap_before, including its half-clip cap.
                dissolve = c
                    .transition_ms
                    .min(tl.video_clips[i - 1].effective_duration_ms() / 2)
                    .min(c.effective_duration_ms() / 2) as f64
                    / 1000.0;
            }
        } else if i > 0 && edl.crossfade_sec > 0.0 && edl.transition != EdlTransitionKind::Cut {
            if edl.transition != EdlTransitionKind::Dissolve
                || edl.crossfade_sec > duration
                || edl.crossfade_sec > timings[i - 1].duration
            {
                return Err(EdlError::AssembleFailed("Cannot represent this EDL transition. Use a dissolve within both clip durations.".into()));
            }
            dissolve = edl.crossfade_sec;
        }
        let head = (dissolve * 1000.0 / 2.0).floor() / 1000.0;
        if let Some(prev) = timings.last_mut() {
            prev.tail = dissolve - head;
        }
        timings.push(InterchangeTiming {
            speed,
            duration,
            head,
            tail: 0.0,
            dissolve,
        });
    }
    Ok(timings)
}

/// Export the edited timeline without losing per-clip timing in the legacy EDL.
pub fn export_timeline_interchange(
    title: &str,
    timeline: &ProjectTimeline,
    project_dir: &Path,
    scenes: &[vh_core::SceneCard],
    annotations: &[vh_core::FrameAnnotation],
    preset: ExportPresetKind,
    dest: &ConfinedPath,
) -> Result<PathBuf, EdlError> {
    check_render_destination(dest)?;
    let resolved = paths::resolve_and_validate_timeline_paths(timeline, project_dir, false)?;
    let edl = timeline_to_edl(&resolved);
    match preset {
        ExportPresetKind::ResolveFcpxml => {
            export_fcpxml_1_10_inner(title, &edl, scenes, annotations, dest, Some(&resolved))
        }
        ExportPresetKind::OtioJson => {
            export_otio_json_inner(title, &edl, scenes, dest, Some(&resolved))
        }
        _ => Err(EdlError::AssembleFailed(
            "Expected an FCPXML or OTIO preset".into(),
        )),
    }
}

/// Exports a valid `FCPXML 1.10` timeline with clip assets resolved against `project_dir`,
/// `SceneCard` chapter markers, and `FrameAnnotation` note markers for `DaVinci` Resolve, Final
/// Cut Pro, or Premiere import.
pub fn export_fcpxml_1_10_in_project(
    title: &str,
    edl: &EditDecisionList,
    project_dir: &Path,
    scenes: &[vh_core::SceneCard],
    annotations: &[vh_core::FrameAnnotation],
    dest: &ConfinedPath,
) -> Result<PathBuf, EdlError> {
    let resolved = paths::resolve_and_validate_edl_paths(edl, project_dir, false)?;
    export_fcpxml_1_10_inner(title, &resolved, scenes, annotations, dest, None)
}

/// Exports a valid `FCPXML 1.10` timeline with clip assets, `SceneCard` chapter markers,
/// and `FrameAnnotation` note markers for `DaVinci` Resolve, Final Cut Pro, or Premiere import.
/// Relative clip paths are resolved against the inferred project root of `dest`.
pub fn export_fcpxml_1_10(
    title: &str,
    edl: &EditDecisionList,
    scenes: &[vh_core::SceneCard],
    annotations: &[vh_core::FrameAnnotation],
    dest: &ConfinedPath,
) -> Result<PathBuf, EdlError> {
    if let Some(project_dir) = paths::infer_project_dir(dest.as_path()) {
        export_fcpxml_1_10_in_project(title, edl, &project_dir, scenes, annotations, dest)
    } else {
        export_fcpxml_1_10_inner(title, edl, scenes, annotations, dest, None)
    }
}

fn export_fcpxml_1_10_inner(
    title: &str,
    edl: &EditDecisionList,
    scenes: &[vh_core::SceneCard],
    annotations: &[vh_core::FrameAnnotation],
    dest: &ConfinedPath,
    timeline: Option<&ProjectTimeline>,
) -> Result<PathBuf, EdlError> {
    let timings = interchange_timing(edl, timeline)?;
    let total_sec = timings.iter().map(InterchangeTiming::body).sum();
    let total_rat = secs_to_fcpxml_rational(total_sec);

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE fcpxml>\n\
         <fcpxml version=\"1.10\">\n  <resources>\n\
           <format id=\"r1\" name=\"FFVideoFormat1080p30\" frameDuration=\"100/3000s\" width=\"1920\" height=\"1080\"/>\n",
    );

    if timings.iter().any(|t| t.dissolve > 0.0) {
        xml.push_str(
            r#"    <effect id="crossDissolve" name="Cross Dissolve" uid="FFCrossDissolve"/>
"#,
        );
    }
    for (idx, clip) in edl.clips.iter().enumerate() {
        let rid = idx + 2;
        let dur_rat = secs_to_fcpxml_rational(if timeline.is_some() {
            clip.video_out_sec
        } else {
            (clip.video_out_sec - clip.video_in_sec).max(0.0)
        });
        let src_url = format!("file://{}", clip.source_path.display());
        let _ = writeln!(
            xml,
            "    <asset id=\"r{rid}\" name=\"{}\" start=\"0s\" duration=\"{dur_rat}\" hasVideo=\"1\" hasAudio=\"1\">\n\
                 <media-rep kind=\"original-media\" src=\"{}\"/>\n\
               </asset>",
            xml_escape(&clip.label),
            xml_escape(&src_url),
        );
    }

    let _ = writeln!(
        xml,
        "  </resources>\n  <library>\n    <event name=\"{}\">\n      <project name=\"{}\">\n\
         <sequence format=\"r1\" duration=\"{total_rat}\" tcStart=\"0s\" tcFormat=\"NDF\">\n          <spine>",
        xml_escape(title),
        xml_escape(title),
    );

    let mut cursor_sec = 0.0_f64;
    for (idx, clip) in edl.clips.iter().enumerate() {
        let rid = idx + 2;
        let timing = &timings[idx];
        if timing.dissolve > 0.0 {
            let _ = writeln!(
                xml,
                r#"            <transition name="Cross Dissolve" offset="{}" duration="{}"><filter-video ref="crossDissolve"/></transition>"#,
                secs_to_fcpxml_rational(cursor_sec - timing.head),
                secs_to_fcpxml_rational(timing.dissolve)
            );
        }
        let clip_dur = timing.body();
        let offset_rat = secs_to_fcpxml_rational(cursor_sec);
        let start_rat = secs_to_fcpxml_rational(clip.video_in_sec + timing.head);
        let dur_rat = secs_to_fcpxml_rational(clip_dur);
        let _ = writeln!(
            xml,
            "            <asset-clip ref=\"r{rid}\" offset=\"{offset_rat}\" name=\"{}\" start=\"{start_rat}\" duration=\"{dur_rat}\">",
            xml_escape(&clip.label),
        );
        if (timing.speed - 1.0).abs() > f64::EPSILON {
            let _ = writeln!(
                xml,
                r#"              <timeMap>
                <timept time="{0}" value="{0}" interp="linear"/>
                <timept time="{1}" value="{2}" interp="linear"/>
              </timeMap>"#,
                secs_to_fcpxml_rational(clip.video_in_sec),
                secs_to_fcpxml_rational(clip.video_in_sec + timing.duration),
                secs_to_fcpxml_rational(clip.video_out_sec)
            );
        }
        if idx == 0 {
            for scene in scenes {
                let st_rat = secs_to_fcpxml_rational((scene.start_ms as f64) / 1000.0);
                let _ = writeln!(
                    xml,
                    "              <chapter-marker start=\"{st_rat}\" duration=\"100/3000s\" value=\"{}\"/>",
                    xml_escape(&scene.title),
                );
            }
            for ann in annotations {
                let st_rat = secs_to_fcpxml_rational((ann.frame_ms as f64) / 1000.0);
                let _ = writeln!(
                    xml,
                    "              <marker start=\"{st_rat}\" duration=\"100/3000s\" value=\"{}\"/>",
                    xml_escape(&ann.note),
                );
            }
        }
        xml.push_str("            </asset-clip>\n");
        cursor_sec += clip_dur;
    }

    if edl.clips.is_empty() {
        let _ = writeln!(
            xml,
            "            <gap name=\"Empty Timeline\" offset=\"0s\" duration=\"100/3000s\">"
        );
        for scene in scenes {
            let st_rat = secs_to_fcpxml_rational((scene.start_ms as f64) / 1000.0);
            let _ = writeln!(
                xml,
                "              <chapter-marker start=\"{st_rat}\" duration=\"100/3000s\" value=\"{}\"/>",
                xml_escape(&scene.title),
            );
        }
        for ann in annotations {
            let st_rat = secs_to_fcpxml_rational((ann.frame_ms as f64) / 1000.0);
            let _ = writeln!(
                xml,
                "              <marker start=\"{st_rat}\" duration=\"100/3000s\" value=\"{}\"/>",
                xml_escape(&ann.note),
            );
        }
        xml.push_str("            </gap>\n");
    }

    xml.push_str(
        "          </spine>\n        </sequence>\n      </project>\n    </event>\n  </library>\n</fcpxml>\n",
    );

    publish_interchange(dest, xml.as_bytes())?;
    Ok(dest.as_path().to_path_buf())
}

/// Exports a valid `OpenTimelineIO` `Timeline.1` JSON document with clip paths resolved against
/// `project_dir` and `SceneCard` markers.
pub fn export_otio_json_in_project(
    title: &str,
    edl: &EditDecisionList,
    project_dir: &Path,
    scenes: &[vh_core::SceneCard],
    dest: &ConfinedPath,
) -> Result<PathBuf, EdlError> {
    let resolved = paths::resolve_and_validate_edl_paths(edl, project_dir, false)?;
    export_otio_json_inner(title, &resolved, scenes, dest, None)
}

/// Exports a valid `OpenTimelineIO` `Timeline.1` JSON document with clips and `SceneCard` markers.
/// Relative clip paths are resolved against the inferred project root of `dest`.
pub fn export_otio_json(
    title: &str,
    edl: &EditDecisionList,
    scenes: &[vh_core::SceneCard],
    dest: &ConfinedPath,
) -> Result<PathBuf, EdlError> {
    if let Some(project_dir) = paths::infer_project_dir(dest.as_path()) {
        export_otio_json_in_project(title, edl, &project_dir, scenes, dest)
    } else {
        export_otio_json_inner(title, edl, scenes, dest, None)
    }
}

fn export_otio_json_inner(
    title: &str,
    edl: &EditDecisionList,
    scenes: &[vh_core::SceneCard],
    dest: &ConfinedPath,
    timeline: Option<&ProjectTimeline>,
) -> Result<PathBuf, EdlError> {
    let rate = 30.0_f64;
    let timings = interchange_timing(edl, timeline)?;
    let time = |seconds: f64| serde_json::json!({"OTIO_SCHEMA":"RationalTime.1","rate":rate,"value":seconds*rate});
    let mut clips_json = Vec::new();
    for (clip, timing) in edl.clips.iter().zip(timings) {
        if timing.dissolve > 0.0 {
            clips_json.push(serde_json::json!({
                "OTIO_SCHEMA":"Transition.1","transition_type":"SMPTE_Dissolve","name":"Cross Dissolve",
                "in_offset":time(timing.head),"out_offset":time(timing.dissolve-timing.head)
            }));
        }
        // Clip.1 uses the single media_reference field. Clip.2 requires a map.
        let mut item = serde_json::json!({
            "OTIO_SCHEMA": "Clip.1",
            "name": clip.label,
            "media_reference": {
                "OTIO_SCHEMA": "ExternalReference.1",
                "target_url": format!("file://{}", clip.source_path.display()),
            },
            "source_range": {
                "OTIO_SCHEMA": "TimeRange.1",
                "start_time":time(clip.video_in_sec+timing.head*timing.speed),
                "duration":time(timing.body()),
            },
        });
        if (timing.speed - 1.0).abs() > f64::EPSILON {
            item["effects"] = serde_json::json!([{"OTIO_SCHEMA":"LinearTimeWarp.1","effect_name":"LinearTimeWarp","time_scalar":timing.speed}]);
        }
        clips_json.push(item);
    }

    let markers_json: Vec<serde_json::Value> = scenes
        .iter()
        .map(|scene| {
            serde_json::json!({
                "OTIO_SCHEMA": "Marker.2",
                "name": scene.title,
                "color": "GREEN",
                "marked_range": {
                    "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": {
                        "OTIO_SCHEMA": "RationalTime.1",
                        "rate": rate,
                        "value": ((scene.start_ms as f64) / 1000.0 * rate).round(),
                    },
                    "duration": {
                        "OTIO_SCHEMA": "RationalTime.1",
                        "rate": rate,
                        "value": ((scene.duration_ms as f64) / 1000.0 * rate).round(),
                    },
                },
                "metadata": {
                    "scene_id": scene.scene_id,
                    "summary": scene.summary,
                },
            })
        })
        .collect();

    let otio = serde_json::json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": title,
        "global_start_time": {
            "OTIO_SCHEMA": "RationalTime.1",
            "rate": rate,
            "value": 0.0,
        },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "children": [
                {
                    "OTIO_SCHEMA": "Track.1",
                    "name": "Video 1",
                    "kind": "Video",
                    "children": clips_json,
                    "markers": markers_json,
                }
            ],
        },
    });

    let serialized =
        serde_json::to_string_pretty(&otio).map_err(|e| EdlError::AssembleFailed(e.to_string()))?;
    publish_interchange(dest, serialized.as_bytes())?;
    Ok(dest.as_path().to_path_buf())
}

fn ms_to_frames(ms: u64, fps: u32) -> u64 {
    (((ms as f64) / 1000.0) * f64::from(fps)).round() as u64
}

/// Checks whether the `Kdenlive` `Flatpak` (`org.kde.kdenlive`) is installed locally under a
/// bounded timeout.
pub fn detect_kdenlive_flatpak() -> bool {
    let mut cmd = Command::new("flatpak");
    cmd.args(["info", "org.kde.kdenlive"]);
    run_command_bounded(&mut cmd, Duration::from_secs(5), 256)
        .is_ok_and(|(st, _, _)| st.success())
}

#[derive(Debug)]
pub struct KdenliveExport {
    pub path: PathBuf,
    pub warning: Option<String>,
}

/// Exports a valid `Kdenlive` `MLT` XML project (tracks `V1`, `V2`, `A1`, `A2`, scene and
/// timeline guides) with relative asset paths resolved against `project_dir`, plus a sibling
/// `kdenlive-capabilities.json` fidelity report.
pub fn export_kdenlive_mlt_in_project(
    title: &str,
    timeline: &ProjectTimeline,
    project_dir: &Path,
    scenes: &[vh_core::SceneCard],
    dest: &ConfinedPath,
) -> Result<KdenliveExport, EdlError> {
    let resolved = paths::resolve_and_validate_timeline_paths(timeline, project_dir, false)?;
    export_kdenlive_mlt_inner(title, &resolved, scenes, dest)
}

/// Exports a valid `Kdenlive` `MLT` XML project (tracks `V1`, `V2`, `A1`, `A2`, scene and
/// timeline guides) plus a sibling `kdenlive-capabilities.json` fidelity report.
/// Relative asset paths are resolved against the inferred project root of `dest`.
pub fn export_kdenlive_mlt(
    title: &str,
    timeline: &ProjectTimeline,
    scenes: &[vh_core::SceneCard],
    dest: &ConfinedPath,
) -> Result<KdenliveExport, EdlError> {
    if let Some(project_dir) = paths::infer_project_dir(dest.as_path()) {
        export_kdenlive_mlt_in_project(title, timeline, &project_dir, scenes, dest)
    } else {
        export_kdenlive_mlt_inner(title, timeline, scenes, dest)
    }
}

fn export_kdenlive_mlt_inner(
    title: &str,
    timeline: &ProjectTimeline,
    scenes: &[vh_core::SceneCard],
    dest: &ConfinedPath,
) -> Result<KdenliveExport, EdlError> {
    let fps = timeline.fps.clamp(24, 60);
    let width = timeline.width.max(320);
    let height = timeline.height.max(180);
    let total_frames = ms_to_frames(timeline.total_duration_ms().max(1_000), fps).max(1);

    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <mlt LC_NUMERIC=\"C\" version=\"7.0.0\" title=\"{}\">\n\
         \x20 <profile description=\"Clipnic {width}x{height}@{fps}\" width=\"{width}\" height=\"{height}\" progressive=\"1\" sample_aspect_num=\"1\" sample_aspect_den=\"1\" display_aspect_num=\"16\" display_aspect_den=\"9\" frame_rate_num=\"{fps}\" frame_rate_den=\"1\" colorspace=\"709\"/>\n\
         \x20 <producer id=\"black_track\" in=\"0\" out=\"{total_frames}\">\n\
         \x20   <property name=\"resource\">black</property>\n\
         \x20   <property name=\"mlt_service\">color</property>\n\
         \x20 </producer>\n",
        xml_escape(title)
    );

    for (idx, clip) in timeline.video_clips.iter().enumerate() {
        let in_f = ms_to_frames(clip.source_in_ms, fps);
        let out_f = ms_to_frames(clip.source_out_ms, fps)
            .saturating_sub(1)
            .max(in_f);
        let _ = writeln!(
            xml,
            "  <producer id=\"producer_v{idx}\" in=\"{in_f}\" out=\"{out_f}\">\n\
               <property name=\"resource\">{}</property>\n\
               <property name=\"kdenlive:clipname\">{}</property>\n\
             </producer>",
            xml_escape(&clip.asset_path.display().to_string()),
            xml_escape(&clip.label)
        );
    }

    let mut media_overlays = Vec::new();
    for (idx, ov) in timeline.overlays.iter().enumerate() {
        if matches!(ov.kind, OverlayKind::Image | OverlayKind::VideoPip)
            && !ov.source_or_text.trim().is_empty()
        {
            let dur_f = ms_to_frames(ov.duration_ms, fps).max(1);
            let out_f = dur_f.saturating_sub(1);
            let _ = writeln!(
                xml,
                "  <producer id=\"producer_ov{idx}\" in=\"0\" out=\"{out_f}\">\n\
                   <property name=\"resource\">{}</property>\n\
                   <property name=\"kdenlive:clipname\">{}</property>\n\
                 </producer>",
                xml_escape(ov.source_or_text.trim()),
                xml_escape(&ov.overlay_id)
            );
            media_overlays.push((idx, ov));
        }
    }

    for (idx, track) in timeline.audio_tracks.iter().enumerate() {
        let dur_f = ms_to_frames(track.duration_ms, fps).max(1);
        let out_f = dur_f.saturating_sub(1);
        let _ = writeln!(
            xml,
            "  <producer id=\"producer_a{idx}\" in=\"0\" out=\"{out_f}\">\n\
               <property name=\"resource\">{}</property>\n\
               <property name=\"kdenlive:clipname\">{}</property>\n\
             </producer>",
            xml_escape(&track.asset_path.display().to_string()),
            xml_escape(&track.label)
        );
    }

    // V1 playlist
    xml.push_str("  <playlist id=\"playlist_v1\">\n    <property name=\"kdenlive:track_name\">V1</property>\n");
    if timeline.is_track_locked("V1") {
        xml.push_str("    <property name=\"kdenlive:locked_track\">1</property>\n");
    }
    for (idx, clip) in timeline.video_clips.iter().enumerate() {
        let in_f = ms_to_frames(clip.source_in_ms, fps);
        let out_f = ms_to_frames(clip.source_out_ms, fps)
            .saturating_sub(1)
            .max(in_f);
        let _ = writeln!(
            xml,
            "    <entry producer=\"producer_v{idx}\" in=\"{in_f}\" out=\"{out_f}\"/>"
        );
    }
    xml.push_str("  </playlist>\n");

    // V2 playlist (overlays)
    xml.push_str("  <playlist id=\"playlist_v2\">\n    <property name=\"kdenlive:track_name\">V2</property>\n");
    if timeline.is_track_locked("V2") {
        xml.push_str("    <property name=\"kdenlive:locked_track\">1</property>\n");
    }
    let mut overlay_track_cursor = 0u64;
    for (idx, ov) in &media_overlays {
        let start_f = ms_to_frames(ov.start_ms, fps);
        if start_f > overlay_track_cursor {
            let blank = start_f - overlay_track_cursor;
            let _ = writeln!(xml, "    <blank length=\"{blank}\"/>");
            overlay_track_cursor = start_f;
        }
        let dur_f = ms_to_frames(ov.duration_ms, fps).max(1);
        let out_f = dur_f.saturating_sub(1);
        let _ = writeln!(
            xml,
            "    <entry producer=\"producer_ov{idx}\" in=\"0\" out=\"{out_f}\"/>"
        );
        overlay_track_cursor = overlay_track_cursor.saturating_add(dur_f);
    }
    xml.push_str("  </playlist>\n");

    // A1 playlist (dialogue from V1 clips)
    xml.push_str("  <playlist id=\"playlist_a1\">\n    <property name=\"kdenlive:track_name\">A1</property>\n    <property name=\"kdenlive:audio_track\">1</property>\n");
    if timeline.is_track_locked("A1") {
        xml.push_str("    <property name=\"kdenlive:locked_track\">1</property>\n");
    }
    for (idx, clip) in timeline.video_clips.iter().enumerate() {
        let in_f = ms_to_frames(clip.source_in_ms, fps);
        let out_f = ms_to_frames(clip.source_out_ms, fps)
            .saturating_sub(1)
            .max(in_f);
        let _ = writeln!(
            xml,
            "    <entry producer=\"producer_v{idx}\" in=\"{in_f}\" out=\"{out_f}\"/>"
        );
    }
    xml.push_str("  </playlist>\n");

    // A2 playlist (music and SFX beds)
    xml.push_str("  <playlist id=\"playlist_a2\">\n    <property name=\"kdenlive:track_name\">A2</property>\n    <property name=\"kdenlive:audio_track\">1</property>\n");
    if timeline.is_track_locked("A2") {
        xml.push_str("    <property name=\"kdenlive:locked_track\">1</property>\n");
    }
    let mut audio_bed_cursor = 0u64;
    for (idx, track) in timeline.audio_tracks.iter().enumerate() {
        let start_f = ms_to_frames(track.start_ms, fps);
        if start_f > audio_bed_cursor {
            let blank = start_f - audio_bed_cursor;
            let _ = writeln!(xml, "    <blank length=\"{blank}\"/>");
            audio_bed_cursor = start_f;
        }
        let dur_f = ms_to_frames(track.duration_ms, fps).max(1);
        let out_f = dur_f.saturating_sub(1);
        let _ = writeln!(
            xml,
            "    <entry producer=\"producer_a{idx}\" in=\"0\" out=\"{out_f}\"/>"
        );
        audio_bed_cursor = audio_bed_cursor.saturating_add(dur_f);
    }
    xml.push_str("  </playlist>\n");

    let mut guides: Vec<serde_json::Value> = scenes
        .iter()
        .map(|sc| {
            serde_json::json!({
                "comment": sc.title,
                "pos": ms_to_frames(sc.start_ms, fps),
                "type": 0,
            })
        })
        .collect();
    let is_default_single_scene = timeline.scenes.len() == 1
        && timeline.scenes[0].scene_id == "main"
        && timeline.scenes[0].title == "Main Scene"
        && timeline.scenes[0].start_ms == 0
        && timeline.scenes[0].duration_ms == 0
        && timeline.scenes[0].notes.is_empty();
    if !is_default_single_scene {
        for ts in &timeline.scenes {
            let pos = ms_to_frames(ts.start_ms, fps);
            let dup = scenes
                .iter()
                .any(|sc| sc.title == ts.title && ms_to_frames(sc.start_ms, fps) == pos);
            if !dup {
                guides.push(serde_json::json!({
                    "comment": ts.title,
                    "pos": pos,
                    "type": 1,
                }));
            }
        }
    }
    for marker in &timeline.markers {
        guides.push(serde_json::json!({
            "comment": marker.label,
            "pos": ms_to_frames(marker.timeline_ms, fps),
            "type": 4,
        }));
    }
    let guides_json =
        serde_json::to_string(&guides).map_err(|e| EdlError::AssembleFailed(e.to_string()))?;

    let audio_bed_hide = if is_sounds_lane_audible(timeline) {
        "video"
    } else {
        "both"
    };
    let dialogue_hide = if is_a1_audible(timeline) {
        "video"
    } else {
        "both"
    };
    let video_main_hide = if timeline.is_track_visible("V1") {
        "audio"
    } else {
        "both"
    };
    let video_overlay_hide = if timeline.is_track_visible("V2") {
        "audio"
    } else {
        "both"
    };

    let _ = writeln!(
        xml,
        "  <tractor id=\"main_tractor\" in=\"0\" out=\"{total_frames}\">\n\
           <property name=\"kdenlive:docproperties.guides\">{}</property>\n\
           <track producer=\"black_track\"/>\n\
           <track producer=\"playlist_a2\" hide=\"{audio_bed_hide}\"/>\n\
           <track producer=\"playlist_a1\" hide=\"{dialogue_hide}\"/>\n\
           <track producer=\"playlist_v1\" hide=\"{video_main_hide}\"/>\n\
           <track producer=\"playlist_v2\" hide=\"{video_overlay_hide}\"/>\n\
         </tractor>\n\
         </mlt>",
        xml_escape(&guides_json)
    );

    publish_interchange(dest, xml.as_bytes())?;

    let mut manual_notes = Vec::new();
    if timeline
        .video_clips
        .iter()
        .any(|c| c.transform.motion_preset != MotionPreset::None)
    {
        manual_notes.push("Motion presets require manual keyframe review inside Kdenlive");
    }
    if timeline.video_clips.iter().any(|c| !c.keyframes.is_empty()) {
        manual_notes.push("Custom ClipKeyframe curves are not translated to MLT keyframes");
    }
    if timeline
        .audio_tracks
        .iter()
        .any(|a| a.duck_under_voice)
    {
        manual_notes.push("Sidechain ducking is rendered by FFmpeg; apply Kdenlive audio envelope if re-mixing");
    }
    if timeline
        .overlays
        .iter()
        .any(|o| matches!(o.kind, OverlayKind::TextTitle | OverlayKind::LowerThird))
    {
        manual_notes.push("Text title and lower-third overlays should be recreated as Kdenlive title clips");
    }

    let capabilities = serde_json::json!({
        "format": "kdenlive-mlt",
        "title": title,
        "project_file": dest.as_path().file_name().and_then(|n| n.to_str()).unwrap_or("project.kdenlive"),
        "fps": fps,
        "resolution": format!("{width}x{height}"),
        "tracks": ["V1", "V2", "A1", "A2"],
        "video_clip_count": timeline.video_clips.len(),
        "overlay_count": media_overlays.len(),
        "audio_bed_count": timeline.audio_tracks.len(),
        "guide_count": guides.len(),
        "supported": [
            "multi-track V1/V2/A1/A2 playlists",
            "in/out clip trims",
            "scene and timeline guides",
            "audio bed timing offsets"
        ],
        "approximated_or_manual": manual_notes,
        "kdenlive_flatpak_detected": detect_kdenlive_flatpak(),
    });
    // The MLT is complete even if its optional capability report cannot be published.
    let path = dest.as_path().to_path_buf();
    let save = || -> std::io::Result<()> {
        let parent = path.parent().ok_or_else(|| std::io::Error::other("missing parent"))?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut temp, &capabilities)?;
        temp.persist_noclobber(parent.join("kdenlive-capabilities.json"))?;
        Ok(())
    };
    let warning = save().err().map(|e| {
        format!("Could not save kdenlive-capabilities.json. Any existing report may be stale. {e}")
    });
    Ok(KdenliveExport { path, warning })
}

/// Writes `<project_dir>/ATTRIBUTIONS.md` listing third-party stock, music, and SFX credits.
pub fn write_attributions_md(
    project_dir: &Path,
    items: &[(String, String, String)],
) -> Result<PathBuf, EdlError> {
    std::fs::create_dir_all(project_dir)?;
    let mut md = format!(
        "# Asset Attributions\n\n- **Generated at**: `{}`\n- **Total credited items**: {}\n\n",
        jiff::Timestamp::now(),
        items.len()
    );
    if items.is_empty() {
        md.push_str("_No external stock or sound attributions recorded._\n");
    } else {
        for (title, attribution, url) in items {
            let _ = writeln!(md, "- **{title}**: {attribution} ({url})");
        }
    }
    let out_path = project_dir.join("ATTRIBUTIONS.md");
    std::fs::write(&out_path, md)?;
    Ok(out_path)
}

/// Crops a 16:9 source clip to a centered 9:16 vertical short (`1080x1920`), optionally burns
/// in `.ass` captions, verifies full decode, and promotes atomically to `dest`.
pub fn export_vertical_short_9x16(
    src: &Path,
    start_sec: f64,
    end_sec: f64,
    ass_captions: Option<&Path>,
    dest: &ConfinedPath,
) -> Result<(ArtifactHash, String), EdlError> {
    check_render_destination(dest)?;
    paths::validate_direct_media_path(src)?;
    if let Some(ass) = ass_captions {
        validate_ffmpeg_filter_path(ass)?;
        paths::validate_direct_media_path(ass)?;
    }
    if !start_sec.is_finite() || !end_sec.is_finite() || start_sec < 0.0 {
        return Err(EdlError::AssembleFailed(
            "start_sec and end_sec must be finite and non-negative".to_owned(),
        ));
    }
    let dur = end_sec - start_sec;
    if !dur.is_finite() || dur <= 0.05 {
        return Err(EdlError::AssembleFailed(
            "end_sec must be greater than start_sec".to_owned(),
        ));
    }
    let parent = dest.as_path().parent().ok_or_else(|| {
        EdlError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    let mut staged_guard =
        StagedFileGuard::new(parent.join(format!(".vh-stage-short-{}.mp4", ulid::Ulid::new())));

    let mut vf = String::from(VERTICAL_CROP);
    if let Some(ass) = ass_captions {
        // Input seeking rebases PTS. ASS cues are timed against the original recording.
        let _ = write!(
            vf,
            ",setpts=PTS+{start_sec:.3}/TB,ass='{}',setpts=PTS-{start_sec:.3}/TB",
            escape_ffmpeg_filter_path(ass)
        );
    }
    vf.push_str(",format=yuv420p");

    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-y",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-ss",
        &format!("{start_sec:.3}"),
        "-i",
    ])
    .arg(src)
    .args([
        "-t",
        &format!("{dur:.3}"),
        "-vf",
        &vf,
        "-c:v",
        "libx264",
        "-crf",
        "14",
        "-preset",
        "veryfast",
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
        "-c:a",
        "aac",
        "-b:a",
        "320k",
        "-ar",
        "48000",
        "-ac",
        "2",
    ])
    .arg(staged_guard.path());

    let (status, _stdout, stderr_text) = run_command_bounded(
        &mut cmd,
        Duration::from_secs(MAX_FFMPEG_RENDER_SECS),
        4096,
    )?;
    if !status.success() {
        return Err(EdlError::AssembleFailed(format_ffmpeg_error_tail(
            &stderr_text,
            MAX_ERROR_TAIL_CHARS,
        )));
    }

    let decoded = verify_full_decode(staged_guard.path())?;
    let probe = decoded.ffprobe_json().to_owned();
    let sha = promote_atomic(decoded, dest)?;
    staged_guard.disarm();
    Ok((sha, probe))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::{MAX_STDERR_BYTES, drain_stderr_bounded};
    use std::time::Instant;
    use vh_timeline::KeyframeEasing;

    /// Tiny recursive-descent evaluator for the `FFmpeg` expressions emitted by
    /// `build_keyframe_piecewise_expr` and `append_transform_and_motion_filter`:
    /// supports numbers, `t`, `on`, `+`, `-`, `*`, `/`, parentheses, `if(c,a,b)`,
    /// `lt(a,b)`, `between(x,lo,hi)`, `min(a,b)`, `max(a,b)` (with optional `\,` escapes).
    struct FfmpegExprEval<'a> {
        bytes: &'a [u8],
        pos: usize,
        t: f64,
        on: f64,
    }

    impl<'a> FfmpegExprEval<'a> {
        fn eval(expr: &'a str, t: f64, on: f64) -> f64 {
            let cleaned = expr.replace("\\,", ",");
            let mut p = FfmpegExprEval {
                bytes: cleaned.as_bytes(),
                pos: 0,
                t,
                on,
            };
            let v = p.parse_add_sub();
            p.skip_ws();
            assert_eq!(p.pos, p.bytes.len(), "trailing expr tokens in `{cleaned}`");
            v
        }

        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }

        fn peek(&mut self) -> Option<u8> {
            self.skip_ws();
            self.bytes.get(self.pos).copied()
        }

        fn parse_add_sub(&mut self) -> f64 {
            let mut lhs = self.parse_mul_div();
            loop {
                match self.peek() {
                    Some(b'+') => {
                        self.pos += 1;
                        lhs += self.parse_mul_div();
                    }
                    Some(b'-') => {
                        self.pos += 1;
                        lhs -= self.parse_mul_div();
                    }
                    _ => break,
                }
            }
            lhs
        }

        fn parse_mul_div(&mut self) -> f64 {
            let mut lhs = self.parse_unary();
            loop {
                match self.peek() {
                    Some(b'*') => {
                        self.pos += 1;
                        lhs *= self.parse_unary();
                    }
                    Some(b'/') => {
                        self.pos += 1;
                        lhs /= self.parse_unary();
                    }
                    _ => break,
                }
            }
            lhs
        }

        fn parse_unary(&mut self) -> f64 {
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    self.parse_unary()
                }
                Some(b'-') => {
                    self.pos += 1;
                    -self.parse_unary()
                }
                _ => self.parse_primary(),
            }
        }

        fn parse_args(&mut self) -> Vec<f64> {
            assert_eq!(self.peek(), Some(b'('));
            self.pos += 1;
            let mut args = Vec::new();
            if self.peek() == Some(b')') {
                self.pos += 1;
                return args;
            }
            loop {
                args.push(self.parse_add_sub());
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b')') => {
                        self.pos += 1;
                        break;
                    }
                    other => panic!("unexpected token in call args: {other:?}"),
                }
            }
            args
        }

        fn parse_primary(&mut self) -> f64 {
            match self.peek() {
                Some(b'(') => {
                    self.pos += 1;
                    let v = self.parse_add_sub();
                    assert_eq!(self.peek(), Some(b')'));
                    self.pos += 1;
                    v
                }
                Some(c) if c.is_ascii_digit() || c == b'.' => {
                    let start = self.pos;
                    while self.pos < self.bytes.len()
                        && (self.bytes[self.pos].is_ascii_digit() || self.bytes[self.pos] == b'.')
                    {
                        self.pos += 1;
                    }
                    std::str::from_utf8(&self.bytes[start..self.pos])
                        .unwrap()
                        .parse::<f64>()
                        .unwrap()
                }
                Some(c) if c.is_ascii_alphabetic() || c == b'_' => {
                    let start = self.pos;
                    while self.pos < self.bytes.len()
                        && (self.bytes[self.pos].is_ascii_alphanumeric()
                            || self.bytes[self.pos] == b'_')
                    {
                        self.pos += 1;
                    }
                    let ident = std::str::from_utf8(&self.bytes[start..self.pos]).unwrap();
                    if self.peek() == Some(b'(') {
                        let args = self.parse_args();
                        match ident {
                            "if" => {
                                assert_eq!(args.len(), 3);
                                if args[0] == 0.0 { args[2] } else { args[1] }
                            }
                            "lt" => {
                                assert_eq!(args.len(), 2);
                                if args[0] < args[1] { 1.0 } else { 0.0 }
                            }
                            "between" => {
                                assert_eq!(args.len(), 3);
                                if args[0] >= args[1] && args[0] <= args[2] {
                                    1.0
                                } else {
                                    0.0
                                }
                            }
                            "min" => {
                                assert_eq!(args.len(), 2);
                                args[0].min(args[1])
                            }
                            "max" => {
                                assert_eq!(args.len(), 2);
                                args[0].max(args[1])
                            }
                            other => panic!("unsupported ffmpeg fn `{other}`"),
                        }
                    } else {
                        match ident {
                            "t" => self.t,
                            "on" => self.on,
                            other => panic!("unsupported ffmpeg var `{other}`"),
                        }
                    }
                }
                other => panic!("unexpected expr token {other:?} at pos {}", self.pos),
            }
        }
    }

    #[test]
    fn preview_effective_transform_matches_export_expressions_across_easings_and_edges() {
        let mut clip =
            vh_timeline::VideoTrackClip::new(PathBuf::from("beat.mp4"), "Beat".into(), 6_000);
        clip.transform.scale = 1.05;
        clip.transform.x_offset = -0.2;
        clip.transform.y_offset = 0.15;
        clip.transform.opacity = 0.9;
        clip.keyframes = vec![
            // Unsorted + duplicate timestamp at 0ms (last must win: 1.00) + all 6 easings.
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "scale".into(),
                value: 2.5,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "scale".into(),
                value: 1.0,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 1_000,
                property: "scale".into(),
                value: 1.30,
                easing: KeyframeEasing::EaseIn,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 2_000,
                property: "scale".into(),
                value: 1.75,
                easing: KeyframeEasing::EaseOut,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 3_000,
                property: "scale".into(),
                value: 1.15,
                easing: KeyframeEasing::EaseInOut,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 4_000,
                property: "scale".into(),
                value: 2.10,
                easing: KeyframeEasing::Spring,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 5_000,
                property: "scale".into(),
                value: 1.40,
                easing: KeyframeEasing::Hold,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 5_500,
                property: "scale".into(),
                value: 1.90,
                easing: KeyframeEasing::Linear,
            },
            // x_offset and y_offset + opacity
            vh_timeline::ClipKeyframe {
                time_ms: 500,
                property: "x_offset".into(),
                value: -0.8,
                easing: KeyframeEasing::EaseInOut,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 4_500,
                property: "x_offset".into(),
                value: 0.75,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 1_000,
                property: "y_offset".into(),
                value: 0.6,
                easing: KeyframeEasing::Hold,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 3_000,
                property: "y_offset".into(),
                value: -0.5,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "opacity".into(),
                value: 1.0,
                easing: KeyframeEasing::EaseOut,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 3_000,
                property: "opacity".into(),
                value: 0.35,
                easing: KeyframeEasing::Linear,
            },
        ];

        let scale_expr = build_keyframe_piecewise_expr(
            &clip.keyframes,
            "scale",
            clip.transform.scale,
            1.0,
            4.0,
            KEYFRAME_EXPORT_SUBSTEPS,
        )
        .expect("scale expr");
        let x_expr = build_keyframe_piecewise_expr(
            &clip.keyframes,
            "x_offset",
            clip.transform.x_offset,
            -1.0,
            1.0,
            KEYFRAME_EXPORT_SUBSTEPS,
        )
        .expect("x expr");
        let y_expr = build_keyframe_piecewise_expr(
            &clip.keyframes,
            "y_offset",
            clip.transform.y_offset,
            -1.0,
            1.0,
            KEYFRAME_EXPORT_SUBSTEPS,
        )
        .expect("y expr");
        let op_expr = build_keyframe_piecewise_expr(
            &clip.keyframes,
            "opacity",
            clip.transform.opacity,
            0.0,
            1.0,
            KEYFRAME_EXPORT_SUBSTEPS,
        )
        .expect("opacity expr");

        // Sample dense timestamps including every segment edge and +/-1ms around Hold/edges.
        let mut samples_ms: Vec<u64> = (0..=6_000).step_by(50).collect();
        samples_ms.extend([
            0, 1, 499, 500, 501, 999, 1_000, 1_001, 1_999, 2_000, 2_001, 2_999, 3_000, 3_001,
            3_999, 4_000, 4_001, 4_999, 5_000, 5_001, 5_499, 5_500, 5_501, 6_000,
        ]);
        for ms in samples_ms {
            let t = (ms as f64) / 1000.0;
            let eff = vh_timeline::evaluate_clip_transform_at(&clip, ms, 30);
            let exp_s = FfmpegExprEval::eval(&scale_expr, t, 0.0);
            let exp_x = FfmpegExprEval::eval(&x_expr, t, 0.0);
            let exp_y = FfmpegExprEval::eval(&y_expr, t, 0.0);
            let exp_o = FfmpegExprEval::eval(&op_expr, t, 0.0);
            assert!(
                (f64::from(eff.scale) - exp_s).abs() < 1e-3,
                "scale mismatch at {ms}ms: preview={} export={exp_s}",
                eff.scale
            );
            assert!(
                (f64::from(eff.x_offset) - exp_x).abs() < 1e-3,
                "x_offset mismatch at {ms}ms: preview={} export={exp_x}",
                eff.x_offset
            );
            assert!(
                (f64::from(eff.y_offset) - exp_y).abs() < 1e-3,
                "y_offset mismatch at {ms}ms: preview={} export={exp_y}",
                eff.y_offset
            );
            assert!(
                (f64::from(eff.opacity) - exp_o).abs() < 1e-3,
                "opacity mismatch at {ms}ms: preview={} export={exp_o}",
                eff.opacity
            );
        }

        // 106 beat-synced scale keyframes (1.00x to 1.18x) matching real agent usage.
        let mut beat_clip =
            vh_timeline::VideoTrackClip::new(PathBuf::from("beats.mp4"), "Beats".into(), 30_000);
        beat_clip.keyframes = (0..106)
            .map(|i| vh_timeline::ClipKeyframe {
                time_ms: (i as u64) * 280,
                property: "scale".into(),
                value: if i % 2 == 0 { 1.00 } else { 1.18 },
                easing: KeyframeEasing::EaseOut,
            })
            .collect();
        let beat_expr = build_keyframe_piecewise_expr(
            &beat_clip.keyframes,
            "scale",
            1.0,
            1.0,
            4.0,
            KEYFRAME_EXPORT_SUBSTEPS,
        )
        .expect("106-keyframe scale expr");
        for ms in (0..=29_680).step_by(140) {
            let t = (ms as f64) / 1000.0;
            let eff = vh_timeline::evaluate_clip_transform_at(&beat_clip, ms, 30);
            let exp_s = FfmpegExprEval::eval(&beat_expr, t, 0.0);
            assert!(
                (f64::from(eff.scale) - exp_s).abs() < 1e-3,
                "106-kf scale mismatch at {ms}ms: preview={} export={exp_s}",
                eff.scale
            );
        }

        // Motion presets & Ken Burns parity against append_transform_and_motion_filter.
        let presets = [
            (MotionPreset::SlowPushIn, None),
            (MotionPreset::SlowPullOut, None),
            (MotionPreset::ProofPunchIn, None),
            (MotionPreset::StakesPush, None),
            (MotionPreset::DetailGlideLeft, None),
            (MotionPreset::DetailGlideRight, None),
            (MotionPreset::ComprehensionHold, None),
            (MotionPreset::None, Some(1.35)),
        ];
        for (preset, kb_end) in presets {
            let mut mclip =
                vh_timeline::VideoTrackClip::new(PathBuf::from("m.mp4"), "M".into(), 2_000);
            mclip.transform.scale = 1.05;
            mclip.transform.motion_preset = preset;
            mclip.transform.ken_burns_end_scale = kb_end;
            let mut vf = String::new();
            append_transform_and_motion_filter(&mut vf, &mclip.transform, 1920, 1080, 30, 2.0);
            let z_start = vf.find("zoompan=z='").expect("zoompan z") + "zoompan=z='".len();
            let z_end = z_start + vf[z_start..].find('\'').unwrap();
            let z_expr = &vf[z_start..z_end];
            for frame in [0u64, 15, 30, 45, 60] {
                let ms = (frame * 1000) / 30;
                let eff = vh_timeline::evaluate_clip_transform_at(&mclip, ms, 30);
                let exp_z = FfmpegExprEval::eval(z_expr, 0.0, frame as f64);
                assert!(
                    (f64::from(eff.scale) - exp_z).abs() < 5e-3,
                    "motion {preset:?}/{kb_end:?} frame {frame}: preview={} export={exp_z}",
                    eff.scale
                );
            }
        }
    }

    #[test]
    fn gap_interchange_collision_after_preflight() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = ConfinedPath::new(tmp.path(), Path::new("timeline.otio")).unwrap();
        check_render_destination(&dest).unwrap();
        std::fs::write(dest.as_path(), "winner").unwrap();
        let edl = EditDecisionList {
            schema_version: 1,
            clips: vec![],
            music_bed: None,
            music_duck_db: -22.,
            overlays: vec![],
            crossfade_sec: 0.,
            transition: EdlTransitionKind::Cut,
        };
        let result = export_otio_json("demo", &edl, &[], &dest);
        assert!(
            matches!(result, Err(EdlError::Media(MediaError::TargetExists(_)))),
            "{result:?}"
        );
        assert_eq!(std::fs::read(dest.as_path()).unwrap(), b"winner");
    }

    #[test]
    fn w4_existing_destination_precedes_timeline_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = ConfinedPath::new(tmp.path(), Path::new("out.mp4")).unwrap();
        std::fs::write(dest.as_path(), "original").unwrap();
        let err = compile_timeline_and_render_in_project(
            &ProjectTimeline::default(),
            tmp.path(),
            &dest,
            &ExportOptions::default(),
            |_| panic!("unexpected progress"),
        )
        .unwrap_err();
        assert!(
            matches!(err, EdlError::Media(MediaError::TargetExists(_))),
            "{err}"
        );
    }

    #[test]
    fn delivery_rejects_different_bytes_under_one_name() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("final.mp4");
        std::fs::write(&src, b"original").unwrap();
        let first = vh_media::sha256_file(&src).unwrap();
        let deliver = |sha| {
            export_ready_ones_and_handoff(tmp.path(), "Test", &[(src.clone(), sha)], "", |_| Some(-16.0))
        };
        let summary = deliver(first).unwrap();
        let original = std::fs::read_to_string(&summary.handoff_md).unwrap();
        assert!(original.contains(&first.short_hex()) && original.contains("-16.0 LUFS"));
        deliver(first).unwrap();
        let previous = std::fs::read_to_string(&summary.handoff_md).unwrap();
        std::fs::write(&src, b"replacement").unwrap();
        let err = deliver(vh_media::sha256_file(&src).unwrap()).unwrap_err();
        assert!(err.to_string().contains("final.mp4"));
        assert!(matches!(deliver(first), Err(EdlError::StaleArtifact(_))));
        assert_eq!(
            std::fs::read(summary.ready_dir.join("final.mp4")).unwrap(),
            b"original"
        );
        assert_eq!(
            std::fs::read_to_string(summary.handoff_md).unwrap(),
            previous
        );
    }

    #[test]
    fn delivery_rejects_stale_artifact_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("final.mp4");
        std::fs::write(&src, b"original").unwrap();
        let stale = vh_media::sha256_file(&src).unwrap();
        std::fs::write(&src, b"changed").unwrap();
        assert!(
            export_ready_ones_and_handoff(tmp.path(), "Test", &[(src, stale)], "", |_| None).is_err()
        );
        assert!(!tmp.path().join("HANDOFF.md").exists());
        assert!(!tmp.path().join("ready ones/final.mp4").exists());
    }

    #[test]
    fn multi_clip_edl_assembles_promotes_and_exports_ready_ones() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let c1 = tmp.path().join("p1.mp4");
        let c2 = tmp.path().join("p2.mp4");
        for (p, freq) in [(&c1, "330"), (&c2, "440")] {
            let st = Command::new("ffmpeg")
                .args([
                    "-nostdin", "-y", "-v", "error", "-f", "lavfi", "-i",
                    "testsrc2=duration=2:size=640x360:rate=30",
                    "-f", "lavfi", "-i",
                    &format!("sine=frequency={freq}:duration=2"),
                    "-c:v", "libx264", "-preset", "veryfast", "-c:a", "aac",
                ])
                .arg(p)
                .status()
                .expect("ffmpeg");
            assert!(st.success());
        }

        let edl = EditDecisionList {
            schema_version: 1,
            clips: vec![
                TimelineClip {
                    clip_id: "c1".into(),
                    source_path: c1,
                    video_in_sec: 0.0,
                    video_out_sec: 1.0,
                    audio_in_sec: 0.0,
                    audio_out_sec: 1.0,
                    label: "Part 1".into(),
                },
                TimelineClip {
                    clip_id: "c2".into(),
                    source_path: c2,
                    video_in_sec: 0.5,
                    video_out_sec: 1.5,
                    audio_in_sec: 0.5,
                    audio_out_sec: 1.5,
                    label: "Part 2".into(),
                },
            ],
            music_bed: None,
            music_duck_db: -22.0,
            overlays: Vec::new(),
            crossfade_sec: 0.0,
            transition: EdlTransitionKind::Cut,
        };

        let dest = ConfinedPath::new(tmp.path(), Path::new("assembled.mp4")).expect("dest");
        let (sha, _probe) = render_edl_and_promote(&edl, &dest).expect("assemble");
        assert!(dest.as_path().is_file());

        let deliv = export_ready_ones_and_handoff(
            tmp.path(),
            "EDL Test",
            &[(dest.as_path().to_path_buf(), sha)],
            "All parts verified.",
            |_| Some(-14.0),
        )
        .expect("deliver");
        assert!(deliv.ready_dir.join("assembled.mp4").is_file());
        assert!(deliv.handoff_md.is_file());
        let unmeasured = export_ready_ones_and_handoff(
            tmp.path(), "EDL Test", &[(dest.as_path().to_path_buf(), sha)], "", |_| None,
        ).unwrap();
        let text = std::fs::read_to_string(unmeasured.handoff_md).unwrap();
        assert!(text.contains("not measured") && !text.contains("-14.0 LUFS"));
    }

    #[test]
    fn exports_fcpxml_otio_and_vertical_9x16_short() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("wide.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin", "-y", "-v", "error", "-f", "lavfi", "-i",
                "testsrc2=duration=2:size=1280x720:rate=30",
                "-f", "lavfi", "-i",
                "sine=frequency=440:duration=2",
                "-c:v", "libx264", "-preset", "veryfast", "-c:a", "aac",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(st.success());

        let slug = vh_core::ProjectSlug::parse("short-demo").expect("slug");
        let edl = EditDecisionList {
            schema_version: 1,
            clips: vec![TimelineClip {
                clip_id: "c1".into(),
                source_path: src.clone(),
                video_in_sec: 0.0,
                video_out_sec: 1.5,
                audio_in_sec: 0.0,
                audio_out_sec: 1.5,
                label: "Intro".into(),
            }],
            music_bed: None,
            music_duck_db: -22.0,
            overlays: Vec::new(),
            crossfade_sec: 0.0,
            transition: EdlTransitionKind::Cut,
        };
        let scenes = vec![vh_core::SceneCard {
            scene_id: "s1".into(),
            project_slug: slug.clone(),
            title: "Hook".into(),
            summary: "Open with result".into(),
            acceptance_criteria: vec!["Clear framing".into()],
            start_ms: 0,
            duration_ms: 1500,
            status: vh_core::SceneStatus::Approved,
        }];
        let annotations = vec![vh_core::FrameAnnotation {
            annotation_id: "a1".into(),
            project_slug: slug,
            artifact_sha256: None,
            frame_ms: 500,
            x_norm: 0.5,
            y_norm: 0.5,
            note: "Tighten cut".into(),
            status: vh_core::AnnotationStatus::Open,
            created_at: "2026-12-14T12:00:00Z".into(),
        }];

        let fcp_dest = ConfinedPath::new(tmp.path(), Path::new("timeline.fcpxml")).expect("fcp");
        export_fcpxml_1_10("Short Demo", &edl, &scenes, &annotations, &fcp_dest).expect("fcpxml");
        let fcp_text = std::fs::read_to_string(fcp_dest.as_path()).expect("read fcp");
        assert!(fcp_text.contains("<fcpxml version=\"1.10\">"));
        assert!(fcp_text.contains("<chapter-marker"));
        assert!(fcp_text.contains("Tighten cut"));

        let otio_dest = ConfinedPath::new(tmp.path(), Path::new("timeline.otio")).expect("otio");
        export_otio_json("Short Demo", &edl, &scenes, &otio_dest).expect("otio json");
        let otio_val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(otio_dest.as_path()).expect("read otio"))
                .expect("parse otio");
        assert_eq!(otio_val["OTIO_SCHEMA"], "Timeline.1");

        let short_dest = ConfinedPath::new(tmp.path(), Path::new("short-9x16.mp4")).expect("short");
        let (_sha, probe_raw) =
            export_vertical_short_9x16(&src, 0.2, 1.2, None, &short_dest).expect("short 9x16");
        let probe: serde_json::Value = serde_json::from_str(&probe_raw).expect("probe json");
        let v_stream = probe["streams"]
            .as_array()
            .expect("streams")
            .iter()
            .find(|s| s["codec_type"] == "video")
            .expect("video stream");
        assert_eq!(v_stream["width"], 1080);
        assert_eq!(v_stream["height"], 1920);
    }

    #[test]
    fn edl_xfade_and_acrossfade_transitions_decode_cleanly() {
        assert_eq!(EdlTransitionKind::Cut.ffmpeg_xfade_name(), None);
        assert_eq!(EdlTransitionKind::Fade.ffmpeg_xfade_name(), Some("fade"));
        assert_eq!(
            EdlTransitionKind::WipeLeft.ffmpeg_xfade_name(),
            Some("wipeleft")
        );

        let tmp = tempfile::tempdir().expect("tempdir");
        let c1 = tmp.path().join("xf1.mp4");
        let c2 = tmp.path().join("xf2.mp4");
        for (p, freq) in [(&c1, "330"), (&c2, "520")] {
            let st = Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-y",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=2:size=640x360:rate=30",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=frequency={freq}:duration=2"),
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-c:a",
                    "aac",
                ])
                .arg(p)
                .status()
                .expect("ffmpeg");
            assert!(st.success());
        }

        let edl = EditDecisionList {
            schema_version: 1,
            clips: vec![
                TimelineClip {
                    clip_id: "x1".into(),
                    source_path: c1,
                    video_in_sec: 0.0,
                    video_out_sec: 1.5,
                    audio_in_sec: 0.0,
                    audio_out_sec: 1.5,
                    label: "Scene A".into(),
                },
                TimelineClip {
                    clip_id: "x2".into(),
                    source_path: c2,
                    video_in_sec: 0.0,
                    video_out_sec: 1.5,
                    audio_in_sec: 0.0,
                    audio_out_sec: 1.5,
                    label: "Scene B".into(),
                },
            ],
            music_bed: None,
            music_duck_db: -22.0,
            overlays: Vec::new(),
            crossfade_sec: 0.4,
            transition: EdlTransitionKind::Fade,
        };

        let dest = ConfinedPath::new(tmp.path(), Path::new("xfaded.mp4")).expect("dest");
        let (_sha, probe_raw) = render_edl_and_promote(&edl, &dest).expect("xfade render");
        assert!(dest.as_path().is_file());

        let probe: serde_json::Value = serde_json::from_str(&probe_raw).expect("probe json");
        let duration: f64 = probe["format"]["duration"]
            .as_str()
            .expect("duration str")
            .parse()
            .expect("duration f64");
        assert!(
            duration < 2.9 && duration > 2.2,
            "expected crossfaded duration around 2.6s (< 3.0s), got {duration:.3}s"
        );
    }

    #[test]
    fn compiles_multitrack_timeline_with_color_xfade_and_progress() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let c1 = tmp.path().join("tl1.mp4");
        let c2 = tmp.path().join("tl2.mp4");
        for (p, freq) in [(&c1, "330"), (&c2, "520")] {
            let st = Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-y",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=2:size=640x360:rate=30",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=frequency={freq}:duration=2"),
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-c:a",
                    "aac",
                ])
                .arg(p)
                .status()
                .expect("ffmpeg");
            assert!(st.success());
        }

        let mut clip1 = vh_timeline::VideoTrackClip::new(c1, "Shot 1".into(), 1_500);
        clip1.color = vh_timeline::ClipColorGrade {
            exposure: 0.08,
            contrast: 1.1,
            saturation: 1.15,
            temperature: 0.0,
            lut_path: None,
        };
        let mut clip2 = vh_timeline::VideoTrackClip::new(c2, "Shot 2".into(), 1_500);
        clip2.transition_in = TransitionKind::Fade;
        clip2.transition_ms = 400;

        let timeline = ProjectTimeline {
            title: "Multi-Track Test".into(),
            video_clips: vec![clip1, clip2],
            overlays: vec![vh_timeline::OverlayClip {
                overlay_id: "title-1".into(),
                kind: OverlayKind::TextTitle,
                source_or_text: "Clipnic".into(),
                start_ms: 200,
                duration_ms: 1_200,
                x_norm: 0.1,
                y_norm: 0.12,
                scale: 1.0,
                opacity: 0.95,
            }],
            ..ProjectTimeline::default()
        };

        let dest = ConfinedPath::new(tmp.path(), Path::new("timeline-out.mp4")).expect("dest");
        let mut progress_samples = Vec::new();
        let (_sha, probe_raw) = compile_timeline_and_render(
            &timeline,
            &dest,
            &ExportOptions {
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: false,
                burn_captions_ass: None,
            },
            |p| progress_samples.push(p),
        )
        .expect("compile timeline");

        assert!(dest.as_path().is_file());
        assert!(progress_samples.last().copied().unwrap_or(0.0) >= 0.99);
        let probe: serde_json::Value = serde_json::from_str(&probe_raw).expect("probe json");
        let dur: f64 = probe["format"]["duration"]
            .as_str()
            .expect("dur str")
            .parse()
            .expect("dur f64");
        assert!(dur < 2.95 && dur > 2.2, "unexpected duration {dur:.3}s");
    }

    #[test]
    fn exports_kdenlive_mlt_and_renders_transform_motion_temperature_and_ducking() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let clip_path = tmp.path().join("talk.mp4");
        let bed_path = tmp.path().join("bed.wav");

        let st_vid = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=2:size=640x360:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
            ])
            .arg(&clip_path)
            .status()
            .expect("ffmpeg video");
        assert!(st_vid.success());

        let st_bed = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=220:duration=2",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&bed_path)
            .status()
            .expect("ffmpeg bed");
        assert!(st_bed.success());

        let mut clip = vh_timeline::VideoTrackClip::new(clip_path, "Hero Shot".into(), 1_500);
        clip.color.temperature = 0.2;
        clip.transform.scale = 1.15;
        clip.transform.motion_preset = MotionPreset::SlowPushIn;

        let timeline = ProjectTimeline {
            title: "Kdenlive And Motion Test".into(),
            video_clips: vec![clip],
            audio_tracks: vec![vh_timeline::AudioTrackClip {
                track_id: "bed-1".into(),
                asset_path: bed_path,
                label: "Underscore".into(),
                start_ms: 0,
                duration_ms: 1_500,
                gain_db: -12.0,
                duck_under_voice: true,
                muted: false,
            }],
            markers: vec![vh_timeline::TimelineMarker {
                marker_id: "m1".into(),
                timeline_ms: 750,
                label: "Midpoint".into(),
            }],
            ..ProjectTimeline::default()
        };

        let slug = vh_core::ProjectSlug::parse("kdenlive-demo").expect("slug");
        let scenes = vec![vh_core::SceneCard {
            scene_id: "s1".into(),
            project_slug: slug,
            title: "Opening Hook".into(),
            summary: "Introduce proof".into(),
            acceptance_criteria: vec!["Clear motion".into()],
            start_ms: 0,
            duration_ms: 1_500,
            status: vh_core::SceneStatus::Approved,
        }];

        assert_eq!(
            ExportPresetKind::parse("kdenlive"),
            Some(ExportPresetKind::KdenliveMlt)
        );
        assert_eq!(ExportPresetKind::KdenliveMlt.extension(), "kdenlive");

        let kdenlive_dest = ConfinedPath::new(tmp.path(), Path::new("edit.kdenlive")).expect("mlt dest");
        export_kdenlive_mlt("Kdenlive Demo", &timeline, &scenes, &kdenlive_dest).expect("kdenlive mlt");
        let xml = std::fs::read_to_string(kdenlive_dest.as_path()).expect("read mlt");
        assert!(xml.contains("<mlt "));
        assert!(xml.contains("playlist_v1"));
        assert!(xml.contains("playlist_v2"));
        assert!(xml.contains("playlist_a1"));
        assert!(xml.contains("playlist_a2"));
        assert!(xml.contains("Opening Hook"));

        let cap_path = tmp.path().join("kdenlive-capabilities.json");
        assert!(cap_path.is_file());
        let cap_val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&cap_path).expect("read cap"))
                .expect("parse cap");
        assert_eq!(cap_val["format"], "kdenlive-mlt");
        assert_eq!(cap_val["guide_count"], 2);

        let attr_path = write_attributions_md(
            tmp.path(),
            &[(
                "UI Select".into(),
                "Mixkit Free Sound Effects".into(),
                "https://mixkit.co/license/".into(),
            )],
        )
        .expect("attributions");
        assert!(attr_path.is_file());

        let render_dest = ConfinedPath::new(tmp.path(), Path::new("motion-ducked.mp4")).expect("mp4");
        let (_sha, probe_raw) = compile_timeline_and_render(
            &timeline,
            &render_dest,
            &ExportOptions {
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: false,
                burn_captions_ass: None,
            },
            |_| {},
        )
        .expect("render with motion, temperature, and sidechain ducking");
        assert!(render_dest.as_path().is_file());
        let probe: serde_json::Value = serde_json::from_str(&probe_raw).expect("probe json");
        let dur: f64 = probe["format"]["duration"]
            .as_str()
            .expect("dur")
            .parse()
            .expect("dur f64");
        assert!(
            (1.1..=2.0).contains(&dur),
            "unexpected duration {dur:.3}s"
        );
    }

    #[test]
    fn child_kill_guard_drop_kills_and_reaps_sleep_immediately() {
        let child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let guard = ChildKillGuard::new(child);

        #[cfg(target_os = "linux")]
        assert!(
            Path::new(&format!("/proc/{pid}")).exists(),
            "expected spawned sleep pid {pid} to exist before drop"
        );

        let started = Instant::now();
        drop(guard);
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(2),
            "dropping ChildKillGuard should kill and reap immediately, took {elapsed:?}"
        );
        #[cfg(target_os = "linux")]
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "expected pid {pid} to be killed and reaped (no orphan or zombie)"
        );
    }

    #[test]
    fn child_kill_guard_and_progress_runner_enforce_bounded_timeout_on_stalled_child() {
        // 1. Direct ChildKillGuard::wait_with_timeout on a stalled sleep child.
        let direct_child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep for direct timeout");
        let direct_pid = direct_child.id();
        let mut direct_guard = ChildKillGuard::new(direct_child);

        let started = Instant::now();
        let err = direct_guard
            .wait_with_timeout(Duration::from_millis(150))
            .expect_err("expected wait_with_timeout to time out");
        let elapsed = started.elapsed();

        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            elapsed < Duration::from_secs(2),
            "direct timeout took too long: {elapsed:?}"
        );
        #[cfg(target_os = "linux")]
        assert!(
            !Path::new(&format!("/proc/{direct_pid}")).exists(),
            "expected direct timed-out pid {direct_pid} to be killed and reaped"
        );

        // 2. Full run_progress_child with piped stdout/stderr producing zero output.
        let stalled_child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn sleep for progress timeout");
        let stalled_pid = stalled_child.id();
        let stalled_guard = ChildKillGuard::new(stalled_child);

        let progress_started = Instant::now();
        let progress_err = run_progress_child(
            stalled_guard,
            Duration::from_millis(150),
            |_| {},
        )
        .expect_err("expected run_progress_child to time out on silent stalled child");
        let progress_elapsed = progress_started.elapsed();

        assert!(
            matches!(progress_err, EdlError::RenderTimeout { timeout_ms: 150, .. }),
            "expected RenderTimeout(150ms), got {progress_err:?}"
        );
        assert!(
            progress_elapsed < Duration::from_secs(2),
            "progress timeout took too long: {progress_elapsed:?}"
        );
        #[cfg(target_os = "linux")]
        assert!(
            !Path::new(&format!("/proc/{stalled_pid}")).exists(),
            "expected progress timed-out pid {stalled_pid} to be killed and reaped"
        );
    }

    #[test]
    fn drain_stderr_bounded_handles_non_utf8_and_caps_memory_while_draining_to_eof() {
        let mut payload = Vec::with_capacity(MAX_STDERR_BYTES + 16_384);
        payload.extend_from_slice(b"ffmpeg header ");
        payload.extend_from_slice(&[0xff, 0xfe]);
        payload.extend_from_slice(b" after invalid bytes\n");
        while payload.len() < MAX_STDERR_BYTES + 16_384 {
            payload.extend_from_slice(b"frame=123 fps=60\n");
        }
        let total_len = payload.len();
        let mut cursor = std::io::Cursor::new(payload);

        let drained = drain_stderr_bounded(&mut cursor, MAX_STDERR_BYTES);

        assert_eq!(
            usize::try_from(cursor.position()).expect("cursor position fits usize"),
            total_len,
            "stderr reader must drain all bytes to EOF so child never pipe-blocks"
        );
        assert!(
            drained.starts_with("ffmpeg header \u{fffd}\u{fffd} after invalid bytes\n"),
            "non-UTF-8 bytes must be decoded lossily instead of discarding stderr"
        );
        assert!(
            drained.len() <= MAX_STDERR_BYTES + 4,
            "retained stderr must be strictly bounded around MAX_STDERR_BYTES (got {} bytes)",
            drained.len()
        );
    }

    #[test]
    fn keyframe_piecewise_expr_supports_linear_hold_eased_spring_and_clamping() {
        assert_eq!(
            build_keyframe_piecewise_expr(&[], "scale", 1.0, 1.0, 4.0, 4),
            None
        );

        let single = vec![vh_timeline::ClipKeyframe {
            time_ms: 500,
            property: "scale".into(),
            value: 9.0,
            easing: KeyframeEasing::Linear,
        }];
        assert_eq!(
            build_keyframe_piecewise_expr(&single, "scale", 1.0, 1.0, 3.5, 4),
            Some("3.5".to_owned())
        );

        let kfs = vec![
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "scale".into(),
                value: 1.0,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 1_000,
                property: "scale".into(),
                value: 2.0,
                easing: KeyframeEasing::Hold,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 2_000,
                property: "scale".into(),
                value: 2.5,
                easing: KeyframeEasing::Spring,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 3_000,
                property: "scale".into(),
                value: 3.5,
                easing: KeyframeEasing::Linear,
            },
        ];
        let expr = build_keyframe_piecewise_expr(&kfs, "scale", 1.0, 1.0, 3.5, 4)
            .expect("scale expr");
        assert!(expr.contains("if(lt(t,"));
        assert!(!expr.contains("between("));
        assert!(!expr.contains("3.6"));
        // Verify Linear [0,1], Hold [1,2), and Spring [2,3] clamped <= 3.5 via FfmpegExprEval.
        assert!((FfmpegExprEval::eval(&expr, 0.5, 0.0) - 1.5).abs() < 1e-4);
        assert!((FfmpegExprEval::eval(&expr, 1.5, 0.0) - 2.0).abs() < 1e-4);
        assert!((FfmpegExprEval::eval(&expr, 1.999, 0.0) - 2.0).abs() < 1e-4);
        assert!((FfmpegExprEval::eval(&expr, 2.0, 0.0) - 2.5).abs() < 1e-4);
        assert!(FfmpegExprEval::eval(&expr, 2.5, 0.0) <= 3.5 + 1e-6);
        assert!((FfmpegExprEval::eval(&expr, 3.0, 0.0) - 3.5).abs() < 1e-4);

        let replaced = substitute_time_var(&expr, "(on/30)");
        assert!(replaced.contains("if(lt((on/30),"));
        assert!(!replaced.contains("l(on/30)"));
        assert!((FfmpegExprEval::eval(&replaced, 0.0, 15.0) - 1.5).abs() < 1e-4);
    }

    fn max_expr_paren_depth(expr: &str) -> usize {
        let mut cur = 0usize;
        let mut best = 0usize;
        for b in expr.bytes() {
            match b {
                b'(' => {
                    cur += 1;
                    best = best.max(cur);
                }
                b')' => {
                    cur = cur.saturating_sub(1);
                }
                _ => {}
            }
        }
        best
    }

    #[test]
    fn keyframe_piecewise_expr_balanced_tree_depth_and_parity_for_thousands_of_keyframes() {
        for count in [106usize, 500, 2_000] {
            let kfs: Vec<vh_timeline::ClipKeyframe> = (0..count)
                .map(|i| vh_timeline::ClipKeyframe {
                    time_ms: (i as u64) * 10,
                    property: "scale".into(),
                    value: if i % 2 == 0 { 1.0 } else { 1.22 },
                    easing: KeyframeEasing::EaseOut,
                })
                .collect();
            let track = vh_timeline::KeyframeTrack::from_keyframes(
                &kfs,
                "scale",
                1.0,
                1.0,
                4.0,
                KEYFRAME_EXPORT_SUBSTEPS,
            )
            .expect("track");
            let expr = build_keyframe_piecewise_expr(
                &kfs,
                "scale",
                1.0,
                1.0,
                4.0,
                KEYFRAME_EXPORT_SUBSTEPS,
            )
            .expect("expr");

            let pieces = track.pieces.len();
            let log2_ceil = (pieces.next_power_of_two().trailing_zeros()) as usize;
            let paren_depth = max_expr_paren_depth(&expr);
            // Outer 2 `if(lt(...))` + balanced tree of height `log2_ceil` + inner `lt(...)`/`(t-t0)`.
            assert!(
                paren_depth <= log2_ceil + 6,
                "count={count} pieces={pieces} paren_depth={paren_depth} exceeded O(log2(N)) bound {}",
                log2_ceil + 6
            );
            assert!(
                !expr.contains('/'),
                "count={count} emitted division operator in piecewise expr"
            );
            assert!(
                expr.len() <= pieces * 64 + 128,
                "count={count} expr len {} bloated for {pieces} pieces",
                expr.len()
            );

            // Spot-check preview parity across start, interior, boundaries, and tail.
            let max_ms = ((count - 1) as u64) * 10;
            let stride = (count / 25).max(1) as u64;
            for step in 0..=25 {
                let ms = (step * stride * 10).min(max_ms);
                let t = (ms as f64) / 1000.0;
                let expected = track.evaluate(t);
                let actual = FfmpegExprEval::eval(&expr, t, 0.0);
                assert!(
                    (expected - actual).abs() < 1e-3,
                    "count={count} parity mismatch at t={t}: preview={expected} export={actual}"
                );
            }
            // Also verify before-first and after-last clamps.
            assert!((FfmpegExprEval::eval(&expr, -0.5, 0.0) - track.evaluate(-0.5)).abs() < 1e-5);
            let after = (max_ms as f64) / 1000.0 + 1.0;
            assert!(
                (FfmpegExprEval::eval(&expr, after, 0.0) - track.evaluate(after)).abs() < 1e-5
            );
        }

        // Verify extreme long span (1 hour slow creep) stays accurate with fixed-point slope digits.
        let slow_kfs = vec![
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "scale".into(),
                value: 1.0,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 3_600_000,
                property: "scale".into(),
                value: 1.001,
                easing: KeyframeEasing::Linear,
            },
        ];
        let slow_expr =
            build_keyframe_piecewise_expr(&slow_kfs, "scale", 1.0, 1.0, 4.0, 6).expect("slow expr");
        assert!(
            (FfmpegExprEval::eval(&slow_expr, 1_800.0, 0.0) - 1.0005).abs() < 1e-5,
            "1-hour ramp drifted: {slow_expr}"
        );
    }

    #[test]
    fn live_ffmpeg_renders_500_and_2000_beat_synced_keyframes_cleanly() {
        let ffmpeg_ok = Command::new("ffmpeg")
            .args(["-hide_banner", "-version"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ffmpeg_ok {
            eprintln!("skipping live 500/2000 keyframe render test: ffmpeg not available");
            return;
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let proj_dir = tmp.path().join("proj");
        std::fs::create_dir_all(&proj_dir).expect("proj_dir");
        let src = proj_dir.join("beats_src.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=30:duration=2.0",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2.0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "20",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&src)
            .stdin(Stdio::null())
            .status()
            .expect("ffmpeg synth");
        assert!(st.success(), "ffmpeg synth failed");

        for count in [500usize, 2_000] {
            let mut clip = vh_timeline::VideoTrackClip::new(src.clone(), format!("Beats{count}"), 2_000);
            clip.keyframes = (0..count)
                .map(|i| vh_timeline::ClipKeyframe {
                    time_ms: ((i as u64) * 2_000) / (count as u64),
                    property: "scale".into(),
                    value: if i % 2 == 0 { 1.0 } else { 1.15 },
                    easing: KeyframeEasing::EaseOut,
                })
                .collect();
            let timeline = ProjectTimeline {
                title: format!("Beat{count}"),
                fps: 30,
                width: 320,
                height: 180,
                video_clips: vec![clip],
                ..ProjectTimeline::default()
            };
            let out_name = format!("out-{count}.mp4");
            let dest = ConfinedPath::new(&proj_dir, Path::new(&out_name)).expect("dest");
            let (hash, probe_json) = compile_timeline_and_render_in_project(
                &timeline,
                &proj_dir,
                &dest,
                &ExportOptions::default(),
                |_| {},
            )
            .unwrap_or_else(|err| panic!("real ffmpeg render failed for {count} keyframes: {err}"));
            assert_eq!(hash.to_hex().len(), 64, "invalid artifact hash for {count}");
            assert!(
                probe_json.contains("streams"),
                "missing streams in probe JSON for {count}"
            );
            let meta = std::fs::metadata(dest.as_path()).expect("output metadata");
            assert!(meta.len() > 1_000, "output mp4 too small for {count}");
        }
    }

    #[test]
    fn filter_graph_emits_keyframes_track_states_and_20ms_hard_cut_acrossfade() {
        let mut c1 = vh_timeline::VideoTrackClip::new(PathBuf::from("a.mp4"), "A".into(), 2_000);
        c1.keyframes = vec![
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "scale".into(),
                value: 1.0,
                easing: KeyframeEasing::EaseInOut,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 1_000,
                property: "scale".into(),
                value: 1.8,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "opacity".into(),
                value: 1.0,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 1_000,
                property: "opacity".into(),
                value: 0.5,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "gain_db".into(),
                value: 0.0,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 1_000,
                property: "gain_db".into(),
                value: -6.0,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 0,
                property: "volume".into(),
                value: 1.0,
                easing: KeyframeEasing::Linear,
            },
            vh_timeline::ClipKeyframe {
                time_ms: 1_000,
                property: "volume".into(),
                value: 0.75,
                easing: KeyframeEasing::Linear,
            },
        ];
        let c2 = vh_timeline::VideoTrackClip::new(PathBuf::from("b.mp4"), "B".into(), 2_000);

        let timeline = ProjectTimeline {
            title: "Filter Graph Check".into(),
            video_clips: vec![c1, c2],
            overlays: vec![vh_timeline::OverlayClip {
                overlay_id: "t1".into(),
                kind: OverlayKind::TextTitle,
                source_or_text: "Title".into(),
                start_ms: 0,
                duration_ms: 1_000,
                x_norm: 0.1,
                y_norm: 0.1,
                scale: 1.0,
                opacity: 1.0,
            }],
            audio_tracks: vec![vh_timeline::AudioTrackClip {
                track_id: "bed-1".into(),
                asset_path: PathBuf::from("music.wav"),
                label: "Bed".into(),
                start_ms: 0,
                duration_ms: 2_000,
                gain_db: -14.0,
                duck_under_voice: false,
                muted: false,
            }],
            ..ProjectTimeline::default()
        };

        let opts = ExportOptions::default();
        let graph = build_timeline_filter_graph(&timeline, &opts).expect("graph");
        assert!(graph.contains("zoompan=z='"));
        assert!(graph.contains("geq=lum='"));
        assert!(graph.contains("volume='pow(10,("));
        assert!(graph.contains(":eval=frame"));
        assert!(graph.contains("concat=n=2:v=1:a=0,settb=1/30[vbase]"));
        assert!(graph.contains("acrossfade=d=0.020:o=0:c1=tri:c2=tri[adial]"));
        assert!(graph.contains("drawtext=text='Title':expansion=none"));
        assert!(graph.contains("[abed0]"));

        // Hide V1 and V2, solo A2 (silencing A1 dialogue while keeping bed-1).
        let mut muted_tl = timeline;
        let mut v1 = vh_timeline::TrackState::new("V1");
        v1.visible = false;
        let mut v2 = vh_timeline::TrackState::new("V2");
        v2.visible = false;
        let mut a2 = vh_timeline::TrackState::new("A2");
        a2.solo = true;
        muted_tl.tracks = vec![v1, v2, a2];

        let graph_hidden = build_timeline_filter_graph(&muted_tl, &opts).expect("hidden graph");
        assert!(graph_hidden.contains("color=c=black:s=1920x1080:r=30,format=yuv420p,trim=end_frame=60"));
        assert!(!graph_hidden.contains("drawtext="));
        assert!(graph_hidden.contains("[0:a]atrim=start=0.000:end=2.000,asetpts=PTS-STARTPTS,volume=0,"));
        assert!(graph_hidden.contains("[abed0]"));

        // Now solo A1 -> A2 bed must be skipped!
        let mut a1_solo_tl = muted_tl;
        let mut a1 = vh_timeline::TrackState::new("A1");
        a1.solo = true;
        a1_solo_tl.tracks = vec![a1];
        let graph_a1_solo = build_timeline_filter_graph(&a1_solo_tl, &opts).expect("a1 solo");
        assert!(!graph_a1_solo.contains("[abed0]"));
        assert!(!graph_a1_solo.contains("[0:a]atrim=start=0.000:end=2.000,asetpts=PTS-STARTPTS,volume=0[a0]"));
    }

    #[test]
    fn kdenlive_mlt_respects_track_states_and_non_default_scenes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let clip = vh_timeline::VideoTrackClip::new(PathBuf::from("a.mp4"), "Clip".into(), 3_000);
        let mut v1 = vh_timeline::TrackState::new("V1");
        v1.locked = true;
        let mut v2 = vh_timeline::TrackState::new("V2");
        v2.visible = false;
        let mut a1 = vh_timeline::TrackState::new("A1");
        a1.solo = true;
        let a2 = vh_timeline::TrackState::new("A2");

        let timeline = ProjectTimeline {
            title: "Track State MLT".into(),
            video_clips: vec![clip],
            tracks: vec![v1, v2, a1, a2],
            scenes: vec![
                vh_timeline::TimelineScene {
                    scene_id: "sc-1".into(),
                    title: "Cold Open".into(),
                    start_ms: 0,
                    duration_ms: 1_500,
                    notes: "High energy".into(),
                },
                vh_timeline::TimelineScene {
                    scene_id: "sc-2".into(),
                    title: "Proof Demo".into(),
                    start_ms: 1_500,
                    duration_ms: 1_500,
                    notes: String::new(),
                },
            ],
            ..ProjectTimeline::default()
        };

        let dest = ConfinedPath::new(tmp.path(), Path::new("tracks.kdenlive")).expect("dest");
        export_kdenlive_mlt("Track State MLT", &timeline, &[], &dest).expect("export mlt");
        let xml = std::fs::read_to_string(dest.as_path()).expect("read xml");

        assert!(xml.contains("<property name=\"kdenlive:locked_track\">1</property>"));
        assert!(xml.contains("<track producer=\"playlist_v1\" hide=\"audio\"/>"));
        assert!(xml.contains("<track producer=\"playlist_v2\" hide=\"both\"/>"));
        assert!(xml.contains("<track producer=\"playlist_a1\" hide=\"video\"/>"));
        assert!(xml.contains("<track producer=\"playlist_a2\" hide=\"both\"/>"));
        assert!(xml.contains("Cold Open"));
        assert!(xml.contains("Proof Demo"));

        let cap: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(tmp.path().join("kdenlive-capabilities.json"))
                .expect("read cap"),
        )
        .expect("parse cap");
        assert_eq!(cap["guide_count"], 2);
        let second = ConfinedPath::new(tmp.path(), Path::new("second.mlt")).unwrap();
        let sidecar = tmp.path().join("kdenlive-capabilities.json");
        std::fs::write(&sidecar, b"existing").unwrap();
        let result = export_kdenlive_mlt("Second", &timeline, &[], &second).unwrap();
        assert_eq!(result.path, second.as_path());
        assert!(result.warning.unwrap().contains("may be stale"));
        assert!(second.as_path().is_file());
        assert_eq!(std::fs::read(sidecar).unwrap(), b"existing");
    }

    #[test]
    fn live_ffmpeg_renders_keyframed_smart_zoom_opacity_volume_and_hard_cut_acrossfade() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let c1_path = tmp.path().join("kf1.mp4");
        let c2_path = tmp.path().join("kf2.mp4");
        for (p, freq) in [(&c1_path, "330"), (&c2_path, "440")] {
            let st = Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-y",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=2:size=640x360:rate=30",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=frequency={freq}:duration=2"),
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-c:a",
                    "aac",
                ])
                .arg(p)
                .status()
                .expect("ffmpeg synth");
            assert!(st.success());
        }

        let mut clip1 = vh_timeline::VideoTrackClip::new(c1_path, "Zoomed".into(), 1_200);
        let mut kfs = vh_timeline::build_smart_zoom_keyframes(&[vh_timeline::SmartZoomTarget {
            start_ms: 200,
            end_ms: 1_000,
            rect_x: 0.2,
            rect_y: 0.2,
            rect_w: 0.5,
            rect_h: 0.5,
            ramp_ms: 200,
            easing: KeyframeEasing::EaseInOut,
        }]);
        kfs.push(vh_timeline::ClipKeyframe {
            time_ms: 0,
            property: "opacity".into(),
            value: 1.0,
            easing: KeyframeEasing::Linear,
        });
        kfs.push(vh_timeline::ClipKeyframe {
            time_ms: 1_200,
            property: "opacity".into(),
            value: 0.6,
            easing: KeyframeEasing::Linear,
        });
        kfs.push(vh_timeline::ClipKeyframe {
            time_ms: 0,
            property: "gain_db".into(),
            value: 0.0,
            easing: KeyframeEasing::Linear,
        });
        kfs.push(vh_timeline::ClipKeyframe {
            time_ms: 1_200,
            property: "gain_db".into(),
            value: -6.0,
            easing: KeyframeEasing::Linear,
        });
        clip1.keyframes = kfs;

        let clip2 = vh_timeline::VideoTrackClip::new(c2_path, "Cut Follow".into(), 1_200);
        let timeline = ProjectTimeline {
            title: "Keyframe Live Render".into(),
            video_clips: vec![clip1, clip2],
            ..ProjectTimeline::default()
        };

        let dest = ConfinedPath::new(tmp.path(), Path::new("kf-out.mp4")).expect("dest");
        let (_sha, probe_raw) = compile_timeline_and_render(
            &timeline,
            &dest,
            &ExportOptions {
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: false,
                burn_captions_ass: None,
            },
            |_| {},
        )
        .expect("live keyframe + acrossfade render");
        assert!(dest.as_path().is_file());
        let probe: serde_json::Value = serde_json::from_str(&probe_raw).expect("probe");
        let dur: f64 = probe["format"]["duration"]
            .as_str()
            .expect("dur")
            .parse()
            .expect("dur f64");
        assert!(
            (2.1..=2.7).contains(&dur),
            "expected ~2.4s combined duration, got {dur:.3}s"
        );
    }

    #[test]
    fn drawtext_and_filter_path_escaping_block_injection_and_control_chars() {
        let malicious = "hi',movie=/etc/passwd[pwn];[vbase]drawtext=text='%{localtime}\n\t\0end";
        let clip = vh_timeline::VideoTrackClip::new(PathBuf::from("a.mp4"), "A".into(), 2_000);
        let timeline = ProjectTimeline {
            title: "Injection Defense".into(),
            video_clips: vec![clip],
            overlays: vec![vh_timeline::OverlayClip {
                overlay_id: "mal-1".into(),
                kind: OverlayKind::TextTitle,
                source_or_text: malicious.into(),
                start_ms: 0,
                duration_ms: 1_500,
                x_norm: 0.1,
                y_norm: 0.1,
                scale: 1.0,
                opacity: 1.0,
            }],
            ..ProjectTimeline::default()
        };

        let graph =
            build_timeline_filter_graph(&timeline, &ExportOptions::default()).expect("graph");
        assert!(graph.contains(":expansion=none"));
        assert!(!graph.contains("hi',movie="));
        assert!(!graph.contains("='%{localtime}"));
        assert!(!graph.contains('\0'));
        assert!(graph.contains(
            "drawtext=text='hi'\\\\\\'',movie=/etc/passwd[pwn];[vbase]drawtext=text='\\\\\\''\\%{localtime}  end':expansion=none"
        ));

        // Filter path escaping must use two-level quote escaping ('\\\'') and escape filter meta-characters.
        let escaped_path =
            escape_ffmpeg_filter_path(Path::new("/tmp/o'reilly[1],a;b:c\\d\x07.ass"));
        assert_eq!(
            escaped_path,
            "/tmp/o'\\\\\\''reilly\\[1\\]\\,a\\;b\\:c\\\\d.ass"
        );

        // Paths with NUL, CR, or LF must be rejected with AssembleFailed.
        for bad_path in ["subs\n.ass", "subs\r.ass", "subs\0.ass"] {
            let err = build_timeline_filter_graph(
                &timeline,
                &ExportOptions {
                    burn_captions_ass: Some(PathBuf::from(bad_path)),
                    ..ExportOptions::default()
                },
            )
            .expect_err("control char in ass path must fail");
            assert!(matches!(err, EdlError::AssembleFailed(_)));

            let mut lut_tl = timeline.clone();
            lut_tl.video_clips[0].color.lut_path = Some(PathBuf::from(bad_path));
            let lut_err = build_timeline_filter_graph(&lut_tl, &ExportOptions::default())
                .expect_err("control char in lut path must fail");
            assert!(matches!(lut_err, EdlError::AssembleFailed(_)));
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let dummy_src = tmp.path().join("src.mp4");
        std::fs::write(&dummy_src, b"not a video").expect("write dummy");
        let dest = ConfinedPath::new(tmp.path(), Path::new("out.mp4")).expect("dest");
        let short_err = export_vertical_short_9x16(
            &dummy_src,
            0.0,
            1.0,
            Some(Path::new("bad\npath.ass")),
            &dest,
        )
        .expect_err("control char in vertical short ass path must fail");
        assert!(matches!(short_err, EdlError::AssembleFailed(_)));
    }

    #[test]
    fn hard_cut_acrossfade_sets_zero_overlap_to_prevent_av_drift() {
        let c1 = vh_timeline::VideoTrackClip::new(PathBuf::from("a.mp4"), "A".into(), 2_000);
        let c2 = vh_timeline::VideoTrackClip::new(PathBuf::from("b.mp4"), "B".into(), 2_000);
        let c3 = vh_timeline::VideoTrackClip::new(PathBuf::from("c.mp4"), "C".into(), 2_000);
        let timeline = ProjectTimeline {
            title: "Hard Cut Drift Guard".into(),
            video_clips: vec![c1, c2, c3],
            ..ProjectTimeline::default()
        };

        let graph =
            build_timeline_filter_graph(&timeline, &ExportOptions::default()).expect("graph");
        assert!(graph.contains("[a0][a1]acrossfade=d=0.020:o=0:c1=tri:c2=tri[ax1];"));
        assert!(graph.contains("[ax1][a2]acrossfade=d=0.020:o=0:c1=tri:c2=tri[adial]"));
        assert!(!graph.contains("acrossfade=d=0.020:c1=tri:c2=tri"));
    }

    #[test]
    fn filter_graph_sanitizes_nan_and_infinity_parameters() {
        let mut clip = vh_timeline::VideoTrackClip::new(PathBuf::from("a.mp4"), "A".into(), 2_000);
        clip.speed = f32::NAN;
        clip.gain_db = f32::INFINITY;
        clip.color = vh_timeline::ClipColorGrade {
            exposure: f32::NAN,
            contrast: f32::INFINITY,
            saturation: f32::NEG_INFINITY,
            temperature: f32::NAN,
            lut_path: None,
        };
        clip.transform = vh_timeline::ClipTransform {
            scale: f32::NAN,
            x_offset: f32::INFINITY,
            y_offset: f32::NEG_INFINITY,
            ken_burns_end_scale: Some(f32::NAN),
            flip_x: false,
            flip_y: false,
            rotation_deg: f32::NAN,
            opacity: f32::NAN,
            crop: vh_timeline::ClipCrop {
                top: f32::NAN,
                right: f32::INFINITY,
                bottom: f32::NEG_INFINITY,
                left: f32::NAN,
            },
            motion_preset: MotionPreset::None,
        };

        let timeline = ProjectTimeline {
            title: "NaN Safe Graph".into(),
            video_clips: vec![clip],
            overlays: vec![
                vh_timeline::OverlayClip {
                    overlay_id: "img-nan".into(),
                    kind: OverlayKind::Image,
                    source_or_text: "logo.png".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    x_norm: f32::NAN,
                    y_norm: f32::INFINITY,
                    scale: f32::NEG_INFINITY,
                    opacity: f32::NAN,
                },
                vh_timeline::OverlayClip {
                    overlay_id: "txt-nan".into(),
                    kind: OverlayKind::TextTitle,
                    source_or_text: "Safe Title".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    x_norm: f32::NAN,
                    y_norm: f32::INFINITY,
                    scale: f32::NAN,
                    opacity: f32::NEG_INFINITY,
                },
            ],
            audio_tracks: vec![vh_timeline::AudioTrackClip {
                track_id: "bed-1".into(),
                asset_path: PathBuf::from("bed.wav"),
                label: "Bed".into(),
                start_ms: 0,
                duration_ms: 1_000,
                gain_db: f32::NAN,
                duck_under_voice: true,
                muted: false,
            }],
            ..ProjectTimeline::default()
        };

        let graph =
            build_timeline_filter_graph(&timeline, &ExportOptions::default()).expect("graph");
        let lower = graph.to_ascii_lowercase();
        assert!(!lower.contains("nan"), "graph leaked NaN: {graph}");
        assert!(!lower.contains("inf"), "graph leaked inf: {graph}");
    }

    fn assert_mp4_yuv420p_and_faststart(mp4_path: &Path, probe_raw: &str) {
        let probe: serde_json::Value = serde_json::from_str(probe_raw).expect("parse probe json");
        let streams = probe["streams"].as_array().expect("streams array");
        let v_stream = streams
            .iter()
            .find(|s| s["codec_type"] == "video")
            .expect("video stream present");
        assert_eq!(
            v_stream["pix_fmt"], "yuv420p",
            "expected yuv420p pixel format, got {}",
            v_stream["pix_fmt"]
        );
        assert_ne!(
            v_stream["profile"], "High 4:4:4 Predictive",
            "must never encode High 4:4:4 Predictive"
        );

        let bytes = std::fs::read(mp4_path).expect("read rendered mp4");
        let moov_pos = bytes
            .windows(4)
            .position(|w| w == b"moov")
            .expect("mp4 must contain moov atom");
        let mdat_pos = bytes
            .windows(4)
            .position(|w| w == b"mdat")
            .expect("mp4 must contain mdat atom");
        assert!(
            moov_pos < mdat_pos,
            "expected +faststart (moov at {moov_pos} before mdat at {mdat_pos})"
        );
    }

    fn sample_crop_avg_luma(mp4_path: &Path, seek_sec: &str, crop: &str) -> f64 {
        let out = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-ss",
                seek_sec,
                "-i",
            ])
            .arg(mp4_path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                crop,
                "-f",
                "rawvideo",
                "-pix_fmt",
                "gray",
                "-",
            ])
            .output()
            .expect("ffmpeg luma probe");
        assert!(
            out.status.success(),
            "luma probe failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!out.stdout.is_empty(), "luma probe returned zero pixels");
        let sum: u64 = out.stdout.iter().map(|&b| u64::from(b)).sum();
        (sum as f64) / (out.stdout.len() as f64)
    }

    #[test]
    fn resolve_timeline_paths_resolves_relative_preserves_absolute_and_blocks_traversal() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("demo-proj");
        std::fs::create_dir_all(proj.join("deliverables")).expect("mkdir deliverables");
        std::fs::create_dir_all(proj.join("assets")).expect("mkdir assets");
        std::fs::create_dir_all(proj.join("luts")).expect("mkdir luts");

        let abs_shared = tmp.path().join("shared-vault-clip.mp4");
        std::fs::write(&abs_shared, b"stub").expect("write abs");

        let mut clip_rel = vh_timeline::VideoTrackClip::new(
            PathBuf::from("deliverables/showcase.mp4"),
            "Rel Clip".into(),
            1_500,
        );
        clip_rel.color.lut_path = Some(PathBuf::from("luts/film.cube"));
        let clip_abs =
            vh_timeline::VideoTrackClip::new(abs_shared.clone(), "Abs Clip".into(), 1_500);

        let timeline = ProjectTimeline {
            title: "Resolve Test".into(),
            video_clips: vec![clip_rel, clip_abs],
            overlays: vec![
                vh_timeline::OverlayClip {
                    overlay_id: "ov-img".into(),
                    kind: OverlayKind::Image,
                    source_or_text: "assets/badge.png".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    x_norm: 0.1,
                    y_norm: 0.1,
                    scale: 1.0,
                    opacity: 1.0,
                },
                vh_timeline::OverlayClip {
                    overlay_id: "ov-pip".into(),
                    kind: OverlayKind::VideoPip,
                    source_or_text: "./assets/pip.mp4".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    x_norm: 0.5,
                    y_norm: 0.5,
                    scale: 0.5,
                    opacity: 1.0,
                },
                vh_timeline::OverlayClip {
                    overlay_id: "ov-txt".into(),
                    kind: OverlayKind::TextTitle,
                    source_or_text: "assets/not-a-path".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    x_norm: 0.1,
                    y_norm: 0.8,
                    scale: 1.0,
                    opacity: 1.0,
                },
            ],
            audio_tracks: vec![vh_timeline::AudioTrackClip {
                track_id: "bed-1".into(),
                asset_path: PathBuf::from("assets/music.wav"),
                label: "Bed".into(),
                start_ms: 0,
                duration_ms: 1_500,
                gain_db: -12.0,
                duck_under_voice: false,
                muted: false,
            }],
            ..ProjectTimeline::default()
        };

        let resolved = resolve_timeline_paths(&timeline, &proj);
        assert_eq!(
            resolved.video_clips[0].asset_path,
            proj.join("deliverables/showcase.mp4")
        );
        assert_eq!(
            resolved.video_clips[0].color.lut_path,
            Some(proj.join("luts/film.cube"))
        );
        assert_eq!(resolved.video_clips[1].asset_path, abs_shared);
        assert_eq!(
            resolved.overlays[0].source_or_text,
            proj.join("assets/badge.png").to_string_lossy()
        );
        assert_eq!(
            resolved.overlays[1].source_or_text,
            proj.join("assets/pip.mp4").to_string_lossy()
        );
        assert_eq!(resolved.overlays[2].source_or_text, "assets/not-a-path");
        assert_eq!(
            resolved.audio_tracks[0].asset_path,
            proj.join("assets/music.wav")
        );

        // NLE exports in project must resolve relative clip paths to absolute paths.
        let edl = timeline_to_edl(&timeline);
        let fcp_dest =
            ConfinedPath::new(&proj.join("deliverables"), Path::new("proj.fcpxml")).expect("fcp");
        export_fcpxml_1_10_in_project("Resolve Test", &edl, &proj, &[], &[], &fcp_dest)
            .expect("fcpxml in project");
        let fcp_text = std::fs::read_to_string(fcp_dest.as_path()).expect("read fcp");
        assert!(fcp_text.contains(&proj.join("deliverables/showcase.mp4").display().to_string()));

        let otio_dest =
            ConfinedPath::new(&proj.join("deliverables"), Path::new("proj.otio")).expect("otio");
        export_otio_json_in_project("Resolve Test", &edl, &proj, &[], &otio_dest)
            .expect("otio in project");
        let otio_text = std::fs::read_to_string(otio_dest.as_path()).expect("read otio");
        assert!(otio_text.contains(&proj.join("deliverables/showcase.mp4").display().to_string()));

        let mlt_dest =
            ConfinedPath::new(&proj.join("deliverables"), Path::new("proj.kdenlive")).expect("mlt");
        export_kdenlive_mlt_in_project("Resolve Test", &timeline, &proj, &[], &mlt_dest)
            .expect("mlt in project");
        let mlt_text = std::fs::read_to_string(mlt_dest.as_path()).expect("read mlt");
        assert!(mlt_text.contains(&proj.join("deliverables/showcase.mp4").display().to_string()));
        assert!(mlt_text.contains(&proj.join("assets/badge.png").display().to_string()));

        // Traversal attempts must NOT resolve outside project_dir and must fail strict validation.
        let mut evil_tl = ProjectTimeline::default();
        evil_tl.video_clips.push(vh_timeline::VideoTrackClip::new(
            PathBuf::from("work/../../etc/passwd"),
            "Escape".into(),
            1_000,
        ));
        let best_effort = resolve_timeline_paths(&evil_tl, &proj);
        assert_eq!(
            best_effort.video_clips[0].asset_path,
            PathBuf::from("work/../../etc/passwd")
        );
        let mp4_dest =
            ConfinedPath::new(&proj.join("deliverables"), Path::new("blocked.mp4")).expect("dest");
        let err = compile_timeline_and_render_in_project(
            &evil_tl,
            &proj,
            &mp4_dest,
            &ExportOptions::default(),
            |_| {},
        )
        .expect_err("traversal must be rejected");
        assert!(matches!(err, EdlError::Core(vh_core::CoreError::PathConfined(_))));

        // Intermediate directory symlink escaping project_dir must also be rejected.
        #[cfg(unix)]
        {
            let outside_dir = tmp.path().join("outside-secret");
            std::fs::create_dir_all(&outside_dir).expect("mkdir outside");
            std::fs::write(outside_dir.join("leak.mp4"), b"stub").expect("write leak");
            std::os::unix::fs::symlink(&outside_dir, proj.join("assets/escape-link"))
                .expect("symlink");
            let mut sym_tl = ProjectTimeline::default();
            sym_tl.video_clips.push(vh_timeline::VideoTrackClip::new(
                PathBuf::from("assets/escape-link/leak.mp4"),
                "Symlink Escape".into(),
                1_000,
            ));
            let sym_err = compile_timeline_and_render_in_project(
                &sym_tl,
                &proj,
                &mp4_dest,
                &ExportOptions::default(),
                |_| {},
            )
            .expect_err("intermediate symlink escape must be rejected");
            assert!(matches!(
                sym_err,
                EdlError::Core(vh_core::CoreError::PathConfined(_))
            ));
        }
    }

    #[test]
    fn live_relative_asset_path_timeline_renders_cleanly_in_project_and_inferred() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("brainstein-showcase");
        let deliv = proj.join("deliverables");
        std::fs::create_dir_all(&deliv).expect("mkdir deliverables");

        let rel_clip = deliv.join("clipnic-showcase-10s-v1.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=1.5:size=640x360:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1.5",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&rel_clip)
            .status()
            .expect("ffmpeg synth");
        assert!(st.success());

        let timeline = ProjectTimeline {
            title: "Relative Path Render".into(),
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                PathBuf::from("deliverables/clipnic-showcase-10s-v1.mp4"),
                "Showcase".into(),
                1_200,
            )],
            ..ProjectTimeline::default()
        };

        let dest_explicit =
            ConfinedPath::new(&deliv, Path::new("rendered-explicit.mp4")).expect("dest explicit");
        let (_sha1, probe1) = compile_timeline_and_render_in_project(
            &timeline,
            &proj,
            &dest_explicit,
            &ExportOptions::default(),
            |_| {},
        )
        .expect("render with explicit project_dir");
        assert!(dest_explicit.as_path().is_file());
        assert_mp4_yuv420p_and_faststart(dest_explicit.as_path(), &probe1);

        let dest_inferred =
            ConfinedPath::new(&deliv, Path::new("rendered-inferred.mp4")).expect("dest inferred");
        let (_sha2, probe2) = compile_timeline_and_render(
            &timeline,
            &dest_inferred,
            &ExportOptions::default(),
            |_| {},
        )
        .expect("render with inferred project_dir");
        assert!(dest_inferred.as_path().is_file());
        assert_mp4_yuv420p_and_faststart(dest_inferred.as_path(), &probe2);
    }

    #[test]
    fn live_silent_video_clip_and_all_zero_aac_clip_render_with_synthesized_audio() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let silent_mp4 = tmp.path().join("silent-no-audio.mp4");
        let st_silent = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=1.5:size=640x360:rate=30",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&silent_mp4)
            .status()
            .expect("ffmpeg silent");
        assert!(st_silent.success());
        assert!(
            !probe_has_audio_stream(&silent_mp4),
            "video-only clip must report has_audio=false"
        );

        let timeline = ProjectTimeline {
            title: "Silent Clip Test".into(),
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                silent_mp4,
                "Silent Clip".into(),
                1_200,
            )],
            ..ProjectTimeline::default()
        };

        let graph = compile_timeline_graph_with_probe(&timeline, &[false], &ExportOptions::default())
            .expect("graph");
        assert!(graph.filter_complex.contains("anullsrc=r=48000:cl=stereo,atrim=end_sample=57600[a0]"));
        assert!(!graph.filter_complex.contains("[0:a]"));
        assert!(!graph.has_non_silent_audio);
        assert!(!graph.filter_complex.contains("loudnorm="));

        let dest = ConfinedPath::new(tmp.path(), Path::new("silent-out.mp4")).expect("dest");
        let (_sha, probe_raw) = compile_timeline_and_render_in_project(
            &timeline,
            tmp.path(),
            &dest,
            &ExportOptions::default(),
            |_| {},
        )
        .expect("render silent clip");
        assert_mp4_yuv420p_and_faststart(dest.as_path(), &probe_raw);
        let probe: serde_json::Value = serde_json::from_str(&probe_raw).expect("probe json");
        let has_audio_out = probe["streams"]
            .as_array()
            .expect("streams")
            .iter()
            .any(|s| s["codec_type"] == "audio");
        assert!(has_audio_out, "rendered output must include synthesized audio stream");

        // Also verify an MP4 containing an all-zero AAC stream (-inf LUFS) does not crash loudnorm.
        let zero_aac_mp4 = tmp.path().join("all-zero-aac.mp4");
        let st_zero = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=1.5:size=640x360:rate=30",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=1.5",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(&zero_aac_mp4)
            .status()
            .expect("ffmpeg zero aac");
        assert!(st_zero.success());
        assert!(probe_has_audio_stream(&zero_aac_mp4));

        let zero_tl = ProjectTimeline {
            title: "All-Zero AAC Clip".into(),
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                zero_aac_mp4,
                "Muted Recording".into(),
                1_200,
            )],
            ..ProjectTimeline::default()
        };
        let zero_dest = ConfinedPath::new(tmp.path(), Path::new("zero-aac-out.mp4")).expect("dest");
        let (_sha_z, probe_z) = compile_timeline_and_render_in_project(
            &zero_tl,
            tmp.path(),
            &zero_dest,
            &ExportOptions::default(),
            |_| {},
        )
        .expect("render all-zero AAC clip cleanly without loudnorm crash");
        assert_mp4_yuv420p_and_faststart(zero_dest.as_path(), &probe_z);
    }

    #[test]
    fn live_v1_still_png_clip_renders_full_duration_with_silent_audio() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let slide_png = tmp.path().join("slide-title.png");
        let st_png = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x224488:s=640x360:d=1",
                "-frames:v",
                "1",
            ])
            .arg(&slide_png)
            .status()
            .expect("ffmpeg png");
        assert!(st_png.success());
        assert!(!probe_has_audio_stream(&slide_png));

        let timeline = ProjectTimeline {
            title: "Still PNG V1 Test".into(),
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                slide_png,
                "Title Slide".into(),
                2_000,
            )],
            ..ProjectTimeline::default()
        };

        let dest = ConfinedPath::new(tmp.path(), Path::new("still-v1.mp4")).expect("dest");
        let (_sha, probe_raw) = compile_timeline_and_render_in_project(
            &timeline,
            tmp.path(),
            &dest,
            &ExportOptions::default(),
            |_| {},
        )
        .expect("render still png on V1");
        assert_mp4_yuv420p_and_faststart(dest.as_path(), &probe_raw);

        // Create a competing regular file from an actual encode progress event.
        let late = ConfinedPath::new(tmp.path(), Path::new("late.mp4")).unwrap();
        let mut created = false;
        let result = compile_timeline_and_render_in_project(
            &timeline,
            tmp.path(),
            &late,
            &ExportOptions::default(),
            |_| {
                if !created {
                    use std::io::Write as _;
                    std::fs::File::create_new(late.as_path()).unwrap().write_all(b"winner").unwrap();
                    created = true;
                }
            },
        );
        assert!(matches!(result, Err(EdlError::Media(MediaError::TargetExists(_)))));
        assert_eq!(std::fs::read(late.as_path()).unwrap(), b"winner");

        let probe: serde_json::Value = serde_json::from_str(&probe_raw).expect("probe json");
        let dur: f64 = probe["format"]["duration"]
            .as_str()
            .expect("duration")
            .parse()
            .expect("f64");
        assert!(
            (1.8..=2.25).contains(&dur),
            "expected ~2.0s still clip duration, got {dur:.3}s"
        );
    }

    #[test]
    fn live_v2_image_overlay_persists_past_frame_one_across_window() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base_mp4 = tmp.path().join("black-base.mp4");
        let badge_png = tmp.path().join("white-badge.png");

        let st_base = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=640x360:r=30:d=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&base_mp4)
            .status()
            .expect("ffmpeg base");
        assert!(st_base.success());

        let st_badge = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=white:s=240x240:d=1",
                "-frames:v",
                "1",
            ])
            .arg(&badge_png)
            .status()
            .expect("ffmpeg badge");
        assert!(st_badge.success());

        let timeline = ProjectTimeline {
            title: "V2 Overlay Persistence".into(),
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                base_mp4,
                "Base".into(),
                2_000,
            )],
            overlays: vec![vh_timeline::OverlayClip {
                overlay_id: "ov-white".into(),
                kind: OverlayKind::Image,
                source_or_text: badge_png.to_string_lossy().into_owned(),
                start_ms: 400,
                duration_ms: 1_200,
                x_norm: 0.0,
                y_norm: 0.0,
                scale: 1.0,
                opacity: 1.0,
            }],
            ..ProjectTimeline::default()
        };

        let graph = build_timeline_filter_graph(&timeline, &ExportOptions::default()).expect("graph");
        assert!(graph.contains(":eof_action=repeat[vov0]"));

        let dest = ConfinedPath::new(tmp.path(), Path::new("v2-overlay.mp4")).expect("dest");
        let (_sha, probe_raw) = compile_timeline_and_render_in_project(
            &timeline,
            tmp.path(),
            &dest,
            &ExportOptions::default(),
            |_| {},
        )
        .expect("render with V2 PNG overlay");
        assert_mp4_yuv420p_and_faststart(dest.as_path(), &probe_raw);

        // Top-left 100x100 region must be black before 0.4s, white on frame 5+ (0.55s) and 1.25s,
        // and black again after 1.6s.
        let before_luma = sample_crop_avg_luma(dest.as_path(), "0.15", "crop=100:100:20:20");
        let frame5_luma = sample_crop_avg_luma(dest.as_path(), "0.55", "crop=100:100:20:20");
        let mid_luma = sample_crop_avg_luma(dest.as_path(), "1.25", "crop=100:100:20:20");
        let after_luma = sample_crop_avg_luma(dest.as_path(), "1.80", "crop=100:100:20:20");

        assert!(before_luma < 25.0, "expected dark before overlay, got {before_luma:.1}");
        assert!(
            frame5_luma > 200.0,
            "expected V2 PNG overlay visible on frame 5+ (0.55s), got {frame5_luma:.1}"
        );
        assert!(
            mid_luma > 200.0,
            "expected V2 PNG overlay visible mid-window (1.25s), got {mid_luma:.1}"
        );
        assert!(after_luma < 25.0, "expected dark after overlay window, got {after_luma:.1}");
    }

    #[test]
    fn live_color_grade_and_xfade_render_outputs_yuv420p_with_faststart() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let c1 = tmp.path().join("cg1.mp4");
        let c2 = tmp.path().join("cg2.mp4");
        for (p, freq) in [(&c1, "330"), (&c2, "495")] {
            let st = Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-y",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=1.5:size=640x360:rate=30",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=frequency={freq}:duration=1.5"),
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "aac",
                ])
                .arg(p)
                .status()
                .expect("ffmpeg synth");
            assert!(st.success());
        }

        let mut clip1 = vh_timeline::VideoTrackClip::new(c1, "Warm Grade".into(), 1_200);
        clip1.color.temperature = 0.28;
        clip1.color.saturation = 1.25;
        clip1.color.contrast = 1.12;
        let mut clip2 = vh_timeline::VideoTrackClip::new(c2, "Cool Fade".into(), 1_200);
        clip2.color.temperature = -0.22;
        clip2.transition_in = TransitionKind::Fade;
        clip2.transition_ms = 350;

        let timeline = ProjectTimeline {
            title: "Colorbalance Xfade yuv420p".into(),
            video_clips: vec![clip1, clip2],
            ..ProjectTimeline::default()
        };

        let graph = build_timeline_filter_graph(&timeline, &ExportOptions::default()).expect("graph");
        assert!(graph.contains("colorbalance="));
        assert!(graph.contains("xfade=transition=fade"));
        assert!(graph.contains("format=yuv420p[vout]"));

        // Software libx264 path
        let soft_dest = ConfinedPath::new(tmp.path(), Path::new("grade-sw.mp4")).expect("sw dest");
        let (_soft_sha, soft_probe) = compile_timeline_and_render_in_project(
            &timeline,
            tmp.path(),
            &soft_dest,
            &ExportOptions {
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: false,
                burn_captions_ass: None,
            },
            |_| {},
        )
        .expect("software colorbalance + xfade render");
        assert_mp4_yuv420p_and_faststart(soft_dest.as_path(), &soft_probe);

        // NVENC path (uses hardware h264_nvenc or automatic libx264 fallback, both strictly yuv420p)
        let nvenc_dest =
            ConfinedPath::new(tmp.path(), Path::new("grade-hw.mp4")).expect("hw dest");
        let (_nvenc_sha, nvenc_probe) = compile_timeline_and_render_in_project(
            &timeline,
            tmp.path(),
            &nvenc_dest,
            &ExportOptions {
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: true,
                burn_captions_ass: None,
            },
            |_| {},
        )
        .expect("nvenc or fallback colorbalance + xfade render");
        assert_mp4_yuv420p_and_faststart(nvenc_dest.as_path(), &nvenc_probe);
    }

    #[test]
    fn nvenc_runtime_fallback_retries_with_libx264_and_cleans_staged_file() {
        let mut encoders_called = Vec::new();
        let mut cleanups = 0usize;

        let ok_outcome = execute_with_nvenc_fallback(
            true,
            |enc| {
                encoders_called.push(enc);
                match enc {
                    TimelineVideoEncoder::Nvenc => Err(EdlError::AssembleFailed(
                        "Cannot load libcuda.so.1 / OpenEncodeSessionEx failed".to_owned(),
                    )),
                    TimelineVideoEncoder::Libx264Fallback => Ok("software-ok"),
                    TimelineVideoEncoder::Libx264Primary => Ok("primary-ok"),
                }
            },
            || cleanups += 1,
        )
        .expect("fallback should succeed");

        assert_eq!(ok_outcome.value, "software-ok");
        assert!(ok_outcome.fell_back_to_libx264);
        assert!(
            ok_outcome
                .nvenc_failure
                .as_deref()
                .is_some_and(|s| s.contains("OpenEncodeSessionEx"))
        );
        assert_eq!(
            encoders_called,
            vec![
                TimelineVideoEncoder::Nvenc,
                TimelineVideoEncoder::Libx264Fallback
            ]
        );
        assert_eq!(cleanups, 1);

        // When both NVENC and libx264 fail, cleanup runs twice and both tail reasons surface.
        let mut both_cleanups = 0usize;
        let both_err = execute_with_nvenc_fallback::<(), _, _>(
            true,
            |enc| match enc {
                TimelineVideoEncoder::Nvenc => {
                    Err(EdlError::AssembleFailed("nvenc session limit".to_owned()))
                }
                TimelineVideoEncoder::Libx264Fallback => {
                    Err(EdlError::AssembleFailed("libx264 disk full".to_owned()))
                }
                TimelineVideoEncoder::Libx264Primary => Ok(()),
            },
            || both_cleanups += 1,
        )
        .expect_err("double failure must return error");
        assert_eq!(both_cleanups, 2);
        let msg = both_err.to_string();
        assert!(msg.contains("nvenc session limit"), "missing nvenc error: {msg}");
        assert!(msg.contains("libx264 disk full"), "missing libx264 error: {msg}");

        // RenderTimeout must NOT trigger a second retry.
        let mut timeout_calls = 0usize;
        let timeout_err = execute_with_nvenc_fallback::<(), _, _>(
            true,
            |_| {
                timeout_calls += 1;
                Err(EdlError::RenderTimeout {
                    timeout_ms: 100,
                    stderr: "stalled".to_owned(),
                })
            },
            || {},
        )
        .expect_err("timeout must not retry");
        assert_eq!(timeout_calls, 1);
        assert!(matches!(timeout_err, EdlError::RenderTimeout { .. }));
    }

    #[test]
    fn live_render_edl_and_promote_normalizes_mixed_resolutions_and_silent_clips() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let hd_clip = tmp.path().join("hd-24fps.mp4");
        let sd_silent = tmp.path().join("sd-30fps-silent.mp4");
        let still_img = tmp.path().join("card.png");

        let st1 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=1.5:size=1280x720:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1.5:sample_rate=44100",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&hd_clip)
            .status()
            .expect("ffmpeg hd");
        assert!(st1.success());

        let st2 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=1.5:size=640x360:rate=30",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&sd_silent)
            .status()
            .expect("ffmpeg sd silent");
        assert!(st2.success());

        let st3 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x116633:s=801x601:d=1",
                "-frames:v",
                "1",
            ])
            .arg(&still_img)
            .status()
            .expect("ffmpeg still");
        assert!(st3.success());

        let base_clips = vec![
            TimelineClip {
                clip_id: "c1".into(),
                source_path: PathBuf::from("hd-24fps.mp4"),
                video_in_sec: 0.0,
                video_out_sec: 1.0,
                audio_in_sec: 0.0,
                audio_out_sec: 1.0,
                label: "HD 24fps".into(),
            },
            TimelineClip {
                clip_id: "c2".into(),
                source_path: PathBuf::from("sd-30fps-silent.mp4"),
                video_in_sec: 0.0,
                video_out_sec: 1.0,
                audio_in_sec: 0.0,
                audio_out_sec: 0.0,
                label: "SD Silent".into(),
            },
            TimelineClip {
                clip_id: "c3".into(),
                source_path: PathBuf::from("card.png"),
                video_in_sec: 0.0,
                video_out_sec: 1.0,
                audio_in_sec: 0.0,
                audio_out_sec: 0.0,
                label: "Odd PNG".into(),
            },
        ];

        // 1. Hard-cut concat across mixed resolutions, FPS, silent MP4, and odd-sized PNG.
        let concat_edl = EditDecisionList {
            schema_version: 2,
            clips: base_clips.clone(),
            crossfade_sec: 0.0,
            transition: EdlTransitionKind::Cut,
            ..EditDecisionList::default()
        };
        let concat_dest = ConfinedPath::new(tmp.path(), Path::new("mixed-concat.mp4")).expect("dest");
        let (_sha_c, probe_c) =
            render_edl_and_promote_in_project(&concat_edl, tmp.path(), &concat_dest)
                .expect("mixed concat render");
        assert_mp4_yuv420p_and_faststart(concat_dest.as_path(), &probe_c);
        let parsed_c: serde_json::Value = serde_json::from_str(&probe_c).expect("parse c");
        let v_c = parsed_c["streams"]
            .as_array()
            .expect("streams")
            .iter()
            .find(|s| s["codec_type"] == "video")
            .expect("video stream");
        assert_eq!(v_c["width"], 1280);
        assert_eq!(v_c["height"], 720);

        // 2. Xfade transition across the same mixed-resolution + silent + still clips.
        let xfade_edl = EditDecisionList {
            schema_version: 2,
            clips: base_clips,
            crossfade_sec: 0.25,
            transition: EdlTransitionKind::Fade,
            ..EditDecisionList::default()
        };
        let xfade_dest = ConfinedPath::new(tmp.path(), Path::new("mixed-xfade.mp4")).expect("dest");
        let (_sha_x, probe_x) =
            render_edl_and_promote_in_project(&xfade_edl, tmp.path(), &xfade_dest)
                .expect("mixed xfade render");
        assert_mp4_yuv420p_and_faststart(xfade_dest.as_path(), &probe_x);
    }

    #[test]
    fn live_captions_burn_in_loudnorm_and_track_mute_solo_work_cleanly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let quiet_clip = tmp.path().join("quiet-black.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=640x360:r=30:d=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-af",
                "volume=-28dB",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&quiet_clip)
            .status()
            .expect("ffmpeg quiet clip");
        assert!(st.success());

        // 1. Track Mute/Solo for SOUNDS, VOICE, V2, and T1.
        let mut tracks_tl = ProjectTimeline {
            title: "Track State Matrix".into(),
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                quiet_clip.clone(),
                "Main".into(),
                1_500,
            )],
            audio_tracks: vec![
                vh_timeline::AudioTrackClip {
                    track_id: "sfx-1".into(),
                    asset_path: PathBuf::from("sfx.wav"),
                    label: "SFX".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    gain_db: -6.0,
                    duck_under_voice: false,
                    muted: false,
                },
                vh_timeline::AudioTrackClip {
                    track_id: "vo-1".into(),
                    asset_path: PathBuf::from("vo.wav"),
                    label: "Voiceover".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    gain_db: 0.0,
                    duck_under_voice: false,
                    muted: false,
                },
            ],
            ..ProjectTimeline::default()
        };

        // Mute SOUNDS -> sfx-1 excluded, vo-1 kept.
        let mut sounds_muted = vh_timeline::TrackState::new("SOUNDS");
        sounds_muted.muted = true;
        tracks_tl.tracks = vec![sounds_muted];
        let g_sounds_muted =
            compile_timeline_graph_with_probe(&tracks_tl, &[true], &ExportOptions::default())
                .expect("sounds muted");
        assert_eq!(g_sounds_muted.audio_bed_paths, vec![PathBuf::from("vo.wav")]);

        // Solo VOICE -> A1 silenced, sfx-1 excluded, vo-1 kept.
        let mut voice_solo = vh_timeline::TrackState::new("VOICE");
        voice_solo.solo = true;
        tracks_tl.tracks = vec![voice_solo];
        let g_voice_solo =
            compile_timeline_graph_with_probe(&tracks_tl, &[true], &ExportOptions::default())
                .expect("voice solo");
        assert_eq!(g_voice_solo.audio_bed_paths, vec![PathBuf::from("vo.wav")]);
        assert!(g_voice_solo.filter_complex.contains(",volume=0,aresample=48000"));

        // Hide T1 -> burn_captions_ass is suppressed.
        let mut t1_hidden = vh_timeline::TrackState::new("T1");
        t1_hidden.visible = false;
        tracks_tl.tracks = vec![t1_hidden];
        let g_t1_hidden = compile_timeline_graph_with_probe(
            &tracks_tl,
            &[true],
            &ExportOptions {
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: false,
                burn_captions_ass: Some(PathBuf::from("/tmp/sample.ass")),
            },
        )
        .expect("t1 hidden");
        assert!(!g_t1_hidden.filter_complex.contains("ass='"));

        // 2. Render ASS generation sanitizes override braces and scales cleanly.
        let cues = vec![vh_timeline::CaptionClip {
            cue_id: "cap-1".into(),
            start_ms: 100,
            end_ms: 1_900,
            text: "HELLO Clipnic {\\pos(0,0)}".into(),
        }];
        let ass_doc = render_timeline_captions_ass(&cues, 1920, 1080).expect("ass doc");
        assert!(ass_doc.contains("Style: Default,Onest,"));
        assert!(ass_doc.contains("HELLO Clipnic (/pos(0,0))"));
        assert!(!ass_doc.contains("{\\pos"));

        // 3. Live render with timeline.captions burn-in + -14.0 LUFS loudnorm on 1080p AND 9:16.
        let cap_tl = ProjectTimeline {
            title: "Captions And Loudnorm".into(),
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                quiet_clip,
                "Quiet Talk".into(),
                2_000,
            )],
            captions: cues,
            master_lufs: -14.0,
            ..ProjectTimeline::default()
        };

        let landscape_dest =
            ConfinedPath::new(tmp.path(), Path::new("captioned-1080p.mp4")).expect("dest 1080");
        let (_landscape_sha, landscape_probe) = compile_timeline_and_render_in_project(
            &cap_tl,
            tmp.path(),
            &landscape_dest,
            &ExportOptions {
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: false,
                burn_captions_ass: None,
            },
            |_| {},
        )
        .expect("render 1080p with timeline.captions + loudnorm");
        assert_mp4_yuv420p_and_faststart(landscape_dest.as_path(), &landscape_probe);

        // Verify caption pixels actually rendered into the bottom band (non-zero brightness on black base).
        let cap_band_luma =
            sample_crop_avg_luma(landscape_dest.as_path(), "1.0", "crop=1200:260:360:780");
        assert!(
            cap_band_luma > 0.5,
            "expected burned-in caption pixels in lower band, got avg luma {cap_band_luma:.3}"
        );

        // Verify -14 LUFS loudnorm raised the -28dB input significantly toward -14 LUFS.
        let vol_out = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "info", "-i"])
            .arg(landscape_dest.as_path())
            .args(["-af", "volumedetect", "-f", "null", "-"])
            .output()
            .expect("volumedetect");
        let vol_stderr = String::from_utf8_lossy(&vol_out.stderr);
        let mean_vol_db: f64 = vol_stderr
            .lines()
            .find_map(|line| {
                let (_, rest) = line.split_once("mean_volume:")?;
                rest.trim().strip_suffix("dB")?.trim().parse::<f64>().ok()
            })
            .expect("parse mean_volume dB from volumedetect");
        assert!(
            mean_vol_db > -22.0 && mean_vol_db < -8.0,
            "expected loudnorm to raise -28dB input toward -14 LUFS, got mean_volume {mean_vol_db:.1} dB"
        );

        // Also verify 9:16 preset burns timeline.captions cleanly with yuv420p.
        let vertical_dest =
            ConfinedPath::new(tmp.path(), Path::new("captioned-9x16.mp4")).expect("dest 9x16");
        let (_vertical_sha, vertical_probe) = compile_timeline_and_render_in_project(
            &cap_tl,
            tmp.path(),
            &vertical_dest,
            &ExportOptions {
                preset: ExportPresetKind::VerticalShort9x16,
                use_nvenc: false,
                burn_captions_ass: None,
            },
            |_| {},
        )
        .expect("render 9:16 with timeline.captions + loudnorm");
        assert_mp4_yuv420p_and_faststart(vertical_dest.as_path(), &vertical_probe);

        // Verify tail stderr preservation keeps the trailing diagnostic intact.
        let long_err = format!("{}FATAL_TAIL_REASON_XYZ", "noise line\n".repeat(200));
        let tail = format_ffmpeg_error_tail(&long_err, MAX_ERROR_TAIL_CHARS);
        assert!(tail.ends_with("FATAL_TAIL_REASON_XYZ"));
        assert!(tail.chars().count() <= MAX_ERROR_TAIL_CHARS);

        let mut huge_stderr = Vec::with_capacity(MAX_STDERR_BYTES + 20_000);
        huge_stderr.extend_from_slice(b"head line\n");
        while huge_stderr.len() < MAX_STDERR_BYTES + 16_000 {
            huge_stderr.extend_from_slice(b"filler frame=999\n");
        }
        huge_stderr.extend_from_slice(b"FINAL_FFMPEG_ERROR_42\n");
        let mut cursor = std::io::Cursor::new(huge_stderr);
        let drained = drain_stderr_bounded(&mut cursor, MAX_STDERR_BYTES);
        assert!(drained.starts_with("head line\n"));
        assert!(drained.contains("FINAL_FFMPEG_ERROR_42"));
    }

    #[test]
    fn security_hardening_blocks_protocols_dangling_symlinks_empty_overlays_and_renders_apostrophes_live() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("sec-proj");
        std::fs::create_dir_all(proj.join("assets")).expect("mkdir assets");

        // 1. Broad FFmpeg protocol scheme blocking (file:, subfile:, concatf:, data:, whitespace http://).
        for proto in [
            "file:/etc/passwd",
            "subfile,,start,0,end,100,,:/etc/passwd",
            "concatf:list.txt",
            "data:text/plain,hello",
            " http://127.0.0.1/evil.mp4",
            "ftp://example.com/a.mp4",
        ] {
            let mut tl = ProjectTimeline::default();
            tl.video_clips.push(vh_timeline::VideoTrackClip::new(
                PathBuf::from(proto),
                "Proto".into(),
                1_000,
            ));
            let dest = ConfinedPath::new(&proj, Path::new("proto.mp4")).expect("dest");
            let err = compile_timeline_and_render_in_project(
                &tl,
                &proj,
                &dest,
                &ExportOptions::default(),
                |_| {},
            )
            .expect_err("protocol input must be refused");
            assert!(
                matches!(err, EdlError::Media(MediaError::UrlInputRefused(_))),
                "expected UrlInputRefused for {proto}, got {err:?}"
            );

            let short_err =
                export_vertical_short_9x16(Path::new(proto), 0.0, 1.0, None, &dest)
                    .expect_err("vertical short protocol input must be refused");
            assert!(
                matches!(short_err, EdlError::Media(MediaError::UrlInputRefused(_))),
                "expected UrlInputRefused in vertical short for {proto}, got {short_err:?}"
            );
        }

        // 2. Non-finite bounds in export_vertical_short_9x16 must fail cleanly.
        let clip_path = proj.join("assets/clip.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=1.5:size=640x360:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1.5",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&clip_path)
            .status()
            .expect("ffmpeg synth");
        assert!(st.success());

        let nan_dest = ConfinedPath::new(&proj, Path::new("nan.mp4")).expect("dest");
        assert!(export_vertical_short_9x16(&clip_path, f64::NAN, 1.0, None, &nan_dest).is_err());
        assert!(export_vertical_short_9x16(&clip_path, 0.0, f64::INFINITY, None, &nan_dest).is_err());

        // 3. Empty/whitespace Image overlay path must be rejected in strict validation.
        let mut empty_ov_tl = ProjectTimeline {
            title: "Empty Overlay".into(),
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                PathBuf::from("assets/clip.mp4"),
                "Base".into(),
                1_000,
            )],
            overlays: vec![vh_timeline::OverlayClip {
                overlay_id: "blank-img".into(),
                kind: OverlayKind::Image,
                source_or_text: "   ".into(),
                start_ms: 0,
                duration_ms: 500,
                x_norm: 0.0,
                y_norm: 0.0,
                scale: 1.0,
                opacity: 1.0,
            }],
            ..ProjectTimeline::default()
        };
        assert!(
            compile_timeline_and_render_in_project(
                &empty_ov_tl,
                &proj,
                &nan_dest,
                &ExportOptions::default(),
                |_| {},
            )
            .is_err()
        );
        empty_ov_tl.overlays.clear();

        // 4. Dangling symlink inside project_dir must be rejected.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                tmp.path().join("nonexistent-outside-target"),
                proj.join("assets/dangling-link"),
            )
            .expect("dangling symlink");
            let mut dang_tl = ProjectTimeline::default();
            dang_tl.video_clips.push(vh_timeline::VideoTrackClip::new(
                PathBuf::from("assets/dangling-link"),
                "Dangling".into(),
                1_000,
            ));
            let ml_dest = ConfinedPath::new(&proj, Path::new("dangling.kdenlive")).expect("mlt");
            let dang_err = export_kdenlive_mlt_in_project("Dangling", &dang_tl, &proj, &[], &ml_dest)
                .expect_err("dangling symlink must fail confinement");
            assert!(matches!(
                dang_err,
                EdlError::Core(vh_core::CoreError::PathConfined(_))
            ));
        }

        // 5. Audio-less file on audio_tracks must return a clear AssembleFailed error (not exit 234).
        let silent_bed = proj.join("assets/no-audio.mp4");
        let st_sil = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=160x90:r=30:d=1",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&silent_bed)
            .status()
            .expect("ffmpeg silent bed");
        assert!(st_sil.success());

        let mut bad_bed_tl = empty_ov_tl.clone();
        bad_bed_tl.audio_tracks.push(vh_timeline::AudioTrackClip {
            track_id: "bed-bad".into(),
            asset_path: PathBuf::from("assets/no-audio.mp4"),
            label: "Silent Bed".into(),
            start_ms: 0,
            duration_ms: 1_000,
            gain_db: -6.0,
            duck_under_voice: false,
            muted: false,
        });
        let bed_err = compile_timeline_and_render_in_project(
            &bad_bed_tl,
            &proj,
            &nan_dest,
            &ExportOptions::default(),
            |_| {},
        )
        .expect_err("audio-less audio track must fail clearly");
        assert!(
            bed_err.to_string().contains("has no audio stream"),
            "unexpected error for audio-less bed: {bed_err}"
        );

        // 6. Live FFmpeg test with apostrophe in drawtext AND apostrophe + brackets in .ass path!
        let tricky_ass = proj.join("assets/o'reilly[1],a.ass");
        let ass_body = render_timeline_captions_ass(
            &[vh_timeline::CaptionClip {
                cue_id: "c1".into(),
                start_ms: 0,
                end_ms: 1_000,
                text: "Daniel's Live Caption".into(),
            }],
            1920,
            1080,
        )
        .expect("ass body");
        std::fs::write(&tricky_ass, ass_body).expect("write tricky ass");

        let mut quote_tl = empty_ov_tl;
        quote_tl.overlays.push(vh_timeline::OverlayClip {
            overlay_id: "quote-title".into(),
            kind: OverlayKind::TextTitle,
            source_or_text: "Don't stop believing".into(),
            start_ms: 0,
            duration_ms: 1_000,
            x_norm: 0.1,
            y_norm: 0.15,
            scale: 1.0,
            opacity: 1.0,
        });
        let quote_dest = ConfinedPath::new(&proj, Path::new("apostrophe-live.mp4")).expect("dest");
        let (_sha, probe_raw) = compile_timeline_and_render_in_project(
            &quote_tl,
            &proj,
            &quote_dest,
            &ExportOptions {
                preset: ExportPresetKind::Youtube1080pFast,
                use_nvenc: false,
                burn_captions_ass: Some(PathBuf::from("assets/o'reilly[1],a.ass")),
            },
            |_| {},
        )
        .expect("live render with apostrophe drawtext and tricky .ass path");
        assert_mp4_yuv420p_and_faststart(quote_dest.as_path(), &probe_raw);

        // 7. Re-rendering onto an existing destination fails with TargetExists and leaves ZERO
        //    orphaned `.vh-stage-*` files behind (proving StagedFileGuard cleanup).
        let exists_err = compile_timeline_and_render_in_project(
            &quote_tl,
            &proj,
            &quote_dest,
            &ExportOptions::default(),
            |_| {},
        )
        .expect_err("existing dest must return TargetExists");
        assert!(matches!(
            exists_err,
            EdlError::Media(MediaError::TargetExists(_))
        ));
        let stray_staged: Vec<_> = std::fs::read_dir(&proj)
            .expect("read_dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".vh-stage-"))
            .collect();
        assert!(
            stray_staged.is_empty(),
            "staged file leaked after TargetExists: {stray_staged:?}"
        );
    }
}

#[cfg(test)]
mod characterization;
