use super::*;
use crate::state::{AttachmentTarget, InspectorTab, NavSection};
use std::path::Path as FsPath;
use vh_core::AgentId;

fn load_team(dir: &FsPath) -> Vec<vh_vault::AiRoleContract> {
    StudioVault::new(dir.join("../studio-vault"))
        .load_ai_team()
        .expect("load studio-vault team")
}

fn render_frame(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.refresh();
        w.render_frame(cx);
    })
    .expect("render frame");
}

fn make_png(path: &FsPath, r: u8, g: u8, b: u8) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    image::RgbImage::from_fn(32, 32, |_, _| image::Rgb([r, g, b]))
        .save(path)
        .unwrap();
}

// =========================================================================
// AREA 1: TIMELINE TAG (and merge points with routing / studio chat)
// =========================================================================

#[core::prelude::v1::test]
fn atk_tag_regenerate_preserves_timeline_tag() {
    let (dir, _tmp, mut cx, handle, view) = setup_headless_window();
    let (first_prompt, regen_prompt) = cx
        .update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                app.ai_roles = load_team(&dir);
                let (_slug, conv) = app.seed_idea_project("Regen tag").unwrap();
                app.capture_requests = Some(Vec::new());
                app.playhead_ms = 5_200;
                app.tag_playhead(false);
                app.playhead_ms = 12_800;
                app.tag_playhead(true);
                app.docked_chat_input
                    .update(cx, |st, cx| st.set_value("tighten this part", w, cx));
                app.submit_docked_studio_chat(w, cx);

                let first_prompt = app.capture_requests.as_ref().unwrap()[0].prompt.clone();

                // Persist an assistant reply in ledger so regenerate can target it.
                let reply = vh_ledger::Ledger::open(&app.vault.ledger_path())
                    .unwrap()
                    .append_message(vh_ledger::NewMessageParams {
                        conversation_id: conv.id.clone(),
                        role: vh_core::MessageRole::Assistant,
                        agent_id: Some(AgentId::new("story-editor")),
                        body: "Done".into(),
                        thinking: Vec::new(),
                        tool_steps: Vec::new(),
                        changed_files: Vec::new(),
                        artifact_cards: Vec::new(),
                        input_tokens: 0,
                        output_tokens: 0,
                        duration_ms: 10,
                        session_id: None,
                        status: vh_ledger::MessageStatus::Completed,
                        attachments: Vec::new(),
                    })
                    .unwrap();
                app.load_messages_for_conv(&conv.id);
                app.regenerate_assistant_message(reply.id, cx);
                let regen_prompt = app.capture_requests.as_ref().unwrap()[1].prompt.clone();
                (first_prompt, regen_prompt)
            })
        })
        .unwrap();

    assert!(
        first_prompt.contains("Timeline time: 0:05.200 to 0:12.800"),
        "initial prompt missing timeline tag: {first_prompt}"
    );
    assert!(
        regen_prompt.contains("Timeline time: 0:05.200 to 0:12.800"),
        "regenerated prompt dropped the timeline tag!\ninitial: {first_prompt}\nregen: {regen_prompt}"
    );
}

#[core::prelude::v1::test]
fn atk_tag_picture_click_keeps_chat_open_and_shift_range_accurate() {
    let (_, _tmp, mut cx, handle, view) = setup_headless_window();
    cx.update(|cx| {
        view.update(cx, |a, _| {
            a.seed_idea_project("Picture tag").unwrap();
            a.timeline_add_clip("inputs/source.mp4".into(), "Picture".into(), 25_000);
            a.inspector_open = true;
            a.inspector_tab = InspectorTab::Chat;
        });
    });
    render_frame(&mut cx, handle);

    let click_at = |cx: &mut HeadlessAppContext, pos: Point<Pixels>, shift: bool| {
        let modifiers = Modifiers {
            shift,
            ..Default::default()
        };
        for ev in [
            PlatformInput::MouseMove(MouseMoveEvent {
                position: pos,
                modifiers,
                ..Default::default()
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                position: pos,
                modifiers,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                position: pos,
                modifiers,
                button: MouseButton::Left,
                click_count: 1,
            }),
        ] {
            cx.update_window(handle, |_, w, cx| w.dispatch_event(ev, cx))
                .unwrap();
            render_frame(cx, handle);
        }
    };

    // Part A: With Chat open, clicking the Picture clip to tag 5.0s should keep Chat visible.
    let pic_5s = cx.update(|cx| {
        let a = view.read(cx);
        let b = a.timeline_bounds.get();
        let picture = read_ui_state()
            .preview_size_mode
            .v1_height_px(a.studio_narrow);
        point(
            b.origin.x + px(8.) + (b.size.width - px(20.)) * (5_000. / 25_000.),
            b.bottom() + px(4. + picture / 2.),
        )
    });
    click_at(&mut cx, pic_5s, false);
    let tab_after_pic_click = cx.update(|cx| view.read(cx).inspector_tab);

    // Part B: With inspector CLOSED, click 5.2s then Shift+click 12.8s on Picture row.
    cx.update(|cx| {
        view.update(cx, |a, _| {
            a.remove_timeline_tag();
            a.inspector_open = false;
        });
    });
    render_frame(&mut cx, handle);
    let (pic_5_2s, pic_12_8s) = cx.update(|cx| {
        let a = view.read(cx);
        let b = a.timeline_bounds.get();
        let picture = read_ui_state()
            .preview_size_mode
            .v1_height_px(a.studio_narrow);
        let y = b.bottom() + px(4. + picture / 2.);
        let x = |ms: f32| b.origin.x + px(8.) + (b.size.width - px(20.)) * (ms / 25_000.);
        (point(x(5_200.), y), point(x(12_800.), y))
    });
    click_at(&mut cx, pic_5_2s, false);
    click_at(&mut cx, pic_12_8s, true);
    let (closed_after, range_label) = cx.update(|cx| {
        let a = view.read(cx);
        (!a.inspector_open, a.timeline_tag_label())
    });

    let mut errs = Vec::new();
    if tab_after_pic_click != InspectorTab::Chat {
        errs.push(format!(
            "Part A: clicking Picture track while Chat is open stole focus to {tab_after_pic_click:?} and hid the tag chip"
        ));
    }
    if !closed_after {
        errs.push(
            "Part B: clicking Picture track while inspector was closed unexpectedly opened the inspector".into(),
        );
    }
    let label = range_label.unwrap_or_default();
    if !(label.starts_with("0:05.") && label.contains(" to 0:12.")) {
        errs.push(format!(
            "Part B: Picture Shift+click range drifted due to inspector layout shift: got `{label}` instead of ~0:05.200 to 0:12.800"
        ));
    }
    assert!(errs.is_empty(), "{}", errs.join("\n"));
}

#[core::prelude::v1::test]
fn atk_tag_edit_and_resend_in_studio_routes_to_matching_specialist() {
    let (dir, _tmp, mut cx, handle, view) = setup_headless_window();
    let resent_agent = cx
        .update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                app.ai_roles = load_team(&dir);
                app.mock_chat_engine = true;
                let (_slug, conv) = app.seed_idea_project("Edit resend").unwrap();
                app.active_section = NavSection::Studio;

                let user_msg_id = app.messages[0].id.clone();
                app.begin_edit_message(user_msg_id, "Edit resend".into(), w, cx);
                app.edit_message_input
                    .update(cx, |st, cx| st.set_value("Zoom on the beat", w, cx));
                app.commit_edit_and_rerun(w, cx);

                let got = app
                    .active_run_for_conv(&conv.id)
                    .map(|r| r.agent_id.as_str().to_owned());
                app.stop_run_for_conv(&conv.id);
                got
            })
        })
        .unwrap();

    assert_eq!(
        resent_agent.as_deref(),
        Some("motion"),
        "edit-and-resend in Studio bypassed StudioRoute and went to {resent_agent:?} instead of Dash (motion)"
    );
}

// =========================================================================
// AREA 2: ROUTING (and merge points)
// =========================================================================

#[core::prelude::v1::test]
fn atk_route_start_from_idea_routes_typed_idea() {
    let (dir, _tmp, mut cx, handle, view) = setup_headless_window();
    let cases = [
        ("Clean up my audio and master to -14 LUFS", "audio"),
        ("Zoom in on the beat with smooth keyframes", "motion"),
        ("Add captions and export an SRT", "captions"),
        ("Make a thumbnail with warm color grading", "orchestrator"),
        ("Fix the audio and captions", "orchestrator"),
    ];
    let results: Vec<(&str, &str, String)> = cx
        .update_window(handle, |_, _w, cx| {
            view.update(cx, |app, _| {
                app.ai_roles = load_team(&dir);
                app.mock_chat_engine = true;
                cases
                    .into_iter()
                    .map(|(idea, expected)| {
                        app.start_from_idea(idea).expect("start_from_idea");
                        let cid = app.active_conversation_id.clone().expect("active conv");
                        let got = app
                            .active_run_for_conv(&cid)
                            .expect("active run")
                            .agent_id
                            .as_str()
                            .to_owned();
                        app.stop_run_for_conv(&cid);
                        (idea, expected, got)
                    })
                    .collect()
            })
        })
        .unwrap();

    let misses: Vec<_> = results
        .iter()
        .filter(|(_, expected, got)| expected != got)
        .collect();
    assert!(
        misses.is_empty(),
        "start_from_idea bypassed StudioRoute and routed typed ideas to wrong agents: {misses:#?}"
    );
}

#[core::prelude::v1::test]
fn atk_route_queued_message_keeps_route_when_chip_changes_before_dispatch() {
    let (dir, _tmp, mut cx, handle, view) = setup_headless_window();
    let dispatched_agent = cx
        .update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                app.ai_roles = load_team(&dir);
                app.mock_chat_engine = true;
                let (_slug, conv) = app.seed_idea_project("Queued route").unwrap();

                // 1. Launch Dash (motion)
                app.docked_chat_input
                    .update(cx, |st, cx| st.set_value("Zoom on the beat", w, cx));
                app.submit_docked_studio_chat(w, cx);
                assert_eq!(
                    app.active_run_for_conv(&conv.id).unwrap().agent_id.as_str(),
                    "motion"
                );

                // 2. While Dash is running, pick Echo (audio) on the chip and queue "Make this better".
                app.pick_studio_agent(Some(AgentId::new("audio")));
                app.docked_chat_input
                    .update(cx, |st, cx| st.set_value("Make this better", w, cx));
                app.submit_docked_studio_chat(w, cx);

                // 3. Before Dash finishes, user resets the chip to Automatic for their next turn.
                app.pick_studio_agent(None);

                // Confirm Stop and send to dispatch the selected message.
                app.send_queued_message_now(&conv.id, 0, cx);
                app.send_queued_message_now(&conv.id, 0, cx);
                let got = app
                    .active_run_for_conv(&conv.id)
                    .map(|r| r.agent_id.as_str().to_owned());
                app.stop_run_for_conv(&conv.id);
                got
            })
        })
        .unwrap();

    assert_eq!(
        dispatched_agent.as_deref(),
        Some("audio"),
        "queued message lost its route when chip changed before dispatch: went to {dispatched_agent:?} instead of Echo (audio)"
    );
}

#[core::prelude::v1::test]
fn atk_route_mention_chip_precedence_and_natural_phrasing() {
    let (dir, _tmp, mut cx, _, view) = setup_headless_window();
    let (mention_results, phrasing_misses) = cx.update(|cx| {
        view.update(cx, |app, _| {
            app.ai_roles = load_team(&dir);
            let (_slug, conv) = app.seed_idea_project("Phrasing").unwrap();
            app.studio_routes
                .last
                .insert(conv.id.clone(), AgentId::new("motion"));

            // 1. @mention beats chip pick
            app.pick_studio_agent(Some(AgentId::new("audio")));
            let m1 = app
                .studio_lead(Some(&conv), "@Pixel adjust exposure", None)
                .as_str()
                .to_owned();
            let m2 = app
                .studio_lead(Some(&conv), "@Vega trim the outro", None)
                .as_str()
                .to_owned();

            // 2. Natural user phrasing with verb "look" must not collide with Screen Editor's "look" keyword
            app.pick_studio_agent(None);
            let phrasing_cases = [
                ("Make the captions look bigger", "captions"),
                ("Make the zoom look smoother", "motion"),
                ("Does this cut look right?", "story-editor"),
                ("why?", "motion"),
                ("where?", "motion"),
            ];
            let misses: Vec<_> = phrasing_cases
                .into_iter()
                .filter_map(|(text, expected)| {
                    let got = app.studio_lead(Some(&conv), text, None);
                    (got.as_str() != expected).then_some((text, expected, got.as_str().to_owned()))
                })
                .collect();
            ((m1, m2), misses)
        })
    });

    assert_eq!(mention_results.0, "screen-editor");
    assert_eq!(mention_results.1, "story-editor");
    assert!(
        phrasing_misses.is_empty(),
        "natural phrasing misrouted: {phrasing_misses:#?}"
    );
}

#[core::prelude::v1::test]
fn atk_route_missing_role_and_stale_chip_pick() {
    let (dir, _tmp, mut cx, _, view) = setup_headless_window();
    let (got_no_motion, got_stale, got_minimal, without_motion_ids, minimal_ids) =
        cx.update(|cx| {
            view.update(cx, |app, _| {
                let full = load_team(&dir);
                let (_slug, conv) = app.seed_idea_project("Missing roles").unwrap();

                // Case 1: Motion role removed from vault -> must resolve to an existing role
                let without_motion: Vec<_> =
                    full.iter().filter(|r| r.id != "motion").cloned().collect();
                let without_motion_ids: Vec<String> =
                    without_motion.iter().map(|r| r.id.clone()).collect();
                app.ai_roles = without_motion;
                let got_no_motion = app
                    .studio_lead(Some(&conv), "Zoom on the beat", None)
                    .as_str()
                    .to_owned();

                // Case 2: User had a chip pick for "motion", then "motion" is removed from vault -> must NOT return missing "motion"
                app.pick_studio_agent(Some(AgentId::new("motion")));
                let got_stale = app
                    .studio_lead(Some(&conv), "Fix the audio", None)
                    .as_str()
                    .to_owned();

                // Case 3: Minimal vault with only [audio, captions] (no secretary, no orchestration, no story-editor)
                app.pick_studio_agent(None);
                let minimal: Vec<_> = full
                    .iter()
                    .filter(|r| r.id == "audio" || r.id == "captions")
                    .cloned()
                    .collect();
                let minimal_ids: Vec<String> = minimal.iter().map(|r| r.id.clone()).collect();
                app.ai_roles = minimal;
                let got_minimal = app
                    .studio_lead(Some(&conv), "Make this better", None)
                    .as_str()
                    .to_owned();

                (
                    got_no_motion,
                    got_stale,
                    got_minimal,
                    without_motion_ids,
                    minimal_ids,
                )
            })
        });

    assert!(
        without_motion_ids.iter().any(|id| id == &got_no_motion),
        "returned missing role `{got_no_motion}`"
    );
    let mut errs = Vec::new();
    if !without_motion_ids.iter().any(|id| id == &got_stale) {
        errs.push(format!(
            "Case 2: stale chip pick returned missing vault role `{got_stale}` (valid roles exclude `motion`)"
        ));
    }
    if !minimal_ids.iter().any(|id| id == &got_minimal) {
        errs.push(format!(
            "Case 3: fallback returned ghost role `{got_minimal}` absent from minimal vault {minimal_ids:?}"
        ));
    }
    assert!(errs.is_empty(), "{}", errs.join("\n"));
}

// =========================================================================
// AREA 4: VOLUME
// =========================================================================

#[cfg(target_os = "linux")]
#[core::prelude::v1::test]
fn atk_vol_studio_timeline_playback_updates_and_restores_from_zero() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    const ENV: &str = "CLIPNIC_ATK_VOL_STUDIO";
    let Some(root) = std::env::var_os(ENV) else {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("ffplay");
        fs::write(
            &script,
            "#!/bin/sh\necho \"$$ $*\" >> \"$CLIPNIC_ATK_VOL_STUDIO/starts\"\nexec /bin/sleep 15\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(ENV, tmp.path())
            .env("PATH", format!("{}:/usr/bin:/bin", tmp.path().display()))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    };
    let root = PathBuf::from(root);
    let (_, _tmp, mut cx, _, view) = setup_headless_window();
    let (lines_after_change, lines_after_restore) = cx.update(|cx| {
        view.update(cx, |app, _| {
            let slug = app.create_project_titled("Studio Vol").unwrap();
            let proj_dir = app.vault.project_dir(&slug);
            let inputs = proj_dir.join("inputs");
            fs::create_dir_all(&inputs).unwrap();
            let clip_path = inputs.join("clip.mp4");
            fs::write(&clip_path, b"fixture").unwrap();
            app.timeline_add_clip(PathBuf::from("inputs/clip.mp4"), "Clip".into(), 10_000);
            app.is_playing = true;
            app.start_playback_streams();

            let wait_for = |min_lines: usize, ms_limit: u64| -> Vec<String> {
                let start = Instant::now();
                loop {
                    let log = fs::read_to_string(root.join("starts")).unwrap_or_default();
                    let lines: Vec<String> = log.lines().map(str::to_owned).collect();
                    if lines.len() >= min_lines
                        || start.elapsed() >= Duration::from_millis(ms_limit)
                    {
                        return lines;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            let initial = wait_for(1, 2000);
            assert!(
                initial.first().is_some_and(|l| l.contains("-volume 100 ")),
                "initial Studio ffplay missing -volume 100: {initial:?}"
            );

            // Change volume to 40 while Studio timeline is playing, then flush past 100ms debounce.
            app.set_volume(40);
            let t = app.volume_changed.unwrap() + Duration::from_millis(120);
            app.flush_volume(t);
            let lines_after_change = wait_for(2, 400);

            // Drag to 0 (silences ffplay), then drag back up to 65 and flush past 100ms debounce.
            app.set_volume(0);
            app.set_volume(65);
            let t2 = app.volume_changed.unwrap() + Duration::from_millis(120);
            app.flush_volume(t2);
            let lines_after_restore = wait_for(3, 400);

            app.stop_playback_streams();
            (lines_after_change, lines_after_restore)
        })
    });

    assert!(
        lines_after_change.iter().any(|l| l.contains("-volume 40 ")),
        "changing volume to 40 during Studio playback never restarted ffplay! starts={lines_after_change:?}"
    );
    assert!(
        lines_after_restore
            .iter()
            .any(|l| l.contains("-volume 65 ")),
        "dragging volume 0 -> 65 during Studio playback left Studio silent! starts={lines_after_restore:?}"
    );
}

// =========================================================================
// AREA 5: DROP AND PASTE
// =========================================================================

#[core::prelude::v1::test]
fn atk_drop_paste_paths_rejects_unsupported_files() {
    let (_, tmp, mut cx, handle, view) = setup_headless_window();
    let pdf = tmp.path().join("secret.pdf");
    std::fs::write(&pdf, b"%PDF-1.4").unwrap();
    let png = tmp.path().join("good.png");
    make_png(&png, 200, 100, 50);

    cx.update_window(handle, |_, _w, cx| {
        view.update(cx, |app, cx| {
            app.seed_idea_project("Paste filter").unwrap();
            // Paste unsupported PDF path onto Home
            app.paste_paths(AttachmentTarget::Home, vec![pdf.clone()], cx);
            // Paste mixed [PDF, PNG] onto DockedChat
            app.paste_paths(
                AttachmentTarget::DockedChat,
                vec![pdf.clone(), png.clone()],
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    let (home_only_pdf, docked_mixed) = cx.update(|cx| {
        let app = view.read(cx);
        (
            app.staged_attachments(AttachmentTarget::Home),
            app.staged_attachments(AttachmentTarget::DockedChat),
        )
    });

    assert!(
        home_only_pdf.is_empty(),
        "paste_paths staged unsupported .pdf on Home: {home_only_pdf:?}"
    );
    assert!(
        !docked_mixed
            .iter()
            .any(|p| p.extension().and_then(|e| e.to_str()) == Some("pdf")),
        "paste_paths staged unsupported .pdf alongside image in DockedChat: {docked_mixed:?}"
    );
}

#[core::prelude::v1::test]
fn atk_drop_new_conv_no_project_does_not_leak_into_selected_project() {
    let (_, tmp, mut cx, _, view) = setup_headless_window();
    let png = tmp.path().join("private.png");
    make_png(&png, 10, 200, 30);

    let (proj_a_dir, vault_root) = cx.update(|cx| {
        view.update(cx, |app, cx| {
            let slug_a = app.create_project_titled("Unrelated Film").unwrap();
            let proj_a_dir = app.vault.project_dir(&slug_a);
            // User opens New Conversation with NO project selected
            app.new_conv_project = None;
            app.active_section = NavSection::NewConversation;
            app.drop_media(
                AttachmentTarget::NewConversation,
                std::slice::from_ref(&png),
                cx,
            );
            (proj_a_dir, app.vault.root().to_path_buf())
        })
    });
    cx.run_until_parked();
    let staged = cx.update(|cx| {
        view.read(cx)
            .staged_attachments(AttachmentTarget::NewConversation)
    });
    assert_eq!(staged.len(), 1);
    assert!(
        !staged[0].starts_with(&proj_a_dir),
        "image dropped into project-less NewConversation leaked into unrelated selected project!\npath={}\nproj_a={}",
        staged[0].display(),
        proj_a_dir.display()
    );
    assert!(
        staged[0].starts_with(vault_root.join("Conversations")),
        "expected copy under Conversations/, got {}",
        staged[0].display()
    );
}

#[core::prelude::v1::test]
fn atk_drop_file_removed_before_send_not_sent_as_dead_path() {
    let (_, tmp, mut cx, handle, view) = setup_headless_window();
    let wav = tmp.path().join("voice-note.wav");
    std::fs::write(&wav, b"RIFFfakewav").unwrap();

    cx.update_window(handle, |_, _w, cx| {
        view.update(cx, |app, cx| {
            app.seed_idea_project("Removed file").unwrap();
            app.capture_requests = Some(Vec::new());
            // Drop non-image audio into DockedChat
            app.drop_media(AttachmentTarget::DockedChat, std::slice::from_ref(&wav), cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    // User deletes the source file before hitting Send
    std::fs::remove_file(&wav).unwrap();
    let (prompt, notice) = cx
        .update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                app.docked_chat_input
                    .update(cx, |st, cx| st.set_value("Use this audio", w, cx));
                app.submit_docked_studio_chat(w, cx);
                (
                    app.capture_requests
                        .as_ref()
                        .unwrap()
                        .first()
                        .map(|r| r.prompt.clone())
                        .unwrap_or_default(),
                    app.status_notice.clone(),
                )
            })
        })
        .unwrap();

    assert!(
        !prompt.contains(&wav.display().to_string()),
        "deleted file was sent as a dead path in RunRequest.prompt!\nprompt={prompt}\nnotice={notice:?}"
    );
}

#[core::prelude::v1::test]
fn atk_drop_pre_staged_home_image_plus_recording_copies_into_project() {
    let (_, tmp, mut cx, _, view) = setup_headless_window();
    let cover = tmp.path().join("cover.png");
    make_png(&cover, 240, 60, 60);
    let rec = tmp.path().join("take1.mov");
    std::fs::write(&rec, b"movdata").unwrap();

    // Step 1: Drop an image on Home first
    cx.update(|cx| {
        view.update(cx, |app, cx| {
            app.drop_media(AttachmentTarget::Home, std::slice::from_ref(&cover), cx);
        });
    });
    cx.run_until_parked();
    // Step 2: Drop a recording on Home
    cx.update(|cx| {
        view.update(cx, |app, cx| {
            app.drop_media(AttachmentTarget::Home, std::slice::from_ref(&rec), cx);
        });
    });
    cx.run_until_parked();

    let (proj_dir, staged) = cx.update(|cx| {
        let app = view.read(cx);
        (
            app.active_project_dir().expect("new project dir"),
            app.staged_attachments(AttachmentTarget::DockedChat),
        )
    });
    assert_eq!(staged.len(), 1);
    assert!(
        staged[0].starts_with(&proj_dir),
        "pre-staged Home image was NOT moved/copied into the new recording project!\nstaged={}\nproj_dir={}",
        staged[0].display(),
        proj_dir.display()
    );
}
