//! Live progress below the stage. Shot details stay in the right panel.
//! One tile per shot plus sound, a head with what is happening, "3 of 6 shots ready" and the
//! overall time, "Stop all", and "Redo with a note" on a finished shot.

use crate::assets::icon_svg;
use crate::production::{ProductionTile, TileState, head_line, tiles};
use crate::state::StudioApp;
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::subtle_button;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const TILE_W: f32 = 132.0;
const THUMB_H: f32 = 74.0;

fn state_color(state: TileState, p: Palette) -> Hsla {
    match state {
        TileState::Waiting | TileState::Stopped => p.text_muted,
        TileState::Making | TileState::Checking => p.dot_blue,
        TileState::Ready => p.dot_green,
        TileState::NeedsFix => p.dot_amber,
        TileState::ToolProblem => p.dot_rose,
    }
}

fn render_tile(
    app: &StudioApp,
    t: &ProductionTile,
    live: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let thumb = t
        .output
        .as_ref()
        .and_then(|rel| app.media_bin_thumbs.get(rel).cloned());
    let color = state_color(t.state, p);
    let redo_open = app.redo_note_shot.as_deref() == Some(t.id.as_str());
    let can_redo = t.is_shot && t.state.can_redo() && !live;
    let tile_id = t.id.clone();

    div()
        .id(SharedString::from(format!("prod-tile-{}", t.id)))
        .when(can_redo, |el|el.cursor_pointer().focusable().tab_stop(true)
            .on_click(cx.listener(move |app,_,window,cx|{
                app.open_redo_note(&tile_id,window,cx);
                cx.notify();
            })))
        .w(px(TILE_W))
        .flex_shrink_0()
        .v_flex()
        .gap(px(4.0))
        .p(px(5.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(if redo_open { p.primary } else { p.hairline })
        .bg(p.surface)
        .child(
            div()
                .w_full()
                .h(px(THUMB_H))
                .rounded(px(6.0))
                .overflow_hidden()
                .bg(p.well)
                .flex()
                .items_center()
                .justify_center()
                .map(|el| match thumb {
                    Some(im) => el.child(app.media_image(im).size_full().object_fit(ObjectFit::Cover)),
                    None => el.child(icon_svg(
                        if t.is_shot {
                            "icons/film.svg"
                        } else {
                            "icons/music.svg"
                        },
                        16.0,
                        p.text_muted,
                    )),
                }),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_medium()
                        .text_color(p.text)
                        .truncate()
                        .child(t.label.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text_muted)
                        .child(t.elapsed.clone()),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(5.0))
                .child(div().size(px(6.0)).rounded_full().flex_shrink_0().bg(color))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .child(t.state.words()),
                ),
        )
        .child(
            div()
                .h(px(15.0))
                .text_size(px(10.5))
                .text_color(p.text_muted)
                .truncate()
                .child(
                    t.fix
                        .clone()
                        .map(|f| format!("Note: {f}"))
                        .or(t.last_step.clone())
                        .unwrap_or_default(),
                ),
        )
        .when(can_redo, |el| el.child(div().text_size(px(12.)).text_color(p.text_secondary)
            .child("Redo with a note")))
        .into_any_element()
}

pub fn render_production_strip(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<AnyElement> {
    let (slug, production) = app.production_view.as_ref()?;
    if app.selected_slug.as_ref() != Some(slug) {
        return None;
    }
    if !production.state.is_live() && production.state != vh_produce::ProductionState::Stopped {
        return None;
    }
    let open = app.inspector_open && app.inspector_tab == crate::state::InspectorTab::Director;
    let (head, elapsed) = head_line(production);
    let shots = production
        .units
        .iter()
        .filter(|u| u.kind == vh_produce::UnitKind::Shot);
    let total = shots.clone().count().max(1);
    let ready = shots.filter(|u| u.state.is_good()).count();
    Some(
        div()
            .w_full()
            .h(px(super::metrics::TOOLBAR_H))
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .px(px(16.))
            .gap(px(8.))
            .text_size(px(14.))
            .text_color(p.text)
            .child(
                div()
                    .size(px(8.))
                    .rounded_full()
                    .bg(if production.state.is_live() {
                        p.dot_blue
                    } else {
                        p.dot_amber
                    }),
            )
            .child(div().truncate().child(head))
            .child(
                div().w(px(128.)).h(px(4.)).bg(p.surface_active).child(
                    div()
                        .h_full()
                        .w(relative(ready as f32 / total as f32))
                        .bg(p.dot_blue),
                ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(elapsed),
            )
            .when(
                production.state == vh_produce::ProductionState::Stopped,
                |el| {
                    el.child(
                        subtle_button("prod-continue", p)
                            .child("Continue")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.start_full_production();
                                cx.notify();
                            })),
                    )
                },
            )
            .child(
                subtle_button("prod-fold", p)
                    .child(if open { "Hide shots" } else { "Show shots" })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.show_inspector(if open {
                            crate::state::InspectorTab::Chat
                        } else {
                            crate::state::InspectorTab::Director
                        });
                        app.production_strip_fold = Some(open);
                        app.confirm_stop = None;
                        cx.notify();
                    })),
            )
            .into_any_element(),
    )
}

pub(super) fn render_shot_progress(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<AnyElement> {
    let (slug, production) = app.production_view.as_ref()?;
    if Some(slug) != app.selected_slug.as_ref() {
        return None;
    }
    let live = production.state.is_live();
    let folded = app.production_strip_folded() && !live;
    let target = (slug.clone(), production.production_id.clone());
    let confirming = app.confirm_stop.as_ref() == Some(&target);
    let all = tiles(production);
    let redo_label = app.redo_note_shot.as_ref().map(|id| {
        all.iter()
            .find(|t| &t.id == id)
            .map_or_else(|| id.clone(), |t| t.label.clone())
    });
    let tile_els: Vec<AnyElement> = if folded {
        Vec::new()
    } else {
        all.into_iter()
            .map(|t| render_tile(app, &t, live, p, cx))
            .collect()
    };

    Some(
        div()
            .id("production-strip")
            .w_full()
            .flex_shrink_0()
            .v_flex()
            .gap(px(6.0))
            .p(px(8.0))
            .rounded(px(10.0))
            .bg(p.surface_subtle)
            .border_1()
            .border_color(p.hairline)
            .when(live, |el| {
                el.child(
                    div()
                        .v_flex()
                        .gap(px(4.))
                        .when(confirming, |el| {
                            el.child(format!("Stop all shots for {}?", slug.as_str()))
                        })
                        .child(
                            div()
                                .h_flex()
                                .gap(px(8.))
                                .child(
                                    subtle_button("prod-stop", p)
                                        .child(if confirming {
                                            "Confirm stop"
                                        } else {
                                            "Stop all"
                                        })
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            if app.selected_slug.as_ref() != Some(&target.0)
                                                || !app.production_view.as_ref().is_some_and(
                                                    |(s, run)| {
                                                        s == &target.0
                                                            && run.production_id == target.1
                                                            && run.state.is_live()
                                                    },
                                                )
                                            {
                                                app.confirm_stop = None;
                                            } else if confirming
                                                && app.confirm_stop.as_ref() == Some(&target)
                                            {
                                                app.confirm_stop = None;
                                                app.stop_production();
                                            } else {
                                                app.confirm_stop = Some(target.clone());
                                            }
                                            cx.notify();
                                        })),
                                )
                                .when(confirming, |el| {
                                    el.child(
                                        subtle_button("prod-cancel-stop", p)
                                            .child("Cancel")
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.confirm_stop = None;
                                                cx.notify();
                                            })),
                                    )
                                }),
                        ),
                )
            })
            .when(!live, |el| {
                el.child(
                    subtle_button("prod-tiles", p)
                        .child(if folded {
                            "Show finished shots"
                        } else {
                            "Hide finished shots"
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.production_strip_fold = Some(!folded);
                            cx.notify();
                        })),
                )
            })
            .when(!folded, |el| {
                el.child(
                    div()
                        .id("production-tiles")
                        .w_full()
                        .h_flex()
                        .gap(px(6.0))
                        .overflow_x_scrollbar()
                        .children(tile_els),
                )
            })
            .when_some(redo_label.filter(|_| !folded), |el, label| {
                el.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.0))
                                .text_color(p.text_secondary)
                                .child(format!("Note for {label}")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.0))
                                .rounded(px(7.0))
                                .bg(p.well)
                                .child(Input::new(&app.redo_note_input).appearance(false)),
                        )
                        .child(
                            subtle_button("prod-redo-go", p)
                                .flex_shrink_0()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_redo_note(window, cx);
                                }))
                                .child("Redo"),
                        )
                        .child(
                            div()
                                .id("prod-redo-cancel")
                                .size(px(22.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.surface_hover))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.redo_note_shot = None;
                                    cx.notify();
                                }))
                                .child(icon_svg("icons/x.svg", 11.5, p.text_muted)),
                        ),
                )
            })
            .into_any_element(),
    )
}
