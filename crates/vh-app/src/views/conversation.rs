//! Active Conversation view with Home v1.0 craft parity + Glass Studio Workbench split:
//! - Selectable rich Markdown responses (`TextView::markdown` + GFM tables)
//! - Inline clickable contact-sheet / frame preview thumbnails
//! - In-chat `Ctrl+F` search bar, quiet icon-only copy/retry/fork actions
//! - Bottom-tucked borderless `Steps` / `Files` / token disclosures
//! - Concentric reply composer with `deferred()` `@`/`/` autocomplete popovers,
//!   mid-thread file attach, and engine switcher
//! - Optional right-side Split Studio Workbench (`split_studio_open`).

use crate::assets::icon_svg;
use crate::state::{
    ActiveChatRun, AttachmentTarget, Delivery, FilmTab, InspectorTab, NavSection, StudioApp,
    normalize_local_path_for_match,
};
use crate::theme::{MONO_FONT, Palette, format_ms};
use crate::views::chat_composer::{
    clipboard_paste_handler, render_autocomplete_menu, render_queued_messages_strip,
    render_staged_attachment_chips,
};
use crate::views::chat_media::render_chat_media_gallery;
use crate::views::primitives::{
    ChatMediaKind, borderless_pill, borderless_trigger, composer_send_button, composer_status_button, composer_stop_button,
    composer_textarea_height, escape_currency_dollars_for_markdown, extract_checklist_progress,
    format_tool_step_summary, is_step_retried_failure, normalize_us_english,
    open_external_https_url, primary_button, render_markdown_block_with_links,
    resolve_local_media_target, specialist_avatar, studio_inline_code_style,
};
use crate::views::{packaging, review};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, Textarea, TextareaState};
use gpui_kit::component::message_scroller::MessageScroller;
use crate::views::docked_chat::render_recording_offer;
use std::rc::Rc;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{Placement, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vh_core::{
    AgentId, MessageRole, ProjectSlug, StudioArtifactCard, StudioArtifactKind,
    ToolStepRecord,
};
use vh_ledger::{MessageRecord, MessageStatus};

fn make_chat_link_handler(
    cx: &Context<StudioApp>,
) -> impl Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + Send + Sync + 'static {
    let weak = cx.entity().downgrade();
    move |url, _ev, window, app| {
        let handled = weak
            .update(app, |this, cx| {
                let ok = this.handle_chat_media_link(url.as_ref());
                if ok {
                    if this.lightbox_image.is_some()
                        || this.lightbox_pending_path.is_some()
                        || this
                            .chat_video_player
                            .as_ref()
                            .is_some_and(|p| p.expanded_lightbox)
                    {
                        window.focus(&this.focus_handle, cx);
                    }
                    cx.notify();
                }
                ok
            })
            .unwrap_or(false);
        if !handled && let Err(err) = open_external_https_url(url.as_ref()) {
            let _ = weak.update(app, |this, cx| {
                this.show_notice(err);
                cx.notify();
            });
        }
    }
}

fn artifact_preview_action_label(preview_path: Option<&str>) -> &'static str {
    let Some(raw) = preview_path else {
        return "Open in Studio";
    };
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("file://localhost") {
        s = rest;
    } else if let Some(rest) = s.strip_prefix("file://") {
        s = rest;
    }
    if s.contains("://") {
        return "Open in Studio";
    }
    if let Some(idx) = s.find(['#', '?']) {
        s = s[..idx].trim();
    }
    let ext = Path::new(s)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg" | "webp" | "gif") => "View",
        Some("mp4" | "mov" | "mkv" | "webm" | "wav" | "mp3" | "flac" | "ogg" | "m4a") => "Play",
        _ => "Open in Studio",
    }
}

const fn artifact_card_studio_target(kind: StudioArtifactKind) -> (FilmTab, InspectorTab) {
    match kind {
        StudioArtifactKind::RenderedClip | StudioArtifactKind::Plan => {
            (FilmTab::Review, InspectorTab::Chat)
        }
        StudioArtifactKind::Scorecard | StudioArtifactKind::ContactSheet => {
            (FilmTab::Review, InspectorTab::Quality)
        }
        StudioArtifactKind::ApprovalGate => (FilmTab::Review, InspectorTab::Gates),
        StudioArtifactKind::DeliveryBundle => (FilmTab::Review, InspectorTab::Files),
    }
}

pub(crate) fn render_artifact_card(
    id_prefix: &str,
    card: &StudioArtifactCard,
    idx: usize,
    compact: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let icon = match card.kind {
        StudioArtifactKind::RenderedClip => "icons/film.svg",
        StudioArtifactKind::ContactSheet => "icons/eye.svg",
        StudioArtifactKind::Plan => "icons/file-text.svg",
        StudioArtifactKind::Scorecard | StudioArtifactKind::ApprovalGate => "icons/shield.svg",
        StudioArtifactKind::DeliveryBundle => "icons/download.svg",
    };
    let (target_tab, target_inspector) = artifact_card_studio_target(card.kind);
    let action_label = artifact_preview_action_label(card.preview_path.as_deref());
    let path_opt = card.preview_path.clone();

    div()
        .id(SharedString::from(format!("{id_prefix}-{idx}-{}", card.title)))
        .h_flex()
        .items_center()
        .justify_between()
        .gap(px(if compact { 8.0 } else { 10.0 }))
        .px(px(if compact { 9.0 } else { 12.0 }))
        .py(px(if compact { 7.0 } else { 9.0 }))
        .rounded(px(if compact { 10.0 } else { 12.0 }))
        .bg(p.surface)
        .border_1()
        .border_color(p.hairline)
        .cursor_pointer()
        .hover(move |s| s.bg(p.surface_elevated).border_color(p.hairline_strong))
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some(ref pth) = path_opt {
                let project_root = this.active_project_dir();
                if let Some(media) = resolve_local_media_target(pth, project_root.as_deref()) {
                    match media.kind {
                        ChatMediaKind::Image => {
                            let path = media.path;
                            this.open_image_lightbox(path.clone(), vec![path]);
                            window.focus(&this.focus_handle, cx);
                        }
                        ChatMediaKind::Video => {
                            let launch_cinema = !this.has_mounted_inline_video_card(&media.path);
                            this.chat_video_toggle_play(
                                media.path,
                                media.display_name,
                                launch_cinema,
                            );
                            if launch_cinema {
                                window.focus(&this.focus_handle, cx);
                            }
                        }
                        ChatMediaKind::Audio => {
                            this.chat_audio_toggle_play(media.path, media.display_name);
                        }
                    }
                    cx.notify();
                    return;
                }
            }
            switch_studio_tab(this, target_tab);
            this.show_inspector(target_inspector);
            if this.active_section == NavSection::Conversation {
                this.split_studio_open = true;
            }
            cx.notify();
        }))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(if compact { 7.0 } else { 9.0 }))
                .min_w_0()
                .flex_1()
                .child(icon_svg(
                    icon,
                    if compact { 13.0 } else { 14.5 },
                    p.text_secondary,
                ))
                .child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(if compact { 12.0 } else { 13.0 }))
                                .font_medium()
                                .text_color(p.text)
                                .truncate()
                                .child(card.title.clone()),
                        )
                        .when(!card.subtitle.trim().is_empty(), |col| {
                            col.child(
                                div()
                                    .text_size(px(if compact { 10.5 } else { 11.5 }))
                                    .text_color(p.text_muted)
                                    .truncate()
                                    .child(card.subtitle.clone()),
                            )
                        }),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(if compact { 10.5 } else { 11.5 }))
                .text_color(p.text_muted)
                .child(action_label),
        )
}

fn render_user_file_pills(app: &StudioApp, paths: &[String], p: Palette) -> Div {
    let chip_bg: Hsla = if app.is_dark {
        rgba(0xff_ffff0c).into()
    } else {
        p.surface_subtle
    };
    div()
        .h_flex()
        .flex_wrap()
        .justify_end()
        .gap(px(5.0))
        .children(paths.iter().map(|raw| {
            let path = Path::new(raw.as_str());
            let is_dir = app
                .attachment_meta_cache
                .get(path)
                .is_some_and(|meta| meta.is_dir);
            let label = path.file_name().map_or_else(
                || raw.clone(),
                |name| name.to_string_lossy().into_owned(),
            );
            div()
                .h_flex()
                .items_center()
                .gap(px(5.0))
                .px(px(8.0))
                .py(px(3.5))
                .rounded(px(8.0))
                .bg(chip_bg)
                .child(icon_svg(
                    if is_dir {
                        "icons/folder.svg"
                    } else {
                        "icons/file-text.svg"
                    },
                    11.5,
                    p.text_muted,
                ))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .child(label),
                )
        }))
}

fn dedup_user_attachments(msg: &MessageRecord) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    for path in msg.attachments.iter().chain(msg.changed_files.iter()) {
        let trimmed = path.trim();
        if !trimmed.is_empty() && seen.insert(trimmed) {
            out.push(path.clone());
        }
    }
    out
}

pub(crate) fn format_step_duration(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.1}s", (ms as f64) / 1000.0)
    } else {
        format!("{ms}ms")
    }
}

/// Formats token counts compactly (`43.6k tok` for >= 1,000 tokens, `950 tok` for < 1,000).
pub(crate) fn format_token_count(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M tok", (tokens as f64) / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k tok", (tokens as f64) / 1_000.0)
    } else {
        format!("{tokens} tok")
    }
}

pub(crate) fn format_step_display_summary(
    step_name: &str,
    raw_summary: &str,
    vault_root: &Path,
) -> String {
    let clean = format_tool_step_summary(raw_summary, vault_root);
    if clean.is_empty() || clean.eq_ignore_ascii_case(step_name) {
        return String::new();
    }
    if let Some(rest) = clean.strip_prefix(step_name)
        && rest.starts_with(char::is_whitespace)
    {
        return rest.trim_start().to_owned();
    }
    clean
}

pub(crate) fn render_step_row(
    steps: &[ToolStepRecord],
    idx: usize,
    vault_root: &Path,
    run_failed: bool,
    compact: bool,
    p: Palette,
) -> Div {
    let Some(st) = steps.get(idx) else {
        return div();
    };
    let retried = is_step_retried_failure(steps, idx, run_failed);
    let dot_col = if st.ok {
        p.dot_green
    } else if retried {
        p.dot_amber
    } else {
        p.dot_rose
    };
    let meta_col = if st.ok {
        p.text_muted
    } else if retried {
        p.warning_text
    } else {
        p.dot_rose
    };
    let status_meta = if st.ok {
        st.duration_ms.map(format_step_duration)
    } else if retried {
        Some("retried".to_owned())
    } else {
        Some("failed".to_owned())
    };
    let summary = format_step_display_summary(&st.name, &st.summary, vault_root);
    let dot_size = if compact { 5.5 } else { 6.0 };
    let name_size = if compact { 11.0 } else { 12.0 };
    let sum_size = if compact { 10.5 } else { 11.5 };
    let meta_size = if compact { 10.0 } else { 11.0 };

    div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap(px(if compact { 6.0 } else { 10.0 }))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(if compact { 5.0 } else { 7.0 }))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .size(px(dot_size))
                        .rounded_full()
                        .bg(dot_col)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .text_size(px(name_size))
                        .font_medium()
                        .text_color(p.text_secondary)
                        .flex_shrink_0()
                        .child(st.name.clone()),
                )
                .when(!summary.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(sum_size))
                            .text_color(p.text_muted)
                            .truncate()
                            .child(summary),
                    )
                }),
        )
        .when_some(status_meta, |el, meta| {
            el.child(
                div()
                    .flex_shrink_0()
                    .font_family(MONO_FONT)
                    .text_size(px(meta_size))
                    .text_color(meta_col)
                    .child(meta),
            )
        })
}

pub(crate) fn render_live_activity_drawer(
    app: &StudioApp,
    run: &ActiveChatRun,
    id_prefix: &'static str,
    compact: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let vault_root = app.vault.root();
    let step_count = run.tool_steps.len();
    let step_noun = if step_count == 1 { "step" } else { "steps" };
    let elapsed_s = run.started_at.elapsed().as_secs();
    let header_title = if step_count > 0 {
        format!("Working \u{00b7} {step_count} {step_noun}")
    } else {
        "Working".to_owned()
    };
    let checklist = extract_checklist_progress(&run.tool_steps, vault_root);
    let latest_label = run
        .active_tool_label
        .as_deref()
        .map(|raw| format_tool_step_summary(raw, vault_root))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            run.tool_steps.last().map(|st| {
                let sum = format_step_display_summary(&st.name, &st.summary, vault_root);
                if sum.is_empty() {
                    st.name.clone()
                } else {
                    format!("{} {sum}", st.name)
                }
            })
        });

    let msg_key = run.message_id.as_str().to_owned();
    let steps_open = app.expanded_steps.contains(&msg_key);
    let k_header = msg_key.clone();
    let k_earlier = msg_key;
    let hidden_count = step_count.saturating_sub(2);
    let visible_start = step_count.saturating_sub(2);
    let can_toggle = hidden_count > 0 || steps_open;

    let pad_x = if compact { 9.0 } else { 12.0 };
    let pad_y = if compact { 7.0 } else { 9.0 };
    let radius = if compact { 10.0 } else { 12.0 };
    let scroll_max_h = if compact { 200.0 } else { 220.0 };

    let (checklist_inline, checklist_stacked) = if compact {
        (None, checklist)
    } else {
        (checklist, None)
    };

    let details = crate::state::run_status_line(run, std::time::Instant::now());
    let header = div()
        .id(SharedString::from(format!(
            "{id_prefix}-drawer-{}",
            run.run_id
        )))
        .tooltip(move |w, cx| {
            gpui_kit::component::tooltip::Tooltip::new(details.clone()).build(w, cx)
        })
        .w_full()
        .px(px(pad_x))
        .py(px(pad_y))
        .v_flex()
        .gap(px(4.0))
        .when(can_toggle, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(move |this, _, _w, cx| {
                    if !this.expanded_steps.remove(&k_header) {
                        this.expanded_steps.insert(k_header.clone());
                    }
                    cx.notify();
                }))
        })
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .size(px(if compact { 5.5 } else { 6.0 }))
                                .rounded_full()
                                .bg(p.dot_blue)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .text_size(px(if compact { 11.0 } else { 12.0 }))
                                .font_medium()
                                .text_color(p.text)
                                .flex_shrink_0()
                                .child(header_title),
                        )
                        .when_some(checklist_inline, |row, progress| {
                            row.child(
                                div()
                                    .px(px(6.5))
                                    .py(px(1.5))
                                    .rounded(px(6.0))
                                    .bg(p.surface_subtle)
                                    .max_w(px(280.0))
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(p.text_secondary)
                                    .child(progress),
                            )
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(5.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(if compact { 10.0 } else { 11.0 }))
                                .text_color(p.text_muted)
                                .child(format!("{elapsed_s}s")),
                        )
                        .when(can_toggle, |el| {
                            el.child(icon_svg(
                                if steps_open {
                                    "icons/chevron-down.svg"
                                } else {
                                    "icons/chevron-right.svg"
                                },
                                if compact { 10.0 } else { 11.0 },
                                p.text_muted,
                            ))
                        }),
                ),
        )
        .when_some(checklist_stacked, |col, progress| {
            col.child(
                div().h_flex().min_w_0().child(
                    div()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(6.0))
                        .bg(p.surface_subtle)
                        .max_w_full()
                        .truncate()
                        .text_size(px(10.0))
                        .text_color(p.text_secondary)
                        .child(progress),
                ),
            )
        })
        .when_some(latest_label, |col, latest| {
            col.child(
                div()
                    .w_full()
                    .truncate()
                    .text_size(px(if compact { 10.5 } else { 11.5 }))
                    .text_color(p.text_muted)
                    .child(format!("latest: {latest}")),
            )
        });

    div()
        .w_full()
        .rounded(px(radius))
        .bg(p.surface)
        .border_1()
        .border_color(p.hairline)
        .overflow_hidden()
        .v_flex()
        .child(header)
        .when(step_count > 0, |drawer| {
            drawer.child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(p.hairline)
                    .px(px(pad_x))
                    .py(px(if compact { 6.0 } else { 8.0 }))
                    .child(if steps_open {
                        div()
                            .id(SharedString::from(format!(
                                "{id_prefix}-steps-scroll-{}",
                                run.run_id
                            )))
                            .w_full()
                            .max_h(px(scroll_max_h))
                            .overflow_y_scrollbar()
                            .v_flex()
                            .gap(px(if compact { 4.0 } else { 5.5 }))
                            .children((0..step_count).map(|idx| {
                                render_step_row(&run.tool_steps, idx, vault_root, false, compact, p)
                            }))
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .v_flex()
                            .gap(px(if compact { 4.0 } else { 5.5 }))
                            .when(hidden_count > 0, |col| {
                                col.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "{id_prefix}-earlier-{}",
                                            run.run_id
                                        )))
                                        .px(px(4.0))
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .text_size(px(if compact { 10.5 } else { 11.0 }))
                                        .text_color(p.text_muted)
                                        .hover(move |s| {
                                            s.bg(p.surface_hover).text_color(p.text_secondary)
                                        })
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.expanded_steps.insert(k_earlier.clone());
                                            cx.notify();
                                        }))
                                        .child(format!("+ {hidden_count} earlier")),
                                )
                            })
                            .children((visible_start..step_count).map(|idx| {
                                render_step_row(&run.tool_steps, idx, vault_root, false, compact, p)
                            }))
                            .into_any_element()
                    }),
            )
        })
}

struct LiveThumbItem {
    path: PathBuf,
    label: String,
    kind: ChatMediaKind,
    image: Option<Arc<RenderImage>>,
}

struct LiveTurnMediaCollection {
    items: Vec<LiveThumbItem>,
    image_gallery: Vec<PathBuf>,
}

fn collect_live_turn_media(
    app: &StudioApp,
    run: &ActiveChatRun,
    fallback_slug: Option<&ProjectSlug>,
    max_items: usize,
) -> LiveTurnMediaCollection {
    let conv_slug = app
        .effective_conv_project_slug(&run.conv_id)
        .or_else(|| fallback_slug.cloned());

    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut images: Vec<LiveThumbItem> = Vec::new();
    let mut playable: Vec<LiveThumbItem> = Vec::new();

    // Pure in-memory lookup (zero per-frame filesystem syscalls in GPUI `render()`):
    // `canonical_path` is computed once on ingest and `run.live_media_refs` is populated
    // off `render()` in `tick_background` only when `changed_files` or `artifact_cards` grows.
    if let Some(ref slug) = conv_slug
        && let Some(stills) = app.live_run_media.get(slug)
    {
        for still in stills {
            if seen.insert(still.canonical_path.clone()) {
                images.push(LiveThumbItem {
                    path: still.path.clone(),
                    label: still.label.clone(),
                    kind: ChatMediaKind::Image,
                    image: Some(Arc::clone(&still.image)),
                });
            }
        }
    }

    for media in &run.live_media_refs {
        if !seen.insert(media.path.clone()) {
            continue;
        }
        let thumb = app.chat_media_thumbs.get(&media.path).cloned();
        let item = LiveThumbItem {
            path: media.path.clone(),
            label: media.display_name.clone(),
            kind: media.kind,
            image: thumb,
        };
        match item.kind {
            ChatMediaKind::Image => images.push(item),
            ChatMediaKind::Video | ChatMediaKind::Audio => playable.push(item),
        }
    }

    let image_gallery: Vec<PathBuf> = images.iter().map(|it| it.path.clone()).collect();
    let playable_budget = playable.len().min(max_items);
    let image_budget = max_items.saturating_sub(playable_budget);

    let img_skip = images.len().saturating_sub(image_budget);
    let play_skip = playable.len().saturating_sub(playable_budget);

    let mut items = Vec::with_capacity(image_budget.min(images.len()) + playable_budget);
    items.extend(images.into_iter().skip(img_skip));
    items.extend(playable.into_iter().skip(play_skip));

    LiveTurnMediaCollection {
        items,
        image_gallery,
    }
}

pub(crate) fn render_live_media_strip(
    app: &StudioApp,
    run: &ActiveChatRun,
    id_prefix: &'static str,
    fallback_slug: Option<&ProjectSlug>,
    compact: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<Div> {
    let max_items = if compact { 6 } else { 8 };
    let collected = collect_live_turn_media(app, run, fallback_slug, max_items);
    if collected.items.is_empty() {
        return None;
    }
    let total_count = collected.items.len();
    let tile_w = if compact { 84.0 } else { 112.0 };
    let tile_h = if compact { 50.0 } else { 64.0 };
    let gallery = collected.image_gallery;

    Some(
        div()
            .w_full()
            .v_flex()
            .gap(px(5.0))
            .child(
                div()
                    .text_size(px(if compact { 10.5 } else { 11.0 }))
                    .text_color(p.text_muted)
                    .child(format!("Live previews \u{00b7} {total_count}")),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(collected.items.into_iter().enumerate().map(|(idx, item)| {
                        let open_path = item.path.clone();
                        let open_label = item.label.clone();
                        let open_gallery = gallery.clone();
                        let kind = item.kind;
                        let dur_ms = app
                            .chat_media_durations
                            .get(&item.path)
                            .copied()
                            .unwrap_or(0);

                        let thumb_body: AnyElement = match kind {
                            ChatMediaKind::Image => {
                                if let Some(frame) = item.image {
                                    app.media_image(frame)
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                } else {
                                    icon_svg("icons/eye.svg", 14.0, p.text_muted).into_any_element()
                                }
                            }
                            ChatMediaKind::Video => div()
                                .size_full()
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if let Some(frame) = item.image {
                                    app.media_image(frame)
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                } else {
                                    icon_svg("icons/film.svg", 15.0, p.text_muted)
                                        .into_any_element()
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
                                                .size(px(if compact { 20.0 } else { 24.0 }))
                                                .rounded_full()
                                                .bg(rgba(0x0909_0bcc))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icon_svg(
                                                    "icons/play.svg",
                                                    if compact { 10.0 } else { 11.5 },
                                                    rgb(0xf4_f4f5).into(),
                                                )),
                                        ),
                                )
                                .when(dur_ms > 0, |el| {
                                    let dur_badge = if dur_ms < 60_000 {
                                        format_step_duration(dur_ms)
                                    } else {
                                        format_ms(dur_ms)
                                    };
                                    el.child(
                                        div()
                                            .absolute()
                                            .right(px(3.0))
                                            .bottom(px(3.0))
                                            .px(px(4.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(rgba(0x0909_0bd9))
                                            .font_family(MONO_FONT)
                                            .text_size(px(9.0))
                                            .text_color(rgb(0xf4_f4f5))
                                            .child(dur_badge),
                                    )
                                })
                                .into_any_element(),
                            ChatMediaKind::Audio => {
                                icon_svg("icons/audio-lines.svg", 15.0, p.text_secondary)
                                    .into_any_element()
                            }
                        };

                        div()
                            .id(SharedString::from(format!(
                                "{id_prefix}-media-{}-{idx}",
                                run.run_id
                            )))
                            .w(px(tile_w))
                            .rounded(px(8.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.hairline)
                            .overflow_hidden()
                            .v_flex()
                            .cursor_pointer()
                            .hover(move |s| {
                                s.bg(p.surface_elevated).border_color(p.hairline_strong)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| match kind {
                                ChatMediaKind::Image => {
                                    this.open_image_lightbox(
                                        open_path.clone(),
                                        open_gallery.clone(),
                                    );
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }
                                ChatMediaKind::Video => {
                                    this.chat_video_toggle_play(
                                        open_path.clone(),
                                        open_label.clone(),
                                        true,
                                    );
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }
                                ChatMediaKind::Audio => {
                                    this.chat_audio_toggle_play(
                                        open_path.clone(),
                                        open_label.clone(),
                                    );
                                    cx.notify();
                                }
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
                                    .child(thumb_body),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .px(px(5.0))
                                    .py(px(3.0))
                                    .text_size(px(10.0))
                                    .text_color(p.text_muted)
                                    .truncate()
                                    .child(item.label),
                            )
                    })),
            ),
    )
}

fn fork_icon_colors(is_dark: bool, p: Palette) -> (Hsla, Hsla) {
    if is_dark {
        (rgb(0x8e_8e96).into(), rgb(0xe4_e4e7).into())
    } else {
        (p.text_secondary, p.text)
    }
}

fn render_thinking_block(entries: &[String], p: Palette) -> Div {
    div()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(12.0))
        .bg(p.well)
        .v_flex()
        .gap(px(6.0))
        .children(entries.iter().map(|entry| {
            div()
                .text_size(px(12.0))
                .text_color(p.text_muted)
                .child(entry.clone())
        }))
}

fn render_tool_steps_list(
    steps: &[ToolStepRecord],
    vault_root: &Path,
    run_failed: bool,
    scroll_id: SharedString,
    p: Palette,
) -> Div {
    div()
        .p(px(12.0))
        .rounded(px(14.0))
        .bg(p.surface)
        .border_1()
        .border_color(p.hairline)
        .child(
            div()
                .id(scroll_id)
                .max_h(px(280.0))
                .overflow_y_scrollbar()
                .v_flex()
                .gap(px(6.0))
                .children((0..steps.len()).map(|idx| {
                    render_step_row(steps, idx, vault_root, run_failed, false, p)
                })),
        )
}

fn helper_rows(
    app: &StudioApp,
    lead: &ActiveChatRun,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Vec<Div> {
    let mut helpers = app
        .active_runs
        .values()
        .filter(|r| {
            r.conv_id == lead.conv_id
                && r.run_id != lead.run_id
                && app.steering.helpers.contains(&r.run_id)
        })
        .collect::<Vec<_>>();
    helpers.sort_by_key(|r| r.run_id);
    helpers
        .into_iter()
        .map(|run| {
            let id = run.run_id;
            let open = app.steering.open.contains(&id);
            let name = app
                .role_by_id(&run.agent_id)
                .map_or_else(|| run.agent_id.as_str().to_owned(), |r| r.name.clone());
            let activity = run
                .active_tool_label
                .as_deref()
                .or_else(|| run.streamed_text.lines().next_back())
                .unwrap_or("Starting")
                .chars()
                .take(100)
                .collect::<String>();
            div()
                .v_flex()
                .gap(px(4.))
                .rounded(px(8.))
                .bg(p.well)
                .p(px(4.))
                .text_size(px(11.5))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            borderless_trigger(("helper", id), open, p)
                                .flex_1()
                                .min_w_0()
                                .child(specialist_avatar(app, &run.agent_id, 18., p))
                                .child(div().font_medium().text_color(p.text).child(name))
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_color(p.text_secondary)
                                        .child(activity),
                                )
                                .child(format!("{}s", run.started_at.elapsed().as_secs()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.steering.open.remove(&id) {
                                        this.steering.open.insert(id);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            borderless_trigger(("stop-helper", id), false, p)
                                .child("Stop")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.stop_helper(id);
                                    cx.notify();
                                })),
                        ),
                )
                .when(open, |row| {
                    row.child(render_live_activity_drawer(
                        app,
                        run,
                        "helper-live",
                        true,
                        p,
                        cx,
                    ))
                    .child(div().text_color(p.text).child(run.streamed_text.clone()))
                })
        })
        .collect()
}

fn render_live_streaming_turn(
    app: &StudioApp,
    run: &ActiveChatRun,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let agent_name = app.role_by_id(&run.agent_id).map_or_else(
        || "Nova".to_owned(),
        |r| format!("{} \u{00b7} {}", r.name, normalize_us_english(&r.role)),
    );
    let conv_slug = app.effective_conv_project_slug(&run.conv_id);
    let msg_key = run.message_id.as_str().to_owned();
    let thinking_open = app.expanded_thinking.contains(&msg_key);
    let k_thinking = msg_key;
    let live_media_strip =
        render_live_media_strip(app, run, "conv-live", None, false, p, cx);

    div()
        .w_full()
        .v_flex()
        .gap(px(8.0))
        // Specialist header + quiet Open Stage link when tied to a Studio project
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .flex_1()
                        .child(specialist_avatar(app, &run.agent_id, 22.0, p))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_medium()
                                .text_color(p.text_secondary)
                                .truncate()
                                .child(agent_name),
                        ),
                )
                .when(conv_slug.is_some(), |row| {
                    row.child(
                        borderless_trigger(
                            SharedString::from(format!("conv-live-open-stage-{}", run.run_id)),
                            false,
                            p,
                        )
                        .px(px(8.0))
                        .py(px(3.5))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.enter_studio_workbench(Some(FilmTab::Review));
                            cx.notify();
                        }))
                        .child(icon_svg("icons/columns-2.svg", 12.0, p.text_secondary))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child("Open Stage"),
                        ),
                    )
                }),
        )
        .children(helper_rows(app, run, p, cx))
        // Collapsible Live Activity Drawer (latest 2 steps by default, bounded scroll when open)
        .child(div().pl(px(30.0)).child(render_live_activity_drawer(
            app,
            run,
            "conv-live",
            false,
            p,
            cx,
        )))
        // Optional collapsible thinking disclosure
        .when(!run.thinking.is_empty(), |el| {
            let label = if run.thinking.len() > 1 {
                format!("Thinking ({})", run.thinking.len())
            } else {
                "Thinking".to_owned()
            };
            el.child(
                div().pl(px(30.0)).h_flex().child(
                    borderless_trigger(
                        SharedString::from(format!("live-thinking-{}", run.run_id)),
                        thinking_open,
                        p,
                    )
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        this.toggle_thinking_disclosure(k_thinking.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_muted)
                            .child(label),
                    )
                    .child(icon_svg(
                        if thinking_open {
                            "icons/chevron-down.svg"
                        } else {
                            "icons/chevron-right.svg"
                        },
                        11.0,
                        p.text_muted,
                    )),
                ),
            )
            .when(thinking_open, |e| {
                e.child(div().ml(px(30.0)).child(render_thinking_block(&run.thinking, p)))
            })
        })
        // Compact live inline thumbnail strip (frames + newly rendered clips)
        .when_some(live_media_strip, |el, strip| {
            el.child(div().pl(px(30.0)).child(strip))
        })
        // Streamed Markdown narrative
        .when(!run.streamed_text.trim().is_empty(), |el| {
            el.child(div().pl(px(30.0)).child(render_markdown_block_with_links(
                SharedString::from(format!("conv-live-stream-md-{}", run.run_id)),
                &run.streamed_text,
                p,
                make_chat_link_handler(cx),
            )))
        })
}

// The scheduler drops its barrier after synthesis. Saved replies remain available
// in the virtualized chat history, including reports inside Markdown fences.
fn report_dissent(body: &str) -> Vec<String> {
    if !body.contains("\"dissent\"") {
        return Vec::new();
    }
    body.match_indices('{')
        .find_map(|(start, _)| {
            let report = serde_json::Deserializer::from_str(&body[start..])
                .into_iter::<serde_json::Value>()
                .next()?
                .ok()?;
            let points = report.get("dissent")?.as_array()?;
            Some(
                points
                    .iter()
                    .filter_map(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )
        })
        .unwrap_or_default()
}

fn helper_callout(warning: bool, text: String, p: Palette) -> Div {
    let (selector, color) = if warning {
        ("helper-warning", p.dot_rose)
    } else {
        ("helper-dissent", p.dot_amber)
    };
    div()
        .debug_selector(move || selector.into())
        .w_full()
        .rounded(px(6.))
        .border_l_2()
        .border_color(color)
        .bg(color.opacity(0.12))
        .px(px(8.))
        .py(px(5.))
        .text_size(px(12.))
        .text_color(p.text)
        .when(warning, |el| el.line_clamp(3))
        .child(text)
}

fn render_message_row(
    app: &StudioApp,
    msg: &MessageRecord,
    idx: usize,
    search_q: &str,
    compact: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let is_search_hit = !search_q.is_empty()
        && msg.body.to_ascii_lowercase().contains(search_q);

    let key = format!("helper-error-{}", msg.id.as_str());
    if app.steering.failures.contains(&msg.id) && !app.expanded_steps.contains(&key) {
        let name = msg
            .agent_id
            .as_ref()
            .and_then(|id| app.role_by_id(id))
            .map_or_else(|| msg.agent_id.as_ref().map_or("A helper", AgentId::as_str), |r| r.name.as_str());
        let reason = msg.body.rsplit("**Error:** ").next().unwrap_or_default().trim();
        let reason = if msg.status == MessageStatus::Interrupted {
            "The worker disconnected."
        } else if reason.is_empty() {
            "No error details were returned."
        } else {
            reason
        };
        return div()
            .v_flex()
            .items_start()
            .text_size(px(12.))
            .child(helper_callout(true, format!("{name} could not finish. {reason}"), p))
            .child(
                borderless_trigger(SharedString::from(key.clone()), false, p)
                    .child("Details")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.expanded_steps.insert(key.clone());
                        cx.notify();
                    })),
            );
    }

    match msg.role {
        MessageRole::User => {
            let is_editing = app.editing_message_id.as_ref() == Some(&msg.id);
            if is_editing {
                return div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(620.0))
                            .rounded(px(16.0))
                            .bg(p.well)
                            .border_1()
                            .border_color(p.hairline_strong)
                            .p(px(10.0))
                            .v_flex()
                            .gap(px(8.0))
                            .child(
                                Textarea::new(&app.edit_message_input)
                                    .appearance(false)
                                    .h(px(88.0)),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(6.0))
                                    .child(
                                        borderless_trigger(
                                            SharedString::from(format!("msg-edit-cancel-{idx}")),
                                            false,
                                            p,
                                        )
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.cancel_edit_message();
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(p.text_secondary)
                                                .child("Cancel"),
                                        ),
                                    )
                                    .child(
                                        primary_button(
                                            SharedString::from(format!("msg-edit-save-{idx}")),
                                            p,
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit_edit_and_rerun(window, cx);
                                        }))
                                        .child("Save & Re-run"),
                                    ),
                            ),
                    );
            }

            let copy_body = msg.body.clone();
            let edit_msg_id = msg.id.clone();
            let edit_body = msg.body.clone();
            let fork_msg_id = msg.id.clone();
            let copy_key = SharedString::from(format!("conv-copy-u-{idx}"));
            let is_copied = app
                .copied_feedback_key
                .as_ref()
                .is_some_and(|(k, _)| k.as_ref() == copy_key.as_str());
            let project_root = app.active_project_dir();
            let all_attachments = dedup_user_attachments(msg);
            let user_media = app.cached_message_media_refs(msg, project_root.as_deref());
            let non_media_files: Vec<String> = if all_attachments.is_empty() {
                Vec::new()
            } else {
                let media_paths: HashSet<&Path> =
                    user_media.iter().map(|m| m.path.as_path()).collect();
                all_attachments
                    .iter()
                    .filter(|raw| {
                        normalize_local_path_for_match(raw, project_root.as_deref()).map_or_else(
                            || !media_paths.contains(Path::new(raw.as_str())),
                            |candidate| !media_paths.contains(candidate.as_path()),
                        )
                    })
                    .cloned()
                    .collect()
            };
            div()
                .w_full()
                .flex()
                .justify_end()
                .child(
                    div()
                        .max_w(relative(0.85))
                        .when(compact && !user_media.is_empty(), |e| e.w_full().max_w_full())
                        .v_flex()
                        .items_end()
                        .gap(px(5.0))
                        .when(msg.agent_id.is_some(), |row| {
                            let label = if msg.status == MessageStatus::Interrupted {
                                "The engine did not confirm this message."
                            } else {
                                "steered"
                            };
                            row.child(div().text_size(px(11.)).text_color(p.text_secondary).child(label))
                        })
                        .child(
                            div()
                                .max_w_full()
                                .px(px(15.0))
                                .py(px(10.0))
                                .rounded(px(18.0))
                                .bg(p.surface_elevated)
                                .border_1()
                                .border_color(if is_search_hit {
                                    p.dot_blue
                                } else {
                                    p.hairline
                                })
                                .text_size(px(13.5))
                                .line_height(px(23.0))
                                .text_color(p.text)
                                .child(
                                    TextView::markdown(
                                        SharedString::from(format!(
                                            "user-msg-{}",
                                            msg.id.as_str()
                                        )),
                                        escape_currency_dollars_for_markdown(&msg.body),
                                    )
                                    .selectable(true)
                                    .inline_code_style(studio_inline_code_style(p)),
                                ),
                        )
                        .when(!user_media.is_empty(), |el| {
                            el.child(render_chat_media_gallery(
                                app,
                                user_media,
                                idx + 10_000,
                                compact,
                                p,
                                cx,
                            ))
                        })
                        .when(!non_media_files.is_empty(), |el| {
                            el.child(render_user_file_pills(app, &non_media_files, p))
                        })
                        .child(
                            div()
                                .h_flex()
                                .gap(px(2.0))
                                .child(
                                    Button::new(SharedString::from(format!("msg-copy-u-{idx}")))
                                        .ghost()
                                        .xsmall()
                                        .compact()
                                        .rounded_full()
                                        .size(px(24.0))
                                        .icon(icon_svg(
                                            if is_copied {
                                                "icons/check.svg"
                                            } else {
                                                "icons/copy.svg"
                                            },
                                            12.5,
                                            if is_copied { p.dot_green } else { p.text_muted },
                                        ))
                                        .tooltip(if is_copied { "Copied" } else { "Copy" })
                                        .tooltip_placement(Placement::Top)
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.copy_text_with_feedback(
                                                copy_key.clone(),
                                                copy_body.clone(),
                                                cx,
                                            );
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("msg-edit-u-{idx}")))
                                        .ghost()
                                        .xsmall()
                                        .compact()
                                        .rounded_full()
                                        .size(px(24.0))
                                        .icon(icon_svg("icons/pencil.svg", 12.0, p.text_muted))
                                        .tooltip("Edit")
                                        .tooltip_placement(Placement::Top)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.begin_edit_message(
                                                edit_msg_id.clone(),
                                                edit_body.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child({
                                    let (fork_rest, fork_hover) = fork_icon_colors(app.is_dark, p);
                                    let grp = SharedString::from(format!("msg-fork-u-grp-{idx}"));
                                    div().group(grp.clone()).child(
                                        Button::new(SharedString::from(format!("msg-fork-u-{idx}")))
                                            .ghost()
                                            .xsmall()
                                            .compact()
                                            .rounded_full()
                                            .size(px(24.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_color(fork_rest)
                                                    .group_hover(grp, move |s| {
                                                        s.text_color(fork_hover)
                                                    })
                                                    .child(
                                                        svg()
                                                            .path("icons/git-branch.svg")
                                                            .size(px(12.0)),
                                                    ),
                                            )
                                            .tooltip("Fork from here")
                                            .tooltip_placement(Placement::Top)
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                this.fork_conversation_from_message(
                                                    fork_msg_id.clone(),
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        ),
                )
        }
        MessageRole::Assistant | MessageRole::System => {
            let agent_id = msg
                .agent_id
                .clone()
                .unwrap_or_else(|| AgentId::new("secretary"));
            // A note from the studio itself (for example a finished production) has no agent.
            let agent_name = if msg.role == MessageRole::System && msg.agent_id.is_none() {
                "Studio".to_owned()
            } else {
                app.role_by_id(&agent_id).map_or_else(
                    || "Nova".to_owned(),
                    |r| format!("{} \u{00b7} {}", r.name, normalize_us_english(&r.role)),
                )
            };
            let msg_key = msg.id.as_str().to_owned();
            let thinking_open = app.expanded_thinking.contains(&msg_key);
            let steps_open = app.expanded_steps.contains(&msg_key);
            let files_open = app.expanded_files.contains(&msg_key);
            let k_thinking = msg_key.clone();
            let k_steps = msg_key.clone();
            let k_files = msg_key;
            let copy_body = msg.body.clone();
            let copy_key = SharedString::from(format!("conv-copy-a-{idx}"));
            let is_copied = app
                .copied_feedback_key
                .as_ref()
                .is_some_and(|(k, _)| k.as_ref() == copy_key.as_str());
            let regen_msg_id = msg.id.clone();
            let fork_msg_id = msg.id.clone();
            let retry_msg_id = msg.id.clone();
            let status_banner = match msg.status {
                MessageStatus::Interrupted | MessageStatus::Streaming => {
                    Some(("Turn interrupted", p.dot_amber))
                }
                MessageStatus::Failed => Some(("Turn failed", p.dot_rose)),
                MessageStatus::Completed => None,
            };
            let project_root = app.active_project_dir();
            let media_refs = app.cached_message_media_refs(msg, project_root.as_deref());

            let total_tokens = msg.input_tokens + msg.output_tokens;
            let dur_label = if msg.duration_ms > 0 {
                format_step_duration(msg.duration_ms)
            } else {
                String::new()
            };

            div()
                .w_full()
                .v_flex()
                .gap(px(8.0))
                .when(msg.role == MessageRole::Assistant && msg.status == MessageStatus::Completed, |row| {
                    let name = app.role_by_id(&agent_id).map_or(agent_id.as_str(), |r| r.name.as_str());
                    row.children(report_dissent(&msg.body).into_iter().map(|point| {
                        helper_callout(false, format!("{name} disagrees. {point}"), p)
                    }))
                })
                .when(is_search_hit, |el| {
                    el.p(px(10.0))
                        .rounded(px(12.0))
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.dot_blue.opacity(0.6))
                })
                // Quiet specialist header
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(specialist_avatar(app, &agent_id, 22.0, p))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_medium()
                                .text_color(p.text_secondary)
                                .child(agent_name),
                        ),
                )
                // Collapsible Thinking disclosure when reasoning was recorded
                .when(!msg.thinking.is_empty(), |el| {
                    let thinking_label = if msg.thinking.len() > 1 {
                        format!("Thinking ({})", msg.thinking.len())
                    } else {
                        "Thinking".to_owned()
                    };
                    el.child(
                        div()
                            .pl(px(30.0))
                            .h_flex()
                            .child(
                                borderless_trigger(
                                    SharedString::from(format!("msg-thinking-{idx}")),
                                    thinking_open,
                                    p,
                                )
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.toggle_thinking_disclosure(k_thinking.clone());
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_muted)
                                        .child(thinking_label),
                                )
                                .child(icon_svg(
                                    if thinking_open {
                                        "icons/chevron-down.svg"
                                    } else {
                                        "icons/chevron-right.svg"
                                    },
                                    11.0,
                                    p.text_muted,
                                )),
                            ),
                    )
                    .when(thinking_open, |e| {
                        e.child(div().ml(px(30.0)).child(render_thinking_block(&msg.thinking, p)))
                    })
                })
                // Selectable rich Markdown body
                .when(!msg.body.trim().is_empty(), |el| {
                    el.child(div().pl(px(30.0)).child(render_markdown_block_with_links(
                        SharedString::from(format!("msg-md-{}", msg.id.as_str())),
                        &msg.body,
                        p,
                        make_chat_link_handler(cx),
                    )))
                })
                // Calm tonal interrupted / failed status banner with 1-click Retry
                .when_some(status_banner, |el, (label, dot_col)| {
                    el.child(
                        div()
                            .ml(px(30.0))
                            .px(px(12.0))
                            .py(px(7.0))
                            .rounded(px(10.0))
                            .bg(p.well)
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .size(px(6.0))
                                            .rounded_full()
                                            .bg(dot_col)
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(p.text_secondary)
                                            .child(label),
                                    ),
                            )
                            .child(
                                borderless_trigger(
                                    SharedString::from(format!("msg-retry-failed-{idx}")),
                                    false,
                                    p,
                                )
                                .px(px(8.0))
                                .py(px(3.5))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.retry_interrupted_or_failed_message(
                                        retry_msg_id.clone(),
                                        cx,
                                    );
                                }))
                                .child(icon_svg("icons/repeat.svg", 11.5, p.text_secondary))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_medium()
                                        .text_color(p.text)
                                        .child("Retry"),
                                ),
                            ),
                    )
                })
                // Inline media gallery for images, playable videos, and audio previews
                .when(!media_refs.is_empty(), |el| {
                    el.child(div().w_full().min_w_0().pl(px(if compact { 0. } else { 30. })).child(render_chat_media_gallery(
                        app,
                        media_refs,
                        idx,
                        compact,
                        p,
                        cx,
                    )))
                })
                // Inline Studio Artifact Cards
                .when(!msg.artifact_cards.is_empty(), |el| {
                    let art_prefix = format!("conv-art-{idx}");
                    el.child(
                        div()
                            .pl(px(30.0))
                            .v_flex()
                            .gap(px(6.0))
                            .children(
                                msg.artifact_cards
                                    .iter()
                                    .enumerate()
                                    .map(|(i, c)| {
                                        render_artifact_card(&art_prefix, c, i, false, p, cx)
                                    }),
                            ),
                    )
                })
                // Bottom-tucked borderless disclosures + quiet icon actions
                .child(
                    div()
                        .pl(px(if compact { 0. } else { 30. }))
                        .when(compact, Styled::flex_wrap)
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .when(compact, Styled::flex_wrap)
                                .when(!msg.tool_steps.is_empty() || total_tokens > 0 || !dur_label.is_empty(), |e| {
                                    e.child(
                                        borderless_trigger(
                                            SharedString::from(format!("msg-steps-{idx}")),
                                            steps_open,
                                            p,
                                        )
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            if !this.expanded_steps.remove(&k_steps) {
                                                this.expanded_steps.insert(k_steps.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(p.text_muted)
                                                .child(if msg.tool_steps.is_empty() {
                                                    "Steps".to_owned()
                                                } else {
                                                    format!("Steps ({})", msg.tool_steps.len())
                                                }),
                                        )
                                        .child(icon_svg(
                                            if steps_open {
                                                "icons/chevron-down.svg"
                                            } else {
                                                "icons/chevron-right.svg"
                                            },
                                            11.0,
                                            p.text_muted,
                                        )),
                                    )
                                })
                                .when(!msg.changed_files.is_empty(), |e| {
                                    e.child(
                                        borderless_trigger(
                                            SharedString::from(format!("msg-files-{idx}")),
                                            files_open,
                                            p,
                                        )
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            if !this.expanded_files.remove(&k_files) {
                                                this.expanded_files.insert(k_files.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(p.text_muted)
                                                .child(if msg.changed_files.len() == 1 {
                                                    "1 file".to_owned()
                                                } else {
                                                    format!("{} files", msg.changed_files.len())
                                                }),
                                        ),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(2.0))
                                .child(
                                    Button::new(SharedString::from(format!("msg-copy-a-{idx}")))
                                        .ghost()
                                        .xsmall()
                                        .compact()
                                        .rounded_full()
                                        .size(px(24.0))
                                        .icon(icon_svg(
                                            if is_copied {
                                                "icons/check.svg"
                                            } else {
                                                "icons/copy.svg"
                                            },
                                            12.5,
                                            if is_copied { p.dot_green } else { p.text_muted },
                                        ))
                                        .tooltip(if is_copied { "Copied" } else { "Copy" })
                                        .tooltip_placement(Placement::Top)
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.copy_text_with_feedback(
                                                copy_key.clone(),
                                                copy_body.clone(),
                                                cx,
                                            );
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("msg-regen-a-{idx}")))
                                        .ghost()
                                        .xsmall()
                                        .compact()
                                        .rounded_full()
                                        .size(px(24.0))
                                        .icon(icon_svg("icons/repeat.svg", 12.0, p.text_muted))
                                        .tooltip("Regenerate")
                                        .tooltip_placement(Placement::Top)
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.regenerate_assistant_message(
                                                regen_msg_id.clone(),
                                                cx,
                                            );
                                        })),
                                )
                                .child({
                                    let (fork_rest, fork_hover) = fork_icon_colors(app.is_dark, p);
                                    let grp = SharedString::from(format!("msg-fork-a-grp-{idx}"));
                                    div().group(grp.clone()).child(
                                        Button::new(SharedString::from(format!("msg-fork-a-{idx}")))
                                            .ghost()
                                            .xsmall()
                                            .compact()
                                            .rounded_full()
                                            .size(px(24.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_color(fork_rest)
                                                    .group_hover(grp, move |s| {
                                                        s.text_color(fork_hover)
                                                    })
                                                    .child(
                                                        svg()
                                                            .path("icons/git-branch.svg")
                                                            .size(px(12.5)),
                                                    ),
                                            )
                                            .tooltip("Fork from here")
                                            .tooltip_placement(Placement::Top)
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                this.fork_conversation_from_message(
                                                    fork_msg_id.clone(),
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        ),
                )
                // Expanded Steps panel
                .when(steps_open, |el| {
                    el.child(
                        div()
                            .ml(px(if compact { 0. } else { 30. }))
                            .v_flex()
                            .gap(px(4.))
                            .when(total_tokens > 0 || !dur_label.is_empty(), |e| {
                                let tok_label = format_token_count(total_tokens);
                                let meta = match (total_tokens > 0, !dur_label.is_empty()) {
                                    (true, true) => format!("{dur_label} \u{00b7} {tok_label}"),
                                    (true, false) => tok_label,
                                    _ => dur_label,
                                };
                                e.child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(meta),
                                )
                            })
                            .when(!msg.tool_steps.is_empty(), |e| {
                                e.child(render_tool_steps_list(
                                    &msg.tool_steps,
                                    app.vault.root(),
                                    msg.status == MessageStatus::Failed,
                                    SharedString::from(format!("conv-steps-scroll-{idx}")),
                                    p,
                                ))
                            }),
                    )
                })
                // Expanded Files panel
                .when(files_open && !msg.changed_files.is_empty(), |el| {
                    el.child(
                        div()
                            .ml(px(30.0))
                            .p(px(12.0))
                            .rounded(px(14.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.hairline)
                            .v_flex()
                            .gap(px(4.0))
                            .children(msg.changed_files.iter().map(|f| {
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.text_secondary)
                                    .truncate()
                                    .child(format_tool_step_summary(f, app.vault.root()))
                            })),
                    )
                })
        }
    }
}

/// Where a chat is drawn: the full conversation page, or Studio's Direct tab. Both use one
/// component; only the input, the attachment target, the submit action and spacing differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatSurface {
    Full,
    Studio,
}

impl ChatSurface {
    fn prefix(self) -> &'static str {
        match self {
            Self::Full => "conv",
            Self::Studio => "dchat",
        }
    }

    /// Static ids for the composer helpers: autocomplete, queue, attachments.
    fn helper_ids(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Full => ("conv-ac", "conv-queue", "conv-att"),
            Self::Studio => ("dchat-ac", "dchat-queue", "dchat-att"),
        }
    }

    fn target(self) -> AttachmentTarget {
        match self {
            Self::Full => AttachmentTarget::ActiveConversation,
            Self::Studio => AttachmentTarget::DockedChat,
        }
    }

    fn input(self, app: &StudioApp) -> Entity<TextareaState> {
        match self {
            Self::Full => app.conv_reply_input.clone(),
            Self::Studio => app.docked_chat_input.clone(),
        }
    }

    fn submit(self, app: &mut StudioApp, window: &mut Window, cx: &mut Context<StudioApp>) {
        match self {
            Self::Full => app.submit_conversation_reply(window, cx),
            Self::Studio => app.submit_docked_studio_chat(window, cx),
        }
    }
}

/// Rows of a chat: indices into `app.messages`, then the live turn when a run streams.
/// The streaming message of the live run is left out; the live row shows it.
pub fn chat_rows(
    messages: &[MessageRecord],
    run_message: Option<&vh_core::MessageId>,
) -> Vec<usize> {
    messages
        .iter()
        .enumerate()
        .filter(|(_, m)| !(m.status == MessageStatus::Streaming && Some(&m.id) == run_message))
        .map(|(i, _)| i)
        .collect()
}

/// Messages and live run a surface shows. Studio shows the open project's chat only; when
/// another chat is active it shows just a live run of this project, if any.
fn chat_source(
    app: &StudioApp,
    surface: ChatSurface,
) -> (&[MessageRecord], Option<&ActiveChatRun>, Option<vh_core::ConversationId>) {
    match surface {
        ChatSurface::Full => {
            let run = app
                .active_conversation_id
                .as_ref()
                .and_then(|cid| app.active_run_for_conv(cid));
            (&app.messages, run, app.active_conversation_id.clone())
        }
        ChatSurface::Studio => {
            if app.docked_chat_matches_selected_project() {
                let run = app
                    .active_conv_run()
                    .or_else(|| app.active_run_for_selected_project());
                (&app.messages, run, app.active_conversation_id.clone())
            } else {
                let run = app.active_run_for_selected_project();
                (&[], run, run.map(|r| r.conv_id.clone()))
            }
        }
    }
}

/// The virtualized message list. Only rows in view are built and laid out, so a long chat
/// costs the same per frame as a short one.
fn render_chat_list(
    app: &StudioApp,
    surface: ChatSurface,
    in_chat_q: &str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let (messages, run, conv_key) = chat_source(app, surface);
    let mut visible = chat_rows(messages, run.map(|r| &r.message_id));
    visible.retain(|i| {
        messages[*i].status != MessageStatus::Streaming
            || !app
                .active_runs
                .values()
                .any(|r| r.message_id == messages[*i].id)
    });
    let rows = Rc::new(visible);
    let live_run_conv = run.map(|r| r.conv_id.clone());
    let count = rows.len() + usize::from(live_run_conv.is_some());
    let state = app.chat_list_state(surface);
    app.sync_chat_list(surface, conv_key, count, cx);

    let q = in_chat_q.to_owned();
    let (max_w, pad_x) = match surface {
        ChatSurface::Full => (Some(760.0), 28.0),
        ChatSurface::Studio => (None, 4.0),
    };
    let row_renderer = cx.processor(move |this: &mut StudioApp, ix: usize, _w, cx| {
        let row: AnyElement = if let Some(&mi) = rows.get(ix) {
            match this.messages.get(mi) {
                Some(m) => render_message_row(this, m, mi, &q, surface == ChatSurface::Studio, p, cx).into_any_element(),
                None => div().into_any_element(),
            }
        } else {
            match live_run_conv.as_ref().and_then(|cid| this.active_run_for_conv(cid)) {
                Some(run) => render_live_streaming_turn(this, run, p, cx).into_any_element(),
                None => div().into_any_element(),
            }
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .when_some(max_w, |el, w| el.max_w(px(w)))
                    .child(row),
            )
    });
    MessageScroller::new(
        SharedString::from(format!("{}-messages", surface.prefix())),
        state,
        row_renderer,
    )
    .with_list_style(StyleRefinement::default().px(px(pad_x)).py(px(16.0)))
    .with_row_style(StyleRefinement::default().pr(px(14.0)).pb(px(20.0)))
    .with_jump_button_label("Jump to latest")
    .flex_1()
    .min_h_0()
    .w_full()
    .into_any_element()
}

/// One chat: the in-chat search strip, the message list and the composer. Used by the full
/// conversation page and by Studio's Direct tab.
#[allow(clippy::too_many_lines)]
pub fn render_chat(
    app: &StudioApp,
    surface: ChatSurface,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let prefix = surface.prefix();
    let target = surface.target();
    let input = surface.input(app);
    let reply_val = input.read(cx).value().to_string();
    let can_send = !reply_val.trim().is_empty() || !app.staged_attachments(target).is_empty();
    let ta_h = match surface {
        ChatSurface::Full => composer_textarea_height(&reply_val),
        ChatSurface::Studio => crate::views::primitives::composer_textarea_height_for_width(
            &reply_val, 38,
        ),
    };
    let in_chat_q = app
        .in_chat_search_input
        .read(cx)
        .value()
        .trim()
        .to_ascii_lowercase();

    let (_, active_run, conv_id) = chat_source(app, surface);
    let active_conv = conv_id
        .as_ref()
        .and_then(|cid| app.conversations.iter().find(|c| &c.id == cid));
    let picker_conv = if surface == ChatSurface::Studio {app.docked_conversation()} else {active_conv};
    let picker_target = picker_conv.map_or(super::model_picker::Target::Draft, |c| super::model_picker::Target::Chat(c.id.clone()));
    let is_streaming = active_run.is_some();
    let id = |s: &str| SharedString::from(format!("{prefix}-{s}"));

    let (ac_id, queue_id, att_id) = surface.helper_ids();
    let reply_ac = render_autocomplete_menu(app, ac_id, p, cx);
    let queued_strip = conv_id
        .as_ref()
        .and_then(|cid| render_queued_messages_strip(app, cid, queue_id, p, cx));
    let staged_chips = render_staged_attachment_chips(app, target, att_id, p, cx);
    let offer_chip = (surface == ChatSurface::Studio)
        .then(|| {
            app.selected_slug
                .as_ref()
                .and_then(|slug| app.recording_offers.get(slug))
                .map(|rel| render_recording_offer(rel, p, cx))
        })
        .flatten();
    let list = render_chat_list(app, surface, &in_chat_q, p, cx);
    let show_empty = surface == ChatSurface::Studio
        && !is_streaming
        && chat_source(app, surface).0.is_empty();
    let drop_group = SharedString::from(format!("{prefix}-drop"));
    let (outer_px, max_w, radius) = match surface {
        ChatSurface::Full => (24.0, Some(760.0), 22.0),
        ChatSurface::Studio => (0.0, None, 16.0),
    };
    let input_for_paste = cx.entity();

    let composer = div()
        .debug_selector(|| "chat-composer".into())
        .relative()
        .w_full()
        .when_some(max_w, |el, w| el.max_w(px(w)))
        .rounded(px(radius))
        .bg(if surface == ChatSurface::Studio { p.surface_elevated } else { p.surface })
        .border_1()
        .border_color(p.hairline_strong)
        .group_drag_over::<ExternalPaths>(drop_group.clone(), move |style| {
            style.border_color(p.primary).bg(p.surface_elevated)
        })
        .p(px(6.0))
        .v_flex()
        .gap(px(6.0))
        .when(is_streaming && can_send, |el| {
            let choices = [
                ("Steer", Delivery::Steer),
                ("Queue", Delivery::Queue),
                ("Stop and send", Delivery::Replace),
            ];
            el.child(
                div()
                    .h_flex()
                    .justify_end()
                    .text_size(px(11.5))
                    .children(choices.map(|(label, delivery)| {
                        borderless_trigger(id(label), delivery == Delivery::Steer, p)
                            .child(label)
                            .on_click(cx.listener(move |this, _, w, cx| match surface {
                                ChatSurface::Full => {
                                    this.submit_conversation_reply_as(delivery, w, cx);
                                }
                                ChatSurface::Studio => {
                                    this.submit_docked_studio_chat_as(delivery, w, cx);
                                }
                            }))
                    })),
            )
        })
        .when_some(reply_ac, |el, pop| el.child(deferred(pop).with_priority(2)))
        .child(
            div()
                .when(surface == ChatSurface::Full, |el| {
                    el.rounded(px(radius - 6.0)).bg(p.surface_elevated)
                })
                .px(px(12.0))
                .py(px(8.0))
                .v_flex()
                .gap(px(6.0))
                .when(surface == ChatSurface::Studio && !app.ai_roles.is_empty(), |el| {
                    el.child(super::route_chip::render(app, &reply_val, p, cx))
                })
                .when_some(offer_chip, ParentElement::child)
                .when_some(queued_strip, ParentElement::child)
                .when_some(staged_chips, ParentElement::child)
                .child(
                    Textarea::new(&input)
                        .appearance(false)
                        .h(px(ta_h))
                        .on_paste(clipboard_paste_handler(input_for_paste, target)),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .px(px(6.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.0))
                        .min_w_0()
                        .child(
                            borderless_trigger(id("attach-btn"), false, p)
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.prompt_and_attach_paths(target, cx);
                                }))
                                .child(icon_svg("icons/paperclip.svg", 13.0, p.text_muted)),
                        )
                        .child(super::model_picker::render_chip(
                            app,
                            &picker_target,
                            surface == ChatSurface::Studio,
                            p,
                            cx,
                        ))
                        .when(
                            surface == ChatSurface::Full && app.worker_pool_available(),
                            |el| {
                                el.child(
                                    borderless_trigger(id("bg-delegate"), false, p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.delegate_reply_to_background(window, cx);
                                        }))
                                        .child(icon_svg("icons/zap.svg", 12.5, p.text_muted))
                                        .child(div().text_size(px(12.0)).child("Background")),
                                )
                            },
                        )
                        .when_some(
                            conv_id
                                .as_ref()
                                .and_then(|cid| app.pending_team_queues.get(cid))
                                .filter(|q| !q.is_empty()),
                            |el, queue| {
                                let names: Vec<String> = queue
                                    .iter()
                                    .map(|id| {
                                        app.role_by_id(id).map_or_else(
                                            || id.as_str().to_owned(),
                                            |r| r.name.clone(),
                                        )
                                    })
                                    .collect();
                                el.child(
                                    div()
                                        .px(px(6.0))
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(format!("Next up: {}", names.join(", "))),
                                )
                            },
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded_full()
                                .bg(p.primary.opacity(0.12))
                                .text_size(px(11.0))
                                .font_medium()
                                .text_color(p.primary)
                                .opacity(0.0)
                                .group_drag_over::<ExternalPaths>(drop_group.clone(), |s| {
                                    s.opacity(1.0)
                                })
                                .child(icon_svg("icons/paperclip.svg", 11.0, p.primary))
                                .child("Drop to attach"),
                        )
                        .when(is_streaming, |el| {
                            let status_conv = active_run.map(|r| r.conv_id.clone());
                            let stop_conv = status_conv.clone();
                            el.child(
                                composer_status_button(id("status-btn"), p).on_click(
                                    cx.listener(move |this, _, _w, cx| {
                                        if let Some(cid) = status_conv.as_ref() {
                                            this.show_run_status(cid);
                                        }
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                composer_stop_button(id("stop-btn"), p).on_click(cx.listener(
                                    move |this, _, _w, cx| {
                                        match stop_conv.as_ref() {
                                            Some(cid) => this.stop_run_for_conv(cid),
                                            None => this.stop_active_run(),
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                        })
                        .when(!is_streaming, |el| {
                            el.child(composer_send_button(id("send-btn"), can_send, p).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    surface.submit(this, window, cx);
                                }),
                            ))
                        }),
                ),
        );

    div()
        .group(drop_group)
        .flex_1()
        .size_full()
        .min_h_0()
        .v_flex()
        .border_1()
        .border_color(transparent_black())
        .drag_over::<ExternalPaths>(move |style, _paths, _, _| {
            style.border_color(p.primary.opacity(0.45))
        })
        .on_drop::<ExternalPaths>(cx.listener(move |this, paths: &ExternalPaths, _w, cx| {
            this.drop_media(target, paths.paths(), cx);
            cx.notify();
        }))
        .when(app.in_chat_search_open && surface == ChatSurface::Full, |el| {
            el.child(
                div()
                    .px(px(24.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(p.hairline)
                    .h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon_svg("icons/search.svg", 13.5, p.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&app.in_chat_search_input).appearance(false)),
                    )
                    .child(
                        div()
                            .id("conv-search-close")
                            .p(px(4.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.surface_hover))
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.in_chat_search_open = false;
                                cx.notify();
                            }))
                            .child(icon_svg("icons/x.svg", 12.5, p.text_muted)),
                    ),
            )
        })
        .map(|el| {
            if show_empty {
                el.child(crate::views::docked_chat::render_studio_chat_empty(app, p, cx))
            } else {
                el.child(list)
            }
        })
        .child(
            div()
                .w_full()
                .px(px(outer_px))
                .pb(px(if surface == ChatSurface::Full { 16.0 } else { 0.0 }))
                .pt(px(8.0))
                .flex()
                .justify_center()
                .child(composer),
        )
        .into_any_element()
}

pub(super) fn split_chat_width(available: f32) -> f32 {
    (available * 0.5).min(available - 440.).max(280.)
}

fn switch_studio_tab(app: &mut StudioApp, tab: FilmTab) {
    if app.film_tab == FilmTab::Review && tab != FilmTab::Review {
        app.stop_playback_streams();
    }
    app.film_tab = tab;
}

pub fn render_conversation(
    app: &StudioApp,
    window: &mut Window,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let chat_column = div()
        .when(!app.split_studio_open, gpui_kit::Styled::flex_1)
        .when(app.split_studio_open, |el| {
            let available = f32::from(window.viewport_size().width) - app.visible_sidebar_width();
            el.w(px(split_chat_width(available))).flex_shrink_0()
        })
        .h_full()
        .min_h_0()
        .v_flex()
        .child(render_chat(app, ChatSurface::Full, p, cx));

    let split_workbench = if app.split_studio_open {
        let studio_body: AnyElement = match app.film_tab {
            FilmTab::Review => review::render_review_tab(app, window, p, cx).into_any_element(),
            FilmTab::Media => {
                crate::views::media_bin::render_media_bin_tab(app, p, cx).into_any_element()
            }
            FilmTab::Packaging => packaging::render_packaging_tab(app, p, cx).into_any_element(),
        };

        let mini_tab =
            |id: &'static str, lbl: &'static str, tab: FilmTab, active: bool, cx: &mut Context<StudioApp>| {
                borderless_pill(id, active, p)
                    .debug_selector(|| id.into())
                    .py(px(4.0))
                    .rounded(px(7.0))
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        switch_studio_tab(this, tab);
                        cx.notify();
                    }))
                    .child(lbl)
            };

        Some(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .min_h_0()
                .border_l_1()
                .border_color(p.hairline)
                .v_flex()
                .child(
                    div()
                        .h(px(38.0))
                        .px(px(12.0))
                        .border_b_1()
                        .border_color(p.hairline)
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(mini_tab(
                                    "sp-tab-edit",
                                    "Edit",
                                    FilmTab::Review,
                                    app.film_tab == FilmTab::Review,
                                    cx,
                                ))
                                .child(mini_tab(
                                    "sp-tab-media",
                                    "Media",
                                    FilmTab::Media,
                                    app.film_tab == FilmTab::Media,
                                    cx,
                                ))
                                .child(mini_tab(
                                    "sp-tab-pkg",
                                    "Packaging",
                                    FilmTab::Packaging,
                                    app.film_tab == FilmTab::Packaging,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .id("sp-close-btn")
                                .debug_selector(|| "sp-close-btn".into())
                                .p(px(5.0))
                                .rounded(px(7.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.surface_hover))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.stop_playback_streams();
                                    this.split_studio_open = false;
                                    cx.notify();
                                }))
                                .child(icon_svg("icons/x.svg", 12.5, p.text_muted)),
                        ),
                )
                .child(div().flex_1().min_h_0().size_full().child(studio_body)),
        )
    } else {
        None
    };

    div()
        .size_full()
        .min_h_0()
        .h_flex()
        .child(chat_column)
        .when_some(split_workbench, ParentElement::child)
}

#[cfg(test)]
mod tests {
    use super::{
        artifact_card_studio_target, format_step_display_summary, format_token_count,
    };
    use crate::state::{FilmTab, InspectorTab};
    use std::path::Path;
    use vh_core::StudioArtifactKind;

    #[::core::prelude::v1::test]
    fn format_token_count_uses_compact_k_and_m_units() {
        assert_eq!(format_token_count(0), "0 tok");
        assert_eq!(format_token_count(950), "950 tok");
        assert_eq!(format_token_count(1_000), "1.0k tok");
        assert_eq!(format_token_count(43_639), "43.6k tok");
        assert_eq!(format_token_count(1_200_000), "1.2M tok");
    }

    #[::core::prelude::v1::test]
    fn format_step_display_summary_strips_host_paths_and_duplicate_tool_prefix() {
        let vault = Path::new("/var/home/editor/Desktop/Clipnic Studio/studio-vault");
        let summary = format_step_display_summary(
            "read_file",
            "read_file /var/home/editor/Desktop/Clipnic Studio/studio-vault/Projects/Active/demo-10s/work/index.html",
            vault,
        );
        assert_eq!(summary, "demo-10s/index.html");
        assert!(!summary.contains("/var/home/"));
        assert_eq!(format_step_display_summary("read_file", "read_file", vault), "");
    }

    #[::core::prelude::v1::test]
    fn artifact_cards_deep_link_to_review_and_matching_inspector_tab() {
        assert_eq!(
            artifact_card_studio_target(StudioArtifactKind::RenderedClip),
            (FilmTab::Review, InspectorTab::Chat)
        );
        assert_eq!(
            artifact_card_studio_target(StudioArtifactKind::Plan),
            (FilmTab::Review, InspectorTab::Chat)
        );
        assert_eq!(
            artifact_card_studio_target(StudioArtifactKind::Scorecard),
            (FilmTab::Review, InspectorTab::Quality)
        );
        assert_eq!(
            artifact_card_studio_target(StudioArtifactKind::ContactSheet),
            (FilmTab::Review, InspectorTab::Quality)
        );
        assert_eq!(
            artifact_card_studio_target(StudioArtifactKind::ApprovalGate),
            (FilmTab::Review, InspectorTab::Gates)
        );
        assert_eq!(
            artifact_card_studio_target(StudioArtifactKind::DeliveryBundle),
            (FilmTab::Review, InspectorTab::Files)
        );
    }
}
