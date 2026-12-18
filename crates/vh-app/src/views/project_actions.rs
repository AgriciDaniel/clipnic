use crate::views::primitives::subtle_button;
use crate::{
    assets::icon_svg,
    state::{StudioApp, sidebar::Action},
    theme::Palette,
};
use gpui_kit::{
    component::{StyledExt as _, input::Input, tooltip::Tooltip},
    prelude::FluentBuilder as _,
    *,
};
use vh_core::ProjectSlug;

fn open(
    app: &mut StudioApp,
    slug: &ProjectSlug,
    grid: bool,
    at: Point<Pixels>,
    w: &mut Window,
    cx: &mut Context<StudioApp>,
) {
    app.sidebar.pending = None;
    app.sidebar.menu = Some((slug.clone(), grid, at));
    app.sidebar.index = 0;
    w.focus(&app.focus_handle, cx);
    cx.notify();
}
pub fn bind(
    row: Stateful<Div>,
    slug: &ProjectSlug,
    grid: bool,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let target = slug.clone();
    let key = slug.clone();
    row.group("video-actions")
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |app, e: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                open(app, &target, grid, e.position, w, cx);
            }),
        )
        .on_key_down(cx.listener(move |app, e: &KeyDownEvent, w, cx| {
            if app.sidebar.edit.is_none()
                && matches!(e.keystroke.key.as_str(), "f10" | "menu" | "enter")
            {
                cx.stop_propagation();
                open(app, &key, grid, point(px(200.), px(120.)), w, cx);
            }
        }))
}
pub fn controls(
    app: &StudioApp,
    slug: &ProjectSlug,
    grid: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    controls_inner(app, slug, grid, false, p, cx)
}

pub fn sidebar_controls(
    app: &StudioApp,
    slug: &ProjectSlug,
    active: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    controls_inner(app, slug, false, active, p, cx)
}

fn controls_inner(
    app: &StudioApp,
    slug: &ProjectSlug,
    grid: bool,
    active: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let pinned = app.pinned(slug);
    let hover_bg = if active {
        p.surface_active
    } else {
        p.surface_hover
    };
    let mut controls = if grid {
        div().h_flex().flex_shrink_0()
    } else {
        div()
            .absolute()
            .right(px(4.))
            .top_0()
            .bottom_0()
            .h_flex()
            .items_center()
            .pl(px(4.))
            .rounded_r(px(crate::views::metrics::RADIUS))
            .group_hover("video-actions", move |s| s.bg(hover_bg))
    };
    for pin in [true, false] {
        let target = slug.clone();
        let label = if !pin {
            "Project actions"
        } else if pinned {
            "Unpin"
        } else {
            "Pin"
        };
        let keep_visible = grid && pin && pinned;
        controls = controls.child(
            div()
                .id(SharedString::from(format!("{label}-{grid}-{slug}")))
                .size(px(21.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .when(!keep_visible, |e| {
                    e.opacity(0.)
                        .group_hover("video-actions", |s| s.opacity(1.))
                        .focus(move |s| s.opacity(1.).bg(hover_bg))
                })
                .hover(move |s| s.bg(p.surface_active))
                .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
                .on_click(cx.listener(move |app, e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    if pin {
                        app.project_action(&target, Action::Pin);
                        cx.notify();
                    } else {
                        open(app, &target, grid, e.position(), w, cx);
                    }
                }))
                .child(icon_svg(
                    if pin {
                        "icons/pin.svg"
                    } else {
                        "icons/ellipsis.svg"
                    },
                    15.,
                    if pin && pinned { p.link } else { p.text },
                )),
        );
    }
    controls
}
pub fn title(
    app: &StudioApp,
    slug: &ProjectSlug,
    grid: bool,
    title: &str,
    text: Div,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let target = slug.clone();
    let dbg_slug = slug.clone();
    let full = title.to_owned();
    let el = div()
        .id(SharedString::from(format!("title-{grid}-{slug}")))
        .when(!grid, move |e| {
            e.debug_selector(move || format!("sidebar-title-{dbg_slug}"))
        })
        .flex_1()
        .min_w_0()
        .tooltip(move |w, cx| Tooltip::new(full.clone()).build(w, cx));
    if let Some((_, _, input, _)) = app
        .sidebar
        .edit
        .as_ref()
        .filter(|e| &e.0 == slug && e.1 == grid)
    {
        return el
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(Input::new(input).appearance(false))
            .test_support();
    }
    el.on_click(cx.listener(move |app, e: &ClickEvent, w, cx| {
        if e.click_count() == 2 {
            cx.stop_propagation();
            app.rename_inline(&target, grid, w, cx);
            cx.notify();
        } else if grid {
            // Hold navigation long enough for the second title click.
            cx.stop_propagation();
            app.sidebar.pending = Some(target.clone());
            let pending = target.clone();
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(450))
                    .await;
                let _ = view.update(cx, |app, cx| {
                    if app.sidebar.pending.as_ref() == Some(&pending)
                        && app.active_section == crate::state::NavSection::Projects
                    {
                        app.sidebar.pending = None;
                        crate::places::open_video(app, &pending, false);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }))
    .child(text)
    .test_support()
}

pub fn activate(app: &mut StudioApp, index: usize, w: &mut Window, cx: &mut Context<StudioApp>) {
    let Some((slug, grid, _)) = app.sidebar.menu.take() else {
        return;
    };
    match index {
        0 => app.project_action(&slug, Action::Pin),
        1 => app.rename_inline(&slug, grid, w, cx),
        2 => app.project_action(&slug, Action::Archive),
        _ => app.ask_delete(&slug, w, cx),
    }
    cx.notify();
}

pub fn overlay(
    app: &StudioApp,
    p: Palette,
    w: &Window,
    cx: &mut Context<StudioApp>,
) -> Option<AnyElement> {
    let layer = div()
        .id("project-layer")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(14.))
        .on_click(cx.listener(|app, _, _, cx| {
            app.sidebar.menu = None;
            if app.sidebar.confirm.take().is_none() {
                app.sidebar.archive_open = false;
            }
            cx.notify();
        }));
    let panel = div()
        .id("project-panel")
        .v_flex()
        .rounded(px(12.))
        .bg(p.surface_elevated)
        .border_1()
        .border_color(p.hairline_strong)
        .shadow_lg()
        .on_click(|_, _, cx| cx.stop_propagation());
    if let Some((slug, _, at)) = &app.sidebar.menu {
        let mut menu = panel
            .absolute()
            .left(at.x.min(w.viewport_size().width - px(196.)))
            .top(at.y.min(w.viewport_size().height - px(172.)))
            .w(px(184.))
            .p(px(6.));
        for (index, label) in [
            if app.pinned(slug) { "Unpin" } else { "Pin" },
            "Rename",
            "Archive",
            "Delete",
        ]
        .into_iter()
        .enumerate()
        {
            let reason = app.project_block(slug).filter(|_| index >= 2);
            menu = menu.child(
                div()
                    .id(label)
                    .h(px(36.))
                    .px(px(10.))
                    .h_flex()
                    .items_center()
                    .rounded(px(6.))
                    .when(index == app.sidebar.index, |s| s.bg(p.surface_active))
                    .when(index == 3, |s| s.text_color(p.dot_rose))
                    .when_some(reason, |el, reason| {
                        el.opacity(0.55)
                            .tooltip(move |w, cx| Tooltip::new(reason).build(w, cx))
                    })
                    .when(reason.is_none(), |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(p.surface_hover))
                            .on_click(cx.listener(move |app, _, w, cx| activate(app, index, w, cx)))
                    })
                    .child(label),
            );
        }
        return Some(layer.child(menu).into_any_element());
    }
    let layer = layer.bg(black().opacity(0.46));
    if let Some((slug, title, n, cancel, delete)) = &app.sidebar.confirm {
        let target = slug.clone();
        let cancel_button = subtle_button("cancel-project", p)
            .track_focus(cancel)
            .border_color(if cancel.is_focused(w) {
                p.link
            } else {
                p.hairline
            })
            .on_click(cx.listener(|app, _, _, cx| {
                app.sidebar.confirm = None;
                cx.notify();
            }))
            .child("Cancel");
        let delete_button = div()
            .id("delete-project")
            .px(px(12.))
            .py(px(6.))
            .rounded(px(8.))
            .cursor_pointer()
            .tab_stop(true)
            .track_focus(delete)
            .bg(rgb(0xc5293e))
            .text_color(white())
            .hover(|s| s.bg(rgb(0xa62436)))
            .border_1()
            .border_color(if delete.is_focused(w) {
                p.link
            } else {
                p.hairline
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                app.sidebar.confirm = None;
                app.project_action(&target, Action::Delete);
                cx.notify();
            }))
            .child("Delete");
        let (removed_line, kept_line) = delete_dialog_copy(*n);
        let dialog = panel
            .w(px(430.))
            .p(px(24.))
            .gap(px(16.))
            .child(
                div()
                    .font_semibold()
                    .text_size(px(18.))
                    .child(format!("Delete '{title}'?")),
            )
            .child(
                div()
                    .v_flex()
                    .gap(px(8.))
                    .child(div().text_color(p.text).child(removed_line))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_secondary)
                            .child(kept_line),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap(px(10.))
                    .child(cancel_button)
                    .child(delete_button),
            );
        return Some(layer.child(dialog).into_any_element());
    }
    if app.sidebar.archive_open {
        let mut list = panel
            .w(px(540.))
            .max_h(px(520.))
            .p(px(20.))
            .gap(px(12.))
            .overflow_y_scroll()
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .child(format!("Archived ({})", app.sidebar.archived.len()))
                    .child(
                        subtle_button("archive-close", p)
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.sidebar.archive_open = false;
                                cx.notify();
                            }))
                            .child("Close"),
                    ),
            );
        for v in &app.sidebar.archived {
            let restore = v.slug.clone();
            let delete = v.slug.clone();
            let title = v.title.clone();
            let reason = app.project_block(&v.slug);
            list = list.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id(SharedString::from(format!("archived-{restore}")))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))
                            .child(v.title.clone()),
                    )
                    .child(
                        subtle_button(SharedString::from(format!("restore-{restore}")), p)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.project_action(&restore, Action::Restore);
                                cx.notify();
                            }))
                            .child("Restore"),
                    )
                    .child(
                        subtle_button(SharedString::from(format!("delete-{delete}")), p)
                            .text_color(p.dot_rose)
                            .when_some(reason, |el, r| {
                                el.opacity(0.5)
                                    .tooltip(move |w, cx| Tooltip::new(r).build(w, cx))
                            })
                            .when(reason.is_none(), |el| {
                                el.on_click(cx.listener(move |app, _, w, cx| {
                                    app.ask_delete(&delete, w, cx);
                                    cx.notify();
                                }))
                            })
                            .child("Delete"),
                    ),
            );
        }
        return Some(layer.child(list).into_any_element());
    }
    let (slug, title) = app.sidebar.undo.clone()?;
    Some(
        div()
            .absolute()
            .bottom(px(42.))
            .left(px(60.))
            .max_w(px(680.))
            .h_flex()
            .items_center()
            .gap(px(12.))
            .bg(p.surface_elevated)
            .shadow_lg()
            .rounded(px(10.))
            .p(px(10.))
            .child(div().min_w_0().truncate().child(format!("Deleted {title}")))
            .child(
                subtle_button("undo-project", p)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.project_action(&slug, Action::Undo);
                        cx.notify();
                    }))
                    .child("Undo"),
            )
            .child(
                subtle_button("dismiss-project", p)
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.sidebar.undo = None;
                        cx.notify();
                    }))
                    .child("Dismiss"),
            )
            .into_any_element(),
    )
}

/// Returns `(what_is_removed, what_stays)` for the project delete confirmation dialog.
///
/// Keeps the two statements consistent in both cases: when recordings live inside the
/// project folder, they are explicitly listed as removed with the project, and only
/// recordings outside the project folder are described as staying untouched.
pub(crate) fn delete_dialog_copy(recordings_in_project: usize) -> (String, String) {
    match recordings_in_project {
        0 => (
            "Removes this project's edits, chats, and exports from Clipnic.".to_owned(),
            "Original recordings stored outside this project folder are not touched.".to_owned(),
        ),
        1 => (
            "Removes this project's edits, chats, exports, and 1 recording stored inside this project folder.".to_owned(),
            "Recordings stored outside this project folder stay untouched.".to_owned(),
        ),
        n => (
            format!(
                "Removes this project's edits, chats, exports, and {n} recordings stored inside this project folder."
            ),
            "Recordings stored outside this project folder stay untouched.".to_owned(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::delete_dialog_copy;

    #[::core::prelude::v1::test]
    fn delete_dialog_copy_is_plain_when_no_recordings_live_inside_project() {
        let (removed, kept) = delete_dialog_copy(0);
        let combined = format!("{removed} {kept}").to_ascii_lowercase();
        assert!(combined.contains("edits"));
        assert!(combined.contains("chats"));
        assert!(combined.contains("exports"));
        assert!(
            !removed.to_ascii_lowercase().contains("recording"),
            "when n=0, removed line should not claim recordings are removed: {removed}"
        );
        assert!(kept.to_ascii_lowercase().contains("outside this project"));
        assert!(kept.to_ascii_lowercase().contains("not touched"));
    }

    #[::core::prelude::v1::test]
    fn delete_dialog_copy_does_not_contradict_when_recordings_live_inside_project() {
        for (n, expected_phrase) in [(1, "1 recording stored inside"), (3, "3 recordings stored inside")] {
            let (removed, kept) = delete_dialog_copy(n);
            assert!(
                removed.contains(expected_phrase),
                "expected '{expected_phrase}' in removed line: {removed}"
            );
            assert!(
                removed.to_ascii_lowercase().starts_with("removes "),
                "should plainly state recordings inside the project are removed: {removed}"
            );
            assert!(
                !kept.to_ascii_lowercase().contains("your original recordings are not touched"),
                "must not contradict itself by saying original recordings are untouched: {kept}"
            );
            assert!(
                kept.to_ascii_lowercase().contains("outside this project"),
                "kept line should specify that only recordings outside this project stay: {kept}"
            );
        }
    }
}
