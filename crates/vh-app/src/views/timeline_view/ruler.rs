//! Scrubbable integer-second time ruler, clickable diamond markers, magnetic snap guide,
//! and unified playhead.

use super::{
    TRACK_INSET_LEFT_PX, TRACK_INSET_RIGHT_PX, TimelineUiState,
    update_ui_state,
};
use crate::state::StudioApp;
use crate::theme::{MONO_FONT, Palette, format_ms};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;

/// Maps a cursor X coordinate against the measured inset track bounds (`+8px` left, `-12px` right)
/// to a normalized `[0.0, 1.0]` timeline fraction.
pub(crate) fn inset_bounds_x_to_frac(
    cursor_x: f32,
    inset_origin_x: f32,
    inset_width: f32,
) -> f32 {
    let w = inset_width.max(1.0);
    ((cursor_x - inset_origin_x) / w).clamp(0.0, 1.0)
}

#[cfg(test)]
pub(super) fn outer_bounds_x_to_frac(
    cursor_x: f32,
    outer_origin_x: f32,
    outer_width: f32,
) -> f32 {
    let inset_origin_x = outer_origin_x + TRACK_INSET_LEFT_PX;
    let inset_width = (outer_width - TRACK_INSET_LEFT_PX - TRACK_INSET_RIGHT_PX).max(1.0);
    inset_bounds_x_to_frac(cursor_x, inset_origin_x, inset_width)
}

fn ruler_step(total_ms: u64, width: f32) -> u64 {
    let mut step = 5_000_u64;
    let space = if total_ms >= 3_600_000 { 88. } else { 56. };
    while step as f32 * width.max(1.) < total_ms as f32 * space {
        let Some(next) = step.checked_mul(2) else {
            break;
        };
        step = next;
    }
    step
}

type Mark = (u64, String, Option<String>);

fn marker_groups(markers: &[Mark], duration: f32, width: f32) -> Vec<(f32, &[Mark])> {
    let position = |mark: &Mark| (mark.0 as f32 / duration * width).min((width - 36.).max(0.));
    let mut groups = Vec::new();
    let mut remaining = markers;
    while let Some(first) = remaining.first() {
        let start = position(first);
        let mut count = 1;
        while count < remaining.len() {
            let next = position(&remaining[count]);
            if next - position(&remaining[count - 1]) >= 16. && (count == 1 || next - start >= 36.) {
                break;
            }
            count += 1;
        }
        groups.push((start / width, &remaining[..count]));
        remaining = &remaining[count..];
    }
    groups
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_time_ruler(
    app: &StudioApp,
    ui: &TimelineUiState,
    total_ms: u64,
    dur_f: f32,
    track_width_px: f32,
    vis_min_frac: f32,
    vis_max_frac: f32,
    window: &mut Window,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let timeline = &app.timeline_history.current.timeline;
    let tl_bounds = app.timeline_bounds.clone();

    let width = if track_width_px > 0. {
        track_width_px
    } else {
        480.
    };
    let step = ruler_step(total_ms, width);
    let mut markers: Vec<_> = timeline
        .markers
        .iter()
        .map(|m| (m.timeline_ms, m.label.clone(), None))
        .chain(
            ui.markers
                .iter()
                .map(|m| (m.ms, m.label.clone(), Some(m.id.clone()))),
        )
        .collect();
    markers.sort_by_key(|m| m.0);
    let groups = marker_groups(&markers, dur_f, width);
    let row = super::ruler_height(app.studio_narrow, false);
    let height = super::ruler_height(app.studio_narrow, !markers.is_empty());
    let ticks = (0..=total_ms)
        .step_by((step / 5) as usize)
        .filter(|&ms| {
            let x = ms as f32 / dur_f;
            x >= vis_min_frac && x <= vis_max_frac
        });
    div()
        .id("tl-ruler-scrubber")
        .w_full()
        .h(px(height))
        .relative()
        .cursor_pointer()
        .overflow_hidden()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                this.selected_timeline_clip_id = None;
                if this.inspector_open && this.inspector_tab == crate::state::InspectorTab::Clip {
                    this.show_inspector(crate::state::InspectorTab::Chat);
                }
                this.timeline_scrub_start = Some((ev.position.x, ev.modifiers.shift));
                this.scrub_timeline_from_x(f32::from(ev.position.x));
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| {
            if this.timeline_scrub_start.is_none() {
                return;
            }
            this.scrub_timeline_from_x(f32::from(ev.position.x));
            cx.notify();
        }))
        // Inset coordinate origin (+8px left from header divider, 12px right before frame edge)
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(TRACK_INSET_LEFT_PX))
                .right(px(TRACK_INSET_RIGHT_PX))
                // Bounds tracker canvas measuring the exact inset coordinate space
                .child(
                    canvas(
                        move |bounds, _w, _cx| {
                            tl_bounds.set(bounds);
                        },
                        |_, (), _w, _cx| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .children(ticks.map(|ms| {
                    let x = ms as f32 / dur_f;
                    let major = ms % step == 0;
                    div()
                        .absolute()
                        .left(relative(x))
                        .top_0()
                        .child(
                            div()
                                .absolute()
                                .top(px(row - 6.))
                                .w(px(1.))
                                .h(px(if major { 6. } else { 3. }))
                                .bg(p.text_secondary),
                        )
                        .when(major && (1. - x) * width >= 48., |el| {
                            el.font_family(MONO_FONT)
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .whitespace_nowrap()
                                .child(format!("{}:{:02}", ms / 60_000, (ms / 1000) % 60))
                        })
                }))
                .children(groups.iter().enumerate().map(|(i, &(x, marks))| {
                    let slot = groups.get(i + 1).map_or(1., |g| g.0) - x;
                    let count = marks.len();
                    let group = SharedString::from(format!("marker-{i}"));
                    let state = window.use_keyed_state(group.clone(), cx, |_, cx| {
                        (cx.focus_handle().tab_stop(true), 0_usize)
                    });
                    let (focus, index) = state.read(cx).clone();
                    let index = index % count;
                    let focused = focus.is_focused(window);
                    let (ms, label, id) = marks[index].clone();
                    let names = marks.iter().map(|(ms, name, _)| {
                        format!("{name} at {}", format_ms(*ms))
                    }).collect::<Vec<_>>();
                    let tip = names.join("\n");
                    let keyboard_title = names[index].clone();
                    let keyboard_id = id.clone();
                    let right_id = id.clone();
                    let keys = state.clone();
                    let clicks = marks.to_vec();
                    div()
                        .id(group.clone())
                        .group(group.clone())
                        .track_focus(&focus)
                        .focus_visible(move |s| s.bg(p.surface_active))
                        .on_key_down(cx.listener(move |app, ev: &KeyDownEvent, _, cx| {
                            match ev.keystroke.key.as_str() {
                                "enter" | "space" => {
                                    app.seek_to(ms);
                                    app.show_notice(keyboard_title.clone());
                                }
                                "left" | "right" if count > 1 => {
                                    let offset = if ev.keystroke.key == "left" { count - 1 } else { 1 };
                                    keys.update(cx, |s, _| s.1 = (index + offset) % count);
                                }
                                "delete" | "backspace" => {
                                    if let Some(id) = &keyboard_id {
                                        update_ui_state(|ui| ui.remove_marker(id));
                                    }
                                }
                                _ => return,
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .absolute()
                        .top(px(row))
                        .left(relative(x))
                        .w(relative(slot))
                        .h(px(row))
                        .overflow_hidden()
                        .cursor_pointer()
                        .h_flex()
                        .items_center()
                        .text_color(p.text_secondary)
                        .text_size(px(12.))
                        .hover(move |s| s.bg(p.surface_hover))
                        .when(!focused || count == 1, |el| {
                            el.tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            })
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                let next = if focused { (index + 1) % count } else { index };
                                focus.focus(window, cx);
                                state.update(cx, |s, _| s.1 = next);
                                let (time, name, _) = &clicks[next];
                                app.seek_to(*time);
                                app.tag_playhead(ev.modifiers.shift);
                                app.show_notice(format!("{name} at {}", format_ms(*time)));
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(id) = &right_id {
                                    update_ui_state(|ui| ui.remove_marker(id));
                                }
                                cx.notify();
                            }),
                        )
                        .child(div().flex_shrink_0().child("◆"))
                        .when(count > 1, |el| {
                            el.child(div().ml(px(3.)).flex_shrink_0().child(count.to_string()))
                        })
                        .when(focused && count > 1, |el| {
                            let list = div()
                                .v_flex()
                                .p(px(8.))
                                .rounded(px(6.))
                                .bg(p.surface_elevated)
                                .children(names.into_iter().enumerate().map(|(j, name)| {
                                    div().text_color(if j == index { p.primary } else { p.text })
                                        .child(name)
                                }));
                            el.child(deferred(anchored().anchor(Anchor::BottomLeft)
                                .snap_to_window().child(list)))
                        })
                        .when(count == 1 && slot * width > 48., |el| {
                            el.child(div().ml(px(4.)).min_w_0().truncate().child(label.clone()))
                        })
                        .when_some(id.filter(|_| slot * width >= 52.), |el, id| {
                            el.child(
                                div()
                                    .id(SharedString::from(format!("remove-{i}")))
                                    .opacity(0.)
                                    .group_hover(group, |s| s.opacity(1.))
                                    .px(px(4.))
                                    .child("×")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            update_ui_state(|ui| ui.remove_marker(&id));
                                            cx.notify();
                                        }),
                                    ),
                            )
                        })
                })),
        )
}

#[cfg(test)]
#[core::prelude::v1::test]
fn marker_groups_preserve_names_and_separate_on_zoom() {
    let marks = [0, 0, 20, 200, 990, 1000].map(|ms| (ms, ms.to_string(), None));
    let groups = marker_groups(&marks, 1000., 500.);
    assert_eq!(groups.iter().map(|g| g.1.len()).collect::<Vec<_>>(), [3, 1, 2]);
    assert_eq!(groups[0].1[2].1, "20");
    assert_eq!(marker_groups(&marks, 1000., 6000.).len(), 5);
}

#[cfg(test)]
#[core::prelude::v1::test]
fn labels_thin_out_and_empty_markers_take_no_space() {
    assert_eq!(ruler_step(27_300, 600.), 5_000);
    assert!(ruler_step(600_000, 600.) >= 56_000);
    assert_eq!(super::ruler_height(false, false), 30.);
    assert_eq!(super::ruler_height(true, true), 52.);
}

pub(super) fn render_snap_guide(snap_ms: u64, dur_f: f32, p: Palette) -> Div {
    let sf = (snap_ms as f32 / dur_f).clamp(0.0, 1.0);
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(sf))
        .w(px(1.5))
        .bg(p.dot_amber)
}

pub(super) fn render_range(app: &StudioApp, duration: f32, p: Palette) -> Div {
    let fraction = |ms: u64| (ms as f32 / duration).min(1.);
    let start = app.range_start_ms.map(fraction);
    let end = app.range_end_ms.map(fraction);
    let mut layer = div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(TRACK_INSET_LEFT_PX))
        .right(px(TRACK_INSET_RIGHT_PX));
    if let (Some(a), Some(b)) = (start, end)
        && b > a
    {
        layer = layer.child(
            div()
                .id("timeline-range-span")
                .debug_selector(|| "timeline-range-span".into())
                .absolute()
                .left(relative(a))
                .w(relative(b - a))
                .h_full()
                .bg(p.dot_blue.opacity(0.12)),
        );
    }
    for (edge, id, inward) in [
        (start, "timeline-mark-in", true),
        (end, "timeline-mark-out", false),
    ] {
        if let Some(x) = edge {
            layer = layer.child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .absolute()
                    .left(relative(x))
                    .ml(px(-1.))
                    .w(px(2.))
                    .h_full()
                    .bg(p.dot_blue)
                    .child(
                        div()
                            .absolute()
                            .w(px(7.))
                            .h(px(3.))
                            .bg(p.dot_blue)
                            .when(!inward, gpui_kit::Styled::right_0),
                    ),
            );
        }
    }
    layer
}

pub(super) fn render_playhead_line(playhead_frac: f32, p: Palette) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(playhead_frac))
        .w(px(1.5))
        .bg(p.primary)
}

pub(super) fn render_playhead_cap(playhead_frac: f32, p: Palette) -> Div {
    div()
        .absolute()
        .top_0()
        .left(relative(playhead_frac))
        .ml(px(-3.25))
        .w(px(8.0))
        .h(px(5.0))
        .rounded_b(px(3.0))
        .bg(p.primary)
}
