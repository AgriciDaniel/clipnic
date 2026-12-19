use super::*;
use vh_ledger::sidebar::Info;

#[derive(Default)]
pub struct Sidebar {
    pub info: HashMap<ProjectSlug, Info>,
    pub archived: Vec<ProjectSummary>,
    pub menu: Option<(ProjectSlug, bool, Point<Pixels>)>,
    pub archive_open: bool,
    pub confirm: Option<(ProjectSlug, String, usize, FocusHandle, FocusHandle)>,
    pub edit: Option<(ProjectSlug, bool, Entity<InputState>, Subscription)>,
    pub undo: Option<(ProjectSlug, String)>,
    pub generation: u64,
    pub index: usize,
    pub pending: Option<ProjectSlug>,
    pub chat: Option<ConversationId>,
    pub target: Option<ProjectSlug>,
    pub window_title: String,
}

#[derive(Clone, Copy)]
pub enum Action {
    Pin,
    Archive,
    Restore,
    Delete,
    Undo,
}

pub fn listing(ledger: &Ledger, vault: &StudioVault) -> Option<Vec<(ProjectSummary, Info)>> {
    let mut rows = ledger.sidebar_projects().ok()?;
    for (project, info) in &mut rows {
        let dir = vault.project_dir(&project.slug);
        for file in [
            "work/timeline.json",
            "work/production.json",
            "inputs",
            "deliverables",
        ] {
            if let Ok(t) = dir.join(file).symlink_metadata().and_then(|m| m.modified()) {
                info.activity = info.activity.max(t);
            }
        }
    }
    rows.sort_by_key(|(_, i)| (i.pin.is_none(), i.pin, std::cmp::Reverse(i.activity)));
    Some(rows)
}

impl StudioApp {
    pub fn load_listing(&mut self, rows: Vec<(ProjectSummary, Info)>) {
        self.sidebar.generation = self.sidebar.generation.wrapping_add(1);
        self.sidebar.info.clear();
        self.sidebar.archived.clear();
        self.projects.clear();
        for (project, info) in rows {
            self.sidebar.info.insert(project.slug.clone(), info);
            if info.archived {
                self.sidebar.archived.push(project);
            } else {
                self.projects.push(project);
            }
        }
    }
    pub fn pinned(&self, slug: &ProjectSlug) -> bool {
        self.sidebar.info.get(slug).is_some_and(|i| i.pin.is_some())
    }
    pub fn project_block(&self, slug: &ProjectSlug) -> Option<&'static str> {
        if self.export_owner.as_ref() == Some(slug)
            || (self.export_in_progress
                && self.export_owner.is_none()
                && self.selected_slug.as_ref() == Some(slug))
        {
            return Some("Wait for the export to finish");
        }
        if crate::views::status_bar::running(self, slug).is_some()
            || self.active_runs.values().any(|run| {
                self.effective_conv_project_slug(&run.conv_id)
                    .or_else(|| detect_project_slug_from_run(self.vault.root(), run))
                    .as_ref()
                    == Some(slug)
            })
        {
            return Some("Wait for the agent to finish");
        }
        None
    }
    fn reload_sidebar(&mut self, db: &Ledger) {
        if let Some(rows) = listing(db, &self.vault) {
            self.load_listing(rows);
        }
        if let Ok(chats) = db.list_conversations() {
            self.conversations = chats;
        }
        self.refresh_from_ledger();
    }
    pub fn project_action(&mut self, slug: &ProjectSlug, action: Action) {
        self.sidebar.menu = None;
        let removing = matches!(action, Action::Delete | Action::Archive);
        if removing {
            if let Some(reason) = self.project_block(slug) {
                self.show_notice(reason);
                return;
            }
            self.flush_timeline_saves();
        }
        let Ok(mut db) = Ledger::open(&self.vault.ledger_path()) else {
            self.show_notice("Could not open projects");
            return;
        };
        if matches!(action, Action::Restore) && !self.vault.project_dir(slug).is_dir() {
            self.show_notice("Cannot restore. Move the project folder from Projects/Archived to Projects/Active first.");
            return;
        }
        let result = match action {
            Action::Pin => db.pin_project(slug, !self.pinned(slug)).map_err(Into::into),
            Action::Archive | Action::Restore => db
                .archive_project(slug, matches!(action, Action::Archive))
                .map_err(Into::into),
            Action::Delete | Action::Undo => {
                db.move_project(self.vault.root(), slug, matches!(action, Action::Undo))
            }
        };
        if result.is_err() {
            self.show_notice("Could not update this project");
            return;
        }
        if removing {
            self.cancel_video_open();
            self.sidebar.pending = None;
            if self.new_conv_project.as_ref() == Some(slug) {
                self.new_conv_project = None;
            }
            if self
                .active_conversation_id
                .as_ref()
                .and_then(|id| self.effective_conv_project_slug(id))
                .as_ref()
                == Some(slug)
            {
                self.active_conversation_id = None;
                self.messages.clear();
                self.editing_message_id = None;
                crate::places::open_place(self, NavSection::Projects);
            }
            if self.selected_slug.as_ref() == Some(slug) {
                self.stop_playback_streams();
                self.jobs.clear_timeline_media();
                self.selected_slug = None;
                self.production_view = None;
                self.export_modal_open = false;
                self.fullscreen_preview = false;
                self.timeline_history = TimelineHistory::new(ProjectTimeline::default());
                self.timeline_file_mtime = None;
                self.frame_image = None;
                self.media_bin_assets.clear();
                self.project_files.clear();
                crate::views::timeline_view::set_active_timeline_project(None);
                crate::places::open_place(self, NavSection::Projects);
            }
        }
        if matches!(action, Action::Delete) {
            let title = self
                .projects
                .iter()
                .chain(&self.sidebar.archived)
                .find(|v| &v.slug == slug)
                .map_or_else(|| "project".into(), |v| v.title.clone());
            self.sidebar.undo = Some((slug.clone(), title));
            self.sidebar.archive_open = false;
            self.status_notice = None;
        } else if matches!(action, Action::Undo) {
            self.sidebar.undo = None;
        }
        self.reload_sidebar(&db);
    }
    pub fn ask_delete(&mut self, slug: &ProjectSlug, w: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.menu = None;
        if let Some(reason) = self.project_block(slug) {
            self.show_notice(reason);
            return;
        }
        let Some(project) = self
            .projects
            .iter()
            .chain(&self.sidebar.archived)
            .find(|v| &v.slug == slug)
        else {
            return;
        };
        let cancel = cx.focus_handle().tab_stop(true);
        w.focus(&cancel, cx);
        self.sidebar.confirm = Some((
            slug.clone(),
            project.title.clone(),
            recordings(&self.vault.project_dir(slug)),
            cancel,
            cx.focus_handle().tab_stop(true),
        ));
    }
    pub fn rename_inline(
        &mut self,
        slug: &ProjectSlug,
        grid: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.menu = None;
        self.cancel_video_open();
        self.sidebar.pending = None;
        let title = self.project_title(slug);
        let input = cx.new(|cx| InputState::new(w, cx).default_value(title));
        let sub = cx.subscribe_in(&input, w, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. })
                && this.sidebar.edit.as_ref().is_some_and(|e| e.2 == *state)
            {
                this.finish_rename(cx);
                cx.notify();
            }
        });
        self.sidebar.edit = Some((slug.clone(), grid, input.clone(), sub));
        input.update(cx, |input, cx| {
            input.focus(w, cx);
            input.select_all(w, cx);
        });
    }

    pub fn finish_rename(&mut self, cx: &App) {
        let Some((target, _, input, _)) = self.sidebar.edit.take() else {
            return;
        };
        let title = input.read(cx).value();
        if title.trim().is_empty() {
            self.show_notice("Enter a project name");
        } else if title.trim() != self.project_title(&target) {
            if let Ok(db) = Ledger::open(&self.vault.ledger_path())
                && db.rename_project(&target, &title).unwrap_or(false)
            {
                self.reload_sidebar(&db);
            } else {
                self.show_notice("Could not rename the project");
            }
        }
    }

    pub fn sidebar_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some((slug, _, _, cancel, delete)) = self.sidebar.confirm.clone() {
            match key {
                "escape" => self.sidebar.confirm = None,
                "tab" | "left" | "right" => w.focus(
                    if delete.is_focused(w) {
                        &cancel
                    } else {
                        &delete
                    },
                    cx,
                ),
                "enter" | "space" => {
                    self.sidebar.confirm = None;
                    if delete.is_focused(w) {
                        self.project_action(&slug, Action::Delete);
                    }
                }
                _ => {}
            }
            return true;
        }
        if key == "escape" {
            if self.sidebar.edit.take().is_some() {
                w.focus(&self.focus_handle, cx);
            } else if self.sidebar.menu.take().is_none()
                && !std::mem::take(&mut self.sidebar.archive_open)
            {
                return false;
            }
            return true;
        }
        false
    }
}

fn recordings(project: &Path) -> usize {
    count_recordings(project, project)
}

fn count_recordings(project: &Path, dir: &Path) -> usize {
    let mut n = 0;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir()
            && !(dir == project && entry.file_name() == "work")
            && !matches!(
                entry.file_name().to_str(),
                Some("deliverables" | ".trash" | ".cache")
            )
        {
            n += count_recordings(project, &entry.path());
        } else if kind.is_file()
            && entry.path().extension().is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().to_str(),
                    Some(
                        "mp4"
                            | "mov"
                            | "mkv"
                            | "webm"
                            | "avi"
                            | "m4v"
                            | "wav"
                            | "m4a"
                            | "mp3"
                            | "flac"
                            | "ogg"
                            | "mts"
                            | "mxf"
                    )
                )
            })
        {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
#[core::prelude::v1::test]
fn sidebar_file_activity() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = StudioVault::new(tmp.path().to_owned());
    let mut db = Ledger::open(&vault.ledger_path()).unwrap();
    let [a, b] = ["alpha", "beta"].map(|name| {
        let slug = ProjectSlug::parse(name).unwrap();
        vault.scaffold_project_dirs(&slug).unwrap();
        db.create_project(
            &slug,
            name,
            ProjectKind::Hybrid,
            name,
            &ClientRequestId::generate(),
        )
        .unwrap();
        slug
    });
    assert_eq!(listing(&db, &vault).unwrap()[0].0.slug, b);
    let mut when = SystemTime::now();
    for (slug, path) in [
        (&a, "work/timeline.json"),
        (&b, "work/production.json"),
        (&a, "inputs"),
        (&b, "deliverables"),
    ] {
        let path = vault.project_dir(slug).join(path);
        if !path.is_dir() {
            std::fs::write(&path, "{}").unwrap();
        }
        when += Duration::from_secs(2);
        std::fs::File::open(path)
            .unwrap()
            .set_modified(when)
            .unwrap();
        let rows = listing(&db, &vault).unwrap();
        assert_eq!(&rows[0].0.slug, slug);
        assert!(rows[0].1.activity > rows[1].1.activity);
    }
}
