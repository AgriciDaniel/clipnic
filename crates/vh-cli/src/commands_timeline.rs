//! Timeline editing (all `TimelineOp` variants + undo/redo/suggest/render) and EDL export commands.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use vh_core::{ClientRequestId, ConfinedPath, IpcRequest, ProjectSlug};
use vh_ledger::Ledger;
use vh_timeline::{
    AudioTrackClip, ClipColorGrade, ClipKeyframe, ClipTransform, MotionPreset, OverlayClip,
    OverlayKind, TimelineHistory, TimelineMarker, TimelineOp, TimelineSuggestionBatch,
    TransitionKind,
};
use vh_vault::StudioVault;

use vh_mcp::mcp2::tools::{
    ApplyCutsRequest, apply_transcript_cuts, find_transcript_words, load_transcript_words,
    parse_cut_reasons, parse_punch_in,
};

use crate::{confine_output_path, emit_json, try_ipc_notify};

#[derive(Subcommand)]
pub enum TimelineAction {
    /// Inspect the current project timeline, revision, and undo/redo state.
    Show {
        #[arg(long)]
        slug: String,
    },
    /// Append or insert a video clip onto the primary track.
    #[command(name = "add-clip")]
    AddClip {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        asset: PathBuf,
        #[arg(long)]
        label: String,
        #[arg(long = "duration-ms")]
        duration_ms: Option<u64>,
        #[arg(long = "insert-at")]
        insert_at: Option<usize>,
    },
    /// Split the video track at `at_ms`.
    Split {
        #[arg(long)]
        slug: String,
        #[arg(long = "at-ms")]
        at_ms: u64,
    },
    /// Trim a video clip's source in/out range in milliseconds.
    Trim {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long = "in-ms")]
        in_ms: u64,
        #[arg(long = "out-ms")]
        out_ms: u64,
    },
    /// Reorder a video clip from `from_idx` to `to_idx`.
    Reorder {
        #[arg(long)]
        slug: String,
        #[arg(long = "from-idx")]
        from_idx: usize,
        #[arg(long = "to-idx")]
        to_idx: usize,
    },
    /// Delete a video clip (with optional ripple).
    Delete {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long)]
        ripple: bool,
    },
    /// Set a clip's incoming transition kind and duration.
    Transition {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long)]
        kind: String,
        #[arg(long, default_value_t = 400)]
        ms: u64,
    },
    /// Update a clip's color grading parameters.
    Color {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
        exposure: f32,
        #[arg(long, default_value_t = 1.0)]
        contrast: f32,
        #[arg(long, default_value_t = 1.0)]
        saturation: f32,
        #[arg(long, allow_hyphen_values = true)]
        temperature: Option<f32>,
        #[arg(long = "lut-path")]
        lut_path: Option<PathBuf>,
    },
    /// Update a clip's spatial transform (scale, offsets, rotation, opacity, flips, Ken Burns).
    Transform {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long)]
        scale: Option<f32>,
        #[arg(long = "x-offset", allow_hyphen_values = true)]
        x_offset: Option<f32>,
        #[arg(long = "y-offset", allow_hyphen_values = true)]
        y_offset: Option<f32>,
        #[arg(long = "rotation-deg", allow_hyphen_values = true)]
        rotation_deg: Option<f32>,
        #[arg(long)]
        opacity: Option<f32>,
        #[arg(long = "flip-x")]
        flip_x: Option<bool>,
        #[arg(long = "flip-y")]
        flip_y: Option<bool>,
        #[arg(long = "ken-burns-end-scale")]
        ken_burns_end_scale: Option<f32>,
    },
    /// Update a clip's speed, gain, fades, and mute state.
    Audio {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long, default_value_t = 1.0)]
        speed: f32,
        #[arg(long = "gain-db", default_value_t = 0.0, allow_hyphen_values = true)]
        gain_db: f32,
        #[arg(long = "fade-in-ms", default_value_t = 0)]
        fade_in_ms: u64,
        #[arg(long = "fade-out-ms", default_value_t = 0)]
        fade_out_ms: u64,
        #[arg(long)]
        muted: bool,
    },
    /// Add an overlay clip (video-pip, image, text-title, lower-third).
    #[command(name = "add-overlay")]
    AddOverlay {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        kind: String,
        #[arg(long = "source-or-text")]
        source_or_text: String,
        #[arg(long = "start-ms", default_value_t = 0)]
        start_ms: u64,
        #[arg(long = "duration-ms", default_value_t = 3000)]
        duration_ms: u64,
        #[arg(long = "overlay-id")]
        overlay_id: Option<String>,
        #[arg(long = "x-norm", default_value_t = 0.5)]
        x_norm: f32,
        #[arg(long = "y-norm", default_value_t = 0.8)]
        y_norm: f32,
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
        #[arg(long, default_value_t = 1.0)]
        opacity: f32,
    },
    /// Remove an overlay by ID.
    #[command(name = "remove-overlay")]
    RemoveOverlay {
        #[arg(long)]
        slug: String,
        #[arg(long = "overlay-id")]
        overlay_id: String,
    },
    /// Add a background music or SFX audio bed track.
    #[command(name = "add-audio-bed")]
    AddAudioBed {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        asset: PathBuf,
        #[arg(long)]
        label: String,
        #[arg(long = "track-id")]
        track_id: Option<String>,
        #[arg(long = "start-ms", default_value_t = 0)]
        start_ms: u64,
        #[arg(long = "duration-ms", default_value_t = 5000)]
        duration_ms: u64,
        #[arg(long = "gain-db", default_value_t = -18.0, allow_hyphen_values = true)]
        gain_db: f32,
        #[arg(long = "duck-under-voice")]
        duck_under_voice: bool,
        #[arg(long)]
        muted: bool,
    },
    /// Insert or update a caption cue on the timeline.
    Caption {
        #[arg(long)]
        slug: String,
        #[arg(long = "cue-id")]
        cue_id: String,
        #[arg(long = "start-ms")]
        start_ms: u64,
        #[arg(long = "end-ms")]
        end_ms: u64,
        #[arg(long)]
        text: String,
    },
    /// Slip a clip's source in/out window without changing its timeline duration.
    Slip {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long = "delta-ms", allow_hyphen_values = true)]
        delta_ms: i64,
    },
    /// Lock or unlock a track (`V1`, `V2`, `A1`, `A2`, `C1`).
    #[command(name = "track-lock")]
    TrackLock {
        #[arg(long)]
        slug: String,
        #[arg(long = "track-id")]
        track_id: String,
        #[arg(long, action = clap::ArgAction::Set)]
        locked: bool,
    },
    /// Set track visibility, lock, mute, or solo flags.
    #[command(name = "track-state")]
    TrackState {
        #[arg(long)]
        slug: String,
        #[arg(long = "track-id")]
        track_id: String,
        #[arg(long)]
        visible: Option<bool>,
        #[arg(long)]
        locked: Option<bool>,
        #[arg(long)]
        muted: Option<bool>,
        #[arg(long)]
        solo: Option<bool>,
    },
    /// Add or update a timeline marker at `at_ms`.
    Marker {
        #[arg(long)]
        slug: String,
        #[arg(long = "at-ms")]
        at_ms: u64,
        #[arg(long)]
        label: String,
        #[arg(long = "marker-id")]
        marker_id: Option<String>,
    },
    /// Apply an editorial camera motion preset to a clip.
    Motion {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long)]
        preset: String,
    },
    /// Replace scalar keyframes on a clip from a JSON array or JSON file.
    Keyframes {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long = "keyframes-json")]
        keyframes_json: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Set the timeline canvas resolution and frame rate.
    Canvas {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        width: u32,
        #[arg(long)]
        height: u32,
        #[arg(long)]
        fps: u32,
    },
    /// Link or unlink a clip's A/V sync group identifier.
    #[command(name = "sync-link")]
    SyncLink {
        #[arg(long)]
        slug: String,
        #[arg(long = "clip-id")]
        clip_id: String,
        #[arg(long = "link-id")]
        link_id: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    /// Stage, list, or apply AI-proposed timeline suggestion batches.
    Suggest {
        #[command(subcommand)]
        action: TimelineSuggestAction,
    },
    /// Cut the transcript's rough-cut candidates out of the recording on V1 as one undo step.
    /// The recording file is never changed. Captions and markers follow the cut.
    #[command(name = "apply-cuts")]
    ApplyCuts {
        #[arg(long)]
        slug: String,
        /// The recording to cut. Default: the only file on V1. Added to V1 when missing.
        #[arg(long)]
        input: Option<PathBuf>,
        /// Comma list of long-silence, filler-word, repeated-take (default: all three).
        #[arg(long)]
        reasons: Option<String>,
        /// Alternate kept spans between 1.0 and S (`1.1`) or between A and B (`1.0-1.2`).
        #[arg(long = "punch-in")]
        punch_in: Option<String>,
        /// Report what would change without saving.
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Undo the latest timeline revision.
    Undo {
        #[arg(long)]
        slug: String,
    },
    /// Redo a previously undone timeline revision.
    Redo {
        #[arg(long)]
        slug: String,
    },
    /// Render the project timeline to MP4/WAV with optional burned-in ASS captions.
    Render {
        #[arg(long)]
        slug: String,
        #[arg(long, default_value = "youtube-1080p-fast")]
        preset: String,
        #[arg(long)]
        nvenc: bool,
        #[arg(long = "burn-captions")]
        burn_captions: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
}

impl TimelineAction {
    pub(crate) fn failure_context(&self) -> (&'static str, Option<&str>) {
        match self {
            Self::Show { slug } => ("show", Some(slug.as_str())),
            Self::AddClip { slug, .. } => ("add-clip", Some(slug.as_str())),
            Self::Split { slug, .. } => ("split", Some(slug.as_str())),
            Self::Trim { slug, .. } => ("trim", Some(slug.as_str())),
            Self::Reorder { slug, .. } => ("reorder", Some(slug.as_str())),
            Self::Delete { slug, .. } => ("delete", Some(slug.as_str())),
            Self::Transition { slug, .. } => ("transition", Some(slug.as_str())),
            Self::Color { slug, .. } => ("color", Some(slug.as_str())),
            Self::Transform { slug, .. } => ("transform", Some(slug.as_str())),
            Self::Audio { slug, .. } => ("audio", Some(slug.as_str())),
            Self::AddOverlay { slug, .. } => ("add-overlay", Some(slug.as_str())),
            Self::RemoveOverlay { slug, .. } => ("remove-overlay", Some(slug.as_str())),
            Self::AddAudioBed { slug, .. } => ("add-audio-bed", Some(slug.as_str())),
            Self::Caption { slug, .. } => ("caption", Some(slug.as_str())),
            Self::Slip { slug, .. } => ("slip", Some(slug.as_str())),
            Self::TrackLock { slug, .. } => ("track-lock", Some(slug.as_str())),
            Self::TrackState { slug, .. } => ("track-state", Some(slug.as_str())),
            Self::Marker { slug, .. } => ("marker", Some(slug.as_str())),
            Self::Motion { slug, .. } => ("motion", Some(slug.as_str())),
            Self::Keyframes { slug, .. } => ("keyframes", Some(slug.as_str())),
            Self::Canvas { slug, .. } => ("canvas", Some(slug.as_str())),
            Self::SyncLink { slug, .. } => ("sync-link", Some(slug.as_str())),
            Self::Suggest { .. } => ("suggest", None),
            Self::ApplyCuts { slug, .. } => ("apply-cuts", Some(slug.as_str())),
            Self::Undo { slug } => ("undo", Some(slug.as_str())),
            Self::Redo { slug } => ("redo", Some(slug.as_str())),
            Self::Render { slug, .. } => ("render", Some(slug.as_str())),
        }
    }
}

#[derive(Subcommand)]
pub enum TimelineSuggestAction {
    /// Stage a suggestion batch JSON file under `work/suggestions/`.
    Stage {
        #[arg(long)]
        slug: String,
        #[arg(long = "ops-json")]
        ops_json: String,
        #[arg(long, default_value = "CLI")]
        author: String,
        #[arg(long, default_value = "Suggested timeline edits")]
        summary: String,
        #[arg(long = "batch-id")]
        batch_id: Option<String>,
    },
    /// List pending suggestion batches for a project.
    List {
        #[arg(long)]
        slug: String,
    },
    /// Apply a staged suggestion batch atomically.
    Apply {
        #[arg(long)]
        slug: String,
        #[arg(long = "batch-id")]
        batch_id: String,
        #[arg(long = "expected-revision")]
        expected_revision: Option<u64>,
        #[arg(long)]
        expected_generation: Option<u64>,
    },
}

#[derive(Subcommand)]
pub enum EdlAction {
    /// Export Final Cut Pro XML 1.10 (`FCPXML`).
    ExportFcpxml {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Export `OpenTimelineIO` JSON.
    ExportOtio {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Export a `Kdenlive` `MLT` XML project and sibling capability fidelity report.
    ExportMlt {
        #[arg(long)]
        slug: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Export a centered 9:16 vertical short (`1080x1920`).
    #[command(name = "short-9x16")]
    Short9x16 {
        #[arg(long)]
        src: PathBuf,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        ass: Option<PathBuf>,
    },
}

pub fn handle_timeline(vault: &StudioVault, action: TimelineAction) -> Result<()> {
    match action {
        TimelineAction::ApplyCuts {
            slug,
            input,
            reasons,
            punch_in,
            dry_run,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let input = input
                .map(|p| resolve_recording(&proj_dir, &p))
                .transpose()?;
            let reasons = parse_cut_reasons(&reasons.as_deref().into_iter().collect::<Vec<_>>())
                .map_err(anyhow::Error::msg)?;
            let punch_in = punch_in
                .as_deref()
                .map(parse_punch_in)
                .transpose()
                .map_err(anyhow::Error::msg)?;
            let words_path = find_transcript_words(&proj_dir).with_context(|| {
                format!(
                    "no transcript in {}: run `clipnic transcript transcribe --slug {slug} --input FILE` first",
                    proj_dir.display()
                )
            })?;
            let words = load_transcript_words(&words_path).map_err(anyhow::Error::msg)?;
            let req = ApplyCutsRequest {
                input: input.as_deref(),
                reasons: &reasons,
                punch_in,
                dry_run,
                actor: "CLI",
            };
            let (mut report, changed) =
                apply_transcript_cuts(&proj_dir, &mut hist, &words, &words_path, &req)
                    .map_err(anyhow::Error::msg)?;
            let mut gui_live = false;
            if changed {
                hist.save_atomic(&proj_dir)?;
                gui_live = try_ipc_notify(
                    vault,
                    IpcRequest::TimelineUpdated {
                        slug,
                        revision: hist.current.revision,
                    },
                )
                .0;
            }
            if let Some(obj) = report.as_object_mut() {
                obj.insert("generation".to_owned(), serde_json::json!(hist.generation));
                obj.insert("gui_live".to_owned(), serde_json::json!(gui_live));
            }
            emit_json(&report)
        }
        TimelineAction::Show { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (_proj_dir, hist) = load_project_timeline(vault, &slug)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": hist.current.revision,
                "generation": hist.generation,
                "can_undo": hist.can_undo(),
                "can_redo": hist.can_redo(),
                "total_duration_ms": hist.current.timeline.total_duration_ms(),
                "timeline": hist.current.timeline,
            }))
        }
        TimelineAction::AddClip {
            slug,
            asset,
            label,
            duration_ms,
            insert_at,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let probe_path = resolve_project_asset_for_probe(&proj_dir, &asset)?;
            let resolved_dur = duration_ms.unwrap_or_else(|| {
                if probe_path.is_file() {
                    vh_media::probe_duration_ms(&probe_path).unwrap_or(5_000)
                } else {
                    5_000
                }
            });
            let rev = hist.apply_ops(
                "CLI",
                &format!("Add clip '{label}' ({resolved_dur}ms)"),
                &[TimelineOp::AddClip {
                    asset_path: asset,
                    label: label.clone(),
                    duration_ms: resolved_dur,
                    insert_at,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            let added_id = hist
                .current
                .timeline
                .video_clips
                .iter()
                .rev()
                .find(|c| c.label == label)
                .map(|c| c.clip_id.clone());
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "clip_id": added_id,
                "clip_count": hist.current.timeline.video_clips.len(),
                "total_duration_ms": hist.current.timeline.total_duration_ms(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Split { slug, at_ms } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Split timeline at {at_ms}ms"),
                &[TimelineOp::SplitAt { timeline_ms: at_ms }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "clip_count": hist.current.timeline.video_clips.len(),
                "total_duration_ms": hist.current.timeline.total_duration_ms(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Trim {
            slug,
            clip_id,
            in_ms,
            out_ms,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Trim clip {clip_id} to {in_ms}..{out_ms}ms"),
                &[TimelineOp::TrimClip {
                    clip_id,
                    source_in_ms: in_ms,
                    source_out_ms: out_ms,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "total_duration_ms": hist.current.timeline.total_duration_ms(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Reorder {
            slug,
            from_idx,
            to_idx,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Reorder clip {from_idx} -> {to_idx}"),
                &[TimelineOp::ReorderClip { from_idx, to_idx }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "clip_count": hist.current.timeline.video_clips.len(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Delete {
            slug,
            clip_id,
            ripple,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Delete clip {clip_id} (ripple={ripple})"),
                &[TimelineOp::DeleteClip {
                    clip_id: clip_id.clone(),
                    ripple,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "deleted_clip_id": clip_id,
                "clip_count": hist.current.timeline.video_clips.len(),
                "total_duration_ms": hist.current.timeline.total_duration_ms(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Transition {
            slug,
            clip_id,
            kind,
            ms,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let parsed_kind = TransitionKind::parse(&kind).with_context(|| {
                format!(
                    "invalid transition kind '{kind}' (cut|fade|dissolve|wipe-left|wipe-right|slide-left|smooth-left|circle-open|fade-white|radial|diag-tl|zoom-in)"
                )
            })?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!(
                    "Set transition {} ({ms}ms) on {clip_id}",
                    parsed_kind.label()
                ),
                &[TimelineOp::SetTransition {
                    clip_id,
                    kind: parsed_kind,
                    duration_ms: ms,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "transition": parsed_kind,
                "duration_ms": ms,
                "total_duration_ms": hist.current.timeline.total_duration_ms(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Color {
            slug,
            clip_id,
            exposure,
            contrast,
            saturation,
            temperature,
            lut_path,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            if let Some(ref lut) = lut_path {
                let _ = resolve_project_asset_for_probe(&proj_dir, lut)?;
            }
            let existing = hist
                .current
                .timeline
                .video_clips
                .iter()
                .find(|c| c.clip_id == clip_id)
                .map_or_else(ClipColorGrade::default, |c| c.color.clone());
            let color = ClipColorGrade {
                exposure,
                contrast,
                saturation,
                temperature: temperature.unwrap_or(existing.temperature),
                lut_path: lut_path.or(existing.lut_path),
            };
            let rev = hist.apply_ops(
                "CLI",
                &format!("Update color grade on {clip_id}"),
                &[TimelineOp::SetColor { clip_id, color }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Transform {
            slug,
            clip_id,
            scale,
            x_offset,
            y_offset,
            rotation_deg,
            opacity,
            flip_x,
            flip_y,
            ken_burns_end_scale,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let existing = hist
                .current
                .timeline
                .video_clips
                .iter()
                .find(|c| c.clip_id == clip_id)
                .map_or_else(ClipTransform::default, |c| c.transform.clone());
            let transform = ClipTransform {
                scale: scale.unwrap_or(existing.scale),
                x_offset: x_offset.unwrap_or(existing.x_offset),
                y_offset: y_offset.unwrap_or(existing.y_offset),
                ken_burns_end_scale: ken_burns_end_scale.or(existing.ken_burns_end_scale),
                flip_x: flip_x.unwrap_or(existing.flip_x),
                flip_y: flip_y.unwrap_or(existing.flip_y),
                rotation_deg: rotation_deg.unwrap_or(existing.rotation_deg),
                opacity: opacity.unwrap_or(existing.opacity),
                crop: existing.crop,
                motion_preset: existing.motion_preset,
            };
            let rev = hist.apply_ops(
                "CLI",
                &format!("Update transform on {clip_id}"),
                &[TimelineOp::SetTransform {
                    clip_id,
                    transform: transform.clone(),
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "transform": transform,
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Audio {
            slug,
            clip_id,
            speed,
            gain_db,
            fade_in_ms,
            fade_out_ms,
            muted,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Update audio on {clip_id}"),
                &[TimelineOp::SetAudio {
                    clip_id,
                    speed,
                    gain_db,
                    fade_in_ms,
                    fade_out_ms,
                    muted,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "total_duration_ms": hist.current.timeline.total_duration_ms(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::AddOverlay {
            slug,
            kind,
            source_or_text,
            start_ms,
            duration_ms,
            overlay_id,
            x_norm,
            y_norm,
            scale,
            opacity,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let parsed_kind = parse_overlay_kind(&kind)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            if matches!(parsed_kind, OverlayKind::Image | OverlayKind::VideoPip) {
                let _ = resolve_project_asset_for_probe(&proj_dir, Path::new(&source_or_text))?;
            }
            let overlay = OverlayClip {
                overlay_id: overlay_id
                    .unwrap_or_else(|| format!("ov-{}", ClientRequestId::generate().as_str())),
                kind: parsed_kind,
                source_or_text,
                start_ms,
                duration_ms,
                x_norm,
                y_norm,
                scale,
                opacity,
            };
            let rev = hist.apply_ops(
                "CLI",
                &format!("Add overlay {}", overlay.overlay_id),
                &[TimelineOp::AddOverlay {
                    overlay: overlay.clone(),
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "overlay": overlay,
                "overlay_count": hist.current.timeline.overlays.len(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::RemoveOverlay { slug, overlay_id } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Remove overlay {overlay_id}"),
                &[TimelineOp::RemoveOverlay {
                    overlay_id: overlay_id.clone(),
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "removed_overlay_id": overlay_id,
                "overlay_count": hist.current.timeline.overlays.len(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::AddAudioBed {
            slug,
            asset,
            label,
            track_id,
            start_ms,
            duration_ms,
            gain_db,
            duck_under_voice,
            muted,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let _ = resolve_project_asset_for_probe(&proj_dir, &asset)?;
            let track = AudioTrackClip {
                track_id: track_id
                    .unwrap_or_else(|| format!("bed-{}", ClientRequestId::generate().as_str())),
                asset_path: asset,
                label,
                start_ms,
                duration_ms,
                gain_db,
                duck_under_voice,
                muted,
            };
            let rev = hist.apply_ops(
                "CLI",
                &format!("Add audio bed {}", track.track_id),
                &[TimelineOp::AddAudioBed {
                    track: track.clone(),
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "track": track,
                "audio_track_count": hist.current.timeline.audio_tracks.len(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Caption {
            slug,
            cue_id,
            start_ms,
            end_ms,
            text,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Update caption cue {cue_id}"),
                &[TimelineOp::UpdateCaption {
                    cue_id: cue_id.clone(),
                    start_ms,
                    end_ms,
                    text,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "cue_id": cue_id,
                "caption_count": hist.current.timeline.captions.len(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Slip {
            slug,
            clip_id,
            delta_ms,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let source_total_ms = hist
                .current
                .timeline
                .video_clips
                .iter()
                .find(|c| c.clip_id == clip_id)
                .and_then(|c| resolve_project_asset_for_probe(&proj_dir, &c.asset_path).ok())
                .filter(|p| p.is_file())
                .and_then(|p| vh_media::probe_duration_ms(&p).ok());
            let rev = hist.apply_ops(
                "CLI",
                &format!("Slip clip {clip_id} by {delta_ms}ms"),
                &[TimelineOp::SlipClip {
                    clip_id: clip_id.clone(),
                    delta_source_ms: delta_ms,
                    source_total_ms,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            let updated = hist
                .current
                .timeline
                .video_clips
                .iter()
                .find(|c| c.clip_id == clip_id);
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "clip_id": clip_id,
                "source_in_ms": updated.map(|c| c.source_in_ms),
                "source_out_ms": updated.map(|c| c.source_out_ms),
                "total_duration_ms": hist.current.timeline.total_duration_ms(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::TrackLock {
            slug,
            track_id,
            locked,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Set track {track_id} locked={locked}"),
                &[TimelineOp::SetTrackLock {
                    track_id: track_id.clone(),
                    locked,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "track_id": track_id,
                "locked": locked,
                "gui_live": gui_live,
            }))
        }
        TimelineAction::TrackState {
            slug,
            track_id,
            visible,
            locked,
            muted,
            solo,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Update track state {track_id}"),
                &[TimelineOp::SetTrackState {
                    track_id: track_id.clone(),
                    visible,
                    locked,
                    muted,
                    solo,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "track_id": track_id,
                "tracks": hist.current.timeline.tracks,
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Marker {
            slug,
            at_ms,
            label,
            marker_id,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let marker = TimelineMarker {
                marker_id: marker_id
                    .unwrap_or_else(|| format!("marker-{}", ClientRequestId::generate().as_str())),
                timeline_ms: at_ms,
                label,
            };
            let rev = hist.apply_ops(
                "CLI",
                &format!("Add timeline marker '{}' at {at_ms}ms", marker.label),
                &[TimelineOp::SetMarker {
                    marker: marker.clone(),
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "marker": marker,
                "marker_count": hist.current.timeline.markers.len(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Motion {
            slug,
            clip_id,
            preset,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let parsed = MotionPreset::parse(&preset).with_context(|| {
                format!(
                    "invalid motion preset '{preset}' (none|slow-push-in|slow-pull-out|proof-punch-in|detail-glide-left|detail-glide-right|stakes-push|comprehension-hold)"
                )
            })?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Set motion preset {} on {clip_id}", parsed.label()),
                &[TimelineOp::SetMotionPreset {
                    clip_id,
                    preset: parsed,
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "preset": parsed,
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Keyframes {
            slug,
            clip_id,
            keyframes_json,
            file,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let raw = match (keyframes_json, file) {
                (Some(s), _) => s,
                (None, Some(path)) => std::fs::read_to_string(&path).with_context(|| {
                    format!("failed to read keyframes JSON at {}", path.display())
                })?,
                (None, None) => bail!("provide either --keyframes-json or --file"),
            };
            let keyframes: Vec<ClipKeyframe> =
                serde_json::from_str(&raw).context("failed to parse ClipKeyframe JSON array")?;
            let count = keyframes.len();
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Set {count} keyframes on {clip_id}"),
                &[TimelineOp::SetKeyframes { clip_id, keyframes }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "keyframe_count": count,
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Canvas {
            slug,
            width,
            height,
            fps,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Set canvas {width}x{height}@{fps}fps"),
                &[TimelineOp::SetCanvasSpec { width, height, fps }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "width": hist.current.timeline.width,
                "height": hist.current.timeline.height,
                "fps": hist.current.timeline.fps,
                "gui_live": gui_live,
            }))
        }
        TimelineAction::SyncLink {
            slug,
            clip_id,
            link_id,
            clear,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let sync_link = if clear { None } else { link_id };
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let rev = hist.apply_ops(
                "CLI",
                &format!("Update sync-link on {clip_id}"),
                &[TimelineOp::SetClipSyncLink {
                    clip_id: clip_id.clone(),
                    sync_link: sync_link.clone(),
                }],
            )?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "revision": rev,
                "generation": hist.generation,
                "clip_id": clip_id,
                "sync_link": sync_link,
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Suggest { action } => handle_timeline_suggest(vault, action),
        TimelineAction::Undo { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let undone = hist.undo().is_some();
            let mut gui_live = false;
            if undone {
                hist.save_atomic(&proj_dir)?;
                gui_live = try_ipc_notify(
                    vault,
                    IpcRequest::TimelineUpdated {
                        slug,
                        revision: hist.current.revision,
                    },
                )
                .0;
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "undone": undone,
                "revision": hist.current.revision,
                "generation": hist.generation,
                "can_undo": hist.can_undo(),
                "can_redo": hist.can_redo(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Redo { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            let redone = hist.redo().is_some();
            let mut gui_live = false;
            if redone {
                hist.save_atomic(&proj_dir)?;
                gui_live = try_ipc_notify(
                    vault,
                    IpcRequest::TimelineUpdated {
                        slug,
                        revision: hist.current.revision,
                    },
                )
                .0;
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "redone": redone,
                "revision": hist.current.revision,
                "generation": hist.generation,
                "can_undo": hist.can_undo(),
                "can_redo": hist.can_redo(),
                "gui_live": gui_live,
            }))
        }
        TimelineAction::Render {
            slug,
            preset,
            nvenc,
            burn_captions,
            out,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let parsed_preset = vh_edl::ExportPresetKind::parse(&preset).with_context(|| {
                format!(
                    "invalid export preset '{preset}' (youtube-4k-master|youtube-1080p-fast|vertical-short-9x16|audio-wav-master|resolve-fcpxml|otio-json|kdenlive-mlt)"
                )
            })?;
            let dest = confine_output_path(&out)?;
            vh_edl::check_render_destination(&dest)?;
            let (proj_dir, hist) = load_project_timeline(vault, &slug)?;
            let resolved_ass = match burn_captions {
                Some(ref p) => Some(resolve_project_asset_for_probe(&proj_dir, p)?),
                None => None,
            };
            let opts = vh_edl::ExportOptions {
                preset: parsed_preset,
                use_nvenc: nvenc,
                burn_captions_ass: resolved_ass.clone(),
            };
            let (sha, _probe) = vh_edl::compile_timeline_and_render_in_project(
                &hist.current.timeline,
                &proj_dir,
                &dest,
                &opts,
                |_| {},
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "preset": parsed_preset,
                "nvenc_used": nvenc && vh_edl::nvenc_available(),
                "burn_captions": resolved_ass,
                "sha256": sha,
                "path": dest.as_path(),
            }))
        }
    }
}

fn handle_timeline_suggest(vault: &StudioVault, action: TimelineSuggestAction) -> Result<()> {
    match action {
        TimelineSuggestAction::Stage {
            slug,
            ops_json,
            author,
            summary,
            batch_id,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let ops: Vec<TimelineOp> =
                serde_json::from_str(&ops_json).context("failed to parse TimelineOp JSON array")?;
            if ops.is_empty() {
                bail!("ops array must not be empty");
            }
            let proj_dir = vault.scaffold_project_dirs(&slug)?;
            for op in &ops {
                validate_timeline_op_paths(&proj_dir, op)?;
            }
            let sugg_dir = proj_dir.join("work").join("suggestions");
            std::fs::create_dir_all(&sugg_dir)?;
            let id = match batch_id {
                Some(raw)
                    if !raw.is_empty()
                        && raw
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) =>
                {
                    raw
                }
                Some(_) => bail!("batch_id must contain only ASCII alphanumeric, '-', or '_'"),
                None => format!("batch-{}", ulid::Ulid::new()),
            };
            let batch = TimelineSuggestionBatch {
                id: id.clone(),
                author,
                summary,
                ops,
                created_ms: jiff::Timestamp::now().as_millisecond(),
            };
            let rel = format!("work/suggestions/{id}.json");
            let dest = ConfinedPath::new(&proj_dir, Path::new(&rel))?;
            std::fs::write(dest.as_path(), serde_json::to_string_pretty(&batch)?)?;
            let (gui_live, _) = try_ipc_notify(
                vault,
                IpcRequest::SuggestionBatchPosted {
                    slug,
                    batch_id: id.clone(),
                },
            );
            emit_json(&serde_json::json!({
                "ok": true,
                "batch_id": id,
                "rel_path": rel,
                "op_count": batch.ops.len(),
                "gui_live": gui_live,
            }))
        }
        TimelineSuggestAction::List { slug } => {
            let slug = ProjectSlug::parse(&slug)?;
            let sugg_dir = vault.project_dir(&slug).join("work").join("suggestions");
            let mut batches = Vec::new();
            let dir_ok = std::fs::symlink_metadata(&sugg_dir)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_dir());
            if dir_ok {
                let mut paths: Vec<PathBuf> = std::fs::read_dir(&sugg_dir)?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        std::fs::symlink_metadata(p)
                            .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
                            && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))
                    })
                    .collect();
                paths.sort();
                for path in paths {
                    if let Some(id) = path.file_stem().and_then(|stem| stem.to_str())
                        && let Ok(batch) =
                            vh_timeline::load_suggestion_batch(&vault.project_dir(&slug), id)
                    {
                        batches.push(batch);
                    }
                }
            }
            emit_json(&serde_json::json!({
                "ok": true,
                "count": batches.len(),
                "batches": batches,
            }))
        }
        TimelineSuggestAction::Apply {
            slug,
            batch_id,
            expected_revision,
            expected_generation,
        } => {
            let slug = ProjectSlug::parse(&slug)?;
            let batch = vh_timeline::load_suggestion_batch(&vault.project_dir(&slug), &batch_id)?;
            let (proj_dir, mut hist) = load_project_timeline(vault, &slug)?;
            if expected_revision.is_some_and(|r| hist.current.revision != r)
                || expected_generation.is_some_and(|g| hist.generation != g)
            {
                bail!(
                    "revision conflict: current {}, generation {}",
                    hist.current.revision,
                    hist.generation
                );
            }
            for op in &batch.ops {
                validate_timeline_op_paths(&proj_dir, op)?;
            }
            let rev = hist.apply_suggestion_batch(&batch, None)?;
            hist.save_atomic(&proj_dir)?;
            let (gui_live, _) =
                try_ipc_notify(vault, IpcRequest::TimelineUpdated { slug, revision: rev });
            emit_json(&serde_json::json!({
                "ok": true,
                "batch_id": batch_id,
                "revision": rev,
                "generation": hist.generation,
                "gui_live": gui_live,
            }))
        }
    }
}

pub fn handle_edl(vault: &StudioVault, action: EdlAction) -> Result<()> {
    match action {
        EdlAction::ExportFcpxml { slug, out } => {
            let dest = confine_output_path(&out)?;
            vh_edl::check_render_destination(&dest)?;
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let proj = ledger.get_project(&slug)?;
            let scenes = ledger.list_scene_cards(&slug)?;
            let annotations = ledger.list_annotations(&slug)?;
            let proj_dir = vault.project_dir(&slug);
            let edl = build_project_edl(vault, &ledger, &slug)?;
            let written = vh_edl::export_fcpxml_1_10_in_project(
                &proj.title,
                &edl,
                &proj_dir,
                &scenes,
                &annotations,
                &dest,
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "format": "fcpxml-1.10",
                "path": written,
                "clip_count": edl.clips.len(),
                "scene_count": scenes.len(),
                "annotation_count": annotations.len(),
            }))
        }
        EdlAction::ExportOtio { slug, out } => {
            let dest = confine_output_path(&out)?;
            vh_edl::check_render_destination(&dest)?;
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let proj = ledger.get_project(&slug)?;
            let scenes = ledger.list_scene_cards(&slug)?;
            let proj_dir = vault.project_dir(&slug);
            let edl = build_project_edl(vault, &ledger, &slug)?;
            let written =
                vh_edl::export_otio_json_in_project(&proj.title, &edl, &proj_dir, &scenes, &dest)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "format": "otio-timeline-1",
                "path": written,
                "clip_count": edl.clips.len(),
                "scene_count": scenes.len(),
            }))
        }
        EdlAction::ExportMlt { slug, out } => {
            let dest = confine_output_path(&out)?;
            vh_edl::check_render_destination(&dest)?;
            let slug = ProjectSlug::parse(&slug)?;
            let ledger = Ledger::open(&vault.ledger_path())?;
            let proj = ledger.get_project(&slug)?;
            let scenes = ledger.list_scene_cards(&slug)?;
            let (proj_dir, hist) = load_project_timeline(vault, &slug)?;
            let written = vh_edl::export_kdenlive_mlt_in_project(
                &proj.title,
                &hist.current.timeline,
                &proj_dir,
                &scenes,
                &dest,
            )?;
            emit_json(&serde_json::json!({
                "ok": true,
                "format": "kdenlive-mlt",
                "path": written.path,
                "warning": written.warning,
                "clip_count": hist.current.timeline.video_clips.len(),
                "scene_count": scenes.len(),
            }))
        }
        EdlAction::Short9x16 {
            src,
            start,
            end,
            out,
            ass,
        } => {
            let dest = confine_output_path(&out)?;
            let (sha, _probe) =
                vh_edl::export_vertical_short_9x16(&src, start, end, ass.as_deref(), &dest)?;
            emit_json(&serde_json::json!({
                "ok": true,
                "path": dest.as_path(),
                "sha256": sha,
                "dimensions": "1080x1920",
            }))
        }
    }
}

/// Resolves a recording given on the command line. A path relative to the project folder stays
/// relative (so the timeline stays portable); otherwise it must exist from the current folder
/// and is made absolute.
pub(crate) fn resolve_recording(proj_dir: &Path, input: &Path) -> Result<PathBuf> {
    vh_media::reject_url_or_symlink(input)?;
    if input.is_relative() {
        let in_project = resolve_project_asset_for_probe(proj_dir, input);
        if in_project.as_ref().is_ok_and(|p| p.is_file()) {
            return Ok(input.to_path_buf());
        }
    }
    let abs = std::fs::canonicalize(input)
        .with_context(|| format!("recording not found: {}", input.display()))?;
    if !abs.is_file() {
        bail!("recording is not a file: {}", abs.display());
    }
    Ok(abs)
}

fn resolve_project_asset_for_probe(proj_dir: &Path, asset: &Path) -> Result<PathBuf> {
    if asset
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("path traversal ('..') is not allowed in timeline asset paths");
    }
    vh_media::reject_url_or_symlink(asset)?;
    if asset.is_relative() {
        let confined = ConfinedPath::new(proj_dir, asset)?;
        vh_media::reject_url_or_symlink(confined.as_path())?;
        // Ensure any existing intermediate directory inside project_dir is not a symlink escape.
        if let Ok(canon_root) = std::fs::canonicalize(proj_dir) {
            let mut probe = confined.as_path().to_path_buf();
            while !probe.exists() {
                let Some(parent) = probe.parent() else {
                    break;
                };
                probe = parent.to_path_buf();
            }
            if probe.exists()
                && let Ok(canon_probe) = std::fs::canonicalize(&probe)
                && !canon_probe.starts_with(&canon_root)
            {
                bail!("timeline asset resolves outside project directory");
            }
        }
        Ok(confined.as_path().to_path_buf())
    } else {
        Ok(asset.to_path_buf())
    }
}

fn validate_timeline_op_paths(proj_dir: &Path, op: &TimelineOp) -> Result<()> {
    match op {
        TimelineOp::AddClip { asset_path, .. } => {
            let _ = resolve_project_asset_for_probe(proj_dir, asset_path)?;
        }
        TimelineOp::SetColor { color, .. } => {
            if let Some(ref lut) = color.lut_path {
                let _ = resolve_project_asset_for_probe(proj_dir, lut)?;
            }
        }
        TimelineOp::AddOverlay { overlay } => {
            if matches!(overlay.kind, OverlayKind::Image | OverlayKind::VideoPip) {
                let _ = resolve_project_asset_for_probe(proj_dir, Path::new(&overlay.source_or_text))?;
            }
        }
        TimelineOp::AddAudioBed { track } => {
            let _ = resolve_project_asset_for_probe(proj_dir, &track.asset_path)?;
        }
        _ => {}
    }
    Ok(())
}

fn parse_overlay_kind(raw: &str) -> Result<OverlayKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "video-pip" | "pip" => Ok(OverlayKind::VideoPip),
        "image" => Ok(OverlayKind::Image),
        "text-title" | "title" => Ok(OverlayKind::TextTitle),
        "lower-third" => Ok(OverlayKind::LowerThird),
        other => bail!(
            "invalid overlay kind '{other}' (expected video-pip|image|text-title|lower-third)"
        ),
    }
}

pub fn load_project_timeline(
    vault: &StudioVault,
    slug: &ProjectSlug,
) -> Result<(PathBuf, TimelineHistory)> {
    let proj_dir = vault.scaffold_project_dirs(slug)?;
    let (title, seed_clips) = match Ledger::open(&vault.ledger_path()) {
        Ok(ledger) => {
            let title = ledger
                .get_project(slug)
                .map_or_else(|_| slug.as_str().to_owned(), |p| p.title);
            let mut seeds = Vec::new();
            if let Ok(arts) = ledger.list_artifacts(slug) {
                for art in arts {
                    let abs = proj_dir.join(&art.rel_path);
                    if !abs.is_file() {
                        continue;
                    }
                    let dur_ms = serde_json::from_str::<serde_json::Value>(&art.ffprobe_json)
                        .ok()
                        .and_then(|v| {
                            v.get("format")
                                .and_then(|f| f.get("duration"))
                                .and_then(serde_json::Value::as_str)
                                .and_then(|s| s.parse::<f64>().ok())
                        })
                        .map_or(5_000, |s| (s.max(0.1) * 1000.0).round() as u64);
                    seeds.push((abs, art.rel_path, dur_ms));
                }
            }
            (title, seeds)
        }
        Err(_) => (slug.as_str().to_owned(), Vec::new()),
    };
    let hist = TimelineHistory::load_or_init(&proj_dir, &title, &seed_clips)?;
    Ok((proj_dir, hist))
}

fn build_project_edl(
    vault: &StudioVault,
    ledger: &Ledger,
    slug: &ProjectSlug,
) -> Result<vh_edl::EditDecisionList> {
    let proj_dir = vault.project_dir(slug);
    let artifacts = ledger.list_artifacts(slug)?;
    let mut clips = Vec::new();
    for (idx, art) in artifacts.into_iter().enumerate() {
        let abs = proj_dir.join(&art.rel_path);
        if !abs.is_file() {
            continue;
        }
        let dur_sec = serde_json::from_str::<serde_json::Value>(&art.ffprobe_json)
            .ok()
            .and_then(|v| {
                v.get("format")
                    .and_then(|f| f.get("duration"))
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| s.parse::<f64>().ok())
            })
            .unwrap_or(5.0);
        clips.push(vh_edl::TimelineClip {
            clip_id: format!("clip-{}", idx + 1),
            source_path: abs,
            video_in_sec: 0.0,
            video_out_sec: dur_sec,
            audio_in_sec: 0.0,
            audio_out_sec: dur_sec,
            label: art.rel_path,
        });
    }
    Ok(vh_edl::EditDecisionList {
        schema_version: 1,
        clips,
        music_bed: None,
        music_duck_db: -22.0,
        overlays: Vec::new(),
        crossfade_sec: 0.0,
        transition: vh_edl::EdlTransitionKind::Cut,
    })
}

#[cfg(test)]
mod store_tests {
    use super::*;
    #[test]
    fn concurrent_markers() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = vh_vault::StudioVault::new(tmp.path().to_path_buf());
        let slug = ProjectSlug::parse("test-store").expect("slug");
        let root = vault.scaffold_project_dirs(&slug).expect("project");
        TimelineHistory::load_or_init(&root, "test", &[]).expect("init");

        let gate = std::sync::Barrier::new(8);
        let successes = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for i in 0..8u64 {
                let gate = &gate;
                let client = &vault;
                handles.push(scope.spawn(move || {
                    gate.wait();
                    let result = handle_timeline(
                        client,
                        TimelineAction::Marker {
                            slug: "test-store".into(),
                            marker_id: Some(i.to_string()),
                            at_ms: i,
                            label: i.to_string(),
                        },
                    );
                    if let Err(e) = &result {
                        assert!(e.to_string().contains("conflict"), "{e}");
                    }
                    result.is_ok()
                }));
            }
            handles
                .into_iter()
                .map(|h| usize::from(h.join().expect("worker")))
                .sum::<usize>()
        });
        assert!(successes > 0);
        let h = TimelineHistory::load_or_init(&root, "", &[]).expect("reload");
        assert_eq!(h.current.timeline.markers.len(), successes);
    }

    #[test]
    fn mismatched_suggestion() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = vh_vault::StudioVault::new(tmp.path().to_path_buf());
        let slug = ProjectSlug::parse("test-store").expect("slug");
        let root = vault.scaffold_project_dirs(&slug).expect("project");
        TimelineHistory::load_or_init(&root, "test", &[]).expect("init");

        let dir = root.join("work/suggestions");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let i = 1u64;
        let batch = TimelineSuggestionBatch {
            id: "different-id".into(),
            author: "test".into(),
            summary: "test".into(),
            created_ms: 0,
            ops: vec![TimelineOp::SetMarker {
                marker: vh_timeline::TimelineMarker {
                    marker_id: i.to_string(),
                    timeline_ms: i,
                    label: i.to_string(),
                },
            }],
        };
        std::fs::write(
            dir.join("batch-mismatch.json"),
            serde_json::to_vec(&batch).expect("json"),
        )
        .expect("write");
        assert!(
            handle_timeline_suggest(
                &vault,
                TimelineSuggestAction::Apply {
                    slug: "test-store".into(),
                    batch_id: "batch-mismatch".into(),
                    expected_revision: None,
                    expected_generation: None
                }
            )
            .is_err()
        );
        assert_eq!(
            TimelineHistory::load_or_init(&root, "", &[])
                .expect("reload")
                .current
                .revision,
            1
        );
    }
}

#[cfg(test)]
#[path = "../../vh-timeline/tests/support/large.rs"]
mod large_fixture;

#[test]
fn reads_large_timeline_after_fifty_edits() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let vault = vh_vault::StudioVault::new(tmp.path().to_path_buf());
    let slug = ProjectSlug::parse("large").expect("slug");
    let root = &vault.scaffold_project_dirs(&slug).expect("project");
    large_fixture::seed(root);
    let (_, h) = load_project_timeline(&vault, &slug).expect("load");
    assert_eq!(h.undo_count(), 50);
}
