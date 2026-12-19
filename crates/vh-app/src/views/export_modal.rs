use super::metrics::{CONTROL_H, GAP, GAP_GROUP, GAP_SECTION, ICON, TEXT_BODY, TEXT_META};
use ExportPresetKind::{
    AudioWavMaster, KdenliveMlt, OtioJson, ResolveFcpxml, VerticalShort9x16, Youtube4kMaster,
    Youtube1080pFast,
};

use crate::assets::icon_svg;
use crate::state::StudioApp;
use crate::theme::{Palette, format_ms};
use crate::views::primitives::{borderless_trigger, card_surface, primary_button};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vh_edl::ExportPresetKind;

fn pill_switch(id: &'static str, on: bool, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(38.0))
        .h(px(22.0))
        .p(px(3.0))
        .rounded_full()
        .cursor_pointer()
        .bg(if on {
            p.dot_green
        } else {
            Hsla::from(rgb(0x46_4650))
        })
        .flex()
        .items_center()
        .justify_end()
        .when(!on, Styled::justify_start)
        .child(div().size(px(16.0)).rounded_full().bg(if on {
            Hsla::from(rgb(0xff_ffff))
        } else {
            Hsla::from(rgb(0xd4_d4dc))
        }))
}

pub fn render_export_modal(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<AnyElement> {
    if !app.export_modal_open {
        return None;
    }

    let header = div()
        .h_flex()
        .items_center()
        .justify_between()
        .child(div().text_size(px(20.)).font_semibold().child("Export"))
        .child(
            borderless_trigger("export-close-btn", false, p)
                .size(px(CONTROL_H))
                .child(icon_svg("icons/x.svg", ICON, p.text_secondary))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.export_modal_open = false;
                    app.export_error = None;
                    cx.notify();
                })),
        );
    let card = card_surface(p)
        .id("export-modal-card")
        .w(px(480.))
        .max_h_full()
        .overflow_hidden()
        .p(px(GAP_SECTION))
        .bg(p.frame)
        .occlude()
        .shadow_2xl()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .v_flex()
        .gap(px(GAP_GROUP))
        .text_size(px(TEXT_BODY))
        .text_color(p.text)
        .child(header.flex_shrink_0())
        .child(export_body(app, p, cx));
    Some(
        div()
            .id("export-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(hsla(0., 0., 0., 0.64))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    app.export_modal_open = false;
                    app.export_error = None;
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element(),
    )
}

type Choice = (ExportPresetKind, &'static str, &'static str);
const VIDEO: [Choice; 3] = [
    (Youtube1080pFast, "YouTube", "Full HD video in 1080p"),
    (
        Youtube4kMaster,
        "YouTube 4K",
        "More detail for large screens",
    ),
    (
        VerticalShort9x16,
        "Shorts and Reels",
        "Vertical video in 9:16",
    ),
];
const MORE: [Choice; 4] = [
    (AudioWavMaster, "Sound only", "Stereo WAV at 48 kHz"),
    (
        ResolveFcpxml,
        "DaVinci Resolve",
        "Clips, markers and notes in FCPXML",
    ),
    (KdenliveMlt, "Kdenlive", "Editable multitrack project"),
    (OtioJson, "OpenTimelineIO", "Timeline for other editors"),
];

fn preset(width: u32, height: u32, last: Option<ExportPresetKind>) -> ExportPresetKind {
    last.unwrap_or(if height > width {
        VerticalShort9x16
    } else {
        Youtube1080pFast
    })
}

impl StudioApp {
    pub fn open_export_modal(&mut self) {
        self.stop_playback_streams();
        let tl = &self.timeline_history.current.timeline;
        let last = self
            .selected_slug
            .as_ref()
            .and_then(|s| self.export_presets.get(s))
            .copied();
        self.selected_export_preset = preset(tl.width, tl.height, last);
        self.export_more = false;
        self.export_result = false;
        self.export_modal_open = true;
    }
}

fn choices(
    rows: &[Choice],
    selected: ExportPresetKind,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    div()
        .v_flex()
        .rounded(px(10.))
        .overflow_hidden()
        .bg(p.surface)
        .children(rows.iter().map(|&(kind, title, detail)| {
            let active = kind == selected;
            borderless_trigger(title, active, p)
                .rounded_none()
                .px(px(12.))
                .h(px(52.))
                .justify_between()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.selected_export_preset = kind;
                    cx.notify();
                }))
                .child(
                    div()
                        .v_flex()
                        .child(div().font_medium().text_color(p.text).child(title))
                        .child(
                            div()
                                .text_size(px(TEXT_META))
                                .text_color(p.text_secondary)
                                .child(detail),
                        ),
                )
                .when(active, |el| {
                    el.child(icon_svg("icons/check.svg", 16., p.text))
                })
        }))
}

pub(crate) fn cancel_button(
    app: &StudioApp,
    id: &'static str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<Stateful<Div>> {
    let job = app.export_handle.clone()?;
    job.running().then(|| {
        borderless_trigger(id, false, p)
            .h(px(CONTROL_H))
            .child("Cancel")
            .on_click(cx.listener(move |app, _, _, cx| {
                app.cancel_export(&job);
                cx.notify();
            }))
    })
}

fn export_body(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    let body = div().v_flex().gap(px(GAP_GROUP)).flex_shrink_0();
    let row = || {
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .min_h(px(CONTROL_H))
    };
    let main = |id: &'static str| {
        primary_button(id, p)
            .h(px(CONTROL_H))
            .text_size(px(TEXT_BODY))
    };
    let quiet = |id: &'static str| borderless_trigger(id, false, p).h(px(CONTROL_H));
    if app.export_in_progress {
        let pct = (app.export_progress * 100.).round() as u32;
        let label = if app.export_owner == app.selected_slug {
            "Exporting"
        } else {
            "Exporting another video"
        };
        return body.child(
            row()
                .child(format!("{label} {pct}%"))
                .children(cancel_button(app, "export-cancel", p, cx)),
        );
    }
    let last = app
        .selected_slug
        .as_ref()
        .and_then(|s| app.last_exports.get(s));
    if let Some(path) = last.filter(|_| app.export_result).cloned() {
        let folder = path.parent().unwrap_or(&path).to_owned();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let play = if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("mp4" | "wav")
        ) {
            "Play"
        } else {
            "Open"
        };
        return body
            .child(div().text_color(p.text_secondary).child("Export complete"))
            .child(div().text_size(px(18.)).font_medium().child(name))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(GAP))
                    .child(
                        main("export-play")
                            .child(play)
                            .on_click(cx.listener(move |app, _, _, _| app.open_output(&path))),
                    )
                    .child(
                        quiet("export-folder")
                            .child("Show in folder")
                            .on_click(cx.listener(move |app, _, _, _| app.open_output(&folder))),
                    )
                    .child(
                        quiet("export-again")
                            .child("Export again")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.open_export_modal();
                                cx.notify();
                            })),
                    ),
            );
    }
    let selected = app.selected_export_preset;
    let extra = MORE.iter().find(|c| c.0 == selected);
    let video = extra.is_none();
    let tl = &app.timeline_history.current.timeline;
    let count = tl.video_clips.len();
    let noun = if count == 1 { "clip" } else { "clips" };
    let dest = app
        .selected_slug
        .as_ref()
        .map_or_else(String::new, |s| format!("{s}/"));
    let options = body
        .child(choices(&VIDEO, selected, p, cx))
        .when(video, |el| {
            el.child(row().px(px(8.)).child("Captions on the video").child(
                pill_switch("exp-burn-caps-switch", app.export_burn_captions, p).on_click(
                    cx.listener(|app, _, _, cx| {
                        app.export_burn_captions = !app.export_burn_captions;
                        cx.notify();
                    }),
                ),
            ))
            .when(
                app.export_burn_captions && !tl.is_track_visible("T1"),
                |el| {
                    el.child(
                        div()
                            .text_color(p.warning_text)
                            .child("Show the Captions track to include captions."),
                    )
                },
            )
        })
        .child(
            quiet("export-more")
                .child(icon_svg(
                    if app.export_more {
                        "icons/chevron-down.svg"
                    } else {
                        "icons/chevron-right.svg"
                    },
                    16.,
                    p.text_secondary,
                ))
                .child("More")
                .when_some(extra.filter(|_| !app.export_more), |el, c| el.child(c.1))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.export_more = !app.export_more;
                    cx.notify();
                })),
        )
        .when(app.export_more, |el| {
            el.child(choices(&MORE, selected, p, cx))
                .when(video, |el| {
                    el.child(
                        row()
                            .px(px(8.))
                            .child(if app.nvenc_supported {
                                "Graphics card encoding"
                            } else {
                                "Graphics card encoding unavailable"
                            })
                            .child(
                                pill_switch(
                                    "exp-nvenc-switch",
                                    app.export_use_nvenc && app.nvenc_supported,
                                    p,
                                )
                                .when(!app.nvenc_supported, |s| s.opacity(0.45).cursor_default())
                                .when(app.nvenc_supported, |s| {
                                    s.on_click(cx.listener(|app, _, _, cx| {
                                        app.export_use_nvenc = !app.export_use_nvenc;
                                        cx.notify();
                                    }))
                                }),
                            ),
                    )
                })
                .child(
                    row()
                        .child(
                            quiet("exp-delivery-pack")
                                .child("Save Delivery Folder")
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.export_modal_open = false;
                                    app.export_error = None;
                                    app.trigger_deliver();
                                    cx.notify();
                                })),
                        )
                        .when(last.is_some(), |el| {
                            el.child(quiet("export-last").child("Last export").on_click(
                                cx.listener(|app, _, _, cx| {
                                    app.export_result = true;
                                    cx.notify();
                                }),
                            ))
                        }),
                )
        })
        .when_some(app.export_error.clone(), |el, error| {
            el.child(
                div()
                    .text_color(p.warning_text)
                    .child(format!("Export failed. {error}")),
            )
        });
    div()
        .v_flex()
        .min_h_0()
        .gap(px(GAP_GROUP))
        .child(
            div()
                .id("export-options")
                .min_h_0()
                .overflow_y_scroll()
                .child(options),
        )
        .child(
            div()
                .v_flex()
                .flex_shrink_0()
                .gap(px(GAP_GROUP))
                .child(
                    div()
                        .text_size(px(TEXT_META))
                        .text_color(p.text_secondary)
                        .debug_selector(|| "cut-summary".into())
                        .child(format!(
                            "{count} {noun} · {} · Saves to {dest}deliverables/",
                            format_ms(app.effective_total_duration_ms())
                        )),
                )
                .child(
                    div().h_flex().justify_end().child(
                        main("exp-start-render")
                            .debug_selector(|| "exp-start-render".into())
                            .child("Export")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.trigger_timeline_export();
                                cx.notify();
                            })),
                    ),
                ),
        )
}

#[core::prelude::v1::test]
fn shape_sets_only_the_first_export_choice() {
    assert_eq!(preset(1080, 1920, None), VerticalShort9x16);
    assert_eq!(preset(1920, 1080, None), Youtube1080pFast);
    for (kind, _, _) in VIDEO.into_iter().chain(MORE) {
        assert_eq!(preset(1080, 1920, Some(kind)), kind);
    }
}
