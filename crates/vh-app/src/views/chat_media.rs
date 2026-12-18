//! Inline chat media gallery for images, playable videos, and audio previews.
//!
//! Pure-neutral dark graphite craft:
//! - Clean 12px rounded media frames on `p.well` without nested bordered card soup
//! - Sans-serif filenames; `MONO_FONT` reserved strictly for tabular timecodes and durations
//! - WCAG AA (>= 3:1) interactive video scrub rail (`#52525C` rail, `#F4F4F5` fill, white thumb)
//! - Borderless resting action buttons with `cx.stop_propagation()` to isolate nested controls.

use crate::assets::icon_svg;
use crate::state::{ChatVideoPlayback, NavSection, StudioApp};
use crate::theme::{MONO_FONT, Palette, format_ms};
use crate::views::primitives::{ChatMediaKind, ChatMediaRef, borderless_trigger};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

fn panel_media_height(width: f32, image: Option<&RenderImage>) -> f32 {
    let ratio = image.map_or(9. / 16., |image| {
        let size = image.size(0);
        size.height.0 as f32 / size.width.0.max(1) as f32
    });
    // Panel border, side padding and list insets.
    media_height((width - 42.).max(1.), ratio)
}

fn media_height(available: f32, height_per_width: f32) -> f32 {
    (available * height_per_width).clamp(1., 180.)
}

#[cfg(test)]
#[core::prelude::v1::test]
fn studio_media_keeps_wide_frames_short_and_caps_portraits() {
    assert_eq!(media_height(240., 9. / 16.), 135.);
    assert_eq!(media_height(240., 16. / 9.), 180.);
    assert_eq!(media_height(240., 1. / 3.), 80.);
}

#[derive(Clone, Copy)]
struct MediaViewCtx {
    msg_idx: usize,
    compact: bool,
    p: Palette,
}

impl MediaViewCtx {
    const fn scope(self) -> &'static str {
        if self.compact { "dchat" } else { "conv" }
    }
}

fn format_duration_badge(ms: u64) -> String {
    if ms < 60_000 {
        format!("{:.1}s", (ms as f64) / 1000.0)
    } else {
        format_ms(ms)
    }
}

fn hud_action_button(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .h_flex()
        .items_center()
        .gap(px(4.0))
        .px(px(7.0))
        .py(px(3.5))
        .rounded(px(7.0))
        .cursor_pointer()
        .text_color(rgb(0xf4_f4f5))
        .hover(|s| s.bg(rgba(0xff_ffff1c)))
}

fn render_image_placeholder(filename: &str, compact: bool, p: Palette) -> Div {
    div()
        .size_full()
        .bg(p.well)
        .v_flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(12.0))
        .child(icon_svg(
            "icons/eye.svg",
            if compact { 16.0 } else { 20.0 },
            p.text_muted,
        ))
        .child(
            div()
                .max_w_full()
                .text_size(px(11.5))
                .text_color(p.text_muted)
                .truncate()
                .child(filename.to_owned()),
        )
}

fn attachment_name(id: String, name: &str, p: Palette) -> Stateful<Div> {
    let full = name.to_owned();
    let max_lines = name.chars().count().max(1);
    div()
        .id(SharedString::from(id))
        .focusable()
        .tab_stop(true)
        .aria_label(full.clone())
        .flex_1()
        .min_w_0()
        .text_size(px(12.))
        .text_color(p.text_secondary)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .focus(move |s| s.whitespace_normal().line_clamp(max_lines).text_color(p.text))
        .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(w, cx))
        .child(name.to_owned())
}

fn render_single_image(
    app: &StudioApp,
    item: &ChatMediaRef,
    gallery_paths: &[PathBuf],
    vctx: MediaViewCtx,
    cx: &mut Context<StudioApp>,
) -> Div {
    let MediaViewCtx {
        msg_idx,
        compact,
        p,
    } = vctx;
    let scope = vctx.scope();
    let thumb = app.chat_media_thumbs.get(&item.path).cloned();
    let preview_h = if compact {
        panel_media_height(app.inspector_width, thumb.as_deref())
    } else {
        290.
    };

    let open_path = item.path.clone();
    let open_gallery = gallery_paths.to_vec();
    let attach_path = item.path.clone();

    div()
        .w_full()
        .when(!compact, |el| el.max_w(px(520.0)))
        .rounded(px(12.0))
        .bg(p.well)
        .overflow_hidden()
        .v_flex()
        .child(
            div()
                .id(SharedString::from(format!("{scope}-chat-img-single-{msg_idx}")))
                .focusable()
                .tab_stop(true)
                .role(Role::Button)
                .aria_label("View full")
                .focus_visible(move |s| s.border_1().border_color(p.text_secondary))
                .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("View full").build(w, cx))
                .w_full()
                .h(px(preview_h))
                .bg(p.well)
                .overflow_hidden()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_image_lightbox(open_path.clone(), open_gallery.clone());
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(if let Some(frame) = thumb {
                    app.media_image(frame)
                        .w_full()
                        .h_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element()
                } else {
                    render_image_placeholder(&item.display_name, compact, p).into_any_element()
                }),
        )
        .child(
            div()
                .w_full()
                .bg(p.surface)
                .px(px(10.0))
                .py(px(7.0))
                .h_flex()
                .items_center()
                .justify_between()
                .when(compact, Styled::flex_wrap)
                .gap(px(8.0))
                .child(
                    attachment_name(format!("{scope}-img-{msg_idx}-name"), &item.display_name, p),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(2.0))
                        .flex_shrink_0()
                        .child(
                            borderless_trigger(
                                SharedString::from(format!("{scope}-chat-img-use-{msg_idx}")),
                                false,
                                p,
                            )
                            .px(px(7.0))
                            .py(px(3.5))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                cx.stop_propagation();
                                if compact || this.active_section == NavSection::Studio {
                                    this.attach_media_to_docked_chat(attach_path.clone());
                                } else {
                                    this.attach_media_to_chat(attach_path.clone());
                                }
                                cx.notify();
                            }))
                            .child(icon_svg("icons/paperclip.svg", 12.0, p.text_secondary))
                            .child(div().text_size(px(11.5)).child("Use in Chat")),
                        ),
                ),
        )
}

fn render_image_tile(
    app: &StudioApp,
    item: &ChatMediaRef,
    gallery_paths: &[PathBuf],
    img_idx: usize,
    vctx: MediaViewCtx,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let MediaViewCtx {
        msg_idx,
        compact,
        p,
    } = vctx;
    let scope = vctx.scope();
    let thumb = app.chat_media_thumbs.get(&item.path).cloned();
    let tile_h = if compact {
        panel_media_height(app.inspector_width, thumb.as_deref())
    } else {
        168.
    };
    let open_path = item.path.clone();
    let open_gallery = gallery_paths.to_vec();
    let attach_path = item.path.clone();

    div()
        .id(SharedString::from(format!("{scope}-chat-img-tile-{msg_idx}-{img_idx}")))
        .when(compact, Styled::w_full)
        .when(!compact, Styled::flex_1)
        .min_w_0()
        .rounded(px(12.0))
        .bg(p.well)
        .overflow_hidden()
        .v_flex()
        .cursor_pointer()
        .hover(move |s| s.bg(p.surface_hover))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_image_lightbox(open_path.clone(), open_gallery.clone());
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(
            div()
                .w_full()
                .h(px(tile_h))
                .bg(p.well)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(if let Some(frame) = thumb {
                    app.media_image(frame)
                        .w_full()
                        .h_full()
                        .object_fit(if compact { ObjectFit::Contain } else { ObjectFit::Cover })
                        .into_any_element()
                } else {
                    render_image_placeholder(&item.display_name, compact, p).into_any_element()
                }),
        )
        .child(
            div()
                .w_full()
                .bg(p.surface)
                .px(px(9.0))
                .py(px(6.0))
                .h_flex()
                .items_center()
                .justify_between()
                .when(compact, Styled::flex_wrap)
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .truncate()
                        .child(item.display_name.clone()),
                )
                .child(
                    borderless_trigger(
                        SharedString::from(format!("{scope}-chat-img-tile-use-{msg_idx}-{img_idx}")),
                        false,
                        p,
                    )
                    .px(px(5.0))
                    .py(px(2.5))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        cx.stop_propagation();
                        if compact || this.active_section == NavSection::Studio {
                            this.attach_media_to_docked_chat(attach_path.clone());
                        } else {
                            this.attach_media_to_chat(attach_path.clone());
                        }
                        cx.notify();
                    }))
                    .child(icon_svg("icons/paperclip.svg", 11.5, p.text_muted)),
                ),
        )
}

fn render_images_section(
    app: &StudioApp,
    images: &[&ChatMediaRef],
    vctx: MediaViewCtx,
    cx: &mut Context<StudioApp>,
) -> Div {
    let gallery_paths: Vec<PathBuf> = images.iter().map(|it| it.path.clone()).collect();

    if images.len() == 1 {
        return render_single_image(app, images[0], &gallery_paths, vctx, cx);
    }

    if vctx.compact {
        return div().w_full().v_flex().gap(px(8.0)).children(
            images
                .iter()
                .enumerate()
                .map(|(img_idx, item)| {
                    render_image_tile(app, item, &gallery_paths, img_idx, vctx, cx)
                }),
        );
    }

    div()
        .w_full()
        .max_w(px(560.0))
        .v_flex()
        .gap(px(8.0))
        .children(images.chunks(2).enumerate().map(|(row_idx, row)| {
            let mut row_div = div().w_full().h_flex().gap(px(8.0));
            for (col_idx, item) in row.iter().enumerate() {
                let img_idx = row_idx * 2 + col_idx;
                row_div = row_div.child(render_image_tile(
                    app,
                    item,
                    &gallery_paths,
                    img_idx,
                    vctx,
                    cx,
                ));
            }
            if row.len() == 1 {
                row_div = row_div.child(div().flex_1().min_w_0());
            }
            row_div
        }))
}

fn render_active_inline_video(
    app: &StudioApp,
    item: &ChatMediaRef,
    player: &ChatVideoPlayback,
    vid_idx: usize,
    vctx: MediaViewCtx,
    cx: &mut Context<StudioApp>,
) -> Div {
    let MediaViewCtx {
        msg_idx, compact, ..
    } = vctx;
    let scope = vctx.scope();
    let frame = player
        .current_frame
        .clone()
        .or_else(|| app.chat_media_thumbs.get(&item.path).cloned());
    let stage_h = if compact {
        panel_media_height(app.inspector_width, frame.as_deref())
    } else {
        315.
    };
    let frac = if player.duration_ms > 0 {
        (player.playhead_ms as f32 / player.duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rail_bounds = Rc::new(Cell::new(Bounds::default()));
    let rail_bounds_paint = Rc::clone(&rail_bounds);
    let rail_bounds_down = Rc::clone(&rail_bounds);
    let dur_ms = if player.duration_ms > 0 {
        player.duration_ms
    } else {
        app.chat_media_durations
            .get(&item.path)
            .copied()
            .unwrap_or(0)
    };
    let timecode = format!(
        "{} / {}",
        format_ms(player.playhead_ms),
        format_ms(dur_ms)
    );
    let play_icon = if player.is_playing {
        "icons/pause.svg"
    } else {
        "icons/play.svg"
    };
    let volume_id: SharedString = format!("{scope}-chat-vid-mute-{msg_idx}-{vid_idx}").into();
    let stage_path = item.path.clone();
    let stage_title = item.display_name.clone();
    let btn_play_path = item.path.clone();
    let btn_play_title = item.display_name.clone();
    let tl_path = item.path.clone();
    let tl_title = item.display_name.clone();

    let hud_fg: Hsla = rgb(0xf4_f4f5).into();
    let hud_muted: Hsla = rgb(0xc6_c9d1).into();

    div()
        .w_full()
        .when(!compact, |el| el.max_w(px(560.0)))
        .when(compact, StyledExt::v_flex)
        .when(!compact, |e| e.h(px(stage_h)))
        .bg(rgb(0x09_090b))
        .rounded(px(12.0))
        .overflow_hidden()
        .relative()
        // Video frame canvas (click toggles play/pause)
        .child(
            div()
                .id(SharedString::from(format!("{scope}-chat-vid-stage-{msg_idx}-{vid_idx}")))
                .w_full()
                .h(px(stage_h))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.chat_video_toggle_play(stage_path.clone(), stage_title.clone(), false);
                    cx.notify();
                }))
                .child(if let Some(img_frame) = frame {
                    app.media_image(img_frame)
                        .w_full()
                        .h_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element()
                } else {
                    icon_svg("icons/film.svg", 24.0, hud_muted).into_any_element()
                }),
        )
        // Bottom dark scrim overlay with WCAG AA scrub rail + transport controls
        .child(
            div()
                .id(SharedString::from(format!("{scope}-chat-vid-scrim-{msg_idx}-{vid_idx}")))
                .w_full()
                .when(!compact, |e| e.absolute().left_0().right_0().bottom_0())
                .bg(rgba(0x0909_0bd9))
                .px(px(10.0))
                .pt(px(5.0))
                .pb(px(7.0))
                .v_flex()
                .gap(px(4.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                // Click + drag WCAG AA scrub rail
                .child(
                    div()
                        .id(SharedString::from(format!("{scope}-chat-vid-scrub-{msg_idx}-{vid_idx}")))
                        .w_full()
                        .h(px(16.0))
                        .flex()
                        .items_center()
                        .relative()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                if let Some(ref mut pl) = this.chat_video_player {
                                    pl.scrub_bounds.set(rail_bounds_down.get());
                                    pl.scrubbing = true;
                                }
                                this.chat_video_scrub_from_x(ev.position.x);
                                cx.notify();
                            }),
                        )
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .w_full()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(rgb(0x52_525c))
                                .relative()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left_0()
                                        .w(relative(frac))
                                        .bg(rgb(0xf4_f4f5)),
                                ),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(relative(frac))
                                .ml(px(-5.0))
                                .w(px(10.0))
                                .h(px(10.0))
                                .rounded_full()
                                .bg(rgb(0xff_ffff)),
                        )
                        .child(
                            canvas(
                                move |bounds, _w, _cx| {
                                    rail_bounds_paint.set(bounds);
                                },
                                |_, (), _w, _cx| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
                // Controls row
                .child(
                    div()
                        .w_full()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .when(compact, Styled::flex_wrap)
                        .gap(px(6.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.0))
                                .min_w_0()
                                .child(
                                    hud_action_button(SharedString::from(format!(
                                        "{scope}-chat-vid-play-{msg_idx}-{vid_idx}"
                                    )))
                                    .px(px(5.0))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        cx.stop_propagation();
                                        this.chat_video_toggle_play(
                                            btn_play_path.clone(),
                                            btn_play_title.clone(),
                                            false,
                                        );
                                        cx.notify();
                                    }))
                                    .child(icon_svg(play_icon, 13.5, hud_fg)),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(hud_fg)
                                        .when(app.volume_open.as_ref() == Some(&volume_id), |el| el.opacity(0.))
                                        .child(timecode),
                                )
                                .child(volume_control(
                                    app,
                                    volume_id,
                                    hud_muted,
                                    true,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(2.0))
                                .flex_shrink_0()
                                .child(
                                    hud_action_button(SharedString::from(format!(
                                        "{scope}-chat-vid-tl-{msg_idx}-{vid_idx}"
                                    )))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        cx.stop_propagation();
                                        this.timeline_add_clip(
                                            tl_path.clone(),
                                            tl_title.clone(),
                                            dur_ms,
                                        );
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(hud_fg)
                                            .child("+ Timeline"),
                                    ),
                                )
                                .child(
                                    hud_action_button(SharedString::from(format!(
                                        "{scope}-chat-vid-exp-{msg_idx}-{vid_idx}"
                                    )))
                                    .px(px(5.0))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.chat_video_set_expanded(true);
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg("icons/maximize-2.svg", 13.0, hud_fg)),
                                ),
                        ),
                ),
        )
}

fn render_cinema_placeholder_card(
    item: &ChatMediaRef,
    vid_idx: usize,
    vctx: MediaViewCtx,
    cx: &mut Context<StudioApp>,
) -> Div {
    let scope = vctx.scope();
    let MediaViewCtx {
        msg_idx,
        compact,
        p,
    } = vctx;
    div()
        .w_full()
        .when(!compact, |el| el.max_w(px(560.0)))
        .rounded(px(12.0))
        .bg(p.well)
        .px(px(12.0))
        .py(px(10.0))
        .h_flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(9.0))
                .flex_1()
                .min_w_0()
                .child(icon_svg("icons/film.svg", 15.0, p.text_secondary))
                .child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_medium()
                                .text_color(p.text)
                                .truncate()
                                .child(item.display_name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .child("Playing in Cinema View"),
                        ),
                ),
        )
        .child(
            borderless_trigger(
                SharedString::from(format!("{scope}-chat-vid-ret-{msg_idx}-{vid_idx}")),
                false,
                p,
            )
            .px(px(8.0))
            .py(px(4.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _w, cx| {
                cx.stop_propagation();
                this.chat_video_set_expanded(false);
                cx.notify();
            }))
            .child(icon_svg("icons/minimize-2.svg", 12.0, p.text_secondary))
            .child(div().text_size(px(11.5)).child("Return inline")),
        )
}

fn render_idle_video_card(
    app: &StudioApp,
    item: &ChatMediaRef,
    vid_idx: usize,
    poster_h: f32,
    single_wide: bool,
    vctx: MediaViewCtx,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let MediaViewCtx {
        msg_idx,
        compact,
        p,
    } = vctx;
    let scope = vctx.scope();
    let thumb = app.chat_media_thumbs.get(&item.path).cloned();
    let poster_h = if compact {
        panel_media_height(app.inspector_width, thumb.as_deref())
    } else {
        poster_h
    };
    let dur_ms = app
        .chat_media_durations
        .get(&item.path)
        .copied()
        .unwrap_or(0);

    let play_path = item.path.clone();
    let play_title = item.display_name.clone();
    let tl_path = item.path.clone();
    let tl_title = item.display_name.clone();
    let exp_path = item.path.clone();
    let exp_title = item.display_name.clone();

    div()
        .id(SharedString::from(format!("{scope}-chat-vid-card-{msg_idx}-{vid_idx}")))
        .when(single_wide, |el| {
            el.w_full().when(!compact, |e| e.max_w(px(560.0)))
        })
        .when(!single_wide, |el| el.flex_1().min_w_0())
        .rounded(px(12.0))
        .bg(p.well)
        .overflow_hidden()
        .v_flex()
        .cursor_pointer()
        .hover(move |s| s.bg(p.surface_hover))
        .on_click(cx.listener(move |this, _, _w, cx| {
            this.chat_video_toggle_play(play_path.clone(), play_title.clone(), false);
            cx.notify();
        }))
        // Poster stage with centered play trigger + duration badge
        .child(
            div()
                .w_full()
                .h(px(poster_h))
                .bg(p.well)
                .relative()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(if let Some(frame) = thumb {
                    app.media_image(frame)
                        .w_full()
                        .h_full()
                        .object_fit(if compact { ObjectFit::Contain } else { ObjectFit::Cover })
                        .into_any_element()
                } else {
                    icon_svg("icons/film.svg", 22.0, p.text_muted).into_any_element()
                })
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .w(px(44.0))
                                .h(px(44.0))
                                .rounded_full()
                                .bg(rgba(0x0909_0bcc))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_svg("icons/play.svg", 18.0, rgb(0xf4_f4f5).into())),
                        ),
                )
                .when(dur_ms > 0, |el| {
                    el.child(
                        div()
                            .absolute()
                            .right(px(8.0))
                            .bottom(px(8.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(rgba(0x0909_0bd9))
                            .font_family(MONO_FONT)
                            .text_size(px(10.5))
                            .text_color(rgb(0xf4_f4f5))
                            .child(format_duration_badge(dur_ms)),
                    )
                }),
        )
        // Footer row: sans-serif filename + borderless "+ Timeline" and Expand
        .child(
            div()
                .w_full()
                .bg(p.surface)
                .px(px(10.0))
                .py(px(7.0))
                .h_flex()
                .items_center()
                .justify_between()
                .when(compact, Styled::flex_wrap)
                .gap(px(6.0))
                .child(
                    attachment_name(format!("{scope}-vid-{msg_idx}-{vid_idx}-name"), &item.display_name, p),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(2.0))
                        .flex_shrink_0()
                        .child(
                            borderless_trigger(
                                SharedString::from(format!("{scope}-chat-vid-idle-tl-{msg_idx}-{vid_idx}")),
                                false,
                                p,
                            )
                            .px(px(6.0))
                            .py(px(3.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                cx.stop_propagation();
                                this.timeline_add_clip(tl_path.clone(), tl_title.clone(), dur_ms);
                                cx.notify();
                            }))
                            .child(div().text_size(px(11.5)).child("+ Timeline")),
                        )
                        .child(
                            borderless_trigger(
                                SharedString::from(format!("{scope}-chat-vid-idle-exp-{msg_idx}-{vid_idx}")),
                                false,
                                p,
                            )
                            .px(px(5.0))
                            .py(px(3.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.chat_video_toggle_play(
                                    exp_path.clone(),
                                    exp_title.clone(),
                                    true,
                                );
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }))
                            .child(icon_svg("icons/maximize-2.svg", 12.5, p.text_secondary)),
                        ),
                ),
        )
}

fn render_videos_section(
    app: &StudioApp,
    videos: &[&ChatMediaRef],
    vctx: MediaViewCtx,
    cx: &mut Context<StudioApp>,
) -> Div {
    let mut container = div().w_full().v_flex().gap(px(8.0));
    let mut pending_idle: Vec<(usize, &ChatMediaRef)> = Vec::new();
    let total_idle = videos
        .iter()
        .filter(|v| {
            app.chat_video_player
                .as_ref()
                .is_none_or(|pl| pl.path != v.path)
        })
        .count();

    let flush_idle = |container: Div,
                      idle_batch: &mut Vec<(usize, &ChatMediaRef)>,
                      cx: &mut Context<StudioApp>|
     -> Div {
        if idle_batch.is_empty() {
            return container;
        }
        let batch = std::mem::take(idle_batch);
        if total_idle == 1 && videos.len() == 1 {
            let (vid_idx, item) = batch[0];
            let poster_h = if vctx.compact { 174.0 } else { 290.0 };
            return container.child(render_idle_video_card(
                app, item, vid_idx, poster_h, true, vctx, cx,
            ));
        }
        if vctx.compact {
            return container.children(batch.into_iter().map(|(vid_idx, item)| {
                render_idle_video_card(app, item, vid_idx, 154.0, true, vctx, cx)
            }));
        }
        if batch.len() == 1 {
            let (vid_idx, item) = batch[0];
            return container.child(render_idle_video_card(
                app, item, vid_idx, 290.0, true, vctx, cx,
            ));
        }
        let mut grid = div().w_full().max_w(px(560.0)).v_flex().gap(px(8.0));
        for pair in batch.chunks(2) {
            let mut row = div().w_full().h_flex().gap(px(8.0));
            for &(vid_idx, item) in pair {
                row = row.child(render_idle_video_card(
                    app, item, vid_idx, 160.0, false, vctx, cx,
                ));
            }
            if pair.len() == 1 {
                row = row.child(div().flex_1().min_w_0());
            }
            grid = grid.child(row);
        }
        container.child(grid)
    };

    for (vid_idx, item) in videos.iter().enumerate() {
        if let Some(player) = app
            .chat_video_player
            .as_ref()
            .filter(|pl| pl.path == item.path)
        {
            container = flush_idle(container, &mut pending_idle, cx);
            if player.expanded_lightbox {
                container = container.child(render_cinema_placeholder_card(item, vid_idx, vctx, cx));
            } else {
                container =
                    container.child(render_active_inline_video(app, item, player, vid_idx, vctx, cx));
            }
        } else {
            pending_idle.push((vid_idx, item));
        }
    }

    flush_idle(container, &mut pending_idle, cx)
}

fn render_audio_strip(
    app: &StudioApp,
    item: &ChatMediaRef,
    aud_idx: usize,
    vctx: MediaViewCtx,
    cx: &mut Context<StudioApp>,
) -> Div {
    let MediaViewCtx {
        msg_idx,
        compact,
        p,
    } = vctx;
    let scope = vctx.scope();
    let is_playing = app
        .chat_audio_preview
        .as_ref()
        .is_some_and(|a| a.path == item.path);
    let dur_ms = app
        .chat_media_durations
        .get(&item.path)
        .copied()
        .unwrap_or(0);

    let play_path = item.path.clone();
    let play_title = item.display_name.clone();
    let a2_path = item.path.clone();
    let a2_title = item.display_name.clone();

    div()
        .w_full()
        .when(!compact, |el| el.max_w(px(560.0)))
        .bg(p.well)
        .rounded(px(10.0))
        .px(px(12.0))
        .py(px(8.0))
        .h_flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(8.0))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .id(SharedString::from(format!("{scope}-chat-aud-play-{msg_idx}-{aud_idx}")))
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded_full()
                        .bg(if is_playing {
                            p.surface_active
                        } else {
                            p.surface_elevated
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            cx.stop_propagation();
                            this.chat_audio_toggle_play(play_path.clone(), play_title.clone());
                            cx.notify();
                        }))
                        .child(icon_svg(
                            if is_playing {
                                "icons/pause.svg"
                            } else {
                                "icons/play.svg"
                            },
                            12.5,
                            p.text,
                        )),
                )
                .child(icon_svg(
                    "icons/audio-lines.svg",
                    13.5,
                    if is_playing { p.text } else { p.text_muted },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .text_color(p.text)
                        .truncate()
                        .child(item.display_name.clone()),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .when(dur_ms > 0, |el| {
                    el.child(
                        div()
                            .font_family(MONO_FONT)
                            .text_size(px(11.0))
                            .text_color(p.text_muted)
                            .child(format_duration_badge(dur_ms)),
                    )
                })
                .child(
                    borderless_trigger(
                        SharedString::from(format!("{scope}-chat-aud-a2-{msg_idx}-{aud_idx}")),
                        false,
                        p,
                    )
                    .px(px(7.0))
                    .py(px(3.5))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        cx.stop_propagation();
                        this.timeline_add_audio_bed(a2_path.clone(), a2_title.clone(), dur_ms);
                        cx.notify();
                    }))
                    .child(div().text_size(px(11.5)).child("+ A2")),
                ),
        )
}

/// Renders an inline media gallery (images, playable videos, and audio previews) for a chat turn.
pub fn render_chat_media_gallery(
    app: &StudioApp,
    refs: &[ChatMediaRef],
    msg_idx: usize,
    compact: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    if refs.is_empty() {
        return div().into_any_element();
    }

    let mut images = Vec::new();
    let mut videos = Vec::new();
    let mut audio = Vec::new();

    for item in refs {
        match item.kind {
            ChatMediaKind::Image => images.push(item),
            ChatMediaKind::Video => videos.push(item),
            ChatMediaKind::Audio => audio.push(item),
        }
    }

    let vctx = MediaViewCtx {
        msg_idx,
        compact,
        p,
    };

    div()
        .w_full()
        .v_flex()
        .gap(px(8.0))
        .when(!images.is_empty(), |el| {
            el.child(render_images_section(app, &images, vctx, cx))
        })
        .when(!videos.is_empty(), |el| {
            el.child(render_videos_section(app, &videos, vctx, cx))
        })
        .when(!audio.is_empty(), |el| {
            el.child(div().w_full().v_flex().gap(px(6.0)).children(
                audio.iter().enumerate().map(|(aud_idx, item)| {
                    render_audio_strip(app, item, aud_idx, vctx, cx)
                }),
            ))
        })
        .into_any_element()
}

pub(crate) fn volume_control(
    app: &StudioApp,
    id: SharedString,
    color: Hsla,
    inline: bool,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let level = app.studio_defaults.volume.effective();
    let icon = match level {
        0 => "icons/volume-x.svg",
        1..=49 => "icons/volume-1.svg",
        _ => "icons/volume-2.svg",
    };
    let open = app.volume_open.as_ref() == Some(&id);
    let hover_id = id.clone();
    let click_id = id.clone();
    let height = if inline { 24. } else { 30. };
    let bounds = Rc::new(Cell::new(Bounds::default()));
    // The cinema backdrop occludes the root mouse handlers. Capture drag
    // events on the window so releasing outside the rail also ends the drag.
    let drag = cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
        if this.volume_drag.is_some() && ev.pressed_button == Some(MouseButton::Left) {
            this.drag_volume(ev.position.x);
            cx.notify();
        }
    });
    let release = cx.listener(|this, ev: &MouseUpEvent, _, cx| {
        if ev.button == MouseButton::Left && this.volume_drag.take().is_some() {
            cx.notify();
        }
    });
    let paint_bounds = bounds.clone();
    let frac = f32::from(level) / 100.;
    div()
        .id(SharedString::from(format!("{id}-group")))
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .cursor_pointer()
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered {
                this.volume_open = Some(hover_id.clone());
            } else if this.volume_open.as_ref() == Some(&hover_id) && this.volume_drag.is_none() {
                this.volume_open = None;
            }
            cx.notify();
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            cx.stop_propagation();
            let dy = ev.delta.pixel_delta(px(1.)).y;
            if dy != px(0.) {
                this.set_volume(this.studio_defaults.volume.step(dy > px(0.)));
                cx.notify();
            }
        }))
        .tooltip(move |w, cx| {
            gpui_kit::component::tooltip::Tooltip::new(format!("Volume {level}%")).build(w, cx)
        })
        // Cover the timecode in compact cards so the speaker stays under the pointer.
        .when(open, |el| {
            el.when(inline, |el| el.ml(px(-96.)))
                .rounded_full()
                .bg(rgb(0x23252b))
                .child(
                    div().px(px(8.)).child(
                        div()
                            .id(SharedString::from(format!("{id}-slider")))
                            .track_focus(&app.volume_focus)
                            .relative()
                            .w(px(80.))
                            .h(px(height))
                            .flex()
                            .items_center()
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                let key = ev.keystroke.key.as_str();
                                if matches!(key, "up" | "down") {
                                    cx.stop_propagation();
                                    this.set_volume(this.studio_defaults.volume.step(key == "up"));
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, w, cx| {
                                    cx.stop_propagation();
                                    w.focus(&this.volume_focus, cx);
                                    this.volume_drag = Some(bounds.get());
                                    this.drag_volume(ev.position.x);
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(3.))
                                    .rounded_full()
                                    .bg(rgb(0x686c75))
                                    .child(
                                        div()
                                            .w(relative(frac))
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(0xf4f4f5)),
                                    ),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(frac))
                                    .ml(px(-5.))
                                    .size(px(10.))
                                    .rounded_full()
                                    .bg(rgb(0xffffff)),
                            )
                            .child(
                                canvas(move |b, _, _| paint_bounds.set(b), move |_, (), w, _| {
                                    w.on_mouse_event(move |ev, phase, w, cx| {
                                        if phase.capture() { drag(ev, w, cx); }
                                    });
                                    w.on_mouse_event(move |ev, phase, w, cx| {
                                        if phase.capture() { release(ev, w, cx); }
                                    });
                                })
                                    .absolute()
                                    .inset_0(),
                            ),
                    ),
                )
        })
        .child(
            div()
                .id(id)
                .size(px(height))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.volume_open = Some(click_id.clone());
                    this.toggle_mute();
                    cx.notify();
                }))
                .child(icon_svg(
                    icon,
                    if inline { 13.5 } else { 15. },
                    if open { rgb(0xffffff).into() } else { color },
                )),
        )
}
