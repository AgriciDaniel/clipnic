//! Shared chat composer helpers for clipboard paste, staged attachment chips,
//! queued follow-up strips, and `@`/`/` autocomplete menus across all three
//! composers (New Conversation, Active Conversation, and Docked Studio Chat).

use crate::assets::icon_svg;
use crate::clipboard::AttachmentKind;
use crate::state::{AttachmentTarget, StudioApp, classify_attachment_kind_cached};
use crate::theme::{Palette, format_bytes};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use vh_core::ConversationId;

/// Shared `Textarea::on_paste` interceptor for clipboard images, file paths,
/// and Wayland clipboard fallback payloads.
pub fn clipboard_paste_handler(
    app_entity: Entity<StudioApp>,
    target: AttachmentTarget,
) -> impl Fn(&ClipboardItem, &mut Window, &mut App) -> bool + 'static {
    move |item: &ClipboardItem, _window: &mut Window, cx: &mut App| {
        app_entity.update(cx, |this, cx| {
            let consumed = this.handle_clipboard_paste(item, target, cx);
            if consumed {
                cx.notify();
            }
            consumed
        })
    }
}

/// Renders staged attachments for `target` as calm dark-graphite chips with
/// 28x28 media thumbnails or icons, truncated sans-serif filenames, quiet
/// size/folder metadata, click-to-preview, and borderless remove controls.
pub fn render_staged_attachment_chips(
    app: &StudioApp,
    target: AttachmentTarget,
    id_prefix: &'static str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<AnyElement> {
    let paths = app.staged_attachments(target);
    let time = (target == AttachmentTarget::DockedChat)
        .then(|| app.timeline_tag_label())
        .flatten();
    if paths.is_empty() && time.is_none() {
        return None;
    }

    let image_gallery: Vec<PathBuf> = paths
        .iter()
        .filter(|path| {
            classify_attachment_kind_cached(path, app.attachment_meta_cache.get(*path).copied())
                == AttachmentKind::Image
        })
        .cloned()
        .collect();

    Some(
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .when_some(time, |row, label| {
                row.child(
                    div()
                        .h_flex()
                        .gap(px(6.))
                        .pl(px(9.))
                        .pr(px(3.))
                        .h(px(26.))
                        .rounded(px(7.))
                        .bg(p.surface_active)
                        .text_color(p.text)
                        .text_size(px(12.))
                        .child(label)
                        .child(
                            div()
                                .id("remove-timeline-time")
                                .size(px(20.))
                                .h_flex()
                                .justify_center()
                                .cursor_pointer()
                                .rounded(px(5.))
                                .hover(move |s| s.bg(p.surface_hover))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.remove_timeline_tag();
                                    cx.notify();
                                }))
                                .child(icon_svg("icons/x.svg", 12., p.text_muted)),
                        ),
                )
            })
            .children(paths.into_iter().enumerate().map(|(idx, path)| {
                let meta = app.attachment_meta_cache.get(&path).copied();
                let kind = classify_attachment_kind_cached(&path, meta);
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                let meta_label = match kind {
                    AttachmentKind::Folder => "Folder".to_owned(),
                    _ => meta.map_or_else(String::new, |m| format_bytes(m.size_bytes)),
                };

                let thumb_el: AnyElement = match kind {
                    AttachmentKind::Image => {
                        if let Some(thumb) = app.chat_media_thumbs.get(&path) {
                            app.media_image(thumb.clone())
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .into_any_element()
                        } else {
                            // The bounded thumbnail worker is already loading this path.
                            // A second path-based load stays in GPUI's application cache.
                            icon_svg("icons/image.svg", 14.0, p.text_secondary).into_any_element()
                        }
                    }
                    AttachmentKind::Video => {
                        if let Some(thumb) = app.chat_media_thumbs.get(&path) {
                            app.media_image(thumb.clone())
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .into_any_element()
                        } else {
                            icon_svg("icons/film.svg", 14.0, p.text_secondary).into_any_element()
                        }
                    }
                    AttachmentKind::Audio => {
                        icon_svg("icons/audio-lines.svg", 14.0, p.text_secondary).into_any_element()
                    }
                    AttachmentKind::Folder => {
                        icon_svg("icons/folder.svg", 14.0, p.text_secondary).into_any_element()
                    }
                    AttachmentKind::File => {
                        icon_svg("icons/file-text.svg", 14.0, p.text_secondary).into_any_element()
                    }
                };

                let previewable = matches!(
                    kind,
                    AttachmentKind::Image | AttachmentKind::Video | AttachmentKind::Audio
                );
                let open_path = path;
                let open_name = name.clone();
                let open_gallery = image_gallery.clone();

                div()
                    .id(SharedString::from(format!("{id_prefix}-chip-{idx}")))
                    .h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(8.0))
                    .bg(p.surface_subtle)
                    .when(previewable, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(p.surface_hover))
                            .on_click(cx.listener(move |this, _, window, cx| match kind {
                                AttachmentKind::Image => {
                                    this.open_image_lightbox(
                                        open_path.clone(),
                                        open_gallery.clone(),
                                    );
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }
                                AttachmentKind::Video => {
                                    this.chat_video_toggle_play(
                                        open_path.clone(),
                                        open_name.clone(),
                                        true,
                                    );
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }
                                AttachmentKind::Audio => {
                                    this.chat_audio_toggle_play(
                                        open_path.clone(),
                                        open_name.clone(),
                                    );
                                    cx.notify();
                                }
                                AttachmentKind::Folder | AttachmentKind::File => {}
                            }))
                    })
                    .child(
                        div()
                            .size(px(28.0))
                            .rounded(px(6.0))
                            .overflow_hidden()
                            .bg(p.well)
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(thumb_el),
                    )
                    .child(
                        div()
                            .v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .max_w(px(140.0))
                                    .text_size(px(12.0))
                                    .text_color(p.text)
                                    .truncate()
                                    .child(name),
                            )
                            .when(!meta_label.is_empty(), |el| {
                                el.child(
                                    div()
                                        .max_w(px(140.0))
                                        .text_size(px(10.5))
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child(meta_label),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id_prefix}-rm-{idx}")))
                            .size(px(20.0))
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.surface_active))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                cx.stop_propagation();
                                this.remove_staged_attachment(target, idx);
                                cx.notify();
                            }))
                            .child(icon_svg("icons/x.svg", 11.5, p.text_muted)),
                    )
            }))
            .into_any_element(),
    )
}

/// Label for the send control of a queued message. Sending stops a live run, so it says so.
pub fn queued_send_label(run_is_live: bool, armed: bool) -> &'static str {
    match (run_is_live, armed) {
        (false, _) => "Send now",
        (true, false) => "Stop and send",
        (true, true) => "Confirm stop",
    }
}

/// Renders queued follow-up messages for `conv_id` above the reply composer
/// with Cancel and a send control. While a run is live, sending a queued message stops that
/// run first, so the control says "Stop and send" instead of "Send now".
pub fn render_queued_messages_strip(
    app: &StudioApp,
    conv_id: &ConversationId,
    id_prefix: &'static str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<AnyElement> {
    let queued = app.queued_messages.get(conv_id)?;
    if queued.is_empty() {
        return None;
    }

    let run_is_live = app.active_run_for_conv(conv_id).is_some();

    Some(
        div()
            .w_full()
            .bg(p.well)
            .rounded(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_medium()
                    .text_color(p.text_muted)
                    .child(format!("Queued ({})", queued.len())),
            )
            .children(queued.iter().enumerate().map(|(idx, msg)| {
                let cid_send = conv_id.clone();
                let cid_cancel = conv_id.clone();
                let normalized = msg.body.split_whitespace().collect::<Vec<_>>().join(" ");
                let display_text = if normalized.is_empty() {
                    "Attachment message".to_owned()
                } else {
                    normalized
                };
                let att_count = msg.attachments.len();
                let armed = app
                    .queued_stop_armed
                    .as_ref()
                    .is_some_and(|(c, i)| c == conv_id && *i == idx);
                let send_label = queued_send_label(run_is_live, armed);

                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_1()
                            .min_w_0()
                            .child(icon_svg("icons/chevron-right.svg", 11.5, p.text_muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.0))
                                    .text_color(p.text_secondary)
                                    .truncate()
                                    .child(display_text),
                            )
                            .when(att_count > 0, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(format!("{att_count} att")),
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
                                    .id(SharedString::from(format!("{id_prefix}-send-{idx}")))
                                    .px(px(6.0))
                                    .py(px(2.5))
                                    .rounded(px(6.0))
                                    .cursor_pointer()
                                    .text_size(px(11.0))
                                    .font_medium()
                                    .text_color(p.text_secondary)
                                    .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        cx.stop_propagation();
                                        this.send_queued_message_now(&cid_send, idx, cx);
                                        cx.notify();
                                    }))
                                    .child(send_label),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("{id_prefix}-cancel-{idx}")))
                                    .size(px(20.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.surface_hover))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        cx.stop_propagation();
                                        this.cancel_queued_message(&cid_cancel, idx);
                                        cx.notify();
                                    }))
                                    .child(icon_svg("icons/x.svg", 11.5, p.text_muted)),
                            ),
                    )
            }))
            .into_any_element(),
    )
}

/// Renders the shared `@mention` (specialists + media) and `/skill`
/// autocomplete popover anchored cleanly above the active composer.
pub fn render_autocomplete_menu(
    app: &StudioApp,
    id_prefix: &'static str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<AnyElement> {
    if !(app.mention_menu_open || app.slash_menu_open) {
        return None;
    }

    let items = app.autocomplete_items();
    if items.is_empty() {
        return None;
    }

    let selected_idx = app.autocomplete_selected_idx % items.len();

    let menu = div()
        .id(SharedString::from(format!("{id_prefix}-menu")))
        .debug_selector(|| "composer-completions".into())
        .w(px(320.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .bg(p.surface_elevated)
        .border_1()
        .border_color(p.hairline)
        .rounded(px(10.0))
        .p(px(4.0))
        .shadow_sm()
        .child(
            div()
                .id(SharedString::from(format!("{id_prefix}-scroll")))
                .max_h(px(if app.studio_narrow { 156. } else { 240. }))
                .overflow_y_scrollbar()
                .v_flex()
                .gap(px(2.0))
                .children(items.into_iter().enumerate().map(|(idx, item)| {
                    let is_selected = idx == selected_idx;
                    let icon_path = if item.is_media {
                        "icons/film.svg"
                    } else {
                        "icons/sparkles.svg"
                    };

                    div()
                        .id(SharedString::from(format!("{id_prefix}-item-{idx}")))
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .cursor_pointer()
                        .bg(if is_selected {
                            p.surface_active
                        } else {
                            transparent_black()
                        })
                        .when(!is_selected, |el| el.hover(move |s| s.bg(p.surface_hover)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.accept_autocomplete_item(idx, window, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .flex_1()
                                .child(icon_svg(icon_path, 13.0, p.text_muted))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_medium()
                                        .text_color(p.text)
                                        .truncate()
                                        .child(menu_label(
                                            item.label,
                                            app.slash_menu_open && item.subtitle != "Workflow",
                                        )),
                                ),
                        )
                        .when(!item.subtitle.is_empty(), |el| {
                            el.child(
                                div()
                                    .max_w(px(130.0))
                                    .flex_shrink_0()
                                    .text_size(px(11.0))
                                    .text_color(p.text_muted)
                                    .truncate()
                                    .child(item.subtitle),
                            )
                        })
                })),
        )
        .into_any_element();
    Some(
        anchored()
            .anchor(Anchor::BottomLeft)
            .offset(point(px(8.), px(-6.)))
            .snap_to_window_with_margin(px(8.))
            .child(menu)
            .into_any_element(),
    )
}

fn menu_label(label: String, slash: bool) -> String {
    if !slash || !label.contains(['-', '_']) {
        return label;
    }
    label
        .split(['-', '_'])
        .filter_map(|word| {
            let mut chars = word.chars();
            let first = chars.next()?;
            Some(format!("{}{}", first.to_uppercase(), chars.as_str()))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[core::prelude::v1::test]
fn view_regression_slash_labels() {
    assert_eq!(
        menu_label("video-story-edit".into(), true),
        "Video Story Edit"
    );
    assert_eq!(menu_label("my-file.mp4".into(), false), "my-file.mp4");
}
