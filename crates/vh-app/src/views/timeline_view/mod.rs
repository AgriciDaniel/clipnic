//! Mathematically honest, direct-manipulation multi-track visual filmstrip timeline:
//! - Unified vertical playhead and magnetic snap guide spanning `TIME`, `V1`, `V2`, `A1`,
//!   `SOUNDS`, `VOICE`, and `T1`
//! - Per-track `Eye`, `Lock`, `M`, `S`, and `+` header controls with solo isolation
//! - Even integer-second ruler ticks with clickable diamond markers
//! - Multi-scene switcher pills and collapsible `studio_timeline_suggest` Accept / Reject diff bar
//! - Preview mode (`Big | Small | Bars`), safe-grid, quality, move-on-screen, `Shots | Keyframes`,
//!   frame-step `-1f/+1f`, and `PipeWire` live VO `Rec` arming/capture controls.

mod controls;
pub(super) use controls::render_transport_bar;
mod lanes;
mod ruler;
mod tracks;

pub(crate) use ruler::inset_bounds_x_to_frac;
#[cfg(test)]
pub(crate) use tracks::{reset_test_built_clips, take_test_built_clips};

use crate::assets::icon_svg;
use crate::state::{InspectorTab, StudioApp};
use crate::theme::{MONO_FONT, Palette, format_ms};
use crate::views::primitives::{borderless_trigger, primary_button, subtle_button};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use vh_core::{ProjectSlug, SceneCard};
use vh_timeline::{MotionPreset, ProjectTimeline, TimelineOp, TransitionKind, VideoTrackClip};
use vh_transcript::WordStamp;

// At the right edge, available space wins over the preferred minimum width.
fn track_width(fraction: f32, minimum: f32, left: f32) -> f32 {
    fraction.max(minimum).min(1.0 - left)
}

/// Extra horizontal margin (in logical pixels) kept on each side of the timeline viewport
/// so clip edges and transition pills do not pop in while scrolling.
pub(super) const VISIBLE_MARGIN_PX: f32 = 64.0;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClipStartsKey {
    slug: Option<ProjectSlug>,
    revision: u64,
    generation: u64,
    timestamp: String,
    clip_count: usize,
    total_ms: u64,
    trim_preview: Option<(u64, u64)>,
}

impl ClipStartsKey {
    fn matches(&self, app: &StudioApp, total_ms: u64, trim_preview: Option<(u64, u64)>) -> bool {
        let rev = &app.timeline_history.current;
        self.slug == app.selected_slug
            && self.revision == rev.revision
            && self.generation == app.timeline_history.generation
            && self.timestamp == rev.timestamp
            && self.clip_count == rev.timeline.video_clips.len()
            && self.total_ms == total_ms
            && self.trim_preview == trim_preview
    }
}

/// Per-view cache of V1 clip start timestamps computed once per timeline revision.
#[derive(Debug, Default)]
pub(crate) struct TimelineLayoutCache {
    key: Option<ClipStartsKey>,
    starts: Rc<Vec<u64>>,
    #[cfg(test)]
    recompute_count: usize,
}

impl TimelineLayoutCache {
    pub(super) fn starts_for(&mut self, app: &StudioApp, total_ms: u64) -> Rc<Vec<u64>> {
        let rev = &app.timeline_history.current;
        let clips = &rev.timeline.video_clips;
        let trim_preview = app
            .active_trim
            .as_ref()
            .map(|d| (d.preview_in_ms, d.preview_out_ms));
        if self
            .key
            .as_ref()
            .is_some_and(|k| k.matches(app, total_ms, trim_preview))
        {
            return Rc::clone(&self.starts);
        }
        let starts = Rc::new(compute_clip_starts(clips));
        self.key = Some(ClipStartsKey {
            slug: app.selected_slug.clone(),
            revision: rev.revision,
            generation: app.timeline_history.generation,
            timestamp: rev.timestamp.clone(),
            clip_count: clips.len(),
            total_ms,
            trim_preview,
        });
        self.starts = Rc::clone(&starts);
        #[cfg(test)]
        {
            self.recompute_count += 1;
        }
        starts
    }

    pub(crate) fn clear(&mut self) {
        self.key = None;
    }

    #[cfg(test)]
    pub(crate) fn recompute_count(&self) -> usize {
        self.recompute_count
    }
}

/// Computes every V1 clip's timeline start timestamp in one O(n) pass, matching
/// `ProjectTimeline::clip_start_ms(i)` for every index `i`.
pub(super) fn compute_clip_starts(clips: &[VideoTrackClip]) -> Vec<u64> {
    let mut starts = Vec::with_capacity(clips.len());
    let mut cursor = 0u64;
    let mut prev_dur = 0u64;
    for (i, clip) in clips.iter().enumerate() {
        let cur_dur = clip.effective_duration_ms();
        let overlap = if i == 0
            || clip.transition_in == TransitionKind::Cut
            || clip.transition_ms == 0
        {
            0
        } else {
            clip.transition_ms.min(prev_dur / 2).min(cur_dur / 2)
        };
        let start = cursor.saturating_sub(overlap);
        starts.push(start);
        cursor = start.saturating_add(cur_dur);
        prev_dur = cur_dur;
    }
    starts
}

/// Computes `(clip_start_ms, clip_dur_ms, left_frac, width_frac)` for clip `i`
/// using precomputed `starts`.
pub(super) fn clip_visual_span(
    clips: &[VideoTrackClip],
    starts: &[u64],
    i: usize,
    dur_f: f32,
) -> (u64, u64, f32, f32) {
    let clip_start = starts[i];
    let clip_dur = clips[i].effective_duration_ms().max(250);
    let visual_end = starts
        .get(i + 1)
        .copied()
        .unwrap_or_else(|| clip_start.saturating_add(clip_dur))
        .max(clip_start.saturating_add(250));
    let visual_dur = visual_end.saturating_sub(clip_start).max(250);
    let left_frac = (clip_start as f32 / dur_f).clamp(0.0, 0.97);
    let width_frac = track_width(visual_dur as f32 / dur_f, 0.03, left_frac);
    (clip_start, clip_dur, left_frac, width_frac)
}

/// Maps the scroll viewport and zoom factor to the visible normalized `[min, max]`
/// fraction of the inset track plus `margin_px` on each side.
pub(super) fn visible_track_fraction(
    viewport_width: f32,
    zoom: f32,
    scroll_offset_x: f32,
    margin_px: f32,
) -> (f32, f32) {
    if viewport_width <= 0.0 || !viewport_width.is_finite() {
        return (0.0, 1.0);
    }
    let zoom = zoom.max(0.01);
    let content_w = viewport_width * zoom;
    let track_w = (content_w - TRACK_INSET_LEFT_PX - TRACK_INSET_RIGHT_PX).max(1.0);
    let max_scroll = (content_w - viewport_width).max(0.0);
    // GPUI horizontal scroll offset is <= 0 as the viewport moves right.
    let scroll_left = (-scroll_offset_x).clamp(0.0, max_scroll);
    let left_px = scroll_left - TRACK_INSET_LEFT_PX - margin_px;
    let right_px = scroll_left + viewport_width - TRACK_INSET_LEFT_PX + margin_px;
    let min_frac = (left_px / track_w).clamp(0.0, 1.0);
    let max_frac = (right_px / track_w).clamp(0.0, 1.0);
    (min_frac, max_frac.max(min_frac))
}

/// Returns the contiguous range of V1 clip indices whose visual span intersects
/// `[min_frac, max_frac]` in O(log n).
pub(super) fn visible_clip_range(
    clips: &[VideoTrackClip],
    starts: &[u64],
    dur_f: f32,
    min_frac: f32,
    max_frac: f32,
) -> std::ops::Range<usize> {
    let n = clips.len().min(starts.len());
    if n == 0 {
        return 0..0;
    }
    let end = starts[..n].partition_point(|&start| {
        let left_frac = (start as f32 / dur_f).clamp(0.0, 0.97);
        left_frac <= max_frac
    });
    let mut lo = 0usize;
    let mut hi = end;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let (_, _, left_frac, width_frac) = clip_visual_span(clips, starts, mid, dur_f);
        if left_frac + width_frac < min_frac {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo..end
}

/// Returns the contiguous range of cut-seam indices (`1..n`) whose clamped position
/// lies within `[min_frac, max_frac]` in O(log n).
pub(super) fn visible_seam_range(
    starts: &[u64],
    dur_f: f32,
    clamp_min: f32,
    clamp_max: f32,
    min_frac: f32,
    max_frac: f32,
) -> std::ops::Range<usize> {
    if starts.len() <= 1 {
        return 1..1;
    }
    let seams = &starts[1..];
    let lo = seams.partition_point(|&s| (s as f32 / dur_f).clamp(clamp_min, clamp_max) < min_frac);
    let hi = seams.partition_point(|&s| (s as f32 / dur_f).clamp(clamp_min, clamp_max) <= max_frac);
    (lo + 1)..(hi + 1)
}

/// Single-frame step duration in milliseconds (~30 fps).
pub const FRAME_STEP_MS: u64 = 33;

/// Built-in live-tap SFX quick cues for the `SOUNDS` lane.
pub const TAP_SFX_PRESETS: [&str; 5] = ["Whoosh", "Click", "Pop", "Riser", "Boom"];

pub(super) const TRACK_INSET_LEFT_PX: f32 = 8.0;
pub(super) const TRACK_INSET_RIGHT_PX: f32 = 12.0;
const SOUNDS_LANE_HEIGHT_PX: f32 = 36.0;

fn lane_height(app: &StudioApp) -> f32 {
    if app.studio_narrow { 36. } else { 44. }
}

fn ruler_height(narrow: bool, markers: bool) -> f32 {
    let row = if narrow { 26. } else { 30. };
    if markers { row * 2. } else { row }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackKind {
    V1,
    V2,
    A1,
    Sounds,
    Voice,
    T1,
}

impl TrackKind {
    pub const ALL: [Self; 6] = [
        Self::V1,
        Self::V2,
        Self::A1,
        Self::Sounds,
        Self::Voice,
        Self::T1,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::V1 => 0,
            Self::V2 => 1,
            Self::A1 => 2,
            Self::Sounds => 3,
            Self::Voice => 4,
            Self::T1 => 5,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::V1 => "Picture",
            Self::V2 => "Overlay",
            Self::A1 => "Sound",
            Self::Sounds => "Effects",
            Self::Voice => "Voice",
            Self::T1 => "Captions",
        }
    }

    pub const fn id_key(self) -> &'static str {
        match self {
            Self::V1 => "v1",
            Self::V2 => "v2",
            Self::A1 => "a1",
            Self::Sounds => "sounds",
            Self::Voice => "voice",
            Self::T1 => "t1",
        }
    }

    pub const fn is_audio(self) -> bool {
        matches!(self, Self::A1 | Self::Sounds | Self::Voice)
    }

    pub const fn timeline_track_id(self) -> &'static str {
        match self {
            Self::V1 => "V1",
            Self::V2 => "V2",
            Self::A1 => "A1",
            Self::Sounds => "SOUNDS",
            Self::Voice => "VOICE",
            Self::T1 => "T1",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackUiFlags {
    pub visible: bool,
    pub locked: bool,
    pub muted: bool,
    pub solo: bool,
}

impl Default for TrackUiFlags {
    fn default() -> Self {
        Self {
            visible: true,
            locked: false,
            muted: false,
            solo: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PreviewSizeMode {
    Big,
    #[default]
    Small,
    Bars,
}

impl PreviewSizeMode {
    pub const ALL: [Self; 3] = [Self::Big, Self::Small, Self::Bars];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Big => "Big",
            Self::Small => "Small",
            Self::Bars => "Bars",
        }
    }

    pub const fn v1_height_px(self, narrow: bool) -> f32 {
        match self {
            Self::Big => if narrow { 64. } else { 80. },
            Self::Small => 54.0,
            Self::Bars => 34.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PreviewQuality {
    Draft,
    #[default]
    Half,
    Full,
}

impl PreviewQuality {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Half => "Half",
            Self::Full => "Full",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Draft => Self::Half,
            Self::Half => Self::Full,
            Self::Full => Self::Draft,
        }
    }

    /// Maximum pixel width for scrubbed still preview frames extracted via `FramePreviewCache`.
    pub const fn preview_max_width(self) -> u32 {
        match self {
            Self::Draft => 640,
            Self::Half => 960,
            Self::Full => 1920,
        }
    }

    /// Streaming playback `(width, height, fps)` for `StreamPlayer`.
    pub const fn stream_dimensions_fps(self) -> (u32, u32, u32) {
        match self {
            Self::Draft => (640, 360, 15),
            Self::Half => (960, 540, 24),
            Self::Full => (1280, 720, 30),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimelineInspectorMode {
    #[default]
    Shots,
    Keyframes,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClipSubTab {
    #[default]
    Place,
    Color,
    Moves,
    Speed,
    Blend,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VoRecordState {
    #[default]
    Idle,
    Armed,
    Recording,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiTimelineMarker {
    pub id: String,
    pub ms: u64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapSfxCue {
    pub id: String,
    pub ms: u64,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceScriptBlock {
    pub id: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub text: String,
    pub is_recorded_take: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionCueNote {
    pub id: String,
    pub ms: u64,
    pub text: String,
}

/// Staged AI timeline suggestion batch displayed in the collapsible Accept / Reject diff bar.
/// Wire `StudioEvent::SuggestionBatchPosted` (or MCP `studio_timeline_suggest`) into
/// [`set_pending_suggestion_batch`] to populate this banner live.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingTimelineSuggestion {
    pub project_slug: Option<ProjectSlug>,
    pub batch_id: String,
    pub author: String,
    pub summary: String,
    pub diff_lines: Vec<String>,
    pub ops: Vec<TimelineOp>,
}

/// View-local interactive state for the Pro multi-track timeline (zero disk I/O in `render()`).
#[derive(Debug, Clone)]
pub struct TimelineUiState {
    pub tracks: [TrackUiFlags; 6],
    pub preview_size_mode: PreviewSizeMode,
    pub fit_contain: bool,
    pub safe_grid_enabled: bool,
    pub preview_quality: PreviewQuality,
    pub move_on_screen: bool,
    pub move_drag_origin: Option<(f32, f32, f32, f32)>,
    pub move_live_offset: Option<(f32, f32)>,
    pub transcript_selection: Option<(usize, u64)>,
    pub transcript_expanded: bool,
    pub inspector_mode: TimelineInspectorMode,
    pub markers: Vec<UiTimelineMarker>,
    next_marker_seq: u64,
    pub pending_suggestion: Option<PendingTimelineSuggestion>,
    pub suggestion_expanded: bool,
    pub vo_record_state: VoRecordState,
    pub vo_rec_started_ms: Option<u64>,
    pub voice_blocks: Vec<VoiceScriptBlock>,
    pub selected_cue: Option<String>,
    pub selected_voice_block_id: Option<String>,
    next_voice_seq: u64,
    pub active_scene_id: Option<String>,
    pub tap_sfx_cues: Vec<TapSfxCue>,
    next_sfx_seq: u64,
    pub caption_notes: Vec<CaptionCueNote>,
    next_caption_seq: u64,
    pub annotating: bool,
    pub show_scenes: bool,
    pub show_live: bool,
    pub transcript_panel: bool,
    pub shot_more: bool,
    pub clip_section: Option<&'static str>,
}

impl Default for TimelineUiState {
    fn default() -> Self {
        Self {
            tracks: [TrackUiFlags::default(); 6],
            preview_size_mode: PreviewSizeMode::Big,
            fit_contain: true,
            safe_grid_enabled: false,
            preview_quality: PreviewQuality::Half,
            move_on_screen: false,
            move_drag_origin: None,
            move_live_offset: None,
            transcript_selection: None,
            transcript_expanded: false,
            inspector_mode: TimelineInspectorMode::Shots,
            markers: Vec::new(),
            next_marker_seq: 1,
            pending_suggestion: None,
            suggestion_expanded: true,
            vo_record_state: VoRecordState::Idle,
            vo_rec_started_ms: None,
            voice_blocks: Vec::new(),
            selected_cue: None,
            selected_voice_block_id: None,
            next_voice_seq: 1,
            active_scene_id: None,
            tap_sfx_cues: Vec::new(),
            next_sfx_seq: 1,
            caption_notes: Vec::new(),
            next_caption_seq: 1,
            annotating: false,
            show_scenes: false,
            show_live: false,
            transcript_panel: false,
            shot_more: false,
            clip_section: None,
        }
    }
}

impl TimelineUiState {
    pub const fn track_flags(&self, track: TrackKind) -> TrackUiFlags {
        self.tracks[track.index()]
    }

    #[cfg(test)]
    pub fn toggle_track_visible(&mut self, track: TrackKind) -> bool {
        let flags = &mut self.tracks[track.index()];
        flags.visible = !flags.visible;
        flags.visible
    }

    #[cfg(test)]
    pub fn toggle_track_lock(&mut self, track: TrackKind) -> bool {
        let flags = &mut self.tracks[track.index()];
        flags.locked = !flags.locked;
        flags.locked
    }

    #[cfg(test)]
    pub fn toggle_track_mute(&mut self, track: TrackKind) -> bool {
        let flags = &mut self.tracks[track.index()];
        flags.muted = !flags.muted;
        flags.muted
    }

    #[cfg(test)]
    pub fn toggle_track_solo(&mut self, track: TrackKind) -> bool {
        let flags = &mut self.tracks[track.index()];
        flags.solo = !flags.solo;
        flags.solo
    }

    /// Synchronizes track header flags from the persisted `ProjectTimeline.tracks` model
    /// so playback, timeline lanes, and export all share one source of truth.
    pub fn sync_from_timeline(&mut self, timeline: &ProjectTimeline) {
        for track in TrackKind::ALL {
            let id = track.timeline_track_id();
            let flags = &mut self.tracks[track.index()];
            let has_explicit = timeline
                .tracks
                .iter()
                .any(|t| t.track_id.eq_ignore_ascii_case(id));
            let effective_id = if !has_explicit && track == TrackKind::Sounds {
                "A2"
            } else {
                id
            };
            flags.visible = timeline.is_track_visible(effective_id);
            flags.locked = timeline.is_track_locked(effective_id);
            flags.muted = timeline.is_track_muted(effective_id);
            flags.solo = timeline.is_track_solo(effective_id);
        }
    }

    pub fn any_audio_solo(&self) -> bool {
        TrackKind::ALL
            .iter()
            .copied()
            .any(|t| t.is_audio() && self.tracks[t.index()].solo)
    }

    /// Returns `true` when `track` is explicitly muted or auto-dimmed because another audio track is soloed.
    pub fn is_track_effectively_muted(&self, track: TrackKind) -> bool {
        let flags = self.track_flags(track);
        if flags.muted {
            return true;
        }
        track.is_audio() && self.any_audio_solo() && !flags.solo
    }

    /// Visual opacity multiplier for a track lane (`0.35` hidden, `0.50` muted/dimmed, `1.0` active).
    pub fn track_lane_opacity(&self, track: TrackKind) -> f32 {
        let flags = self.track_flags(track);
        if !flags.visible {
            0.35
        } else if self.is_track_effectively_muted(track) {
            0.50
        } else {
            1.0
        }
    }

    pub fn add_marker_at(&mut self, ms: u64, label: Option<String>) -> UiTimelineMarker {
        let seq = self.next_marker_seq;
        self.next_marker_seq = self.next_marker_seq.saturating_add(1);
        let mk = UiTimelineMarker {
            id: format!("ui-mk-{seq}"),
            ms,
            label: label.unwrap_or_else(|| format!("M{seq}")),
        };
        self.markers.push(mk.clone());
        self.markers.sort_by_key(|m| m.ms);
        mk
    }

    pub fn remove_marker(&mut self, id: &str) -> bool {
        let before = self.markers.len();
        self.markers.retain(|m| m.id != id);
        self.markers.len() != before
    }

    pub fn add_tap_sfx_cue(&mut self, kind: &str, ms: u64) -> TapSfxCue {
        let seq = self.next_sfx_seq;
        self.next_sfx_seq = self.next_sfx_seq.saturating_add(1);
        let cue = TapSfxCue {
            id: format!("sfx-cue-{seq}"),
            ms,
            kind: kind.to_owned(),
        };
        self.tap_sfx_cues.push(cue.clone());
        self.tap_sfx_cues.sort_by_key(|c| c.ms);
        cue
    }

    pub fn remove_tap_sfx_cue(&mut self, id: &str) -> bool {
        let before = self.tap_sfx_cues.len();
        self.tap_sfx_cues.retain(|c| c.id != id);
        self.tap_sfx_cues.len() != before
    }

    pub fn add_voice_block_at(
        &mut self,
        start_ms: u64,
        duration_ms: u64,
        text: Option<String>,
        is_recorded_take: bool,
    ) -> VoiceScriptBlock {
        let seq = self.next_voice_seq;
        self.next_voice_seq = self.next_voice_seq.saturating_add(1);
        let label = text.unwrap_or_else(|| {
            if is_recorded_take {
                format!("VO Take {seq} @ {}", format_ms(start_ms))
            } else {
                format!("Line {seq} @ {}", format_ms(start_ms))
            }
        });
        let block = VoiceScriptBlock {
            id: format!("vo-line-{seq}"),
            start_ms,
            duration_ms: duration_ms.max(800),
            text: label,
            is_recorded_take,
        };
        self.selected_voice_block_id = Some(block.id.clone());
        self.voice_blocks.push(block.clone());
        self.voice_blocks.sort_by_key(|b| b.start_ms);
        block
    }

    pub fn remove_voice_block(&mut self, id: &str) -> bool {
        let before = self.voice_blocks.len();
        self.voice_blocks.retain(|b| b.id != id);
        if self.selected_voice_block_id.as_deref() == Some(id) {
            self.selected_voice_block_id = None;
        }
        self.voice_blocks.len() != before
    }

    pub fn add_caption_note_at(&mut self, ms: u64, text: Option<String>) -> CaptionCueNote {
        let seq = self.next_caption_seq;
        self.next_caption_seq = self.next_caption_seq.saturating_add(1);
        let note = CaptionCueNote {
            id: format!("cap-note-{seq}"),
            ms,
            text: text.unwrap_or_else(|| format!("Caption {seq} @ {}", format_ms(ms))),
        };
        self.caption_notes.push(note.clone());
        self.caption_notes.sort_by_key(|n| n.ms);
        note
    }

    pub fn remove_caption_note(&mut self, id: &str) -> bool {
        let before = self.caption_notes.len();
        self.caption_notes.retain(|n| n.id != id);
        self.caption_notes.len() != before
    }

    /// Cycles `PipeWire` VO state `Idle -> Armed -> Recording -> Idle`, appending a take block on stop.
    pub fn cycle_vo_record_state(
        &mut self,
        playhead_ms: u64,
    ) -> (VoRecordState, Option<VoiceScriptBlock>) {
        match self.vo_record_state {
            VoRecordState::Idle => {
                self.vo_record_state = VoRecordState::Armed;
                self.vo_rec_started_ms = None;
                (VoRecordState::Armed, None)
            }
            VoRecordState::Armed => {
                self.vo_record_state = VoRecordState::Recording;
                self.vo_rec_started_ms = Some(playhead_ms);
                (VoRecordState::Recording, None)
            }
            VoRecordState::Recording => {
                self.vo_record_state = VoRecordState::Idle;
                let start = self.vo_rec_started_ms.take().unwrap_or(playhead_ms);
                let dur = playhead_ms.saturating_sub(start).max(2_000);
                let take = self.add_voice_block_at(start, dur, None, true);
                (VoRecordState::Idle, Some(take))
            }
        }
    }

    pub fn stage_suggestion_batch(&mut self, batch: PendingTimelineSuggestion) {
        self.pending_suggestion = Some(batch);
        self.suggestion_expanded = true;
    }

    pub fn reject_suggestion_batch(&mut self) -> Option<PendingTimelineSuggestion> {
        self.pending_suggestion.take()
    }

    pub fn take_suggestion_batch_for_accept(&mut self) -> Option<PendingTimelineSuggestion> {
        self.pending_suggestion.take()
    }

    pub fn toggle_suggestion_expanded(&mut self) -> bool {
        self.suggestion_expanded = !self.suggestion_expanded;
        self.suggestion_expanded
    }
}

#[derive(Debug, Default)]
struct TimelineUiStore {
    #[cfg(test)]
    active_slug: Option<String>,
    by_project: HashMap<String, TimelineUiState>,
}

impl TimelineUiStore {
    #[cfg(test)]
    fn set_active_project(&mut self, slug: Option<&str>) {
        self.active_slug = slug.map(ToOwned::to_owned);
    }

    #[cfg(test)]
    fn read_active(&self) -> TimelineUiState {
        let key = self.active_slug.as_deref().unwrap_or("_default");
        self.read_for(key)
    }

    #[cfg(test)]
    fn update_active<R>(&mut self, f: impl FnOnce(&mut TimelineUiState) -> R) -> R {
        let key = self
            .active_slug
            .as_deref()
            .unwrap_or("_default")
            .to_owned();
        self.update_for(&key, f)
    }

    fn read_for(&self, key: &str) -> TimelineUiState {
        self.by_project.get(key).cloned().unwrap_or_default()
    }

    fn update_for<R>(&mut self, key: &str, f: impl FnOnce(&mut TimelineUiState) -> R) -> R {
        let entry = self.by_project.entry(key.to_owned()).or_default();
        f(entry)
    }

    fn stage_suggestion_batch_for(
        &mut self,
        fallback_key: &str,
        batch: PendingTimelineSuggestion,
    ) {
        let key = batch
            .project_slug
            .as_ref()
            .map_or_else(|| fallback_key.to_owned(), |s| s.as_str().to_owned());
        self.by_project
            .entry(key)
            .or_default()
            .stage_suggestion_batch(batch);
    }

    #[cfg(test)]
    fn stage_suggestion_batch(&mut self, batch: PendingTimelineSuggestion) {
        let fallback = self
            .active_slug
            .as_deref()
            .unwrap_or("_default")
            .to_owned();
        self.stage_suggestion_batch_for(&fallback, batch);
    }
}

static TIMELINE_UI_STATE: OnceLock<Mutex<TimelineUiStore>> = OnceLock::new();

std::thread_local! {
    static ACTIVE_TIMELINE_SLUG: std::cell::RefCell<String> =
        std::cell::RefCell::new("_default".to_owned());
}

fn current_active_slug() -> String {
    ACTIVE_TIMELINE_SLUG.with(|slot| slot.borrow().clone())
}

fn ui_state_lock() -> &'static Mutex<TimelineUiStore> {
    TIMELINE_UI_STATE.get_or_init(|| Mutex::new(TimelineUiStore::default()))
}

/// Switches the active project scope for view-local timeline state (`markers`, `voice_blocks`,
/// `tap_sfx_cues`, `caption_notes`, track flags, staged suggestions, and `active_scene_id`).
pub fn set_active_timeline_project(slug: Option<&str>) {
    ACTIVE_TIMELINE_SLUG.with(|slot| {
        slug.unwrap_or("_default").clone_into(&mut slot.borrow_mut());
    });
}

/// Returns a cloned snapshot of the canonical Studio Edit timeline/preview UI state
/// for the currently active project.
pub fn read_ui_state() -> TimelineUiState {
    let key = current_active_slug();
    let guard = ui_state_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.read_for(&key)
}

/// Mutates the canonical Studio Edit timeline/preview UI state for the currently active project,
/// keeping preview canvas, clip inspector, and timeline controls in sync without cross-project bleed.
pub fn update_ui_state<R>(f: impl FnOnce(&mut TimelineUiState) -> R) -> R {
    let key = current_active_slug();
    let mut guard = ui_state_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.update_for(&key, f)
}

/// Synchronizes the active project's view-local track header flags from `ProjectTimeline.tracks`.
pub fn sync_ui_track_flags_from_timeline(timeline: &ProjectTimeline) {
    update_ui_state(|ui| ui.sync_from_timeline(timeline));
}

/// Stages a `studio_timeline_suggest` batch into its project-scoped Accept / Reject diff banner.
pub fn set_pending_suggestion_batch(batch: PendingTimelineSuggestion) {
    let fallback = current_active_slug();
    let mut guard = ui_state_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.stage_suggestion_batch_for(&fallback, batch);
}

/// Clears any staged timeline suggestion batch from the Accept / Reject diff banner.
#[cfg(test)]
pub fn clear_pending_suggestion_batch() {
    update_ui_state(|ui| {
        ui.pending_suggestion = None;
    });
}

/// Steps `current_ms` by `delta_frames` (33ms per frame), clamped to `[0, total_ms]`.
pub fn step_frame_ms(current_ms: u64, delta_frames: i64, total_ms: u64) -> u64 {
    let delta_ms = delta_frames.saturating_mul(FRAME_STEP_MS.cast_signed());
    if delta_ms >= 0 {
        current_ms
            .saturating_add(delta_ms.cast_unsigned())
            .min(total_ms)
    } else {
        current_ms.saturating_sub(delta_ms.unsigned_abs())
    }
}

/// Counts real keyframes and animated clip properties (motion presets and Ken Burns targets)
/// across all clips on the timeline.
pub fn count_timeline_keyframes(timeline: &ProjectTimeline) -> usize {
    timeline
        .video_clips
        .iter()
        .map(|clip| {
            let explicit = clip.keyframes.len();
            let motion_anim = usize::from(clip.transform.motion_preset != MotionPreset::None);
            let ken_burns = usize::from(clip.transform.ken_burns_end_scale.is_some());
            explicit + motion_anim + ken_burns
        })
        .sum()
}

/// Resolves the active scene index from playhead position first, falling back to `selected_id`.
pub fn active_scene_index(
    scenes: &[SceneCard],
    playhead_ms: u64,
    selected_id: Option<&str>,
) -> Option<usize> {
    if scenes.is_empty() {
        return None;
    }
    if let Some(idx) = scenes.iter().position(|sc| {
        let end = sc.start_ms.saturating_add(sc.duration_ms.max(1));
        playhead_ms >= sc.start_ms && playhead_ms < end
    }) {
        return Some(idx);
    }
    if let Some(sel) = selected_id
        && let Some(idx) = scenes.iter().position(|sc| sc.scene_id == sel)
    {
        return Some(idx);
    }
    Some(0)
}

/// Builds chronological line-by-line `VOICE` script blocks by merging explicit custom blocks
/// with grouped transcript phrases or scene summaries when no custom script blocks are present.
pub fn build_voice_script_blocks(
    scenes: &[SceneCard],
    transcript_words: &[WordStamp],
    custom_blocks: &[VoiceScriptBlock],
    total_ms: u64,
) -> Vec<VoiceScriptBlock> {
    let mut blocks = custom_blocks.to_vec();
    if blocks.is_empty() {
        if !transcript_words.is_empty() {
            let mut phrase_words: Vec<&str> = Vec::new();
            let mut phrase_start_ms = 0u64;
            let mut phrase_end_ms = 0u64;
            let mut last_end_sec = 0.0_f64;
            let mut seq = 1u64;

            for word in transcript_words {
                let start_ms = (word.start_sec.max(0.0) * 1000.0).round() as u64;
                let end_ms = (word.end_sec.max(word.start_sec) * 1000.0).round() as u64;
                let gap_sec = word.start_sec - last_end_sec;
                let should_flush = !phrase_words.is_empty()
                    && (phrase_words.len() >= 7 || gap_sec > 0.65);

                if should_flush {
                    let dur = phrase_end_ms.saturating_sub(phrase_start_ms).max(800);
                    blocks.push(VoiceScriptBlock {
                        id: format!("vo-tr-{seq}"),
                        start_ms: phrase_start_ms.min(total_ms),
                        duration_ms: dur,
                        text: phrase_words.join(" "),
                        is_recorded_take: false,
                    });
                    seq = seq.saturating_add(1);
                    phrase_words.clear();
                }

                if phrase_words.is_empty() {
                    phrase_start_ms = start_ms;
                }
                phrase_words.push(word.word.as_str());
                phrase_end_ms = end_ms.max(start_ms.saturating_add(300));
                last_end_sec = word.end_sec.max(word.start_sec);
            }

            if !phrase_words.is_empty() {
                let dur = phrase_end_ms.saturating_sub(phrase_start_ms).max(800);
                blocks.push(VoiceScriptBlock {
                    id: format!("vo-tr-{seq}"),
                    start_ms: phrase_start_ms.min(total_ms),
                    duration_ms: dur,
                    text: phrase_words.join(" "),
                    is_recorded_take: false,
                });
            }
        } else if !scenes.is_empty() {
            for (idx, sc) in scenes.iter().enumerate() {
                let text = if sc.summary.trim().is_empty() {
                    sc.title.clone()
                } else {
                    sc.summary.clone()
                };
                blocks.push(VoiceScriptBlock {
                    id: format!("vo-sc-{idx}"),
                    start_ms: sc.start_ms.min(total_ms),
                    duration_ms: sc.duration_ms.max(1_000),
                    text,
                    is_recorded_take: false,
                });
            }
        }
    }
    blocks.sort_by_key(|b| b.start_ms);
    blocks
}

/// Scene summaries are suggestions, not recorded voice or captions.
pub fn shown_lanes(app: &StudioApp, ui: &TimelineUiState) -> [bool; 6] {
    let timeline = &app.timeline_history.current.timeline;
    [
        true,
        !timeline.overlays.is_empty(),
        true,
        !timeline.audio_tracks.is_empty() || !ui.tap_sfx_cues.is_empty(),
        ui.vo_record_state != VoRecordState::Idle || !ui.voice_blocks.is_empty(),
        !timeline.captions.is_empty()
            || !ui.caption_notes.is_empty()
            || !app.transcript_words.is_empty()
            || !app.annotations.is_empty(),
    ]
}

fn timeline_viewport_width(app: &StudioApp, window: &Window) -> f32 {
    let measured = f32::from(app.timeline_scroll_handle.bounds().size.width);
    if measured > 0.0 && measured.is_finite() {
        return measured;
    }
    let main_w = f32::from(window.viewport_size().width)
        - app.visible_sidebar_width()
        - if app.inspector_open && !app.fullscreen_preview {
            app.inspector_width
        } else {
            0.0
        };
    let header_w = if app.studio_narrow { 92.0 } else { 108.0 };
    (main_w - 24.0 - header_w).max(0.0)
}

pub fn render_filmstrip_timeline(
    app: &StudioApp,
    window: &mut Window,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let timeline = &app.timeline_history.current.timeline;
    let total_ms = app.effective_total_duration_ms();
    let dur_f = (total_ms.max(1)) as f32;
    let clip_starts = app.timeline_layout_cache.borrow_mut().starts_for(app, total_ms);
    let viewport_w = timeline_viewport_width(app, window);
    let track_width_px = if viewport_w > 0.0 {
        (viewport_w * app.timeline_zoom.max(0.01) - TRACK_INSET_LEFT_PX - TRACK_INSET_RIGHT_PX)
            .max(1.0)
    } else {
        let measured = f32::from(app.timeline_bounds.get().size.width);
        if measured > 0.0 { measured } else { 480.0 }
    };
    let (vis_min_frac, vis_max_frac) = visible_track_fraction(
        viewport_w,
        app.timeline_zoom,
        f32::from(app.timeline_scroll_handle.offset().x),
        VISIBLE_MARGIN_PX,
    );
    let playhead_frac = (app.playhead_ms as f32 / dur_f).clamp(0.0, 1.0);
    let v1_locked = timeline.is_track_locked("V1");
    set_active_timeline_project(app.selected_slug.as_ref().map(ProjectSlug::as_str));
    let ui = read_ui_state();
    let v1_height = ui.preview_size_mode.v1_height_px(app.studio_narrow);
    let shown = shown_lanes(app, &ui);
    let ruler_h = ruler_height(
        app.studio_narrow,
        !ui.markers.is_empty() || !timeline.markers.is_empty(),
    );

    div()
        .v_flex()
        .flex_shrink_0()
        .when((app.timeline_dock_height - 226.).abs() > 0.5, |el| {
            el.min_h(px(app.timeline_dock_height))
        })
        .bg(p.surface)
        .overflow_hidden()
        // Top vertical resize handle for the timeline dock
        .child(
            div()
                .id("tl-dock-resize")
                .w_full()
                .h(px(5.0))
                .cursor_row_resize()
                .bg(transparent_black())
                .hover(move |s| s.bg(p.hairline_strong))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _w, cx| {
                        this.timeline_resizing = true;
                        cx.notify();
                    }),
                ),
        )
        .child(
            div()
                .px(px(12.0))
                .pb(px(if app.studio_narrow { 8. } else { 12. }))
                .v_flex()
                .when_some(app.timeline_warning.clone(), |col, message| {
                    col.child(
                        div()
                            .h_flex()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .text_color(p.warning_text)
                            .child(div().flex_1().child(message))
                            .when(app.can_recover_timeline(), |row| {
                                row.child(
                                    subtle_button("tl-recover", p)
                                        .child("Back up and start fresh")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.recover_timeline();
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                })
                // Optional Row 2A: Multi-Scene switcher pills when project scenes exist
                .when(ui.show_scenes && !app.scenes.is_empty(), |col| {
                    col.child(render_scene_switcher_bar(app, &ui, p, cx))
                })
                // Optional Row 2B: studio_timeline_suggest Accept / Reject diff banner (scoped to active project)
                .when_some(
                    ui.pending_suggestion.clone().filter(|b| {
                        b.project_slug.is_none() || b.project_slug == app.selected_slug
                    }),
                    |col, batch| {
                        col.child(render_suggestion_diff_bar(
                            &batch,
                            ui.suggestion_expanded,
                            p,
                            cx,
                        ))
                    },
                )
                // Row 3: Unified Track Grid (Left Per-Track Controls | Center Shared-Playhead Track Stack)
                .child(
                    div()
                        .h_flex()
                        .items_stretch()
                        // Track labels stay fixed when zooming.
                        .child(render_track_headers(app, v1_height, shown, ruler_h, p, cx))
                        // Center: Shared-coordinate track stack with ONE continuous playhead + snap guide
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .id("timeline-scroll")
                                .overflow_x_scroll()
                                .track_scroll(&app.timeline_scroll_handle)
                                .child(
                                    div()
                                        .w(relative(app.timeline_zoom))
                                        .flex_shrink_0()
                                        .relative()
                                        .v_flex()
                                        .gap(px(4.0))
                                        // TIME: Scrubbable integer-second ruler + clickable diamond markers
                                        .child(ruler::render_time_ruler(
                                            app,
                                            &ui,
                                            total_ms,
                                            dur_f,
                                            track_width_px,
                                            vis_min_frac,
                                            vis_max_frac,
                                            window,
                                            p,
                                            cx,
                                        ))
                                        // V1: Duration-aligned filmstrip clips / bars + keyframes + cut-seam pills
                                        .child(tracks::render_video_track(
                                            app,
                                            &ui,
                                            v1_locked,
                                            &clip_starts,
                                            dur_f,
                                            track_width_px,
                                            vis_min_frac,
                                            vis_max_frac,
                                            p,
                                            cx,
                                        ))
                                        // The other lanes appear once used (see `shown_lanes`).
                                        // V2: Overlays positioned by start_ms / duration_ms
                                        .when(shown[TrackKind::V2.index()], |el| {
                                            el.child(lanes::render_overlay_track(
                                                app, &ui, dur_f, p, cx,
                                            ))
                                        })
                                        // A1: Honest stitched multi-clip audio waveform with cut-seam dividers
                                        .when(shown[TrackKind::A1.index()], |el| {
                                            el.child(lanes::render_audio_waveform_track(
                                                app,
                                                &ui,
                                                total_ms,
                                                &clip_starts,
                                                dur_f,
                                                vis_min_frac,
                                                vis_max_frac,
                                                p,
                                                cx,
                                            ))
                                        })
                                        // SOUNDS (A2): SFX / Music bed clips + live-tap SFX cue strip
                                        .when(shown[TrackKind::Sounds.index()], |el| {
                                            el.child(lanes::render_sounds_track(
                                                app, &ui, dur_f, p, cx,
                                            ))
                                        })
                                        // VOICE: Line-by-line voiceover script blocks + live VO indicator
                                        .when(shown[TrackKind::Voice.index()], |el| {
                                            el.child(lanes::render_voice_track(
                                                app, &ui, total_ms, dur_f, p, cx,
                                            ))
                                        })
                                        // T1: Captions / Frame Notes lane
                                        .when(shown[TrackKind::T1.index()], |el| {
                                            el.child(lanes::render_caption_track(
                                                app, &ui, dur_f, p, cx,
                                            ))
                                        })
                                        .when(app.range_start_ms.is_some() || app.range_end_ms.is_some(), |stack| {
                                            stack.child(ruler::render_range(app, dur_f, p))
                                        })
                                        // Shared inset overlay for magnetic snap guide + full-height playhead
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(ruler_h))
                                                .bottom_0()
                                                .left(px(TRACK_INSET_LEFT_PX))
                                                .right(px(TRACK_INSET_RIGHT_PX))
                                                // Magnetic snap guide line (amber, shown only during active drag snap)
                                                .when_some(app.active_snap_ms, |stack, snap_ms| {
                                                    stack.child(ruler::render_snap_guide(
                                                        snap_ms, dur_f, p,
                                                    ))
                                                })
                                                // ONE single continuous full-height vertical playhead line + top scrub cap
                                                .child(ruler::render_playhead_line(
                                                    playhead_frac,
                                                    p,
                                                ))
                                                .child(ruler::render_playhead_cap(
                                                    playhead_frac,
                                                    p,
                                                )),
                                        ),
                                ),
                        ),
                ),
        )
}

fn render_scene_switcher_bar(
    app: &StudioApp,
    ui: &TimelineUiState,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let active_idx = active_scene_index(&app.scenes, app.playhead_ms, ui.active_scene_id.as_deref());

    div()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .bg(p.well)
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .pr(px(4.0))
                .child(icon_svg("icons/film.svg", 11.0, p.text_muted))
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.0))
                        .text_color(p.text_muted)
                        .child("SCENES"),
                ),
        )
        .children(app.scenes.iter().enumerate().map(|(i, sc)| {
            let is_active = active_idx == Some(i);
            let scene_id = sc.scene_id.clone();
            let start_ms = sc.start_ms;
            let title = sc.title.clone();
            let label = format!("S{}: {}", i + 1, sc.title);
            let dur_txt = format!("{:.1}s", (sc.duration_ms as f64) / 1000.0);

            div()
                .id(SharedString::from(format!("tl-scene-pill-{i}")))
                .h_flex()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(7.0))
                .py(px(2.5))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if is_active {
                    p.surface_active
                } else {
                    transparent_black()
                })
                .when(is_active, |el| {
                    el.border_1().border_color(p.dot_blue.opacity(0.65))
                })
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(move |this, _, _w, cx| {
                    let sid = scene_id.clone();
                    update_ui_state(|state| {
                        state.active_scene_id = Some(sid);
                    });
                    this.seek_to(start_ms);
                    this.show_notice(format!("Scene '{}' @ {}", title, format_ms(start_ms)));
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(5.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(if is_active { p.dot_blue } else { p.text_muted }),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(if is_active { p.text } else { p.text_secondary })
                        .child(label),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(9.5))
                        .text_color(p.text_muted)
                        .child(dur_txt),
                )
        }))
}

fn render_suggestion_diff_bar(
    batch: &PendingTimelineSuggestion,
    expanded: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let op_count = batch.ops.len();
    let diff_count = batch.diff_lines.len().max(op_count);
    let ops_badge = format!("{diff_count} change(s)");

    div()
        .v_flex()
        .gap(px(5.0))
        .px(px(9.0))
        .py(px(6.0))
        .rounded(px(9.0))
        .bg(p.surface_elevated)
        .border_1()
        .border_color(p.dot_amber.opacity(0.45))
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(
                            borderless_trigger(
                                SharedString::from(format!("tl-suggest-expand-{}", batch.batch_id)),
                                false,
                                p,
                            )
                                .px(px(4.0))
                                .py(px(2.0))
                                .flex_shrink_0()
                                .on_click(cx.listener(|_this, _, _w, cx| {
                                    update_ui_state(TimelineUiState::toggle_suggestion_expanded);
                                    cx.notify();
                                }))
                                .child(icon_svg(
                                    if expanded {
                                        "icons/chevron-down.svg"
                                    } else {
                                        "icons/chevron-right.svg"
                                    },
                                    12.0,
                                    p.text_muted,
                                )),
                        )
                        .child(icon_svg("icons/sparkles.svg", 12.5, p.dot_amber))
                        .child(
                            div()
                                .px(px(5.5))
                                .py(px(1.5))
                                .rounded(px(5.0))
                                .bg(p.dot_amber.opacity(0.16))
                                .font_family(MONO_FONT)
                                .text_size(px(9.5))
                                .text_color(p.dot_amber)
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child("AI SUGGEST"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_medium()
                                .text_color(p.text)
                                .truncate()
                                .child(format!("{}: {}", batch.author, batch.summary)),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(10.0))
                                .text_color(p.text_muted)
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child(ops_badge),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(5.0))
                        .flex_shrink_0()
                        .child(
                            subtle_button("tl-suggest-reject", p)
                                .px(px(8.0))
                                .py(px(3.5))
                                .text_size(px(11.0))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    if let Some(rejected) = update_ui_state(
                                        TimelineUiState::reject_suggestion_batch,
                                    ) {
                                        this.show_notice(format!(
                                            "Rejected timeline suggestion '{}'",
                                            rejected.summary
                                        ));
                                    }
                                    cx.notify();
                                }))
                                .child(icon_svg("icons/x.svg", 11.5, p.text_secondary))
                                .child("Reject"),
                        )
                        .child(
                            primary_button("tl-suggest-accept", p)
                                .px(px(9.0))
                                .py(px(3.5))
                                .text_size(px(11.0))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    apply_pending_suggestion_batch(this);
                                    cx.notify();
                                }))
                                .child(icon_svg("icons/check.svg", 11.5, p.primary_fg))
                                .child("Accept All (1 Undo Step)"),
                        ),
                ),
        )
        .when(expanded && !batch.diff_lines.is_empty(), |box_el| {
            box_el.child(
                div()
                    .v_flex()
                    .gap(px(2.5))
                    .pl(px(24.0))
                    .pr(px(6.0))
                    .children(batch.diff_lines.iter().take(6).map(|line| {
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .size(px(4.5))
                                    .rounded_full()
                                    .bg(p.dot_amber)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(10.0))
                                    .text_color(p.text_secondary)
                                    .truncate()
                                    .child(line.clone()),
                            )
                    })),
            )
        })
}

fn apply_pending_suggestion_batch(app: &mut StudioApp) {
    if app.timeline_blocked {
        return;
    }
    let Some(batch) = update_ui_state(TimelineUiState::take_suggestion_batch_for_accept) else {
        return;
    };
    if let Some(ref target_slug) = batch.project_slug
        && app.selected_slug.as_ref() != Some(target_slug)
    {
        set_pending_suggestion_batch(batch);
        app.show_notice("Suggestion batch belongs to another project; switch back to accept it.");
        return;
    }
    if batch.ops.is_empty() {
        app.show_notice(format!(
            "Accepted suggestion '{}' from {}",
            batch.summary, batch.author
        ));
        return;
    }
    if let Some(ref slug) = app.selected_slug {
        let proj_dir = app.vault.project_dir(slug);
        if let Err(err) = vh_mcp::validate_timeline_ops_confined(&proj_dir, &batch.ops) {
            app.show_notice(format!(
                "Blocked unsafe suggestion batch: {}",
                crate::jobs::redact_host_paths(&err)
            ));
            return;
        }
    }
    let op_count = batch.ops.len();
    match app
        .timeline_history
        .apply_ops(&batch.author, &batch.summary, &batch.ops)
    {
        Ok(rev) => {
            if let Some(slug) = app.selected_slug.clone() {
                app.save_timeline(&slug);
            }
            let tl_dur = app.timeline_history.current.timeline.total_duration_ms();
            if tl_dur > 0 {
                app.duration_ms = tl_dur;
            }
            sync_ui_track_flags_from_timeline(&app.timeline_history.current.timeline);
            let bounded = app.playhead_ms.min(app.effective_total_duration_ms());
            app.seek_to(bounded);
            app.show_notice(format!(
                "Applied {op_count} suggested op(s) from {} (rev {rev}, 1 Undo step)",
                batch.author
            ));
        }
        Err(err) => {
            set_pending_suggestion_batch(batch);
            app.show_notice(format!("Suggestion batch skipped: {err}"));
        }
    }
}

fn read_timeline_track_flags(timeline: &ProjectTimeline, track: TrackKind) -> TrackUiFlags {
    let id = track.timeline_track_id();
    let has_explicit = timeline
        .tracks
        .iter()
        .any(|t| t.track_id.eq_ignore_ascii_case(id));
    let effective_id = if !has_explicit && track == TrackKind::Sounds {
        "A2"
    } else {
        id
    };
    TrackUiFlags {
        visible: timeline.is_track_visible(effective_id),
        locked: timeline.is_track_locked(effective_id),
        muted: timeline.is_track_muted(effective_id),
        solo: timeline.is_track_solo(effective_id),
    }
}

fn render_track_headers(
    app: &StudioApp,
    v1_height: f32,
    shown: [bool; 6],
    ruler_h: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let timeline = &app.timeline_history.current.timeline;
    div()
        .w(px(if app.studio_narrow { 92. } else { 108. }))
        .flex_shrink_0()
        .v_flex()
        .gap(px(4.0))
        .child(div().h(px(ruler_h)))
        .children(
            [
                (TrackKind::V1, v1_height),
                (TrackKind::V2, lane_height(app)),
                (TrackKind::A1, lane_height(app)),
                (TrackKind::Sounds, SOUNDS_LANE_HEIGHT_PX),
                (TrackKind::Voice, lane_height(app)),
                (TrackKind::T1, lane_height(app)),
            ]
            .into_iter()
            .filter(|(track, _)| shown[track.index()])
            .map(|(track, height)| {
                render_track_header_row(
                    track,
                    height,
                    read_timeline_track_flags(timeline, track),
                    p,
                    cx,
                )
            })
            .collect::<Vec<_>>(),
        )
}

fn render_track_header_row(
    track: TrackKind,
    height_px: f32,
    flags: TrackUiFlags,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let locked = flags.locked;
    let key = track.id_key();
    let group = SharedString::from(format!("track-{key}"));
    let active = !flags.visible || locked || flags.muted || flags.solo;
    div()
        .group(group.clone())
        .h(px(height_px))
        .w_full()
        .relative()
        .v_flex()
        .justify_center()
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(8.))
                .when(active, |el| el.mb(px(18.)))
                .when(!active, |el| el.group_hover(group.clone(), |s| s.mb(px(18.))))
                .text_size(px(12.))
                .text_color(p.text_secondary)
                .child(icon_svg(
                    match track {
                        TrackKind::V1 | TrackKind::V2 => "icons/film.svg",
                        TrackKind::Voice => "icons/mic.svg",
                        TrackKind::T1 => "icons/captions.svg",
                        TrackKind::A1 => "icons/audio-lines.svg",
                        TrackKind::Sounds => "icons/volume-2.svg",
                    },
                    16.,
                    p.text_secondary,
                ))
                .child(track.label()),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .h_flex()
                .items_center()
                .flex_shrink_0()
                // Eye: visibility toggle
                .child(
                    div()
                        .id(SharedString::from(format!("tl-hdr-{key}-eye")))
                        .focusable()
                        .tab_stop(true)
                        .when(flags.visible, |el| el.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.).bg(p.surface)))
                        .focus_visible(move |s| s.opacity(1.).bg(p.surface_active))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .bg(if flags.visible {
                            transparent_black()
                        } else {
                            p.surface_active
                        })
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            let cur = read_timeline_track_flags(
                                &this.timeline_history.current.timeline,
                                track,
                            );
                            let now_visible = !cur.visible;
                            this.timeline_set_track_state(
                                track.timeline_track_id(),
                                Some(now_visible),
                                None,
                                None,
                                None,
                                &format!(
                                    "{} track {}",
                                    if now_visible { "Shown" } else { "Hidden" },
                                    track.label()
                                ),
                            );
                            cx.notify();
                        }))
                        .child(icon_svg(
                            "icons/eye.svg",
                            10.5,
                            p.text_secondary,
                        )),
                )
                // Lock toggle
                .child(
                    div()
                        .id(SharedString::from(format!("tl-hdr-{key}-lock")))
                        .focusable()
                        .tab_stop(true)
                        .when(!locked, |el| el.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.).bg(p.surface)))
                        .focus_visible(move |s| s.opacity(1.).bg(p.surface_active))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .bg(if locked {
                            p.dot_amber.opacity(0.16)
                        } else {
                            transparent_black()
                        })
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            let cur = read_timeline_track_flags(
                                &this.timeline_history.current.timeline,
                                track,
                            );
                            let now_locked = !cur.locked;
                            this.timeline_set_track_state(
                                track.timeline_track_id(),
                                None,
                                Some(now_locked),
                                None,
                                None,
                                &format!(
                                    "{} track {}",
                                    if now_locked { "Locked" } else { "Unlocked" },
                                    track.label()
                                ),
                            );
                            cx.notify();
                        }))
                        .child(icon_svg(
                            "icons/lock.svg",
                            10.5,
                            if locked {
                                p.dot_amber
                            } else {
                                p.text_secondary
                            },
                        )),
                )
                // M: Mute toggle
                .child(
                    div()
                        .id(SharedString::from(format!("tl-hdr-{key}-mute")))
                        .focusable()
                        .tab_stop(true)
                        .when(!flags.muted, |el| el.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.).bg(p.surface)))
                        .focus_visible(move |s| s.opacity(1.).bg(p.surface_active))
                        .w(px(17.0))
                        .h(px(18.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .font_family(MONO_FONT)
                        .text_size(px(9.0))
                        .font_semibold()
                        .bg(if flags.muted {
                            p.dot_amber.opacity(0.20)
                        } else {
                            transparent_black()
                        })
                        .text_color(if flags.muted {
                            p.dot_amber
                        } else {
                            p.text_muted
                        })
                        .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            let cur = read_timeline_track_flags(
                                &this.timeline_history.current.timeline,
                                track,
                            );
                            let muted = !cur.muted;
                            this.timeline_set_track_state(
                                track.timeline_track_id(),
                                None,
                                None,
                                Some(muted),
                                None,
                                &format!(
                                    "{} track {}",
                                    if muted { "Muted" } else { "Unmuted" },
                                    track.label()
                                ),
                            );
                            cx.notify();
                        }))
                        .child("M"),
                )
                // S: Solo toggle
                .child(
                    div()
                        .id(SharedString::from(format!("tl-hdr-{key}-solo")))
                        .focusable()
                        .tab_stop(true)
                        .when(!flags.solo, |el| el.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.).bg(p.surface)))
                        .focus_visible(move |s| s.opacity(1.).bg(p.surface_active))
                        .w(px(17.0))
                        .h(px(18.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .font_family(MONO_FONT)
                        .text_size(px(9.0))
                        .font_semibold()
                        .bg(if flags.solo {
                            p.dot_blue.opacity(0.22)
                        } else {
                            transparent_black()
                        })
                        .text_color(if flags.solo { p.dot_blue } else { p.text_muted })
                        .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            let cur = read_timeline_track_flags(
                                &this.timeline_history.current.timeline,
                                track,
                            );
                            let soloed = !cur.solo;
                            this.timeline_set_track_state(
                                track.timeline_track_id(),
                                None,
                                None,
                                None,
                                Some(soloed),
                                &format!(
                                    "{} track {}",
                                    if soloed { "Soloed" } else { "Unsoloed" },
                                    track.label()
                                ),
                            );
                            cx.notify();
                        }))
                        .child("S"),
                )
                // +: Quick add to track
                .child(
                    div()
                        .id(SharedString::from(format!("tl-hdr-{key}-add")))
                        .focusable()
                        .tab_stop(true)
                        .opacity(0.).group_hover(group, |s| s.opacity(1.).bg(p.surface))
                        .focus_visible(move |s| s.opacity(1.).bg(p.surface_active))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            handle_track_quick_add(this, track, window, cx);
                            cx.notify();
                        }))
                        .child(icon_svg("icons/plus.svg", 10.5, p.text_secondary)),
                ),
        )
}

const fn t1_caption_quick_add_target() -> InspectorTab {
    InspectorTab::Chat
}

fn build_t1_caption_edit_seed(playhead_ms: u64, note_text: &str) -> String {
    let tc = format_ms(playhead_ms);
    let trimmed = note_text.trim();
    if trimmed.is_empty() {
        format!("Edit T1 caption at {tc}: ")
    } else {
        format!("Edit T1 caption at {tc} ({trimmed}): ")
    }
}

fn should_seed_t1_caption_draft(current_draft: &str) -> bool {
    let trimmed = current_draft.trim();
    trimmed.is_empty() || (trimmed.starts_with("Edit T1 caption at ") && trimmed.ends_with(':'))
}

pub(super) fn handle_track_quick_add(
    app: &mut StudioApp,
    track: TrackKind,
    window: &mut Window,
    cx: &mut Context<StudioApp>,
) {
    let locked = read_timeline_track_flags(&app.timeline_history.current.timeline, track).locked;
    if locked {
        app.show_notice(format!("Track {} is locked", track.label()));
        return;
    }

    if !matches!(track, TrackKind::Voice | TrackKind::T1) {
        app.show_inspector(InspectorTab::Files);
    }
    match track {
        TrackKind::V1 => {
            app.media_bin_drawer_open = true;
            app.media_bin_category = 0;
            app.show_notice("Media Bin opened to add clips to V1");
        }
        TrackKind::V2 => {
            app.media_bin_drawer_open = true;
            app.show_notice("Media Bin opened to add overlays to V2");
        }
        TrackKind::A1 => {
            app.media_bin_drawer_open = true;
            app.show_notice("Media Bin opened to add audio to A1");
        }
        TrackKind::Sounds => {
            app.media_bin_drawer_open = true;
            app.show_notice("Media Bin opened for SOUNDS (or tap a preset in the SOUNDS lane)");
        }
        TrackKind::Voice => {
            let ms = app.playhead_ms;
            let block = update_ui_state(|state| state.add_voice_block_at(ms, 2_500, None, false));
            app.show_notice(format!("Added VOICE block '{}'", block.text));
        }
        TrackKind::T1 => {
            let ms = app.playhead_ms;
            let note = update_ui_state(|state| state.add_caption_note_at(ms, None));
            let seed = build_t1_caption_edit_seed(ms, &note.text);
            app.show_inspector(t1_caption_quick_add_target());
            let current_draft = app.docked_chat_input.read(cx).value().to_string();
            if should_seed_t1_caption_draft(&current_draft) {
                app.docked_chat_input.update(cx, |s, cx| {
                    s.set_value(seed, window, cx);
                });
            }
            let focus = app.docked_chat_input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            app.show_notice(format!("Added T1 caption note '{}' and opened Chat", note.text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use vh_core::{ProjectSlug, SceneStatus};
    use vh_timeline::{
        ClipKeyframe, KeyframeEasing, TimelineMarker, VideoTrackClip,
    };

    #[::core::prelude::v1::test]
    fn track_controls_and_audio_solo_isolation() {
        let mut ui = TimelineUiState::default();

        assert!(ui.track_flags(TrackKind::V1).visible);
        assert!((ui.track_lane_opacity(TrackKind::V1) - 1.0).abs() < f32::EPSILON);

        // Hide V1 -> dims to 0.35
        assert!(!ui.toggle_track_visible(TrackKind::V1));
        assert!((ui.track_lane_opacity(TrackKind::V1) - 0.35).abs() < f32::EPSILON);

        // Lock V2
        assert!(ui.toggle_track_lock(TrackKind::V2));
        assert!(ui.track_flags(TrackKind::V2).locked);

        // Mute A1
        assert!(ui.toggle_track_mute(TrackKind::A1));
        assert!(ui.is_track_effectively_muted(TrackKind::A1));
        assert!((ui.track_lane_opacity(TrackKind::A1) - 0.50).abs() < f32::EPSILON);
        assert!(!ui.toggle_track_mute(TrackKind::A1));

        // Solo VOICE -> auto-dims A1 and SOUNDS, leaves V2 unaffected
        assert!(ui.toggle_track_solo(TrackKind::Voice));
        assert!(ui.any_audio_solo());
        assert!(!ui.is_track_effectively_muted(TrackKind::Voice));
        assert!(ui.is_track_effectively_muted(TrackKind::A1));
        assert!(ui.is_track_effectively_muted(TrackKind::Sounds));
        assert!(!ui.is_track_effectively_muted(TrackKind::V2));
        assert!((ui.track_lane_opacity(TrackKind::Sounds) - 0.50).abs() < f32::EPSILON);
        assert!((ui.track_lane_opacity(TrackKind::Voice) - 1.0).abs() < f32::EPSILON);
    }

    #[::core::prelude::v1::test]
    fn w1_track_width_stays_inside_each_lane() {
        for (minimum, left) in [(0.10, 0.92), (0.16, 0.84), (0.08, 0.92), (0.03, 0.97)] {
            for fraction in [0.001, 1.0] {
                let width = track_width(fraction, minimum, left);
                assert!(width > 0.0 && width <= 1.0 - left);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn frame_step_clamps_cleanly_at_bounds() {
        assert_eq!(step_frame_ms(0, -1, 10_000), 0);
        assert_eq!(step_frame_ms(20, -1, 10_000), 0);
        assert_eq!(step_frame_ms(1_000, -1, 10_000), 967);
        assert_eq!(step_frame_ms(1_000, 1, 10_000), 1_033);
        assert_eq!(step_frame_ms(9_990, 1, 10_000), 10_000);
        assert_eq!(step_frame_ms(10_000, 1, 10_000), 10_000);
    }

    #[::core::prelude::v1::test]
    fn marker_insert_sort_and_remove() {
        let mut ui = TimelineUiState::default();
        let m_late = ui.add_marker_at(6_000, None);
        let m_early = ui.add_marker_at(1_500, Some("Hook".to_owned()));
        let m_mid = ui.add_marker_at(3_200, None);

        assert_eq!(ui.markers.len(), 3);
        assert_eq!(ui.markers[0].id, m_early.id);
        assert_eq!(ui.markers[0].label, "Hook");
        assert_eq!(ui.markers[1].id, m_mid.id);
        assert_eq!(ui.markers[2].id, m_late.id);

        assert!(ui.remove_marker(&m_mid.id));
        assert!(!ui.remove_marker("missing-id"));
        assert_eq!(ui.markers.len(), 2);
        assert_eq!(ui.markers[0].ms, 1_500);
        assert_eq!(ui.markers[1].ms, 6_000);
    }

    #[::core::prelude::v1::test]
    fn tap_sfx_cue_placement_and_removal() {
        let mut ui = TimelineUiState::default();
        let c1 = ui.add_tap_sfx_cue("Whoosh", 4_200);
        let c2 = ui.add_tap_sfx_cue("Pop", 1_100);

        assert_eq!(ui.tap_sfx_cues.len(), 2);
        assert_eq!(ui.tap_sfx_cues[0].id, c2.id);
        assert_eq!(ui.tap_sfx_cues[0].kind, "Pop");
        assert_eq!(ui.tap_sfx_cues[1].id, c1.id);

        assert!(ui.remove_tap_sfx_cue(&c1.id));
        assert_eq!(ui.tap_sfx_cues.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn voice_script_block_grouping_and_scene_fallback() {
        let words = vec![
            WordStamp {
                word: "Welcome".to_owned(),
                start_sec: 0.0,
                end_sec: 0.4,
                flagged_mishear: None,
                confidence: Some(0.98),
            },
            WordStamp {
                word: "to".to_owned(),
                start_sec: 0.45,
                end_sec: 0.6,
                flagged_mishear: None,
                confidence: Some(0.99),
            },
            WordStamp {
                word: "Studio".to_owned(),
                start_sec: 0.65,
                end_sec: 1.1,
                flagged_mishear: None,
                confidence: Some(0.97),
            },
            WordStamp {
                word: "Next".to_owned(),
                start_sec: 2.5,
                end_sec: 2.9,
                flagged_mishear: None,
                confidence: Some(0.96),
            },
            WordStamp {
                word: "beat".to_owned(),
                start_sec: 2.95,
                end_sec: 3.3,
                flagged_mishear: None,
                confidence: Some(0.96),
            },
        ];

        let from_transcript = build_voice_script_blocks(&[], &words, &[], 5_000);
        assert_eq!(from_transcript.len(), 2);
        assert_eq!(from_transcript[0].text, "Welcome to Studio");
        assert_eq!(from_transcript[0].start_ms, 0);
        assert_eq!(from_transcript[1].text, "Next beat");
        assert_eq!(from_transcript[1].start_ms, 2_500);

        let slug = ProjectSlug::parse("demo-film").expect("valid slug");
        let scenes = vec![
            SceneCard {
                scene_id: "sc-1".to_owned(),
                project_slug: slug.clone(),
                title: "Cold Open".to_owned(),
                summary: "Establish the tension immediately".to_owned(),
                acceptance_criteria: Vec::new(),
                start_ms: 0,
                duration_ms: 4_000,
                status: SceneStatus::Planned,
            },
            SceneCard {
                scene_id: "sc-2".to_owned(),
                project_slug: slug,
                title: "Main Demo".to_owned(),
                summary: "Walk through live timeline controls".to_owned(),
                acceptance_criteria: Vec::new(),
                start_ms: 4_000,
                duration_ms: 6_000,
                status: SceneStatus::InProgress,
            },
        ];
        let from_scenes = build_voice_script_blocks(&scenes, &[], &[], 10_000);
        assert_eq!(from_scenes.len(), 2);
        assert_eq!(from_scenes[0].text, "Establish the tension immediately");
        assert_eq!(active_scene_index(&scenes, 1_500, None), Some(0));
        assert_eq!(active_scene_index(&scenes, 5_500, None), Some(1));
        assert_eq!(active_scene_index(&scenes, 12_000, Some("sc-2")), Some(1));
    }

    #[::core::prelude::v1::test]
    fn pending_suggestion_accept_single_undo_and_reject_lifecycle() {
        let mut ui = TimelineUiState::default();
        let batch = PendingTimelineSuggestion {
            project_slug: None,
            batch_id: "batch-1".to_owned(),
            author: "Vega".to_owned(),
            summary: "Mark hook and CTA beats".to_owned(),
            diff_lines: vec![
                "+ Marker 'Hook' @ 0:02.00".to_owned(),
                "+ Marker 'CTA' @ 0:08.00".to_owned(),
            ],
            ops: vec![
                TimelineOp::SetMarker {
                    marker: TimelineMarker {
                        marker_id: "mk-hook".to_owned(),
                        timeline_ms: 2_000,
                        label: "Hook".to_owned(),
                    },
                },
                TimelineOp::SetMarker {
                    marker: TimelineMarker {
                        marker_id: "mk-cta".to_owned(),
                        timeline_ms: 8_000,
                        label: "CTA".to_owned(),
                    },
                },
            ],
        };

        ui.stage_suggestion_batch(batch.clone());
        assert!(ui.pending_suggestion.is_some());
        assert!(!ui.toggle_suggestion_expanded());
        assert!(ui.toggle_suggestion_expanded());

        // Reject path
        let rejected = ui.reject_suggestion_batch();
        assert!(rejected.is_some());
        assert!(ui.pending_suggestion.is_none());

        // Accept path applies all ops in one atomic Undo step
        ui.stage_suggestion_batch(batch);
        let accepted = ui
            .take_suggestion_batch_for_accept()
            .expect("staged batch present");
        let mut history = vh_timeline::TimelineHistory::new(ProjectTimeline::default());
        let rev = history
            .apply_ops(&accepted.author, &accepted.summary, &accepted.ops)
            .expect("apply suggestion ops");
        assert_eq!(rev, 2);
        assert_eq!(history.current.timeline.markers.len(), 2);
        assert!(history.can_undo());
        assert_eq!(history.undo(), Some(1));
        assert_eq!(history.current.timeline.markers.first(), None);
    }

    #[::core::prelude::v1::test]
    fn keyframe_count_and_vo_record_cycle() {
        let mut tl = ProjectTimeline::default();
        let mut clip = VideoTrackClip::new(PathBuf::from("a.mp4"), "Intro".to_owned(), 4_000);
        clip.transform.motion_preset = MotionPreset::SlowPushIn;
        clip.transform.ken_burns_end_scale = Some(1.12);
        clip.keyframes.push(ClipKeyframe {
            time_ms: 500,
            property: "scale".to_owned(),
            value: 1.05,
            easing: KeyframeEasing::EaseOut,
        });
        tl.video_clips.push(clip);
        assert_eq!(count_timeline_keyframes(&tl), 3);

        let mut ui = TimelineUiState::default();
        assert_eq!(ui.cycle_vo_record_state(1_000), (VoRecordState::Armed, None));
        assert_eq!(
            ui.cycle_vo_record_state(1_500),
            (VoRecordState::Recording, None)
        );
        let (next_state, take) = ui.cycle_vo_record_state(4_200);
        assert_eq!(next_state, VoRecordState::Idle);
        let take = take.expect("stopping VO recording appends a take block");
        assert!(take.is_recorded_take);
        assert_eq!(take.start_ms, 1_500);
        assert_eq!(take.duration_ms, 2_700);
    }

    #[::core::prelude::v1::test]
    fn ruler_inset_seek_coordinate_math_respects_left_and_right_insets() {
        // Outer width = 520px => inset origin = 100 + 8 = 108px, inset width = 520 - 8 - 12 = 500px
        let outer_origin = 100.0;
        let outer_width = 520.0;
        let inset_origin = outer_origin + TRACK_INSET_LEFT_PX;
        let inset_width = outer_width - TRACK_INSET_LEFT_PX - TRACK_INSET_RIGHT_PX;

        assert!((ruler::outer_bounds_x_to_frac(100.0, outer_origin, outer_width) - 0.0).abs() < 1e-5);
        assert!((ruler::outer_bounds_x_to_frac(108.0, outer_origin, outer_width) - 0.0).abs() < 1e-5);
        assert!((ruler::outer_bounds_x_to_frac(358.0, outer_origin, outer_width) - 0.5).abs() < 1e-5);
        assert!((ruler::outer_bounds_x_to_frac(608.0, outer_origin, outer_width) - 1.0).abs() < 1e-5);
        assert!((ruler::outer_bounds_x_to_frac(620.0, outer_origin, outer_width) - 1.0).abs() < 1e-5);

        assert!((ruler::inset_bounds_x_to_frac(108.0, inset_origin, inset_width) - 0.0).abs() < 1e-5);
        assert!((ruler::inset_bounds_x_to_frac(358.0, inset_origin, inset_width) - 0.5).abs() < 1e-5);
        assert!((ruler::inset_bounds_x_to_frac(608.0, inset_origin, inset_width) - 1.0).abs() < 1e-5);
    }

    #[::core::prelude::v1::test]
    fn t1_caption_quick_add_targets_chat_and_builds_caption_seed() {
        assert_eq!(t1_caption_quick_add_target(), InspectorTab::Chat);
        let seed = build_t1_caption_edit_seed(5_000, "Caption 1");
        assert_eq!(seed, "Edit T1 caption at 0:05.00 (Caption 1): ");
        assert_eq!(
            build_t1_caption_edit_seed(12_340, "   "),
            "Edit T1 caption at 0:12.34: "
        );
        assert!(should_seed_t1_caption_draft(""));
        assert!(should_seed_t1_caption_draft("   "));
        assert!(should_seed_t1_caption_draft(&seed));
        assert!(!should_seed_t1_caption_draft(
            "Edit T1 caption at 0:05.00 (Caption 1): tighten pacing"
        ));
        assert!(!should_seed_t1_caption_draft("Keep my unrelated prompt"));
    }

    #[::core::prelude::v1::test]
    fn timeline_ui_state_is_isolated_per_project_slug() {
        let mut store = TimelineUiStore::default();
        store.set_active_project(Some("film-a"));
        store.update_active(|ui| {
            ui.add_marker_at(2_000, Some("Hook".to_owned()));
            ui.add_voice_block_at(1_000, 3_000, Some("Opening VO".to_owned()), false);
            ui.add_tap_sfx_cue("Whoosh", 1_500);
            ui.add_caption_note_at(2_500, Some("Title punch".to_owned()));
            ui.toggle_track_mute(TrackKind::A1);
            ui.toggle_track_solo(TrackKind::Sounds);
            ui.toggle_track_lock(TrackKind::V2);
            ui.active_scene_id = Some("scene-a1".to_owned());
        });
        let slug_a = ProjectSlug::parse("film-a").expect("valid slug");
        store.stage_suggestion_batch(PendingTimelineSuggestion {
            project_slug: Some(slug_a),
            batch_id: "batch-a".to_owned(),
            author: "Vega".to_owned(),
            summary: "Polish film-a opening".to_owned(),
            diff_lines: vec!["+ Marker 'Hook'".to_owned()],
            ops: Vec::new(),
        });

        // Switch to film-b: none of film-a's view-local state may bleed across projects
        store.set_active_project(Some("film-b"));
        let film_b = store.read_active();
        assert_eq!(film_b.markers.len(), 0);
        assert_eq!(film_b.voice_blocks.len(), 0);
        assert_eq!(film_b.tap_sfx_cues.len(), 0);
        assert_eq!(film_b.caption_notes.len(), 0);
        assert!(!film_b.track_flags(TrackKind::A1).muted);
        assert!(!film_b.track_flags(TrackKind::Sounds).solo);
        assert!(!film_b.track_flags(TrackKind::V2).locked);
        assert_eq!(film_b.active_scene_id, None);
        assert!(film_b.pending_suggestion.is_none());

        // Switch back to film-a: original state remains intact
        store.set_active_project(Some("film-a"));
        let film_a = store.read_active();
        assert_eq!(film_a.markers.len(), 1);
        assert_eq!(film_a.markers[0].label, "Hook");
        assert_eq!(film_a.voice_blocks.len(), 1);
        assert_eq!(film_a.tap_sfx_cues.len(), 1);
        assert_eq!(film_a.caption_notes.len(), 1);
        assert!(film_a.track_flags(TrackKind::A1).muted);
        assert!(film_a.track_flags(TrackKind::Sounds).solo);
        assert!(film_a.track_flags(TrackKind::V2).locked);
        assert_eq!(film_a.active_scene_id.as_deref(), Some("scene-a1"));
        assert_eq!(
            film_a.pending_suggestion.as_ref().map(|b| b.batch_id.as_str()),
            Some("batch-a")
        );
    }

    #[::core::prelude::v1::test]
    fn preview_quality_dimensions_and_timeline_track_sync_match_model() {
        assert_eq!(PreviewQuality::Draft.preview_max_width(), 640);
        assert_eq!(PreviewQuality::Half.preview_max_width(), 960);
        assert_eq!(PreviewQuality::Full.preview_max_width(), 1920);
        assert_eq!(PreviewQuality::Draft.stream_dimensions_fps(), (640, 360, 15));
        assert_eq!(PreviewQuality::Half.stream_dimensions_fps(), (960, 540, 24));
        assert_eq!(PreviewQuality::Full.stream_dimensions_fps(), (1280, 720, 30));

        let mut tl = ProjectTimeline::default();
        let mut t1 = vh_timeline::TrackState::new("T1");
        t1.visible = false;
        let mut sounds = vh_timeline::TrackState::new("SOUNDS");
        sounds.muted = true;
        sounds.solo = true;
        tl.tracks.push(t1);
        tl.tracks.push(sounds);
        let mut synced = TimelineUiState::default();
        synced.sync_from_timeline(&tl);
        assert!(!synced.track_flags(TrackKind::T1).visible);
        assert!(synced.track_flags(TrackKind::Sounds).muted);
        assert!(synced.track_flags(TrackKind::Sounds).solo);
    }

    #[::core::prelude::v1::test]
    fn compute_clip_starts_matches_timeline_and_visible_range_matches_full_scan() {
        let mut tl = ProjectTimeline::default();
        for i in 0..300usize {
            let dur = if i + 1 == 300 {
                30_000
            } else if i % 7 == 0 {
                3_200
            } else {
                1_800
            };
            let mut clip =
                vh_timeline::VideoTrackClip::new("inputs/test.mp4".into(), format!("Clip {i}"), dur);
            if i > 0 && i % 5 == 0 {
                clip.transition_in = TransitionKind::Dissolve;
                clip.transition_ms = 500;
            }
            if i % 11 == 0 {
                clip.speed = 1.5;
            }
            tl.video_clips.push(clip);
        }
        let starts = compute_clip_starts(&tl.video_clips);
        assert_eq!(starts.len(), tl.video_clips.len());
        for (i, &start) in starts.iter().enumerate() {
            assert_eq!(start, tl.clip_start_ms(i), "mismatch at clip {i}");
        }

        let dur_f = tl.total_duration_ms().max(1) as f32;
        for &(zoom, scroll_x) in &[(1.0, 0.0), (2.0, 0.0), (2.0, -40.0), (2.0, -500.0), (4.0, -1800.0)] {
            let (min_f, max_f) = visible_track_fraction(1000.0, zoom, scroll_x, VISIBLE_MARGIN_PX);
            let range = visible_clip_range(&tl.video_clips, &starts, dur_f, min_f, max_f);
            let naive: Vec<usize> = (0..tl.video_clips.len())
                .filter(|&i| {
                    let (_, _, left, width) = clip_visual_span(&tl.video_clips, &starts, i, dur_f);
                    left + width >= min_f && left <= max_f
                })
                .collect();
            let got: Vec<usize> = range.collect();
            assert_eq!(got, naive, "range mismatch at zoom={zoom} scroll={scroll_x}");
        }
    }
}
