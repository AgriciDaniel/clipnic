//! Studio chat header and empty state (the chat itself is `conversation::render_chat`), and
//! the per-clip properties inspector.
//!
//! Pure-neutral dark graphite craft:
//! - Borderless resting controls and tonal surface hierarchy (zero nested bordered card soup)
//! - Interactive horizontal scrub sliders for Exposure, Contrast, Saturation, Temperature, Scale,
//!   Speed, and Gain dB (click or drag anywhere along track; click readout to reset)
//! - Symmetric clip controls, semantic Motion Preset selector, and balanced 2x3 transitions grid.

use crate::assets::icon_svg;
use crate::state::StudioApp;
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::{borderless_pill, borderless_trigger};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;


pub(super) const QUICK_EDITS: [(&str, &str); 4] = [
    (
        "Split and tighten",
        "Split at the current playhead and tighten pacing using studio_timeline / studio_timeline_apply_ops (or `clipnic timeline split` / `clipnic timeline trim`; check `clipnic skills` if needed).",
    ),
    (
        "Warmer look",
        "Apply a subtle warm editorial grade (+0.04 exposure, 1.06 contrast, 1.06 saturation) to the selected clip via studio_timeline_apply_ops or `clipnic timeline color` (consult `clipnic brain` for color craft).",
    ),
    (
        "Add a fade",
        "Add a smooth 400ms Fade transition onto the selected clip on the timeline via studio_timeline_apply_ops or `clipnic timeline transition`.",
    ),
    (
        "Add a name title",
        "Add a clean lower-third title overlay at the current playhead via studio_timeline_apply_ops or `clipnic timeline add-overlay` (follow `clipnic skills` typography guidance).",
    ),
];

pub fn render_studio_chat_header(p: Palette) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap(px(8.))
        .text_color(p.text)
        .text_size(px(14.))
        .font_medium()
        .child(icon_svg("icons/message-square.svg", 16., p.text_secondary))
        .child("Chat")
}

pub fn render_studio_chat_empty(_app: &StudioApp, p: Palette, _cx: &mut Context<StudioApp>) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .v_flex()
        .justify_center()
        .gap(px(8.))
        .text_size(px(14.))
        .text_color(p.text)
        .child("Ask for a change")
        .child(
            div()
                .text_color(p.text_secondary)
                .child("Chat uses the playhead, selected clip and notes."),
        )
}

#[cfg(test)]
thread_local! {
    pub(crate) static SCALE_TRACK: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

type SliderSetter = Rc<dyn Fn(&mut StudioApp, f32)>;

/// Interactive horizontal scrub slider with visible WCAG AA rail, protruding neutral detent tick,
/// origin-center bipolar fill (for Exposure, Temperature, Gain dB) or left-origin unipolar fill,
/// click/drag scrubbing, and click-to-reset readout.
#[allow(clippy::too_many_arguments)]
fn scrub_slider(
    id: &'static str,
    label: &'static str,
    value_txt: String,
    norm: f32,
    neutral_norm: f32,
    bipolar: bool,
    is_dark: bool,
    p: Palette,
    on_set_norm: &SliderSetter,
    on_reset: Box<dyn Fn(&mut StudioApp) + 'static>,
    cx: &mut Context<StudioApp>,
) -> Div {
    let bounds_cell = Rc::new(Cell::new(Bounds::default()));
    let bounds_click = Rc::clone(&bounds_cell);
    let bounds_drag = Rc::clone(&bounds_cell);
    let set_click = Rc::clone(on_set_norm);
    let set_drag = Rc::clone(on_set_norm);
    let neutral = if neutral_norm.is_finite() {
        neutral_norm.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let fill_frac = if norm.is_finite() {
        norm.clamp(0.0, 1.0)
    } else {
        neutral
    };
    let seg_left = fill_frac.min(neutral);
    let seg_width = (fill_frac - neutral).abs();
    let rail_bg: Hsla = if is_dark {
        rgb(0x27_272c).into()
    } else {
        rgb(0xd4_d8e0).into()
    };
    let active_base_fill: Hsla = if is_dark {
        rgba(0xf4f4_f652).into()
    } else {
        p.text_muted.opacity(0.45)
    };
    let detent_col: Hsla = if is_dark {
        rgba(0xff_ffff4c).into()
    } else {
        p.text_muted.opacity(0.70)
    };

    div()
        .v_flex()
        .gap(px(4.0))
        .py(px(2.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(div().text_size(px(11.5)).text_color(p.text_secondary).child(label))
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-val")))
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .font_family(MONO_FONT)
                        .text_size(px(11.0))
                        .text_color(p.text)
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            on_reset(this);
                            cx.notify();
                        }))
                        .child(value_txt),
                ),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-track")))
                .w_full()
                .h(px(16.0))
                .flex()
                .items_center()
                .relative()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                        let b = bounds_click.get();
                        let w = f32::from(b.size.width).max(1.0);
                        let f = ((f32::from(ev.position.x) - f32::from(b.origin.x)) / w)
                            .clamp(0.0, 1.0);
                        this.scrub_slider(id, true, |app| set_click(app, f));
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _w, cx| {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        return;
                    }
                    let b = bounds_drag.get();
                    let w = f32::from(b.size.width).max(1.0);
                    let f = ((f32::from(ev.position.x) - f32::from(b.origin.x)) / w)
                        .clamp(0.0, 1.0);
                    this.scrub_slider(id, false, |app| set_drag(app, f));
                    cx.notify();
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.end_slider_drag()),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.end_slider_drag()),
                )
                // Full visible track rail: origin-center fill for bipolar channels, left-origin for unipolar
                .child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(rail_bg)
                        .relative()
                        .overflow_hidden()
                        .when(!bipolar && fill_frac > 0.004, |track| {
                            track.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left_0()
                                    .w(relative(fill_frac))
                                    .bg(active_base_fill),
                            )
                        })
                        .when(seg_width > 0.008, |track| {
                            track.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(seg_left))
                                    .w(relative(seg_width))
                                    .bg(p.primary),
                            )
                        }),
                )
                // Subtle center/neutral detent notch (protrudes 2px above and below the 4px rail)
                .child(
                    div()
                        .absolute()
                        .left(relative(neutral))
                        .ml(px(if bipolar { -1.0 } else { -0.75 }))
                        .w(px(if bipolar { 2.0 } else { 1.5 }))
                        .h(px(8.0))
                        .rounded_full()
                        .bg(detent_col),
                )
                // Crisp tactile thumb
                .child(
                    div()
                        .absolute()
                        .left(relative(fill_frac))
                        .ml(px(-5.5))
                        .size(px(11.0))
                        .rounded_full()
                        .bg(p.primary)
                        .border_1()
                        .border_color(p.frame),
                )
                .child(
                    canvas(
                        move |bounds, _w, _cx| {
                            bounds_cell.set(bounds);
                            #[cfg(test)]
                            if id == "sl-scale" {
                                SCALE_TRACK.set(Some(bounds));
                            }
                        },
                        |_, (), _w, _cx| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
}

/// Per-clip non-destructive NLE inspector (`Color`, `Transform`, `Motion`, `Speed`, `Audio`, `Transition`).
pub fn render_clip_properties_inspector(
    app: &StudioApp,
    section: &str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let timeline = &app.timeline_history.current.timeline;
    let selected_idx = app
        .selected_timeline_clip_id
        .as_deref()
        .and_then(|id| timeline.video_clips.iter().position(|c| c.clip_id == id))
        .unwrap_or(0);
    let Some(clip) = timeline.video_clips.get(selected_idx).cloned() else {
        return div()
            .py(px(12.0))
            .text_size(px(12.0))
            .text_color(p.text_muted)
            .child("Select or add a clip on V1 to edit color, motion, speed, and audio.")
            .into_any_element();
    };

    let cid = clip.clip_id.clone();
    let total_clips = timeline.video_clips.len();

    let exp_id = cid.clone();
    let exp_rst = cid.clone();
    let con_id = cid.clone();
    let con_rst = cid.clone();
    let sat_id = cid.clone();
    let sat_rst = cid.clone();
    let tmp_id = cid.clone();
    let tmp_rst = cid.clone();
    let scale_id = cid.clone();
    let scale_rst = cid.clone();
    let rate_id = cid.clone();
    let rate_rst = cid.clone();
    let gn_id = cid.clone();
    let gn_rst = cid.clone();
    let mute_id = cid.clone();
    let chevron_resting = p.text_secondary;
    let panel = div().v_flex().gap(px(8.));
    match section {
        "Scale" => panel.child(scrub_slider(
            "sl-scale",
            "Scale",
            format!("{:.2}x", clip.transform.scale),
            (clip.transform.scale - 0.5) / 1.0,
            0.5,
            false,
            app.is_dark,
            p,
            &(Rc::new(move |this: &mut StudioApp, f: f32| {
                this.timeline_set_scale(&scale_id, 0.5 + f * 1.0);
            }) as SliderSetter),
            Box::new(move |this| this.timeline_set_scale(&scale_rst, 1.0)),
            cx,
        )),
        "Speed" => panel.child(scrub_slider(
            "sl-speed",
            "Speed",
            format!("{:.2}x", clip.speed),
            (clip.speed - 0.25) / 1.75,
            0.75 / 1.75,
            false,
            app.is_dark,
            p,
            &(Rc::new(move |this: &mut StudioApp, f: f32| {
                this.timeline_set_audio_params(&rate_id, Some(0.25 + f * 1.75), None, None);
            }) as SliderSetter),
            Box::new(move |this| this.timeline_set_audio_params(&rate_rst, Some(1.0), None, None)),
            cx,
        )),
        "Volume" => panel
            .child(scrub_slider(
                "sl-gain",
                "Gain dB",
                format!("{:+.1} dB", clip.gain_db),
                (clip.gain_db + 18.0) / 36.0,
                0.5,
                true,
                app.is_dark,
                p,
                &(Rc::new(move |this: &mut StudioApp, f: f32| {
                    this.timeline_set_audio_params(&gn_id, None, Some(f * 36.0 - 18.0), None);
                }) as SliderSetter),
                Box::new(move |this| {
                    this.timeline_set_audio_params(&gn_rst, None, Some(0.0), None);
                }),
                cx,
            ))
            .child(
                borderless_pill("clip-mute", clip.muted, p)
                    .px(px(9.0))
                    .py(px(5.0))
                    .text_size(px(11.0))
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        this.timeline_set_audio_params(&mute_id, None, None, Some(!clip.muted));
                        cx.notify();
                    }))
                    .child(if clip.muted { "Muted" } else { "Mute Clip" }),
            ),
        "Color" => panel
            .child(scrub_slider(
                "sl-exp",
                "Exposure",
                format!("{:+.2}", clip.color.exposure),
                f32::midpoint(clip.color.exposure, 1.0),
                0.5,
                true,
                app.is_dark,
                p,
                &(Rc::new(move |this: &mut StudioApp, f: f32| {
                    this.timeline_set_color_channel(&exp_id, Some(f * 2.0 - 1.0), None, None, None);
                }) as SliderSetter),
                Box::new(move |this| {
                    this.timeline_set_color_channel(&exp_rst, Some(0.0), None, None, None);
                }),
                cx,
            ))
            .child(scrub_slider(
                "sl-con",
                "Contrast",
                format!("{:.2}", clip.color.contrast),
                (clip.color.contrast - 0.2) / 1.6,
                0.5,
                false,
                app.is_dark,
                p,
                &(Rc::new(move |this: &mut StudioApp, f: f32| {
                    this.timeline_set_color_channel(&con_id, None, Some(0.2 + f * 1.6), None, None);
                }) as SliderSetter),
                Box::new(move |this| {
                    this.timeline_set_color_channel(&con_rst, None, Some(1.0), None, None);
                }),
                cx,
            ))
            .child(scrub_slider(
                "sl-sat",
                "Saturation",
                format!("{:.2}", clip.color.saturation),
                clip.color.saturation / 2.0,
                0.5,
                false,
                app.is_dark,
                p,
                &(Rc::new(move |this: &mut StudioApp, f: f32| {
                    this.timeline_set_color_channel(&sat_id, None, None, Some(f * 2.0), None);
                }) as SliderSetter),
                Box::new(move |this| {
                    this.timeline_set_color_channel(&sat_rst, None, None, Some(1.0), None);
                }),
                cx,
            ))
            .child(scrub_slider(
                "sl-tmp",
                "Temperature",
                format!("{:+.2}", clip.color.temperature),
                (clip.color.temperature + 0.35) / 0.70,
                0.5,
                true,
                app.is_dark,
                p,
                &(Rc::new(move |this: &mut StudioApp, f: f32| {
                    this.timeline_set_color_channel(
                        &tmp_id,
                        None,
                        None,
                        None,
                        Some(f * 0.70 - 0.35),
                    );
                }) as SliderSetter),
                Box::new(move |this| {
                    this.timeline_set_color_channel(&tmp_rst, None, None, None, Some(0.0));
                }),
                cx,
            )),
        _ => panel.child(
            div()
                .h_flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    borderless_trigger("clip-move-left", false, p)
                        .px(px(6.0))
                        .py(px(4.0))
                        .bg(p.surface)
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            if selected_idx > 0 {
                                this.timeline_reorder_clip(selected_idx, selected_idx - 1);
                                cx.notify();
                            }
                        }))
                        .child(icon_svg(
                            "icons/chevron-left.svg",
                            13.0,
                            if selected_idx > 0 {
                                p.text
                            } else {
                                chevron_resting
                            },
                        )),
                )
                .child(
                    borderless_trigger("clip-move-right", false, p)
                        .px(px(6.0))
                        .py(px(4.0))
                        .bg(p.surface)
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            if selected_idx + 1 < total_clips {
                                this.timeline_reorder_clip(selected_idx, selected_idx + 1);
                                cx.notify();
                            }
                        }))
                        .child(icon_svg(
                            "icons/chevron-right.svg",
                            13.0,
                            if selected_idx + 1 < total_clips {
                                p.text
                            } else {
                                chevron_resting
                            },
                        )),
                )
        ),
    }
    .into_any_element()
}

/// The chat's offer for a fresh recording: one click sends "Transcribe and tighten".
pub(crate) fn render_recording_offer(rel: &str, p: Palette, cx: &mut Context<StudioApp>) -> AnyElement {
    let name = std::path::Path::new(rel)
        .file_name()
        .map_or_else(|| rel.to_owned(), |n| n.to_string_lossy().into_owned());
    div()
        .w_full()
        .v_flex()
        .items_start()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .bg(p.well)
        .child(
            div()
                .w_full().min_w_0()
                .truncate()
                .text_size(px(12.0))
                .text_color(p.text_secondary)
                .child(format!("{name} is on the timeline")),
        )
        .child(
            div()
                .h_flex()
                .gap(px(4.0))
                .flex_shrink_0()
                .child(
                    div()
                        .id("dchat-offer-go")
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .bg(p.primary)
                        .text_color(p.primary_fg)
                        .text_size(px(12.0))
                        .font_medium()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.accept_recording_offer(window, cx);
                            cx.notify();
                        }))
                        .child("Transcribe and tighten"),
                )
                .child(
                    div()
                        .id("dchat-offer-dismiss")
                        .size(px(22.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            if let Some(slug) = this.selected_slug.clone() {
                                this.recording_offers.remove(&slug);
                            }
                            cx.notify();
                        }))
                        .child(icon_svg("icons/x.svg", 11.5, p.text_muted)),
                ),
        )
        .into_any_element()
}
