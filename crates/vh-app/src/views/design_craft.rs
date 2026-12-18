//! `Workspace -> Design Craft`: built-in Design Brain browser and `Awesome GPUI`-inspired
//! showcase grid:
//! - Unified open-source repo catalog merging Design Craft and Video Production repos
//!   with search, horizontal category count pills, 3-column dark-graphite cards, validated
//!   HTTPS external links, license dot badges, and 1-click `Use in Chat`
//! - 9 Visual Advisory Boards (`D1`..`D9`, 38 Design Minds) with `Lens` moderator badge,
//!   clickable Mind monogram chips, and an in-place Mind Dossier drawer with extracted
//!   diagnostic interrogation questions
//! - Independently scrollable split-pane Markdown reader for `SLOP-BANLIST.md`,
//!   `PROMPTING.md`, and craft checklists pinned cleanly to top-left
//! - 1-click read-only `Sync from Design Brain` refresh button.

use crate::assets::icon_svg;
use crate::state::StudioApp;
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::{
    borderless_pill, borderless_trigger, card_surface, normalize_us_english,
    open_external_https_url, primary_button, quiet_dot_badge, render_markdown_block,
    scrollable_pane, specialist_avatar, subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use vh_core::AgentId;
use vh_vault::{
    DesignCraftRepoEntry, DesignMindSummary, DesignRepoPick, load_design_minds,
    load_unified_repo_catalog,
};

const CATALOG_CATEGORIES: [&str; 9] = [
    "All",
    "Video Engines",
    "Audio & Voice",
    "3D & Shaders",
    "Motion",
    "Components",
    "Agentic",
    "Typography",
    "Data Viz",
];

#[derive(Debug, Default)]
struct DesignCraftViewCache {
    vault_root: Option<PathBuf>,
    loading_started: bool,
    unified_catalog: Option<Vec<DesignCraftRepoEntry>>,
    minds: Option<Vec<DesignMindSummary>>,
    selected_category: String,
    selected_mind_slug: Option<String>,
}

fn view_cache() -> &'static Mutex<DesignCraftViewCache> {
    static CACHE: OnceLock<Mutex<DesignCraftViewCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(DesignCraftViewCache {
            selected_category: "All".to_owned(),
            ..DesignCraftViewCache::default()
        })
    })
}

fn ensure_background_loaded(app: &StudioApp, cx: &mut Context<StudioApp>) {
    let root = app.vault.root().to_path_buf();
    let should_spawn = {
        let Ok(mut guard) = view_cache().lock() else {
            return;
        };
        if guard.vault_root.as_ref() != Some(&root) {
            guard.vault_root = Some(root.clone());
            guard.loading_started = true;
            guard.unified_catalog = None;
            guard.minds = None;
            true
        } else if !guard.loading_started {
            guard.loading_started = true;
            true
        } else {
            false
        }
    };

    if should_spawn {
        cx.spawn(async move |weak, cx| {
            let (catalog, minds) = cx
                .background_executor()
                .spawn(async move {
                    (
                        load_unified_repo_catalog(&root),
                        load_design_minds(&root),
                    )
                })
                .await;
            if let Ok(mut guard) = view_cache().lock() {
                guard.unified_catalog = Some(catalog);
                guard.minds = Some(minds);
            }
            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}

fn reset_background_cache() {
    if let Ok(mut guard) = view_cache().lock() {
        guard.loading_started = false;
        guard.unified_catalog = None;
        guard.minds = None;
    }
}

fn canonicalize_repo_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("https://") {
        return trimmed.to_owned();
    }
    if !trimmed.is_empty()
        && !trimmed.contains("://")
        && !trimmed.contains(char::is_whitespace)
        && trimmed.contains('/')
    {
        return format!("https://github.com/{trimmed}");
    }
    trimmed.to_owned()
}

fn normalize_fallback_category(raw: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("audio") || lower.contains("voice") || lower.contains("sound") {
        "Audio & Voice"
    } else if lower.contains("video") || lower.contains("render") || lower.contains("subtitle") {
        "Video Engines"
    } else if lower.contains("3d") || lower.contains("shader") || lower.contains("webgl") {
        "3D & Shaders"
    } else if lower.contains("motion") || lower.contains("anim") {
        "Motion"
    } else if lower.contains("data") || lower.contains("viz") || lower.contains("chart") {
        "Data Viz"
    } else if lower.contains("typo") || lower.contains("font") || lower.contains("color") {
        "Typography"
    } else if lower.contains("agent") || lower.contains("mcp") || lower.contains("ai") {
        "Agentic"
    } else {
        "Components"
    }
}

fn fallback_entries_from_picks(picks: &[DesignRepoPick]) -> Vec<DesignCraftRepoEntry> {
    picks
        .iter()
        .enumerate()
        .map(|(idx, pick)| {
            let category = normalize_fallback_category(&pick.category).to_owned();
            let repo_url = canonicalize_repo_url(&pick.repo_or_url);
            let short_description = if pick.flags.trim().is_empty() || pick.flags.trim() == "-" {
                format!("Curated {} repository for studio UI and motion scenes.", pick.category)
            } else {
                format!("{} ({})", pick.category, pick.flags.trim())
            };
            DesignCraftRepoEntry {
                id: format!("pick-{idx}-{}", slugify_key(&pick.name)),
                name: pick.name.clone(),
                short_description,
                repo_url,
                category,
                license: pick.license.clone(),
                source_file: "Design Craft/INDEX.md".to_owned(),
            }
        })
        .collect()
}

fn compute_category_counts(entries: &[DesignCraftRepoEntry]) -> BTreeMap<&'static str, usize> {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for cat in CATALOG_CATEGORIES {
        counts.insert(cat, 0);
    }
    counts.insert("All", entries.len());
    for entry in entries {
        for &cat in &CATALOG_CATEGORIES[1..] {
            if entry.category.eq_ignore_ascii_case(cat) {
                *counts.entry(cat).or_insert(0) += 1;
                break;
            }
        }
    }
    counts
}

fn visible_categories(counts: &BTreeMap<&'static str, usize>) -> Vec<(&'static str, usize)> {
    let mut out = Vec::with_capacity(CATALOG_CATEGORIES.len());
    out.push(("All", counts.get("All").copied().unwrap_or(0)));
    for &cat in &CATALOG_CATEGORIES[1..] {
        let count = counts.get(cat).copied().unwrap_or(0);
        if count > 0 {
            out.push((cat, count));
        }
    }
    out
}

fn effective_selected_category(
    selected_category: &str,
    counts: &BTreeMap<&'static str, usize>,
) -> &'static str {
    if selected_category.eq_ignore_ascii_case("All") {
        return "All";
    }
    for &cat in &CATALOG_CATEGORIES[1..] {
        if selected_category.eq_ignore_ascii_case(cat) {
            if counts.get(cat).copied().unwrap_or(0) > 0 {
                return cat;
            }
            return "All";
        }
    }
    "All"
}

fn filter_repo_entries<'a>(
    entries: &'a [DesignCraftRepoEntry],
    selected_category: &str,
    query: &str,
) -> Vec<&'a DesignCraftRepoEntry> {
    let q = query.trim().to_ascii_lowercase();
    entries
        .iter()
        .filter(|entry| {
            let cat_ok = selected_category.eq_ignore_ascii_case("All")
                || entry.category.eq_ignore_ascii_case(selected_category);
            let q_ok = q.is_empty()
                || entry.name.to_ascii_lowercase().contains(&q)
                || entry.category.to_ascii_lowercase().contains(&q)
                || entry.short_description.to_ascii_lowercase().contains(&q)
                || entry.repo_url.to_ascii_lowercase().contains(&q)
                || entry.license.to_ascii_lowercase().contains(&q);
            cat_ok && q_ok
        })
        .collect()
}

fn slugify_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn match_mind_for_seat<'a>(
    minds: &'a [DesignMindSummary],
    seat_name: &str,
) -> Option<&'a DesignMindSummary> {
    let target_slug = slugify_key(seat_name);
    if target_slug.is_empty() {
        return None;
    }
    if let Some(exact) = minds.iter().find(|m| {
        m.slug.eq_ignore_ascii_case(&target_slug)
            || slugify_key(&m.name) == target_slug
            || m.name.eq_ignore_ascii_case(seat_name.trim())
    }) {
        return Some(exact);
    }
    minds.iter().find(|m| {
        let ms = slugify_key(&m.name);
        (!ms.is_empty() && (ms.contains(&target_slug) || target_slug.contains(&ms)))
            || (!m.slug.is_empty()
                && (m.slug.contains(&target_slug) || target_slug.contains(&m.slug)))
    })
}

fn extract_top_questions(dossier_markdown: &str) -> Vec<String> {
    let mut questions = Vec::new();
    for line in dossier_markdown.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("diagnostic interrogation questions")
            || (lower.contains("top 3") && lower.contains("question"))
        {
            let body = line
                .split_once(":**")
                .map_or(line, |(_, rhs)| rhs)
                .trim();
            let clean_body = body
                .split("#confidence/")
                .next()
                .unwrap_or(body)
                .trim();
            if let Some(idx1) = clean_body.find("(1)") {
                let slice = &clean_body[idx1 + 3..];
                if let Some(idx2) = slice.find("(2)") {
                    let q1 = slice[..idx2].trim();
                    if !q1.is_empty() {
                        questions.push(q1.to_owned());
                    }
                    let rest2 = &slice[idx2 + 3..];
                    if let Some(idx3) = rest2.find("(3)") {
                        let q2 = rest2[..idx3].trim();
                        let q3 = rest2[idx3 + 3..].trim();
                        if !q2.is_empty() {
                            questions.push(q2.to_owned());
                        }
                        if !q3.is_empty() {
                            questions.push(q3.to_owned());
                        }
                    } else if !rest2.trim().is_empty() {
                        questions.push(rest2.trim().to_owned());
                    }
                } else if !slice.trim().is_empty() {
                    questions.push(slice.trim().to_owned());
                }
            }
            if !questions.is_empty() {
                return questions;
            }
        }
    }

    // Fallback: extract up to 3 lines ending with '?' from the dossier body.
    for line in dossier_markdown.lines() {
        let trimmed = line
            .trim()
            .trim_start_matches(['-', '*', ' '])
            .trim();
        if trimmed.len() >= 18 && trimmed.ends_with('?') && !trimmed.starts_with('#') {
            questions.push(trimmed.to_owned());
            if questions.len() == 3 {
                break;
            }
        }
    }
    questions
}

fn monogram_initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('D');
        let b = words[1].chars().next().unwrap_or('C');
        format!("{}{}", a.to_ascii_uppercase(), b.to_ascii_uppercase())
    } else if let Some(first) = words.first() {
        first
            .chars()
            .take(2)
            .map(|c| c.to_ascii_uppercase())
            .collect()
    } else {
        "DC".to_owned()
    }
}

fn neutral_monogram_colors(p: Palette) -> (Hsla, Hsla, Hsla) {
    let is_dark = p.canvas.l < 0.5;
    if is_dark {
        (
            rgb(0x1b_1b1f).into(),
            rgba(0xff_ffff14).into(),
            rgb(0xd4_d4d8).into(),
        )
    } else {
        (p.surface_subtle, p.hairline_strong, p.text_secondary)
    }
}

/// Truncates text cleanly on a word boundary so card descriptions never slice mid-word
/// (for example `knowle...` or `experie...`).
fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let budget = max_chars.saturating_sub(3);
    if budget == 0 {
        return "...".to_owned();
    }
    let slice: String = trimmed.chars().take(budget).collect();
    let next_char = trimmed.chars().nth(budget);
    let mut out = if next_char.is_none_or(char::is_whitespace) {
        slice
    } else if let Some(ws_idx) = slice.rfind(char::is_whitespace)
        && ws_idx > 0
    {
        slice[..ws_idx].to_owned()
    } else {
        slice
    };
    while out.ends_with(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '.')) {
        out.pop();
    }
    out.push_str("...");
    out
}

/// Strips literal Markdown backticks from sidebar checklist titles (e.g. ``Stack recipes (`agent/recipes/`)``).
fn clean_doc_title(title: &str) -> String {
    title.replace('`', "")
}

fn is_watch_license(license: &str) -> bool {
    let lower = license.to_ascii_lowercase();
    lower.contains("gpl")
        || lower.contains("commercial")
        || lower.contains("proprietary")
        || lower.contains("unconfirmed")
        || lower.contains("byo")
}

fn is_permissive_license(license: &str) -> bool {
    let lower = license.to_ascii_lowercase();
    lower.contains("mit")
        || lower.contains("apache")
        || lower.contains("bsd")
        || lower.contains("isc")
        || lower.contains("cc0")
        || lower.contains("ofl")
}

pub fn render_design_craft_view(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    ensure_background_loaded(app, cx);

    let (cached_catalog, cached_minds, selected_category, selected_mind_slug) = {
        let guard = view_cache().lock().ok();
        match guard {
            Some(g) => (
                g.unified_catalog.clone(),
                g.minds.clone(),
                g.selected_category.clone(),
                g.selected_mind_slug.clone(),
            ),
            None => (None, None, "All".to_owned(), None),
        }
    };

    let catalog_entries: Vec<DesignCraftRepoEntry> = match cached_catalog {
        Some(entries) if !entries.is_empty() => entries,
        _ => fallback_entries_from_picks(&app.design_catalog),
    };
    let minds: Vec<DesignMindSummary> = cached_minds.unwrap_or_default();

    let tab = app.design_craft_tab;
    let query = app
        .design_search_input
        .read(cx)
        .value()
        .trim()
        .to_owned();

    let body: AnyElement = match tab {
        0 => render_repo_catalog_tab(
            app,
            &catalog_entries,
            &selected_category,
            &query,
            p,
            cx,
        ),
        1 => render_advisory_boards_tab(
            app,
            &minds,
            selected_mind_slug.as_deref(),
            p,
            cx,
        ),
        _ => render_checklists_tab(app, p, cx),
    };

    div()
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .p(px(24.0))
        .v_flex()
        .gap(px(16.0))
        .child(
            div()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(20.0))
                                .font_semibold()
                                .text_color(p.text)
                                .truncate()
                                .child("Design Craft Brain"),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(
                                    "Unified open-source UI and video production repos, 38 Design Minds (D1 to D9), and anti-slop checklists",
                                ),
                        ),
                )
                .child(
                    primary_button("dc-sync-upstream", p)
                        .on_click(cx.listener(|this, _, _w, cx| {
                            reset_background_cache();
                            this.trigger_sync_design_brain();
                            cx.notify();
                        }))
                        .child("Sync from Design Brain"),
                ),
        )
        // Segmented tabs: Catalog | Boards D1..D9 | Banlist & Checklists (borderless at rest)
        .child(
            div()
                .flex_shrink_0()
                .h_flex()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    borderless_pill("dc-tab-catalog", tab == 0, p)
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.design_craft_tab = 0;
                            cx.notify();
                        }))
                        .child(format!("Repo Catalog ({})", catalog_entries.len())),
                )
                .child(
                    borderless_pill("dc-tab-boards", tab == 1, p)
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.design_craft_tab = 1;
                            cx.notify();
                        }))
                        .child(format!("Advisory Boards ({})", app.design_boards.len())),
                )
                .child(
                    borderless_pill("dc-tab-docs", tab == 2, p)
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.design_craft_tab = 2;
                            cx.notify();
                        }))
                        .child(format!("Banlist & Checklists ({})", app.design_docs.len())),
                ),
        )
        .child(body)
}

fn render_repo_catalog_tab(
    app: &StudioApp,
    entries: &[DesignCraftRepoEntry],
    selected_category: &str,
    query: &str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let counts = compute_category_counts(entries);
    let effective_category = effective_selected_category(selected_category, &counts);
    let shown_categories = visible_categories(&counts);
    let filtered = filter_repo_entries(entries, effective_category, query);

    let grid = div()
        .v_flex()
        .gap(px(12.0))
        .pb(px(24.0))
        .when(filtered.is_empty(), |el| {
            el.child(
                card_surface(p)
                    .p(px(24.0))
                    .text_size(px(12.5))
                    .text_color(p.text_muted)
                    .child("No matching repositories in this category. Clear the search or pick All."),
            )
        })
        .children(filtered.chunks(3).enumerate().map(|(row_idx, row)| {
            let fillers = 3usize.saturating_sub(row.len());
            div()
                .h_flex()
                .items_stretch()
                .w_full()
                .gap(px(12.0))
                .children(row.iter().enumerate().map(|(col_idx, repo)| {
                    render_repo_card(row_idx * 3 + col_idx, repo, p, cx)
                }))
                .children((0..fillers).map(|_| div().flex_1().min_w_0()))
        }));

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .v_flex()
        .gap(px(12.0))
        // Fixed search bar + category count pills
        .child(
            div()
                .flex_shrink_0()
                .v_flex()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(10.0))
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.hairline)
                        .child(icon_svg("icons/search.svg", 13.5, p.text_muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&app.design_search_input).appearance(false)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .font_family(MONO_FONT)
                                .text_size(px(11.0))
                                .text_color(p.text_muted)
                                .child(format!("{} shown", filtered.len())),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(shown_categories.into_iter().enumerate().map(
                            |(ci, (cat, count))| {
                                let active = effective_category.eq_ignore_ascii_case(cat);
                                let cat_owned = cat.to_owned();
                                borderless_pill(
                                    SharedString::from(format!("dc-cat-pill-{ci}")),
                                    active,
                                    p,
                                )
                                .px(px(10.0))
                                .py(px(4.5))
                                .text_size(px(11.5))
                                .on_click(cx.listener(move |_this, _, _w, cx| {
                                    if let Ok(mut guard) = view_cache().lock() {
                                        guard.selected_category.clone_from(&cat_owned);
                                    }
                                    cx.notify();
                                }))
                                .child(format!("{cat} ({count})"))
                            },
                        )),
                ),
        )
        .child(scrollable_pane("dc-catalog-scroll", grid))
        .into_any_element()
}

fn build_repo_chat_prompt(repo: &DesignCraftRepoEntry) -> String {
    let license_display = normalize_us_english(&repo.license);
    format!(
        "Use '{}' ({}, category: {}, license: {}) from our Design Craft catalog inside our active Huashu Motion, Huashu Design, Remotion, or FFrames production while respecting SLOP-BANLIST.md.",
        repo.name, repo.repo_url, repo.category, license_display
    )
}

fn render_repo_card(
    idx: usize,
    repo: &DesignCraftRepoEntry,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let (mono_bg, mono_border, mono_text) = neutral_monogram_colors(p);
    let initials = monogram_initials(&repo.name);
    let repo_url = repo.repo_url.clone();
    let repo_url_title = repo.repo_url.clone();
    let repo_name_for_link = repo.name.clone();
    let repo_name_for_title = repo.name.clone();
    let license_display = normalize_us_english(&repo.license);
    let prompt = build_repo_chat_prompt(repo);
    let license_dot = if is_watch_license(&repo.license) {
        p.dot_amber
    } else if is_permissive_license(&repo.license) {
        p.dot_green
    } else {
        p.dot_blue
    };
    let desc_display = truncate_chars(&normalize_us_english(&repo.short_description), 118);

    card_surface(p)
        .flex_1()
        .min_w_0()
        .p(px(14.0))
        .v_flex()
        .justify_between()
        .gap(px(10.0))
        .hover(move |s| s.bg(p.surface_elevated))
        // Card Header: 32x32 pure-neutral monogram + repo name + category + external HTTPS link icon
        .child(
            div()
                .v_flex()
                .gap(px(9.0))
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
                                .gap(px(10.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .size(px(32.0))
                                        .rounded(px(8.0))
                                        .flex_shrink_0()
                                        .bg(mono_bg)
                                        .border_1()
                                        .border_color(mono_border)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.5))
                                        .font_semibold()
                                        .text_color(mono_text)
                                        .child(initials),
                                )
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(px(1.5))
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "dc-open-title-{idx}"
                                                )))
                                                .text_size(px(13.5))
                                                .font_semibold()
                                                .text_color(p.text)
                                                .cursor_pointer()
                                                .hover(move |s| s.underline().text_color(p.link))
                                                .on_click(cx.listener(move |this, _, _w, cx| {
                                                    match open_external_https_url(&repo_url_title) {
                                                        Ok(()) => {
                                                            this.show_notice(format!(
                                                                "Opened {repo_name_for_title} in browser"
                                                            ));
                                                        }
                                                        Err(err) => {
                                                            this.show_notice(format!(
                                                                "Blocked link for {repo_name_for_title}: {err}"
                                                            ));
                                                        }
                                                    }
                                                    cx.notify();
                                                }))
                                                .truncate()
                                                .child(repo.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(p.text_muted)
                                                .truncate()
                                                .child(repo.category.clone()),
                                        ),
                                ),
                        )
                        .child(
                            borderless_trigger(
                                SharedString::from(format!("dc-open-url-{idx}")),
                                false,
                                p,
                            )
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(5.0))
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                match open_external_https_url(&repo_url) {
                                    Ok(()) => {
                                        this.show_notice(format!(
                                            "Opened {repo_name_for_link} in browser"
                                        ));
                                    }
                                    Err(err) => {
                                        this.show_notice(format!(
                                            "Blocked link for {repo_name_for_link}: {err}"
                                        ));
                                    }
                                }
                                cx.notify();
                            }))
                            .child(icon_svg("icons/globe.svg", 13.0, p.text_muted)),
                        ),
                )
                // Card Body: crisp 2-line description
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(17.5))
                        .text_color(p.text_secondary)
                        .child(desc_display),
                ),
        )
        // Card Footer: license dot badge + subtle Use in Chat button
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .pt(px(6.0))
                .border_t_1()
                .border_color(p.hairline)
                .child(quiet_dot_badge(license_display, license_dot, p))
                .child(
                    borderless_trigger(
                        SharedString::from(format!("dc-use-repo-{idx}")),
                        false,
                        p,
                    )
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(8.0))
                    .py(px(4.0))
                    .bg(p.surface_elevated)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_chat_with_specialist(
                            AgentId::new("forge"),
                            Some(prompt.clone()),
                            window,
                            cx,
                        );
                    }))
                    .child(div().text_size(px(11.5)).child("Use in Chat")),
                ),
        )
}

fn render_advisory_boards_tab(
    app: &StudioApp,
    minds: &[DesignMindSummary],
    selected_mind_slug: Option<&str>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let selected_mind = selected_mind_slug.and_then(|slug| {
        minds
            .iter()
            .find(|m| m.slug.eq_ignore_ascii_case(slug) || slugify_key(&m.name) == slug)
    });

    let (mono_bg, mono_border, mono_text) = neutral_monogram_colors(p);
    let mut rows = div().v_flex().gap(px(12.0)).pb(px(24.0));
    for (row_idx, chunk) in app.design_boards.chunks(2).enumerate() {
        let fillers = 2usize.saturating_sub(chunk.len());
        let mut r = div().h_flex().items_stretch().w_full().gap(px(12.0));
        for (col_idx, board) in chunk.iter().enumerate() {
            let bid = board.id.clone();
            let prompt = format!(
                "Summon Design Brain Board {} ({}) with seats [{}] to run an isolated blind critique of our active film or UI frames. Apply each seat's Top 3 diagnostic questions and preserve dissent.",
                board.id,
                board.name,
                board.seats.join(", ")
            );
            let board_idx = row_idx * 2 + col_idx;
            r = r.child(
                card_surface(p)
                    .flex_1()
                    .min_w_0()
                    .p(px(16.0))
                    .v_flex()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .v_flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(14.5))
                                            .font_semibold()
                                            .text_color(p.text)
                                            .truncate()
                                            .child(format!("{} \u{00b7} {}", board.id, board.name)),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_shrink_0()
                                            .child(quiet_dot_badge(
                                                format!("{} minds", board.seats.len()),
                                                p.dot_blue,
                                                p,
                                            ))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(6.0))
                                                    .py(px(2.5))
                                                    .rounded_full()
                                                    .bg(p.surface_elevated)
                                                    .child(specialist_avatar(
                                                        app,
                                                        &AgentId::new("lens"),
                                                        18.0,
                                                        p,
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(px(11.0))
                                                            .text_color(p.text_secondary)
                                                            .child("Lens"),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(17.5))
                                    .text_color(p.text_secondary)
                                    .child(normalize_us_english(&board.use_for)),
                            )
                            // Clickable Mind portrait/monogram chips
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(board.seats.iter().enumerate().map(|(si, seat)| {
                                        let matched = match_mind_for_seat(minds, seat);
                                        let target_slug = matched.map_or_else(
                                            || slugify_key(seat),
                                            |m| m.slug.clone(),
                                        );
                                        let is_selected = selected_mind_slug.is_some_and(|s| {
                                            s.eq_ignore_ascii_case(&target_slug)
                                        });
                                        let initials = monogram_initials(seat);
                                        let seat_display = seat.clone();
                                        let seat_for_notice = seat.clone();
                                        let has_dossier = matched.is_some();
                                        div()
                                            .id(SharedString::from(format!(
                                                "dc-mind-chip-{board_idx}-{si}"
                                            )))
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .pl(px(4.0))
                                            .pr(px(9.0))
                                            .py(px(3.5))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .when(is_selected, |el| {
                                                el.bg(p.surface_active)
                                                    .border_1()
                                                    .border_color(p.hairline_strong)
                                            })
                                            .when(!is_selected, |el| {
                                                el.bg(p.surface_elevated)
                                                    .hover(move |s| s.bg(p.surface_hover))
                                            })
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                if has_dossier {
                                                    if let Ok(mut guard) = view_cache().lock() {
                                                        guard.selected_mind_slug =
                                                            Some(target_slug.clone());
                                                    }
                                                } else {
                                                    this.show_notice(format!(
                                                        "Dossier still loading for {seat_for_notice}"
                                                    ));
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(20.0))
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .bg(mono_bg)
                                                    .border_1()
                                                    .border_color(mono_border)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(9.0))
                                                    .font_semibold()
                                                    .text_color(mono_text)
                                                    .child(initials),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(p.text)
                                                    .whitespace_nowrap()
                                                    .child(seat_display),
                                            )
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .pt(px(6.0))
                            .border_t_1()
                            .border_color(p.hairline)
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(p.text_muted)
                                    .child("Click any mind chip to read dossier"),
                            )
                            .child(
                                subtle_button(
                                    SharedString::from(format!("dc-board-summon-{bid}")),
                                    p,
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_chat_with_specialist(
                                        AgentId::new("lens"),
                                        Some(prompt.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child("Summon Board"),
                            ),
                    ),
            );
        }
        for _ in 0..fillers {
            r = r.child(div().flex_1().min_w_0());
        }
        rows = rows.child(r);
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .h_flex()
        .items_start()
        .gap(px(14.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .min_h_0()
                .v_flex()
                .child(scrollable_pane("dc-boards-scroll", rows)),
        )
        .when_some(selected_mind, |container, mind| {
            container.child(render_mind_dossier_drawer(mind, p, cx))
        })
        .into_any_element()
}

fn render_mind_dossier_drawer(
    mind: &DesignMindSummary,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let (mono_bg, mono_border, mono_text) = neutral_monogram_colors(p);
    let initials = monogram_initials(&mind.name);
    let questions = extract_top_questions(&mind.dossier_markdown);
    let specialty_display = normalize_us_english(&mind.specialty);
    let ask_prompt = format!(
        "Apply {}'s design critique lens (specialty: {}) to our active video or UI frames. Run their Top 3 diagnostic interrogation questions directly against the work and flag concrete fixes.",
        mind.name, specialty_display
    );

    card_surface(p)
        .w(px(440.0))
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .overflow_hidden()
        .v_flex()
        // Drawer Header
        .child(
            div()
                .flex_shrink_0()
                .p(px(14.0))
                .border_b_1()
                .border_color(p.hairline)
                .h_flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(10.0))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .size(px(34.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(mono_bg)
                                .border_1()
                                .border_color(mono_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(MONO_FONT)
                                .text_size(px(12.0))
                                .font_semibold()
                                .text_color(mono_text)
                                .child(initials),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap(px(2.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child(mind.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_muted)
                                        .child(truncate_chars(&specialty_display, 96)),
                                ),
                        ),
                )
                .child(
                    borderless_trigger("dc-mind-drawer-close", false, p)
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(5.0))
                        .on_click(cx.listener(|_this, _, _w, cx| {
                            if let Ok(mut guard) = view_cache().lock() {
                                guard.selected_mind_slug = None;
                            }
                            cx.notify();
                        }))
                        .child(icon_svg("icons/x.svg", 13.0, p.text_muted)),
                ),
        )
        // Scrollable dossier body (Top 3 questions + full markdown dossier)
        .child(scrollable_pane(
            "dc-mind-dossier-scroll",
            div()
                .p(px(14.0))
                .pb(px(24.0))
                .v_flex()
                .gap(px(12.0))
                .when(!questions.is_empty(), |el| {
                    el.child(
                        div()
                            .p(px(12.0))
                            .rounded(px(10.0))
                            .bg(p.surface_elevated)
                            .border_1()
                            .border_color(p.hairline)
                            .v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_semibold()
                                    .text_color(p.text)
                                    .child("Top Diagnostic Questions"),
                            )
                            .children(questions.iter().enumerate().map(|(qi, q)| {
                                div()
                                    .h_flex()
                                    .items_start()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.0))
                                            .text_color(p.text_muted)
                                            .child(format!("{}.", qi + 1)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(11.8))
                                            .line_height(px(17.0))
                                            .text_color(p.text_secondary)
                                            .child(q.clone()),
                                    )
                            })),
                    )
                })
                .child(render_markdown_block(
                    SharedString::from(format!("dc-mind-md-{}", mind.slug)),
                    &mind.dossier_markdown,
                    p,
                )),
        ))
        // Drawer Footer CTA
        .child(
            div()
                .flex_shrink_0()
                .p(px(12.0))
                .border_t_1()
                .border_color(p.hairline)
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.text_muted)
                        .truncate()
                        .child("Critique seat via Lens"),
                )
                .child(
                    primary_button("dc-mind-ask-chat", p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_chat_with_specialist(
                                AgentId::new("lens"),
                                Some(ask_prompt.clone()),
                                window,
                                cx,
                            );
                        }))
                        .child("Ask Mind in Chat"),
                ),
        )
}

fn render_checklists_tab(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let selected = app.design_docs.get(app.selected_design_doc_idx);

    let rail_list = div()
        .v_flex()
        .gap(px(4.0))
        .pr(px(4.0))
        .pb(px(24.0))
        .children(app.design_docs.iter().enumerate().map(|(i, doc)| {
            let active = i == app.selected_design_doc_idx;
            div()
                .id(SharedString::from(format!("dc-doc-{i}")))
                .px(px(10.0))
                .py(px(7.5))
                .rounded(px(9.0))
                .cursor_pointer()
                .bg(if active {
                    p.surface_active
                } else {
                    transparent_black()
                })
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.selected_design_doc_idx = i;
                    cx.notify();
                }))
                .v_flex()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_medium()
                        .text_color(p.text)
                        .truncate()
                        .child(clean_doc_title(&doc.title)),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text_muted)
                        .truncate()
                        .child(doc.kind.clone()),
                )
        }));

    let reader_content = div().p(px(20.0)).pb(px(24.0)).child(if let Some(doc) = selected {
        render_markdown_block(
            SharedString::from(format!("dc-doc-md-{}", doc.slug)),
            &doc.markdown,
            p,
        )
    } else {
        div()
            .text_color(p.text_muted)
            .child("No Design Craft checklists loaded.")
            .into_any_element()
    });

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .h_flex()
        .items_start()
        .gap(px(14.0))
        .child(
            div()
                .w(px(260.0))
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .v_flex()
                .child(scrollable_pane("dc-docs-rail", rail_list)),
        )
        .child(
            card_surface(p)
                .flex_1()
                .min_w_0()
                .h_full()
                .min_h_0()
                .overflow_hidden()
                .v_flex()
                .child(scrollable_pane(
                    SharedString::from(format!("dc-doc-reader-{}", app.selected_design_doc_idx)),
                    reader_content,
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        build_repo_chat_prompt, clean_doc_title, compute_category_counts,
        effective_selected_category, extract_top_questions, filter_repo_entries,
        match_mind_for_seat, truncate_chars, visible_categories,
    };
    use crate::views::primitives::validate_external_https_url;
    use vh_vault::{DesignCraftRepoEntry, DesignMindSummary};

    fn sample_entries() -> Vec<DesignCraftRepoEntry> {
        vec![
            DesignCraftRepoEntry {
                id: "fframes".to_owned(),
                name: "FFrames".to_owned(),
                short_description: "Deterministic native Rust video rendering engine.".to_owned(),
                repo_url: "https://github.com/dmtrKovalenko/fframes".to_owned(),
                category: "Video Engines".to_owned(),
                license: "MIT".to_owned(),
                source_file: "wiki/governance/video-repo-catalog.md".to_owned(),
            },
            DesignCraftRepoEntry {
                id: "earshot".to_owned(),
                name: "Earshot".to_owned(),
                short_description: "Procedural sound effects generator and audio describer."
                    .to_owned(),
                repo_url: "https://github.com/example/earshot".to_owned(),
                category: "Audio & Voice".to_owned(),
                license: "MIT".to_owned(),
                source_file: "wiki/governance/video-repo-catalog.md".to_owned(),
            },
            DesignCraftRepoEntry {
                id: "motion".to_owned(),
                name: "Motion".to_owned(),
                short_description: "Declarative spring animation library for React.".to_owned(),
                repo_url: "https://github.com/motiondivision/motion".to_owned(),
                category: "Motion".to_owned(),
                license: "MIT".to_owned(),
                source_file: "Design Craft/cards/motion.md".to_owned(),
            },
        ]
    }

    #[test]
    fn category_counts_and_search_filtering_work() {
        let entries = sample_entries();
        let counts = compute_category_counts(&entries);
        assert_eq!(counts.get("All"), Some(&3));
        assert_eq!(counts.get("Video Engines"), Some(&1));
        assert_eq!(counts.get("Audio & Voice"), Some(&1));
        assert_eq!(counts.get("Motion"), Some(&1));
        assert_eq!(counts.get("Components"), Some(&0));

        let by_cat = filter_repo_entries(&entries, "Audio & Voice", "");
        assert_eq!(by_cat.len(), 1);
        assert_eq!(by_cat[0].name, "Earshot");

        let by_query = filter_repo_entries(&entries, "All", "spring");
        assert_eq!(by_query.len(), 1);
        assert_eq!(by_query[0].name, "Motion");

        let by_both = filter_repo_entries(&entries, "Video Engines", "rust");
        assert_eq!(by_both.len(), 1);
        assert_eq!(by_both[0].name, "FFrames");
    }

    #[test]
    fn empty_categories_are_hidden_and_selection_falls_back_to_all() {
        let entries = sample_entries();
        let counts = compute_category_counts(&entries);
        let visible = visible_categories(&counts);
        assert_eq!(
            visible,
            vec![
                ("All", 3),
                ("Video Engines", 1),
                ("Audio & Voice", 1),
                ("Motion", 1),
            ]
        );
        assert_eq!(effective_selected_category("Video Engines", &counts), "Video Engines");
        assert_eq!(effective_selected_category("Components", &counts), "All");
        assert_eq!(effective_selected_category("Unknown", &counts), "All");
    }

    #[test]
    fn mind_slug_matching_and_question_extraction_work() {
        let minds = vec![
            DesignMindSummary {
                name: "Dieter Rams".to_owned(),
                slug: "dieter-rams".to_owned(),
                specialty: "Functional restraint and modular systems".to_owned(),
                dossier_markdown: "- **Top 3 Diagnostic Interrogation Questions (editorial paraphrase):** (1) What can we omit without losing usefulness? (2) Does the structure explain itself? (3) Will it age well over ten years? #confidence/evidence-based".to_owned(),
            },
            DesignMindSummary {
                name: "Emil Kowalski".to_owned(),
                slug: "emil-kowalski".to_owned(),
                specialty: "Motion restraint and perceived speed".to_owned(),
                dossier_markdown: "## Notes\n- Does this motion earn its duration?".to_owned(),
            },
        ];

        let rams = match_mind_for_seat(&minds, "Dieter Rams").expect("match Rams");
        assert_eq!(rams.slug, "dieter-rams");
        let qs = extract_top_questions(&rams.dossier_markdown);
        assert_eq!(qs.len(), 3);
        assert!(qs[0].contains("omit"));
        assert!(qs[1].contains("structure"));
        assert!(qs[2].contains("ten years"));

        let emil = match_mind_for_seat(&minds, "emil-kowalski").expect("match Emil");
        assert_eq!(emil.name, "Emil Kowalski");
        let emil_qs = extract_top_questions(&emil.dossier_markdown);
        assert_eq!(emil_qs.len(), 1);
    }

    #[test]
    fn external_url_validation_allows_https_and_rejects_unsafe_schemes() {
        assert!(validate_external_https_url("https://github.com/motiondivision/motion").is_ok());
        assert!(validate_external_https_url("http://github.com/motiondivision/motion").is_err());
        assert!(validate_external_https_url("javascript:alert(1)").is_err());
        assert!(validate_external_https_url("file:///etc/passwd").is_err());
        assert!(validate_external_https_url("https://user@evil.example/path").is_err());
    }

    #[test]
    fn truncate_chars_snaps_to_word_boundary_and_clean_doc_title_strips_backticks() {
        let sample = "Builds studio knowledge and experience graphs cleanly";
        let truncated = truncate_chars(sample, 24);
        assert_eq!(truncated, "Builds studio...");
        assert!(!truncated.contains("knowle"));

        assert_eq!(
            clean_doc_title("Stack recipes (`agent/recipes/`)"),
            "Stack recipes (agent/recipes/)"
        );
    }

    #[test]
    fn canvas_ui_in_studio_vault_catalog_resolves_to_valid_https_url() {
        let vault_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault");
        let entries = vh_vault::load_unified_repo_catalog(&vault_root);
        let canvas_ui = entries
            .iter()
            .find(|entry| entry.name == "Canvas UI")
            .expect("Canvas UI must exist in studio-vault unified repo catalog");
        let validated = validate_external_https_url(&canvas_ui.repo_url)
            .expect("Canvas UI repo URL must pass strict https validation");
        assert!(
            validated.starts_with("https://"),
            "unexpected Canvas UI URL: {validated}"
        );
    }

    #[test]
    fn use_in_chat_prompt_targets_huashu_remotion_and_fframes() {
        let entries = sample_entries();
        let prompt = build_repo_chat_prompt(&entries[0]);
        assert!(prompt.contains("Huashu Motion"));
        assert!(prompt.contains("Huashu Design"));
        assert!(prompt.contains("Remotion"));
        assert!(prompt.contains("FFrames"));
        assert!(prompt.contains("SLOP-BANLIST.md"));
        assert!(!prompt.contains('\u{2013}') && !prompt.contains('\u{2014}'));
    }
}
