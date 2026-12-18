//! Secondary timeline lanes:
//! - `V2` overlays with lock/visibility handling
//! - `A1` stitched audio waveform with cut-seam dividers and solo/mute dimming
//! - `SOUNDS` (`A2`) SFX/music bed clips plus live-tap `Tap SFX` quick-tap strip
//! - `VOICE` line-by-line voiceover script blocks aligned along the timeline
//! - `T1` captions / pinned frame notes lane.

use super::{
    SOUNDS_LANE_HEIGHT_PX, TAP_SFX_PRESETS, TRACK_INSET_LEFT_PX, TRACK_INSET_RIGHT_PX,
    TimelineUiState, TrackKind, VoRecordState, build_voice_script_blocks, update_ui_state,
};
use crate::assets::icon_svg;
use crate::state::StudioApp;
use crate::theme::{MONO_FONT, Palette, format_ms};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(super) fn render_overlay_track(
    app: &StudioApp,
    ui: &TimelineUiState,
    dur_f: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let timeline = &app.timeline_history.current.timeline;
    let flags = ui.track_flags(TrackKind::V2);
    let lane_opacity = ui.track_lane_opacity(TrackKind::V2);
    let locked = flags.locked;

    div()
        .w_full()
        .h(px(super::lane_height(app)))
        .rounded(px(6.0))
        .bg(p.well)
        .relative()
        .overflow_hidden()
        .opacity(lane_opacity)
        .when(locked, |el| {
            el.border_1().border_color(p.dot_amber.opacity(0.30))
        })
        .when(timeline.overlays.is_empty(), |el| {
            el.pl(px(TRACK_INSET_LEFT_PX))
                .pr(px(TRACK_INSET_RIGHT_PX))
                .h_flex()
                .items_center()
                .text_size(px(10.0))
                .text_color(p.text_muted)
                .child("Titles and pictures on top \u{00b7} click + to add")
        })
        .when(!timeline.overlays.is_empty(), |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(TRACK_INSET_LEFT_PX))
                    .right(px(TRACK_INSET_RIGHT_PX))
                    .children(timeline.overlays.iter().enumerate().map(|(i, ov)| {
                        let oid = ov.overlay_id.clone();
                        let lf = (ov.start_ms as f32 / dur_f).clamp(0.0, 0.92);
                        let wf = super::track_width(ov.duration_ms as f32 / dur_f, 0.10, lf);
                        div()
                            .id(SharedString::from(format!("tl-v2-ov-{i}")))
                            .absolute()
                            .top(px(2.0))
                            .bottom(px(2.0))
                            .left(relative(lf))
                            .w(relative(wf))
                            .px(px(7.0))
                            .rounded(px(5.0))
                            .bg(p.surface_elevated)
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(p.text_secondary)
                                    .truncate()
                                    .child(ov.source_or_text.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("tl-v2-del-{i}")))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        if locked {
                                            this.show_notice("Track V2 is locked");
                                        } else {
                                            this.timeline_remove_overlay(&oid);
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon_svg("icons/x.svg", 10.5, p.text_muted)),
                            )
                    })),
            )
        })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_audio_waveform_track(
    app: &StudioApp,
    ui: &TimelineUiState,
    total_ms: u64,
    starts: &[u64],
    dur_f: f32,
    vis_min_frac: f32,
    vis_max_frac: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let flags = ui.track_flags(TrackKind::A1);
    let lane_opacity = ui.track_lane_opacity(TrackKind::A1);
    let effectively_muted = ui.is_track_effectively_muted(TrackKind::A1);
    let max_a = app.waveform_peaks.iter().copied().fold(0.0_f32, f32::max);
    let seam_range =
        super::visible_seam_range(starts, dur_f, 0.02, 0.98, vis_min_frac, vis_max_frac);

    let waveform_body: AnyElement = if app.waveform_peaks.is_empty() || max_a < 0.015 {
        div()
            .flex_1()
            .h_flex()
            .items_center()
            .child(div().w_full().h(px(1.0)).bg(p.hairline_strong))
            .into_any_element()
    } else {
        let count = app.waveform_peaks.len().max(1) as u64;
        div()
            .flex_1()
            .h_full()
            .h_flex()
            .items_center()
            .gap(px(1.5))
            .children(app.waveform_peaks.iter().enumerate().map(|(i, &amp)| {
                let norm = (amp / max_a).clamp(0.0, 1.0);
                let h = (norm * 20.0).max(2.0);
                let played =
                    app.playhead_ms > 0 && ((i as u64 * total_ms) / count) < app.playhead_ms;
                div()
                    .flex_1()
                    .h(px(h))
                    .rounded(px(1.0))
                    .bg(if played {
                        p.text_secondary.opacity(0.84)
                    } else {
                        p.text_muted.opacity(0.45)
                    })
            }))
            .into_any_element()
    };

    div().group("sound-presets")
        .on_mouse_down(MouseButton::Left, cx.listener(|app, ev: &MouseDownEvent, _, cx| {
            app.click_timeline(ev);
            cx.notify();
        }))
        .w_full()
        .h(px(super::lane_height(app)))
        .pl(px(TRACK_INSET_LEFT_PX))
        .pr(px(TRACK_INSET_RIGHT_PX))
        .rounded(px(6.0))
        .bg(p.well)
        .relative()
        .h_flex()
        .items_center()
        .opacity(lane_opacity)
        .when(flags.locked, |el| {
            el.border_1().border_color(p.dot_amber.opacity(0.30))
        })
        .child(
            div()
                .flex_1()
                .h_full()
                .relative()
                .h_flex()
                .items_center()
                .child(waveform_body)
                .children(seam_range.map(|i| {
                    let seam_frac = (starts[i] as f32 / dur_f).clamp(0.02, 0.98);
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(seam_frac))
                        .w(px(1.0))
                        .bg(p.hairline_strong)
                })),
        )
        .when(flags.solo || effectively_muted, |el| {
            el.child(
                div()
                    .absolute()
                    .right(px(6.0))
                    .top(px(4.0))
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(if flags.solo {
                        p.dot_blue.opacity(0.20)
                    } else {
                        p.dot_amber.opacity(0.18)
                    })
                    .font_family(MONO_FONT)
                    .text_size(px(8.5))
                    .text_color(if flags.solo { p.dot_blue } else { p.dot_amber })
                    .child(if flags.solo { "SOLO" } else { "MUTED" }),
            )
        })
        .child(div().absolute().left(px(8.)).top_0().h_flex().gap(px(4.)).items_center()
            .children(TAP_SFX_PRESETS.into_iter().map(|preset| {
                super::borderless_trigger(SharedString::from(format!("preset-{preset}")),false,p)
                    .h(px(17.)).py_0().focusable().tab_stop(true).opacity(0.).bg(p.surface)
                    .group_hover("sound-presets",|s|s.opacity(1.))
                    .focus_visible(|s|s.opacity(1.)).text_size(px(12.)).child(preset)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |app,_,_,cx|{
                        if super::read_timeline_track_flags(&app.timeline_history.current.timeline,TrackKind::Sounds).locked {
                            app.show_notice("Effects are locked");
                        } else {
                            update_ui_state(|ui|ui.add_tap_sfx_cue(preset,app.playhead_ms));
                        }
                        cx.notify();
                    }))
            })))
}

pub(super) fn render_sounds_track(
    app: &StudioApp,
    ui: &TimelineUiState,
    dur_f: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let timeline = &app.timeline_history.current.timeline;
    let flags = ui.track_flags(TrackKind::Sounds);
    let lane_opacity = ui.track_lane_opacity(TrackKind::Sounds);
    let locked = flags.locked;
    let has_any_sound = !timeline.audio_tracks.is_empty() || !ui.tap_sfx_cues.is_empty();
    div()
        .on_mouse_down(MouseButton::Left, cx.listener(|app, ev: &MouseDownEvent, _, cx| {
            app.click_timeline(ev);
            cx.notify();
        }))
        .w_full()
        .h(px(SOUNDS_LANE_HEIGHT_PX))
        .pt(px(2.0))
        .pb(px(6.0))
        .px(px(2.0))
        .rounded(px(6.0))
        .bg(p.well)
        .v_flex()
        .justify_between()
        .gap(px(2.0))
        .opacity(lane_opacity)
        .when(locked, |el| {
            el.border_1().border_color(p.dot_amber.opacity(0.30))
        })
        // Top 23px time-aligned row: A2 music/SFX bed clips + live-tap SFX cue pills
        .child(
            div()
                .w_full()
                .h_full()
                .relative()
                .overflow_hidden()
                .when(!has_any_sound, |el| {
                    el.pl(px(TRACK_INSET_LEFT_PX - 2.0))
                        .pr(px(TRACK_INSET_RIGHT_PX - 2.0))
                        .h_flex()
                        .items_center()
                        .text_size(px(9.5))
                        .text_color(p.text_muted)
                        .child("Sound effects and music \u{00b7} tap one below to place it at the playhead")
                })
                .when(has_any_sound, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(TRACK_INSET_LEFT_PX - 2.0))
                            .right(px(TRACK_INSET_RIGHT_PX - 2.0))
                            .children(timeline.audio_tracks.iter().enumerate().map(|(i, tr)| {
                                let lf = (tr.start_ms as f32 / dur_f).clamp(0.0, 0.84);
                                let wf = super::track_width(tr.duration_ms as f32 / dur_f, 0.16, lf);
                                let agent_touched = app.agent_touched_clips.contains(&tr.track_id);
                                let track_id_click = tr.track_id.clone();
                                div()
                                    .id(SharedString::from(format!("tl-a2-{i}")))
                                    .absolute()
                                    .top(px(1.0))
                                    .bottom(px(1.0))
                                    .left(relative(lf))
                                    .w(relative(wf))
                                    .px(px(6.0))
                                    .rounded(px(5.0))
                                    .bg(p.surface_elevated)
                                    .border_1()
                                    .border_color(if agent_touched {
                                        p.primary
                                    } else {
                                        p.hairline
                                    })
                                    .h_flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                            cx.stop_propagation();
                                            this.agent_touched_clips.remove(&track_id_click);
                                            this.click_timeline(ev);
                                            cx.notify();
                                        }),
                                    )
                                    .child(icon_svg("icons/music.svg", 10.5, p.text_muted))
                                    .when_some(app.steering.chips.get(&tr.track_id), |el, (agent, _)| {
                                        el.child(div().absolute().right(px(3.)).top(px(1.)).child(
                                            crate::views::primitives::specialist_avatar(app, agent, 18., p),
                                        ))
                                    })
                                    .when(agent_touched, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.5))
                                                .py(px(0.5))
                                                .rounded(px(4.0))
                                                .bg(p.surface_active)
                                                .border_1()
                                                .border_color(p.hairline_strong)
                                                .h_flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .flex_shrink_0()
                                                .child(
                                                    div()
                                                        .size(px(4.0))
                                                        .rounded_full()
                                                        .bg(p.dot_green)
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(8.5))
                                                        .font_medium()
                                                        .text_color(p.text)
                                                        .whitespace_nowrap()
                                                        .child("Agent"),
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .line_height(px(16.))
                                            .text_color(p.text_secondary)
                                            .truncate()
                                            .child(tr.label.clone()),
                                    )
                            }))
                            .children(ui.tap_sfx_cues.iter().enumerate().map(|(i, cue)| {
                                let lf = (cue.ms as f32 / dur_f).clamp(0.0, 0.90);
                                let target_ms = cue.ms;
                                let kind_seek = cue.kind.clone();
                                let kind_rm = cue.kind.clone();
                                let id_rm = cue.id.clone();

                                let cue_id = cue.id.clone();
                            let selected = ui.selected_cue.as_deref() == Some(cue.id.as_str());
                            div()
                                    .id(SharedString::from(format!("tl-sfx-cue-{i}")))
                                    .absolute()
                                    .top(px(2.0))
                                    .bottom(px(2.0))
                                    .left(relative(lf))
                                    .px(px(5.5))
                                    .rounded(px(4.5))
                                    .bg(p.surface_active)
                                    .border_1()
                                    .border_color(p.dot_amber.opacity(0.55))
                                    .h_flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.surface_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                            cx.stop_propagation();
                                            update_ui_state(|ui|ui.selected_cue=Some(cue_id.clone()));
                                    this.click_timeline(ev);
                                            this.show_notice(format!(
                                                "SFX '{}' @ {}",
                                                kind_seek,
                                                format_ms(target_ms)
                                            ));
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, _, _w, cx| {
                                            cx.stop_propagation();
                                            if locked {
                                                this.show_notice("Track SOUNDS is locked");
                                            } else if update_ui_state(|state| {
                                                state.remove_tap_sfx_cue(&id_rm)
                                            }) {
                                                this.show_notice(format!(
                                                    "Removed SFX cue '{kind_rm}'"
                                                ));
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child(icon_svg("icons/zap.svg", 9.5, p.dot_amber))
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_size(px(9.0))
                                            .text_color(p.text)
                                            .child(cue.kind.clone()),
                                    )
                            .when(selected, |el| el.child(remove_cue(TrackKind::Sounds, cue.id.clone(), p, cx)))
                    })),
                    )
                }),
        )
}

pub(super) fn render_voice_track(
    app: &StudioApp,
    ui: &TimelineUiState,
    total_ms: u64,
    dur_f: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let flags = ui.track_flags(TrackKind::Voice);
    let lane_opacity = ui.track_lane_opacity(TrackKind::Voice);
    let locked = flags.locked;
    let recording = ui.vo_record_state == VoRecordState::Recording;
    let blocks = build_voice_script_blocks(
        &app.scenes,
        &app.edited_words(),
        &ui.voice_blocks,
        total_ms,
    );

    div()
        .w_full()
        .h(px(super::lane_height(app)))
        .rounded(px(6.0))
        .bg(p.well)
        .relative()
        .overflow_hidden()
        .opacity(lane_opacity)
        .when(recording, |el| {
            el.border_1().border_color(p.dot_rose.opacity(0.65))
        })
        .when(!recording && locked, |el| {
            el.border_1().border_color(p.dot_amber.opacity(0.30))
        })
        .when(blocks.is_empty(), |el| {
            el.pl(px(TRACK_INSET_LEFT_PX))
                .pr(px(TRACK_INSET_RIGHT_PX))
                .h_flex()
                .items_center()
                .gap(px(5.0))
                .child(icon_svg("icons/audio-lines.svg", 10.5, p.text_muted))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(p.text_muted)
                        .truncate()
                        .child("Voice \u{00b7} click + to add a line, or mark a voice placeholder"),
                )
        })
        .when(!blocks.is_empty(), |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(TRACK_INSET_LEFT_PX))
                    .right(px(TRACK_INSET_RIGHT_PX))
                    .children(blocks.into_iter().enumerate().map(|(i, block)| {
                        let lf = (block.start_ms as f32 / dur_f).clamp(0.0, 0.92);
                        let wf = super::track_width(block.duration_ms as f32 / dur_f, 0.08, lf);
                        let end_ms = block.start_ms.saturating_add(block.duration_ms);
                        let is_selected =
                            ui.selected_voice_block_id.as_deref() == Some(block.id.as_str())
                                || (app.playhead_ms >= block.start_ms && app.playhead_ms < end_ms);
                        let start_ms = block.start_ms;
                        let block_id_sel = block.id.clone();
                        let block_id_rm = block.id.clone();
                        let is_custom = block.id.starts_with("vo-line-");
                        let text_label = block.text.clone();
                        let text_notice = block.text.clone();

                        let cue_id = block.id.clone();
                            let selected = ui.selected_cue.as_deref() == Some(block.id.as_str());
                            div()
                            .id(SharedString::from(format!("tl-voice-blk-{i}")))
                            .absolute()
                            .top(px(2.0))
                            .bottom(px(2.0))
                            .left(relative(lf))
                            .w(relative(wf))
                            .px(px(6.0))
                            .rounded(px(5.0))
                            .bg(if is_selected {
                                p.surface_active
                            } else {
                                p.surface_elevated
                            })
                            .border_1()
                            .border_color(if is_selected {
                                p.dot_blue.opacity(0.65)
                            } else {
                                p.hairline
                            })
                            .h_flex()
                            .items_center()
                            .gap(px(4.5))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.surface_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _w, cx| {
                                    cx.stop_propagation();
                                    let sid = block_id_sel.clone();
                                    update_ui_state(|state| {
                                        state.selected_voice_block_id = Some(sid);
                                    });
                                    update_ui_state(|ui|ui.selected_cue=Some(cue_id.clone()));
                                    this.seek_to(start_ms);
                                    this.show_notice(format!(
                                        "VOICE '{}' @ {}",
                                        text_notice,
                                        format_ms(start_ms)
                                    ));
                                    cx.notify();
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, _w, cx| {
                                    cx.stop_propagation();
                                    if !is_custom {
                                        return;
                                    }
                                    if locked {
                                        this.show_notice("Track VOICE is locked");
                                    } else if update_ui_state(|state| {
                                        state.remove_voice_block(&block_id_rm)
                                    }) {
                                        this.show_notice("Removed custom VOICE block");
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .size(px(5.0))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(if block.is_recorded_take {
                                        p.dot_rose
                                    } else if is_selected {
                                        p.dot_blue
                                    } else {
                                        p.text_muted
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(if is_selected {
                                        p.text
                                    } else {
                                        p.text_secondary
                                    })
                                    .truncate()
                                    .child(text_label),
                            )
                    .when(selected, |el| el.child(remove_cue(TrackKind::Voice, block.id.clone(), p, cx)))
                    })),
            )
        })
}

pub(super) fn render_caption_track(
    app: &StudioApp,
    ui: &TimelineUiState,
    dur_f: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let flags = ui.track_flags(TrackKind::T1);
    let lane_opacity = ui.track_lane_opacity(TrackKind::T1);
    let playhead_sec = (app.playhead_ms as f64) / 1000.0;
    let words: String = app
        .edited_words()
        .iter()
        .filter(|w| (w.start_sec - playhead_sec).abs() <= 2.5)
        .map(|w| w.word.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let active_caption = app.timeline_history.current.timeline.captions.iter()
        .find(|cue| (cue.start_ms..cue.end_ms).contains(&app.playhead_ms))
        .map_or(words, |cue|cue.text.clone());

    div()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, ev: &MouseDownEvent, _, cx| {
                app.click_timeline(ev);
                cx.notify();
            }),
        )
        .w_full()
        .h(px(super::lane_height(app)))
        .pl(px(TRACK_INSET_LEFT_PX))
        .pr(px(TRACK_INSET_RIGHT_PX))
        .rounded(px(6.0))
        .bg(p.well)
        .relative()
        .overflow_hidden()
        .flex()
        .items_center()
        .opacity(lane_opacity)
        .when(flags.locked, |el| {
            el.border_1().border_color(p.dot_amber.opacity(0.30))
        })
        .when(ui.caption_notes.is_empty(), |el| {
            el.text_size(px(10.0))
                .text_color(p.text_muted)
                .truncate()
                .child(if active_caption.is_empty() {
                    if app.annotations.is_empty() {
                        "No caption at the playhead"
                            .to_owned()
                    } else {
                        format!("{} pinned note(s)", app.annotations.len())
                    }
                } else {
                    active_caption
                })
        })
        .when(!ui.caption_notes.is_empty(), |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(TRACK_INSET_LEFT_PX))
                    .right(px(TRACK_INSET_RIGHT_PX))
                    .children(ui.caption_notes.iter().map(|note| {
                        let lf = (note.ms as f32 / dur_f).clamp(0.0, 0.88);
                        let target_ms = note.ms;
                        let text_seek = note.text.clone();
                        let note_id_el = note.id.clone();
                        let note_id_rm = note.id.clone();
                        let t1_locked = flags.locked;
                        let cue_id = note.id.clone();
                            let selected = ui.selected_cue.as_deref() == Some(note.id.as_str());
                            div()
                            .id(SharedString::from(format!("tl-t1-note-{note_id_el}")))
                            .absolute()
                            .top(px(2.0))
                            .bottom(px(2.0))
                            .left(relative(lf))
                            .px(px(6.0))
                            .rounded(px(4.5))
                            .bg(p.surface_elevated)
                            .border_1()
                            .border_color(p.hairline_strong)
                            .h_flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.surface_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                                    cx.stop_propagation();
                                    update_ui_state(|ui|ui.selected_cue=Some(cue_id.clone()));
                                    this.click_timeline(ev);
                                    this.show_notice(format!(
                                        "Caption '{}' @ {}",
                                        text_seek,
                                        format_ms(target_ms)
                                    ));
                                    cx.notify();
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, _, _w, cx| {
                                    cx.stop_propagation();
                                    if t1_locked {
                                        this.show_notice("Track T1 is locked");
                                    } else if update_ui_state(|state| {
                                        state.remove_caption_note(&note_id_rm)
                                    }) {
                                        this.show_notice("Removed T1 caption note");
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(p.text_secondary)
                                    .whitespace_nowrap()
                                    .child(note.text.clone()),
                            )
                    .when(selected, |el| el.child(remove_cue(TrackKind::T1, note.id.clone(), p, cx)))
                    })),
            )
        })
}

fn remove_cue(
    track: TrackKind,
    id: String,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("remove-{id}")))
        .text_size(px(12.))
        .text_color(p.text)
        .cursor_pointer()
        .px(px(4.))
        .child("×")
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                if super::read_timeline_track_flags(&app.timeline_history.current.timeline, track)
                    .locked
                {
                    app.show_notice("Track is locked");
                    return;
                }
                update_ui_state(|ui| {
                    match track {
                        TrackKind::Sounds => ui.remove_tap_sfx_cue(&id),
                        TrackKind::Voice => ui.remove_voice_block(&id),
                        TrackKind::T1 => ui.remove_caption_note(&id),
                        _ => false,
                    };
                    ui.selected_cue = None;
                });
                cx.notify();
            }),
        )
}
