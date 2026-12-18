//! The title menu and command palette use the same list and dispatch.
use super::timeline_view::{
    self, PendingTimelineSuggestion, PreviewSizeMode, TrackKind, VoRecordState, read_ui_state,
    update_ui_state,
};
use crate::assets::icon_svg;
use crate::state::{FilmTab, InspectorTab, StudioApp};
use crate::theme::{Palette, format_ms};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::*;
use vh_timeline::{TimelineMarker, TimelineOp};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudioCommand {
    Import,
    Panel,
    Chat,
    Shots,
    Media,
    Bin,
    Libraries,
    Transcript,
    Clip,
    Fit,
    Grid,
    Guide,
    Quality,
    FitTimeline,
    Size(PreviewSizeMode),
    Scenes,
    Live,
    Compare,
    Diff,
    Marker,
    In,
    Out,
    Mute,
    Speed,
    Loop,
    Frame(i64),
    Previous,
    Next,
    VoiceMarker,
    ClearVoice,
    Add(TrackKind),
    Suggest(usize),
    Tighten,
    Width(i32),
}
use StudioCommand::{
    Add, Bin, Chat, ClearVoice, Clip, Compare, Diff, Fit, FitTimeline, Frame, Grid, Guide, Import,
    In, Libraries, Live, Loop, Marker, Media, Mute, Next, Out, Panel, Previous, Quality, Scenes,
    Shots, Size, Speed, Suggest, Tighten, Transcript, VoiceMarker, Width,
};

const VOICE_RECORDING_AVAILABLE: bool = false;

pub fn commands(app: &StudioApp) -> Vec<(&'static str, String, StudioCommand)> {
    let ui = read_ui_state();
    let mut rows = Vec::new();
    let mut add = |section, title: &str, action| rows.push((section, title.to_owned(), action));
    add("", "Import", Import);
    add(
        "",
        if app.inspector_open {
            "Hide panel"
        } else {
            "Show panel"
        },
        Panel,
    );
    add(
        "",
        if app.film_tab == FilmTab::Review {
            "Chat"
        } else {
            "Back to Studio and chat"
        },
        Chat,
    );
    if app.selected_timeline_clip_id.is_some() {
        add("", "Clip settings", Clip);
    }
    add("", "Shots", Shots);
    add("", "Media", Media);
    add("", "Transcript", Transcript);
    add("View", "Media bin", Bin);
    add("View", "Libraries", Libraries);
    let tl = &app.timeline_history.current.timeline;
    let (mut a, mut b) = (tl.width, tl.height);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let ratio = format!("{}:{}", tl.width / a.max(1), tl.height / a.max(1));
    add(
        "View",
        &format!("{} ({ratio})", if ui.fit_contain { "Fill" } else { "Fit" }),
        Fit,
    );
    add(
        "View",
        if ui.safe_grid_enabled {
            "Hide grid"
        } else {
            "Show grid"
        },
        Grid,
    );
    add(
        "View",
        &format!("Guide ({})", app.aspect_guide.label()),
        Guide,
    );
    add(
        "View",
        &format!("Quality ({})", ui.preview_quality.label()),
        Quality,
    );
    add("View", "Fit timeline", FitTimeline);
    for size in PreviewSizeMode::ALL {
        add("View", size.label(), Size(size));
    }
    if !app.scenes.is_empty() {
        add(
            "View",
            if ui.show_scenes {
                "Hide scenes"
            } else {
                "Show scenes"
            },
            Scenes,
        );
    }
    if app.active_run_for_selected_project().is_some() || !app.live_agent_stills.is_empty() {
        add(
            "View",
            if ui.show_live {
                "Hide live stills"
            } else {
                "Follow live and show stills"
            },
            Live,
        );
    }
    add("View", "Wider panel", Width(32));
    add("View", "Narrower panel", Width(-32));
    if app.prev_frame_image.is_some() {
        add("Compare", "Before / After", Compare);
    }
    add("Compare", "Diff", Diff);
    add("Timeline", "Add marker", Marker);
    add("Timeline", "In (I)", In);
    add("Timeline", "Out (O)", Out);
    add(
        "Playback",
        if app.studio_defaults.volume.effective() == 0 {
            "Unmute"
        } else {
            "Mute"
        },
        Mute,
    );
    add(
        "Playback",
        &format!("Speed ({}x)", app.playback_speed),
        Speed,
    );
    add(
        "Playback",
        if app.loop_playback {
            "Stop looping"
        } else {
            "Loop"
        },
        Loop,
    );
    add("Playback", "Previous frame", Frame(-1));
    add("Playback", "Next frame", Frame(1));
    add("Playback", "Previous clip boundary", Previous);
    add("Playback", "Next clip boundary", Next);
    if VOICE_RECORDING_AVAILABLE {
        add(
            "Record",
            match ui.vo_record_state {
                VoRecordState::Idle => "Arm voice marker (recording unavailable)",
                VoRecordState::Armed => "Start marker (recording unavailable)",
                VoRecordState::Recording => "Finish voice placeholder",
            },
            VoiceMarker,
        );
        add("Record", "Clear voice marker", ClearVoice);
    }
    for track in [
        TrackKind::V2,
        TrackKind::Sounds,
        TrackKind::Voice,
        TrackKind::T1,
    ] {
        add(
            "Add",
            if track == TrackKind::Sounds {
                "Sound"
            } else {
                track.label()
            },
            Add(track),
        );
    }
    for (i, (title, _)) in super::docked_chat::QUICK_EDITS.iter().enumerate() {
        add("Chat suggestions", title, Suggest(i));
    }
    if app
        .selected_slug
        .as_ref()
        .is_some_and(|s| app.recording_offers.contains_key(s))
    {
        add("Chat suggestions", "Transcribe and tighten", Tighten);
    }
    rows
}

impl StudioCommand {
    pub fn run(self, app: &mut StudioApp, window: &mut Window, cx: &mut Context<StudioApp>) {
        if app.film_tab != FilmTab::Review && self != Libraries {
            app.film_tab = FilmTab::Review;
        }
        let ms = app.playhead_ms;
        match self {
            Import => app.trigger_import(),
            Panel => app.inspector_open = !app.inspector_open,
            Chat => app.show_inspector(InspectorTab::Chat),
            Clip => app.show_inspector(app.default_inspect_tab()),
            Shots => app.show_inspector(InspectorTab::Director),
            Media => app.show_inspector(InspectorTab::Files),
            Transcript => {
                app.show_inspector(InspectorTab::Chat);
                update_ui_state(|ui| {
                    ui.transcript_selection = None;
                    ui.transcript_panel = true;
                    ui.transcript_expanded = true;
                });
            }
            Bin => {
                app.show_inspector(InspectorTab::Files);
                app.media_bin_drawer_open = true;
            }
            Libraries => app.film_tab = FilmTab::Media,
            Width(delta) => {
                app.panel_resized = true;
                app.inspector_width = (app.inspector_width + delta as f32)
                    .clamp(super::metrics::PANEL_W_NARROW, 560.);
                app.inspector_open = true;
            }
            Fit => update_ui_state(|ui| ui.fit_contain = !ui.fit_contain),
            Grid => update_ui_state(|ui| ui.safe_grid_enabled = !ui.safe_grid_enabled),
            Guide => app.aspect_guide = app.aspect_guide.next(),
            Quality => {
                update_ui_state(|ui| ui.preview_quality = ui.preview_quality.next());
                app.refresh_stage_preview_after_clip_edit();
            }
            FitTimeline => app.timeline_zoom = 1.,
            Size(mode) => update_ui_state(|ui| ui.preview_size_mode = mode),
            Scenes => update_ui_state(|ui| ui.show_scenes = !ui.show_scenes),
            Live => {
                let visible = update_ui_state(|ui| {
                    ui.show_live = !ui.show_live;
                    ui.show_live
                });
                if visible {
                    app.user_locked_stage_frame = false;
                    app.selected_live_still_path = None;
                    if let Some(still) = app.live_agent_stills.last() {
                        app.frame_image = Some(still.image.clone());
                    }
                }
            }
            Compare => app.check_fixes_mode = !app.check_fixes_mode,
            Diff => show_diff(app),
            Marker => {
                update_ui_state(|ui| ui.add_marker_at(ms, None));
            }
            In => app.range_start_ms = Some(ms),
            Out => app.range_end_ms = Some(ms),
            Mute => {
                app.toggle_mute();
                app.show_notice(if app.studio_defaults.volume.effective() == 0 {
                    "Muted preview"
                } else {
                    "Unmuted preview"
                });
            }
            Speed => app.cycle_playback_speed(),
            Loop => app.loop_playback = !app.loop_playback,
            Previous => app.jump_prev_clip_boundary(),
            Next => app.jump_next_clip_boundary(),
            Frame(delta) => app.seek_to(timeline_view::step_frame_ms(
                ms,
                delta,
                app.effective_total_duration_ms(),
            )),
            VoiceMarker => {
                update_ui_state(|ui| ui.cycle_vo_record_state(ms));
            }
            ClearVoice => update_ui_state(|ui| {
                ui.vo_record_state = VoRecordState::Idle;
                ui.vo_rec_started_ms = None;
            }),
            Add(track) => timeline_view::handle_track_quick_add(app, track, window, cx),
            Tighten => app.accept_recording_offer(window, cx),
            Suggest(i) => {
                app.show_inspector(InspectorTab::Chat);
                if let Some((_, prompt)) = super::docked_chat::QUICK_EDITS.get(i) {
                    let draft = app.docked_chat_input.read(cx).value().to_string();
                    app.docked_chat_input.update(cx, |state, cx| {
                        state.set_value(format!("{draft} {prompt}").trim().to_owned(), window, cx);
                    });
                    window.focus(&app.docked_chat_input.read(cx).focus_handle(cx), cx);
                }
            }
        }
        cx.notify();
    }
}

pub fn render_studio_menu(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    let rows = commands(app);
    Button::new("studio-menu")
        .ghost()
        .size(px(super::metrics::CONTROL_H))
        .icon(icon_svg("icons/ellipsis.svg", super::metrics::ICON, p.text))
        .accessibility_label("Studio actions")
        .tooltip("Studio actions")
        .dropdown_menu(move |mut menu, window, cx| {
            let mut groups = Vec::new();
            for (group, label, command) in rows.clone() {
                let target = weak.clone();
                let item = PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let _ = target.update(cx, |app, cx| command.run(app, window, cx));
                });
                if group.is_empty() {
                    menu = menu.item(item);
                } else if !groups.contains(&group) {
                    groups.push(group);
                    let rows = rows.clone();
                    let target = weak.clone();
                    menu = menu.submenu(group, window, cx, move |mut sub, _, _| {
                        for (_, label, command) in rows.iter().filter(|r| r.0 == group) {
                            let target = target.clone();
                            let command = *command;
                            sub = sub.item(PopupMenuItem::new(label.clone()).on_click(
                                move |_, window, cx| {
                                    let _ =
                                        target.update(cx, |app, cx| command.run(app, window, cx));
                                },
                            ));
                        }
                        sub
                    });
                }
            }
            menu
        })
}
fn show_diff(this: &mut StudioApp) {
    let playhead = this.playhead_ms;
    let active_slug = this.selected_slug.clone();
    let has_existing = update_ui_state(|state| {
        if state.pending_suggestion.is_some() {
            state.toggle_suggestion_expanded();
            true
        } else {
            false
        }
    });
    if !has_existing {
        if this.prev_frame_image.is_some() {
            this.check_fixes_mode = !this.check_fixes_mode;
        } else {
            let mk_id = format!("ai-mk-{}", ulid::Ulid::new());
            update_ui_state(|state| {
                state.stage_suggestion_batch(PendingTimelineSuggestion {
                    project_slug: active_slug,
                    batch_id: format!("preview-{}", ulid::Ulid::new()),
                    author: "Vega".to_owned(),
                    summary: format!("Pin editorial beat @ {}", format_ms(playhead)),
                    diff_lines: vec![format!(
                        "+ SetMarker 'Beat' @ {} (1 undoable step)",
                        format_ms(playhead)
                    )],
                    ops: vec![TimelineOp::SetMarker {
                        marker: TimelineMarker {
                            marker_id: mk_id,
                            timeline_ms: playhead,
                            label: "Beat".to_owned(),
                        },
                    }],
                });
            });
            this.show_notice("Staged preview timeline suggestion batch");
        }
    }
}
