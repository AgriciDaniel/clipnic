//! Turns source-time cut ranges of one recording into kept spans on V1.
//!
//! The recording itself is never touched: every kept span is a new `VideoTrackClip` that points
//! at the same asset with its own `source_in_ms`/`source_out_ms`. Joins are hard cuts, which the
//! renderer already smooths with a 20 ms audio crossfade. Captions, markers and overlays are
//! moved so they keep matching the picture after the cut.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::{
    ClipKeyframe, ProjectTimeline, TimelineError, TransitionKind, VideoTrackClip,
    sample_keyframe_value,
};

/// Target minimum length of a kept piece in timeline milliseconds.
pub const MIN_KEPT_SPAN_MS: u64 = 200;

/// Options for [`ProjectTimeline::plan_source_cuts`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceCutOptions {
    /// Kept spans shorter than this (timeline ms) borrow time from adjacent cuts.
    pub min_kept_ms: u64,
    /// Exact scales given to the recording's clips in turn: `(even, odd)`. `None` keeps scale.
    pub punch_in: Option<(f32, f32)>,
    /// Move cut edges halfway between frames so sound and picture stay in sync (see
    /// `snap_edge`). On by default.
    pub snap_to_frames: bool,
}

impl Default for SourceCutOptions {
    fn default() -> Self {
        Self {
            min_kept_ms: MIN_KEPT_SPAN_MS,
            punch_in: None,
            snap_to_frames: true,
        }
    }
}

/// One kept piece of the recording and where it now sits on the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptSpan {
    pub clip_id: String,
    pub source_in_ms: u64,
    pub source_out_ms: u64,
    pub timeline_start_ms: u64,
    pub speed: f32,
    pub scale: f32,
}

/// What a cut plan changes, plus the source-to-timeline mapping callers need for captions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceCutReport {
    pub asset_path: PathBuf,
    /// Removed source ranges after clamping, merging and widening short spans.
    pub removed_ranges_ms: Vec<(u64, u64)>,
    /// Number of removed ranges (a cut at the very start or end counts as one).
    pub cuts: usize,
    /// Number of new hard joins between kept spans.
    pub joins: usize,
    /// Recording time removed (source ms).
    pub removed_recording_ms: u64,
    /// Timeline time removed (differs from recording time when a clip has a speed change).
    pub removed_timeline_ms: u64,
    /// Clips of the recording whose scale the punch-in changed.
    pub rescaled_clips: usize,
    pub before_ms: u64,
    pub after_ms: u64,
    /// Kept spans shorter than `min_kept_ms` that were removed with their neighbours.
    pub short_spans_removed: usize,
    pub captions_dropped: usize,
    /// Overlays that lay wholly inside a removed range, by id.
    pub overlays_dropped: Vec<String>,
    pub kept: Vec<KeptSpan>,
}

impl SourceCutReport {
    /// Whether committing the plan changes the timeline.
    pub fn changes_timeline(&self) -> bool {
        self.removed_recording_ms > 0 || self.rescaled_clips > 0
    }
}

impl SourceCutReport {
    /// Maps a source-time range of the recording (a spoken word, say) to the new timeline.
    /// The range is kept when its midpoint lies in a kept span, and is clamped to that span.
    pub fn map_source_range(&self, start_ms: u64, end_ms: u64) -> Option<(u64, u64)> {
        let end_ms = end_ms.max(start_ms);
        let mid = start_ms + (end_ms - start_ms) / 2;
        let span = self
            .kept
            .iter()
            .find(|k| mid >= k.source_in_ms && mid < k.source_out_ms)?;
        let speed = safe_speed(span.speed);
        let to_tl = |src: u64| {
            let clamped = src.clamp(span.source_in_ms, span.source_out_ms);
            span.timeline_start_ms + (((clamped - span.source_in_ms) as f64) / speed).round() as u64
        };
        Some((to_tl(start_ms), to_tl(end_ms)))
    }
}

fn safe_speed(speed: f32) -> f64 {
    if speed.is_finite() && speed > 0.05 {
        f64::from(speed)
    } else {
        1.0
    }
}

/// Clamps ranges to `[lo, hi)`, drops empty ones, sorts and merges overlapping or touching ones.
fn normalize_ranges(cuts: &[(u64, u64)], lo: u64, hi: u64) -> Vec<(u64, u64)> {
    let mut clamped: Vec<(u64, u64)> = cuts
        .iter()
        .map(|&(s, e)| (s.max(lo), e.min(hi)))
        .filter(|&(s, e)| e > s)
        .collect();
    clamped.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(clamped.len());
    for (s, e) in clamped {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    merged
}

/// Moves cut edges to the nearest point halfway between two frames of the source (`frame_ms`
/// apart, counted from source 0). The renderer's `trim` keeps the frames whose timestamps fall
/// inside a span but its sound is cut exactly, so an edge sitting on a frame timestamp keeps or
/// loses that frame by rounding, and the picture drifts from the sound by up to a frame per
/// join. Halfway edges make every kept span hold exactly `length / frame_ms` frames.
fn snap_edge(t: u64, lo: u64, hi: u64, frame_ms: f64) -> u64 {
    if t <= lo || t >= hi {
        return t;
    }
    let snapped = (((t as f64 / frame_ms - 0.5).round() + 0.5) * frame_ms).round() as u64;
    snapped.clamp(lo, hi)
}

/// Widen short islands into the cuts on either side. Use the original spans too:
/// snapping both edges to the same frame must not erase a short word.
fn kept_spans(
    cuts: &[(u64, u64)],
    lo: u64,
    hi: u64,
    min_src_ms: u64,
    frame: Option<f64>,
) -> Vec<(u64, u64)> {
    let mut kept = complement(cuts, lo, hi);
    for (start, end) in &mut kept {
        let original = (*start, *end);
        if let Some(step) = frame {
            *start = snap_edge(*start, lo, hi, step);
            *end = snap_edge(*end, lo, hi, step);
        }
        if *end > *start && *end - *start >= min_src_ms {
            continue;
        }
        let target = min_src_ms.max(1).min(hi - lo);
        let mid = original.0 + (original.1 - original.0) / 2;
        let left = mid.saturating_sub(target / 2).clamp(lo, hi - target);
        *start = left.min(original.0);
        *end = (left + target).max(original.1);
        if let Some(step) = frame {
            // Round outwards to half-frame boundaries.
            let half = (step / 2.0).ceil() as u64;
            *start = snap_edge(start.saturating_sub(half).max(lo), lo, hi, step);
            *end = snap_edge(end.saturating_add(half).min(hi), lo, hi, step);
        }
    }
    normalize_ranges(&kept, lo, hi)
}

fn complement(kept: &[(u64, u64)], lo: u64, hi: u64) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut cursor = lo;
    for &(s, e) in kept {
        if s > cursor {
            out.push((cursor, s));
        }
        cursor = e;
    }
    if hi > cursor {
        out.push((cursor, hi));
    }
    out
}

/// Keyframes of `clip` (clip-local timeline ms) for the kept source span, re-timed to the
/// span. Every keyframed property also gets a keyframe at each new edge, holding the value it
/// had there, so a ramp that crosses a cut continues from the right value. An inserted edge
/// keyframe takes the easing of the segment it falls in (exact for linear and hold).
fn keyframes_for_span(clip: &VideoTrackClip, span: (u64, u64)) -> Vec<ClipKeyframe> {
    let speed = safe_speed(clip.speed);
    let local = |src: u64| (((src - clip.source_in_ms) as f64) / speed).round() as u64;
    let (from, to) = (local(span.0), local(span.1));
    let mut props: Vec<&str> = Vec::new();
    for kf in &clip.keyframes {
        if !props.contains(&kf.property.as_str()) {
            props.push(&kf.property);
        }
    }
    let mut out = Vec::new();
    for prop in props {
        let mut own: Vec<&ClipKeyframe> = clip
            .keyframes
            .iter()
            .filter(|kf| kf.property == prop)
            .collect();
        own.sort_by_key(|kf| kf.time_ms);
        let edge = |at: u64| ClipKeyframe {
            time_ms: at - from,
            property: prop.to_owned(),
            value: sample_keyframe_value(&clip.keyframes, prop, at, 0.0),
            easing: own
                .iter()
                .rev()
                .find(|kf| kf.time_ms <= at)
                .unwrap_or(&own[0])
                .easing,
        };
        if !own.iter().any(|kf| kf.time_ms == from) {
            out.push(edge(from));
        }
        for kf in own
            .iter()
            .filter(|kf| kf.time_ms >= from && kf.time_ms <= to)
        {
            let mut moved = (*kf).clone();
            moved.time_ms = kf.time_ms - from;
            out.push(moved);
        }
        if to > from && !own.iter().any(|kf| kf.time_ms == to) {
            out.push(edge(to));
        }
    }
    out.sort_by(|a, b| {
        a.time_ms
            .cmp(&b.time_ms)
            .then_with(|| a.property.cmp(&b.property))
    });
    out
}

/// Old-timeline to new-timeline segment: `[old_start, old_end)` now starts at `new_start`.
#[derive(Debug, Clone, Copy)]
struct Segment {
    old_start: u64,
    old_end: u64,
    new_start: u64,
}

fn map_start(segments: &[Segment], t: u64) -> Option<u64> {
    if let Some(seg) = segments.iter().find(|s| t >= s.old_start && t < s.old_end) {
        return Some(seg.new_start + (t - seg.old_start));
    }
    segments
        .iter()
        .filter(|s| s.old_start > t)
        .min_by_key(|s| s.old_start)
        .map(|s| s.new_start)
}

fn map_end(segments: &[Segment], t: u64) -> Option<u64> {
    if let Some(seg) = segments.iter().find(|s| t > s.old_start && t <= s.old_end) {
        return Some(seg.new_start + (t - seg.old_start));
    }
    segments
        .iter()
        .filter(|s| s.old_end <= t)
        .max_by_key(|s| s.old_end)
        .map(|s| s.new_start + (s.old_end - s.old_start))
}

impl ProjectTimeline {
    /// Plans cutting `cuts` (source ms of the recording at `asset_path`) out of every V1 clip that
    /// uses that recording. Returns the new timeline and a report; `self` is not changed. Commit
    /// the result with [`crate::TimelineHistory::commit_timeline`] for a single undo step.
    ///
    /// Overlapping and touching cuts are merged, cuts outside the clip's source window are
    /// clamped (a transcript longer than the media is fine), and kept spans shorter than
    /// `opts.min_kept_ms` are widened. Captions, markers and overlays move with the picture;
    /// captions that fall entirely inside a removed range are dropped.
    pub fn plan_source_cuts(
        &self,
        asset_path: &Path,
        cuts: &[(u64, u64)],
        opts: &SourceCutOptions,
    ) -> Result<(Self, SourceCutReport), TimelineError> {
        self.require_v1_unlocked()?;
        if !self.video_clips.iter().any(|c| c.asset_path == asset_path) {
            return Err(TimelineError::InvalidOp(format!(
                "no V1 clip uses {}",
                asset_path.display()
            )));
        }
        let (even_scale, odd_scale) = opts.punch_in.unwrap_or((1.0, 1.0));
        for factor in [even_scale, odd_scale] {
            if !factor.is_finite() || !(0.5..=4.0).contains(&factor) {
                return Err(TimelineError::InvalidOp(format!(
                    "punch-in scale {factor} is outside 0.5..=4.0"
                )));
            }
        }

        // Punch-in gives the recording's clips exactly these two scales in turn, whatever they
        // had before, so running apply-cuts again never compounds.
        let punch_scale = opts.punch_in.map(|(even, odd)| {
            move |counter: usize| if counter.is_multiple_of(2) { even } else { odd }
        });

        let before_ms = self.total_duration_ms();
        let mut new_clips: Vec<VideoTrackClip> = Vec::with_capacity(self.video_clips.len());
        // For each new clip: (old clip index, source span offset in old clip, timeline length).
        let mut origin: Vec<(usize, u64)> = Vec::with_capacity(self.video_clips.len());
        let mut removed_ranges = Vec::new();
        let mut joins = 0usize;
        let mut piece_counter = 0usize;
        let mut removed_timeline_ms = 0u64;
        let mut rescaled_clips = 0usize;

        for (idx, clip) in self.video_clips.iter().enumerate() {
            if clip.asset_path != asset_path {
                new_clips.push(clip.clone());
                origin.push((idx, 0));
                continue;
            }
            let speed = safe_speed(clip.speed);
            let lo = clip.source_in_ms;
            let hi = clip.source_out_ms;
            let merged = normalize_ranges(cuts, lo, hi);
            if merged.is_empty() {
                let mut kept_whole = clip.clone();
                if let Some(scale_for) = &punch_scale {
                    kept_whole.transform.scale = scale_for(piece_counter);
                    if (kept_whole.transform.scale - clip.transform.scale).abs() > f32::EPSILON {
                        rescaled_clips += 1;
                    }
                }
                new_clips.push(kept_whole);
                origin.push((idx, 0));
                piece_counter += 1;
                continue;
            }
            let min_src = ((opts.min_kept_ms as f64) * speed).round() as u64;
            let frame_src_ms = 1000.0 * speed / f64::from(self.fps.clamp(1, 240));
            let kept = kept_spans(
                &merged,
                lo,
                hi,
                min_src,
                opts.snap_to_frames.then_some(frame_src_ms),
            );
            if kept.is_empty() {
                return Err(TimelineError::InvalidOp(format!(
                    "the cuts would remove all of clip {} ({}..{} ms)",
                    clip.clip_id, lo, hi
                )));
            }
            let removed_here = complement(&kept, lo, hi);
            removed_timeline_ms += removed_here
                .iter()
                .map(|&(s, e)| (((e - s) as f64) / speed).round() as u64)
                .sum::<u64>();
            removed_ranges.extend(removed_here);
            joins += kept.len() - 1;
            let last = kept.len() - 1;
            for (piece_idx, &span) in kept.iter().enumerate() {
                let mut piece = clip.clone();
                if piece_idx > 0 {
                    piece.clip_id = format!("clip-{}", ulid::Ulid::new());
                    piece.transition_in = TransitionKind::Cut;
                    piece.transition_ms = 0;
                    piece.fade_in_ms = 0;
                    piece.label = format!("{} [{}]", clip.label, piece_idx + 1);
                }
                if piece_idx < last {
                    piece.fade_out_ms = 0;
                }
                piece.source_in_ms = span.0;
                piece.source_out_ms = span.1;
                piece.keyframes = keyframes_for_span(clip, span);
                if let Some(scale_for) = &punch_scale {
                    piece.transform.scale = scale_for(piece_counter);
                    if (piece.transform.scale - clip.transform.scale).abs() > f32::EPSILON {
                        rescaled_clips += 1;
                    }
                }
                piece_counter += 1;
                let offset = (((span.0 - lo) as f64) / speed).round() as u64;
                new_clips.push(piece);
                origin.push((idx, offset));
            }
        }

        let mut next = self.clone();
        next.video_clips = new_clips;

        let mut segments = Vec::with_capacity(next.video_clips.len());
        let mut kept_report = Vec::new();
        for (new_idx, &(old_idx, offset)) in origin.iter().enumerate() {
            let clip = &next.video_clips[new_idx];
            let len = clip.effective_duration_ms();
            let old_start = self.clip_start_ms(old_idx) + offset;
            let new_start = next.clip_start_ms(new_idx);
            segments.push(Segment {
                old_start,
                old_end: old_start + len,
                new_start,
            });
            if clip.asset_path == asset_path {
                kept_report.push(KeptSpan {
                    clip_id: clip.clip_id.clone(),
                    source_in_ms: clip.source_in_ms,
                    source_out_ms: clip.source_out_ms,
                    timeline_start_ms: new_start,
                    speed: clip.speed,
                    scale: clip.transform.scale,
                });
            }
        }
        let after_video_ms = next.clip_start_ms(next.video_clips.len());

        let caption_count = next.captions.len();
        next.captions = self
            .captions
            .iter()
            .filter_map(|cap| {
                let start = map_start(&segments, cap.start_ms)?;
                let end = map_end(&segments, cap.end_ms)?;
                (end > start).then(|| {
                    let mut moved = cap.clone();
                    moved.start_ms = start;
                    moved.end_ms = end;
                    moved
                })
            })
            .collect();
        let captions_dropped = caption_count - next.captions.len();
        for marker in &mut next.markers {
            marker.timeline_ms = map_start(&segments, marker.timeline_ms).unwrap_or(after_video_ms);
        }
        let old_video_end = self.clip_start_ms(self.video_clips.len());
        let mut overlays_dropped = Vec::new();
        next.overlays = self
            .overlays
            .iter()
            .filter_map(|ov| {
                let start = map_start(&segments, ov.start_ms);
                let end = map_end(&segments, ov.start_ms.saturating_add(ov.duration_ms));
                match (start, end) {
                    (Some(start), Some(end)) if end > start => {
                        let mut moved = ov.clone();
                        moved.start_ms = start;
                        moved.duration_ms = end - start;
                        Some(moved)
                    }
                    // Started past the end of the old video: keep it past the end of the new one.
                    (None, _) if ov.start_ms >= old_video_end => {
                        let mut moved = ov.clone();
                        moved.start_ms = after_video_ms;
                        Some(moved)
                    }
                    _ => {
                        overlays_dropped.push(ov.overlay_id.clone());
                        None
                    }
                }
            })
            .collect();

        for (track, label, moved) in [
            ("C1", "captions", next.captions != self.captions),
            ("V2", "overlays", next.overlays != self.overlays),
        ] {
            if moved && self.is_track_locked(track) {
                return Err(TimelineError::InvalidOp(format!(
                    "track {track} ({label}) is locked and the cut would move it: unlock {track} and run again"
                )));
            }
        }

        let after_ms = next.total_duration_ms();
        let removed_recording_ms = removed_ranges.iter().map(|&(s, e)| e - s).sum::<u64>();
        let report = SourceCutReport {
            asset_path: asset_path.to_path_buf(),
            cuts: removed_ranges.len(),
            removed_ranges_ms: removed_ranges,
            joins,
            removed_recording_ms,
            removed_timeline_ms,
            rescaled_clips,
            before_ms,
            after_ms,
            short_spans_removed: 0,
            captions_dropped,
            overlays_dropped,
            kept: kept_report,
        };
        Ok((next, report))
    }

    /// Finds the V1 asset to cut. With `input`, returns the V1 asset path that names the same
    /// file (paths relative to `project_dir` are resolved), or `None` when V1 does not use it.
    /// Without `input`, V1 must use exactly one asset.
    pub fn find_v1_asset(
        &self,
        project_dir: &Path,
        input: Option<&Path>,
    ) -> Result<Option<PathBuf>, TimelineError> {
        let mut assets: Vec<&PathBuf> = Vec::new();
        for clip in &self.video_clips {
            if !assets.contains(&&clip.asset_path) {
                assets.push(&clip.asset_path);
            }
        }
        let resolve = |p: &Path| {
            let abs = if p.is_absolute() {
                p.to_path_buf()
            } else {
                project_dir.join(p)
            };
            std::fs::canonicalize(&abs).unwrap_or(abs)
        };
        match input {
            Some(wanted) => {
                let wanted_abs = resolve(wanted);
                Ok(assets
                    .into_iter()
                    .find(|a| a.as_path() == wanted || resolve(a) == wanted_abs)
                    .cloned())
            }
            None => match assets.as_slice() {
                [only] => Ok(Some((*only).clone())),
                [] => Err(TimelineError::InvalidOp(
                    "V1 is empty: pass the recording with --input".to_owned(),
                )),
                many => Err(TimelineError::InvalidOp(format!(
                    "V1 uses {} different files: pass the recording with --input",
                    many.len()
                ))),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CaptionClip, OverlayClip, OverlayKind, TimelineHistory, TimelineMarker};

    fn rec() -> PathBuf {
        PathBuf::from("inputs/rec.mp4")
    }

    fn timeline_with(dur_ms: u64) -> ProjectTimeline {
        let mut tl = ProjectTimeline::default();
        tl.video_clips
            .push(VideoTrackClip::new(rec(), "rec".to_owned(), dur_ms));
        tl
    }

    fn exact() -> SourceCutOptions {
        SourceCutOptions {
            snap_to_frames: false,
            ..SourceCutOptions::default()
        }
    }

    fn spans(report: &SourceCutReport) -> Vec<(u64, u64)> {
        report
            .kept
            .iter()
            .map(|k| (k.source_in_ms, k.source_out_ms))
            .collect()
    }

    #[test]
    fn cuts_middle_start_and_end_into_kept_spans() {
        let tl = timeline_with(10_000);
        let cuts = [(0, 500), (3_000, 4_000), (9_000, 10_000)];
        let (next, report) = tl.plan_source_cuts(&rec(), &cuts, &exact()).expect("plan");
        assert_eq!(spans(&report), vec![(500, 3_000), (4_000, 9_000)]);
        assert_eq!(report.cuts, 3);
        assert_eq!(report.joins, 1);
        assert_eq!(report.removed_recording_ms, 2_500);
        assert_eq!(report.before_ms, 10_000);
        assert_eq!(report.after_ms, 7_500);
        assert_eq!(next.video_clips.len(), 2);
        assert_eq!(next.video_clips[1].transition_in, TransitionKind::Cut);
        assert_eq!(next.video_clips[0].clip_id, tl.video_clips[0].clip_id);
        // The recording is referenced, never replaced.
        assert!(next.video_clips.iter().all(|c| c.asset_path == rec()));
    }

    #[test]
    fn kept_spans_hold_whole_frames_so_sound_and_picture_stay_in_sync() {
        let tl = timeline_with(20_000); // default 30 fps
        let cuts = [(1_010, 2_345), (5_017, 6_002), (9_999, 12_121)];
        let (_next, report) = tl
            .plan_source_cuts(&rec(), &cuts, &SourceCutOptions::default())
            .expect("plan");
        let frame = 1000.0 / 30.0;
        for k in &report.kept {
            for edge in [k.source_in_ms, k.source_out_ms] {
                if edge == 0 || edge == 20_000 {
                    continue;
                }
                let frames = edge as f64 / frame - 0.5;
                assert!(
                    (frames - frames.round()).abs() * frame <= 0.5,
                    "edge {edge} ms is not halfway between two 30 fps frames"
                );
            }
        }
        // Total kept length is whole frames too, within 1 ms of rounding per span.
        let kept_ms: u64 = report
            .kept
            .iter()
            .map(|k| k.source_out_ms - k.source_in_ms)
            .sum();
        let frames = kept_ms as f64 / frame;
        assert!((frames - frames.round()).abs() * frame <= report.kept.len() as f64);
    }

    #[test]
    fn short_word_between_cuts_is_widened() {
        let tl = timeline_with(4_000);
        let (_, report) = tl
            .plan_source_cuts(
                &rec(),
                &[(750, 1665), (1830, 2765)],
                &SourceCutOptions::default(),
            )
            .expect("plan");
        assert_eq!(report.short_spans_removed, 0);
        let piece = &report.kept[1];
        assert!(piece.source_in_ms <= 1700 && piece.source_out_ms >= 1780);
        assert!(piece.source_out_ms - piece.source_in_ms >= 200);
    }

    #[test]
    fn overlapping_cuts_merge_and_short_spans_are_widened() {
        let tl = timeline_with(10_000);
        // Overlap (1000..2500 with 2000..3000) and a 150 ms island between 3000 and 3150.
        let cuts = [(1_000, 2_500), (2_000, 3_000), (3_150, 4_000)];
        let (_next, report) = tl.plan_source_cuts(&rec(), &cuts, &exact()).expect("plan");
        assert_eq!(
            spans(&report),
            vec![(0, 1_000), (2_975, 3_175), (4_000, 10_000)]
        );
        assert_eq!(report.short_spans_removed, 0);
        assert_eq!(
            report.removed_ranges_ms,
            vec![(1_000, 2_975), (3_175, 4_000)]
        );
        assert_eq!(report.cuts, 2);
        assert_eq!(report.removed_recording_ms, 2_800);
    }

    #[test]
    fn transcript_longer_than_media_is_clamped_and_full_removal_refused() {
        let tl = timeline_with(5_000);
        let (_next, report) = tl
            .plan_source_cuts(&rec(), &[(4_500, 9_000), (12_000, 13_000)], &exact())
            .expect("plan");
        assert_eq!(spans(&report), vec![(0, 4_500)]);
        assert_eq!(report.removed_recording_ms, 500);
        let err = tl
            .plan_source_cuts(&rec(), &[(0, 5_000)], &exact())
            .expect_err("removing everything must fail");
        assert!(err.to_string().contains("remove all"));
    }

    #[test]
    fn double_speed_cut_maps_source_words_and_existing_timeline_captions() {
        let mut tl = timeline_with(6000);
        tl.video_clips[0].speed = 2.0;
        tl.captions.push(CaptionClip {
            cue_id: "word".into(),
            start_ms: 1300,
            end_ms: 1400,
            text: "kept".into(),
        });
        let (next, report) = tl
            .plan_source_cuts(&rec(), &[(0, 2000)], &exact())
            .expect("plan");
        assert_eq!(spans(&report), [(2000, 6000)]);
        assert_eq!(report.map_source_range(2600, 2800), Some((300, 400)));
        assert_eq!(
            next.captions,
            [CaptionClip {
                start_ms: 300,
                end_ms: 400,
                ..tl.captions[0].clone()
            }]
        );
    }

    #[test]
    fn captions_markers_follow_the_cut_and_words_map_to_new_time() {
        let mut tl = timeline_with(10_000);
        tl.captions = vec![
            CaptionClip {
                cue_id: "a".into(),
                start_ms: 1_000,
                end_ms: 2_000,
                text: "kept before".into(),
            },
            CaptionClip {
                cue_id: "b".into(),
                start_ms: 3_200,
                end_ms: 3_800,
                text: "inside the cut".into(),
            },
            CaptionClip {
                cue_id: "c".into(),
                start_ms: 5_000,
                end_ms: 6_000,
                text: "kept after".into(),
            },
            CaptionClip {
                cue_id: "d".into(),
                start_ms: 2_500,
                end_ms: 4_500,
                text: "straddles".into(),
            },
        ];
        tl.markers = vec![TimelineMarker {
            marker_id: "m".into(),
            timeline_ms: 3_500,
            label: "in cut".into(),
        }];
        let (next, report) = tl
            .plan_source_cuts(&rec(), &[(3_000, 4_000)], &exact())
            .expect("plan");
        let by_id = |id: &str| next.captions.iter().find(|c| c.cue_id == id).cloned();
        assert_eq!(
            by_id("a").map(|c| (c.start_ms, c.end_ms)),
            Some((1_000, 2_000))
        );
        assert!(by_id("b").is_none());
        assert_eq!(
            by_id("c").map(|c| (c.start_ms, c.end_ms)),
            Some((4_000, 5_000))
        );
        assert_eq!(
            by_id("d").map(|c| (c.start_ms, c.end_ms)),
            Some((2_500, 3_500))
        );
        assert_eq!(report.captions_dropped, 1);
        assert_eq!(next.markers[0].timeline_ms, 3_000);
        assert_eq!(report.map_source_range(5_000, 5_400), Some((4_000, 4_400)));
        assert_eq!(report.map_source_range(3_100, 3_300), None);
    }

    #[test]
    fn punch_in_alternates_scale_and_commit_is_one_undo_step() {
        let tl = timeline_with(10_000);
        let mut hist = TimelineHistory::new(tl);
        let opts = SourceCutOptions {
            punch_in: Some((1.0, 1.2)),
            ..exact()
        };
        let (next, report) = hist
            .current
            .timeline
            .plan_source_cuts(&rec(), &[(2_000, 3_000), (6_000, 7_000)], &opts)
            .expect("plan");
        let scales: Vec<f32> = report.kept.iter().map(|k| k.scale).collect();
        assert_eq!(scales, vec![1.0, 1.2, 1.0]);
        let rev = hist.commit_timeline("test", "apply cuts", next);

        // Running again with a new cut and the same punch-in must not compound (no 1.44).
        let (again, report) = hist
            .current
            .timeline
            .plan_source_cuts(
                &rec(),
                &[(2_000, 3_000), (4_000, 4_500), (6_000, 7_000)],
                &opts,
            )
            .expect("plan again");
        let scales: Vec<f32> = report.kept.iter().map(|k| k.scale).collect();
        assert_eq!(scales, vec![1.0, 1.2, 1.0, 1.2]);
        assert!(again.video_clips.iter().all(|c| c.transform.scale <= 1.2));
        assert_eq!(rev, 2);
        assert_eq!(hist.current.timeline.video_clips.len(), 3);
        assert_eq!(hist.undo(), Some(1));
        assert_eq!(hist.current.timeline.video_clips.len(), 1);
    }

    #[test]
    fn applying_the_same_cuts_twice_changes_nothing_more() {
        let tl = timeline_with(10_000);
        let cuts = [(2_000, 3_000)];
        let (once, _) = tl.plan_source_cuts(&rec(), &cuts, &exact()).expect("first");
        let (twice, report) = once
            .plan_source_cuts(&rec(), &cuts, &exact())
            .expect("second");
        assert_eq!(report.removed_recording_ms, 0);
        assert_eq!(report.cuts, 0);
        assert_eq!(twice.total_duration_ms(), once.total_duration_ms());

        // Same with frame snapping on: the cut edges moved, the leftovers must not cut again.
        let cuts = [(2_000, 3_000), (5_010, 5_990)];
        let (once, first) = tl
            .plan_source_cuts(&rec(), &cuts, &SourceCutOptions::default())
            .expect("first snapped");
        assert_eq!(first.cuts, 2);
        let (twice, report) = once
            .plan_source_cuts(&rec(), &cuts, &SourceCutOptions::default())
            .expect("second snapped");
        assert_eq!(
            report.removed_recording_ms, 0,
            "{:?}",
            report.removed_ranges_ms
        );
        assert_eq!(twice.total_duration_ms(), once.total_duration_ms());
    }

    #[test]
    fn find_v1_asset_requires_input_when_ambiguous() {
        let mut tl = timeline_with(1_000);
        let dir = Path::new("/nonexistent-project");
        assert_eq!(tl.find_v1_asset(dir, None).expect("one"), Some(rec()));
        assert_eq!(
            tl.find_v1_asset(dir, Some(Path::new("/nonexistent-project/inputs/rec.mp4")))
                .expect("match"),
            Some(rec())
        );
        tl.video_clips.push(VideoTrackClip::new(
            PathBuf::from("b.mp4"),
            "b".into(),
            1_000,
        ));
        assert!(tl.find_v1_asset(dir, None).is_err());
        assert_eq!(
            tl.find_v1_asset(dir, Some(Path::new("other.mp4")))
                .expect("none"),
            None
        );
    }

    #[test]
    fn review_1_punch_in_pair_means_exactly_those_two_scales() {
        let tl = timeline_with(10_000);
        let first = SourceCutOptions {
            punch_in: Some((1.2, 1.4)),
            ..exact()
        };
        let (once, report) = tl
            .plan_source_cuts(&rec(), &[(2_000, 3_000), (6_000, 7_000)], &first)
            .expect("plan");
        let scales: Vec<f32> = report.kept.iter().map(|k| k.scale).collect();
        assert_eq!(scales, vec![1.2, 1.4, 1.2]);
        let second = SourceCutOptions {
            punch_in: Some((1.0, 1.15)),
            ..exact()
        };
        let (_twice, report) = once
            .plan_source_cuts(&rec(), &[(4_000, 4_500)], &second)
            .expect("plan again");
        let scales: Vec<f32> = report.kept.iter().map(|k| k.scale).collect();
        assert_eq!(scales, vec![1.0, 1.15, 1.0, 1.15]);
    }

    #[test]
    fn review_2_punch_in_applies_without_new_cuts() {
        let tl = timeline_with(10_000);
        let (cut, _) = tl
            .plan_source_cuts(&rec(), &[(2_000, 3_000)], &exact())
            .expect("cut");
        let opts = SourceCutOptions {
            punch_in: Some((1.0, 1.2)),
            ..exact()
        };
        let (next, report) = cut
            .plan_source_cuts(&rec(), &[(2_000, 3_000)], &opts)
            .expect("re-punch");
        assert_eq!(report.removed_recording_ms, 0);
        assert_eq!(report.rescaled_clips, 1);
        assert!(report.changes_timeline());
        let scales: Vec<f32> = next.video_clips.iter().map(|c| c.transform.scale).collect();
        assert_eq!(scales, vec![1.0, 1.2]);
    }

    #[test]
    fn review_3_locked_caption_or_overlay_track_refuses_and_changes_nothing() {
        let mut tl = timeline_with(10_000);
        tl.captions.push(CaptionClip {
            cue_id: "c".into(),
            start_ms: 7_000,
            end_ms: 7_800,
            text: "after the cut".into(),
        });
        tl.overlays.push(OverlayClip {
            overlay_id: "o".into(),
            kind: OverlayKind::TextTitle,
            source_or_text: "Title".into(),
            start_ms: 7_000,
            duration_ms: 1_000,
            x_norm: 0.5,
            y_norm: 0.5,
            scale: 1.0,
            opacity: 1.0,
        });
        for track in ["C1", "V2"] {
            let mut locked = tl.clone();
            locked.tracks.push(crate::TrackState {
                locked: true,
                ..crate::TrackState::new(track)
            });
            let before = locked.clone();
            let err = locked
                .plan_source_cuts(&rec(), &[(2_000, 3_000)], &exact())
                .expect_err("locked track must refuse");
            assert!(err.to_string().contains(track), "{err}");
            assert_eq!(locked, before);
        }
        // A locked caption track with nothing on it that moves is fine.
        let mut quiet = timeline_with(10_000);
        quiet.tracks.push(crate::TrackState {
            locked: true,
            ..crate::TrackState::new("C1")
        });
        assert!(
            quiet
                .plan_source_cuts(&rec(), &[(2_000, 3_000)], &exact())
                .is_ok()
        );
    }

    #[test]
    fn review_4_reports_recording_and_timeline_time_removed() {
        let mut tl = timeline_with(10_000);
        tl.video_clips[0].speed = 2.0;
        let (_next, report) = tl
            .plan_source_cuts(&rec(), &[(2_000, 3_000)], &exact())
            .expect("plan");
        assert_eq!(report.removed_recording_ms, 1_000);
        assert_eq!(report.removed_timeline_ms, 500);
        assert_eq!(report.before_ms - report.after_ms, 500);
    }

    #[test]
    fn review_5_overlays_across_a_cut_shorten_and_inside_a_cut_are_dropped() {
        let mut tl = timeline_with(10_000);
        let overlay = |id: &str, start_ms: u64, duration_ms: u64| OverlayClip {
            overlay_id: id.into(),
            kind: OverlayKind::TextTitle,
            source_or_text: id.into(),
            start_ms,
            duration_ms,
            x_norm: 0.5,
            y_norm: 0.5,
            scale: 1.0,
            opacity: 1.0,
        };
        tl.overlays = vec![
            overlay("across", 3_000, 4_000),
            overlay("inside", 4_200, 1_000),
            overlay("tail", 9_600, 300),
        ];
        let (next, report) = tl
            .plan_source_cuts(&rec(), &[(4_000, 6_000), (9_500, 10_000)], &exact())
            .expect("plan");
        let by_id = |id: &str| next.overlays.iter().find(|o| o.overlay_id == id);
        // 3000..7000 now runs 3000..5000: it still ends on the moment at source 7000.
        let across = by_id("across").expect("kept");
        assert_eq!((across.start_ms, across.duration_ms), (3_000, 2_000));
        assert!(by_id("inside").is_none());
        assert!(by_id("tail").is_none());
        assert_eq!(
            report.overlays_dropped,
            vec!["inside".to_owned(), "tail".to_owned()]
        );
    }

    fn cut_before_credits() -> (ProjectTimeline, SourceCutReport) {
        let mut tl = timeline_with(10_000);
        tl.overlays.push(OverlayClip {
            overlay_id: "credits".into(),
            kind: OverlayKind::TextTitle,
            source_or_text: "Credits".into(),
            start_ms: 10_000,
            duration_ms: 800,
            x_norm: 0.5,
            y_norm: 0.5,
            scale: 1.0,
            opacity: 1.0,
        });
        tl.plan_source_cuts(&rec(), &[(4000, 6000), (9500, 10_000)], &exact())
            .expect("plan")
    }

    #[test]
    fn overlay_starting_at_old_video_end_survives_cut() {
        let (next, report) = cut_before_credits();
        assert_eq!(report.overlays_dropped, Vec::<String>::new());
        assert_eq!(next.overlays.len(), 1);
        let credits = &next.overlays[0];
        assert_eq!(credits.overlay_id, "credits");
        assert_eq!(credits.duration_ms, 800);
    }

    #[test]
    fn credits_at_old_video_end_follow_new_video_end() {
        let (next, _) = cut_before_credits();
        assert_eq!(next.clip_start_ms(next.video_clips.len()), 7500);
        assert_eq!(next.overlays[0].start_ms, 7500);
    }

    #[test]
    fn review_6_keyframe_ramps_get_interpolated_values_at_new_edges() {
        let mut tl = timeline_with(12_000);
        let kf = |time_ms: u64, value: f32| ClipKeyframe {
            time_ms,
            property: "scale".into(),
            value,
            easing: crate::KeyframeEasing::Linear,
        };
        tl.video_clips[0].keyframes = vec![kf(0, 1.0), kf(5_000, 1.5), kf(11_000, 2.0)];
        let (next, _report) = tl
            .plan_source_cuts(&rec(), &[(2_000, 3_000), (8_000, 9_000)], &exact())
            .expect("plan");
        let pieces: Vec<Vec<(u64, f32)>> = next
            .video_clips
            .iter()
            .map(|c| c.keyframes.iter().map(|k| (k.time_ms, k.value)).collect())
            .collect();
        assert_eq!(pieces[0], vec![(0, 1.0), (2_000, 1.2)]);
        // 3000..8000: starts at 1.3, keeps the 5000 key at 2000, ends at 8000 = 1.75.
        assert_eq!(pieces[1], vec![(0, 1.3), (2_000, 1.5), (5_000, 1.75)]);
        // 9000..12000: starts at 9000 = 1.833, keeps the 11000 key, holds 2.0 to the end.
        assert_eq!(pieces[2].len(), 3);
        assert!((pieces[2][0].1 - 1.833_333).abs() < 1e-3, "{:?}", pieces[2]);
        assert_eq!(pieces[2][1], (2_000, 2.0));
        assert_eq!(pieces[2][2], (3_000, 2.0));
    }
}
