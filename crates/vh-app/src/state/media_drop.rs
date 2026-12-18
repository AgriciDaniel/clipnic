use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Draft {
    Home,
    New,
    Conversation(ConversationId),
    Studio(ProjectSlug),
}

const SUPPORTED: &str = "Drop images (PNG, JPG, WebP, GIF), video or audio files";

enum Import {
    Files(Vec<PathBuf>),
    Clipboard(Vec<u8>, String),
}

fn is_image(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    )
}

fn input_root(vault: &Path, relative: &Path) -> std::io::Result<PathBuf> {
    let mut root = vault.to_owned();
    for part in relative {
        let next =
            vh_core::ConfinedPath::new(&root, Path::new(part)).map_err(std::io::Error::other)?;
        next.as_path().clone_into(&mut root);
        std::fs::create_dir_all(&root)?;
    }
    Ok(root)
}

impl StudioApp {
    pub(super) fn draft(&self, target: AttachmentTarget) -> Draft {
        match target {
            AttachmentTarget::Home => Draft::Home,
            AttachmentTarget::NewConversation => Draft::New,
            AttachmentTarget::DockedChat if !self.docked_chat_matches_selected_project() => {
                self.selected_slug.clone().map_or(Draft::New, Draft::Studio)
            }
            _ => self
                .active_conversation_id
                .clone()
                .map_or(Draft::New, Draft::Conversation),
        }
    }

    pub(super) fn importing(&mut self, target: AttachmentTarget) -> bool {
        if self.pending_imports.contains_key(&self.draft(target)) {
            self.show_notice("Wait for the images to finish copying");
            return true;
        }
        false
    }

    pub fn drop_media(
        &mut self,
        target: AttachmentTarget,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        self.stage_media(target, paths.iter().cloned(), true, cx);
    }

    fn stage_media(
        &mut self,
        mut target: AttachmentTarget,
        paths: impl IntoIterator<Item = PathBuf>,
        start_recording: bool,
        cx: &mut Context<Self>,
    ) {
        let mut files = Vec::new();
        let mut skipped = false;
        for path in paths {
            if (!is_image(&path)
                && !is_recording_file(&path)
                && !path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("ogg")))
                || validate_safe_attachment_path(&path).is_none()
                || !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            {
                skipped = true;
            } else if !files.contains(&path) {
                files.push(path);
            }
        }
        if start_recording
            && target == AttachmentTarget::Home
            && let Some(i) = files.iter().position(|p| is_recording_file(p))
        {
            if self.importing(target) || self.start_from_recording(&files.remove(i)).is_none() {
                return;
            }
            files.extend(self.take_staged_attachments(target));
            target = AttachmentTarget::DockedChat;
        }
        if files.iter().any(|p| is_image(p)) {
            self.import_images(target, Import::Files(files), skipped, cx);
        } else {
            self.attach_paths(target, files);
            if skipped {
                self.show_notice(SUPPORTED);
            }
        }
    }

    pub(super) fn paste_paths(
        &mut self,
        target: AttachmentTarget,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.stage_media(target, paths, false, cx);
    }

    pub(super) fn paste_image(
        &mut self,
        target: AttachmentTarget,
        bytes: Vec<u8>,
        ext: String,
        cx: &mut Context<Self>,
    ) {
        self.import_images(target, Import::Clipboard(bytes, ext), false, cx);
    }

    fn import_images(
        &mut self,
        target: AttachmentTarget,
        import: Import,
        skipped: bool,
        cx: &mut Context<Self>,
    ) {
        // A copy can outlive the current view. Bind it to the originating draft now.
        let draft = self.draft(target);
        let project = match &draft {
            Draft::Home => None,
            Draft::New => self.new_conv_project.clone(),
            Draft::Conversation(id) => self.effective_conv_project_slug(id),
            Draft::Studio(slug) => Some(slug.clone()),
        };
        let vault = self.vault.root().to_owned();
        let relative = if let Some(slug) = project {
            self.vault
                .project_dir(&slug)
                .strip_prefix(&vault)
                .expect("project inside vault")
                .to_owned()
        } else {
            let id = match &draft {
                Draft::Conversation(id) => id.to_string(),
                _ => format!("draft-{}", ulid::Ulid::new()),
            };
            PathBuf::from("Conversations").join(id)
        };
        *self.pending_imports.entry(draft.clone()).or_default() += 1;
        self.show_notice("Copying images...");
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let root = input_root(&vault, &relative)?;
                    match import {
                        Import::Clipboard(bytes, ext) => {
                            let dir = input_root(&root, Path::new("inputs"))?;
                            save_clipboard_image(&dir, &bytes, &ext).map(|p| (vec![p], false))
                        }
                        Import::Files(files) => {
                            let mut failed = false;
                            let paths = files
                                .into_iter()
                                .filter_map(|p| {
                                    if !is_image(&p) {
                                        return Some(p);
                                    }
                                    if validate_safe_attachment_path(&p).is_none() {
                                        failed = true;
                                        return None;
                                    }
                                    if let Ok(rel) =
                                        crate::jobs::copy_recording_into_inputs(&root, &p)
                                    {
                                        Some(root.join(rel))
                                    } else {
                                        failed = true;
                                        None
                                    }
                                })
                                .collect();
                            Ok((paths, failed))
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(n) = app.pending_imports.get_mut(&draft) {
                    *n -= 1;
                    if *n == 0 {
                        app.pending_imports.remove(&draft);
                    }
                }
                let (paths, failed) = result.unwrap_or_else(|_| (Vec::new(), true));
                app.attach_to_draft(draft, paths);
                if skipped {
                    app.show_notice(SUPPORTED);
                } else if failed {
                    app.show_notice("Could not copy one or more images");
                }
                cx.notify();
            });
        })
        .detach();
    }
}
