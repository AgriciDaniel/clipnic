mod media_drop {
    use super::*;
    use crate::state::{AttachmentTarget::*, format_user_turn_parts};

    fn pictures(tmp: &tempfile::TempDir) -> Vec<PathBuf> {
        ["sunset.png", "ocean.jpg"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let path = tmp.path().join(name);
                image::RgbImage::from_fn(64, 64, |x, y| {
                    let color = if i == 0 {
                        [250, 90 + y as u8 * 2, 40]
                    } else {
                        [20, 100 + x as u8 * 2, 230]
                    };
                    image::Rgb(color)
                })
                .save(&path)
                .unwrap();
                path
            })
            .collect()
    }

    fn frame(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
        })
        .unwrap();
    }

    #[core::prelude::v1::test]
    fn home_chips_and_first_turn() {
        let (dir, tmp, mut cx, handle, view) = setup_headless_window();
        let files = pictures(&tmp);
        frame(&mut cx, handle);
        let position = point(px(850.), px(180.));
        let paths = ExternalPaths(files.clone().into_iter().collect());
        for event in [
            FileDropEvent::Entered { position, paths },
            FileDropEvent::Pending { position },
            FileDropEvent::Submit { position },
        ] {
            cx.update_window(handle, |_, w, cx| {
                w.dispatch_event(PlatformInput::FileDrop(event), cx);
            })
            .unwrap();
            frame(&mut cx, handle);
        }
        frame(&mut cx, handle);
        let staged = cx.update(|cx| view.read(cx).staged_attachments(Home));
        assert_eq!(staged.len(), 2);
        assert_ne!(staged, files);
        if let Some(output) = std::env::var_os("CLIPNIC_DROP_SHOT") {
            cx.capture_screenshot(handle)
                .unwrap()
                .save(dir.join(output))
                .unwrap();
        }
        let (prompt, attachments) = cx.update(|cx| {
            view.update(cx, |app, _| {
                app.captured_requests = Some(Vec::new());
                app.start_from_idea("Use these").unwrap();
                (
                    app.captured_requests.take().unwrap().remove(0).prompt,
                    app.messages[0].attachments.clone(),
                )
            })
        });
        for p in staged {
            assert!(prompt.contains(&format!("[image] {}", p.display())));
            assert!(attachments.contains(&p.display().to_string()));
        }
    }

    #[core::prelude::v1::test]
    fn switch_while_copying() {
        let (_, tmp, mut cx, _, view) = setup_headless_window();
        let files = pictures(&tmp);
        let (slug, conv) = cx.update(|cx| {
            view.update(cx, |app, cx| {
                let origin = app.seed_idea_project("First").unwrap();
                app.drop_media(DockedChat, &files, cx);
                app.seed_idea_project("Second").unwrap();
                origin
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let app = view.read(cx);
            assert_eq!(app.staged_attachments(DockedChat), Vec::<PathBuf>::new());
            let paths = &app.conv_attachments[&crate::state::Draft::Conversation(conv.id)];
            assert_eq!(paths.len(), 2);
            assert!(
                paths
                    .iter()
                    .all(|p| p.starts_with(app.vault.project_dir(&slug)))
            );
        });
    }

    #[core::prelude::v1::test]
    fn mixed_home() {
        let (_, tmp, mut cx, _, view) = setup_headless_window();
        let mut files = pictures(&tmp);
        let video = tmp.path().join("sample.mov");
        std::fs::write(&video, b"sample").unwrap();
        files.insert(1, video);
        cx.update(|cx| view.update(cx, |app, cx| app.drop_media(Home, &files, cx)));
        cx.run_until_parked();
        cx.update(|cx| {
            let app = view.read(cx);
            assert_eq!(app.active_section, NavSection::Studio);
            let staged = app.staged_attachments(DockedChat);
            assert_eq!(staged.len(), 2);
            assert!(
                staged
                    .iter()
                    .all(|p| p.starts_with(app.active_project_dir().unwrap()))
            );
        });
    }

    #[core::prelude::v1::test]
    fn unsupported() {
        let (_, tmp, mut cx, _, view) = setup_headless_window();
        let path = tmp.path().join("notes.pdf");
        std::fs::write(&path, b"notes").unwrap();
        cx.update(|cx| view.update(cx, |app, cx| app.drop_media(NewConversation, &[path], cx)));
        cx.run_until_parked();
        cx.update(|cx| {
            let app = view.read(cx);
            assert_eq!(app.staged_attachments(NewConversation), Vec::<PathBuf>::new());
            assert!(app.status_notice.as_ref().unwrap().contains("image"));
        });
    }

    #[core::prelude::v1::test]
    fn chat_copies() {
        for target in [NewConversation, ActiveConversation, DockedChat] {
            let (_, tmp, mut cx, _, view) = setup_headless_window();
            let files = pictures(&tmp);
            cx.update(|cx| {
                view.update(cx, |app, cx| {
                    app.seed_idea_project("Test").unwrap();
                    app.drop_media(target, &files, cx);
                });
            });
            cx.run_until_parked();
            cx.update(|cx| {
                view.update(cx, |app, _| {
                    let staged = app.staged_attachments(target);
                    assert_eq!(staged.len(), 2);
                    let (_, _, prompt) = format_user_turn_parts("Look", &staged);
                    for (src, dest) in files.iter().zip(staged) {
                        assert!(
                            dest.starts_with(app.active_project_dir().unwrap()),
                            "{target:?}"
                        );
                        assert_eq!(std::fs::read(src).unwrap(), std::fs::read(&dest).unwrap());
                        assert!(prompt.contains(&format!("[image] {}", dest.display())));
                    }
                    app.remove_staged_attachment(target, 0);
                    assert_eq!(app.staged_attachments(target).len(), 1);
                });
            });
        }
    }

    #[core::prelude::v1::test]
    fn home_paste() {
        let (_, tmp, mut cx, handle, view) = setup_headless_window();
        let bytes = std::fs::read(&pictures(&tmp)[0]).unwrap();
        frame(&mut cx, handle);
        cx.update_window(handle, |_, w, cx| {
            w.focus(&view.read(cx).start_input.read(cx).focus_handle(cx), cx);
            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                ImageFormat::Png,
                bytes.clone(),
            )));
        })
        .unwrap();
        frame(&mut cx, handle);
        cx.update_window(handle, |_, w, cx| {
            w.dispatch_keystroke(Keystroke::parse("ctrl-v").unwrap(), cx);
        })
        .unwrap();
        frame(&mut cx, handle);
        let staged = cx.update(|cx| view.read(cx).staged_attachments(Home));
        assert_eq!(staged.len(), 1);
        assert_eq!(std::fs::read(&staged[0]).unwrap(), bytes);
    }
}
