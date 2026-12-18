//! Shared Home v1.0 visual craft primitives for Clipnic v7.
//! Pure-neutral dark graphite + WCAG 2.2 AA light palette, zero neon boxes,
//! borderless resting inline triggers, animated Lucide/`AnimateIcons` `VideoIcon`
//! brand mark, and real specialist portrait avatars.

use crate::assets::icon_svg;
use crate::jobs::decode_png_to_render_image;
use crate::state::StudioApp;
use crate::theme::{Palette, specialist_accent_color};
use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use vh_core::AgentId;

const MAX_PORTRAIT_THUMB_CACHE: usize = 64;
const MAX_PORTRAIT_THUMB_BYTES: u64 = 256 * 1024;

type PortraitThumbCache = HashMap<PathBuf, Option<Arc<RenderImage>>>;

fn portrait_thumb_cache() -> &'static Mutex<PortraitThumbCache> {
    static CACHE: OnceLock<Mutex<PortraitThumbCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn canonical_vault_root_cached(vault_root: &Path) -> Option<PathBuf> {
    static CANON_ROOTS: OnceLock<Mutex<HashMap<PathBuf, Option<PathBuf>>>> = OnceLock::new();
    let map = CANON_ROOTS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map.lock()
        && let Some(cached) = guard.get(vault_root)
    {
        return cached.clone();
    }
    let canon = std::fs::canonicalize(vault_root).ok();
    if let Ok(mut guard) = map.lock() {
        if guard.len() >= 8 {
            guard.clear();
        }
        guard.insert(vault_root.to_path_buf(), canon.clone());
    }
    canon
}

pub(crate) fn canonical_portrait_slug(raw: &str) -> String {
    let norm = raw.trim().to_ascii_lowercase().replace('_', "-");
    match norm.as_str() {
        "color" | "colorist" | "colourist" => "colour".to_owned(),
        _ => norm,
    }
}

pub(crate) fn is_safe_portrait_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && !slug.starts_with('.')
        && !slug.starts_with('-')
        && !slug.contains("..")
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn read_bounded_portrait_thumb_bytes(vault_root: &Path, full_path: &Path) -> Option<Vec<u8>> {
    let canon_root = canonical_vault_root_cached(vault_root)?;
    let meta = std::fs::symlink_metadata(full_path).ok()?;
    if meta.file_type().is_symlink()
        || !meta.file_type().is_file()
        || meta.len() > MAX_PORTRAIT_THUMB_BYTES
    {
        return None;
    }
    let canon_file = std::fs::canonicalize(full_path).ok()?;
    if !canon_file.starts_with(&canon_root) {
        return None;
    }
    let file = std::fs::File::open(&canon_file).ok()?;
    let mut limited = file.take(MAX_PORTRAIT_THUMB_BYTES + 1);
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    limited.read_to_end(&mut bytes).ok()?;
    if (bytes.len() as u64) > MAX_PORTRAIT_THUMB_BYTES {
        return None;
    }
    Some(bytes)
}

fn load_cached_portrait_thumb(vault_root: &Path, path: &Path) -> Option<Arc<RenderImage>> {
    if let Ok(guard) = portrait_thumb_cache().lock()
        && let Some(cached) = guard.get(path)
    {
        return cached.clone();
    }
    let decoded = read_bounded_portrait_thumb_bytes(vault_root, path)
        .and_then(|bytes| decode_png_to_render_image(&bytes));
    if let Ok(mut guard) = portrait_thumb_cache().lock() {
        if guard.len() >= MAX_PORTRAIT_THUMB_CACHE {
            guard.clear();
        }
        guard.insert(path.to_path_buf(), decoded.clone());
    }
    decoded
}

/// Resolves a specialist portrait immediately on Frame 1 across every route (Sidebar, Brain & Team,
/// Design Craft, Chat), checking `app.portrait_for` first and falling back to a bounded, non-symlink,
/// vault-confined cached read of pre-sized `AI Team/Portraits/thumbs/<slug>.png` (<= 256 KiB).
pub(crate) fn resolve_cached_specialist_portrait(
    app: &StudioApp,
    agent_id: &AgentId,
) -> Option<Arc<RenderImage>> {
    if let Some(img) = app.portrait_for(agent_id) {
        return Some(img);
    }

    let canonical = canonical_portrait_slug(agent_id.as_str());
    if canonical != agent_id.as_str()
        && let Some(img) = app.portrait_for(&AgentId::new(canonical.clone()))
    {
        return Some(img);
    }

    let mut slugs = Vec::with_capacity(4);
    if is_safe_portrait_slug(&canonical) {
        slugs.push(canonical.clone());
    }

    let matched_role = app.role_by_id(agent_id).or_else(|| {
        app.ai_roles.iter().find(|r| {
            r.id.eq_ignore_ascii_case(&canonical)
                || r.name.eq_ignore_ascii_case(agent_id.as_str())
                || r.role_dir.eq_ignore_ascii_case(agent_id.as_str())
                || normalize_us_english(&r.role).eq_ignore_ascii_case(agent_id.as_str())
        })
    });

    if let Some(role) = matched_role {
        let role_slug = canonical_portrait_slug(&role.id);
        if is_safe_portrait_slug(&role_slug) && !slugs.contains(&role_slug) {
            slugs.push(role_slug);
        }
        if let Some(ref pp) = role.portrait_path
            && let Some(stem) = pp.file_stem().and_then(|s| s.to_str())
        {
            let stem_slug = canonical_portrait_slug(stem);
            if is_safe_portrait_slug(&stem_slug) && !slugs.contains(&stem_slug) {
                slugs.push(stem_slug);
            }
        }
    }

    let vault_root = app.vault.root();
    let thumbs_dir = vault_root.join("AI Team").join("Portraits").join("thumbs");
    for slug in &slugs {
        let thumb_path = thumbs_dir.join(format!("{slug}.png"));
        if let Some(img) = load_cached_portrait_thumb(vault_root, &thumb_path) {
            return Some(img);
        }
    }

    None
}

/// Keyframe camera-pan tilt curve from `AnimateIcons` `VideoIcon` (Avijit Dey, MIT):
/// `rotate: [0, -6, -6, 2.5, 0]` deg at `times: [0, 0.32, 0.50, 0.80, 1.0]` with easeInOut.
pub fn video_icon_pan_degrees(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let ease_in_out = |u: f32| 0.5 - 0.5 * (PI * u.clamp(0.0, 1.0)).cos();
    let lerp = |a: f32, b: f32, u: f32| a + (b - a) * ease_in_out(u);
    if t <= 0.32 {
        lerp(0.0, -6.0, t / 0.32)
    } else if t <= 0.50 {
        -6.0
    } else if t <= 0.80 {
        lerp(-6.0, 2.5, (t - 0.50) / 0.30)
    } else {
        lerp(2.5, 0.0, (t - 0.80) / 0.20)
    }
}

/// `AnimateIcons` / Lucide `VideoIcon` studio mark with exact 750ms hover pan tilt
/// (`rotate: [0, -6, -6, 2.5, 0]` deg, honoring `reduce_motion`).
pub fn video_brand_mark(
    key_prefix: &'static str,
    size_px: f32,
    hovered: bool,
    interacted: bool,
    reduce_motion: bool,
    p: Palette,
) -> AnyElement {
    let color = if hovered {
        p.text
    } else {
        p.text.opacity(0.88)
    };
    let base_svg = move || {
        svg()
            .path("icons/video-brand.svg")
            .size(px(size_px))
            .text_color(color)
            .flex_shrink_0()
    };

    if hovered && interacted && !reduce_motion {
        let anim_key = format!("{key_prefix}-video-pan");
        base_svg()
            .with_animation(
                SharedString::from(anim_key),
                Animation::new(Duration::from_millis(750)),
                move |el, delta| {
                    let deg = video_icon_pan_degrees(delta);
                    el.with_transformation(Transformation::rotate(radians(deg.to_radians())))
                },
            )
            .into_any_element()
    } else {
        base_svg().into_any_element()
    }
}

/// Circular specialist portrait backed by `studio-vault/AI Team/Portraits/thumbs/*.png`,
/// falling back cleanly to a subtle neutral monogram while portraits decode.
pub fn specialist_avatar(app: &StudioApp, agent_id: &AgentId, size_px: f32, p: Palette) -> Div {
    let accent = specialist_accent_color(agent_id, app.is_dark);
    let initial = app
        .role_by_id(agent_id)
        .map_or_else(
            || agent_id.as_str().chars().next().unwrap_or('S'),
            |r| r.name.chars().next().unwrap_or('S'),
        )
        .to_ascii_uppercase()
        .to_string();

    if let Some(portrait) = resolve_cached_specialist_portrait(app, agent_id) {
        div()
            .size(px(size_px))
            .rounded_full()
            .overflow_hidden()
            .flex_shrink_0()
            .border_1()
            .border_color(p.hairline_strong)
            .bg(p.surface_elevated)
            .child(
                app.media_image(portrait)
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover),
            )
    } else {
        div()
            .size(px(size_px))
            .rounded_full()
            .flex_shrink_0()
            .bg(accent.opacity(0.16))
            .border_1()
            .border_color(accent.opacity(0.38))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((size_px * 0.45).max(9.0)))
            .font_semibold()
            .text_color(accent)
            .child(initial)
    }
}

/// Borderless resting inline trigger (no outline, no background until hover/open).
pub fn borderless_trigger(id: impl Into<ElementId>, active: bool, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_1().border_color(p.text_secondary))
        .h_flex()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(4.5))
        .rounded(px(8.0))
        .cursor_pointer()
        .bg(if active {
            p.surface_active
        } else {
            transparent_black()
        })
        .text_color(if active { p.text } else { p.text_secondary })
        .hover(move |s| {
            s.bg(if active {
                p.surface_active
            } else {
                p.surface_hover
            })
            .text_color(p.text)
        })
}

/// Elevated 18px rounded popover surface with click-through protection.
pub fn popover_shell(id: impl Into<ElementId>, width_px: f32, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .w(px(width_px))
        .occlude()
        .rounded(px(18.0))
        .bg(p.surface_elevated)
        .border_1()
        .border_color(p.hairline_strong)
        .shadow_lg()
        .p(px(8.0))
}

/// Calm neutral card surface matching Home v1.0.
pub fn card_surface(p: Palette) -> Div {
    div()
        .rounded(px(14.0))
        .bg(p.surface)
        .border_1()
        .border_color(p.hairline)
}

/// Quiet neutral status pill with a single 6px semantic indicator dot.
/// Borderless at rest (Home v1.0 discipline): subtle surface fill, zero resting outline.
pub fn quiet_dot_badge(label: impl Into<SharedString>, dot: Hsla, p: Palette) -> Div {
    let is_dark = p.canvas.l < 0.5;
    let fill_bg: Hsla = if is_dark {
        rgb(0x1a_1a1e).into()
    } else {
        p.surface_elevated
    };
    div()
        .h_flex()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded_full()
        .bg(fill_bg)
        .child(div().size(px(6.0)).rounded_full().bg(dot).flex_shrink_0())
        .child(
            div()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child(label.into()),
        )
}

/// Home v1.0 borderless-at-rest filter/tab/quick-action pill.
/// Transparent or subtle neutral fill at rest with zero resting border, soft white-alpha hover,
/// and crisp border + active surface fill strictly when active.
pub fn borderless_pill(id: impl Into<ElementId>, active: bool, p: Palette) -> Stateful<Div> {
    let is_dark = p.canvas.l < 0.5;
    let hover_bg: Hsla = if is_dark {
        rgba(0xff_ffff12).into()
    } else {
        p.surface_hover
    };
    let active_bg: Hsla = if is_dark {
        rgb(0x1e_1e24).into()
    } else {
        p.surface_active
    };
    let active_border: Hsla = if is_dark {
        rgba(0xff_ffff28).into()
    } else {
        p.hairline_strong
    };
    div()
        .id(id)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_1().border_color(p.text_secondary))
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .gap(px(5.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .text_size(px(12.0))
        .when(active, |el| {
            el.bg(active_bg)
                .border_1()
                .border_color(active_border)
                .font_medium()
                .text_color(p.text)
        })
        .when(!active, |el| {
            el.bg(transparent_black())
                .text_color(p.text_secondary)
                .hover(move |s| s.bg(hover_bg).text_color(p.text))
        })
}

/// Quiet borderless metadata chip for static non-interactive labels (roles, tags, specs).
pub fn quiet_meta_chip(label: impl Into<SharedString>, p: Palette) -> Div {
    let is_dark = p.canvas.l < 0.5;
    let chip_bg: Hsla = if is_dark {
        rgba(0xff_ffff0c).into()
    } else {
        p.surface_subtle
    };
    div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(7.0))
        .py(px(2.5))
        .rounded(px(6.0))
        .bg(chip_bg)
        .text_size(px(11.0))
        .text_color(p.text_muted)
        .child(label.into())
}

/// 38x22px pill toggle switch matching the Export modal toggle (green track + crisp white knob
/// when ON, neutral graphite track + light knob when OFF) with `Role::Switch` semantics.
pub fn monochrome_toggle(id: impl Into<ElementId>, on: bool, p: Palette) -> Stateful<Div> {
    let is_dark = p.canvas.l < 0.5;
    let track_bg: Hsla = if on {
        p.dot_green
    } else if is_dark {
        rgb(0x46_4650).into()
    } else {
        p.hairline_strong
    };
    let knob_bg: Hsla = if on {
        rgb(0xff_ffff).into()
    } else if is_dark {
        rgb(0xd4_d4dc).into()
    } else {
        p.surface_elevated
    };
    div()
        .id(id)
        .role(Role::Switch)
        .aria_toggled(on.into())
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_1().border_color(p.text_secondary))
        .w(px(38.0))
        .h(px(22.0))
        .rounded_full()
        .p(px(3.0))
        .flex()
        .items_center()
        .when(on, Styled::justify_end)
        .when(!on, Styled::justify_start)
        .flex_shrink_0()
        .cursor_pointer()
        .bg(track_bg)
        .hover(|s| s.opacity(0.92))
        .child(div().size(px(16.0)).rounded_full().bg(knob_bg))
}

/// Binds both mouse click and keyboard `Enter`/`Space` activation to a focusable control.
/// Calls `window.prevent_default()` on activation keydown so GPUI's built-in keyup click
/// fallback cannot double-fire toggles on physical keyboards.
pub fn on_activate<F>(el: Stateful<Div>, cx: &mut Context<StudioApp>, action: F) -> Stateful<Div>
where
    F: Fn(&mut StudioApp, &mut Window, &mut Context<StudioApp>) + 'static,
{
    let action = Arc::new(action);
    let click_action = Arc::clone(&action);
    el.on_click(cx.listener(move |this, _, window, cx| {
        click_action(this, window, cx);
    }))
    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
        if !ev.keystroke.modifiers.control
            && !ev.keystroke.modifiers.alt
            && !ev.keystroke.modifiers.platform
            && matches!(ev.keystroke.key.as_str(), "enter" | "space" | " ")
        {
            window.prevent_default();
            cx.stop_propagation();
            action(this, window, cx);
        }
    }))
}

/// Refined inline code pill style for Markdown (`px(4.0)` / `py(1.0)`, `#1C1C20` fill, `5px` radius)
/// so stacked lines with inline code chips never collide and parenthesized spans have crisp spacing.
pub fn studio_inline_code_style(p: Palette) -> StyleRefinement {
    let is_dark = p.canvas.l < 0.5;
    let code_bg: Hsla = if is_dark {
        rgb(0x1c_1c20).into()
    } else {
        p.surface_hover
    };
    StyleRefinement::default()
        .px(px(4.0))
        .py(px(1.0))
        .rounded(px(5.0))
        .bg(code_bg)
        .text_size(px(12.0))
}

/// Standardizes display copy from British to US English spelling (`Favorite`, `Colorist`, `License`)
/// without mutating underlying core types or vault source files.
pub fn normalize_us_english(text: &str) -> String {
    text.replace("Favourite", "Favorite")
        .replace("favourite", "favorite")
        .replace("Colourist", "Colorist")
        .replace("colourist", "colorist")
        .replace("Licence", "License")
        .replace("licence", "license")
}

/// Subtle tonal action button (neutral graphite at rest, clean hover).
pub fn subtle_button(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_1().border_color(p.text_secondary))
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .gap(px(6.0))
        .px(px(11.0))
        .py(px(6.0))
        .rounded(px(9.0))
        .bg(p.surface_elevated)
        .border_1()
        .border_color(p.hairline_strong)
        .text_size(px(12.5))
        .text_color(p.text)
        .cursor_pointer()
        .hover(move |s| s.bg(p.surface_hover))
}

/// Crisp high-contrast primary button (`#F4F4F6` on dark, `#14171C` on light).
pub fn primary_button(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_1().border_color(p.text_secondary))
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(9.0))
        .bg(p.primary)
        .text_size(px(12.5))
        .font_medium()
        .text_color(p.primary_fg)
        .cursor_pointer()
        .hover(|s| s.opacity(0.90))
}

/// Home v1.0 clip-free scrollable pane wrapper: outer `.flex_1().min_h_0().w_full().overflow_hidden()`
/// column containing an inner `.overflow_y_scrollbar().id(...)` viewport with `24px` bottom
/// breathing room so bottom cards, headings, and buttons are never razor-sliced at the viewport edge.
pub fn scrollable_pane(id: impl Into<ElementId>, content: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .v_flex()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .id(id)
                .child(div().w_full().pb(px(24.0)).child(content)),
        )
}

/// Strictly validates that an external URL uses `https://`, has a valid non-empty host,
/// and contains no whitespace, control characters, or userinfo spoofing (`@`).
pub fn validate_external_https_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err("Only https:// links are allowed".to_owned());
    };
    if trimmed.len() > 2048 {
        return Err("URL exceeds maximum length".to_owned());
    }
    if trimmed.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '<' | '>' | '"' | '\'' | '`' | '\\')
    }) {
        return Err("URL contains invalid characters".to_owned());
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains("..") {
        return Err("URL host is invalid".to_owned());
    }
    let (host, port_opt) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if let Some(port) = port_opt
        && !port.parse::<u16>().is_ok_and(|p| p > 0)
    {
        return Err("URL port is invalid".to_owned());
    }
    if host.is_empty()
        || !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
    {
        return Err("URL hostname is invalid".to_owned());
    }
    Ok(trimmed.to_owned())
}

/// Builds the platform browser-opener program and argument vector for a validated `https://` URL.
/// Option-injection safety is guaranteed by `validate_external_https_url` enforcing a literal
/// `https://` prefix.
pub fn build_external_url_open_argv(safe_url: &str) -> (&'static str, Vec<String>) {
    #[cfg(target_os = "macos")]
    {
        ("open", vec![safe_url.to_owned()])
    }
    #[cfg(not(target_os = "macos"))]
    {
        ("xdg-open", vec![safe_url.to_owned()])
    }
}

/// Opens a validated `https://` URL in the default browser via `xdg-open` (Linux) or `open`
/// (macOS) with detached null stdio and background child reaping so no zombie process lingers.
pub fn open_external_https_url(raw: &str) -> Result<(), String> {
    let safe_url = validate_external_https_url(raw)?;
    let (program, args) = build_external_url_open_argv(&safe_url);
    let mut cmd = std::process::Command::new(program);
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to open link: {err}"))?;
    let _ = std::thread::Builder::new()
        .name("vhp-url-reaper".to_owned())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

pub fn composer_send_button(id: impl Into<ElementId>, enabled: bool, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(30.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .bg(if enabled { p.primary } else { p.surface_active })
        .when(enabled, |el| el.cursor_pointer().hover(|s| s.opacity(0.88)))
        .child(icon_svg(
            "icons/arrow-up.svg",
            14.0,
            if enabled { p.primary_fg } else { p.text_muted },
        ))
}

pub fn composer_stop_button(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(30.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .cursor_pointer()
        .bg(p.surface_active)
        .border_1()
        .border_color(p.hairline_strong)
        .hover(move |s| s.bg(p.surface_hover))
        .child(div().size(px(9.0)).rounded(px(2.0)).bg(p.text))
}

/// Small text control beside Stop that reports how the live run is doing without stopping it.
pub fn composer_status_button(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.0))
        .px(px(10.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .cursor_pointer()
        .text_size(px(11.5))
        .font_medium()
        .text_color(p.text_secondary)
        .border_1()
        .border_color(p.hairline_strong)
        .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
        .child("Status")
}

/// Computes smooth auto-growing composer textarea height (`46px`..`240px`)
/// from explicit newlines and soft-wrapped line lengths for a given column width.
pub fn composer_textarea_height_for_width(text: &str, chars_per_line: usize) -> f32 {
    let cpl = chars_per_line.max(20);
    let visual_lines: usize = if text.is_empty() {
        1
    } else {
        text.split('\n')
            .map(|line| line.chars().count().max(1).div_ceil(cpl))
            .sum::<usize>()
            .max(1)
    };
    ((visual_lines as f32) * 21.0 + 20.0).clamp(46.0, 240.0)
}

/// Auto-grow height estimate for `Textarea` inside the concentric capsule composer.
pub fn composer_textarea_height(text: &str) -> f32 {
    composer_textarea_height_for_width(text, 72)
}

pub fn popover_anim() -> Animation {
    Animation::new(Duration::from_millis(140)).with_easing(ease_out_cubic)
}

/// Strips optional leading YAML frontmatter (`---\n...\n---\n`) from vault markdown docs.
pub fn strip_yaml_frontmatter(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n");
    if let Some(rest) = normalized.strip_prefix("---\n")
        && let Some(end_idx) = rest.find("\n---\n")
    {
        return rest[end_idx + 5..].trim().to_owned();
    }
    normalized.trim().to_owned()
}

/// Strips a single leading `# Heading` line (after frontmatter) when the enclosing view already
/// renders that document's title as the primary typographic anchor.
pub fn strip_leading_h1(raw: &str) -> String {
    let cleaned = strip_yaml_frontmatter(raw);
    if let Some(first) = cleaned.lines().next()
        && first.starts_with("# ")
    {
        return cleaned[first.len()..].trim_start().to_owned();
    }
    cleaned
}

type MarkdownLinkHandler =
    Arc<dyn Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + Send + Sync>;

/// Renders selectable rich Markdown via `gpui-kit` `TextView::markdown`, splitting GFM pipe
/// tables into crisp bordered table cards so headings, bold, lists, code, and tables always
/// format cleanly across dark and light modes.
pub fn render_markdown_block(
    id: impl Into<ElementId>,
    raw: impl AsRef<str>,
    p: Palette,
) -> AnyElement {
    render_markdown_block_inner(id.into(), raw.as_ref(), p, None)
}

/// Renders selectable rich Markdown via `gpui-kit` `TextView::markdown` with a custom click
/// handler attached to every rendered link.
pub fn render_markdown_block_with_links<F>(
    id: impl Into<ElementId>,
    raw: impl AsRef<str>,
    p: Palette,
    on_link: F,
) -> AnyElement
where
    F: Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + Send + Sync + 'static,
{
    render_markdown_block_inner(id.into(), raw.as_ref(), p, Some(Arc::new(on_link)))
}

fn render_markdown_block_inner(
    base_id: ElementId,
    raw: &str,
    p: Palette,
    on_link: Option<MarkdownLinkHandler>,
) -> AnyElement {
    let cleaned = strip_yaml_frontmatter(raw);
    if cleaned.is_empty() {
        return div().into_any_element();
    }

    let inline_code = studio_inline_code_style(p);
    let make_view = |el_id: ElementId, prose: &str, handler: Option<MarkdownLinkHandler>| {
        let escaped_prose = escape_currency_dollars_for_markdown(prose);
        let view = TextView::markdown(el_id, escaped_prose)
            .selectable(true)
            .inline_code_style(inline_code.clone())
            .code_block_actions(move |cb, _window, _app| {
                let code = cb.code().to_string();
                div()
                    .id("copy-code")
                    .h_flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(p.text_muted)
                    .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
                    .on_click(move |_ev, _window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                    })
                    .child(icon_svg("icons/copy.svg", 11.5, p.text_muted))
                    .child("Copy")
            });
        if let Some(cb) = handler {
            view.on_link_click(move |url, ev, window, cx| cb(url, ev, window, cx))
        } else {
            view
        }
    };

    let segments = split_markdown_tables(&normalize_lazy_list_breaks(&cleaned));
    if segments.len() == 1
        && let MdSegment::Prose(prose) = &segments[0]
    {
        return div()
            .w_full()
            .text_size(px(13.2))
            .line_height(px(23.0))
            .text_color(p.text)
            .child(make_view(base_id, prose, on_link))
            .into_any_element();
    }

    div()
        .w_full()
        .v_flex()
        .gap(px(10.0))
        .children(segments.into_iter().enumerate().map(|(idx, seg)| match seg {
            MdSegment::Prose(prose) => div()
                .w_full()
                .text_size(px(13.2))
                .line_height(px(23.0))
                .text_color(p.text)
                .child(make_view(
                    SharedString::from(format!("{base_id:?}-md-{idx}")).into(),
                    &prose,
                    on_link.clone(),
                ))
                .into_any_element(),
            MdSegment::Table(table) => render_gfm_table(
                &SharedString::from(format!("{base_id:?}-tbl-{idx}")),
                &table,
                p,
                on_link.as_ref(),
            ),
            MdSegment::Callout(callout) => render_obsidian_callout(
                &SharedString::from(format!("{base_id:?}-cal-{idx}")),
                &callout,
                p,
                on_link.clone(),
            ),
        }))
        .into_any_element()
}

const TABLE_FADE_ALPHAS: [f32; 6] = [0.08, 0.20, 0.38, 0.58, 0.78, 0.94];

#[derive(Debug, Clone, PartialEq, Eq)]
struct MarkdownTable {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    fn from_tag(tag: &str) -> Option<Self> {
        match tag.trim().to_ascii_lowercase().as_str() {
            "note" | "info" | "abstract" | "summary" => Some(Self::Note),
            "tip" | "hint" | "success" | "check" => Some(Self::Tip),
            "important" | "example" | "quote" => Some(Self::Important),
            "warning" | "attention" | "caution-soft" => Some(Self::Warning),
            "caution" | "danger" | "error" | "bug" | "failure" => Some(Self::Caution),
            _ => None,
        }
    }

    fn default_title(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }

    fn accent(self, p: Palette) -> Hsla {
        match self {
            Self::Note | Self::Important => p.dot_blue,
            Self::Tip => p.dot_green,
            Self::Warning => p.dot_amber,
            Self::Caution => p.dot_rose,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MarkdownCallout {
    kind: CalloutKind,
    title: String,
    body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MdSegment {
    Prose(String),
    Table(MarkdownTable),
    Callout(MarkdownCallout),
}

/// Inserts a separating blank line when a Markdown list item is immediately followed by a
/// non-list, non-indented note/warning paragraph or Obsidian callout so `CommonMark` lazy
/// continuation does not fuse trailing notes into the previous list item's inline code.
pub fn normalize_lazy_list_breaks(md: &str) -> String {
    let lines: Vec<&str> = md.lines().collect();
    if lines.len() < 2 {
        return md.to_owned();
    }
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 4);
    let mut active_fence: Option<(char, usize)> = None;
    let mut prev_was_list_item = false;

    for line in lines {
        if let Some((f_ch, f_len)) = active_fence {
            out.push(line.to_owned());
            if let Some((c, l)) = fence_marker(line)
                && c == f_ch
                && l >= f_len
                && line.trim_start().chars().skip(l).all(char::is_whitespace)
            {
                active_fence = None;
            }
            prev_was_list_item = false;
            continue;
        }
        if let Some(marker) = fence_marker(line) {
            active_fence = Some(marker);
            out.push(line.to_owned());
            prev_was_list_item = false;
            continue;
        }

        let trimmed = line.trim();
        let is_list = is_markdown_list_line(line);
        let is_indented = line.starts_with("  ") || line.starts_with('\t');
        let is_callout_or_quote = trimmed.starts_with('>');
        let is_note_prefix = trimmed.starts_with("Note:")
            || trimmed.starts_with("**Note")
            || trimmed.starts_with("Warning:")
            || trimmed.starts_with("**Warning")
            || trimmed.starts_with("Important:")
            || trimmed.starts_with("**Important");

        if prev_was_list_item
            && !trimmed.is_empty()
            && !is_list
            && !is_indented
            && (is_callout_or_quote || is_note_prefix)
        {
            out.push(String::new());
        }

        out.push(line.to_owned());
        prev_was_list_item = is_list;
    }

    out.join("\n")
}

fn is_markdown_list_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        return true;
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = &trimmed[digits..];
        if rest.starts_with(". ") || rest.starts_with(") ") {
            return true;
        }
    }
    false
}

fn parse_callout_header(line: &str) -> Option<(CalloutKind, String)> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix('>')?.trim_start();
    let after_open = rest.strip_prefix("[!")?;
    let close = after_open.find(']')?;
    let kind = CalloutKind::from_tag(&after_open[..close])?;
    let trailing = after_open[close + 1..]
        .trim_start_matches(['+', '-'])
        .trim();
    let title = if trailing.is_empty() {
        kind.default_title().to_owned()
    } else {
        trailing.to_owned()
    };
    Some((kind, title))
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|&c| c == first).count();
    if len < 3 {
        return None;
    }
    if first == '`' && trimmed[len..].contains('`') {
        return None;
    }
    Some((first, len))
}

/// Escapes currency `$` prefixes (such as `$0`, `$2.17`, `$19.99`) outside fenced
/// code blocks and inline code spans so `gpui-base`'s `markdown-rs` parser (which
/// enables single-dollar `math_text` by default) renders literal `$` via `CommonMark`
/// `\$` character escapes instead of swallowing bold/code syntax into `InlineMath`.
pub fn escape_currency_dollars_for_markdown(md: &str) -> String {
    if !md.contains('$') {
        return md.to_owned();
    }

    let mut out = String::with_capacity(md.len() + 8);
    let mut active_fence: Option<(char, usize)> = None;
    let mut prose_start: Option<usize> = None;
    let mut offset = 0usize;

    for line in md.split_inclusive('\n') {
        let line_end = offset + line.len();
        let line_no_eol = line.trim_end_matches(['\r', '\n']);

        if let Some((f_ch, f_len)) = active_fence {
            out.push_str(line);
            if let Some((c, l)) = fence_marker(line_no_eol)
                && c == f_ch
                && l >= f_len
                && line_no_eol
                    .trim_start()
                    .chars()
                    .skip(l)
                    .all(char::is_whitespace)
            {
                active_fence = None;
            }
            offset = line_end;
            continue;
        }

        if let Some(marker) = fence_marker(line_no_eol) {
            if let Some(start) = prose_start.take() {
                escape_currency_dollars_in_prose(&md[start..offset], &mut out);
            }
            active_fence = Some(marker);
            out.push_str(line);
            offset = line_end;
            continue;
        }

        if prose_start.is_none() {
            prose_start = Some(offset);
        }
        offset = line_end;
    }

    if let Some(start) = prose_start {
        escape_currency_dollars_in_prose(&md[start..offset], &mut out);
    }

    out
}

fn count_preceding_backslashes(bytes: &[u8], pos: usize) -> usize {
    let mut count = 0usize;
    let mut cursor = pos;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        count += 1;
        cursor -= 1;
    }
    count
}

fn find_closing_backticks(bytes: &[u8], start: usize, tick_len: usize) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        // CommonMark inline code spans cannot cross a blank line (paragraph break).
        if bytes[i] == b'\n' {
            let mut next_line = i + 1;
            while next_line < bytes.len() && matches!(bytes[next_line], b' ' | b'\t' | b'\r') {
                next_line += 1;
            }
            if next_line < bytes.len() && bytes[next_line] == b'\n' {
                return None;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'`' {
            let run_start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            if i - run_start == tick_len {
                return Some(i);
            }
            continue;
        }
        i += 1;
    }
    None
}

fn escape_currency_dollars_in_prose(prose: &str, out: &mut String) {
    let bytes = prose.as_bytes();
    let mut last_copied = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b'`' => {
                if !count_preceding_backslashes(bytes, i).is_multiple_of(2) {
                    i += 1;
                    continue;
                }
                let run_start = i;
                while i < bytes.len() && bytes[i] == b'`' {
                    i += 1;
                }
                let tick_len = i - run_start;
                if let Some(close_end) = find_closing_backticks(bytes, i, tick_len) {
                    i = close_end;
                }
            }
            b'$' => {
                if !count_preceding_backslashes(bytes, i).is_multiple_of(2) {
                    i += 1;
                    continue;
                }
                let run_start = i;
                while i < bytes.len() && bytes[i] == b'$' {
                    i += 1;
                }
                let dollar_len = i - run_start;
                if dollar_len == 1 && bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    out.push_str(&prose[last_copied..run_start]);
                    out.push('\\');
                    last_copied = run_start;
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    out.push_str(&prose[last_copied..]);
}

fn parse_pipe_row(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if !trimmed.contains('|') {
        return None;
    }
    let body = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let body = body.strip_suffix('|').unwrap_or(body);
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cur.push('|');
        } else if ch == '|' {
            cells.push(cur.trim().to_owned());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur.trim().to_owned());
    (cells.len() >= 2).then_some(cells)
}

fn is_table_separator_row(line: &str, expected_cols: usize) -> bool {
    let Some(cells) = parse_pipe_row(line) else {
        return false;
    };
    if cells.len() != expected_cols {
        return false;
    }
    cells.iter().all(|c| {
        let s = c.trim();
        let stripped = s.strip_prefix(':').unwrap_or(s);
        let inner = stripped.strip_suffix(':').unwrap_or(stripped);
        !inner.is_empty() && inner.chars().all(|ch| ch == '-')
    })
}

fn clean_table_cell_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.trim().chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '['
            && let Some(close_br) = chars[i + 1..]
                .iter()
                .position(|&c| c == ']')
                .map(|pos| i + 1 + pos)
            && close_br + 1 < chars.len()
            && chars[close_br + 1] == '('
            && let Some(close_pr) = chars[close_br + 2..]
                .iter()
                .position(|&c| c == ')')
                .map(|pos| close_br + 2 + pos)
        {
            out.extend(&chars[i + 1..close_br]);
            i = close_pr + 1;
            continue;
        }
        if chars[i] == '`' {
            i += 1;
            continue;
        }
        if i + 1 < chars.len()
            && ((chars[i] == '*' && chars[i + 1] == '*')
                || (chars[i] == '_' && chars[i + 1] == '_')
                || (chars[i] == '~' && chars[i + 1] == '~'))
        {
            i += 2;
            continue;
        }
        if chars[i] == '*'
            && (i == 0
                || !chars[i - 1].is_alphanumeric()
                || i + 1 == chars.len()
                || !chars[i + 1].is_alphanumeric())
        {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out.trim().to_owned()
}

fn split_markdown_tables(text: &str) -> Vec<MdSegment> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut prose = Vec::new();
    let mut active_fence: Option<(char, usize)> = None;
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if let Some((f_ch, f_len)) = active_fence {
            prose.push(line);
            if let Some((c, l)) = fence_marker(line)
                && c == f_ch
                && l >= f_len
                && line.trim_start().chars().skip(l).all(char::is_whitespace)
            {
                active_fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(marker) = fence_marker(line) {
            active_fence = Some(marker);
            prose.push(line);
            i += 1;
            continue;
        }
        if let Some((kind, title)) = parse_callout_header(line) {
            if !prose.is_empty() {
                let block = prose.join("\n").trim_matches('\n').to_owned();
                if !block.trim().is_empty() {
                    out.push(MdSegment::Prose(block));
                }
                prose.clear();
            }
            let mut body_lines = Vec::new();
            i += 1;
            while i < lines.len() {
                let next_line = lines[i].trim_start();
                if let Some(quoted) = next_line.strip_prefix('>') {
                    body_lines.push(quoted.strip_prefix(' ').unwrap_or(quoted));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(MdSegment::Callout(MarkdownCallout {
                kind,
                title,
                body: body_lines.join("\n").trim().to_owned(),
            }));
            continue;
        }
        if i + 1 < lines.len()
            && let Some(headers) = parse_pipe_row(line)
            && is_table_separator_row(lines[i + 1], headers.len())
        {
            if !prose.is_empty() {
                let block = prose.join("\n").trim_matches('\n').to_owned();
                if !block.trim().is_empty() {
                    out.push(MdSegment::Prose(block));
                }
                prose.clear();
            }
            let col_count = headers.len();
            let mut rows = Vec::new();
            i += 2;
            while i < lines.len() {
                let row_line = lines[i];
                if row_line.trim().is_empty() || fence_marker(row_line).is_some() {
                    break;
                }
                let Some(mut cells) = parse_pipe_row(row_line) else {
                    break;
                };
                cells.resize(col_count, String::new());
                rows.push(cells);
                i += 1;
            }
            out.push(MdSegment::Table(MarkdownTable { headers, rows }));
            continue;
        }
        prose.push(line);
        i += 1;
    }

    if !prose.is_empty() {
        let block = prose.join("\n").trim_matches('\n').to_owned();
        if !block.trim().is_empty() || out.is_empty() {
            out.push(MdSegment::Prose(block));
        }
    }
    if out.is_empty() {
        out.push(MdSegment::Prose(text.to_owned()));
    }
    out
}

fn compute_table_column_widths(table: &MarkdownTable) -> Vec<f32> {
    (0..table.headers.len())
        .map(|col| {
            let mut longest_word = 0usize;
            let mut max_cell = 0usize;
            let header = table.headers.get(col).map_or("", String::as_str);
            for cell in std::iter::once(header).chain(
                table
                    .rows
                    .iter()
                    .map(|r| r.get(col).map_or("", String::as_str)),
            ) {
                let visible = clean_table_cell_text(cell);
                max_cell = max_cell.max(visible.chars().count());
                for word in visible.split_whitespace() {
                    longest_word = longest_word.max(word.chars().count());
                }
            }
            let min_word_col_w = ((longest_word as f32) * 7.8 + 22.0).max(72.0);
            let target_w = ((max_cell as f32) * 7.2 + 22.0)
                .min(176.0)
                .max(min_word_col_w);
            target_w.ceil()
        })
        .collect()
}

fn table_overflows(total_w: f32, viewport_w: f32) -> bool {
    total_w > viewport_w + 1.0
}

fn render_obsidian_callout(
    id: &SharedString,
    callout: &MarkdownCallout,
    p: Palette,
    on_link: Option<MarkdownLinkHandler>,
) -> AnyElement {
    let accent = callout.kind.accent(p);
    div()
        .id(id.clone())
        .w_full()
        .rounded(px(10.0))
        .bg(p.surface)
        .border_1()
        .border_color(p.hairline)
        .border_l(px(3.0))
        .border_color(accent.opacity(0.65))
        .px(px(12.0))
        .py(px(9.0))
        .v_flex()
        .gap(px(5.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(6.0))
                .child(div().size(px(6.0)).rounded_full().bg(accent).flex_shrink_0())
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_semibold()
                        .text_color(p.text)
                        .child(callout.title.clone()),
                ),
        )
        .when(!callout.body.is_empty(), |el| {
            el.child(render_markdown_block_inner(
                SharedString::from(format!("{id}-body")).into(),
                &callout.body,
                p,
                on_link,
            ))
        })
        .into_any_element()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CellInlinePart {
    Text(String),
    Link { label: String, url: String },
}

fn parse_table_cell_inlines(raw: &str) -> Vec<CellInlinePart> {
    let chars: Vec<char> = raw.trim().chars().collect();
    let mut parts = Vec::new();
    let mut text_buf = String::new();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '['
            && let Some(close_br) = chars[i + 1..]
                .iter()
                .position(|&c| c == ']')
                .map(|pos| i + 1 + pos)
            && close_br + 1 < chars.len()
            && chars[close_br + 1] == '('
            && let Some(close_pr) = chars[close_br + 2..]
                .iter()
                .position(|&c| c == ')')
                .map(|pos| close_br + 2 + pos)
        {
            if !text_buf.is_empty() {
                parts.push(CellInlinePart::Text(clean_table_cell_text(&text_buf)));
                text_buf.clear();
            }
            let label: String = chars[i + 1..close_br].iter().collect();
            let url: String = chars[close_br + 2..close_pr].iter().collect();
            let cleaned_label = clean_table_cell_text(&label);
            let trimmed_url = url.trim().to_owned();
            if !cleaned_label.is_empty() && !trimmed_url.is_empty() {
                parts.push(CellInlinePart::Link {
                    label: cleaned_label,
                    url: trimmed_url,
                });
            }
            i = close_pr + 1;
            continue;
        }
        text_buf.push(chars[i]);
        i += 1;
    }

    if !text_buf.is_empty() {
        let cleaned = clean_table_cell_text(&text_buf);
        if !cleaned.is_empty() {
            parts.push(CellInlinePart::Text(cleaned));
        }
    }
    if parts.is_empty() {
        parts.push(CellInlinePart::Text(clean_table_cell_text(raw)));
    }
    parts
}

fn render_table_cell_content(
    cell_id: &SharedString,
    raw: &str,
    p: Palette,
    on_link: Option<&MarkdownLinkHandler>,
) -> AnyElement {
    let Some(handler) = on_link else {
        return div().child(clean_table_cell_text(raw)).into_any_element();
    };
    let parts = parse_table_cell_inlines(raw);
    let has_link = parts
        .iter()
        .any(|part| matches!(part, CellInlinePart::Link { .. }));
    if !has_link {
        return div().child(clean_table_cell_text(raw)).into_any_element();
    }

    div()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.0))
        .children(parts.into_iter().enumerate().map(|(idx, part)| match part {
            CellInlinePart::Text(t) => div().child(t).into_any_element(),
            CellInlinePart::Link { label, url } => {
                let cb = Arc::clone(handler);
                let url_shared = SharedString::from(url);
                div()
                    .id(SharedString::from(format!("{cell_id}-lnk-{idx}")))
                    .cursor_pointer()
                    .text_color(p.link)
                    .hover(Styled::underline)
                    .on_click(move |ev, window, cx| cb(&url_shared, ev, window, cx))
                    .child(label)
                    .into_any_element()
            }
        }))
        .into_any_element()
}

fn render_gfm_table(
    id: &SharedString,
    table: &MarkdownTable,
    p: Palette,
    on_link: Option<&MarkdownLinkHandler>,
) -> AnyElement {
    let col_widths = compute_table_column_widths(table);
    let total_w: f32 = col_widths.iter().sum();

    let header_row = div()
        .h_flex()
        .items_stretch()
        .bg(p.surface_elevated)
        .border_b_1()
        .border_color(p.hairline)
        .children(table.headers.iter().enumerate().map(|(c, text)| {
            let col_w = col_widths.get(c).copied().unwrap_or(96.0);
            div()
                .w(px(col_w))
                .flex_shrink_0()
                .px(px(10.0))
                .py(px(6.5))
                .text_size(px(12.0))
                .font_semibold()
                .line_height(px(17.0))
                .text_color(p.text)
                .when(c > 0, |el| el.border_l_1().border_color(p.hairline))
                .child(clean_table_cell_text(text))
        }));

    let scroll_id = id.clone();
    let body_rows: Vec<_> = table
        .rows
        .iter()
        .enumerate()
        .map(|(r_idx, row)| {
            let row_id = id.clone();
            div()
                .h_flex()
                .items_stretch()
                .when(r_idx + 1 < table.rows.len(), |el| {
                    el.border_b_1().border_color(p.hairline)
                })
                .children(col_widths.iter().enumerate().map(move |(c, &col_w)| {
                    let cell = row.get(c).map_or("", String::as_str);
                    div()
                        .w(px(col_w))
                        .flex_shrink_0()
                        .px(px(10.0))
                        .py(px(6.5))
                        .text_size(px(12.5))
                        .line_height(px(17.5))
                        .text_color(p.text_secondary)
                        .when(c > 0, |el| el.border_l_1().border_color(p.hairline))
                        .child(render_table_cell_content(
                            &SharedString::from(format!("{row_id}-r{r_idx}-c{c}")),
                            cell,
                            p,
                            on_link,
                        ))
                }))
        })
        .collect();

    div()
        .relative()
        .w_full()
        .child(
            div().w_full().overflow_x_scrollbar().id(scroll_id).child(
                div().w(px(total_w)).pb(px(10.0)).child(
                    div()
                        .w_full()
                        .rounded(px(10.0))
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.hairline)
                        .overflow_hidden()
                        .v_flex()
                        .child(header_row)
                        .children(body_rows),
                ),
            ),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _cx| {
                    let vp_w = f32::from(bounds.size.width);
                    if !table_overflows(total_w, vp_w) {
                        return;
                    }
                    let fade_h = (f32::from(bounds.size.height) - 10.0).max(0.0);
                    let fade_w = 28.0_f32.min(vp_w);
                    let strip_w = fade_w / TABLE_FADE_ALPHAS.len() as f32;
                    let start_x = f32::from(bounds.right()) - fade_w;
                    let top_y = f32::from(bounds.top());
                    if fade_h > 0.0 {
                        for (i, &alpha) in TABLE_FADE_ALPHAS.iter().enumerate() {
                            let x0 = start_x + (i as f32) * strip_w;
                            let strip_width = if i + 1 == TABLE_FADE_ALPHAS.len() {
                                (f32::from(bounds.right()) - x0).max(0.0)
                            } else {
                                strip_w
                            };
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(x0), px(top_y)),
                                    size(px(strip_width), px(fade_h)),
                                ),
                                p.canvas.opacity(alpha),
                            ));
                        }
                    }

                    let bar_y = f32::from(bounds.bottom()) - 4.0;
                    let bar_h = 2.0_f32;
                    let left_x = f32::from(bounds.left());
                    window.paint_quad(fill(
                        Bounds::new(point(px(left_x), px(bar_y)), size(px(vp_w), px(bar_h))),
                        p.text_muted.opacity(0.16),
                    ));
                    let thumb_w = ((vp_w / total_w) * vp_w).max(24.0).min(vp_w);
                    window.paint_quad(fill(
                        Bounds::new(point(px(left_x), px(bar_y)), size(px(thumb_w), px(bar_h))),
                        p.text_muted.opacity(0.42),
                    ));
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

/// Classification for local media files referenced in chat messages or tool outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatMediaKind {
    Image,
    Video,
    Audio,
}

/// Verified local media file reference extracted from chat prose, markdown links, or tool outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMediaRef {
    pub path: PathBuf,
    pub kind: ChatMediaKind,
    pub display_name: String,
}

const MAX_CHAT_MEDIA_REFS: usize = 8;

const MEDIA_EXTENSIONS: &[&str] = &[
    ".jpeg", ".webp", ".webm", ".flac", ".png", ".jpg", ".gif", ".mp4", ".mov", ".mkv", ".wav",
    ".mp3", ".ogg", ".m4a",
];

const PROJECT_RELATIVE_PREFIXES: &[&str] = &[
    "deliverables/",
    "characters/",
    "work/",
    "reviews/",
    "inputs/",
];

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn classify_media_kind(path: &Path) -> Option<ChatMediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" => Some(ChatMediaKind::Image),
        "mp4" | "mov" | "mkv" | "webm" => Some(ChatMediaKind::Video),
        "wav" | "mp3" | "flac" | "ogg" | "m4a" => Some(ChatMediaKind::Audio),
        _ => None,
    }
}

/// Resolves a raw local media reference (plain path, `file://` URI, percent-encoded path, or
/// project-relative path) into a verified [`ChatMediaRef`]. Rejects remote URLs, `..` traversal
/// components, directories, and symlinks.
pub fn resolve_local_media_target(
    raw: &str,
    project_root: Option<&Path>,
) -> Option<ChatMediaRef> {
    let mut s = raw.trim();
    loop {
        let next = s
            .trim()
            .trim_matches(|c: char| matches!(c, '`' | '\'' | '"' | '<' | '>'))
            .trim_end_matches([',', ';', '.', ':'])
            .trim();
        if next.len() == s.len() {
            break;
        }
        s = next;
    }

    if s.starts_with("file://localhost/") {
        s = &s["file://localhost".len()..];
    } else if let Some(rest) = s.strip_prefix("file://") {
        s = rest;
    }

    if s.contains("://") {
        return None;
    }

    if let Some(idx) = s.find(['#', '?']) {
        s = s[..idx].trim();
    }
    if s.is_empty() {
        return None;
    }

    let decoded = percent_decode_utf8(s)?;
    let raw_path = Path::new(&decoded);
    let kind = classify_media_kind(raw_path)?;
    if raw_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }

    let candidate = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        let root = project_root?;
        let mut cur = root.to_path_buf();
        for comp in raw_path.components() {
            match comp {
                Component::CurDir => {}
                Component::Normal(part) => {
                    cur.push(part);
                    let step_meta = std::fs::symlink_metadata(&cur).ok()?;
                    if step_meta.file_type().is_symlink() {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        cur
    };

    let meta = std::fs::symlink_metadata(&candidate).ok()?;
    if !meta.file_type().is_file() || meta.file_type().is_symlink() {
        return None;
    }

    let display_name = candidate.file_name()?.to_string_lossy().into_owned();
    Some(ChatMediaRef {
        path: candidate,
        kind,
        display_name,
    })
}

fn strip_markdown_link_title(inner: &str) -> &str {
    let trimmed = inner.trim();
    if let Some(rest) = trimmed.strip_prefix('<')
        && let Some(end) = rest.find('>')
    {
        return &rest[..end];
    }
    for quote in ['"', '\''] {
        if let Some(without_end) = trimmed.strip_suffix(quote)
            && let Some(open_idx) = without_end.rfind(quote)
        {
            let before = &without_end[..open_idx];
            if before.chars().next_back().is_some_and(char::is_whitespace) {
                return before.trim_end();
            }
        }
    }
    trimmed
}

fn is_path_start_boundary(s: &str, idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    s[..idx].chars().next_back().is_some_and(|c| {
        c.is_whitespace() || matches!(c, '(' | '[' | '<' | '"' | '\'' | '`' | '=' | ':' | ',')
    })
}

fn find_media_extension_ends(line: &str) -> Vec<usize> {
    let mut ends = Vec::new();
    for (dot_idx, _) in line.match_indices('.') {
        let tail = &line[dot_idx..];
        for ext in MEDIA_EXTENSIONS {
            if tail
                .get(..ext.len())
                .is_some_and(|slice| slice.eq_ignore_ascii_case(ext))
            {
                let end = dot_idx + ext.len();
                let boundary_ok = end == line.len()
                    || !line[end..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                if boundary_ok {
                    ends.push(end);
                }
                break;
            }
        }
    }
    ends
}

fn push_resolved_media(
    raw: &str,
    project_root: Option<&Path>,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<ChatMediaRef>,
) -> bool {
    if out.len() >= MAX_CHAT_MEDIA_REFS {
        return false;
    }
    if let Some(item) = resolve_local_media_target(raw, project_root) {
        let key = std::fs::canonicalize(&item.path).unwrap_or_else(|_| item.path.clone());
        if seen.insert(key) {
            out.push(item);
        }
        return true;
    }
    false
}

/// Extracts verified local image, video, and audio references from markdown links, inline
/// backticked paths, bare lines (including paths with spaces), project-relative tokens, and
/// structured `changed_files` / `artifact_paths` lists. Deduplicates by canonical path and caps
/// results at 8 items per turn.
pub fn extract_local_media_refs(
    text: &str,
    changed_files: &[String],
    artifact_paths: &[String],
    project_root: Option<&Path>,
) -> Vec<ChatMediaRef> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    // Step A: Parse markdown link and image targets `](...)`.
    let mut cursor = text;
    while out.len() < MAX_CHAT_MEDIA_REFS
        && let Some(pos) = cursor.find("](")
    {
        let after = &cursor[pos + 2..];
        let mut end_idx = None;
        let mut depth = 0usize;
        let mut in_angle = after.starts_with('<');
        for (idx, ch) in after.char_indices() {
            if in_angle {
                if ch == '>' {
                    in_angle = false;
                }
                continue;
            }
            match ch {
                '(' => depth += 1,
                ')' => {
                    if depth == 0 {
                        end_idx = Some(idx);
                        break;
                    }
                    depth -= 1;
                }
                '\n' | '\r' => break,
                _ => {}
            }
        }
        if let Some(end) = end_idx {
            let target = strip_markdown_link_title(&after[..end]);
            let _ = push_resolved_media(target, project_root, &mut seen, &mut out);
            cursor = &after[end + 1..];
        } else {
            cursor = after;
        }
    }

    // Step B: Parse inline backticked spans `` `...` ``.
    for line in text.lines() {
        if out.len() >= MAX_CHAT_MEDIA_REFS {
            break;
        }
        if line.trim_start().starts_with("```") {
            continue;
        }
        let mut rest = line;
        while out.len() < MAX_CHAT_MEDIA_REFS
            && let Some(start) = rest.find('`')
        {
            let after = &rest[start + 1..];
            if let Some(end) = after.find('`') {
                let span = after[..end].trim();
                if !span.is_empty() {
                    let _ = push_resolved_media(span, project_root, &mut seen, &mut out);
                }
                rest = &after[end + 1..];
            } else {
                break;
            }
        }
    }

    // Step C: Scan lines for bare local paths (including spaces) and project-relative tokens.
    for line in text.lines() {
        if out.len() >= MAX_CHAT_MEDIA_REFS {
            break;
        }
        for end in find_media_extension_ends(line) {
            if out.len() >= MAX_CHAT_MEDIA_REFS {
                break;
            }
            let prefix = &line[..end];
            let mut starts = Vec::new();
            for (idx, _) in prefix.match_indices("file://") {
                if is_path_start_boundary(prefix, idx) {
                    starts.push(idx);
                }
            }
            for (idx, _) in prefix.match_indices('/') {
                if !prefix[idx..].starts_with("//") && is_path_start_boundary(prefix, idx) {
                    starts.push(idx);
                }
            }
            if project_root.is_some() {
                for rel_prefix in PROJECT_RELATIVE_PREFIXES {
                    for (idx, _) in prefix.match_indices(rel_prefix) {
                        if is_path_start_boundary(prefix, idx) {
                            starts.push(idx);
                        }
                    }
                }
            }
            starts.sort_unstable();
            starts.dedup();
            for start in starts.into_iter().rev() {
                if push_resolved_media(&prefix[start..], project_root, &mut seen, &mut out) {
                    break;
                }
            }
        }
    }

    if out.len() < MAX_CHAT_MEDIA_REFS {
        for raw_tok in text.split_whitespace() {
            if out.len() >= MAX_CHAT_MEDIA_REFS {
                break;
            }
            let mut trimmed = raw_tok;
            loop {
                let next = trimmed
                    .trim_matches(|c: char| {
                        matches!(c, '`' | '\'' | '"' | '(' | ')' | '[' | ']' | '<' | '>')
                    })
                    .trim_end_matches([',', ';', '.', ':']);
                if next.len() == trimmed.len() {
                    break;
                }
                trimmed = next;
            }
            if !trimmed.is_empty() {
                let _ = push_resolved_media(trimmed, project_root, &mut seen, &mut out);
            }
        }
    }

    // Step D: Merge structured changed_files and artifact_paths.
    for path in changed_files {
        if out.len() >= MAX_CHAT_MEDIA_REFS {
            break;
        }
        let _ = push_resolved_media(path, project_root, &mut seen, &mut out);
    }
    for path in artifact_paths {
        if out.len() >= MAX_CHAT_MEDIA_REFS {
            break;
        }
        let _ = push_resolved_media(path, project_root, &mut seen, &mut out);
    }

    out
}

fn cached_home_prefixes() -> &'static [String] {
    static PREFIXES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    PREFIXES
        .get_or_init(|| {
            let mut list = Vec::new();
            for env_key in ["HOME", "CLIPNIC_DATA_DIR", "XDG_DATA_HOME"] {
                if let Some(val) = vh_core::compat::var_os(env_key) {
                    let raw_env = val.to_string_lossy().into_owned();
                    if !raw_env.is_empty() && raw_env != "/" && !list.contains(&raw_env) {
                        list.push(raw_env.clone());
                    }
                    if let Ok(canon) = std::fs::canonicalize(Path::new(&raw_env)) {
                        let c_str = canon.to_string_lossy().into_owned();
                        if !c_str.is_empty() && c_str != "/" && !list.contains(&c_str) {
                            list.push(c_str);
                        }
                    }
                }
            }
            list.sort_by_key(|a| std::cmp::Reverse(a.len()));
            list
        })
        .as_slice()
}

/// Replaces any local host path prefixes (`vault_root`, `Projects/Active/<slug>/`,
/// `~/.local/share/clipnic/engines/`, `$HOME`, `/var/home/<user>`, `/home/<user>`,
/// `/Users/<user>`, `C:\Users\<user>`) with concise studio-relative labels so raw host
/// paths never leak into chat activity traces or Stage HUDs.
///
/// Performs zero per-call filesystem syscalls so it is safe to call inside GPUI `render()`.
pub fn format_tool_step_summary(raw: &str, vault_root: &Path) -> String {
    let mut out = raw.replace(['\r', '\n'], " ");

    // Build candidate prefixes for `vault_root` using pure string aliasing (vault_root is
    // canonicalized once at startup, so no per-render `canonicalize` syscall is needed).
    let mut vault_variants: Vec<String> = Vec::new();
    let push_variant = |list: &mut Vec<String>, s: String| {
        let trimmed = s.trim_end_matches(['/', '\\']).to_owned();
        if !trimmed.is_empty() && trimmed != "/" && !list.contains(&trimmed) {
            list.push(trimmed);
        }
    };
    let raw_vault = vault_root.to_string_lossy().into_owned();
    push_variant(&mut vault_variants, raw_vault);
    let extra_aliases: Vec<String> = vault_variants
        .iter()
        .filter_map(|v| {
            if let Some(rest) = v.strip_prefix("/var/home/") {
                Some(format!("/home/{rest}"))
            } else {
                v.strip_prefix("/home/")
                    .map(|rest| format!("/var/home/{rest}"))
            }
        })
        .collect();
    for alias in extra_aliases {
        push_variant(&mut vault_variants, alias);
    }
    vault_variants.sort_by_key(|a| std::cmp::Reverse(a.len()));

    for v in &vault_variants {
        let active_prefix = format!("{v}/Projects/Active/");
        out = out.replace(&active_prefix, "Projects/Active/");
        let vault_slash = format!("{v}/");
        out = out.replace(&vault_slash, "");
        out = out.replace(v.as_str(), "studio-vault");
    }

    // Shorten `Projects/Active/<slug>/work/<rest>` -> `<slug>/<rest>` and
    // `Projects/Active/<slug>/<rest>` -> `<slug>/<rest>`.
    while let Some(pos) = out.find("Projects/Active/") {
        let after = pos + "Projects/Active/".len();
        let slug_end = out
            .get(after..)
            .and_then(|s| s.find('/'))
            .map(|rel| after + rel);
        if let Some(slash_idx) = slug_end {
            let after_slug = &out[slash_idx + 1..];
            if after_slug.starts_with("work/") {
                let slug = out[after..slash_idx].to_owned();
                out.replace_range(pos..slash_idx + 1 + "work/".len(), &format!("{slug}/"));
                continue;
            }
        }
        out.replace_range(pos..after, "");
    }

    // Shorten engine paths (`~/.local/share/clipnic/engines/<engine>` -> `engines/<engine>`).
    for needle in [
        "/.local/share/video-hub-pro/engines/",
        "~/.local/share/video-hub-pro/engines/",
        "/.local/share/clipnic/engines/",
        "~/.local/share/clipnic/engines/",
    ] {
        while let Some(pos) = out.find(needle) {
            let start = out[..pos]
                .char_indices()
                .rev()
                .find(|&(_, c)| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | '[' | '=')
                })
                .map_or(0, |(i, c)| i + c.len_utf8());
            out.replace_range(start..pos + needle.len(), "engines/");
        }
    }

    // Simplify Huashu Motion `om.js` invocations to concise `om <subcmd>`.
    for om_needle in [
        "node engines/huashu-motion/bin/om.js",
        "engines/huashu-motion/bin/om.js",
        "engines/huashu-motion/bin/om",
    ] {
        out = out.replace(om_needle, "om");
    }

    // Scrub cached `$HOME` / data prefixes and any remaining host user path prefixes.
    for prefix in cached_home_prefixes() {
        out = out.replace(prefix.as_str(), "~");
    }
    for prefix in ["/var/home/", "/home/", "/Users/", "C:\\Users\\"] {
        while let Some(pos) = out.find(prefix) {
            let after_prefix = pos + prefix.len();
            let user_len = out
                .get(after_prefix..)
                .and_then(|s| s.find(['/', '\\', ' ', '"', '\'', '`', ')', ']', ',', ';']))
                .unwrap_or_else(|| out.len().saturating_sub(after_prefix));
            let end = (after_prefix + user_len).min(out.len());
            out.replace_range(pos..end, "~");
        }
    }

    // Strip any stray em/en dashes from external tool stdout so UI copy stays clean.
    let collapsed: String = out
        .replace(['\u{2013}', '\u{2014}'], "-")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    if collapsed.chars().count() > 116 {
        let head: String = collapsed.chars().take(113).collect();
        format!("{head}...")
    } else {
        collapsed
    }
}

/// Extracts concise checklist progress from the latest `update_steps` tool step, if present.
pub fn extract_checklist_progress(
    steps: &[vh_core::ToolStepRecord],
    vault_root: &Path,
) -> Option<String> {
    let latest = steps
        .iter()
        .rev()
        .find(|s| s.name.eq_ignore_ascii_case("update_steps") && !s.summary.trim().is_empty())?;
    let clean = format_tool_step_summary(&latest.summary, vault_root);
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

/// Returns `true` when step `idx` is an intermediate failure that was (or is being) retried
/// rather than the terminal failure of a failed run.
pub fn is_step_retried_failure(
    steps: &[vh_core::ToolStepRecord],
    idx: usize,
    run_failed: bool,
) -> bool {
    let Some(step) = steps.get(idx) else {
        return false;
    };
    if step.ok {
        return false;
    }
    !run_failed || idx + 1 < steps.len()
}

/// Extracts existing local image file paths referenced in an assistant message
/// so Clipnic can show clickable inline contact-sheet or frame previews.
#[cfg(test)]
pub fn extract_local_image_paths(text: &str) -> Vec<PathBuf> {
    extract_local_media_refs(text, &[], &[], None)
        .into_iter()
        .filter(|m| m.kind == ChatMediaKind::Image)
        .map(|m| m.path)
        .take(4)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        CalloutKind, CellInlinePart, ChatMediaKind, MdSegment, Palette,
        build_external_url_open_argv, composer_textarea_height,
        composer_textarea_height_for_width, compute_table_column_widths,
        escape_currency_dollars_for_markdown, extract_local_image_paths, extract_local_media_refs,
        normalize_lazy_list_breaks, normalize_us_english, parse_table_cell_inlines,
        resolve_local_media_target, split_markdown_tables, studio_inline_code_style,
        table_overflows, validate_external_https_url, video_icon_pan_degrees,
    };
    use gpui_kit::px;
    use std::fs;
    use std::path::Path;

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(path, b"test-media-bytes").expect("write test media file");
    }

    fn percent_encode_spaces(path: &Path) -> String {
        path.to_string_lossy().replace(' ', "%20")
    }

    #[test]
    fn video_icon_pan_curve_hits_animateicons_keyframes() {
        assert!((video_icon_pan_degrees(0.0) - 0.0).abs() < 1e-4);
        assert!((video_icon_pan_degrees(0.32) - (-6.0)).abs() < 1e-4);
        assert!((video_icon_pan_degrees(0.45) - (-6.0)).abs() < 1e-4);
        assert!((video_icon_pan_degrees(0.80) - 2.5).abs() < 1e-4);
        assert!((video_icon_pan_degrees(1.0) - 0.0).abs() < 1e-4);
    }

    #[test]
    fn extracts_markdown_links_and_images_with_percent_encoded_spaces() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("Clipnic Studio");
        let shot = dir.join("shot-01-studio-host.mp4");
        let frame = dir.join("frame.png");
        touch(&shot);
        touch(&frame);

        let text = format!(
            "Rendered [shot-01-studio-host.mp4](file://{}) and ![still](file://{} \"Hero frame\")!",
            percent_encode_spaces(&shot),
            percent_encode_spaces(&frame),
        );
        let refs = extract_local_media_refs(&text, &[], &[], None);
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].path, shot);
        assert_eq!(refs[0].kind, ChatMediaKind::Video);
        assert_eq!(refs[0].display_name, "shot-01-studio-host.mp4");
        assert_eq!(refs[1].path, frame);
        assert_eq!(refs[1].kind, ChatMediaKind::Image);
        assert_eq!(refs[1].display_name, "frame.png");
    }

    #[test]
    fn extracts_bare_and_backticked_paths_with_spaces() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("Clipnic Studio");
        let bare_clip = dir.join("clip.mp4");
        let backtick_img = dir.join("board frame.webp");
        touch(&bare_clip);
        touch(&backtick_img);

        let text = format!(
            "Exported to {}.\nPreview saved at `{}` for review.",
            bare_clip.display(),
            backtick_img.display(),
        );
        let refs = extract_local_media_refs(&text, &[], &[], None);
        assert_eq!(refs.len(), 2);
        assert!(refs.iter().any(|r| r.path == backtick_img && r.kind == ChatMediaKind::Image));
        assert!(refs.iter().any(|r| r.path == bare_clip && r.kind == ChatMediaKind::Video));
    }

    #[test]
    fn resolves_project_relative_paths_and_merges_structured_lists() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        let cut = root.join("deliverables/cut.mp4");
        let hero = root.join("characters/hero.png");
        let vo = root.join("work/vo.wav");
        let changed = root.join("reviews/take.mov");
        let artifact = root.join("inputs/music.mp3");
        touch(&cut);
        touch(&hero);
        touch(&vo);
        touch(&changed);
        touch(&artifact);

        let text = "Check deliverables/cut.mp4, (characters/hero.png), and work/vo.wav.";
        let refs = extract_local_media_refs(
            text,
            &["reviews/take.mov".to_owned()],
            &[artifact.to_string_lossy().into_owned()],
            Some(root),
        );
        assert_eq!(refs.len(), 5);
        assert_eq!(refs[0].kind, ChatMediaKind::Video);
        assert_eq!(refs[0].display_name, "cut.mp4");
        assert_eq!(refs[1].kind, ChatMediaKind::Image);
        assert_eq!(refs[1].display_name, "hero.png");
        assert_eq!(refs[2].kind, ChatMediaKind::Audio);
        assert_eq!(refs[2].display_name, "vo.wav");
        assert_eq!(refs[3].path, changed);
        assert_eq!(refs[3].kind, ChatMediaKind::Video);
        assert_eq!(refs[4].path, artifact);
        assert_eq!(refs[4].kind, ChatMediaKind::Audio);
    }

    #[test]
    fn deduplicates_across_link_bare_path_and_changed_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("Clipnic Studio");
        let clip = root.join("deliverables/final.mp4");
        touch(&clip);

        let text = format!(
            "Watch [final.mp4](file://{}#t=1) or open {} directly.",
            percent_encode_spaces(&clip),
            clip.display(),
        );
        let refs = extract_local_media_refs(
            &text,
            &["deliverables/final.mp4".to_owned()],
            &[clip.to_string_lossy().into_owned()],
            Some(&root),
        );
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].display_name, "final.mp4");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_and_parent_traversal() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_png = tmp.path().join("real.png");
        let real_mp4 = tmp.path().join("real.mp4");
        touch(&real_png);
        touch(&real_mp4);

        let link_png = tmp.path().join("link.png");
        let link_mp4 = tmp.path().join("link.mp4");
        std::os::unix::fs::symlink(&real_png, &link_png).expect("symlink png");
        std::os::unix::fs::symlink(&real_mp4, &link_mp4).expect("symlink mp4");

        assert!(resolve_local_media_target(&link_png.to_string_lossy(), None).is_none());
        assert!(resolve_local_media_target(&link_mp4.to_string_lossy(), None).is_none());

        let nested = tmp.path().join("proj");
        fs::create_dir_all(&nested).expect("create nested dir");
        assert!(resolve_local_media_target("../real.png", Some(&nested)).is_none());
        assert!(resolve_local_media_target("https://example.com/clip.mp4", Some(&nested)).is_none());
    }

    #[test]
    fn caps_extracted_media_refs_at_eight_and_preserves_image_helper() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut lines = Vec::new();
        for idx in 0..10 {
            let p = tmp.path().join(format!("still-{idx:02}.png"));
            touch(&p);
            lines.push(p.to_string_lossy().into_owned());
        }
        let text = lines.join("\n");

        let refs = extract_local_media_refs(&text, &[], &[], None);
        assert_eq!(refs.len(), 8);
        assert_eq!(refs[0].display_name, "still-00.png");
        assert_eq!(refs[7].display_name, "still-07.png");

        let imgs = extract_local_image_paths(&text);
        assert_eq!(imgs.len(), 4);
        assert!(imgs[0].ends_with("still-00.png"));
        assert!(imgs[3].ends_with("still-03.png"));
    }

    #[test]
    fn split_markdown_tables_ignores_pipes_inside_fenced_code_blocks() {
        let md = "\
Intro line.

```markdown
| Col A | Col B |
| --- | --- |
| inside | backticks |
```

~~~text
| Col C | Col D |
| :---: | ---: |
| inside | tildes |
~~~

| Shot | Duration | Notes |
| :--- | ---: | --- |
| 01 | 4.2s | **Hook** with \\| pipe |
| 02 | 6.0s | `B-roll` cut |

Closing note.";

        let segments = split_markdown_tables(md);
        assert_eq!(segments.len(), 3);

        match &segments[0] {
            MdSegment::Prose(prose) => {
                assert!(prose.contains("inside | backticks"));
                assert!(prose.contains("inside | tildes"));
            }
            MdSegment::Table(_) | MdSegment::Callout(_) => {
                panic!("expected fenced code blocks to remain prose")
            }
        }

        match &segments[1] {
            MdSegment::Table(table) => {
                assert_eq!(table.headers, vec!["Shot", "Duration", "Notes"]);
                assert_eq!(table.rows.len(), 2);
                assert_eq!(table.rows[0][2], "**Hook** with | pipe");
                let widths = compute_table_column_widths(table);
                assert_eq!(widths.len(), 3);
                assert!(widths.iter().all(|&w| w >= 72.0));
                assert!(table_overflows(widths.iter().sum(), 100.0));
                assert!(!table_overflows(widths.iter().sum(), 2000.0));
            }
            MdSegment::Prose(_) | MdSegment::Callout(_) => {
                panic!("expected parsed GFM table segment")
            }
        }

        assert_eq!(
            segments[2],
            MdSegment::Prose("Closing note.".to_owned())
        );
    }

    #[test]
    fn composer_textarea_height_for_width_clamps_bounds_and_wraps() {
        assert!((composer_textarea_height_for_width("", 72) - 46.0).abs() < f32::EPSILON);
        assert!((composer_textarea_height_for_width("short line", 72) - 46.0).abs() < f32::EPSILON);
        assert!((composer_textarea_height("short line") - 46.0).abs() < f32::EPSILON);

        let two_lines = composer_textarea_height_for_width("line 1\nline 2", 72);
        assert!((two_lines - 62.0).abs() < f32::EPSILON);

        // Zero or tiny widths clamp safely to 20 chars per line.
        let wrapped = composer_textarea_height_for_width(&"a".repeat(60), 0);
        assert!((wrapped - (3.0 * 21.0 + 20.0)).abs() < f32::EPSILON);

        let huge = (0..30).map(|_| "line").collect::<Vec<_>>().join("\n");
        assert!((composer_textarea_height_for_width(&huge, 72) - 240.0).abs() < f32::EPSILON);
        assert!((composer_textarea_height(&huge) - 240.0).abs() < f32::EPSILON);
    }

    #[test]
    fn escapes_currency_dollars_in_broken_sqlite_markdown_string() {
        let raw = "1. **Option A (Recommended, $0, fastest):** Use `$0` `agy` instead of $2.17 API ($19.99/mo).";
        let escaped = escape_currency_dollars_for_markdown(raw);
        assert_eq!(
            escaped,
            "1. **Option A (Recommended, \\$0, fastest):** Use `$0` `agy` instead of \\$2.17 API (\\$19.99/mo)."
        );
    }

    #[test]
    fn leaves_fenced_code_blocks_and_inline_code_spans_untouched() {
        let md = "\
Before $5 and `$0` and ``$1 ` $2`` and ```$3```.

```bash
echo $0 $100
~~~
echo $200
```

~~~~sh
echo $300
```
echo $400
~~~~

After $9.99 and `echo $0
echo $1` done.";

        let expected = "\
Before \\$5 and `$0` and ``$1 ` $2`` and ```$3```.

```bash
echo $0 $100
~~~
echo $200
```

~~~~sh
echo $300
```
echo $400
~~~~

After \\$9.99 and `echo $0
echo $1` done.";

        assert_eq!(escape_currency_dollars_for_markdown(md), expected);
    }

    #[test]
    fn does_not_double_escape_already_escaped_currency() {
        assert_eq!(
            escape_currency_dollars_for_markdown(r"Already \$0 and \$19.99 here."),
            r"Already \$0 and \$19.99 here."
        );
        // Double backslash escapes the backslash itself, so `$0` is unescaped and gets escaped.
        assert_eq!(
            escape_currency_dollars_for_markdown(r"Literal backslash \\$0 here."),
            r"Literal backslash \\\$0 here."
        );
    }

    #[test]
    fn leaves_inline_and_display_latex_math_untouched() {
        let md = "Inline $x + y = z$ and display $$E = mc^2$$ and $$100 + 200$$ with $42 prose.";
        let expected =
            "Inline $x + y = z$ and display $$E = mc^2$$ and $$100 + 200$$ with \\$42 prose.";
        assert_eq!(escape_currency_dollars_for_markdown(md), expected);
    }

    #[test]
    fn handles_multibyte_utf8_around_currency_without_panicking() {
        let md = "Café 🚀 costs $100 and 日本語 `$200` plus €50 / $25.50 (unclosed `tick $7).";
        let expected =
            "Café 🚀 costs \\$100 and 日本語 `$200` plus €50 / \\$25.50 (unclosed `tick \\$7).";
        assert_eq!(escape_currency_dollars_for_markdown(md), expected);
    }

    #[gpui_kit::test]
    fn gpui_base_markdown_renders_escaped_currency_without_inline_math_corruption(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, component::text::TextViewState};

        let raw = "1. **Option A (Recommended, $0, fastest):** Use `$0` `agy` instead of $2.17 API ($19.99/mo).";
        let escaped = escape_currency_dollars_for_markdown(raw);

        let raw_state = cx.new(|cx| TextViewState::markdown(raw, cx));
        let escaped_state = cx.new(|cx| TextViewState::markdown(&escaped, cx));
        cx.run_until_parked();

        let raw_rendered =
            raw_state.read_with(cx, |state, _| state.rendered_text().as_str().to_owned());
        let escaped_rendered =
            escaped_state.read_with(cx, |state, _| state.rendered_text().as_str().to_owned());

        // Without escaping, gpui-base's single-dollar math_text swallows the closing `**` and opening `` ` ``.
        assert!(
            raw_rendered.contains("**Option A"),
            "expected unescaped input to reproduce broken bold syntax, got: {raw_rendered:?}"
        );

        // With `\$` escaping, bold and inline code render cleanly and `$` appears literally with no backslash.
        assert!(
            !escaped_rendered.contains("**"),
            "bold delimiters should be parsed, got: {escaped_rendered:?}"
        );
        assert!(
            !escaped_rendered.contains('`'),
            "inline code backticks should be parsed, got: {escaped_rendered:?}"
        );
        assert!(
            !escaped_rendered.contains("\\$"),
            "escaped dollar should render as literal `$`, got: {escaped_rendered:?}"
        );
        assert!(
            escaped_rendered.contains(
                "Option A (Recommended, $0, fastest): Use $0 agy instead of $2.17 API ($19.99/mo)."
            ),
            "expected clean rendered text, got: {escaped_rendered:?}"
        );
    }

    #[test]
    fn parses_obsidian_callouts_and_table_links_cleanly() {
        let md = "\
Intro

> [!TIP] Studio Check
> Always inspect [Master Index](clipnic://wiki:index) first.

> [!WARNING]
> Check loudness before export.";
        let segments = split_markdown_tables(md);
        assert_eq!(segments.len(), 3);
        match &segments[1] {
            MdSegment::Callout(c) => {
                assert_eq!(c.kind, CalloutKind::Tip);
                assert_eq!(c.title, "Studio Check");
                assert!(c.body.contains("clipnic://wiki:index"));
            }
            _ => panic!("expected tip callout"),
        }
        match &segments[2] {
            MdSegment::Callout(c) => {
                assert_eq!(c.kind, CalloutKind::Warning);
                assert_eq!(c.title, "Warning");
                assert_eq!(c.body, "Check loudness before export.");
            }
            _ => panic!("expected warning callout"),
        }

        let parts = parse_table_cell_inlines("See [Master Index](clipnic://wiki:index) now");
        assert_eq!(
            parts,
            vec![
                CellInlinePart::Text("See".to_owned()),
                CellInlinePart::Link {
                    label: "Master Index".to_owned(),
                    url: "clipnic://wiki:index".to_owned(),
                },
                CellInlinePart::Text("now".to_owned()),
            ]
        );
    }

    #[test]
    fn normalizes_lazy_list_continuation_before_notes_and_callouts() {
        let md = "4. Run `python3 audit.py`\nNote: Never edit live vault files while auditing.";
        let normalized = normalize_lazy_list_breaks(md);
        assert_eq!(
            normalized,
            "4. Run `python3 audit.py`\n\nNote: Never edit live vault files while auditing."
        );
    }

    #[test]
    fn validates_strict_https_external_urls_only() {
        assert_eq!(
            validate_external_https_url("https://github.com/AgriciDaniel/youtubepro").as_deref(),
            Ok("https://github.com/AgriciDaniel/youtubepro")
        );
        assert!(validate_external_https_url("http://github.com/foo/bar").is_err());
        assert!(validate_external_https_url("file:///etc/passwd").is_err());
        assert!(validate_external_https_url("javascript:alert(1)").is_err());
        assert!(validate_external_https_url("https://user@github.com/foo").is_err());
        assert!(validate_external_https_url("https://github.com/foo bar").is_err());
        assert!(validate_external_https_url("https://localhost/foo").is_err());
        assert!(validate_external_https_url("https://github.com\\foo").is_err());
        assert!(validate_external_https_url("https://github.com:abc/foo").is_err());
        assert!(validate_external_https_url("https://github.com:0/foo").is_err());
        assert!(validate_external_https_url("https://github.com:443/foo").is_ok());
    }

    #[test]
    fn normalizes_british_copy_to_us_english() {
        assert_eq!(
            normalize_us_english("Favourite Colourist Licence (favourite colourist licence)"),
            "Favorite Colorist License (favorite colorist license)"
        );
    }

    #[test]
    fn inline_code_style_applies_tight_pill_geometry() {
        let style = studio_inline_code_style(Palette::dark());
        assert_eq!(style.padding.left, Some(px(4.0).into()));
        assert_eq!(style.padding.right, Some(px(4.0).into()));
        assert_eq!(style.padding.top, Some(px(1.0).into()));
        assert_eq!(style.padding.bottom, Some(px(1.0).into()));
        assert_eq!(style.corner_radii.top_left, Some(px(5.0).into()));
    }

    #[test]
    fn external_url_open_argv_omits_double_dash_and_passes_validated_url() {
        let safe_url = validate_external_https_url("https://github.com/DavidHDev/canvas-ui")
            .expect("valid https url");
        let (program, args) = build_external_url_open_argv(&safe_url);
        #[cfg(target_os = "macos")]
        assert_eq!(program, "open");
        #[cfg(not(target_os = "macos"))]
        assert_eq!(program, "xdg-open");
        assert!(!args.iter().any(|arg| arg == "--"));
        assert_eq!(args, vec![safe_url]);
    }

    #[test]
    fn formats_tool_step_summary_shortening_project_and_engine_paths_without_host_leaks() {
        let vault = Path::new("/var/home/editor/Desktop/Clipnic Studio/studio-vault");
        let step_a = super::format_tool_step_summary(
            "read_file /var/home/editor/Desktop/Clipnic Studio/studio-vault/Projects/Active/showcase-10s/work/index.html",
            vault,
        );
        assert_eq!(step_a, "read_file showcase-10s/index.html");
        assert!(!step_a.contains("/var/home/"));

        let step_b = super::format_tool_step_summary(
            "node /var/home/editor/.local/share/clipnic/engines/huashu-motion/bin/om.js check /home/editor/Desktop/Clipnic Studio/studio-vault/Projects/Active/showcase-10s/work/index.html",
            vault,
        );
        assert_eq!(step_b, "om check showcase-10s/index.html");
        assert!(!step_b.contains("/var/home/"));
        assert!(!step_b.contains("/home/"));

        let step_c = super::format_tool_step_summary(
            "ls /var/home/editor/.local/share/clipnic/engines/huashu-motion",
            vault,
        );
        assert_eq!(step_c, "ls engines/huashu-motion");

        // Multi-byte Unicode whitespace before engine path must never panic on char boundary.
        let step_nbsp = super::format_tool_step_summary(
            "run\u{00a0}/var/home/editor/.local/share/clipnic/engines/huashu-motion/bin/om.js check",
            vault,
        );
        assert_eq!(step_nbsp, "run om check");
        assert!(!step_nbsp.contains("/var/home/"));
    }

    #[test]
    fn distinguishes_retried_intermediate_failures_from_terminal_run_failure() {
        let steps = vec![
            vh_core::ToolStepRecord {
                name: "run_command".to_owned(),
                summary: "first try".to_owned(),
                ok: false,
                duration_ms: Some(120),
            },
            vh_core::ToolStepRecord {
                name: "run_command".to_owned(),
                summary: "retry succeeded".to_owned(),
                ok: true,
                duration_ms: Some(90),
            },
        ];
        assert!(super::is_step_retried_failure(&steps, 0, false));
        assert!(super::is_step_retried_failure(&steps, 0, true));
        assert!(!super::is_step_retried_failure(&steps, 1, false));

        let failed_terminal = vec![vh_core::ToolStepRecord {
            name: "run_command".to_owned(),
            summary: "fatal error".to_owned(),
            ok: false,
            duration_ms: Some(40),
        }];
        assert!(super::is_step_retried_failure(&failed_terminal, 0, false));
        assert!(!super::is_step_retried_failure(&failed_terminal, 0, true));
    }
}
