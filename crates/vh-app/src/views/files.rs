//! Right-inspector Visual Files Gallery in pure-neutral graphite:
//! 16:9 cached-thumbnail project gallery (zero disk I/O in `render()`), Lightbox &
//! Cinema Video Player integration, `+ Timeline` and `Send to Chat` actions, vault
//! storage readout, `Open Folder` (`xdg-open`), Resolve FCPXML / OTIO export,
//! and gated `.vh-stage-*` leftover cleanup.

use crate::assets::icon_svg;
use crate::state::{AttachmentTarget, InspectorTab, StudioApp};
use crate::theme::{MONO_FONT, Palette, format_bytes};
use crate::views::primitives::{
    borderless_trigger, card_surface, scrollable_pane, subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilesFilter {
    All,
    Clips,
    Stills,
    Audio,
    Deliverables,
}

impl FilesFilter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Clips,
        Self::Stills,
        Self::Audio,
        Self::Deliverables,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Clips => "Clips",
            Self::Stills => "Stills",
            Self::Audio => "Audio",
            Self::Deliverables => "Deliverables",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GalleryMediaKind {
    Video,
    Image,
    Audio,
    Document,
}

struct GalleryItem {
    abs_path: PathBuf,
    title: String,
    kind: GalleryMediaKind,
    is_deliverable: bool,
    size_bytes: u64,
    duration_ms: u64,
    thumb: Option<Arc<RenderImage>>,
}

static FILES_FILTER_STATE: OnceLock<Mutex<FilesFilter>> = OnceLock::new();

fn current_files_filter() -> FilesFilter {
    *FILES_FILTER_STATE
        .get_or_init(|| Mutex::new(FilesFilter::All))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn set_files_filter(next: FilesFilter) {
    let mut guard = FILES_FILTER_STATE
        .get_or_init(|| Mutex::new(FilesFilter::All))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = next;
}

fn classify_media_kind(path: &Path) -> GalleryMediaKind {
    let ext = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("mp4" | "mov" | "mkv" | "webm" | "m4v") => GalleryMediaKind::Video,
        Some("png" | "jpg" | "jpeg" | "webp" | "gif") => GalleryMediaKind::Image,
        Some("wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac") => GalleryMediaKind::Audio,
        _ => GalleryMediaKind::Document,
    }
}

fn is_deliverable_rel(rel: &str) -> bool {
    let low = rel.to_ascii_lowercase();
    low.starts_with("deliverables/") || low.starts_with("ready ones/")
}

fn cached_thumb_for(app: &StudioApp, rel_path: &str, abs_path: &Path) -> Option<Arc<RenderImage>> {
    if let Some(im) = app.media_bin_thumbs.get(rel_path) {
        return Some(Arc::clone(im));
    }
    if let Some(im) = app.chat_media_thumbs.get(abs_path) {
        return Some(Arc::clone(im));
    }
    if let Some((cs_path, im)) = &app.latest_contact_sheet
        && cs_path == abs_path
    {
        return Some(Arc::clone(im));
    }
    None
}

fn parse_artifact_duration_ms(ffprobe_json: &str) -> u64 {
    serde_json::from_str::<serde_json::Value>(ffprobe_json)
        .ok()
        .and_then(|v| {
            v.pointer("/format/duration")
                .and_then(serde_json::Value::as_str)
                .and_then(|s| s.parse::<f64>().ok())
        })
        .map_or(5_000, |sec| ((sec * 1000.0).round() as u64).max(500))
}

fn collect_gallery_items(app: &StudioApp) -> Vec<GalleryItem> {
    let proj_dir = app.selected_slug.as_ref().map_or_else(
        || app.vault.root().to_path_buf(),
        |slug| app.vault.project_dir(slug),
    );
    let mut seen: HashSet<String> = HashSet::new();
    let mut items: Vec<GalleryItem> = Vec::new();

    // 1. Promoted ledger artifacts first (Deliverables)
    for art in &app.artifacts {
        if !seen.insert(art.rel_path.clone()) {
            continue;
        }
        let abs_path = proj_dir.join(&art.rel_path);
        let kind = classify_media_kind(&abs_path);
        let title = Path::new(&art.rel_path)
            .file_name()
            .map_or_else(|| art.rel_path.clone(), |n| n.to_string_lossy().into_owned());
        let size_bytes = app
            .project_files
            .iter()
            .find(|f| f.rel_path == art.rel_path)
            .map_or(0, |f| f.size_bytes);
        let duration_ms = parse_artifact_duration_ms(&art.ffprobe_json);
        let thumb = cached_thumb_for(app, &art.rel_path, &abs_path);
        items.push(GalleryItem {
            abs_path,
            title,
            kind,
            is_deliverable: true,
            size_bytes,
            duration_ms,
            thumb,
        });
    }

    // 2. Scanned project media bin assets
    for asset in &app.media_bin_assets {
        if !seen.insert(asset.rel_path.clone()) {
            continue;
        }
        let kind = classify_media_kind(&asset.abs_path);
        let duration_ms = asset
            .duration_sec
            .map_or(5_000, |sec| ((sec * 1000.0).round() as u64).max(500));
        let thumb = cached_thumb_for(app, &asset.rel_path, &asset.abs_path);
        items.push(GalleryItem {
            abs_path: asset.abs_path.clone(),
            title: asset.title.clone(),
            kind,
            is_deliverable: is_deliverable_rel(&asset.rel_path),
            size_bytes: asset.size_bytes,
            duration_ms,
            thumb,
        });
    }

    // 3. Remaining project vault files
    for entry in &app.project_files {
        if entry.is_leftover || !seen.insert(entry.rel_path.clone()) {
            continue;
        }
        let abs_path = proj_dir.join(&entry.rel_path);
        let kind = classify_media_kind(&abs_path);
        let title = Path::new(&entry.rel_path)
            .file_name()
            .map_or_else(|| entry.rel_path.clone(), |n| n.to_string_lossy().into_owned());
        let thumb = cached_thumb_for(app, &entry.rel_path, &abs_path);
        items.push(GalleryItem {
            abs_path,
            title,
            kind,
            is_deliverable: is_deliverable_rel(&entry.rel_path),
            size_bytes: entry.size_bytes,
            duration_ms: 5_000,
            thumb,
        });
    }

    items
}

fn matches_filter(item: &GalleryItem, filter: FilesFilter) -> bool {
    match filter {
        FilesFilter::All => true,
        FilesFilter::Clips => item.kind == GalleryMediaKind::Video,
        FilesFilter::Stills => item.kind == GalleryMediaKind::Image,
        FilesFilter::Audio => item.kind == GalleryMediaKind::Audio,
        FilesFilter::Deliverables => item.is_deliverable,
    }
}

/// Visual project files gallery mounted inside the `Studio -> Edit` right inspector.
pub fn render_files_inspector_panel(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let active_filter = current_files_filter();
    let all_items = collect_gallery_items(app);
    let image_gallery: Vec<PathBuf> = all_items
        .iter()
        .filter(|it| it.kind == GalleryMediaKind::Image)
        .map(|it| it.abs_path.clone())
        .collect();
    let filtered: Vec<&GalleryItem> = all_items
        .iter()
        .filter(|it| matches_filter(it, active_filter))
        .collect();

    let total_bytes: u64 = app.project_files.iter().map(|f| f.size_bytes).sum();
    let leftovers_count = app.project_files.iter().filter(|f| f.is_leftover).count();

    let render_card = |idx: usize, item: &GalleryItem, cx: &mut Context<StudioApp>| {
        let open_path = item.abs_path.clone();
        let open_title = item.title.clone();
        let open_kind = item.kind;
        let open_gallery = image_gallery.clone();

        let tl_path = item.abs_path.clone();
        let tl_title = item.title.clone();
        let tl_dur = item.duration_ms;
        let tl_kind = item.kind;

        let chat_path = item.abs_path.clone();

        let (placeholder_icon, kind_tag) = match item.kind {
            GalleryMediaKind::Video => ("icons/film.svg", "Clip"),
            GalleryMediaKind::Image => ("icons/eye.svg", "Still"),
            GalleryMediaKind::Audio => ("icons/music.svg", "Audio"),
            GalleryMediaKind::Document => ("icons/file-text.svg", "File"),
        };
        let can_add_timeline = matches!(item.kind, GalleryMediaKind::Video | GalleryMediaKind::Audio);

        card_surface(p)
            .id(SharedString::from(format!("ins-file-card-{idx}")))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .v_flex()
            .cursor_pointer()
            .hover(move |s| s.border_color(p.hairline_strong).bg(p.surface_elevated))
            .on_click(cx.listener(move |this, _, window, cx| {
                match open_kind {
                    GalleryMediaKind::Image => {
                        this.open_image_lightbox(open_path.clone(), open_gallery.clone());
                        window.focus(&this.focus_handle, cx);
                    }
                    GalleryMediaKind::Video => {
                        this.chat_video_toggle_play(open_path.clone(), open_title.clone(), true);
                        window.focus(&this.focus_handle, cx);
                    }
                    GalleryMediaKind::Audio => {
                        this.chat_audio_toggle_play(open_path.clone(), open_title.clone());
                    }
                    GalleryMediaKind::Document => {
                        this.attach_paths(AttachmentTarget::DockedChat, vec![open_path.clone()]);
                        this.inspector_tab = InspectorTab::Chat;
                        this.show_notice(format!("Attached '{open_title}' to Chat"));
                    }
                }
                cx.notify();
            }))
            // 16:9 visual thumbnail stage
            .child(
                div()
                    .w_full()
                    .h(px(88.0))
                    .bg(p.well)
                    .relative()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if let Some(frame) = item.thumb.clone() {
                        app.media_image(frame)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element()
                    } else {
                        icon_svg(placeholder_icon, 18.0, p.text_muted).into_any_element()
                    })
                    .child(
                        div()
                            .absolute()
                            .top(px(5.0))
                            .left(px(5.0))
                            .px(px(5.0))
                            .py(px(1.5))
                            .rounded(px(5.0))
                            .bg(rgba(0x0909_0bcc))
                            .text_size(px(9.5))
                            .text_color(rgb(0xf4_f4f5))
                            .child(if item.is_deliverable {
                                "Deliverable"
                            } else {
                                kind_tag
                            }),
                    )
                    .when(item.size_bytes > 0, |el| {
                        el.child(
                            div()
                                .absolute()
                                .right(px(5.0))
                                .bottom(px(5.0))
                                .px(px(5.0))
                                .py(px(1.5))
                                .rounded(px(5.0))
                                .bg(rgba(0x0909_0bcc))
                                .font_family(MONO_FONT)
                                .text_size(px(9.5))
                                .text_color(rgb(0xf4_f4f5))
                                .child(format_bytes(item.size_bytes)),
                        )
                    }),
            )
            // Filename + compact inline actions
            .child(
                div()
                    .p(px(7.0))
                    .v_flex()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.text)
                            .truncate()
                            .child(item.title.clone()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(4.0))
                            .when(can_add_timeline, |el| {
                                el.child(
                                    borderless_trigger(
                                        SharedString::from(format!("ins-file-tl-{idx}")),
                                        false,
                                        p,
                                    )
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(5.0))
                                    .py(px(2.0))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        cx.stop_propagation();
                                        if tl_kind == GalleryMediaKind::Audio {
                                            this.timeline_add_audio_bed(
                                                tl_path.clone(),
                                                tl_title.clone(),
                                                tl_dur,
                                            );
                                        } else {
                                            this.timeline_add_clip(
                                                tl_path.clone(),
                                                tl_title.clone(),
                                                tl_dur,
                                            );
                                        }
                                        cx.notify();
                                    }))
                                    .child(div().text_size(px(10.0)).child("+ Timeline")),
                                )
                            })
                            .child(
                                borderless_trigger(
                                    SharedString::from(format!("ins-file-chat-{idx}")),
                                    false,
                                    p,
                                )
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(5.0))
                                .py(px(2.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    cx.stop_propagation();
                                    this.attach_paths(
                                        AttachmentTarget::DockedChat,
                                        vec![chat_path.clone()],
                                    );
                                    this.inspector_tab = InspectorTab::Chat;
                                    cx.notify();
                                }))
                                .child(div().text_size(px(10.0)).child("Send to Chat")),
                            ),
                    ),
            )
    };

    let gallery_body = if filtered.is_empty() {
        card_surface(p)
            .p(px(14.0))
            .text_size(px(12.0))
            .text_color(p.text_muted)
            .child("No project files match this filter yet. Use Import or render a deliverable.")
            .into_any_element()
    } else {
        div()
            .v_flex()
            .gap(px(8.0))
            .pb(px(10.0))
            .children(filtered.chunks(2).enumerate().map(|(row_idx, pair)| {
                let mut row = div().w_full().h_flex().gap(px(8.0));
                for (col_idx, item) in pair.iter().enumerate() {
                    row = row.child(render_card(row_idx * 2 + col_idx, item, cx));
                }
                if pair.len() == 1 {
                    row = row.child(div().flex_1().min_w_0());
                }
                row
            }))
            .into_any_element()
    };

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .v_flex()
        .gap(px(8.0))
        // Header stats + filter pills
        .child(
            div()
                .flex_shrink_0()
                .v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .px(px(2.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_medium()
                                .text_color(p.text_secondary)
                                .truncate()
                                .child(format!(
                                    "{} items · {}",
                                    all_items.len(),
                                    format_bytes(total_bytes)
                                )),
                        )
                        .child(
                            borderless_trigger("ins-files-refresh", false, p)
                                .px(px(6.0))
                                .py(px(2.5))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.refresh_from_ledger();
                                    cx.notify();
                                }))
                                .child(div().text_size(px(10.5)).child("Refresh")),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(3.0))
                        .children(FilesFilter::ALL.into_iter().map(|filter| {
                            let active = active_filter == filter;
                            borderless_trigger(
                                SharedString::from(format!("ins-files-flt-{}", filter.label())),
                                active,
                                p,
                            )
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(7.0))
                            .py(px(3.0))
                            .on_click(cx.listener(move |_this, _, _w, cx| {
                                set_files_filter(filter);
                                cx.notify();
                            }))
                            .child(div().text_size(px(11.0)).child(filter.label()))
                        })),
                ),
        )
        // Clip-free scrollable visual gallery
        .child(scrollable_pane("ins-files-scroll", gallery_body))
        // Compact Open Folder / FCPXML / OTIO / Clean Leftovers footer
        .child(
            div()
                .flex_shrink_0()
                .pt(px(6.0))
                .border_t_1()
                .border_color(p.hairline)
                .h_flex()
                .flex_wrap()
                .gap(px(5.0))
                .child(
                    subtle_button("ins-files-open-dir", p)
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(px(11.0))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.open_active_project_folder();
                            cx.notify();
                        }))
                        .child("Open Folder"),
                )
                .child(
                    subtle_button("ins-files-fcpxml", p)
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(px(11.0))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.trigger_export_nle_fcpxml();
                            cx.notify();
                        }))
                        .child("FCPXML"),
                )
                .child(
                    subtle_button("ins-files-otio", p)
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(px(11.0))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.trigger_export_nle_otio();
                            cx.notify();
                        }))
                        .child("OTIO"),
                )
                .when(leftovers_count > 0, |el| {
                    el.child(
                        subtle_button("ins-files-clean", p)
                            .px(px(8.0))
                            .py(px(4.0))
                            .text_size(px(11.0))
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.clean_staging_leftovers();
                                cx.notify();
                            }))
                            .child(format!("Clean Leftovers ({leftovers_count})")),
                    )
                }),
        )
        .into_any_element()
}
