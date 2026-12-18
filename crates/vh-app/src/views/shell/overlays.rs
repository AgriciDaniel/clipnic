//! Floating studio overlays: Command Palette (`Ctrl+K`), Contact-Sheet / Still
//! Lightbox, and Undo Delete pill.

use crate::assets::icon_svg;
use crate::state::{NavSection, StudioApp};
use crate::theme::{MONO_FONT, Palette, format_ms};
use crate::views::export_modal::render_export_modal;
use crate::views::primitives::popover_anim;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

type StudioActionEntry = (&'static str, &'static str, &'static str, fn(&mut StudioApp));

pub fn render_overlays(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Vec<AnyElement> {
    let mut out = Vec::new();

    // 1. Bottom-center Undo Delete pill
    if let Some(ref pending) = app.pending_delete {
        out.push(
            div()
                .id("overlay-undo-delete")
                .absolute()
                .bottom(px(22.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .occlude()
                        .h_flex()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(16.0))
                        .py(px(9.0))
                        .rounded_full()
                        .bg(p.surface_elevated)
                        .border_1()
                        .border_color(p.hairline_strong)
                        .shadow_lg()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(p.text_secondary)
                                .child(format!("Deleted \"{}\"", pending.conv.title)),
                        )
                        .child(
                            div()
                                .id("btn-undo-del")
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded_full()
                                .bg(p.primary)
                                .text_size(px(12.0))
                                .font_medium()
                                .text_color(p.primary_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.undo_delete_conversation();
                                    cx.notify();
                                }))
                                .child("Undo"),
                        )
                        .child(
                            div()
                                .id("btn-dismiss-del")
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.pending_delete = None;
                                    cx.notify();
                                }))
                                .child(icon_svg("icons/x.svg", 12.5, p.text_muted)),
                        ),
                )
                .into_any_element(),
        );
    }

    // 2. Image Gallery Lightbox for contact sheets, stills, and chat media
    if let Some((ref path, ref img_ref)) = app.lightbox_image {
        let filename = path
            .file_name()
            .map_or_else(|| "Preview".to_owned(), |n| n.to_string_lossy().to_string());
        let dims = app.chat_media_dimensions.get(path).copied();
        let gallery_len = app.lightbox_gallery.len();
        let gallery_pos = app.lightbox_gallery_idx + 1;
        let path_for_attach = path.clone();

        out.push(
            div()
                .id("overlay-lightbox-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00_0000cc))
                .flex()
                .items_center()
                .justify_center()
                .p(px(28.0))
                .on_click(cx.listener(|this, _, _w, cx| {
                    this.close_image_lightbox();
                    cx.notify();
                }))
                .child(
                    div()
                        .id("overlay-lightbox-card")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w_full()
                        .max_w(px(1120.0))
                        .max_h(px(800.0))
                        .rounded(px(14.0))
                        .bg(p.surface_elevated)
                        .border_1()
                        .border_color(p.hairline_strong)
                        .shadow_lg()
                        .p(px(16.0))
                        .v_flex()
                        .gap(px(12.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_medium()
                                                .text_color(p.text)
                                                .truncate()
                                                .child(filename),
                                        )
                                        .when_some(dims, |el, (w, h)| {
                                            el.child(
                                                div()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_muted)
                                                    .child(format!("{w} x {h}")),
                                            )
                                        })
                                        .when(gallery_len > 1, |el| {
                                            el.child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(6.0))
                                                    .bg(p.surface_subtle)
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_secondary)
                                                    .child(format!("{gallery_pos} / {gallery_len}")),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .id("lightbox-use-in-chat")
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .rounded(px(8.0))
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(p.surface_hover))
                                                .on_click(cx.listener(move |this, _, _w, cx| {
                                                    if this.active_section == NavSection::Studio {
                                                        this.attach_media_to_docked_chat(
                                                            path_for_attach.clone(),
                                                        );
                                                    } else {
                                                        this.attach_media_to_chat(
                                                            path_for_attach.clone(),
                                                        );
                                                    }
                                                    this.close_image_lightbox();
                                                    cx.notify();
                                                }))
                                                .child(icon_svg(
                                                    "icons/paperclip.svg",
                                                    13.5,
                                                    p.text_secondary,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_medium()
                                                        .text_color(p.text)
                                                        .child("Use in Chat"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("lightbox-close")
                                                .p(px(6.0))
                                                .rounded(px(8.0))
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(p.surface_hover))
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.close_image_lightbox();
                                                    cx.notify();
                                                }))
                                                .child(icon_svg(
                                                    "icons/x.svg",
                                                    14.5,
                                                    p.text_secondary,
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(620.0))
                                .rounded(px(10.0))
                                .bg(p.well)
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    app.media_image(img_ref.clone())
                                        .w_full()
                                        .h_full()
                                        .object_fit(ObjectFit::Contain),
                                )
                                .when(gallery_len > 1, |stage| {
                                    stage
                                        .child(
                                            div()
                                                .id("lightbox-prev")
                                                .absolute()
                                                .left(px(14.0))
                                                .top(relative(0.5))
                                                .mt(px(-20.0))
                                                .w(px(40.0))
                                                .h(px(40.0))
                                                .rounded_full()
                                                .bg(rgba(0x09_090bcc))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgba(0x1f_1f23e6)))
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.lightbox_step(-1);
                                                    cx.notify();
                                                }))
                                                .child(icon_svg(
                                                    "icons/chevron-left.svg",
                                                    18.0,
                                                    rgb(0xf4_f4f6).into(),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("lightbox-next")
                                                .absolute()
                                                .right(px(14.0))
                                                .top(relative(0.5))
                                                .mt(px(-20.0))
                                                .w(px(40.0))
                                                .h(px(40.0))
                                                .rounded_full()
                                                .bg(rgba(0x09_090bcc))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgba(0x1f_1f23e6)))
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.lightbox_step(1);
                                                    cx.notify();
                                                }))
                                                .child(icon_svg(
                                                    "icons/chevron-right.svg",
                                                    18.0,
                                                    rgb(0xf4_f4f6).into(),
                                                )),
                                        )
                                }),
                        ),
                )
                .into_any_element(),
        );
    } else if let Some(ref pending_path) = app.lightbox_pending_path {
        let filename = pending_path
            .file_name()
            .map_or_else(|| "Preview".to_owned(), |n| n.to_string_lossy().to_string());
        let gallery_len = app.lightbox_gallery.len();
        let gallery_pos = app.lightbox_gallery_idx + 1;

        out.push(
            div()
                .id("overlay-lightbox-loading-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00_0000cc))
                .flex()
                .items_center()
                .justify_center()
                .p(px(28.0))
                .on_click(cx.listener(|this, _, _w, cx| {
                    this.close_image_lightbox();
                    cx.notify();
                }))
                .child(
                    div()
                        .id("overlay-lightbox-loading-card")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w_full()
                        .max_w(px(720.0))
                        .rounded(px(14.0))
                        .bg(p.surface_elevated)
                        .border_1()
                        .border_color(p.hairline_strong)
                        .shadow_lg()
                        .p(px(16.0))
                        .v_flex()
                        .gap(px(12.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_medium()
                                                .text_color(p.text)
                                                .truncate()
                                                .child(filename),
                                        )
                                        .when(gallery_len > 1, |el| {
                                            el.child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(6.0))
                                                    .bg(p.surface_subtle)
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_secondary)
                                                    .child(format!("{gallery_pos} / {gallery_len}")),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .id("lightbox-loading-close")
                                        .p(px(6.0))
                                        .rounded(px(8.0))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(p.surface_hover))
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.close_image_lightbox();
                                            cx.notify();
                                        }))
                                        .child(icon_svg("icons/x.svg", 14.5, p.text_secondary)),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(360.0))
                                .rounded(px(10.0))
                                .bg(p.well)
                                .v_flex()
                                .items_center()
                                .justify_center()
                                .gap(px(8.0))
                                .child(icon_svg("icons/film.svg", 22.0, p.text_muted))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_medium()
                                        .text_color(p.text_secondary)
                                        .child("Loading image preview..."),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_muted)
                                        .child("Press Esc or click outside to close"),
                                ),
                        ),
                )
                .into_any_element(),
        );
    }

    // 3. Cinema Video Lightbox for expanded chat video playback
    if let Some(player) = app
        .chat_video_player
        .as_ref()
        .filter(|v| v.expanded_lightbox)
    {
        let path_stage = player.path.clone();
        let title_stage = player.title.clone();
        let path_ctrl = player.path.clone();
        let title_ctrl = player.title.clone();
        let path_transport_tl = player.path.clone();
        let title_transport_tl = player.title.clone();
        let header_title = player.title.clone();
        let playhead_ms = player.playhead_ms;
        let duration_ms = player.duration_ms;
        let is_playing = player.is_playing;
        let has_inline_card = app.has_mounted_inline_video_card(&player.path);
        let frame_img = player
            .current_frame
            .clone()
            .or_else(|| app.chat_media_thumbs.get(&player.path).cloned());
        let rail_bounds = Rc::new(Cell::new(Bounds::default()));
        let rail_bounds_paint = Rc::clone(&rail_bounds);
        let rail_bounds_down = Rc::clone(&rail_bounds);
        let (rail_bg, fill_bg, thumb_bg) = if app.is_dark {
            (rgb(0x52_525c), rgb(0xf4_f4f5), rgb(0xff_ffff))
        } else {
            (rgb(0xa1_a1aa), rgb(0x18_181b), rgb(0x09_090b))
        };
        let progress = if duration_ms > 0 {
            ((playhead_ms as f64) / (duration_ms as f64)).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        out.push(
            div()
                .id("overlay-cinema-video-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00_0000cc))
                .flex()
                .items_center()
                .justify_center()
                .p(px(28.0))
                .on_click(cx.listener(|this, _, _w, cx| {
                    this.dismiss_cinema_video_lightbox();
                    cx.notify();
                }))
                .child(
                    div()
                        .id("overlay-cinema-video-card")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w_full()
                        .max_w(px(1060.0))
                        .h_full()
                        .max_h(px(760.0))
                        .rounded(px(14.0))
                        .bg(p.surface_elevated)
                        .border_1()
                        .border_color(p.hairline_strong)
                        .shadow_lg()
                        .p(px(16.0))
                        .v_flex()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_medium()
                                                .text_color(p.text)
                                                .truncate()
                                                .child(header_title),
                                        )
                                        .when(duration_ms > 0, |el| {
                                            el.child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(6.0))
                                                    .bg(p.surface_subtle)
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_muted)
                                                    .child(format_ms(duration_ms)),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .when(has_inline_card, |el| {
                                            el.child(
                                                div()
                                                    .id("cinema-minimize")
                                                    .p(px(6.0))
                                                    .rounded(px(8.0))
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(p.surface_hover))
                                                    .on_click(cx.listener(|this, _, _w, cx| {
                                                        this.dismiss_cinema_video_lightbox();
                                                        cx.notify();
                                                    }))
                                                    .child(icon_svg(
                                                        "icons/minimize-2.svg",
                                                        14.5,
                                                        p.text_secondary,
                                                    )),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("cinema-close")
                                                .p(px(6.0))
                                                .rounded(px(8.0))
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(p.surface_hover))
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.chat_video_stop();
                                                    cx.notify();
                                                }))
                                                .child(icon_svg(
                                                    "icons/x.svg",
                                                    14.5,
                                                    p.text_secondary,
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("cinema-video-stage")
                                .relative()
                                .w_full()
                                .flex_1()
                                .min_h(px(360.0))
                                .bg(rgb(0x09_090b))
                                .rounded(px(10.0))
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.chat_video_toggle_play(
                                        path_stage.clone(),
                                        title_stage.clone(),
                                        true,
                                    );
                                    cx.notify();
                                }))
                                .when_some(frame_img, |el, frame| {
                                    el.child(
                                        app.media_image(frame)
                                            .w_full()
                                            .h_full()
                                            .object_fit(ObjectFit::Contain),
                                    )
                                })
                                .when(!is_playing, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .w(px(56.0))
                                                    .h(px(56.0))
                                                    .rounded_full()
                                                    .bg(rgba(0x09_090baa))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .pl(px(3.0))
                                                    .child(icon_svg(
                                                        "icons/play.svg",
                                                        22.0,
                                                        rgb(0xff_ffff).into(),
                                                    )),
                                            ),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .v_flex()
                                .gap(px(8.0))
                                .w_full()
                                .child(
                                    div()
                                        .id("cinema-scrub-rail")
                                        .w_full()
                                        .h(px(18.0))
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
                                        .child(
                                            div()
                                                .w_full()
                                                .h(px(4.0))
                                                .rounded_full()
                                                .bg(rail_bg)
                                                .relative()
                                                .overflow_hidden()
                                                .when(progress > 0.002, |rail| {
                                                    rail.child(
                                                        div()
                                                            .absolute()
                                                            .top_0()
                                                            .bottom_0()
                                                            .left_0()
                                                            .w(relative(progress))
                                                            .rounded_full()
                                                            .bg(fill_bg),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(relative(progress))
                                                .ml(px(-6.0))
                                                .w(px(12.0))
                                                .h(px(12.0))
                                                .rounded_full()
                                                .bg(thumb_bg)
                                                .shadow_sm(),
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
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(10.0))
                                                .child(
                                                    div()
                                                        .id("cinema-play-pause")
                                                        .w(px(30.0))
                                                        .h(px(30.0))
                                                        .rounded(px(8.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .hover(move |s| s.bg(p.surface_hover))
                                                        .on_click(cx.listener(
                                                            move |this, _, _w, cx| {
                                                                this.chat_video_toggle_play(
                                                                    path_ctrl.clone(),
                                                                    title_ctrl.clone(),
                                                                    true,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(icon_svg(
                                                            if is_playing {
                                                                "icons/pause.svg"
                                                            } else {
                                                                "icons/play.svg"
                                                            },
                                                            15.0,
                                                            p.text,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(MONO_FONT)
                                                        .text_size(px(12.0))
                                                        .text_color(p.text_secondary)
                                                        .child(format!(
                                                            "{} / {}",
                                                            format_ms(playhead_ms),
                                                            format_ms(duration_ms)
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(crate::views::chat_media::volume_control(
                                                    app,
                                                    "cinema-mute-toggle".into(),
                                                    p.text_secondary,
                                                    false,
                                                    cx,
                                                ))
                                                .child(
                                                    div()
                                                        .id("cinema-transport-add-timeline")
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(5.0))
                                                        .px(px(9.0))
                                                        .py(px(6.0))
                                                        .rounded(px(8.0))
                                                        .cursor_pointer()
                                                        .hover(move |s| s.bg(p.surface_hover))
                                                        .on_click(cx.listener(
                                                            move |this, _, _w, cx| {
                                                                this.timeline_add_clip(
                                                                    path_transport_tl.clone(),
                                                                    title_transport_tl.clone(),
                                                                    duration_ms,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(icon_svg(
                                                            "icons/plus.svg",
                                                            13.0,
                                                            p.text_secondary,
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_medium()
                                                                .text_color(p.text_secondary)
                                                                .child("Timeline"),
                                                        ),
                                                ),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        );
    }

    // 4. Command Palette (Ctrl+K)
    if app.command_palette_open {
        let q = app.command_input.read(cx).value().to_string();
        let items = palette_items(app, &q);
        let selected = app.palette_selected_index(&q, items.len());
        let mut rows = div().v_flex().gap(px(2.0));
        let mut last_group = "";
        for (ix, item) in items.into_iter().enumerate() {
            if item.group != last_group {
                last_group = item.group;
                if !item.group.is_empty() {
                    rows = rows.child(
                        div()
                            .px(px(10.0))
                            .pt(px(8.0))
                            .pb(px(2.0))
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.text_muted)
                            .child(item.group),
                    );
                }
            }
            let is_selected = ix == selected;
            let action = item.action.clone();
            rows = rows.child(
                div()
                    .id(SharedString::from(item.id.clone()))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(9.0))
                    .cursor_pointer()
                    .when(is_selected, |el| el.bg(p.surface_hover))
                    .hover(move |s| s.bg(p.surface_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        run_palette_action(this, action.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(9.0))
                            .min_w_0()
                            .flex_1()
                            .when_some(item.icon, |el, icon| {
                                el.child(icon_svg(icon, 14.0, p.text_secondary))
                            })
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_medium()
                                    .text_color(p.text)
                                    .truncate()
                                    .child(item.title),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(240.0))
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(p.text_muted)
                            .child(item.desc),
                    ),
            );
        }

        let palette_card = div()
            .id("overlay-cmd-card")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // Up and Down move the highlight before the search box can use them.
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                if matches!(key, "up" | "down") {
                    this.palette_key(key, window, cx);
                    cx.stop_propagation();
                }
            }))
            .w(px(540.0))
            .rounded(px(18.0))
            .bg(p.surface_elevated)
            .border_1()
            .border_color(p.hairline_strong)
            .shadow_lg()
            .p(px(10.0))
            .v_flex()
            .gap(px(8.0))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(10.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.hairline)
                    .child(icon_svg("icons/search.svg", 14.0, p.text_muted))
                    .child(div().flex_1().child(Input::new(&app.command_input).appearance(false))),
            )
            .child(
                div()
                    .max_h(px(360.0))
                    .overflow_y_scrollbar()
                    .id("cmd-palette-scroll")
                    .child(rows),
            );

        let palette_node: AnyElement = if app.reduce_motion {
            palette_card.into_any_element()
        } else {
            palette_card
                .with_animation(
                    "cmd-palette-open",
                    popover_anim(),
                    Styled::opacity,
                )
                .into_any_element()
        };

        out.push(
            div()
                .id("overlay-cmd-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(Hsla::from(rgb(0x00_0000)).opacity(0.45))
                .flex()
                .items_start()
                .justify_center()
                .pt(px(96.0))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.command_palette_open = false;
                    let root = this.focus_handle.clone();
                    window.focus(&root, cx);
                    cx.notify();
                }))
                .child(palette_node)
                .into_any_element(),
        );
    }

    if let Some(modal) = render_export_modal(app, p, cx) {
        out.push(modal);
    }
    out
}

/// What a palette row does when it is clicked or chosen with Enter.
#[derive(Clone)]
pub enum PaletteAction {
    Place(NavSection),
    Older(crate::places::OlderScreen),
    Chat(vh_core::ConversationId),
    Specialist(vh_core::AgentId),
    Studio(fn(&mut StudioApp)),
    Menu(crate::views::studio_menu::StudioCommand),
    Video(vh_core::ProjectSlug),
    Theme,
}

/// One row of the command palette.
#[derive(Clone)]
pub struct PaletteItem {
    pub id: String,
    pub group: &'static str,
    pub icon: Option<&'static str>,
    pub title: String,
    pub desc: String,
    pub action: PaletteAction,
}

/// The palette rows for a query, in the order they are drawn. Both the drawing and the
/// keyboard (Up, Down, Enter) use this list, so Enter runs exactly the highlighted row.
pub fn palette_items(app: &StudioApp, query: &str) -> Vec<PaletteItem> {
    let q = query.trim().to_ascii_lowercase();
    let mut items = Vec::new();
    for place in crate::places::SIDEBAR_PLACES {
        let desc = match place {
            NavSection::Projects => "Start a new video or open one",
            NavSection::Studio => "Watch, edit and direct the open video",
            _ => "Defaults, look and tool health",
        };
        if !q.is_empty()
            && !place.label().to_ascii_lowercase().contains(&q)
            && !desc.to_ascii_lowercase().contains(&q)
        {
            continue;
        }
        items.push(PaletteItem {
            id: format!("cmd-nav-{}", place.label()),
            group: "",
            icon: Some(place.icon_path()),
            title: if place == NavSection::Projects { "New video" } else { place.label() }.to_owned(),
            desc: desc.to_owned(),
            action: PaletteAction::Place(place),
        });
    }
    for screen in crate::places::OlderScreen::ALL
        .into_iter()
        .filter(|o| *o != crate::places::OlderScreen::ShotDirector && o.matches(&q))
    {
        items.push(PaletteItem {
            id: screen.id().to_owned(),
            group: "Older screens",
            icon: Some(screen.icon_path()),
            title: screen.title().to_owned(),
            desc: screen.description().to_owned(),
            action: PaletteAction::Older(screen),
        });
    }
    if !q.is_empty() {
        for video in app
            .projects
            .iter()
            .filter(|v| v.title.to_lowercase().contains(&q))
        {
            items.push(PaletteItem {
                id: format!("video-{}", video.slug),
                group: "Videos",
                icon: Some("icons/film.svg"),
                title: video.title.clone(),
                desc: "Open in Studio".into(),
                action: PaletteAction::Video(video.slug.clone()),
            });
        }
        if "switch theme dark light look".contains(&q) {
            items.push(PaletteItem {
                id: "theme".into(),
                group: "Look",
                icon: Some("icons/sun.svg"),
                title: "Switch theme".into(),
                desc: "Light or dark".into(),
                action: PaletteAction::Theme,
            });
        }
    }
    // Earlier chats, found by title, open in the older conversation screen.
    if !q.is_empty() {
        for c in app
            .conversations
            .iter()
            .filter(|c| matches!(q.as_str(), "conversation" | "conversations") || c.title.to_ascii_lowercase().contains(&q))
        {
            items.push(PaletteItem {
                id: format!("cmd-conv-{}", c.id.as_str()),
                group: "Conversations",
                icon: Some("icons/message-square.svg"),
                title: c.title.clone(),
                desc: "Open chat".to_owned(),
                action: PaletteAction::Chat(c.id.clone()),
            });
        }
        for role in app
            .ai_roles
            .iter()
            .filter(|r| {
                r.name.to_ascii_lowercase().contains(&q) || r.role.to_ascii_lowercase().contains(&q)
            })
            .take(6)
        {
            items.push(PaletteItem {
                id: format!("cmd-role-{}", role.id),
                group: "Chats",
                icon: None,
                title: format!("Chat with {}", role.name),
                desc: role.role.clone(),
                action: PaletteAction::Specialist(vh_core::AgentId::new(role.id.clone())),
            });
        }
    }
    // Studio actions, shown when the query matches one.
    if app.active_section == NavSection::Studio || app.selected_slug.is_some() {
        for (index, (section, title, command)) in
            crate::views::studio_menu::commands(app).into_iter().enumerate()
        {
            if command == crate::views::studio_menu::StudioCommand::Libraries {
                continue;
            }
            let group = if section.is_empty() {
                "Studio"
            } else {
                section
            };
            if title.to_lowercase().contains(&q) || group.to_lowercase().contains(&q) {
                items.push(PaletteItem {
                    id: format!("studio-menu-{index}"),
                    group,
                    icon: None,
                    title,
                    desc: String::new(),
                    action: PaletteAction::Menu(command),
                });
            }
        }
    }
    let studio_actions: [StudioActionEntry; 18] = [
        (
            "motion",
            "Reduce motion",
            "Toggle animations",
            StudioApp::toggle_reduce_motion,
        ),
        (
            "toggle-sidebar",
            "Toggle sidebar",
            "Ctrl+B",
            StudioApp::toggle_sidebar,
        ),
        (
            "wider-sidebar",
            "Widen sidebar",
            "Resize by 16 pixels",
            |a| a.update_sidebar_width(a.sidebar_width + 16.),
        ),
        (
            "narrow-sidebar",
            "Narrow sidebar",
            "Resize by 16 pixels",
            |a| a.update_sidebar_width(a.sidebar_width - 16.),
        ),
        (
            "cmd-act-produce",
            "Make every shot",
            "Make the shots in the shot plan, then cut and check",
            StudioApp::start_full_production,
        ),
        (
            "cmd-act-polish",
            "Polish the recording",
            "Fix eye contact and voice, even out loudness",
            StudioApp::trigger_polish,
        ),
        (
            "cmd-act-voice-polish",
            "Polish the voice only",
            "Clean the voice of a screen recording",
            StudioApp::trigger_voice_only_polish,
        ),
        (
            "cmd-act-sync-test",
            "Check lip sync",
            "Measure sound and picture offset here",
            StudioApp::trigger_sync_test,
        ),
        (
            "cmd-act-short-9x16",
            "Export a vertical short",
            "Export the edited timeline in 9:16",
            |app| {
                if app.selected_slug.is_none() {
                    app.show_notice("Select a film project first");
                    return;
                }
                app.open_export_modal();
                app.selected_export_preset = vh_edl::ExportPresetKind::VerticalShort9x16;
            },
        ),
        (
            "cmd-act-saas-motion",
            "Start a product motion scene",
            "Animated product scene template",
            StudioApp::trigger_scaffold_saas_motion,
        ),
        (
            "cmd-act-style-teardown",
            "Study the style",
            "Look and pacing notes",
            StudioApp::trigger_style_teardown,
        ),
        (
            "cmd-act-smoke-sandbox",
            "Test the motion tools",
            "Render a tiny test scene",
            StudioApp::trigger_smoke_render_sandbox,
        ),
        (
            "cmd-act-flow-packet",
            "Prepare shots for Google Flow",
            "Write the shot list Flow needs",
            StudioApp::trigger_init_flow_packet,
        ),
        (
            "cmd-act-scene-add",
            "Add Blank Scene",
            "Append a new scene beat to project",
            StudioApp::add_blank_scene,
        ),
        (
            "cmd-act-scene-approve",
            "Approve First Pending Scene",
            "Mark next scene beat approved",
            StudioApp::approve_first_pending_scene,
        ),
        (
            "cmd-act-scene-approve-all",
            "Approve All Scenes",
            "Approve all storyboard scene beats",
            StudioApp::approve_all_scenes,
        ),
        (
            "cmd-act-scene-move",
            "Swap First Two Scenes",
            "Reorder opening scene sequence",
            |this| {
                if this.scenes.len() >= 2 {
                    this.move_scene(0, 1);
                }
            },
        ),
        (
            "cmd-act-scene-delete",
            "Remove Last Scene",
            "Delete trailing storyboard scene beat",
            |this| {
                if let Some(id) = this.scenes.last().map(|s| s.scene_id.clone()) {
                    this.delete_scene(&id);
                } else {
                    this.show_notice("No scenes to remove");
                }
            },
        ),
    ];
    for (id, title, desc, action) in studio_actions {
        if q.is_empty()
            || (!title.to_ascii_lowercase().contains(&q) && !desc.to_ascii_lowercase().contains(&q))
        {
            continue;
        }
        items.push(PaletteItem {
            id: id.to_owned(),
            group: "Actions",
            icon: None,
            title: title.to_owned(),
            desc: desc.to_owned(),
            action: PaletteAction::Studio(action),
        });
    }
    items
}

/// Closes the palette and does what the chosen row says.
pub fn run_palette_action(
    this: &mut StudioApp,
    action: PaletteAction,
    window: &mut Window,
    cx: &mut Context<StudioApp>,
) {
    this.command_palette_open = false;
    // Give focus back to the app so the hidden search box does not keep Ctrl+K and
    // other keys after the palette closes.
    let root = this.focus_handle.clone();
    window.focus(&root, cx);
    if matches!(
        &action,
        PaletteAction::Place(_)
            | PaletteAction::Older(_)
            | PaletteAction::Chat(_)
            | PaletteAction::Specialist(_)
            | PaletteAction::Video(_)
    ) {
        this.final_check_open = false;
    }
    match action {
        PaletteAction::Video(slug) => crate::places::open_video(this, &slug, false),
        PaletteAction::Theme => this.toggle_theme(window, cx),
        PaletteAction::Place(place) => crate::places::open_place(this, place),
        PaletteAction::Older(screen) => screen.open(this, window, cx),
        PaletteAction::Chat(cid) => {
            this.open_conversation(&cid, cx);
            this.active_section = NavSection::Conversation;
        }
        PaletteAction::Specialist(aid) => {
            this.start_chat_with_specialist(aid, None, window, cx);
        }
        PaletteAction::Menu(command) => {
            this.final_check_open = false;
            this.active_section = NavSection::Studio;
            command.run(this, window, cx);
        }
        PaletteAction::Studio(f) => f(this),
    }
    cx.notify();
}
