//! New video and the shared asynchronous poster cache.
use crate::views::project_actions;

use crate::assets::icon_svg;
use crate::jobs::decode_image_bytes_bounded;
use crate::state::{AttachmentTarget, StudioApp};
use crate::views::chat_composer::{clipboard_paste_handler, render_staged_attachment_chips};
use crate::theme::Palette;
use crate::views::metrics::*;
use crate::views::primitives::{primary_button, scrollable_pane, subtle_button};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use gpui_kit::component::input::Textarea;

const MAX_POSTER_FRAMES: usize = 6;
const MAX_POSTER_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const POSTER_SAMPLE_FRACTIONS: [f64; 6] = [0.0, 0.20, 0.40, 0.60, 0.80, 0.95];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PosterCacheKey {
    pub vault_root: PathBuf,
    pub slug: String,
}

impl PosterCacheKey {
    pub fn new(vault_root: &Path, slug: &str) -> Self {
        Self {
            vault_root: vault_root.to_path_buf(),
            slug: slug.trim().to_ascii_lowercase(),
        }
    }
}

#[derive(Clone, Default)]
struct ProjectPosterData {
    frames: Vec<Arc<RenderImage>>,
    duration_ms: Option<u64>,
    dimensions: Option<(u32, u32)>,
}

#[derive(Clone)]
enum PosterLoadState {
    Loading,
    Ready(ProjectPosterData),
}

#[derive(Default)]
struct ProjectPosterCache {
    entries: HashMap<PosterCacheKey, PosterLoadState>,
    hovered_slug: Option<String>,
    scrub_ratios: HashMap<String, f32>,
    card_x_bounds: HashMap<String, (f32, f32)>,
}

static POSTER_CACHE: OnceLock<Mutex<ProjectPosterCache>> = OnceLock::new();
static FFMPEG_POSTER_GATE: OnceLock<Mutex<()>> = OnceLock::new();

fn poster_cache() -> &'static Mutex<ProjectPosterCache> {
    POSTER_CACHE.get_or_init(|| Mutex::new(ProjectPosterCache::default()))
}

fn invalidate_vault_cache(vault_root: &Path) {
    let mut guard = poster_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.entries.retain(|k, _| k.vault_root != vault_root);
}

fn store_poster_frames(key: PosterCacheKey, data: ProjectPosterData) {
    let mut guard = poster_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.entries.insert(key, PosterLoadState::Ready(data));
}

fn record_card_x_bounds(slug: &str, origin_x: f32, width: f32) {
    if width <= 1.0 {
        return;
    }
    let mut guard = poster_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.card_x_bounds.insert(slug.to_owned(), (origin_x, width));
}

/// Maps pointer X position relative to card bounds into a clamped `0.0..=1.0` ratio.
pub fn normalized_scrub_ratio(pointer_x: f32, origin_x: f32, width: f32) -> f32 {
    if !pointer_x.is_finite() || !origin_x.is_finite() || !width.is_finite() || width <= 1.0 {
        return 0.0;
    }
    ((pointer_x - origin_x) / width).clamp(0.0, 1.0)
}

/// Maps a normalized `0.0..=1.0` hover ratio into a frame index across `frame_count` frames.
pub fn scrub_frame_index(ratio: f32, frame_count: usize) -> Option<usize> {
    if frame_count == 0 {
        return None;
    }
    if frame_count == 1 {
        return Some(0);
    }
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let idx = (clamped * (frame_count as f32)).floor() as usize;
    Some(idx.min(frame_count - 1))
}

/// Formats pixel dimensions into a clean aspect ratio label (for example `16:9`, `9:16`, `1:1`).
pub fn format_aspect_ratio(width: u32, height: u32) -> Option<String> {
    if width == 0 || height == 0 {
        return None;
    }
    let ratio = f64::from(width) / f64::from(height);
    if (ratio - (16.0 / 9.0)).abs() < 0.06 {
        return Some("16:9".to_owned());
    }
    if (ratio - (9.0 / 16.0)).abs() < 0.04 {
        return Some("9:16".to_owned());
    }
    if (ratio - 1.0).abs() < 0.04 {
        return Some("1:1".to_owned());
    }
    if (ratio - (4.0 / 3.0)).abs() < 0.05 {
        return Some("4:3".to_owned());
    }
    let g = gcd_u32(width, height).max(1);
    Some(format!("{}:{}", width / g, height / g))
}

fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Formats poster runtime duration as `M:SS` or `H:MM:SS`.
pub fn format_poster_duration(duration_ms: u64) -> String {
    let total_sec = duration_ms / 1000;
    let hours = total_sec / 3600;
    let mins = (total_sec % 3600) / 60;
    let secs = total_sec % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Fallback for cuts with a current scorecard and no production verdict.
pub fn format_quality_badge(sc: Option<&vh_score::Scorecard>) -> Option<(&'static str, bool)> {
    let sc = sc.filter(|s| s.artifact_sha256.is_some() && s.total_score > 0)?;
    Some(if sc.ready_for_human_accept {
        ("Ready", true)
    } else {
        ("Needs work", false)
    })
}

/// Returns true only for regular, non-symlink image files within `MAX_POSTER_IMAGE_BYTES`.
pub fn is_safe_regular_image_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 {
        return false;
    }
    if meta.len() > MAX_POSTER_IMAGE_BYTES {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "webp"
            )
        })
}

fn is_safe_regular_video_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "mp4" | "mov"))
}

fn safe_confined_subdir(project_dir: &Path, segments: &[&str], create: bool) -> Option<PathBuf> {
    let canon_root = std::fs::canonicalize(project_dir).ok()?;
    let mut cur = canon_root.clone();
    for seg in segments {
        if seg.is_empty() || *seg == "." || *seg == ".." || seg.contains('/') || seg.contains('\\')
        {
            return None;
        }
        cur.push(seg);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return None;
                }
            }
            Err(_) if create => {
                std::fs::create_dir(&cur).ok()?;
                let meta = std::fs::symlink_metadata(&cur).ok()?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    let canon_dir = std::fs::canonicalize(&cur).ok()?;
    if !canon_dir.starts_with(&canon_root) {
        return None;
    }
    Some(canon_dir)
}

fn collect_sorted_images(dir: &Path, limit: usize) -> Vec<PathBuf> {
    let Ok(dir_meta) = std::fs::symlink_metadata(dir) else {
        return Vec::new();
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_safe_regular_image_file(p))
        .collect();
    paths.sort();
    paths.truncate(limit);
    paths
}

fn decode_poster_paths(paths: &[PathBuf]) -> (Vec<Arc<RenderImage>>, Option<(u32, u32)>) {
    use std::io::Read as _;
    let mut frames = Vec::new();
    let mut dims = None;
    for path in paths {
        if frames.len() >= MAX_POSTER_FRAMES {
            break;
        }
        if !is_safe_regular_image_file(path) {
            continue;
        }
        if let Ok(file) = std::fs::File::open(path) {
            let mut bytes = Vec::new();
            if file.take(MAX_POSTER_IMAGE_BYTES).read_to_end(&mut bytes).is_ok()
                && let Some((img, d)) = decode_image_bytes_bounded(&bytes, 480)
            {
                if dims.is_none() {
                    dims = Some(d);
                }
                frames.push(img);
            }
        }
    }
    (frames, dims)
}

fn find_newest_project_video(project_dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for rel in [&["deliverables"][..], &["work", "out"][..], &["inputs"][..]] {
        if rel == ["inputs"] && !candidates.is_empty() {
            break;
        }
        let Some(dir) = safe_confined_subdir(project_dir, rel, false) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if is_safe_regular_video_file(&path)
                && let Ok(meta) = std::fs::symlink_metadata(&path)
            {
                let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                candidates.push((mtime, path));
            }
        }
    }
    candidates.sort_by_key(|(mtime, _)| *mtime);
    candidates.pop().map(|(_, p)| p)
}

fn extract_poster_frames_bounded(
    project_dir: &Path,
    video_path: &Path,
    duration_ms: Option<u64>,
) -> Vec<PathBuf> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let gate = FFMPEG_POSTER_GATE.get_or_init(|| Mutex::new(()));
    let _guard = gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    #[cfg(test)]
    let cache = vh_core::compat::var_os("CLIPNIC_RENDER_DIR").and_then(|dir| {
        let slug = project_dir.file_name()?.to_str()?;
        safe_confined_subdir(Path::new(&dir), &["posters", slug], true)
    });
    #[cfg(not(test))]
    let cache = safe_confined_subdir(project_dir, &[".cache", "poster-frames"], true);
    let Some(cache_dir) = cache else {
        return Vec::new();
    };

    // Re-check cache once inside the extraction gate in case another task finished first.
    let existing = collect_sorted_images(&cache_dir, MAX_POSTER_FRAMES);
    if !existing.is_empty() {
        return existing;
    }

    let dur_sec = (duration_ms.unwrap_or(6_000) as f64 / 1000.0).max(0.5);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut written = Vec::new();

    for (idx, frac) in POSTER_SAMPLE_FRACTIONS.iter().enumerate() {
        if Instant::now() >= deadline {
            break;
        }
        let seek_sec = (dur_sec * frac).min((dur_sec - 0.1).max(0.0));
        let out_path = cache_dir.join(format!("frame-{:02}.jpg", idx + 1));
        if std::fs::symlink_metadata(&out_path)
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            continue;
        }
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-nostdin",
            "-y",
            "-loglevel",
            "error",
            "-ss",
            &format!("{seek_sec:.3}"),
            "-i",
        ])
        .arg(video_path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=480:270:force_original_aspect_ratio=increase,crop=480:270",
            "-q:v",
            "5",
        ])
        .arg(&out_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        let Ok(mut child) = vh_core::proc::spawn_media_child(&mut cmd) else {
            break;
        };

        if wait_for_poster(&mut child, deadline, vh_core::proc::kill_process_group_and_child) {
            if is_safe_regular_image_file(&out_path) {
                written.push(out_path);
            }
        } else if Instant::now() >= deadline {
            break;
        }
    }

    written
}

fn wait_for_poster(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
    terminate: impl FnOnce(&mut std::process::Child),
) -> bool {
    use std::time::{Duration, Instant};

    loop {
        match child.try_wait() {
            // try_wait has reaped the leader even when ffmpeg failed.
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() >= deadline => {
                terminate(child);
                let _ = child.wait();
                return false;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted && Instant::now() < deadline => {}
            Err(_) => return false,
        }
    }
}

fn load_project_poster_frames_bg(project_dir: &Path) -> ProjectPosterData {
    // 1. Check cached poster frames first (strictly confined, zero symlink traversal).
    let cached_paths = safe_confined_subdir(project_dir, &[".cache", "poster-frames"], false)
        .map_or_else(Vec::new, |dir| collect_sorted_images(&dir, MAX_POSTER_FRAMES));
    let (mut frames, mut dimensions) = decode_poster_paths(&cached_paths);

    // Prefer the actual video to a review sheet. Unit tests only decode on explicit renders.
    let newest = (!cfg!(test) || vh_core::compat::var_os("CLIPNIC_RENDER_DIR").is_some())
        .then(|| find_newest_project_video(project_dir))
        .flatten();
    let duration_ms = newest
        .as_deref()
        .and_then(|v| vh_media::probe_duration_ms(v).ok());
    if frames.is_empty()
        && let Some(video) = newest
    {
        let paths = extract_poster_frames_bounded(project_dir, &video, duration_ms);
        (frames, dimensions) = decode_poster_paths(&paths);
    }

    // Fallback to existing still/thumbnail images in standard project folders.
    if frames.is_empty() {
        let mut fallback_paths = Vec::new();
        for segs in [
            &["thumbnails", "art"][..],
            &["deliverables"][..],
            &["deliverables", "checks"][..],
            &["work"][..],
            &["reviews"][..],
            &["characters"][..],
            &["inputs"][..],
        ] {
            if fallback_paths.len() >= MAX_POSTER_FRAMES {
                break;
            }
            let remaining = MAX_POSTER_FRAMES - fallback_paths.len();
            if let Some(dir) = safe_confined_subdir(project_dir, segs, false) {
                fallback_paths.extend(collect_sorted_images(&dir, remaining));
            }
        }
        let (decoded, dims) = decode_poster_paths(&fallback_paths);
        frames = decoded;
        if dimensions.is_none() {
            dimensions = dims;
        }
    }

    ProjectPosterData {
        frames,
        duration_ms,
        dimensions,
    }
}

pub fn poster(app: &StudioApp, slug: &vh_core::ProjectSlug, w: f32, h: f32, p: Palette) -> Div {
    let key = PosterCacheKey::new(app.vault.root(), slug.as_str());
    let frame = poster_cache()
        .try_lock()
        .ok()
        .and_then(|cache| match cache.entries.get(&key) {
            Some(PosterLoadState::Ready(data)) => data.frames.first().cloned(),
            _ => None,
        });
    div()
        .flex_shrink_0()
        .w(px(w))
        .h(px(h))
        .rounded(px(if w <= 24. { RADIUS_CLIP } else { RADIUS }))
        .overflow_hidden()
        .bg(p.well)
        .flex()
        .items_center()
        .justify_center()
        .child(if let Some(f) = frame {
            app.media_image(f)
                .rounded(px(if w <= 24. { RADIUS_CLIP } else { RADIUS }))
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            icon_svg("icons/film.svg", ICON, p.text_secondary).into_any_element()
        })
}

fn pick_recording(cx: &mut Context<StudioApp>) {
    let rx = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Add recording".into()),
    });
    cx.spawn(async move |this, cx| {
        if let Ok(Ok(Some(paths))) = rx.await
            && let Some(first) = paths.first()
        {
            let _ = this.update(cx, |app, cx| {
                app.start_from_recording(first);
                cx.notify();
            });
        }
    })
    .detach();
}

fn render_start_box(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> impl IntoElement {
    div()
        .id("start-box")
        .w_full()
        .v_flex()
        .gap(px(GAP))
        .child(
            div()
                .mb(px(GAP))
                .text_size(px(TEXT_TITLE))
                .line_height(px(32.))
                .font_semibold()
                .child("What are we making?"),
        )
        .child(
            div()
                .id("start-box-card")
                .w_full()
                .group("home-drop")
                .min_h(px(164.))
                .p(px(20.))
                .v_flex()
                .justify_between()
                .bg(p.surface)
                .rounded(px(RADIUS_AREA))
                .border_1()
                .border_color(p.hairline_strong)
                .drag_over::<ExternalPaths>(move |style, _paths, _, _| {
                    style
                        .border_color(p.primary.opacity(0.6))
                        .bg(p.surface_hover)
                })
                .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _w, cx| {
                    this.drop_media(AttachmentTarget::Home, paths.paths(), cx);
                    cx.notify();
                }))
                .children(render_staged_attachment_chips(
                    app,
                    AttachmentTarget::Home,
                    "home",
                    p,
                    cx,
                ))
                .child(
                    Textarea::new(&app.start_input)
                        .appearance(false)
                        .ml(px(-10.))
                        .h(px(80.))
                        .on_paste(clipboard_paste_handler(cx.entity(), AttachmentTarget::Home)),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            subtle_button("add-recording", p)
                                .h(px(CONTROL_H))
                                .text_size(px(TEXT_BODY))
                                .on_click(cx.listener(|_, _, _, cx| pick_recording(cx)))
                                .child(icon_svg("icons/download.svg", ICON, p.text))
                                .child("Add recording"),
                        )
                        .child(
                            div()
                                .text_size(px(TEXT_META))
                                .text_color(p.primary)
                                .opacity(0.)
                                .group_drag_over::<ExternalPaths>("home-drop", |s| s.opacity(1.))
                                .child("Drop images to attach or a recording to start"),
                        )
                        .child(
                            primary_button("start-box-go", p)
                                .h(px(CONTROL_H))
                                .text_size(px(TEXT_BODY))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_start_box(window, cx);
                                }))
                                .child("Start")
                                .child(icon_svg("icons/chevron-right.svg", ICON, p.primary_fg)),
                        ),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(GAP_GROUP))
                .text_size(px(TEXT_META))
                .text_color(p.text_secondary)
                .child(super::model_picker::render(app, &super::model_picker::Target::Home, p, cx)),
        )
}

fn recent_menu(count: usize, p: Palette, cx: &mut Context<StudioApp>) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    Button::new("recent-actions")
        .ghost()
        .size(px(CONTROL_H))
        .text_color(p.text)
        .icon(icon_svg("icons/ellipsis.svg", ICON, p.text))
        .accessibility_label("Recent video actions")
        .tooltip("Recent video actions")
        .dropdown_menu(move |menu, _, _| {
            let refresh = weak.clone();
            let create = weak.clone();
            let archived = weak.clone();
            menu.item(PopupMenuItem::new(format!("Archived ({count})")).on_click(
                move |_, _, cx| {
                    let _ = archived.update(cx, |app, cx| {
                        app.sidebar.archive_open = true;
                        cx.notify();
                    });
                },
            ))
            .item(PopupMenuItem::new("Rescan").on_click(move |_, _, cx| {
                let _ = refresh.update(cx, |app, cx| {
                    invalidate_vault_cache(app.vault.root());
                    app.refresh_from_ledger();
                    cx.notify();
                });
            }))
            .item(
                PopupMenuItem::new("Empty project").on_click(move |_, _, cx| {
                    let _ = create.update(cx, |this, cx| {
                        this.create_new_project();
                        cx.notify();
                    });
                }),
            )
        })
}

pub fn render_projects_page(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let vault_root = app.vault.root().to_path_buf();

    // Queue asynchronous background loads for any project not yet cached.
    // ZERO disk I/O runs synchronously on the UI render thread.
    let mut to_spawn: Vec<(PosterCacheKey, PathBuf)> = Vec::new();
    let (snapshots, hovered_slug, scrub_ratios) = {
        let mut guard = poster_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut snaps = HashMap::with_capacity(app.projects.len());
        for proj in &app.projects {
            let key = PosterCacheKey::new(&vault_root, proj.slug.as_str());
            if let Some(state) = guard.entries.get(&key) {
                snaps.insert(proj.slug.as_str().to_owned(), state.clone());
            } else {
                guard.entries.insert(key.clone(), PosterLoadState::Loading);
                snaps.insert(proj.slug.as_str().to_owned(), PosterLoadState::Loading);
                to_spawn.push((key, app.vault.project_dir(&proj.slug)));
            }
        }
        (snaps, guard.hovered_slug.clone(), guard.scrub_ratios.clone())
    };

    for (key, project_dir) in to_spawn {
        cx.spawn(async move |this, cx| {
            let data = cx
                .background_executor()
                .spawn(async move { load_project_poster_frames_bg(&project_dir) })
                .await;
            store_poster_frames(key, data);
            let _ = this.update(cx, |_this, cx| {
                cx.notify();
            });
        })
        .detach();
    }

    let mut grid = div().v_flex().gap(px(28.0)).w_full();
    for chunk in app.projects.chunks(3) {
        let mut row = div().h_flex().gap(px(20.0)).w_full();
        for proj in chunk {
            let slug_str = proj.slug.as_str().to_owned();
            let slug_open_card = proj.slug.clone();
            let load_state = snapshots.get(&slug_str);
            let is_loading = matches!(load_state, Some(PosterLoadState::Loading));
            let poster = match load_state {
                Some(PosterLoadState::Ready(data)) => Some(data),
                _ => None,
            };

            let frame_count = poster.map_or(0, |d| d.frames.len());
            let is_hovered = hovered_slug.as_deref() == Some(slug_str.as_str());
            let ratio = if is_hovered {
                scrub_ratios.get(&slug_str).copied().unwrap_or(0.0)
            } else {
                0.0
            };
            let active_idx = scrub_frame_index(ratio, frame_count);
            let active_frame = active_idx
                .and_then(|idx| poster.and_then(|d| d.frames.get(idx)))
                .cloned();

            let info = poster.and_then(|d| {
                d.duration_ms
                    .filter(|ms| *ms > 0)
                    .map(|ms| format!("Preview {}", format_poster_duration(ms)))
                    .or_else(|| d.dimensions.and_then(|(w, h)| format_aspect_ratio(w, h)))
            });
            let stage = match proj.stage {
                vh_core::LifecycleStage::Draft => "Draft",
                vh_core::LifecycleStage::TechnicalCheck => "Checking",
                vh_core::LifecycleStage::EditorialReview | vh_core::LifecycleStage::Submitted => {
                    "In review"
                }
                vh_core::LifecycleStage::HumanAccepted => "Approved",
                vh_core::LifecycleStage::Live => "Published",
                _ => "Video",
            };
            let meta = info.map_or_else(
                || {
                    if is_loading {
                        "Loading".to_owned()
                    } else {
                        "No video yet".to_owned()
                    }
                },
                |i| format!("{stage} · {i}"),
            );
            let slug_hover = slug_str.clone();
            let slug_move = slug_str.clone();
            let slug_bounds = slug_str.clone();

            row = row.child(
                project_actions::bind(
                    div().id(SharedString::from(format!("proj-card-{slug_str}"))),
                    &proj.slug, true, cx,
                )
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus(move |s| s.bg(p.surface_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        crate::places::open_video(this, &slug_open_card, false);
                        cx.notify();
                    }))
                    // Full-bleed 16:9 poster viewport with 6-frame hover scrub
                    .child(
                        div()
                            .id(SharedString::from(format!("proj-poster-{slug_str}")))
                            .w_full()
                            .aspect_ratio(16. / 9.)
                            .relative()
                            .overflow_hidden()
                            .rounded(px(RADIUS))
                            .bg(p.surface)
                            .on_hover(cx.listener(move |_this, hovered: &bool, _w, cx| {
                                let changed = {
                                    let mut guard = poster_cache()
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    if *hovered {
                                        let prev = guard.hovered_slug.as_deref()
                                            == Some(slug_hover.as_str());
                                        guard.hovered_slug = Some(slug_hover.clone());
                                        !prev
                                    } else if guard.hovered_slug.as_deref()
                                        == Some(slug_hover.as_str())
                                    {
                                        guard.hovered_slug = None;
                                        true
                                    } else {
                                        false
                                    }
                                };
                                if changed {
                                    cx.notify();
                                }
                            }))
                            .on_mouse_move(cx.listener(
                                move |_this, ev: &MouseMoveEvent, _w, cx| {
                                    if frame_count <= 1 {
                                        return;
                                    }
                                    let should_notify = {
                                        let mut guard = poster_cache()
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                        let Some(&(origin_x, width)) =
                                            guard.card_x_bounds.get(&slug_move)
                                        else {
                                            return;
                                        };
                                        let new_ratio = normalized_scrub_ratio(
                                            f32::from(ev.position.x),
                                            origin_x,
                                            width,
                                        );
                                        let prev_ratio = guard
                                            .scrub_ratios
                                            .get(&slug_move)
                                            .copied()
                                            .unwrap_or(-1.0);
                                        let prev_idx = scrub_frame_index(prev_ratio, frame_count);
                                        let next_idx = scrub_frame_index(new_ratio, frame_count);
                                        let hover_changed = guard.hovered_slug.as_deref()
                                            != Some(slug_move.as_str());
                                        guard.hovered_slug = Some(slug_move.clone());
                                        guard.scrub_ratios.insert(slug_move.clone(), new_ratio);
                                        hover_changed || prev_idx != next_idx
                                    };
                                    if should_notify {
                                        cx.notify();
                                    }
                                },
                            ))
                            .child(if let Some(frame) = active_frame {
                                app.media_image(frame)
                                    .rounded(px(RADIUS))
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element()
                            } else {
                                // Calm dark graphite film-slate placeholder (zero SVG clipart)
                                div()
                                    .size_full()
                                    .v_flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.0))
                                    .child(icon_svg("icons/film.svg", 22.0, p.text_secondary))
                                    .when(!is_loading, |el| {
                                        el.child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(p.text_secondary)
                                                .child("No video yet"),
                                        )
                                    })
                                    .into_any_element()
                            })
                            // Invisible bounds tracker for normalized horizontal hover scrub
                            .child(
                                canvas(
                                    move |bounds, _w, _cx| {
                                        record_card_x_bounds(
                                            &slug_bounds,
                                            f32::from(bounds.origin.x),
                                            f32::from(bounds.size.width),
                                        );
                                    },
                                    |_, (), _w, _cx| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(GAP))
                            .mt(px(4.))
                            .child(
                                project_actions::title(
                                    app, &proj.slug, true, &proj.title,
                                    div().truncate().font_medium()
                                        .text_size(px(TEXT_BODY)).child(proj.title.clone()),
                                    cx,
                                ),
                            )
                            .child(project_actions::controls(app, &proj.slug, true, p, cx))
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_META))
                            .text_color(p.text_secondary)
                            .child(meta),
                    ),
            );
        }
        // Keep trailing partial rows aligned to the 3-column grid.
        for _ in chunk.len()..3 {
            row = row.child(div().flex_1().min_w_0());
        }
        grid = grid.child(row);
    }

    let content = div()
        .w_full()
        .max_w(px(1008.))
        .mx_auto()
        .px(px(GAP_SECTION))
        .pt(px(64.))
        .v_flex()
        .child(render_start_box(app, p, cx))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .mt(px(40.))
                .mb(px(12.))
                .child(
                    div()
                        .text_size(px(TEXT_BODY))
                        .font_semibold()
                        .child("Recent videos"),
                )
                .child(recent_menu(app.sidebar.archived.len(), p, cx)),
        )
        .child(if app.projects.is_empty() {
            div()
                .text_color(p.text_secondary)
                .child("Your videos will appear here")
        } else {
            grid
        });
    scrollable_pane("projects-main-scroll", content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[::core::prelude::v1::test]
    fn council_failed_poster_is_reaped() {
        use std::time::{Duration, Instant};
        let mut child = std::process::Command::new("false").spawn().unwrap();
        let mut signaled = false;
        let success = super::wait_for_poster(&mut child, Instant::now() + Duration::from_secs(3), |_| {
            signaled = true;
        });
        assert!(!success);
        assert!(!signaled, "signaled reaped poster child");
    }

    #[::core::prelude::v1::test]
    fn scrub_frame_index_maps_zero_one_and_six_frames() {
        assert_eq!(scrub_frame_index(0.5, 0), None);
        assert_eq!(scrub_frame_index(0.0, 1), Some(0));
        assert_eq!(scrub_frame_index(0.95, 1), Some(0));

        assert_eq!(scrub_frame_index(-0.2, 6), Some(0));
        assert_eq!(scrub_frame_index(0.0, 6), Some(0));
        assert_eq!(scrub_frame_index(0.20, 6), Some(1));
        assert_eq!(scrub_frame_index(0.50, 6), Some(3));
        assert_eq!(scrub_frame_index(0.84, 6), Some(5));
        assert_eq!(scrub_frame_index(1.0, 6), Some(5));
        assert_eq!(scrub_frame_index(2.5, 6), Some(5));
        assert_eq!(scrub_frame_index(f32::NAN, 6), Some(0));
    }

    #[::core::prelude::v1::test]
    fn normalized_scrub_ratio_clamps_and_handles_zero_width() {
        assert!((normalized_scrub_ratio(150.0, 100.0, 200.0) - 0.25).abs() < 1e-6);
        assert!((normalized_scrub_ratio(50.0, 100.0, 200.0) - 0.0).abs() < 1e-6);
        assert!((normalized_scrub_ratio(400.0, 100.0, 200.0) - 1.0).abs() < 1e-6);
        assert!((normalized_scrub_ratio(150.0, 100.0, 0.0) - 0.0).abs() < 1e-6);
    }

    #[::core::prelude::v1::test]
    fn format_aspect_ratio_standard_and_custom() {
        assert_eq!(format_aspect_ratio(1920, 1080).as_deref(), Some("16:9"));
        assert_eq!(format_aspect_ratio(3840, 2160).as_deref(), Some("16:9"));
        assert_eq!(format_aspect_ratio(1080, 1920).as_deref(), Some("9:16"));
        assert_eq!(format_aspect_ratio(1080, 1080).as_deref(), Some("1:1"));
        assert_eq!(format_aspect_ratio(1440, 1080).as_deref(), Some("4:3"));
        assert_eq!(format_aspect_ratio(0, 1080), None);
    }

    #[::core::prelude::v1::test]
    fn format_poster_duration_minutes_and_hours() {
        assert_eq!(format_poster_duration(11_000), "0:11");
        assert_eq!(format_poster_duration(65_000), "1:05");
        assert_eq!(format_poster_duration(3_661_000), "1:01:01");
    }

    #[::core::prelude::v1::test]
    fn quality_badge_says_nothing_before_a_cut_then_plain_words() {
        let card = |sha: bool, score: u8, ready: bool| vh_score::Scorecard {
            project_slug: vh_core::ProjectSlug::parse("p").expect("slug"),
            artifact_sha256: sha.then(|| vh_core::ArtifactHash::from_bytes([7; 32])),
            total_score: score,
            max_score: 100,
            grade: vh_score::Scorecard::grade_for(score).to_owned(),
            ready_for_human_accept: ready,
            measured_lufs: None,
            measured_resolution: None,
            critic_verdict: None,
            dimensions: Vec::new(),
            evaluated_at: String::new(),
        };
        assert_eq!(format_quality_badge(None), None);
        // A project with no cut gets a low score from the missing file: show nothing.
        assert_eq!(format_quality_badge(Some(&card(false, 31, false))), None);
        assert_eq!(
            format_quality_badge(Some(&card(true, 64, false))),
            Some(("Needs work", false))
        );
        assert_eq!(
            format_quality_badge(Some(&card(true, 92, true))),
            Some(("Ready", true))
        );
    }

    #[::core::prelude::v1::test]
    fn cache_key_separates_vault_roots_and_normalizes_slug() {
        let a = PosterCacheKey::new(Path::new("/tmp/vault-a"), "Hello-Clipnic ");
        let b = PosterCacheKey::new(Path::new("/tmp/vault-b"), "hello-clipnic");
        let a2 = PosterCacheKey::new(Path::new("/tmp/vault-a"), "hello-clipnic");
        assert_ne!(a, b);
        assert_eq!(a, a2);
    }

    #[cfg(unix)]
    #[::core::prelude::v1::test]
    fn regular_image_check_rejects_symlinks_and_non_images() {
        let dir = tempfile::tempdir().unwrap();
        let real_jpg = dir.path().join("frame-01.jpg");
        std::fs::write(&real_jpg, b"fake-jpeg-bytes").unwrap();
        assert!(is_safe_regular_image_file(&real_jpg));

        let txt_file = dir.path().join("notes.txt");
        std::fs::write(&txt_file, b"hello").unwrap();
        assert!(!is_safe_regular_image_file(&txt_file));

        let link_jpg = dir.path().join("link-01.jpg");
        std::os::unix::fs::symlink(&real_jpg, &link_jpg).unwrap();
        assert!(!is_safe_regular_image_file(&link_jpg));
    }

    #[::core::prelude::v1::test]
    fn find_newest_project_video_ignores_non_videos_and_finds_mp4() {
        let dir = tempfile::tempdir().unwrap();
        let deliv = dir.path().join("deliverables");
        std::fs::create_dir_all(&deliv).unwrap();
        assert_eq!(find_newest_project_video(dir.path()), None);

        let notes = deliv.join("PACKAGING.md");
        std::fs::write(&notes, b"# pack").unwrap();
        assert_eq!(find_newest_project_video(dir.path()), None);

        let mp4 = deliv.join("master.mp4");
        std::fs::write(&mp4, b"fake-mp4").unwrap();
        assert_eq!(find_newest_project_video(dir.path()), Some(mp4));
    }

    #[cfg(target_os = "linux")]
    #[::core::prelude::v1::test]
    fn poster_frame_ffmpeg_dies_with_parent() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::Command;
        use std::time::{Duration, Instant};

        const FIXTURE_ENV: &str = "CLIPNIC_POSTER_CRASH_FIXTURE";
        if let Some(root) = std::env::var_os(FIXTURE_ENV) {
            let root = Path::new(&root);
            let _ = extract_poster_frames_bounded(
                &root.join("proj"),
                &root.join("input.mp4"),
                Some(6_000),
            );
            std::thread::sleep(Duration::from_secs(10));
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("proj")).unwrap();
        fs::create_dir_all(root.join("render")).unwrap();
        fs::write(root.join("input.mp4"), b"fixture").unwrap();
        let script = root.join("ffmpeg");
        fs::write(
            &script,
            "#!/bin/sh\necho \"$$\" > \"$CLIPNIC_POSTER_CRASH_FIXTURE/ffmpeg.pid\"\nexec /bin/sleep 10\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

        let mut parent = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(FIXTURE_ENV, root)
            .env("CLIPNIC_RENDER_DIR", root.join("render"))
            .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .spawn()
            .unwrap();

        let ready = Instant::now();
        let ffmpeg_pid: Option<u32> = loop {
            if let Ok(raw) = fs::read_to_string(root.join("ffmpeg.pid"))
                && let Ok(pid) = raw.trim().parse()
            {
                break Some(pid);
            }
            if ready.elapsed() > Duration::from_secs(5) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let kill_at = Instant::now();
        parent.kill().unwrap();
        parent.wait().unwrap();
        let ffmpeg_pid = ffmpeg_pid.expect("poster extraction fixture never started ffmpeg");

        let running = |pid: u32| {
            fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
        };
        while kill_at.elapsed() < Duration::from_secs(1) && running(ffmpeg_pid) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let survived = running(ffmpeg_pid);
        if survived {
            let _ = Command::new("/bin/kill")
                .args(["-9", &ffmpeg_pid.to_string()])
                .status();
        }
        assert!(
            !survived,
            "poster-frame ffmpeg {ffmpeg_pid} survived SIGKILL of parent"
        );
    }
}
