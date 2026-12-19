use super::{
    primitives::{borderless_trigger, on_activate, popover_shell},
    settings::{effective_defaults, model_choices, start_label, supported_efforts},
};
use crate::{
    assets::{engine_icon_path, icon_svg},
    defaults::StudioDefaults,
    state::StudioApp,
    theme::Palette,
};
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::{StyledExt as _, scroll::ScrollableElement as _, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vh_core::{ConversationId, EngineKind};

#[derive(Clone)]
pub(crate) enum Target {
    Home,
    Draft,
    Chat(ConversationId),
}

impl Target {
    fn current(&self, app: &StudioApp) -> StudioDefaults {
        let mut d = app.studio_defaults.clone();
        match self {
            Self::Home => {}
            Self::Draft => {
                d.engine = app.new_conv_engine;
                d.model.clone_from(&app.new_conv_model);
                d.effort = app.new_conv_effort;
            }
            Self::Chat(id) => {
                if let Some(c) = app.conversations.iter().find(|c| &c.id == id) {
                    d.engine = c.engine;
                    d.model = c.model.clone().unwrap_or_else(|| "default".into());
                    d.effort = c.reasoning_effort;
                }
            }
        }
        d
    }
    fn select(&self, app: &mut StudioApp, d: StudioDefaults) {
        let d = if matches!(self, Self::Chat(_)) && d.model == "default" {
            d
        } else {
            effective_defaults(d)
        };
        match self {
            Self::Home => app.set_studio_defaults(d),
            Self::Draft => {
                app.new_conv_engine = d.engine;
                app.new_conv_model = d.model;
                app.new_conv_effort = d.effort;
            }
            Self::Chat(id) => app.select_chat_model(id, &d),
        }
    }
}

pub(crate) fn refresh(force: bool, cx: &mut Context<StudioApp>) {
    let Some(home) = std::env::home_dir() else {
        return;
    };
    cx.spawn(async move |weak, cx| {
        let count = cx
            .background_executor()
            .spawn(async move { vh_runtime::models::refresh(&home, force) })
            .await;
        let _ = weak.update(cx, |app, cx| {
            if force {
                app.show_notice(format!(
                    "Updated {count} of 3 model lists. Other lists kept their saved models."
                ));
            }
            cx.notify();
        });
    })
    .detach();
}

#[derive(IntoElement)]
struct PickerMenu(Stateful<Div>);

impl RenderOnce for PickerMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Enter the deferred menu once per opening, keeping focus across redraws.
        let focus = window.use_keyed_state("picker-focus", cx, |window, cx| {
            let handle = cx.focus_handle();
            window.focus(&handle, cx);
            handle
        });
        self.0.focus_trap("picker-menu", focus.read(cx))
    }
}

fn menu_item(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_1().border_color(p.primary))
        .cursor_pointer()
}

pub(crate) fn render(
    app: &StudioApp,
    target: &Target,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    render_chip(app, target, false, p, cx)
}

pub(crate) fn render_chip(
    app: &StudioApp,
    target: &Target,
    compact: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let d = target.current(app);
    let models = vh_runtime::available_models(d.engine);
    let active = models.iter().find(|m| m.id == d.model);
    let chip = on_activate(
        borderless_trigger("composer-model", app.model_menu_open, p)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        cx,
        |this, _, cx| {
            let open = !this.model_menu_open;
            this.close_all_popovers();
            this.model_menu_open = open;
            cx.notify();
        },
    )
    .child(icon_svg(engine_icon_path(d.engine), 14., p.text_secondary));
    let chip = if compact {
        let model = if d.model == "default" {
            models.iter().find(|m| m.is_default)
        } else {
            active
        }
        .map_or(d.model.as_str(), |m| m.label.as_str());
        let tooltip = format!("{model} · {}", d.effort.short_label());
        chip.size(px(32.))
            .justify_center()
            .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
    } else {
        let title = if d.model == "default" || active.is_some() {
            start_label(&d)
        } else {
            format!("{} · older model", d.model)
        };
        chip.child(div().text_size(px(12.)).truncate().child(title))
            .child(icon_svg("icons/chevron-down.svg", 12., p.text_muted))
    };
    let root = div()
        .relative()
        .min_w_0()
        .when(compact, Styled::flex_shrink_0)
        .child(chip.test_support());
    if !app.model_menu_open {
        return root;
    }
    let mut groups = div().v_flex();
    let expanded = app.model_provider.unwrap_or(d.engine);
    for engine in EngineKind::ALL {
        groups = groups.child(
            on_activate(
                menu_item(
                    SharedString::from(format!("provider-{}", engine.as_str())),
                    p,
                )
                .rounded(px(6.))
                .hover(move |s| s.bg(p.surface_hover)),
                cx,
                move |app, _, cx| {
                    app.model_provider = Some(engine);
                    cx.notify();
                },
            )
            .test_support()
            .h_flex()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .flex_shrink_0()
            .px(px(8.))
            .text_size(px(12.))
            .text_color(p.text_secondary)
            .child(icon_svg(engine_icon_path(engine), 14., p.text))
            .child(engine.short_label())
            .child(div().flex_1())
            .child(icon_svg(
                if expanded == engine {
                    "icons/chevron-down.svg"
                } else {
                    "icons/chevron-right.svg"
                },
                12.,
                p.text_secondary,
            )),
        );
        if engine != expanded {
            continue;
        }
        if engine == EngineKind::Codex
            && let Some(info) = vh_runtime::models::codex_info()
        {
            let row = |text: String| {
                div()
                    .debug_selector(|| text.clone())
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(text)
            };
            if let Some(hint) = info.hint {
                groups = groups.child(row(hint).text_color(p.text));
            }
            let path = info.path.display().to_string();
            groups = groups.child(row(format!("Codex {}", info.version))).child(
                row(path.clone())
                    .truncate()
                    .id("codex-path")
                    .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx)),
            );
        }
        let choices = model_choices(engine);
        let mut list = div()
            .id(SharedString::from(format!("choices-{}", engine.as_str())))
            .h(px(44. * choices.len().min(4) as f32))
            .overflow_y_scrollbar()
            .v_flex();
        for m in choices {
            let selected = d.engine == engine && active.is_some_and(|a| a.label == m.label);
            let to = target.clone();
            let key = SharedString::from(format!("model-{}-{}", engine.as_str(), m.id));
            list = list.child(
                on_activate(
                    menu_item(key, p)
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .rounded(px(8.))
                        .px(px(8.))
                        .h(px(44.))
                        .gap(px(6.))
                        .when(selected, |el| el.bg(p.surface_hover))
                        .hover(move |s| s.bg(p.surface_hover))
                        .child(
                            div()
                                .v_flex()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(8.))
                                        .text_size(px(13.))
                                        .text_color(p.text)
                                        .child(m.label)
                                        .when(m.is_default, |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(p.text_secondary)
                                                    .child("Default"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_secondary)
                                        .truncate()
                                        .child(m.description),
                                ),
                        )
                        .when(selected, |el| {
                            el.child(icon_svg("icons/check.svg", 14., p.primary))
                        }),
                    cx,
                    move |this, _, cx| {
                        let mut next = to.current(this);
                        next.engine = engine;
                        next.model.clone_from(&m.id);
                        to.select(this, next);
                        cx.notify();
                    },
                )
                .test_support(),
            );
        }
        groups = groups.child(list);
    }
    let mut footer = div()
        .h_flex()
        .items_center()
        .gap(px(3.))
        .pt(px(6.))
        .text_size(px(12.))
        .text_color(p.text_secondary);
    for effort in supported_efforts(d.engine, &d.model)
        .into_iter()
        .filter(|_| expanded == d.engine)
    {
        let to = target.clone();
        footer = footer.child(
            on_activate(
                menu_item(effort.as_str(), p)
                    .rounded(px(6.))
                    .px(px(7.))
                    .py(px(5.))
                    .when(d.effort == effort, |el| {
                        el.bg(p.surface_hover).text_color(p.primary)
                    })
                    .hover(move |s| s.bg(p.surface_hover))
                    .child(effort.short_label()),
                cx,
                move |this, _, cx| {
                    let mut next = to.current(this);
                    next.effort = effort;
                    to.select(this, next);
                    this.model_menu_open = false;
                    cx.notify();
                },
            )
            .test_support(),
        );
    }
    footer = footer.child(div().flex_1()).child(on_activate(
        menu_item("refresh-models", p)
            .px(px(6.))
            .py(px(5.))
            .hover(move |s| s.text_color(p.text))
            .child("Refresh"),
        cx,
        |_, _, cx| refresh(true, cx),
    ));
    let menu = popover_shell("composer-model-list", 348., p)
        .tab_group()
        .v_flex()
        .child(groups)
        .child(footer);
    let home = matches!(target, Target::Home);
    root.child(
        deferred(
            anchored()
                .anchor(if home {
                    Anchor::TopLeft
                } else {
                    Anchor::BottomLeft
                })
                .offset(point(px(0.), px(if home { 4. } else { -32. })))
                .snap_to_window()
                .child(PickerMenu(menu)),
        )
        .with_priority(4),
    )
}

#[cfg(test)]
mod tests {
    use super::{EngineKind, StudioApp, StudioDefaults, Target};
    use gpui_kit::gpui;
    use vh_core::ReasoningEffort::{High, Low, Medium, XHigh};
    #[gpui::test]
    fn model_picker_isolates_draft_defaults_and_saved_chats(cx: &mut gpui::TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_studio_theme(true, None, cx);
        });
        let vault = vh_vault::StudioVault::new(tmp.path().to_owned());
        let bus = std::sync::Arc::new(vh_mcp::StudioEventBus::new());
        let (view, win) = cx.add_window_view(|w, cx| StudioApp::new(vault, bus, w, cx));
        view.update_in(win, |app, _, _| {
            let mut choice = StudioDefaults {
                engine: EngineKind::Codex,
                model: "gpt-6.3-astra".into(),
                effort: Low,
                ..Default::default()
            };
            Target::Home.select(app, choice.clone());
            assert_eq!(StudioDefaults::load(tmp.path()), choice);
            let (_, a) = app.seed_idea_project_for_render("First film").unwrap();
            let (_, b) = app.seed_idea_project_for_render("Second film").unwrap();
            choice.engine = EngineKind::Agy;
            choice.model = "gemini-4-neon-high".into();
            choice.effort = Medium;
            Target::Draft.select(app, choice.clone());
            assert_eq!(app.new_conv_effort, Medium);
            assert_eq!(app.new_conv_model, "gemini-4-neon-medium");
            choice.engine = EngineKind::Claude;
            choice.model = "claude-fable-5-2".into();
            choice.effort = XHigh;
            let first = Target::Chat(a.id);
            first.select(app, choice);
            let stored = vh_ledger::Ledger::open(&app.vault.ledger_path())
                .unwrap()
                .list_conversations()
                .unwrap();
            let updated = stored.iter().find(|c| c.id != b.id).unwrap();
            assert_eq!(updated.model.as_deref(), Some("claude-fable-5-2"));
            assert_eq!(updated.reasoning_effort, High);
            assert_eq!(first.current(app).model, "claude-fable-5-2");
            assert_eq!(first.current(app).effort, High);
            assert_eq!(Target::Chat(b.id).current(app).model, "gpt-6.3-astra");
            assert_eq!(app.studio_defaults.engine, EngineKind::Codex);
        });
    }

    #[gpui::test]
    fn picker_renders_codex_details(cx: &mut gpui::TestAppContext) {
        // Cache loading changes process-wide defaults. Keep this fixture isolated.
        if std::env::var_os("PICKER_UI_CHILD").is_none() {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("picker_renders_codex_details")
                    .env("PICKER_UI_CHILD", "1")
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".cache/clipnic");
        std::fs::create_dir_all(&dir).unwrap();
        let rows = vh_runtime::available_models;
        let cache = serde_json::json!({
            "checked": 1,
            "codex": &rows(EngineKind::Codex)[1..],
            "claude": rows(EngineKind::Claude),
            "agy": rows(EngineKind::Agy),
            "codex_info": {"path": "/opt/bin/codex", "version": "0.9.0", "hint": "GPT-6.3 Astra missing. Update Codex."}
        });
        std::fs::write(dir.join("models.json"), cache.to_string()).unwrap();
        vh_runtime::models::load_cache(tmp.path());
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_studio_theme(true, None, cx);
        });
        let vault = vh_vault::StudioVault::new(tmp.path().to_owned());
        let bus = std::sync::Arc::new(vh_mcp::StudioEventBus::new());
        let (view, win) = cx.add_window_view(|w, cx| StudioApp::new(vault, bus, w, cx));
        view.update_in(win, |app, _, _| {
            app.model_menu_open = true;
            app.model_provider = Some(EngineKind::Codex);
        });
        win.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        for id in [
            "GPT-6.3 Astra missing. Update Codex.",
            "Codex 0.9.0",
            "/opt/bin/codex",
        ] {
            assert!(win.debug_bounds(id).is_some(), "missing menu row {id}");
        }
    }
}
