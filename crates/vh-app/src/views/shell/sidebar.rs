use crate::assets::icon_svg;
use crate::places::{active_place, open_place, open_video};
use crate::state::{NavSection, StudioApp};
use crate::theme::Palette;
use crate::views::project_actions;
use crate::views::{films, metrics::*, status_bar};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{StyledExt, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Let layout trim the prefix independently so the version never disappears.
fn split_version(title: &str) -> (&str, &str) {
    let Some((prefix, last)) = title.rsplit_once([' ', '-', '_']) else {
        return (title, "");
    };
    if last
        .strip_prefix(['v', 'V'])
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        (prefix, &title[prefix.len()..])
    } else {
        (title, "")
    }
}

fn row(id: impl Into<ElementId>, active: bool, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .focusable()
        .tab_stop(true)
        .h_flex()
        .items_center()
        .gap(px(GAP))
        .px(px(GAP))
        .h(px(ROW_H))
        .flex_shrink_0()
        .rounded(px(RADIUS))
        .text_color(p.text)
        .text_size(px(TEXT_BODY))
        .cursor_pointer()
        .when(active, |el| el.bg(p.surface_active))
        .hover(move |s| s.bg(p.surface_hover))
        .focus(move |s| s.bg(p.surface_active))
}

pub fn render_sidebar(
    app: &StudioApp,
    p: Palette,
    _window: &mut Window,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let collapsed = app.sidebar_collapsed;
    let width = app.visible_sidebar_width();
    let active_section = active_place(app);
    let muted = if app.is_dark {
        p.text_muted
    } else {
        p.text_secondary
    };
    let label = |text: &'static str| {
        div()
            .px(px(GAP))
            .mb(px(4.))
            .text_size(px(TEXT_META))
            .text_color(muted)
            .child(text)
    };
    let mut list = div()
        .id("videos")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .child(label(
            if app.projects.first().is_some_and(|v| app.pinned(&v.slug)) {
                "Pinned"
            } else {
                "Videos"
            },
        ));
    let mut pinned = false;
    let mut making = Vec::new();
    for v in &app.projects {
        if pinned && !app.pinned(&v.slug) {
            list = list.child(label("Videos").mt(px(GAP)));
        }
        pinned = app.pinned(&v.slug);
        let selected = app.selected_slug.as_ref() == Some(&v.slug);
        let active = selected && active_section == Some(NavSection::Studio);
        let state = app.shell.videos.get(&v.slug);
        let live = status_bar::running(app, &v.slug);
        let attention = v.pending_approvals > 0
            || (selected && app.final_check_attention_count() > 0)
            || state.is_some_and(|s| s.attention);
        let dot = if live.is_some() {
            Some(p.dot_blue)
        } else if attention {
            Some(p.dot_amber)
        } else {
            None
        };
        let slug = v.slug.clone();
        let slug_name = v.slug.clone();
        let slug_ver = v.slug.clone();
        let title = v.title.clone();
        let (name, version) = split_version(&v.title);
        let video = project_actions::bind(
            row(SharedString::from(format!("video-{slug}")), active, p),
            &v.slug,
            false,
            cx,
        )
        .gap(px(4.))
        .px(px(4.))
        .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))
        .on_click(cx.listener(move |this, _, _, cx| {
            open_video(this, &slug, false);
            cx.notify();
        }))
        .child(films::poster(app, &v.slug, 24., 24., p))
        .child(project_actions::title(
            app,
            &v.slug,
            false,
            &v.title,
            div()
                .w_full()
                .h_flex()
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .id(SharedString::from(format!("sidebar-title-name-{slug_name}")))
                        .test_support()
                        .min_w_0()
                        .truncate()
                        .child(name.to_owned()),
                )
                .when(!version.is_empty(), |el| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("sidebar-title-ver-{slug_ver}")))
                            .test_support()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .child(version.to_owned()),
                    )
                }),
            cx,
        ))
        .when_some(
            app.sidebar
                .info
                .get(&v.slug)
                .map(|i| status_bar::age(i.activity.elapsed().unwrap_or_default().as_secs())),
            |el, age| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .text_color(muted)
                        .text_size(px(TEXT_META))
                        .group_hover("video-actions", |s| s.opacity(0.))
                        .child(age),
                )
            },
        )
        .when_some(dot, |el, color| {
            el.child(
                div()
                    .flex_shrink_0()
                    .size(px(8.))
                    .rounded_full()
                    .bg(color)
                    .group_hover("video-actions", |s| s.opacity(0.)),
            )
        });
        list = list.child(video.child(project_actions::sidebar_controls(
            app, &v.slug, active, p, cx,
        )));
        if let Some((ready, total)) = live
            && status_bar::on_stage(app) != Some(&v.slug)
        {
            let slug = v.slug.clone();
            let making_title = v.title.clone();
            let (m_name, m_version) = split_version(&v.title);
            making.push(
                row(SharedString::from(format!("making-{slug}")), false, p)
                    .tooltip(move |w, cx| Tooltip::new(making_title.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        open_video(this, &slug, true);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_flex()
                            .items_center()
                            .overflow_hidden()
                            .child(div().min_w_0().truncate().child(m_name.to_owned()))
                            .when(!m_version.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .child(m_version.to_owned()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(TEXT_META))
                            .text_color(muted)
                            .child(format!("{ready}/{total}")),
                    ),
            );
        }
    }
    if !making.is_empty() {
        list = list
            .child(label("Making now").mt(px(GAP_SECTION)))
            .children(making);
    }
    list = list.child(
        row("archived", false, p)
            .mt(px(GAP))
            .on_click(cx.listener(|app, _, _, cx| {
                app.sidebar.archive_open = true;
                cx.notify();
            }))
            .child(format!("Archived ({})", app.sidebar.archived.len())),
    );
    div()
        .id("sidebar")
        .group("sidebar")
        .relative()
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .v_flex()
        .bg(p.sidebar)
        .border_r_1()
        .border_color(p.hairline_strong)
        .px(px(if collapsed { 8. } else { 12. }))
        .py(px(12.))
        .gap(px(GAP))
        .child(
            div()
                .flex()
                .gap(px(4.))
                .when(collapsed, |e| {
                    e.relative().pt(px(40.)).flex_col().items_center()
                })
                .when(!collapsed, Styled::items_center)
                .child(
                    row("search", false, p)
                        .min_w_0()
                        .when(!collapsed, Styled::flex_1)
                        .h(px(CONTROL_H))
                        .bg(p.surface_active)
                        .tooltip(|w, cx| Tooltip::new("Search or run (Ctrl+K)").build(w, cx))
                        .on_click(cx.listener(|this, _, w, cx| this.open_search(w, cx)))
                        .child(icon_svg("icons/search.svg", ICON, p.text))
                        .when(!collapsed, |el| el.child("Search or run")),
                )
                .child(
                    row("collapse", false, p)
                        .size(px(CONTROL_H))
                        .when(collapsed, |el| el.absolute().top_0())
                        .tooltip(move |w, cx| {
                            Tooltip::new(format!(
                                "{} sidebar {}",
                                if collapsed { "Show" } else { "Hide" },
                                if cfg!(target_os = "macos") {
                                    "Cmd+B"
                                } else {
                                    "Ctrl+B"
                                }
                            ))
                            .build(w, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_sidebar();
                            cx.notify();
                        }))
                        .child(icon_svg("icons/panel-left.svg", ICON, p.text)),
                ),
        )
        .child(
            row("new-video", active_section == Some(NavSection::Projects), p)
                .h(px(CONTROL_H))
                .tooltip(|w, cx| Tooltip::new("New video").build(w, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    open_place(this, NavSection::Projects);
                    cx.notify();
                }))
                .child(icon_svg("icons/plus.svg", ICON, p.text))
                .when(!collapsed, |el| el.child("New video")),
        )
        .when(!collapsed, |el| el.child(list.mt(px(GAP_GROUP))))
        .when(collapsed, |el| el.child(div().flex_1()))
        .child(
            div().h_flex().items_center().flex_wrap().child(
                row("settings", active_section == Some(NavSection::Settings), p)
                    .flex_1()
                    .tooltip(|w, cx| Tooltip::new("Settings").build(w, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        open_place(this, NavSection::Settings);
                        cx.notify();
                    }))
                    .child(icon_svg(NavSection::Settings.icon_path(), ICON, p.text))
                    .when(!collapsed, |el| el.child("Settings")),
            ),
        )
        .when(!collapsed, |el| {
            el.child(
                div()
                    .id("sb-resize-handle")
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(px(4.))
                    .h_full()
                    .cursor_col_resize()
                    .hover(move |s| s.bg(p.hairline_strong))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.sidebar_resizing = true;
                            cx.notify();
                        }),
                    ),
            )
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions_survive_truncation_without_splitting_other_words() {
        use super::split_version;
        assert_eq!(split_version("Café tour v42"), ("Café tour", " v42"));
        assert_eq!(split_version("video-V3"), ("video", "-V3"));
        assert_eq!(split_version("A view"), ("A view", ""));
    }

    use crate::views::primitives::{
        canonical_portrait_slug, is_safe_portrait_slug, normalize_us_english,
    };

    #[::core::prelude::v1::test]
    fn portrait_slug_aliases_and_safety_validation_work() {
        assert_eq!(canonical_portrait_slug("color"), "colour");
        assert_eq!(canonical_portrait_slug("Colorist"), "colour");
        assert_eq!(canonical_portrait_slug("story_editor"), "story-editor");
        assert_eq!(canonical_portrait_slug("secretary"), "secretary");

        assert!(is_safe_portrait_slug("story-editor"));
        assert!(is_safe_portrait_slug("colour"));
        assert!(!is_safe_portrait_slug(""));
        assert!(!is_safe_portrait_slug("../secret"));
        assert!(!is_safe_portrait_slug("foo/bar"));
        assert_eq!(normalize_us_english("Chroma Colourist"), "Chroma Colorist");
    }
}
