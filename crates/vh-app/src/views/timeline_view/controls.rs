//! The eight persistent controls below the stage.
use super::update_ui_state;
use crate::assets::icon_svg;
use crate::state::{DrawTool, StudioApp};
use crate::theme::{MONO_FONT, Palette, format_ms};
use crate::views::metrics::*;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(crate) fn render_transport_bar(
    app: &StudioApp,
    total_ms: u64,
    available_width: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let button = |id: &'static str, icon, hint: &'static str| {
        Button::new(id)
            .ghost()
            .size(px(CONTROL_H))
            .rounded(px(RADIUS))
            .icon(icon_svg(icon, ICON, p.text_secondary))
            .accessibility_label(hint)
            .tooltip(hint)
    };
    let compact = available_width < 650.;
    let group = || div().h_flex().items_center().gap(px(if compact { 3. } else { GAP }));
    div()
        .w_full()
        .h(px(TOOLBAR_H))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .border_t_1()
        .border_b_1()
        .border_color(p.hairline_strong)
        .px(px(if compact { 6. } else { GAP_GROUP }))
        .text_size(px(TEXT_BODY))
        .bg(p.canvas)
        .child(
            group()
                .flex_1()
                .child(
                    button("tl-razor-split", "icons/scissors.svg", "Split (S)")
                        .when(!compact, |b| b.w_auto().label("Split"))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.timeline_split_at_playhead();
                            cx.notify();
                        })),
                )
                .child(
                    button("tl-undo-btn", "icons/undo-2.svg", "Undo (Ctrl+Z)").on_click(
                        cx.listener(|app, _, _, cx| {
                            app.timeline_undo();
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    button("tl-redo-btn", "icons/redo-2.svg", "Redo (Ctrl+Shift+Z)").on_click(
                        cx.listener(|app, _, _, cx| {
                            app.timeline_redo();
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(
            group()
                .child(
                    Button::new("tl-play-toggle")
                        .primary()
                        .size(px(CONTROL_H))
                        .rounded_full()
                        .icon(icon_svg(
                            if app.is_playing {
                                "icons/pause.svg"
                            } else {
                                "icons/play.svg"
                            },
                            ICON,
                            p.primary_fg,
                        ))
                        .accessibility_label("Play or pause")
                        .tooltip("Play or pause (Space)")
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.toggle_play();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(TEXT_META))
                        .text_color(p.text)
                        .child(format!(
                            "{} / {}",
                            format_ms(app.playhead_ms),
                            format_ms(total_ms)
                        )),
                ),
        )
        .child(
            group()
                .flex_1()
                .justify_end()
                .child(
                    button("annotate", "icons/pencil.svg", "Annotate")
                        .when(!compact, |b| b.w_auto().label("Annotate"))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.active_tool = DrawTool::Select;
                            update_ui_state(|ui| ui.annotating = !ui.annotating);
                            cx.notify();
                        })),
                )
                .child(div().w(px(1.)).h(px(16.)).bg(p.hairline_strong))
                .child(
                    button("zoom-out", "icons/minus.svg", "Zoom out").on_click(cx.listener(
                        |app, _, _, cx| {
                            app.timeline_zoom = (app.timeline_zoom - 0.25).max(0.5);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("zoom-in", "icons/plus.svg", "Zoom in").on_click(cx.listener(
                        |app, _, _, cx| {
                            app.timeline_zoom = (app.timeline_zoom + 0.25).min(3.);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button(
                        "tl-fullscreen",
                        if app.fullscreen_preview {
                            "icons/minimize-2.svg"
                        } else {
                            "icons/maximize-2.svg"
                        },
                        "Full screen (F)",
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.fullscreen_preview = !app.fullscreen_preview;
                        cx.notify();
                    })),
                ),
        )
}
