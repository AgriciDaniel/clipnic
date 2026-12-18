//! `V1` video filmstrip track: duration-aligned clips, decoded frame tiles or compact `Bars` mode,
//! direct-manipulation trim/slip handles, double-click split, keyframe diamond markers,
//! per-track visibility/lock handling, and cut-seam transition pills.

use super::{
    PreviewSizeMode, TRACK_INSET_LEFT_PX, TRACK_INSET_RIGHT_PX, TimelineInspectorMode,
    TimelineUiState, TrackKind,
};
use crate::state::StudioApp;
use crate::theme::{MONO_FONT, Palette};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vh_timeline::{ClipKeyframe, MotionPreset, TransitionKind, VideoTrackClip, edit_model::TrimEdge};

#[cfg(test)]
std::thread_local! {
    static TEST_BUILT_CLIPS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_DEFAULT_KF_MARKERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_test_built_clips() {
    TEST_BUILT_CLIPS.with(|slot| slot.borrow_mut().clear());
}

#[cfg(test)]
pub(crate) fn take_test_built_clips() -> Vec<usize> {
    TEST_BUILT_CLIPS.with(|slot| std::mem::take(&mut *slot.borrow_mut()))
}

#[cfg(test)]
fn take_test_default_kf_markers() -> usize {
    TEST_DEFAULT_KF_MARKERS.with(|slot| slot.replace(0))
}

fn default_keyframe_marker_fracs(
    keyframes: &[ClipKeyframe],
    clip_dur_ms: u64,
    clip_width_px: f32,
) -> Vec<f32> {
    if keyframes.is_empty() {
        return Vec::new();
    }
    let mut times: Vec<u64> = keyframes.iter().map(|kf| kf.time_ms).collect();
    times.sort_unstable();
    times.dedup();

    let clip_dur_f = clip_dur_ms.max(1) as f32;
    let min_gap_frac = (5.0 / clip_width_px.max(1.0)).clamp(0.0, 0.25);
    let mut out = Vec::with_capacity(times.len().min(64));
    let mut last_frac: Option<f32> = None;
    for t_ms in times {
        let frac = (t_ms as f32 / clip_dur_f).clamp(0.03, 0.97);
        if last_frac.is_none_or(|prev| frac - prev >= min_gap_frac) {
            out.push(frac);
            last_frac = Some(frac);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_video_track(
    app: &StudioApp,
    ui: &TimelineUiState,
    v1_locked: bool,
    starts: &[u64],
    dur_f: f32,
    track_width_px: f32,
    vis_min_frac: f32,
    vis_max_frac: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let timeline = &app.timeline_history.current.timeline;
    let lane_h = ui.preview_size_mode.v1_height_px(app.studio_narrow);
    let lane_opacity = ui.track_lane_opacity(TrackKind::V1);
    let clip_range = super::visible_clip_range(
        &timeline.video_clips,
        starts,
        dur_f,
        vis_min_frac,
        vis_max_frac,
    );
    let seam_range =
        super::visible_seam_range(starts, dur_f, 0.04, 0.94, vis_min_frac, vis_max_frac);

    div()
        .w_full()
        .h(px(lane_h))
        .rounded(px(9.0))
        .bg(p.well)
        .relative()
        .overflow_hidden()
        .opacity(lane_opacity)
        // The inset endpoints and half-pixel seams fall outside clip bodies.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                app.click_timeline(ev);
                let timeline = &app.timeline_history.current.timeline;
                let starts = app
                    .timeline_layout_cache
                    .borrow_mut()
                    .starts_for(app, app.effective_total_duration_ms());
                let index = starts
                    .partition_point(|start| *start <= app.playhead_ms)
                    .saturating_sub(1);
                if let Some(clip) = timeline.video_clips.get(index) {
                    app.selected_timeline_clip_id = Some(clip.clip_id.clone());
                }
                cx.notify();
            }),
        )
        .when(v1_locked, |el| {
            el.border_1().border_color(p.dot_amber.opacity(0.35))
        })
        .when(timeline.video_clips.is_empty(), |el| {
            el.flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .text_color(p.text_muted)
                .child("Add a clip from Media")
        })
        .when(!timeline.video_clips.is_empty(), |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(TRACK_INSET_LEFT_PX))
                    .right(px(TRACK_INSET_RIGHT_PX))
                    .children(clip_range.map(|i| {
                        render_video_clip(
                            app,
                            ui,
                            v1_locked,
                            i,
                            &timeline.video_clips[i],
                            starts,
                            dur_f,
                            track_width_px,
                            p,
                            cx,
                        )
                    }))
                    // Compact cut-seam transition pills centered vertically on the seam so top borders stay intact
                    .children(seam_range.map(|i| {
                        render_seam_transition_pill(
                            app,
                            v1_locked,
                            lane_h,
                            i,
                            &timeline.video_clips[i],
                            starts[i],
                            dur_f,
                            p,
                            cx,
                        )
                    })),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_video_clip(
    app: &StudioApp,
    ui: &TimelineUiState,
    v1_locked: bool,
    i: usize,
    clip: &VideoTrackClip,
    starts: &[u64],
    dur_f: f32,
    track_width_px: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    #[cfg(test)]
    TEST_BUILT_CLIPS.with(|slot| slot.borrow_mut().push(i));
    let timeline = &app.timeline_history.current.timeline;
    let clip_id = clip.clip_id.clone();
    let clip_id_l = clip.clip_id.clone();
    let clip_id_r = clip.clip_id.clone();
    let selected = app.selected_timeline_clip_id.as_deref() == Some(clip.clip_id.as_str());
    let agent_touched = app.agent_touched_clips.contains(&clip.clip_id);
    let (_, clip_dur, left_frac, width_frac) =
        super::clip_visual_span(&timeline.video_clips, starts, i, dur_f);
    let show_label = width_frac * track_width_px >= 56.;
    let missing = app.missing_media.contains(&clip.asset_path);
    let name = if missing {
        format!("Missing: {}", clip.asset_path.file_name().unwrap_or_default().to_string_lossy())
    } else {
        clip.label.clone()
    };
    let label = name.clone();
    let tiles = app.clip_filmstrips.get(&clip.clip_id);
    let bars_mode = ui.preview_size_mode == PreviewSizeMode::Bars;
    let show_keyframes = ui.inspector_mode == TimelineInspectorMode::Keyframes;
    let has_motion = clip.transform.motion_preset != MotionPreset::None
        || clip.transform.ken_burns_end_scale.is_some();

    div()
        .id(SharedString::from(format!("tl-v1-clip-{i}")))
        .tooltip(move |w, cx| {
            gpui_kit::component::tooltip::Tooltip::new(name.clone()).build(w, cx)
        })
        .absolute()
        .top(px(2.0))
        .bottom(px(2.0))
        .left(relative(left_frac))
        .w(relative(width_frac))
        .px(px(0.5))
        .child(
            div()
                .size_full()
                .rounded(px(crate::views::metrics::RADIUS_CLIP))
                .overflow_hidden()
                .relative()
                .cursor_pointer()
                .bg(if bars_mode {
                    p.surface_active
                } else {
                    p.surface_elevated
                })
                .border_1()
                .border_color(if selected { p.primary } else { p.hairline_strong })
                .when(agent_touched && !selected, |el| {
                    el.border_2().border_color(p.text_secondary)
                })
                .when(missing, |el| el.border_1().border_color(p.warning_text))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                        this.agent_touched_clips.remove(&clip_id);
                        this.selected_timeline_clip_id = Some(clip_id.clone());
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            if v1_locked {
                                this.show_notice("Track V1 is locked");
                            } else {
                                this.scrub_timeline_from_x(f32::from(ev.position.x));
                                this.timeline_split_at_playhead();
                            }
                        } else if ev.modifiers.alt {
                            if v1_locked {
                                this.show_notice("Track V1 is locked");
                            } else {
                                this.start_clip_slip(clip_id.clone(), f32::from(ev.position.x));
                            }
                        } else {
                            this.click_timeline(ev);
                        }
                        cx.notify();
                    }),
                )
                // Decoded filmstrip frame tiles (hidden in compact Bars mode)
                .when(!bars_mode && !missing, |clip_el| {
                    clip_el.child(div().size_full().h_flex().when_some(tiles, |row, imgs| {
                        row.children(imgs.iter().cloned().map(|frame| {
                            div()
                                .flex_1()
                                .h_full()
                                .overflow_hidden()
                                .child(app.media_image(frame).size_full().object_fit(ObjectFit::Cover))
                        }))
                    }))
                })
                // Keyframe diamonds along the clip when Keyframes inspector mode is active
                .when(show_keyframes && (!clip.keyframes.is_empty() || has_motion), |clip_el| {
                    let clip_dur_f = clip_dur as f32;
                    clip_el
                        .children(clip.keyframes.iter().map(|kf| {
                            let kf_frac = (kf.time_ms as f32 / clip_dur_f).clamp(0.04, 0.96);
                            div()
                                .absolute()
                                .top(px(2.0))
                                .left(relative(kf_frac))
                                .ml(px(-4.0))
                                .text_size(px(9.0))
                                .text_color(p.dot_amber)
                                .child("\u{25C6}")
                        }))
                        .when(clip.keyframes.is_empty() && has_motion, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .top(px(2.0))
                                    .right(px(6.0))
                                    .px(px(4.0))
                                    .rounded(px(3.5))
                                    .bg(p.dot_amber.opacity(0.22))
                                    .font_family(MONO_FONT)
                                    .text_size(px(8.5))
                                    .text_color(p.dot_amber)
                                    .child(clip.transform.motion_preset.label()),
                            )
                        })
                })
                // Quiet keyframe markers along the clip in default timeline view too
                .when(!show_keyframes && !clip.keyframes.is_empty(), |clip_el| {
                    let fracs = default_keyframe_marker_fracs(
                        &clip.keyframes,
                        clip_dur,
                        (width_frac * track_width_px).max(1.0),
                    );
                    #[cfg(test)]
                    TEST_DEFAULT_KF_MARKERS.with(|slot| slot.set(slot.get() + fracs.len()));
                    clip_el.children(fracs.into_iter().map(|kf_frac| {
                        div()
                            .absolute()
                            .top(px(3.0))
                            .left(relative(kf_frac))
                            .ml(px(-1.5))
                            .size(px(3.0))
                            .rounded_full()
                            .bg(p.dot_amber.opacity(0.65))
                    }))
                })
                // Agent-edited micro-pill (pure-neutral graphite + live green dot)
                .when_some(app.steering.chips.get(&clip.clip_id), |el, (agent, _)| {
                    el.child(div().absolute().right(px(3.)).top(px(1.)).child(
                        crate::views::primitives::specialist_avatar(app, agent, 18., p),
                    ))
                })
                .when(agent_touched, |clip_el| {
                    clip_el.child(
                        div()
                            .absolute()
                            .top(px(3.0))
                            .left(px(9.0))
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.5))
                            .bg(p.surface_elevated)
                            .border_1()
                            .border_color(p.hairline_strong)
                            .h_flex()
                            .items_center()
                            .gap(px(3.5))
                            .child(
                                div()
                                    .size(px(4.5))
                                    .rounded_full()
                                    .bg(p.dot_green)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .font_medium()
                                    .text_color(p.text)
                                    .whitespace_nowrap()
                                    .child("Agent"),
                            ),
                    )
                })
                .when(show_label || missing, |el| {
                    el.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .bg(p.surface_active)
                            .px(px(8.))
                            .py(px(2.))
                            .text_color(p.text)
                            .text_size(px(12.))
                            .truncate()
                            .text_color(if missing { p.warning_text } else { p.text })
                            .child(label),
                    )
                })
                .when(selected, |el| {
                    el.child(
                        div().absolute().inset(px(1.)).rounded(px(2.))
                            .border_1().border_color(p.primary)
                    )
                })
                // Left 7px direct-manipulation trim handle
                .child(render_trim_handle(
                    SharedString::from(format!("tl-trim-l-{i}")),
                    clip_id_l,
                    TrimEdge::Left,
                    v1_locked,
                    p,
                    cx,
                ))
                // Right 7px direct-manipulation trim handle
                .child(render_trim_handle(
                    SharedString::from(format!("tl-trim-r-{i}")),
                    clip_id_r,
                    TrimEdge::Right,
                    v1_locked,
                    p,
                    cx,
                )),
        )
}

fn render_trim_handle(
    id: SharedString,
    clip_id: String,
    edge: TrimEdge,
    v1_locked: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let base = div().id(id).absolute().top_0().bottom_0().w(px(7.0));
    let positioned = match edge {
        TrimEdge::Left => base.left_0(),
        TrimEdge::Right => base.right_0(),
    };
    positioned
        .when(!v1_locked, |el| {
            el.cursor_col_resize()
                .hover(move |s| s.bg(p.primary.opacity(0.45)))
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                cx.stop_propagation();
                this.agent_touched_clips.remove(&clip_id);
                if v1_locked {
                    this.selected_timeline_clip_id = Some(clip_id.clone());
                    this.click_timeline(ev);
                    this.show_notice("Track V1 is locked");
                } else {
                    this.start_clip_trim(clip_id.clone(), edge, f32::from(ev.position.x));
                }
                cx.notify();
            }),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_seam_transition_pill(
    app: &StudioApp,
    v1_locked: bool,
    lane_h: f32,
    i: usize,
    clip: &VideoTrackClip,
    seam_ms: u64,
    dur_f: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let clip_id_tr = clip.clip_id.clone();
    let seam_frac = (seam_ms as f32 / dur_f).clamp(0.04, 0.94);
    let active_tr = clip.transition_in != TransitionKind::Cut;
    let top_px = ((lane_h - 36.0) * 0.5).max(1.0);

    div()
        .id(SharedString::from(format!("tl-seam-tr-{i}")))
        .focusable()
        .tab_stop(true)
        .absolute()
        .top(px(top_px))
        .when(
            app.selected_timeline_clip_id.as_ref() != Some(&clip.clip_id),
            |el| {
                el.opacity(0.)
                    .hover(|s| s.opacity(1.))
                    .focus_visible(|s| s.opacity(1.))
            },
        )
        .left(relative(seam_frac))
        .ml(px(-21.0))
        .px(px(5.5))
        .py(px(1.5))
        .rounded(px(5.0))
        .bg(if active_tr { p.well } else { p.surface_active })
        .border_1()
        .border_color(if active_tr {
            p.hairline_strong
        } else {
            p.hairline
        })
        .cursor_pointer()
        .font_family(MONO_FONT)
        .text_size(px(9.0))
        .whitespace_nowrap()
        .text_color(p.text)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _w, cx| {
            this.agent_touched_clips.remove(&clip_id_tr);
            if v1_locked {
                this.show_notice("Track V1 is locked");
            } else {
                this.timeline_cycle_clip_transition(&clip_id_tr);
            }
            cx.notify();
        }))
        .child(clip.transition_in.label())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_timeline::KeyframeEasing;

    #[core::prelude::v1::test]
    fn default_keyframe_markers_dedup_and_thin_dense_tracks() {
        assert_eq!(default_keyframe_marker_fracs(&[], 10_000, 400.0).len(), 0);

        // Duplicate timestamps across properties collapse to one quiet dot.
        let dup = vec![
            ClipKeyframe {
                time_ms: 1_000,
                property: "scale".into(),
                value: 1.15,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 1_000,
                property: "x_offset".into(),
                value: 0.2,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 5_000,
                property: "scale".into(),
                value: 1.0,
                easing: KeyframeEasing::Linear,
            },
        ];
        let fracs = default_keyframe_marker_fracs(&dup, 10_000, 400.0);
        assert_eq!(fracs.len(), 2);

        // 106 beat-synced keyframes on a 200px clip thin cleanly without piling up.
        let dense: Vec<ClipKeyframe> = (0..106)
            .map(|i| ClipKeyframe {
                time_ms: i * 280,
                property: "scale".into(),
                value: if i % 2 == 0 { 1.0 } else { 1.18 },
                easing: KeyframeEasing::EaseOut,
            })
            .collect();
        let thinned = default_keyframe_marker_fracs(&dense, 30_000, 200.0);
        assert!(
            thinned.len() >= 10 && thinned.len() <= 45,
            "expected thinned quiet dots for 106 keyframes on 200px clip, got {}",
            thinned.len()
        );
        for pair in thinned.windows(2) {
            assert!(pair[1] > pair[0]);
        }
    }

    #[core::prelude::v1::test]
    fn headless_default_timeline_renders_quiet_keyframe_markers() {
        use crate::state::NavSection;
        use crate::{AppAssets, StudioEventBus, StudioVault, apply_studio_theme};
        use gpui_kit::test::TestWindowExt as _;
        use std::sync::Arc;

        let target_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .canonicalize()
            .expect("target dir");
        let tmp = tempfile::tempdir_in(&target_dir).expect("tempdir");
        let vault = StudioVault::new(tmp.path().to_owned());

        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(AppAssets),
            platform::current_headless_renderer,
        );
        let (handle, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Point::default(),
                        size: size(px(1280.0), px(800.0)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                move |w, cx| {
                    cx.new(|cx| StudioApp::new(vault, Arc::new(StudioEventBus::new()), w, cx))
                },
            )
            .expect("open headless window")
        });

        let render_frame = |cx: &mut HeadlessAppContext| {
            cx.run_until_parked();
            cx.update_window(handle, |_, w, cx| {
                w.refresh();
                w.render_frame(cx);
            })
            .expect("render frame");
        };

        // Ensure default inspector mode is not Keyframes.
        assert_ne!(
            TimelineInspectorMode::default(),
            TimelineInspectorMode::Keyframes
        );
        super::super::update_ui_state(|st| {
            st.inspector_mode = TimelineInspectorMode::default();
        });

        // Clip without keyframes emits 0 default markers.
        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.active_section = NavSection::Studio;
                app.timeline_history.current.timeline.video_clips = vec![VideoTrackClip::new(
                    std::path::PathBuf::from("inputs/plain.mp4"),
                    "Plain".into(),
                    4_000,
                )];
                app.duration_ms = 4_000;
            });
        });
        let _ = take_test_default_kf_markers();
        render_frame(&mut cx);
        assert_eq!(take_test_default_kf_markers(), 0);

        // Clip with keyframes emits quiet markers even in default timeline view.
        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.timeline_history.current.timeline.video_clips[0].keyframes = vec![
                    ClipKeyframe {
                        time_ms: 0,
                        property: "scale".into(),
                        value: 1.0,
                        easing: KeyframeEasing::Linear,
                    },
                    ClipKeyframe {
                        time_ms: 1_500,
                        property: "scale".into(),
                        value: 1.15,
                        easing: KeyframeEasing::EaseOut,
                    },
                    ClipKeyframe {
                        time_ms: 3_000,
                        property: "scale".into(),
                        value: 1.0,
                        easing: KeyframeEasing::Linear,
                    },
                ];
            });
        });
        let _ = take_test_default_kf_markers();
        render_frame(&mut cx);
        let marker_count = take_test_default_kf_markers();
        assert_eq!(
            marker_count, 3,
            "expected 3 quiet keyframe dots in default timeline view"
        );
    }
}
