//! Pure direct-manipulation `NLE` geometry helpers for magnetic snapping,
//! edge-trim previewing, and slip-edit clamping.

use crate::{ProjectTimeline, VideoTrackClip};
use serde::{Deserialize, Serialize};

const MIN_CLIP_SOURCE_MS: u64 = 100;

/// Which edge of a video clip is being trimmed during a direct-manipulation drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrimEdge {
    Left,
    Right,
}

/// Preview result for an interactive edge trim, including whether magnetic snapping engaged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrimPreview {
    pub source_in_ms: u64,
    pub source_out_ms: u64,
    pub snapped_ms: Option<u64>,
    pub valid: bool,
}

/// Collects sorted, deduplicated magnetic snap timestamps (in milliseconds) across the
/// timeline origin, playhead, clip boundaries, overlays, audio beds, and markers.
pub fn build_snap_points_ms(
    timeline: &ProjectTimeline,
    playhead_ms: u64,
    excluded_clip_id: Option<&str>,
) -> Vec<u64> {
    let mut points = Vec::with_capacity(
        2 + timeline.video_clips.len() * 2
            + timeline.overlays.len() * 2
            + timeline.audio_tracks.len() * 2
            + timeline.markers.len(),
    );
    points.push(0);
    points.push(playhead_ms);

    for (idx, clip) in timeline.video_clips.iter().enumerate() {
        if excluded_clip_id == Some(clip.clip_id.as_str()) {
            continue;
        }
        let start = timeline.clip_start_ms(idx);
        let end = start.saturating_add(clip.effective_duration_ms());
        points.push(start);
        points.push(end);
    }

    for overlay in &timeline.overlays {
        points.push(overlay.start_ms);
        points.push(overlay.start_ms.saturating_add(overlay.duration_ms));
    }

    for track in &timeline.audio_tracks {
        points.push(track.start_ms);
        points.push(track.start_ms.saturating_add(track.duration_ms));
    }

    for marker in &timeline.markers {
        points.push(marker.timeline_ms);
    }

    points.sort_unstable();
    points.dedup();
    points
}

/// Snaps `proposed_ms` to the nearest timestamp in `snap_points` within `threshold_ms`.
/// Returns `(resolved_ms, Some(snap_target))` when snapped, or `(proposed_ms, None)` otherwise.
pub fn snap_timeline_ms(
    proposed_ms: u64,
    snap_points: &[u64],
    threshold_ms: u64,
) -> (u64, Option<u64>) {
    let mut best: Option<(u64, u64)> = None;
    for &point in snap_points {
        let distance = proposed_ms.abs_diff(point);
        if distance <= threshold_ms {
            let replace = best.is_none_or(|(best_dist, best_pt)| {
                distance < best_dist || (distance == best_dist && point < best_pt)
            });
            if replace {
                best = Some((distance, point));
            }
        }
    }
    match best {
        Some((_, target)) => (target, Some(target)),
        None => (proposed_ms, None),
    }
}

/// Computes a non-mutating `TrimPreview` when dragging a clip's `Left` or `Right` edge by
/// `delta_ms` in timeline milliseconds, respecting clip playback speed, source bounds, and
/// optional magnetic snapping.
#[allow(clippy::too_many_arguments)]
pub fn preview_trim_edge(
    clip: &VideoTrackClip,
    clip_start_ms: u64,
    edge: TrimEdge,
    delta_ms: i64,
    source_total_ms: Option<u64>,
    snap_points: &[u64],
    snap_threshold_ms: u64,
    snapping: bool,
) -> TrimPreview {
    let speed = if clip.speed.is_finite() && clip.speed > 0.05 {
        f64::from(clip.speed)
    } else {
        1.0
    };
    let clip_end_ms = clip_start_ms.saturating_add(clip.effective_duration_ms());

    match edge {
        TrimEdge::Left => {
            let proposed_tl = clip_start_ms.saturating_add_signed(delta_ms);
            let (resolved_tl, snapped_ms) = if snapping {
                snap_timeline_ms(proposed_tl, snap_points, snap_threshold_ms)
            } else {
                (proposed_tl, None)
            };
            let delta_tl_f64 = if resolved_tl >= clip_start_ms {
                (resolved_tl - clip_start_ms) as f64
            } else {
                -((clip_start_ms - resolved_tl) as f64)
            };
            let delta_src = (delta_tl_f64 * speed).round() as i64;
            let max_in = clip.source_out_ms.saturating_sub(MIN_CLIP_SOURCE_MS);
            let source_in_ms = clip.source_in_ms.saturating_add_signed(delta_src).min(max_in);
            let source_out_ms = source_total_ms.map_or(clip.source_out_ms, |total| {
                clip.source_out_ms.min(total)
            });
            let valid = source_out_ms.saturating_sub(source_in_ms) >= MIN_CLIP_SOURCE_MS;
            TrimPreview {
                source_in_ms,
                source_out_ms,
                snapped_ms,
                valid,
            }
        }
        TrimEdge::Right => {
            let proposed_tl = clip_end_ms.saturating_add_signed(delta_ms);
            let (resolved_tl, snapped_ms) = if snapping {
                snap_timeline_ms(proposed_tl, snap_points, snap_threshold_ms)
            } else {
                (proposed_tl, None)
            };
            let delta_tl_f64 = if resolved_tl >= clip_end_ms {
                (resolved_tl - clip_end_ms) as f64
            } else {
                -((clip_end_ms - resolved_tl) as f64)
            };
            let delta_src = (delta_tl_f64 * speed).round() as i64;
            let min_out = clip.source_in_ms.saturating_add(MIN_CLIP_SOURCE_MS);
            let mut source_out_ms = clip
                .source_out_ms
                .saturating_add_signed(delta_src)
                .max(min_out);
            if let Some(total) = source_total_ms {
                source_out_ms = source_out_ms.min(total);
            }
            let source_in_ms = clip.source_in_ms;
            let valid = source_out_ms.saturating_sub(source_in_ms) >= MIN_CLIP_SOURCE_MS;
            TrimPreview {
                source_in_ms,
                source_out_ms,
                snapped_ms,
                valid,
            }
        }
    }
}

/// Computes `(source_in_ms, source_out_ms)` for a slip edit shifting the source window by
/// `delta_source_ms` while preserving clip duration and clamping within `0..=source_total_ms`.
pub fn preview_slip_clip(
    clip: &VideoTrackClip,
    delta_source_ms: i64,
    source_total_ms: Option<u64>,
) -> (u64, u64) {
    let span = clip.source_out_ms.saturating_sub(clip.source_in_ms);
    let shifted_in = clip.source_in_ms.saturating_add_signed(delta_source_ms);
    if let Some(total) = source_total_ms {
        let max_in = total.saturating_sub(span);
        let clamped_in = shifted_in.min(max_in);
        let clamped_out = clamped_in.saturating_add(span).min(total);
        (clamped_in, clamped_out)
    } else {
        (shifted_in, shifted_in.saturating_add(span))
    }
}
