//! Read-only summary for videos outside the Studio stage.
use crate::assets::icon_svg;
use crate::state::{FilmTab, NavSection, StudioApp};
use crate::theme::Palette;
use crate::views::metrics::*;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};
use vh_core::ProjectSlug;
use vh_produce::{Production, ProductionState, UnitKind};

#[derive(Default)]
pub struct Shell {
    pub sidebar_custom: bool,
    pub advanced: bool,
    pub details: Option<Details>,
    pub picture_check: Option<(ProjectSlug, u64)>,
    pub videos: HashMap<ProjectSlug, VideoStatus>,
    poll: Option<Instant>,
    loading: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Details {
    History,
    Review,
}

#[derive(Default, PartialEq)]
pub struct VideoStatus {
    pub progress: Option<(usize, usize)>,
    pub attention: bool,
    pub age: Option<String>,
    pub stale: bool,
    pub checked_at: Option<SystemTime>,
}

pub fn age(seconds: u64) -> String {
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

fn progress(p: &Production) -> Option<(usize, usize)> {
    p.state.is_live().then(|| {
        let shots = p.units.iter().filter(|u| u.kind == UnitKind::Shot);
        (
            shots.clone().filter(|u| u.state.is_good()).count(),
            shots.count(),
        )
    })
}

pub fn poll(app: &mut StudioApp, cx: &mut Context<StudioApp>) {
    if app.shell.loading
        || app
            .shell
            .poll
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        || app.projects.is_empty()
    {
        return;
    }
    app.shell.poll = Some(Instant::now());
    app.shell.loading = true;
    let projects: Vec<_> = app
        .projects
        .iter()
        .map(|v| (v.slug.clone(), app.vault.project_dir(&v.slug)))
        .collect();
    let vault = app.vault.clone();
    let generation = app.sidebar.generation;
    cx.spawn(async move |this, cx| {
        let (videos, listing) = cx
            .background_executor()
            .spawn(async move {
                let listing = vh_ledger::Ledger::open_read_only(&vault.ledger_path())
                    .ok()
                    .and_then(|db| crate::state::sidebar::listing(&db, &vault));
                let times: HashMap<_, _> = listing
                    .iter()
                    .flatten()
                    .map(|(p, i)| (&p.slug, i.activity))
                    .collect();
                let videos = projects
                    .into_iter()
                    .map(|(slug, dir)| {
                        let production = vh_produce::read_production(&dir).ok().flatten();
                        let modified = |path: &str| {
                            std::fs::symlink_metadata(dir.join(path))
                                .ok()?
                                .modified()
                                .ok()
                        };
                        let timeline = modified("work/timeline.json");
                        let check = modified("work/check.json");
                        let stale = timeline
                            .zip(check)
                            .is_some_and(|(edit, checked)| edit > checked);
                        let age = times
                            .get(&slug)
                            .map(|time| age(time.elapsed().unwrap_or_default().as_secs()));
                        let attention = production.as_ref().is_some_and(|p| {
                            matches!(
                                p.state,
                                ProductionState::Failed
                                    | ProductionState::EnvBroken
                                    | ProductionState::Stopped
                            ) || (!stale
                                && matches!(p.verdict.as_deref(), Some("revise" | "blocked")))
                        });
                        (
                            slug,
                            VideoStatus {
                                progress: production.as_ref().and_then(progress),
                                attention,
                                age,
                                stale,
                                checked_at: check,
                            },
                        )
                    })
                    .collect::<HashMap<_, _>>();
                (videos, listing)
            })
            .await;
        let _ = this.update(cx, |app, cx| {
            app.shell.loading = false;
            if generation != app.sidebar.generation {
                return;
            }
            if let Some(rows) = listing
                && (rows.len() != app.sidebar.info.len()
                    || rows
                        .iter()
                        .any(|(v, i)| app.sidebar.info.get(&v.slug) != Some(i)))
            {
                app.load_listing(rows);
                cx.notify();
            }
            if app.shell.videos != videos {
                app.shell.videos = videos;
                cx.notify();
            }
        });
    })
    .detach();
}

pub fn running(app: &StudioApp, slug: &ProjectSlug) -> Option<(usize, usize)> {
    if let Some((current, p)) = &app.production_view
        && current == slug
        && app.active_section == NavSection::Studio
    {
        return progress(p);
    }
    app.shell.videos.get(slug)?.progress
}

pub fn on_stage(app: &StudioApp) -> Option<&ProjectSlug> {
    app.selected_slug.as_ref().filter(|_| {
        app.active_section == NavSection::Studio
            && app.film_tab == FilmTab::Review
            && !app.final_check_open
    })
}

pub(crate) fn status_text(app: &StudioApp) -> String {
    let visible = on_stage(app);
    let mut messages = Vec::new();
    let mut on_screen = false;
    for video in &app.projects {
        if let Some((ready, total)) = running(app, &video.slug) {
            if visible == Some(&video.slug) {
                on_screen = true;
            } else {
                messages.push(format!("{} · {ready} of {total} shots ready", video.title));
            }
        } else if video.pending_approvals > 0
            || app
                .shell
                .videos
                .get(&video.slug)
                .is_some_and(|v| v.attention)
            || (app.selected_slug.as_ref() == Some(&video.slug)
                && app.final_check_attention_count() > 0)
        {
            messages.push(format!("{} needs attention", video.title));
        }
    }
    if let Some(job) = &app.jobs.active_job {
        messages.push(notice_text(job));
    }
    match app.active_runs.len() {
        0 => {}
        1 => messages.push("Agent working".into()),
        n => messages.push(format!("{n} agents working")),
    }
    if messages.is_empty() && !on_screen && !app.production_is_live() {
        return "Nothing running".into();
    }
    messages.join(" · ")
}

// Job results and older integrations can include diagnostic text. Keep those
// details out of both the visible line and its tooltip.
pub fn notice_text(raw: &str) -> String {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = text.to_ascii_lowercase();
    let simple = if lower.starts_with("imported ") {
        "Media imported"
    } else if lower.starts_with("promoted ") {
        "Video ready to review"
    } else if lower.contains("sha256:") {
        "Video saved"
    } else if lower.starts_with("installed studio skill") {
        "Editing tools installed"
    } else if lower.starts_with("dispatched ") {
        "Agent started"
    } else if lower.starts_with("failed to open studio ledger") {
        "Could not open projects"
    } else if lower.starts_with("could not persist") {
        "Could not save the conversation"
    } else if lower.contains("last step:") || lower.contains("running for ") {
        "Agent working. Open chat for details."
    } else if lower.starts_with("running:") {
        "Working on the project"
    } else if lower.starts_with("failed (") {
        "Could not finish this task"
    } else if lower.starts_with("playback error") {
        "Could not play this recording"
    } else if lower.starts_with("ignored ipc") || lower.starts_with("ignored suggestion") {
        "Project unavailable"
    } else if lower.starts_with("rejected or unreadable") {
        "Could not load suggestions"
    } else if lower.starts_with("original kept") {
        "Saved a backup of the original"
    } else if lower.starts_with("moved ") && lower.contains(".trash") {
        "Moved the file to trash"
    } else if lower.starts_with("created 4-beat") {
        "Created a four-shot storyboard"
    } else if lower.starts_with("saved deliverables") {
        "Saved the packaging notes"
    } else if lower.starts_with("staged ") && lower.contains("suggestion") {
        "Timeline suggestions ready"
    } else if lower.starts_with("could not ")
        || lower.contains(" failed")
        || lower.contains(" warning:")
    {
        text.split([':', '(']).next().unwrap_or(&text)
    } else {
        text.split(" (rev ").next().unwrap_or(&text)
    };
    let check = simple.to_ascii_lowercase();
    if [
        "run_command",
        "secretary",
        "/",
        "\\",
        "_",
        " ms",
        "bash ",
        "set -",
        "task-",
        "conv-",
        "msg-",
        "batch-",
        "`",
        "$ ",
        "--",
        "pipefail",
        "run-",
        "film-",
        "shell:",
        "ffmpeg",
        "ledger",
        "ipc ",
        ".json",
    ]
    .iter()
    .any(|token| check.contains(token))
    {
        let message =
            if check.contains("fail") || check.contains("could not") || check.contains("error") {
                "Could not finish this task"
            } else if check.contains("timeline") || check.contains("clip") {
                "Timeline updated"
            } else if check.contains("export") {
                "Export updated"
            } else {
                "Project updated"
            };
        return message.to_owned();
    }
    simple.trim().to_owned()
}

pub fn render(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    div()
        .debug_selector(|| "status-bar".into())
        .w_full()
        .flex_shrink_0()
        .h(px(if app.studio_narrow {
            STATUS_H_NARROW
        } else {
            STATUS_H
        }))
        .bg(p.frame)
        .border_t_1()
        .border_color(p.hairline_strong)
        .h_flex()
        .items_center()
        .px(px(GAP_GROUP))
        .gap(px(GAP_SECTION))
        .text_size(px(TEXT_META))
        .text_color(p.text_secondary)
        .child(
            div()
                .debug_selector(|| "status-left".into())
                .flex_1()
                .min_w_0()
                .max_w(relative(0.5))
                .truncate()
                .child(status_text(app)),
        )
        .children(app.status_notice.as_ref().map(|notice| {
            let full = notice_text(notice);
            let tooltip = full.clone();
            div()
                .max_w(relative(0.5))
                .h_full()
                .overflow_hidden()
                .debug_selector(|| "status-notice".into())
                .h_flex()
                .items_center()
                .min_w_0()
                .gap(px(4.0))
                .pl(px(GAP_SECTION))
                .border_l_1()
                .border_color(p.hairline_strong)
                .text_color(p.text)
                .child(
                    div()
                        .id("notice-body")
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
                        .when(
                            app.sidebar.chat.is_some() || app.sidebar.target.is_some(),
                            |el| {
                                el.cursor_pointer().on_click(cx.listener(|app, _, _, cx| {
                                    if let Some(id) = app.sidebar.chat.clone() {
                                        app.open_conversation(&id, cx);
                                    } else if let Some(slug) = app.sidebar.target.clone()
                                        && app.projects.iter().any(|v| v.slug == slug)
                                    {
                                        crate::places::open_video(app, &slug, false);
                                    }
                                    cx.notify();
                                }))
                            },
                        )
                        .child(full),
                )
                .child(
                    div()
                        .id("toast-dismiss")
                        .debug_selector(|| "notice-dismiss".into())
                        .flex_shrink_0()
                        .p(px(4.0))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.status_notice = None;
                            cx.notify();
                        }))
                        .child(icon_svg("icons/x.svg", 12.0, p.text_muted)),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::age;
    #[test]
    fn age_uses_the_largest_complete_unit() {
        assert_eq!(
            [0, 60, 3599, 3600, 86400].map(age),
            ["now", "1m", "59m", "1h", "1d"]
        );
    }
}

#[cfg(test)]
#[core::prelude::v1::test]
fn sidebar_notice_keeps_diagnostics_out_of_tooltip() {
    for text in [
        "secretary running for 4m. Last step: run_command: /var/home/private",
        "Failed (run-42): /var/data/file",
        "run_command",
        "secretary",
        "Seeked project to 348 ms",
    ] {
        let shown = notice_text(text);
        for hidden in ["secretary", "run_command", "/var/", "run-42", " ms"] {
            assert!(!shown.contains(hidden), "{shown}");
        }
    }
}
