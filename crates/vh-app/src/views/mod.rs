pub mod project_actions;
pub mod approvals_scorecard;
pub mod chat_composer;
pub mod chat_media;
pub mod conversation;
pub mod design_craft;
pub mod director_panel;
pub mod docked_chat;
pub mod export_modal;
pub mod files;
pub mod films;
pub mod final_check_sheet;
pub mod library;
pub mod media_bin;
pub mod metrics;
pub mod status_bar;
pub mod new_conversation;
pub mod packaging;
pub mod primitives;
pub mod production_strip;
pub mod review;
pub mod route_chip;
pub mod settings;
pub mod shell;
pub mod studio_menu;
pub mod timeline_view;
pub(crate) mod model_picker;

#[cfg(test)]
mod view_regressions {
    use crate::state::{FilmTab, InspectorTab, NavSection, StudioApp};
    use gpui_kit::{Entity, gpui, px, size};

    pub(super) fn render(
        cx: &mut gpui::TestAppContext,
        setup: impl FnOnce(&mut StudioApp),
    ) -> (
        tempfile::TempDir,
        Entity<StudioApp>,
        &mut gpui::VisualTestContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_studio_theme(true, None, cx);
        });
        let tmp = tempfile::tempdir().unwrap();
        let vault = vh_vault::StudioVault::new(tmp.path().to_owned());
        let bus = std::sync::Arc::new(vh_mcp::StudioEventBus::new());
        let (view, win) = cx.add_window_view(|w, cx| StudioApp::new(vault, bus, w, cx));
        win.simulate_resize(size(px(1000.), px(700.)));
        view.update_in(win, |app, _, _| {
            app.create_new_project();
            app.active_section = NavSection::Studio;
            app.film_tab = FilmTab::Review;
            setup(app);
        });
        win.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        (tmp, view, win)
    }

    #[gpui::test]
    fn w4_helper_results_stand_out_in_conversation(cx: &mut gpui::TestAppContext) {
        use vh_core::{AgentId, ConversationId, MessageId, MessageRole};
        use vh_ledger::{MessageRecord, MessageStatus};
        use vh_runtime::protocol::{RoundBarrier, TaskStatus};

        let (_tmp, _view, win) = render(cx, |app| {
            app.active_section = NavSection::Conversation;
            let id = ConversationId::parse("conv-w4").unwrap();
            app.active_conversation_id = Some(id.clone());
            let mut round = RoundBarrier::new(
                id.as_str(),
                "atlas",
                "Review",
                &["cut".into(), "mix".into()],
            );
            for (agent, status, body) in [
                (
                    "cut",
                    TaskStatus::Ok,
                    r#"{"summary":"Reviewed","dissent":["Keep the opening"]}"#,
                ),
                ("mix", TaskStatus::FailedTerminal, "Audio unavailable"),
            ] {
                round.finish(agent, status, body);
                let message_id = MessageId::parse(&format!("msg-{agent}")).unwrap();
                if status != TaskStatus::Ok {
                    app.steering.failures.insert(message_id.clone());
                }
                app.messages.push(MessageRecord {
                    id: message_id,
                    conversation_id: id.clone(),
                    role: MessageRole::Assistant,
                    agent_id: Some(AgentId::new(agent)),
                    body: body.into(),
                    status: if status == TaskStatus::Ok {
                        MessageStatus::Completed
                    } else {
                        MessageStatus::Failed
                    },
                    thinking: vec![],
                    tool_steps: vec![],
                    changed_files: vec![],
                    artifact_cards: vec![],
                    input_tokens: 0,
                    output_tokens: 0,
                    duration_ms: 0,
                    session_id: None,
                    attachments: vec![],
                    created_at: String::new(),
                });
            }
            assert_eq!(round.results[0].dissent, ["Keep the opening"]);
            assert_eq!(
                round.results[1].error.as_ref().unwrap().message,
                "Audio unavailable"
            );
        });
        for id in ["helper-dissent", "helper-warning"] {
            let b = win.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
            assert!(b.top() >= px(0.) && b.bottom() <= px(700.) && b.size.height > px(0.));
        }
    }

    #[gpui::test]
    fn w4_range_marks_follow_playback_selection(cx: &mut gpui::TestAppContext) {
        let (_tmp, view, win) = render(cx, |app| {
            app.duration_ms = 8_000;
            app.range_start_ms = Some(1_000);
            app.range_end_ms = Some(4_000);
        });
        let span = win.debug_bounds("timeline-range-span").unwrap();
        let start = win.debug_bounds("timeline-mark-in").unwrap();
        let end = win.debug_bounds("timeline-mark-out").unwrap();
        assert!(start.left() < end.left() && span.size.height > px(20.));
        assert!((span.left() - start.left()).abs() <= px(2.));
        assert!((span.right() - end.right()).abs() <= px(2.));
        view.update_in(win, |app, _, cx| {
            app.range_start_ms = None;
            app.range_end_ms = None;
            cx.notify();
        });
        win.update(|w, cx| w.draw(cx).clear(cx));
        for id in [
            "timeline-range-span",
            "timeline-mark-in",
            "timeline-mark-out",
        ] {
            assert!(win.debug_bounds(id).is_none(), "{id}");
        }
    }

    #[gpui::test]
    fn w4_empty_diff_is_a_notice(cx: &mut gpui::TestAppContext) {
        let (_tmp, view, win) = render(cx, |_| {});
        view.update_in(win, |app, w, cx| {
            super::timeline_view::set_active_timeline_project(Some("w4-empty-diff"));
            assert!(app.prev_frame_image.is_none());
            assert!(
                super::timeline_view::read_ui_state()
                    .pending_suggestion
                    .is_none()
            );
            super::studio_menu::StudioCommand::Diff.run(app, w, cx);
            assert!(
                super::timeline_view::read_ui_state()
                    .pending_suggestion
                    .is_none()
            );
            assert_eq!(
                app.status_notice.as_deref(),
                Some("No AI changes to compare yet")
            );
        });
    }

    #[gpui::test]
    fn w4_annotation_controls_fit_both_themes(cx: &mut gpui::TestAppContext) {
        let (_tmp, view, win) = render(cx, |app| {
            app.show_inspector(InspectorTab::Chat);
        });
        for (width, dark) in [(1000., true), (1000., false), (740., true), (740., false)] {
            win.simulate_resize(size(px(width), px(700.)));
            view.update_in(win, |app, w, cx| {
                app.is_dark = dark;
                crate::theme::apply_studio_theme(dark, Some(w), cx);
                super::timeline_view::update_ui_state(|ui| ui.annotating = true);
                cx.notify();
            });
            win.update(|w, cx| w.draw(cx).clear(cx));
            let strip = win.debug_bounds("annotate-strip").unwrap();
            for id in [
                "rev-tool-Select",
                "rev-tool-Arrow",
                "rev-tool-Rect",
                "rev-tool-Circle",
                "rev-tool-Pin",
                "rev-color-dot",
            ] {
                let b = win.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
                assert!(
                    b.left() >= strip.left()
                        && b.right() <= strip.right()
                        && b.top() >= strip.top()
                        && b.bottom() <= strip.bottom()
                        && b.left() >= px(0.)
                        && b.right() <= px(width)
                        && b.bottom() <= px(700.)
                        && b.size.width > px(0.)
                        && b.size.height > px(0.),
                    "{dark} {id} {b:?} {strip:?}"
                );
            }
        }
        super::timeline_view::update_ui_state(|ui| ui.annotating = false);
    }

    #[gpui::test]
    fn split_review_has_one_chat(cx: &mut gpui::TestAppContext) {
        let (_tmp, _view, win) = render(cx, |app| {
            app.active_section = NavSection::Conversation;
            app.split_studio_open = true;
            app.show_inspector(InspectorTab::Chat);
        });
        assert!(win.debug_bounds("review-canvas").is_some());
        assert!(win.debug_bounds("right-chat").is_none());
    }

    #[gpui::test]
    fn project_media_keeps_back_button(cx: &mut gpui::TestAppContext) {
        let (_tmp, _view, win) = render(cx, |app| app.film_tab = FilmTab::Media);
        assert!(win.debug_bounds("tb-back-to-edit").is_some());
    }

    #[gpui::test]
    fn export_summary_without_more(cx: &mut gpui::TestAppContext) {
        let (_tmp, _view, win) = render(cx, StudioApp::open_export_modal);
        assert!(win.debug_bounds("exp-start-render").is_some());
        assert!(win.debug_bounds("cut-summary").is_some());
    }

    #[gpui::test]
    fn expanded_export_keeps_footer_visible(cx: &mut gpui::TestAppContext) {
        let (_tmp, _view, win) = render(cx, |app| {
            app.open_export_modal();
            app.export_more = true;
            app.export_error = Some("Encoding failed. ".repeat(120));
        });
        let button = win.debug_bounds("exp-start-render").unwrap();
        assert!(
            button.bottom() <= px(700.) && button.size.height >= px(24.),
            "{button:?}"
        );
    }

    #[gpui::test]
    fn title_inputs_preview_scored_defaults(cx: &mut gpui::TestAppContext) {
        let (_tmp, view, win) = render(cx, |app| app.film_tab = FilmTab::Packaging);
        view.update_in(win, |app, _, cx| {
            for (input, part) in [
                (&app.pkg_title_a_input, "How I Built"),
                (&app.pkg_title_alt_input, "vs Cloud Video Editors"),
            ] {
                let input = input.read(cx);
                assert!(input.value().is_empty());
                assert!(input.presentation().placeholder().contains(part));
            }
        });
    }

    #[gpui::test]
    fn new_video_slash_menu_fits_window(cx: &mut gpui::TestAppContext) {
        let (_tmp, _view, win) = render(cx, |app| {
            app.active_section = NavSection::NewConversation;
            app.skills = (0..18)
                .map(|i| vh_vault::StudioSkill {
                    name: format!("video-skill-{i}"),
                    category: "General".into(),
                    description: String::new(),
                    path: format!("skill-{i}.md").into(),
                    engine_scope: "any".into(),
                    markdown: String::new(),
                })
                .collect();
            app.slash_menu_open = true;
            assert_eq!(app.autocomplete_items()[0].insert, "/video-skill-0");
        });
        let menu = win.debug_bounds("composer-completions").unwrap();
        assert!(
            menu.top() >= px(0.)
                && menu.bottom() <= px(700.)
                && menu.size.height > px(90.)
                && menu.size.height <= px(170.),
            "{menu:?}"
        );
    }

    #[gpui::test]
    fn split_navigation_stops_playback(cx: &mut gpui::TestAppContext) {
        let (_tmp, view, win) = render(cx, |app| {
            app.active_section = NavSection::Conversation;
            app.split_studio_open = true;
            app.is_playing = true;
        });
        for id in ["sp-tab-media", "sp-close-btn"] {
            view.update_in(win, |app, _, _| {
                app.film_tab = FilmTab::Review;
                app.is_playing = true;
            });
            let button = win.debug_bounds(id).unwrap();
            win.simulate_click(button.center(), gpui::Modifiers::default());
            view.update_in(win, |app, _, _| {
                assert!(!app.is_playing);
                assert_eq!(app.split_studio_open, id != "sp-close-btn");
            });
        }
    }

    #[gpui::test]
    fn council_export_stops_playback(cx: &mut gpui::TestAppContext) {
        render(cx, |app| {
            app.is_playing = true;
            app.open_export_modal();
            assert!(!app.is_playing);
        });
    }

    #[gpui::test]
    fn council_library_command_stops_playback(cx: &mut gpui::TestAppContext) {
        let (_tmp, view, win) = render(cx, |_| {});
        view.update_in(win, |app, w, cx| {
            app.is_playing = true;
            super::studio_menu::StudioCommand::Libraries.run(app, w, cx);
            assert!(!app.is_playing);
            assert_eq!(app.film_tab, FilmTab::Media);
        });
    }

    #[gpui::test]
    fn council_files_stops_playback(cx: &mut gpui::TestAppContext) {
        let (_tmp, view, win) = render(cx, |app| {
            app.show_inspector(InspectorTab::Files);
            app.media_bin_drawer_open = false;
        });
        let button = win.debug_bounds("files-libraries").unwrap();
        view.update_in(win, |app, _, _| app.is_playing = true);
        win.simulate_click(button.center(), gpui::Modifiers::default());
        view.update_in(win, |app, _, _| {
            assert_eq!(app.film_tab, FilmTab::Media);
            assert!(!app.is_playing);
        });
    }

    #[gpui::test]
    fn council_clear_marks(cx: &mut gpui::TestAppContext) {
        let (_tmp, view, win) = render(cx, |_| {});
        view.update_in(win, |app, w, cx| {
            app.range_start_ms = Some(100);
            app.range_end_ms = Some(500);
            let (_, _, command) = super::studio_menu::commands(app)
                .into_iter()
                .find(|(_, title, _)| title == "Clear In/Out")
                .expect("missing Clear In/Out");
            command.run(app, w, cx);
            assert_eq!((app.range_start_ms, app.range_end_ms), (None, None));
            assert_eq!(app.status_notice.as_deref(), Some("In and Out marks cleared"));
        });
    }

    #[gpui::test]
    fn council_empty_import(cx: &mut gpui::TestAppContext) {
        let (_tmp, _view, win) = render(cx, |_| {});
        assert!(win.debug_bounds("stage-import").is_some());
    }
}
