use crate::state::{DrawTool, InspectorTab, NavSection};
use crate::views::review::{TRANSCRIPT_HEADER, TRANSCRIPT_ITEMS, TRANSCRIPT_PANEL};
use crate::views::timeline_view::read_ui_state;
use crate::{AppAssets, Arc, PathBuf, StudioApp, StudioEventBus, StudioVault, apply_studio_theme};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;
use std::time::{Duration, Instant};

#[core::prelude::v1::test]
fn continuation() {
    walk("full");
}
#[core::prelude::v1::test]
fn silence() {
    walk("silence");
}
#[core::prelude::v1::test]
fn replacement() {
    walk("replacement");
}
#[core::prelude::v1::test]
fn undo_after_cut() {
    walk("undo");
}
#[core::prelude::v1::test]
fn drop_after_search() {
    walk("drop");
}
#[core::prelude::v1::test]
fn undo_after_export_dismissal() {
    walk("export-dismiss");
}
fn walk(stop: &str) {
    let (dir, _tmp, mut cx, handle, view) = setup_headless_window();
    let shots = dir.join("walk-shots").join(stop);
    std::fs::create_dir_all(&shots).unwrap();
    macro_rules! app {
        ($a:ident,$body:expr) => {
            cx.update(|cx| view.update(cx, |$a, _| $body))
        };
    }
    macro_rules! frame {
        () => {{
            cx.run_until_parked();
            cx.update_window(handle, |_, w, cx| {
                w.refresh();
                w.render_frame(cx);
            })
            .unwrap();
        }};
    }
    macro_rules! event {
        ($ev:expr) => {{
            cx.update_window(handle, |_, w, cx| {
                w.dispatch_event($ev, cx);
            })
            .unwrap();
            frame!();
        }};
    }
    macro_rules! shot {
        ($s:expr) => {{
            frame!();
            let img = cx.capture_screenshot(handle).unwrap();
            image::imageops::thumbnail(&img, 1600, 1000)
                .save(shots.join(format!("{}.png", $s)))
                .unwrap();
            app!(
                a,
                eprintln!(
                    "{} {:?} {:?} {}ms words={} selected={:?} export={:?}",
                    $s,
                    a.active_section,
                    a.status_notice,
                    a.timeline_history.current.timeline.total_duration_ms(),
                    a.transcript_words.len(),
                    a.selected_timeline_clip_id,
                    a.export_error
                )
            );
        }};
    }
    frame!();
    shot!("start");
    macro_rules! key {
        ($k:expr) => {{
            cx.update_window(handle, |_, w, cx| {
                w.dispatch_keystroke(Keystroke::parse($k).unwrap(), cx);
            })
            .unwrap();
            frame!();
        }};
    }
    macro_rules! gesture {
        ($x:literal,$y:literal,$u:literal,$v:literal) => {{
            gesture!(
                point(px($x as f32), px($y as f32)),
                point(px($u as f32), px($v as f32))
            )
        }};
        ($from:expr, $to:expr) => {{
            let position = $from;
            let end = $to;
            event!(PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..Default::default()
            }));
            event!(PlatformInput::MouseDown(MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }));
            if end != position {
                event!(PlatformInput::MouseMove(MouseMoveEvent {
                    position: end,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }));
            }
            event!(PlatformInput::MouseUp(MouseUpEvent {
                position: end,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }));
        }};
    }
    macro_rules! click {
        ($x:literal,$y:literal) => {
            gesture!($x, $y, $x, $y)
        };
        ($bounds:expr) => {{
            let center = $bounds.center();
            gesture!(center, center);
        }};
    }
    macro_rules! wait {
        ($a:ident,$cond:expr,$secs:expr) => {{
            let start = Instant::now();
            while !app!($a, {
                $a.tick_background();
                $cond
            }) {
                assert!(
                    start.elapsed() < Duration::from_secs($secs),
                    "timeout {} {:?}",
                    stringify!($cond),
                    app!(a, a.status_notice.clone())
                );
                std::thread::sleep(Duration::from_millis(80));
            }
        }};
    }
    macro_rules! length {
        () => {
            app!(a, a.timeline_history.current.timeline.total_duration_ms())
        };
    }
    macro_rules! json {
        () => {
            app!(
                a,
                serde_json::to_value(&a.timeline_history.current.timeline).unwrap()
            )
        };
    }
    assert!(app!(
        a,
        a.active_section == NavSection::Projects && a.projects.is_empty()
    ));
    if stop == "drop" {
        key!("ctrl-k");
        assert!(app!(a, a.command_palette_open));
        key!("escape");
        shot!("dismissed");
        assert!(!app!(a, a.command_palette_open));
    }
    let position = point(px(850.), px(180.));
    let paths = ExternalPaths(
        [crate::jobs::fixtures::walk_media(&dir, "recording-86s.mkv")]
            .into_iter()
            .collect(),
    );
    for e in [
        FileDropEvent::Entered { position, paths },
        FileDropEvent::Pending { position },
        FileDropEvent::Submit { position },
    ] {
        event!(PlatformInput::FileDrop(e));
    }
    if stop == "drop" {
        shot!("after-drop");
        assert!(app!(a, a.active_section == NavSection::Studio));
        return;
    }
    wait!(a, !a.recording_offers.is_empty(), 30);
    shot!("imported");
    assert_eq!(length!(), 86086);
    assert!(app!(a, a.active_section == NavSection::Studio));
    if stop == "export-dismiss" {
        let original = json!();
        app!(a, {
            a.seek_to(5000);
            a.timeline_split_at_playhead();
            a.open_export_modal();
        });
        assert_ne!(json!(), original);
        shot!("export-open");
        click!(800, 400);
        cx.update_window(handle, |_, w, cx| {
            assert!(w.focused(cx).is_some());
            assert!(!view.read(cx).focus_handle.is_focused(w));
        })
        .unwrap();
        key!("escape");
        assert!(!app!(a, a.export_modal_open));
        key!("ctrl-z");
        assert_eq!(json!(), original);
        return;
    }
    key!("ctrl-k");
    shot!("palette");
    assert!(app!(a, a.command_palette_open));
    key!("escape");
    shot!("closed");
    assert!(!app!(a, a.command_palette_open));
    click!(382, 27);
    click!(409, 178);
    shot!("transcript");
    assert!(read_ui_state().transcript_panel);
    click!(TRANSCRIPT_PANEL.with_borrow(|panel| panel[1]));
    wait!(a, !a.transcript_words.is_empty(), 100);
    shot!("words");
    let count = app!(a, a.edited_words().len());
    click!(TRANSCRIPT_ITEMS.with_borrow(|items| items[0]));
    shot!("word");
    assert!(read_ui_state().transcript_selection.is_some());
    // While editing, Cut immediately follows the transcript heading.
    click!(TRANSCRIPT_HEADER.with_borrow(|header| header[1]));
    shot!("word-cut");
    assert_eq!(app!(a, a.edited_words().len()), count - 1);
    let word_len = length!();
    assert!(word_len < 86086);
    let gap = app!(
        a,
        a.transcript_words
            .windows(2)
            .skip(2)
            .map(|w| (
                (w[0].end_sec * 1000.).round() as u64,
                (w[1].start_sec * 1000.).round() as u64
            ))
            .max_by_key(|(s, e)| e.saturating_sub(*s))
            .unwrap()
    );
    let before_gap = json!();
    // Each rendered pause follows its word, with one extra child per earlier pause.
    let (word, item) = app!(a, {
        let (_, gaps) = a.edited_transcript();
        let (prior, (&word, _)) = gaps
            .iter()
            .enumerate()
            .max_by_key(|(_, (_, pause))| pause.end_ms - pause.start_ms)
            .expect("expected a selectable pause");
        (word, word + 1 + prior)
    });
    let viewport = TRANSCRIPT_PANEL.with_borrow(|panel| panel[1]);
    let pause = || TRANSCRIPT_ITEMS.with_borrow(|items| items[item]);
    event!(PlatformInput::Scroll(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(0.), viewport.center().y - pause().center().y)),
        ..Default::default()
    }));
    shot!("pauses");
    assert!(viewport.contains(&pause().center()));
    click!(pause());
    assert_eq!(
        read_ui_state().transcript_selection,
        Some((word, gap.0 - (86086 - word_len)))
    );
    shot!("gap");
    assert_eq!(app!(a, a.playhead_ms), gap.0 - (86086 - word_len));
    click!(TRANSCRIPT_HEADER.with_borrow(|header| header[1]));
    shot!("gap-cut");
    let cfg = vh_transcript::RoughCutConfig::default();
    let cut_ms = gap.1 - gap.0 - cfg.word_pad_tail_ms - cfg.word_pad_head_ms;
    assert!(length!().abs_diff(word_len - cut_ms) < 40);
    assert_eq!(app!(a, a.edited_words().len()), count - 1);
    let snapshot = json!();
    // A disappearing Cut button can leave the window without focus. Retry from the root only in the continuation.
    macro_rules! focus {
        () => {{
            cx.update_window(handle, |_, w, cx| {
                w.focus(&view.read(cx).focus_handle.clone(), cx)
            })
            .unwrap();
            frame!();
        }};
    }
    cx.update_window(handle, |_, w, cx| {
        eprintln!(
            "focus {:?} text {}",
            w.focused(cx).is_some(),
            view.read(cx).text_input_focused(w, cx)
        );
    })
    .unwrap();
    key!("ctrl-z");
    shot!("undo-first");
    if stop == "undo" || stop == "silence" {
        assert_eq!(json!(), before_gap);
        assert_eq!(length!(), word_len);
        return;
    }
    if length!() != word_len {
        focus!();
        key!("ctrl-z");
    }
    shot!("undo");
    assert_eq!(length!(), word_len);
    key!("ctrl-shift-z");
    shot!("redo");
    assert_eq!(json!(), snapshot);
    click!(1350, 26);
    click!(735, 840);
    shot!("selected");
    assert!(app!(a, a.selected_timeline_clip_id.is_some()));
    key!("delete");
    shot!("delete-first");
    if json!() == snapshot {
        focus!();
        key!("delete");
    }
    shot!("deleted");
    assert_ne!(json!(), snapshot);
    key!("ctrl-z");
    assert_eq!(json!(), snapshot);
    click!(735, 840);
    // Picture selects without leaving Chat. Open Clip settings before editing scale.
    assert!(app!(a, a.inspector_tab == InspectorTab::Chat));
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |a, cx| {
            crate::views::studio_menu::StudioCommand::Clip.run(a, w, cx);
        });
    })
    .unwrap();
    frame!();
    assert!(app!(a, a.inspector_tab == InspectorTab::Clip));
    click!(1480, 362);
    gesture!(1440, 422, 1490, 422);
    shot!("changed");
    assert!(app!(
        a,
        a.timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .any(|c| c.transform.scale > 1.1)
    ));
    click!(1350, 26);
    shot!("chat");
    assert!(app!(a, a.inspector_tab == InspectorTab::Chat));
    let before = length!();
    // Headless GPUI has no native file picker. Resume with its selected path.
    let src = crate::jobs::fixtures::walk_media(&dir, "replacement.mkv");
    let duration = StudioApp::replacement_duration(&src).unwrap();
    assert_eq!(duration, 76086);
    app!(a, {
        let slug = a.selected_slug.clone().unwrap();
        let new =
            crate::jobs::copy_recording_into_inputs(&a.vault.project_dir(&slug), &src).unwrap();
        let old = a.timeline_history.current.timeline.video_clips[0]
            .asset_path
            .clone();
        a.replace_media(&slug, &old, std::path::Path::new(&new), duration);
        assert!(
            a.timeline_history
                .current
                .timeline
                .video_clips
                .iter()
                .all(|c| c.asset_path.ends_with("replacement.mkv"))
        );
    });
    shot!("replaced");
    assert_eq!(length!(), before - (86086 - duration));
    assert_eq!(
        app!(
            a,
            a.timeline_history
                .current
                .timeline
                .video_clips
                .last()
                .unwrap()
                .source_out_ms
        ),
        duration
    );
    assert_eq!(
        app!(a, a.status_notice.clone()).as_deref(),
        Some("Replaced the video and shortened 1 clip to fit its length.")
    );
    if stop == "replacement" {
        return;
    }
    click!(1090, 717);
    shot!("annotate");
    click!(368, 674);
    assert!(app!(a, a.active_tool == DrawTool::Rect));
    gesture!(505, 302, 707, 444);
    shot!("box");
    assert!(app!(a, !a.overlays.is_empty()));
    click!(1390, 870);
    assert!(app!(a, a.selected_timeline_clip_id.is_some()));
    let unchanged = json!();
    key!("s");
    key!("space");
    key!("delete");
    shot!("typed");
    assert_eq!(json!(), unchanged);
    assert!(!app!(a, a.is_playing));
    let draft = cx.update(|cx| view.read(cx).docked_chat_input.read(cx).value().to_string());
    assert_eq!(draft, "s ");
    // Simulate an already running assistant. Its queue is the offline send boundary.
    let id = app!(a, {
        let mut db = vh_ledger::Ledger::open(&a.vault.ledger_path()).unwrap();
        let conv = db
            .create_conversation(vh_ledger::NewConversationParams {
                title: "Walk".into(),
                project_slug: a.selected_slug.clone(),
                lead_agent_id: a.docked_chat_agent.clone(),
                participants: vec![a.docked_chat_agent.clone()],
                engine: a.new_conv_engine,
                model: Some(a.new_conv_model.clone()),
                reasoning_effort: a.new_conv_effort,
                execution_mode: a.new_conv_mode,
                parent_conversation_id: None,
            })
            .unwrap();
        let id = conv.id.clone();
        a.conversations.push(conv);
        a.active_conversation_id = Some(id.clone());
        a.active_runs.insert(7, super::fake_run(&id, 1, 0));
        a.conv_active_run.insert(id.clone(), 7);
        assert!(a.is_conv_running(&id));
        id
    });
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |a, cx| {
            a.docked_chat_input
                .update(cx, |st, cx| st.set_value("Blur the boxed area", w, cx));
            w.focus(&a.docked_chat_input.read(cx).focus_handle(cx), cx);
        });
    })
    .unwrap();
    frame!();
    key!("enter");
    shot!("request");
    app!(a, {
        let msg = &a.queued_messages[&id][0];
        assert_eq!(msg.body, "Blur the boxed area");
        assert!(
            msg.attachments
                .iter()
                .any(|p| p.is_file() && p.extension().is_some_and(|ext| ext == "png"))
        );
        a.queued_messages.remove(&id);
        a.conv_active_run.remove(&id);
        a.active_runs.remove(&7);
    });
    click!(1105, 27);
    assert!(app!(a, a.final_check_open));
    wait!(
        a,
        !a.scorecards.is_empty() && a.scorecard_jobs.is_empty(),
        40
    );
    shot!("checked");
    click!(1200, 365);
    shot!("modal");
    assert!(app!(a, a.export_modal_open));
    click!(980, 658);
    shot!("render");
    assert!(app!(a, a.export_in_progress));
    wait!(a, !a.export_in_progress, 420);
    shot!("complete");
    let path = app!(a, {
        assert!(
            a.export_result && a.export_modal_open,
            "{:?}",
            a.export_error
        );
        a.last_exports[a.selected_slug.as_ref().unwrap()].clone()
    });
    assert!(path.is_file());
    let result = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(result.status.success());
    let seconds = String::from_utf8(result.stdout)
        .unwrap()
        .trim()
        .parse::<f64>()
        .unwrap();
    eprintln!("file {:?} seconds {seconds} timeline {}", path, length!());
    std::fs::copy(&path, dir.join("walk-output.mp4")).unwrap();
    assert!((seconds - length!() as f64 / 1000.).abs() <= 0.2);
}
fn setup_headless_window() -> (
    PathBuf,
    tempfile::TempDir,
    HeadlessAppContext,
    AnyWindowHandle,
    Entity<StudioApp>,
) {
    sized_sidebar_window(1600., 1000.)
}

fn sized_sidebar_window(
    width: f32,
    height: f32,
) -> (
    PathBuf,
    tempfile::TempDir,
    HeadlessAppContext,
    AnyWindowHandle,
    Entity<StudioApp>,
) {
    studio_window(width, height, true)
}

fn studio_window(
    width: f32,
    height: f32,
    gpu: bool,
) -> (
    PathBuf,
    tempfile::TempDir,
    HeadlessAppContext,
    AnyWindowHandle,
    Entity<StudioApp>,
) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .canonicalize()
        .unwrap();
    let tmp = tempfile::tempdir_in(&dir).unwrap();
    let vault = StudioVault::new(tmp.path().to_owned());
    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(AppAssets),
        move || {
            if gpu {
                platform::current_headless_renderer()
            } else {
                Ok(None)
            }
        },
    );
    let (handle, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        apply_studio_theme(true, None, cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(width), px(height)),
                })),
                focus: false,
                show: false,
                ..Default::default()
            },
            cx,
            move |w, cx| cx.new(|cx| StudioApp::new(vault, Arc::new(StudioEventBus::new()), w, cx)),
        )
        .unwrap()
    });
    (dir, tmp, cx, handle, view)
}

#[core::prelude::v1::test]
fn adversarial_drop_rapid_same_tick_after_keyboard() {
    let (dir, _tmp, mut cx, handle, view) = setup_headless_window();
    let frame = |cx: &mut HeadlessAppContext| {
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
        })
        .unwrap();
    };
    frame(&mut cx);
    cx.update_window(handle, |_, w, cx| {
        w.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx);
    })
    .unwrap();
    frame(&mut cx);

    let position = point(px(850.), px(180.));
    let paths = ExternalPaths(
        [crate::jobs::fixtures::walk_media(&dir, "recording-86s.mkv")]
            .into_iter()
            .collect(),
    );
    // Dispatch Entered, Pending, Submit back-to-back without rendering a frame between them.
    cx.update_window(handle, |_, w, cx| {
        w.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }),
            cx,
        );
        w.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Pending { position }),
            cx,
        );
        w.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Submit { position }),
            cx,
        );
    })
    .unwrap();
    frame(&mut cx);

    let section = cx.update(|cx| view.read(cx).active_section);
    assert_eq!(
        section,
        NavSection::Studio,
        "rapid same-tick Entered+Pending+Submit after keyboard must open Studio"
    );
}

fn volume_video(path: PathBuf) -> crate::state::ChatVideoPlayback {
    crate::state::ChatVideoPlayback {
        path,
        title: "Playback preview".into(),
        playhead_ms: 1234,
        duration_ms: 8000,
        is_playing: false,
        expanded_lightbox: true,
        last_tick: None,
        current_frame: None,
        scrub_bounds: std::rc::Rc::default(),
        scrubbing: false,
    }
}

#[core::prelude::v1::test]
fn volume_slider_render() {
    let (_, tmp, mut cx, handle, view) = setup_headless_window();
    for (dark, name) in [
        (true, "volume-slider.png"),
        (false, "volume-slider-light.png"),
    ] {
        cx.update_window(handle, |_, w, cx| {
            apply_studio_theme(dark, Some(w), cx);
            view.update(cx, |app, cx| {
                app.is_dark = dark;
                app.chat_video_player = Some(volume_video(tmp.path().join("preview.mp4")));
                app.studio_defaults.volume.set(40);
                app.volume_open = None;
                cx.notify();
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
        })
        .unwrap();
        cx.update_window(handle, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(px(1206.), px(847.)),
                    ..Default::default()
                }),
                cx,
            );
            w.refresh();
            w.render_frame(cx);
            assert!(view.read(cx).volume_open.is_some());
        })
        .unwrap();
        let img = cx.capture_screenshot(handle).unwrap();
        if let Some(dir) = std::env::var_os("CLIPNIC_VOLUME_SHOTS") {
            img.save(PathBuf::from(dir).join(name)).unwrap();
        }
        cx.update_window(handle, |_, w, cx| {
            let position = point(px(1144.), px(847.));
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            // Font metrics differ between machines, so aim at the slider's laid out track.
            let track = view.read(cx).volume_drag.expect("mouse down starts a volume drag");
            let at = |frac: f32| track.origin.x + track.size.width * frac;
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(at(0.5), px(847.)),
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
                cx,
            );
            let clicked = view.read(cx).studio_defaults.volume.effective();
            assert!((49..=51).contains(&clicked), "{clicked}");
            let position = point(at(0.75), px(847.));
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            let level = view.read(cx).studio_defaults.volume.effective();
            assert!((74..=76).contains(&level), "{level}");
            w.dispatch_keystroke(Keystroke::parse("up").unwrap(), cx);
            assert_eq!(view.read(cx).studio_defaults.volume.effective(), level + 5);
            w.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position,
                    delta: ScrollDelta::Lines(point(0., -1.)),
                    ..Default::default()
                }),
                cx,
            );
            assert_eq!(view.read(cx).studio_defaults.volume.effective(), level);
            assert!(view.read(cx).volume_drag.is_none());
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(px(980.), px(847.)),
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
    }
}

#[cfg(target_os = "linux")]
#[core::prelude::v1::test]
fn volume_debounces_ffplay_at_current_playhead() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    const ENV: &str = "CLIPNIC_VOLUME_FIXTURE";
    let Some(root) = std::env::var_os(ENV) else {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("ffplay");
        fs::write(
            &script,
            r#"#!/bin/sh
echo "$$ $*" >> "$CLIPNIC_VOLUME_FIXTURE/starts"
exec /bin/sleep 15
"#,
        )
        .unwrap();
        fs::set_permissions(script, fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(ENV, tmp.path())
            .env("PATH", format!("{}:/usr/bin:/bin", tmp.path().display()))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    };
    let root = PathBuf::from(root);
    let path = root.join("clip.mp4");
    fs::write(&path, b"fixture").unwrap();
    let starts = |n| {
        let start = Instant::now();
        loop {
            let log = fs::read_to_string(root.join("starts")).unwrap_or_default();
            if log.lines().count() >= n {
                return log;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "{log}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let (_, _tmp, mut cx, _, view) = setup_headless_window();
    cx.update(|cx| {
        view.update(cx, |app, _| {
            let mut player = volume_video(path);
            player.is_playing = true;
            app.chat_video_player = Some(player);
            app.restart_chat_audio();
            assert!(starts(1).contains("-volume 100 "));
            for level in [80, 60, 45, 32] {
                app.set_volume(level);
                app.flush_volume(app.volume_changed.unwrap() + Duration::from_millis(50));
            }
            app.chat_video_player.as_mut().unwrap().playhead_ms = 2345;
            let now = app.volume_changed.unwrap() + Duration::from_millis(110);
            app.flush_volume(now);
            app.flush_volume(now);
            let log = starts(2);
            let lines: Vec<_> = log.lines().collect();
            assert_eq!(lines.len(), 2);
            assert!(
                lines[1].contains("-volume 32 ") && lines[1].contains("-ss 2.345 "),
                "{log}"
            );
            let live = |line: &str| {
                PathBuf::from(format!("/proc/{}", line.split_whitespace().next().unwrap())).exists()
            };
            assert!(!live(lines[0]) && live(lines[1]));
            app.set_volume(0);
            assert!(!live(lines[1]));
            app.restart_chat_audio();
            app.toggle_mute();
            assert!(starts(3).lines().last().unwrap().contains("-volume 32 "));
            app.toggle_mute();
            app.restart_chat_audio();
            assert_eq!(starts(3).lines().count(), 3);
        });
    });
}


#[core::prelude::v1::test]
fn studio_route_launch() {
    use vh_core::AgentId;
    let (dir, tmp, mut cx, handle, view) = setup_headless_window();
    let result = cx
        .update_window(handle, |_, w, cx| {
            view.update(cx, |a, cx| {
                a.mock_chat_engine = true;
                a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
                    .load_ai_team()
                    .unwrap();
                let (_, conv) = a.seed_idea_project_for_render("Routing test").unwrap();
                let id = &conv.id;
                vh_ledger::Ledger::open(&a.vault.ledger_path())
                    .unwrap()
                    .upsert_conversation_session(
                        id,
                        &AgentId::new("motion"),
                        conv.engine,
                        "dash-session",
                    )
                    .unwrap();
                std::fs::write(tmp.path().join("@Echo audio.wav"), b"fixture").unwrap();
                a.staged_attachments_mut(crate::state::AttachmentTarget::DockedChat)
                    .push(tmp.path().join("@Echo audio.wav"));
                a.docked_chat_input
                    .update(cx, |st, cx| st.set_value("Zoom on the beat", w, cx));
                a.submit_docked_studio_chat(w, cx);
                let run = a.active_run_for_conv(id).unwrap();
                let first = (
                    run.agent_id.clone(),
                    run.session_id.clone(),
                    a.pending_team_queues.contains_key(id),
                );
                a.docked_chat_input
                    .update(cx, |st, cx| st.set_value("Cut the intro", w, cx));
                a.submit_docked_studio_chat(w, cx);
                a.pick_studio_agent(Some(AgentId::new("audio")));
                let active = a.active_run_for_conv(id).unwrap().agent_id.clone();
                a.send_queued_message_now(id, 0, cx);
                assert!(a.is_conv_running(id));
                a.send_queued_message_now(id, 0, cx);
                let next = a.active_run_for_conv(id).unwrap().agent_id.clone();
                let answer = a.active_run_for_conv(id).unwrap().message_id.clone();
                a.stop_run_for_conv(id);
                a.load_messages_for_conv(id);
                a.pick_studio_agent(None);
                a.regenerate_assistant_message(answer, cx);
                let regenerated = a.active_run_for_conv(id).map(|r| r.agent_id.clone());
                a.stop_run_for_conv(id);
                (first, active, next, regenerated)
            })
        })
        .unwrap();
    let ((first, session, extra), active, next, regenerated) = result;
    assert_eq!(first.as_str(), "motion");
    assert_eq!(session.as_deref(), Some("dash-session"));
    assert!(!extra);
    assert_eq!(active, first);
    assert_eq!(next.as_str(), "story-editor");
    assert_eq!(regenerated, Some(next));
}

#[core::prelude::v1::test]
fn studio_route_chip() {
    let (dir, _tmp, mut cx, handle, view) = setup_headless_window();
    cx.update(|cx| {
        view.update(cx, |a, _| {
            a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
                .load_ai_team()
                .unwrap();
            a.seed_idea_project_for_render("Route preview").unwrap();
            a.status_notice = None;
            let bytes =
                std::fs::read(dir.join("../studio-vault/AI Team/Portraits/thumbs/motion.png"))
                    .unwrap();
            a.portraits.insert(
                "motion".into(),
                crate::jobs::decode_png_to_render_image(&bytes).unwrap(),
            );
        });
    });
    cx.run_until_parked();
    for dark in [true, false] {
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |a, cx| {
                a.sync_studio_draft(w, cx);
                a.is_dark = dark;
                apply_studio_theme(dark, Some(w), cx);
                a.docked_chat_input
                    .update(cx, |s, cx| s.set_value("Zoom in on the beat", w, cx));
                cx.notify();
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
        })
        .unwrap();
        let img = cx.capture_screenshot(handle).unwrap();
        if let Some(out) = std::env::var_os("ROUTE_SHOTS") {
            img.save(PathBuf::from(out).join(if dark { "dark.png" } else { "light.png" }))
                .unwrap();
        }
    }
    for (index, expected) in [(2usize, "audio"), (0, "motion")] {
        cx.update_window(handle, |_, w, cx| {
            w.click("studio-route-chip", cx);
            w.click(("studio-route", index), cx);
        }).unwrap();
        cx.run_until_parked();
        let chosen = cx.update(|cx| {
            let a = view.read(cx);
            a.studio_lead(a.docked_conversation(), "Zoom in on the beat", None)
        });
        assert_eq!(chosen.as_str(), expected);
    }
}


#[core::prelude::v1::test]
fn timeline_click_ticks() {
    let (_, _tmp, mut cx, handle, view) = setup_headless_window();
    macro_rules! app {
        ($a:ident,$body:expr) => {
            cx.update(|cx| view.update(cx, |$a, _| $body))
        };
    }
    let frame = |cx: &mut HeadlessAppContext| {
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
        })
        .unwrap();
    };
    app!(a, {
        a.seed_idea_project("Timeline clicks").unwrap();
        a.timeline_add_clip("inputs/source.mp4".into(), "Picture".into(), 25_000);
        a.timeline_history
            .current
            .timeline
            .captions
            .push(vh_timeline::CaptionClip {
                cue_id: "one".into(),
                start_ms: 0,
                end_ms: 25000,
                text: "Test caption".into(),
            });
        a.waveform_peaks = vec![0.5; 100];
    });
    frame(&mut cx);
    let gesture = |cx: &mut HeadlessAppContext, position, end, shift| {
        let modifiers = Modifiers {
            shift,
            ..Default::default()
        };
        let mut events = vec![
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                modifiers,
                ..Default::default()
            }),
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                modifiers,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
        ];
        if position != end {
            events.push(PlatformInput::MouseMove(MouseMoveEvent {
                position: end,
                modifiers,
                pressed_button: Some(MouseButton::Left),
            }));
        }
        events.push(PlatformInput::MouseUp(MouseUpEvent {
            position: end,
            modifiers,
            button: MouseButton::Left,
            click_count: 1,
        }));
        for event in events {
            cx.update_window(handle, |_, w, cx| {
                w.dispatch_event(event, cx);
            })
            .unwrap();
            frame(cx);
        }
    };
    let mut misses = vec![];
    for zoom in [1., 3.] {
        app!(a, a.timeline_zoom = zoom);
        frame(&mut cx);
        for ms in [0_u64, 5000, 10000, 25000] {
            let fraction = ms as f32 / 25000.;
            app!(a, {
                let scroll = &a.timeline_scroll_handle;
                scroll.set_offset(point(-scroll.max_offset().x * fraction, px(0.)));
            });
            frame(&mut cx);
            for lane in ["ruler", "picture", "sound", "captions"] {
                let position = app!(a, {
                    a.playhead_ms = 13000;
                    a.remove_timeline_tag();
                    let scroll = &a.timeline_scroll_handle;
                    if zoom > 1. && ms > 0 {
                        assert!(scroll.offset().x < px(0.));
                    }
                    let b = scroll.bounds();
                    let x = b.origin.x
                        + scroll.offset().x
                        + px(8.)
                        + (b.size.width * zoom - px(20.)) * fraction;
                    let ruler = a.timeline_bounds.get();
                    let picture = read_ui_state()
                        .preview_size_mode
                        .v1_height_px(a.studio_narrow);
                    let height = if a.studio_narrow { 36. } else { 44. };
                    let y = match lane {
                        "ruler" => ruler.center().y,
                        "picture" => ruler.bottom() + px(4. + picture / 2.),
                        "sound" => ruler.bottom() + px(8. + picture + height / 2.),
                        _ => ruler.bottom() + px(12. + picture + height * 1.5),
                    };
                    point(x, y)
                });
                gesture(&mut cx, position, position, false);
                let actual = app!(a, a.playhead_ms);
                assert_eq!(
                    app!(a, a.timeline_tag.as_ref().map(|t| t.anchor)),
                    Some(actual),
                    "{lane} at {ms}"
                );
                if actual.abs_diff(ms) > 16
                    || (lane == "picture" && app!(a, a.selected_timeline_clip_id.is_none()))
                {
                    misses.push((zoom, ms, lane, actual, position));
                }
            }
        }
    }
    assert!(misses.is_empty(), "{misses:?}");
    assert_eq!(app!(a, a.timeline_tag_label()).as_deref(), Some("0:25.000"));
    app!(a, {
        a.status_notice = None;
        a.timeline_zoom = 1.;
        a.timeline_scroll_handle.set_offset(Point::default());
        a.inspector_open = false;
    });
    frame(&mut cx);
    let b = app!(a, a.timeline_bounds.get());
    let picture_y = app!(a, {
        let height = read_ui_state().preview_size_mode.v1_height_px(a.studio_narrow);
        b.bottom() + px(4. + height / 2.)
    });
    for y in [b.center().y, picture_y] {
        for (ms, shift) in [(5200, false), (12800, true)] {
            let position = point(b.origin.x + b.size.width * (ms as f32 / 25000.), y);
            gesture(&mut cx, position, position, shift);
        }
        app!(a, {
            assert!(!a.inspector_open);
            assert_eq!(a.timeline_tag_label().unwrap(), "0:05.200 to 0:12.800");
        });
    }
    app!(a, {
        a.show_inspector(InspectorTab::Chat);
    });
    for (dark, file) in [(true, "tag-chip.png"), (false, "tag-chip-light.png")] {
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |a, _| a.is_dark = dark);
            apply_studio_theme(dark, Some(w), cx);
        })
        .unwrap();
        frame(&mut cx);
        if let Some(dir) = std::env::var_os("CLIPNIC_TAG_SHOTS") {
            cx.capture_screenshot(handle)
                .unwrap()
                .save(PathBuf::from(dir).join(file))
                .unwrap();
        }
    }
    let b = app!(a, a.timeline_bounds.get());
    let tag = app!(a, a.timeline_tag.clone());
    let start = b.center();
    let end = point(start.x + b.size.width / 4., start.y);
    gesture(&mut cx, start, end, false);
    assert!(app!(a, a.playhead_ms).abs_diff(18750) <= 16);
    assert_eq!(app!(a, a.timeline_tag.clone()), tag);
    let handle = point(b.origin.x + px(4.), b.bottom() + px(30.));
    gesture(&mut cx, handle, point(handle.x + px(80.), handle.y), false);
    assert!(
        app!(
            a,
            a.timeline_history.current.timeline.video_clips[0].source_in_ms
        ) > 0
    );
    assert_eq!(app!(a, a.timeline_tag.clone()), tag);
}

#[core::prelude::v1::test]
fn timeline_click_tag_lifecycle_and_request() {
    let (_, _tmp, mut cx, handle, view) = setup_headless_window();
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, cx| {
            let (slug, conv) = app.seed_idea_project("Timeline context").unwrap();
            app.capture_requests = Some(Vec::new());
            app.inspector_open = false;
            app.playhead_ms = 1000;
            app.tag_playhead(false);
            app.playhead_ms = 12800;
            app.tag_playhead(false);
            app.tag_playhead(false);
            assert_eq!(app.timeline_tag_label().unwrap(), "0:12.800");
            app.remove_timeline_tag();
            assert!(app.timeline_tag.is_none());
            app.tag_playhead(false);
            app.playhead_ms = 5200;
            app.tag_playhead(true);
            assert_eq!(app.timeline_tag_label().unwrap(), "0:05.200 to 0:12.800");
            let revision = app.timeline_history.current.revision;
            app.timeline_history.current.revision += 1;
            assert!(app.timeline_tag_label().unwrap().contains("old revision"));
            app.docked_chat_input.update(cx, |st, cx| st.set_value("tighten this part", w, cx));
            app.submit_docked_studio_chat(w, cx);
            assert!(app.timeline_tag.is_none());
            let requests = app.capture_requests.as_ref().unwrap();
            assert_eq!(requests.len(), 1);
            assert!(requests[0].prompt.contains(&format!(
                "tighten this part\n\nTimeline time: 0:05.200 to 0:12.800 (old revision {revision}, project {slug})"
            )));
            let id = conv.id;
            app.active_runs.insert(7, super::fake_run(&id, 1, 0));
            app.conv_active_run.insert(id.clone(), 7);
            app.tag_playhead(false);
            let tag = app.timeline_tag.clone();
            app.docked_chat_input.update(cx, |st, cx| st.set_value("queued edit", w, cx));
            app.submit_docked_studio_chat(w, cx);
            assert!(app.timeline_tag.is_none());
            let queued = &app.queued_messages[&id][0];
            assert_eq!(queued.body, "queued edit");
            assert_eq!(queued.timeline_tag, tag);
            app.conv_active_run.remove(&id);
            app.active_runs.remove(&7);
            app.timeline_history.current.revision += 1;
            app.playhead_ms = 9000;
            app.tag_playhead(false);
            app.send_queued_message_now(&id, 0, cx);
            let requests = app.capture_requests.as_ref().unwrap();
            assert_eq!(requests.len(), 2);
            assert!(requests[1].prompt.contains(&format!(
                "queued edit\n\nTimeline time: 0:05.200 (old revision {}, project {slug})",
                revision + 1
            )));
            assert_eq!(app.timeline_tag_label().unwrap(), "0:09.000");
            let msg = app.messages.last().unwrap().id.clone();
            app.begin_edit_message(msg, "queued edit".into(), w, cx);
            app.edit_message_input.update(cx, |st, cx| st.set_value("edited request", w, cx));
            app.commit_edit_and_rerun(w, cx);
            assert!(app.capture_requests.as_ref().unwrap()[2].prompt.contains(
                "edited request\n\nTimeline time: 0:05.200 (old revision"
            ));
            assert_eq!(app.timeline_tag_label().unwrap(), "0:09.000");
            app.create_project_titled("Other project").unwrap();
            assert!(app.timeline_tag.is_none());
            app.select_project(&slug);
            assert!(app.timeline_tag.is_none());
        });
    }).unwrap();
}

#[core::prelude::v1::test]
fn sidebar_persists_and_seek_is_quiet() {
    let (_, _tmp, mut cx, handle, view) = setup_headless_window();
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, cx| {
            let slug = app.create_project_titled("Project").unwrap();
            app.toggle_sidebar();
            let other = cx.new(|cx| {
                StudioApp::new(app.vault.clone(), Arc::new(StudioEventBus::new()), w, cx)
            });
            app.status_notice = None;
            app.apply_studio_event(vh_core::StudioEvent::SeekTimelineRequested {
                slug,
                position_ms: 10,
            });
            assert_eq!(
                (other.read(cx).sidebar_collapsed, app.status_notice.clone()),
                (true, None)
            );
        });
    })
    .unwrap();
}

#[core::prelude::v1::test]
fn sidebar_interactions() {
    for (width, height) in [(1000., 700.), (1600., 1000.)] {
        let (_, _tmp, mut cx, handle, view) = sized_sidebar_window(width, height);
        macro_rules! app {
            ($a:ident,$body:expr) => {
                cx.update(|cx| view.update(cx, |$a, _| $body))
            };
        }
        macro_rules! frame {
            () => {{
                cx.run_until_parked();
                cx.update_window(handle, |_, w, cx| {
                    w.refresh();
                    w.render_frame(cx);
                })
                .unwrap();
            }};
        }
        macro_rules! event {
            ($ev:expr) => {{
                cx.update_window(handle, |_, w, cx| {
                    w.dispatch_event($ev, cx);
                })
                .unwrap();
                frame!();
            }};
        }
        macro_rules! key {
            ($k:expr) => {{
                cx.update_window(handle, |_, w, cx| {
                    w.dispatch_keystroke(Keystroke::parse($k).unwrap(), cx);
                })
                .unwrap();
                frame!();
            }};
        }
        macro_rules! gesture {
            ($x:literal,$y:literal,$u:literal,$v:literal) => {{
                gesture!(
                    point(px($x as f32), px($y as f32)),
                    point(px($u as f32), px($v as f32))
                )
            }};
            ($from:expr, $to:expr) => {{
                let position = $from;
                let end = $to;
                event!(PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    ..Default::default()
                }));
                event!(PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }));
                if end != position {
                    event!(PlatformInput::MouseMove(MouseMoveEvent {
                        position: end,
                        pressed_button: Some(MouseButton::Left),
                        ..Default::default()
                    }));
                }
                event!(PlatformInput::MouseUp(MouseUpEvent {
                    position: end,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }));
            }};
        }
        macro_rules! click {
            ($x:literal,$y:literal) => {
                gesture!($x, $y, $x, $y)
            };
            ($bounds:expr) => {{
                let center = $bounds.center();
                gesture!(center, center);
            }};
        }

        let slug = app!(a, {
            let first = a.create_project_titled("Café tour v42").unwrap();
            a.project_action(&first, crate::state::sidebar::Action::Pin);
            let archive = a.create_project_titled("The old market").unwrap();
            a.project_action(&archive, crate::state::sidebar::Action::Archive);
            let slug = a
                .create_project_titled("An evening by the river with the whole team")
                .unwrap();
            std::fs::write(
                a.vault.project_dir(&slug).join("inputs/test.mov"),
                b"recording",
            )
            .unwrap();
            settle(a);
            a.active_section = NavSection::Projects;
            a.status_notice = None;
            slug
        });
        for dark in [true, false] {
            cx.update(|cx| {
                apply_studio_theme(dark, None, cx);
                view.update(cx, |app, cx| {
                    app.is_dark = dark;
                    cx.notify();
                });
            });
            macro_rules! shot {
                ($name:literal) => {{
                    frame!();
                    if let Some(out) = std::env::var_os("CLIPNIC_SIDEBAR_SHOTS") {
                        let img = cx.capture_screenshot(handle).unwrap();
                        let suffix = match (dark, width < 1100.) {
                            (true, true) => "",
                            (true, false) => "-1600",
                            (false, true) => "-light",
                            (false, false) => "-light-1600",
                        };
                        image::imageops::thumbnail(&img, width as u32, height as u32)
                            .save(PathBuf::from(out).join(format!("{}{suffix}.png", $name)))
                            .unwrap();
                    }
                }};
            }
            frame!();
            event!(PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(90.),px(222.)),
                ..Default::default()
            }));
            shot!("sidebar-open");
            if width < 1100. {
                click!(176, 28);
                assert!(app!(a, a.sidebar_collapsed));
            } else {
                key!("ctrl-b");
            }
            shot!("sidebar-closed");
            click!(28, 28);
            assert!(!app!(a, a.sidebar_collapsed));
            key!("ctrl-b");
            assert!(app!(a, a.sidebar_collapsed));
            key!("ctrl-b");
            event!(PlatformInput::MouseDown(MouseDownEvent {
                position: point(px(95.), px(144.)),
                button: MouseButton::Right,
                click_count: 1,
                ..Default::default()
            }));
            assert!(app!(a, a.sidebar.menu.is_some()));
            shot!("sidebar-menu");
            key!("escape");
            if width < 1100. {
                click!(180, 222);
                assert!(app!(a, a.sidebar.menu.as_ref().is_some_and(|m| m.0 == slug && !m.1)));
                key!("enter");
                assert!(app!(a, a.pinned(&slug)));
                click!(159, 190);
                assert!(!app!(a, a.pinned(&slug)));
                click!(708, 542);
                assert!(app!(a, a.sidebar.menu.as_ref().is_some_and(|m| m.0 == slug && m.1)));
                key!("down");
                key!("enter");
                assert!(app!(a, a.sidebar.edit.as_ref().is_some_and(|e|e.0==slug && e.1)));
                key!("escape");
            }
            app!(a, a.sidebar.archive_open = true);
            shot!("archived");
            key!("escape");
            cx.update_window(handle, |_, w, cx| {
                view.update(cx, |a, cx| a.ask_delete(&slug, w, cx));
            })
            .unwrap();
            shot!("delete-dialog");
            let focused = cx
                .update_window(handle, |_, w, cx| {
                    view.read(cx)
                        .sidebar
                        .confirm
                        .as_ref()
                        .is_some_and(|c| c.3.is_focused(w) && c.2 == 1)
                })
                .unwrap();
            assert!(focused);
            key!("enter");
            assert!(app!(
                a,
                a.sidebar.confirm.is_none() && a.vault.project_dir(&slug).exists()
            ));
            cx.update_window(handle, |_, w, cx| {
                view.update(cx, |a, cx| a.ask_delete(&slug, w, cx));
            })
            .unwrap();
            frame!();
            key!("escape");
            assert!(app!(a, a.sidebar.confirm.is_none()));
            app!(a, a.status_notice = Some("Long notice ".repeat(25)));
            shot!("notice-long");
            app!(a, a.status_notice = None);
        }
        app!(a, {
            a.export_owner = Some(slug.clone());
            for action in [
                crate::state::sidebar::Action::Archive,
                crate::state::sidebar::Action::Delete,
            ] {
                a.project_action(&slug, action);
                assert!(a.projects.iter().any(|p| p.slug == slug));
            }
            a.export_owner = None;
            a.select_project(&slug);
            a.active_section = NavSection::Studio;
        });
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |a, cx| a.ask_delete(&slug, w, cx));
        })
        .unwrap();
        frame!();
        key!("tab");
        key!("enter");
        assert!(app!(
            a,
            a.active_section == NavSection::Projects
                && a.selected_slug.is_none()
                && !a.vault.project_dir(&slug).exists()
        ));
        app!(
            a,
            a.project_action(&slug, crate::state::sidebar::Action::Undo)
        );
        assert!(app!(
            a,
            a.vault.project_dir(&slug).join("inputs/test.mov").exists()
        ));
    }
}

#[core::prelude::v1::test]
fn sidebar_rename() {
    let (_, _tmp, mut cx, handle, view) = sized_sidebar_window(1000., 700.);
    let slug =
        cx.update(|cx| view.update(cx, |app, _| app.create_project_titled("Start").unwrap()));
    for (grid, key, value, expected) in [
        (false, "escape", "Cancelled", "Start"),
        (false, "enter", "  Saved   ", "Saved"),
        (true, "blur", "Grid edit", "Grid edit"),
    ] {
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                app.active_section = if grid {
                    NavSection::Projects
                } else {
                    NavSection::Studio
                };
                app.rename_inline(&slug, grid, w, cx);
                let input = app.sidebar.edit.as_ref().unwrap().2.clone();
                input.update(cx, |input, cx| input.set_value(value, w, cx));
                cx.notify();
            });
            w.refresh();
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            if key == "blur" {
                w.focus(&view.read(cx).focus_handle.clone(), cx);
            } else {
                w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
        })
        .unwrap();
        cx.update(|cx| {
            let app = view.read(cx);
            assert!(app.sidebar.edit.is_none(), "{key}");
            assert_eq!(app.projects[0].title, expected, "{key}");
            assert_eq!(app.projects[0].slug, slug);
            if !grid {
                assert_eq!(app.sidebar.window_title, format!("{expected} | Clipnic"));
            }
            assert!(app.vault.project_dir(&slug).is_dir());
        });
    }
}

#[core::prelude::v1::test]
fn model_chip_hit_areas() {
    const CHIP: &str = "composer-model";
    for (section, name) in [
        (NavSection::Studio, "studio"),
        (NavSection::Projects, "projects"),
        (NavSection::NewConversation, "draft"),
        (NavSection::Conversation, "chat"),
    ] {
        let (_, _tmp, mut cx, handle, view) = setup_headless_window();
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                let (_, chat) = app.seed_idea_project_for_render("Model chip").unwrap();
                match section {
                    NavSection::Conversation => app.open_conversation(&chat.id, cx),
                    NavSection::NewConversation => app.start_new_conversation(w, cx),
                    NavSection::Studio => app.sync_studio_draft(w, cx),
                    _ => app.active_section = section,
                }
                cx.notify();
            });
        })
        .unwrap();
        cx.run_until_parked();
        let bounds = cx
            .update_window(handle, |_, w, cx| {
                w.refresh();
                w.render_frame(cx);
                w.hover(CHIP, cx);
                w.find(CHIP).bounds()
            })
            .unwrap();
        if let Some(dir) = std::env::var_os("VH_CHIP_SHOTS") {
            cx.capture_screenshot(handle)
                .unwrap()
                .save(PathBuf::from(&dir).join(format!("chip-{name}.png")))
                .unwrap();
            if section == NavSection::Studio {
                cx.run_until_parked();
                cx.advance_clock(Duration::from_secs(1));
                cx.run_until_parked();
                cx.update_window(handle, |_, w, cx| w.render_frame(cx))
                    .unwrap();
                cx.capture_screenshot(handle)
                    .unwrap()
                    .save(PathBuf::from(dir).join("chip-tooltip.png"))
                    .unwrap();
            }
        }
        cx.update_window(handle, |_, w, cx| {
            let width = bounds.size.width;
            let height = bounds.size.height;
            if section == NavSection::Studio {
                assert_eq!(bounds.size, size(px(32.), px(32.)));
            } else {
                assert!(width > px(60.), "{name} lost its label: {bounds:?}");
            }
            // Both padding edges, engine, label, chevron, and vertical padding.
            for offset in [
                point(px(2.), height / 2.),
                point(px(15.), height / 2.),
                point(width / 2., height / 2.),
                point(width - px(14.), height / 2.),
                point(width - px(2.), height / 2.),
                point(width / 2., px(2.)),
                point(width / 2., height - px(2.)),
            ] {
                w.click_at(CHIP, offset, cx);
                assert!(view.read(cx).model_menu_open, "{name} at {offset:?}");
                assert!(w.find("provider-claude").visible());
                view.update(cx, |app, cx| {
                    app.close_all_popovers();
                    cx.notify();
                });
                w.refresh();
                w.render_frame(cx);
            }
            if section == NavSection::Studio {
                w.focus(
                    &view.read(cx).docked_chat_input.read(cx).focus_handle(cx),
                    cx,
                );
                w.focus_next(cx); // Attach
                w.focus_next(cx); // Model
                w.press("enter", cx);
                assert!(view.read(cx).model_menu_open);
            }
        })
        .unwrap();
    }
}

#[core::prelude::v1::test]
fn model_picker_render() {
    for (width, height, suffix) in [(1600., 1000., ""), (1000., 700., "-small")] {
        let (_, _tmp, mut cx, handle, view) = sized_sidebar_window(width, height);
        for (dark, theme) in [(true, ""), (false, "-light")] {
            cx.update_window(handle, |_, w, cx| {
                apply_studio_theme(dark, Some(w), cx);
                view.update(cx, |app, cx| {
                    app.is_dark = dark;
                    app.active_section = NavSection::Projects;
                    app.set_studio_defaults(crate::defaults::StudioDefaults {
                        engine: vh_core::EngineKind::Codex,
                        model: "gpt-6.3-astra".into(),
                        ..Default::default()
                    });
                    app.close_all_popovers();
                    cx.notify();
                });
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, w, cx| {
                w.refresh();
                w.render_frame(cx);
                w.click("composer-model", cx);
                w.render_frame(cx);
                assert!(view.read(cx).model_menu_open);
            })
            .unwrap();
            let img = cx.capture_screenshot(handle).unwrap();
            if let Some(dir) = std::env::var_os("VH_MODEL_SHOTS") {
                img.save(PathBuf::from(dir).join(format!("model-picker{suffix}{theme}.png")))
                    .unwrap();
            }
            cx.update_window(handle, |_, w, cx| {
                w.click("provider-claude", cx);
                w.click("model-claude-claude-haiku-5-5", cx);
                w.click("high", cx);
                let app = view.read(cx);
                assert_eq!(app.studio_defaults.model, "claude-haiku-5-5");
                assert_eq!(app.studio_defaults.effort, vh_core::ReasoningEffort::High);
                assert!(!app.model_menu_open);
            })
            .unwrap();
        }
    }
}

#[core::prelude::v1::test]
fn preview_atlas_releases_replaced_frames() {
    let (_, _tmp, mut cx, handle, view) = studio_window(960., 720., false);
    prepare_preview(&mut cx, &view);
    let mut frames = Vec::new();
    for tick in 0..300 {
        let frame = preview_frame(tick, 64, 36);
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |app, _| {
                app.playhead_ms = tick * 40;
                app.frame_image = Some(frame.clone());
            });
            w.render_frame(cx);
            assert!(w.has_image_atlas_entry(&frame), "missing frame {tick}");
        })
        .unwrap();
        frames.push(frame);
    }
    cx.update_window(handle, |_, w, cx| {
        let retained = frames.iter().filter(|f| w.has_image_atlas_entry(f)).count();
        eprintln!("preview atlas after 300 ticks: {retained}");
        assert_eq!(retained, 1);
        view.update(cx, |app, _| app.frame_image = None);
        w.render_frame(cx);
        assert!(!frames.iter().any(|f| w.has_image_atlas_entry(f)));
    })
    .unwrap();
}

fn prepare_preview(cx: &mut HeadlessAppContext, view: &Entity<StudioApp>) {
    cx.update(|cx| {
        view.update(cx, |app, _| {
            app.active_section = NavSection::Studio;
            app.inspector_open = false;
            app.duration_ms = 30_000;
            app.timeline_history.current.timeline.video_clips =
                vec![vh_timeline::VideoTrackClip::new(
                    "inputs/test.mp4".into(),
                    "Test".into(),
                    30_000,
                )];
        });
    });
}

fn preview_frame(tick: u64, width: u32, height: u32) -> Arc<RenderImage> {
    crate::jobs::decode_bgra_to_render_image(vh_media::RawBgraFrame {
        width,
        height,
        pts_ms: tick * 40,
        bgra: vec![255; (width * height * 4) as usize],
    })
    .unwrap()
}

#[core::prelude::v1::test]
fn chat_atlas_releases_video_and_evicted_thumbnail() {
    let (_, _tmp, mut cx, handle, view) = studio_window(960., 720., false);
    let path = PathBuf::from("chat.mp4");
    let thumb = preview_frame(0, 64, 36);
    let frame = preview_frame(1, 64, 36);
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, _| {
            app.cache_chat_media_thumb(path.clone(), thumb.clone());
            app.chat_video_player = Some(crate::state::ChatVideoPlayback {
                path,
                title: "Chat".into(),
                playhead_ms: 0,
                duration_ms: 1000,
                is_playing: false,
                expanded_lightbox: true,
                last_tick: None,
                current_frame: None,
                scrub_bounds: std::rc::Rc::default(),
                scrubbing: false,
            });
        });
        w.render_frame(cx);
        assert!(w.has_image_atlas_entry(&thumb));
        view.update(cx, |app, _| {
            app.chat_video_player.as_mut().unwrap().current_frame = Some(frame.clone());
            for i in 1..=48 {
                app.cache_chat_media_thumb(format!("{i}.mp4").into(), preview_frame(i, 8, 8));
            }
        });
        w.render_frame(cx);
        assert!(w.has_image_atlas_entry(&frame));
        assert!(!w.has_image_atlas_entry(&thumb));
        view.update(cx, |app, _| app.chat_video_player = None);
        w.render_frame(cx);
        assert!(!w.has_image_atlas_entry(&frame));
    })
    .unwrap();
}

#[cfg(target_os = "linux")]
#[core::prelude::v1::test]
#[ignore = "requires headless NVIDIA rendering and nvidia-smi process accounting"]
fn preview_nvidia_vram_plateaus() {
    fn process_mib() -> u64 {
        let output = std::process::Command::new("timeout")
            .args(["5", "nvidia-smi"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let pid = std::process::id().to_string();
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(|line| {
                let mut fields = line.split_whitespace();
                if fields.nth(4)? != pid {
                    return None;
                }
                fields.rev().nth(1)?.strip_suffix("MiB")?.parse().ok()
            })
            .expect("test PID missing from nvidia-smi graphics process table")
    }

    let (_, _tmp, mut cx, handle, view) = studio_window(960., 720., true);
    prepare_preview(&mut cx, &view);
    let mut samples = Vec::new();
    for tick in 0..330 {
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |app, _| {
                app.playhead_ms = tick * 40;
                app.frame_image = Some(preview_frame(tick, 640, 360));
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.capture_screenshot(handle).unwrap();
        if matches!(tick, 29 | 179 | 329) {
            samples.push(process_mib());
        }
    }
    eprintln!("test process MiB after 30, 180 and 330 frames: {samples:?}");
    // 300 leaked 360p frames would add over 260 MiB before atlas padding.
    assert!(samples[1..].iter().all(|&mib| mib <= samples[0] + 128));
}

#[core::prelude::v1::test]
fn chip_atlas_releases_path_fallback() {
    let (_, tmp, mut cx, handle, view) = studio_window(1100., 800., false);
    let path = tmp.path().join("chip.png");
    image::RgbaImage::new(64, 36).save(&path).unwrap();
    let target = crate::state::AttachmentTarget::NewConversation;
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, _| {
            app.active_section = NavSection::NewConversation;
            app.cache_attachment_meta(&path);
            app.staged_attachments_mut(target).push(path.clone());
        });
        w.render_frame(cx);
        let thumb = preview_frame(1, 64, 36);
        view.update(cx, |app, _| {
            app.cache_chat_media_thumb(path.clone(), thumb.clone());
        });
        w.render_frame(cx);
        assert!(w.has_image_atlas_entry(&thumb));
        view.update(cx, |app, _| app.remove_staged_attachment(target, 0));
        w.render_frame(cx);
        assert!(!w.has_image_atlas_entry(&thumb));
        assert!(!cx.has_asset::<gpui::ImgResourceLoader>(&path.into()));
    })
    .unwrap();
}

#[core::prelude::v1::test]
fn steer_parallel_chat() {
    use crate::state::Delivery;
    use vh_core::AgentId;
    use vh_runtime::StreamEvent;
    let (dir, _tmp, mut cx, handle, view) = setup_headless_window();
    let mut senders = std::collections::HashMap::new();
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |a, cx| {
            a.mock_chat_engine = true;
            a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
                .load_ai_team()
                .unwrap();
            let (slug, conv) = a.seed_idea_project_for_render("Steer preview").unwrap();
            a.sync_studio_draft(w, cx);
            a.pick_studio_agent(Some(AgentId::new("secretary")));
            a.docked_chat_input.update(cx, |s, cx| {
                s.set_value("@Nova @Dash @Echo @Milo @Scout review the cut", w, cx);
            });
            a.submit_docked_studio_chat(w, cx);
            assert_eq!(a.active_runs.len(), 4);
            assert_eq!(
                a.active_run_for_conv(&conv.id).unwrap().agent_id.as_str(),
                "secretary"
            );
            for run in a.active_runs.values_mut() {
                let (tx, rx) = std::sync::mpsc::channel();
                run.handle.rx = rx;
                let activity = match run.agent_id.as_str() {
                    "motion" => "Checking motion",
                    "audio" => "Balancing dialogue",
                    "producer" => "Reviewing pacing",
                    _ => "Checking the opening shot",
                };
                tx.send(StreamEvent::TextDelta(activity.into())).unwrap();
                senders.insert(run.run_id, tx);
            }
            a.tick_background();
            a.mock_steer_receipt(true);
            let start = Instant::now();
            while !a.messages.iter().any(|m| m.body == "Hold the title for two seconds") {
                assert!(start.elapsed() < Duration::from_secs(5));
                a.tick_background();
                std::thread::sleep(Duration::from_millis(5));
            }
            let helper = *a.steering.helpers.iter().min().unwrap();
            assert_ne!(a.active_runs[&helper].streamed_text, "");
            senders[&helper]
                .send(StreamEvent::ChangedFile("work/timeline.json".into()))
                .unwrap();
            a.tick_background();
            let mut edited = a.timeline_history.clone();
            let mut next = edited.current.timeline.clone();
            let mut clip =
                vh_timeline::VideoTrackClip::new("opening.mp4".into(), "Opening".into(), 2500);
            "opening".clone_into(&mut clip.clip_id);
            next.video_clips.push(clip);
            edited.commit_timeline("test", "Opening", next);
            edited.current.helper = Some(a.active_runs[&helper].agent_id.as_str().into());
            edited.save_atomic(&a.vault.project_dir(&slug)).unwrap();
            a.reload_active_project_timeline(&slug);
            assert_eq!(
                a.steering.chips["opening"].0,
                a.active_runs[&helper].agent_id
            );
            assert!(!a.steering.expire(Instant::now() + Duration::from_secs(2)));
            a.docked_chat_input
                .update(cx, |s, cx| s.set_value("Keep the opening wide", w, cx));
            cx.notify();
        });
    })
    .unwrap();
    for dark in [true, false] {
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |a, cx| {
                a.is_dark = dark;
                apply_studio_theme(dark, Some(w), cx);
                cx.notify();
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
        })
        .unwrap();
        let img = cx.capture_screenshot(handle).unwrap();
        if let Some(out) = std::env::var_os("STEER_SHOTS") {
            img.save(PathBuf::from(out).join(if dark {
                "steer-dark.png"
            } else {
                "steer-light.png"
            }))
            .unwrap();
        }
    }

    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |a, cx| {
            let id = a.active_conversation_id.clone().unwrap();
            assert!(a.steering.expire(Instant::now() + Duration::from_secs(5)));
            let lead = a.conv_active_run[&id];
            a.active_runs.get_mut(&lead).unwrap().engine = vh_core::EngineKind::Agy;
            a.submit_docked_studio_chat(w, cx);
            assert_eq!(
                a.status_notice.as_deref(),
                Some("Antigravity takes this after the current step")
            );
            a.docked_chat_input
                .update(cx, |s, cx| s.set_value("Second", w, cx));
            a.submit_docked_studio_chat_as(Delivery::Queue, w, cx);
            assert_eq!(a.queued_messages[&id].len(), 2);
            let done = || StreamEvent::Finished {
                ok: true,
                error: None,
                exit_code: 0,
                duration_ms: 30,
            };
            senders.remove(&lead).unwrap().send(done()).unwrap();
            a.tick_background();
            assert_eq!(a.queued_messages[&id].len(), 2);
            for (_, tx) in senders.drain() {
                tx.send(done()).unwrap();
            }
            a.tick_background();
            assert_eq!(a.queued_messages[&id].len(), 2);
            assert!(a.is_conv_running(&id));
            assert!(a.rounds[&id].synthesizing);
            assert_eq!(a.rounds[&id].results.len(), 3);
            let synthesis = a.conv_active_run[&id];
            let (tx, rx) = std::sync::mpsc::channel();
            a.active_runs.get_mut(&synthesis).unwrap().handle.rx = rx;
            tx.send(done()).unwrap();
            a.tick_background();
            assert_eq!(a.queued_messages[&id].len(), 1);
            assert_eq!(a.queued_messages[&id][0].body, "Second");
            let old = a.conv_active_run[&id];
            a.docked_chat_input
                .update(cx, |s, cx| s.set_value("Replace", w, cx));
            a.submit_docked_studio_chat_as(Delivery::Replace, w, cx);
            assert!(!a.active_runs.contains_key(&old));
            assert_ne!(a.conv_active_run[&id], old);
            assert_eq!(a.queued_messages[&id][0].body, "Second");
            a.stop_run_for_conv(&id);
            assert!(!a.queued_messages.contains_key(&id));
        });
    })
    .unwrap();
}

#[core::prelude::v1::test]
fn sidebar_truncation_at_240px_and_delete_dialog_renders() {
    let (_, _tmp, mut cx, handle, view) = sized_sidebar_window(1000., 700.);
    let shots_dir = std::env::var_os("CLIPNIC_SIDEBAR_SHOTS").map(PathBuf::from);
    if let Some(dir) = &shots_dir {
        std::fs::create_dir_all(dir).unwrap();
    }

    let (cafe_slug, long_slug, ext_slug) = cx.update(|cx| {
        view.update(cx, |app, _| {
            let cafe = app.create_project_titled("Café tour v42").unwrap();
            app.project_action(&cafe, crate::state::sidebar::Action::Pin);
            let long = app
                .create_project_titled("An evening by the river with the whole team v42")
                .unwrap();
            std::fs::write(
                app.vault.project_dir(&long).join("inputs/test.mov"),
                b"recording",
            )
            .unwrap();
            let ext = app.create_project_titled("External media project").unwrap();
            settle(app);
            app.active_section = NavSection::Projects;
            app.update_sidebar_width(240.0);
            app.status_notice = None;
            (cafe, long, ext)
        })
    });

    for (dark, suffix) in [(true, "dark"), (false, "light")] {
        cx.update_window(handle, |_, w, cx| {
            apply_studio_theme(dark, Some(w), cx);
            view.update(cx, |app, cx| {
                app.is_dark = dark;
                app.sidebar.confirm = None;
                cx.notify();
            });
            w.refresh();
            w.render_frame(cx);
            w.refresh();
            w.render_frame(cx);

            // At 240px sidebar, pinned and long titles keep generous room and preserve version suffixes.
            let cafe_title = w
                .find(SharedString::from(format!("title-false-{cafe_slug}")))
                .bounds();
            let cafe_name = w
                .find(SharedString::from(format!("sidebar-title-name-{cafe_slug}")))
                .bounds();
            let cafe_ver = w
                .find(SharedString::from(format!("sidebar-title-ver-{cafe_slug}")))
                .bounds();
            assert!(
                f32::from(cafe_title.size.width) >= 135.0,
                "240px sidebar title width should not lose 42px to resting actions: got {:?}",
                cafe_title.size.width
            );
            assert!(
                f32::from(cafe_name.size.width) >= 60.0,
                "pinned 'Café tour' should not collapse to 'Caf...': got {:?}",
                cafe_name.size.width
            );
            assert!(
                f32::from(cafe_ver.size.width) > 10.0 && f32::from(cafe_ver.right()) <= 240.0,
                "version suffix 'v42' must stay visible inside 240px sidebar: {cafe_ver:?}"
            );

            let long_ver = w
                .find(SharedString::from(format!("sidebar-title-ver-{long_slug}")))
                .bounds();
            assert!(
                f32::from(long_ver.size.width) > 10.0 && f32::from(long_ver.right()) <= 240.0,
                "long title must keep version suffix inside 240px sidebar: {long_ver:?}"
            );
        })
        .unwrap();
        if let Some(dir) = &shots_dir {
            let img = cx.capture_screenshot(handle).unwrap();
            image::imageops::thumbnail(&img, 1000, 700)
                .save(dir.join(format!("present-sidebar-240-{suffix}.png")))
                .unwrap();
        }

        // Capture delete dialog for project with recordings inside the folder (n == 1).
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                app.ask_delete(&long_slug, w, cx);
                cx.notify();
            });
            w.refresh();
            w.render_frame(cx);
            assert_eq!(
                view.read(cx).sidebar.confirm.as_ref().map(|c| c.2),
                Some(1)
            );
        })
        .unwrap();
        if let Some(dir) = &shots_dir {
            let img = cx.capture_screenshot(handle).unwrap();
            image::imageops::thumbnail(&img, 1000, 700)
                .save(dir.join(format!("present-delete-recordings-{suffix}.png")))
                .unwrap();
        }

        // Also verify delete dialog opens cleanly when no recordings live inside (n == 0).
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                app.ask_delete(&ext_slug, w, cx);
                cx.notify();
            });
            w.refresh();
            w.render_frame(cx);
            assert_eq!(
                view.read(cx).sidebar.confirm.as_ref().map(|c| c.2),
                Some(0)
            );
        })
        .unwrap();
    }
}
