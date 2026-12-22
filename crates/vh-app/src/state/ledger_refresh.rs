//! Coalesce repeated refreshes. Only the UI tick owns and mutates `StudioApp`.
use super::*;
use std::sync::mpsc;
use std::time::SystemTime;

#[derive(Default)]
pub(super) struct Refresh {
    opening: Option<Opening>,
    pending: Option<mpsc::Receiver<Option<Snapshot>>>,
    queued: Option<Request>,
    pub(super) deferred: Vec<StudioEvent>,
}

struct Opening {
    slug: ProjectSlug,
    shots: bool,
    from: NavSection,
    receiver: mpsc::Receiver<Option<Project>>,
}

struct Request {
    slug: Option<ProjectSlug>,
    conversation: Option<ConversationId>,
    baseline: Baseline,
    wiki: Option<PathBuf>,
    read_timeline: bool,
}

struct Snapshot {
    projects: Option<Vec<(ProjectSummary, vh_ledger::sidebar::Info)>>,
    conversations: Option<Vec<ConversationRecord>>,
    conversation: Option<ConversationId>,
    chat: Option<Chat>,
    slug: Option<ProjectSlug>,
    project: Option<Project>,
    wiki: Option<PathBuf>,
    documents: HashMap<PathBuf, CachedKnowledgeDoc>,
    order: VecDeque<PathBuf>,
}

#[derive(Default)]
struct Chat {
    messages: Vec<MessageRecord>,
    refs: HashMap<(MessageId, u64), Vec<ChatMediaRef>>,
    order: VecDeque<(MessageId, u64)>,
    attachments: HashMap<PathBuf, CachedAttachmentMeta>,
    attachment_order: VecDeque<PathBuf>,
    previews: Vec<ChatMediaRef>,
}

pub(super) struct Project {
    scenes: Vec<SceneCard>,
    annotations: Vec<FrameAnnotation>,
    artifacts: Vec<ArtifactRecord>,
    approvals: Vec<ApprovalRecord>,
    approval_shots: HashMap<String, String>,
    reviews: Vec<ReviewRecord>,
    questions: Vec<AgentQuestionRecord>,
    files: Vec<VaultFileEntry>,
    bin: Vec<MediaAssetCard>,
    timeline: Option<(TimelineHistory, SystemTime)>,
    timeline_error: Option<vh_timeline::TimelineError>,
    baseline: Baseline,
    media: Media,
    overlays: Vec<ChatMediaRef>,
}

/// Most characters of a prompt shown on an approval card.
const MAX_CARD_PROMPT: usize = 600;

/// What became of an approved spend request for a Flow shot, in words for the approval card.
/// `None` when nothing was sent for it.
fn paid_card_text(
    jobs: &vh_codefilm::PaidJobs,
    apr: &ApprovalRecord,
) -> Option<String> {
    if apr.action_class != vh_core::ActionClass::Spend || apr.consumed_at.is_none() {
        return None;
    }
    jobs.jobs
        .iter()
        .find(|job| job.approval_id == apr.approval_id)
        .map(vh_codefilm::PaidJob::status_text)
        .or_else(|| {
            let some = !jobs.unreadable.is_empty();
            some.then(|| "A record of a paid call in flow/paid cannot be read.".to_owned())
        })
}

/// What a waiting spend request for a Flow shot would pay for, in words for the approval card.
///
/// Contract: the length, format and prompt shown are the ones the approval is bound to. If they
/// cannot be shown, because the shot changed or cannot be read, the card says so. Text that is cut
/// says how much is missing, and hidden characters are shown as marks. While the paid call is
/// switched off, the card says that first. `None` for any other request.
fn spend_card_text(project_dir: &Path, apr: &ApprovalRecord) -> Option<String> {
    let subject = spend_subject_text(project_dir, apr)?;
    Some(match vh_core::paid_video::why_off() {
        Some(why) => format!("{why}\n{subject}"),
        None => subject,
    })
}

fn spend_subject_text(project_dir: &Path, apr: &ApprovalRecord) -> Option<String> {
    if apr.action_class != vh_core::ActionClass::Spend
        || apr.human_decision != vh_core::ApprovalDecision::Pending
    {
        return None;
    }
    let (slug, target) = (&apr.project_slug, &apr.target);
    let Some(shot) = vh_codefilm::flow_shot_for_target(project_dir, slug, target) else {
        // A request bound to a shot has a hash of its own. The shot can come back after the click.
        let bound = apr.action_hash != vh_core::action_hash_for(apr.action_class, slug, target);
        return (bound || target.starts_with("flow:")).then(|| {
            "The shot this would pay for cannot be read, so its prompt is not shown. \
             Do not approve it until the prompt is here."
                .to_owned()
        });
    };
    if vh_codefilm::flow_shot_action_hash(slug, target, &shot).ok() != Some(apr.action_hash) {
        let mut text = "This request does not match the shot as it is now. The shot was edited, \
                        or the request is older than the shot list or this version of Clipnic. \
                        Approving it will not pay for the shot."
            .to_owned();
        if vh_core::paid_video::why_off().is_none() {
            text.push_str(" Ask for a new request.");
        }
        return Some(text);
    }
    if !vh_codefilm::can_be_paid_for(&shot) {
        return Some(
            "This shot has no prompt, or a length or format that Veo does not accept. \
             Approving it will not pay for anything."
                .to_owned(),
        );
    }
    let cut = |text: &str| {
        let shown = vh_ledger::show_hidden(text);
        let more = shown.chars().count().saturating_sub(MAX_CARD_PROMPT);
        if more == 0 {
            return shown;
        }
        let start: String = shown.chars().take(MAX_CARD_PROMPT).collect();
        format!("{start}... (cut: {more} more characters in flow/shots.json)")
    };
    let mut text = format!(
        "{} seconds, {}. Prompt: {}",
        shot.duration_sec,
        shot.aspect_ratio,
        cut(&shot.prompt)
    );
    if !shot.negative_prompt.trim().is_empty() {
        text.push_str("\nLeave out: ");
        text.push_str(&cut(&shot.negative_prompt));
    }
    Some(text)
}

#[derive(PartialEq)]
struct Baseline {
    mtime: Option<SystemTime>,
    revision: u64,
    generation: u64,
    timestamp: String,
    current: ProjectTimeline,
}

impl StudioApp {
    fn baseline(&self) -> Baseline {
        let current = &self.timeline_history.current;
        Baseline {
            mtime: self.timeline_file_mtime,
            revision: current.revision,
            generation: self.timeline_history.generation,
            timestamp: current.timestamp.clone(),
            current: current.timeline.clone(),
        }
    }

    fn wiki_path(&self) -> Option<PathBuf> {
        self.brain_notes
            .get(self.selected_wiki_idx)
            .map(|note| self.vault.root().join(&note.rel_path))
    }

    pub(super) fn refreshing(&self) -> bool {
        self.refresh.pending.is_some() || self.refresh.opening.is_some()
    }

    pub fn cancel_video_open(&mut self) {
        self.refresh.opening = None;
    }

    pub(super) fn project_title(&self, slug: &ProjectSlug) -> String {
        self.projects
            .iter()
            .find(|p| &p.slug == slug)
            .map_or_else(|| slug.to_string(), |p| p.title.clone())
    }

    // Keep the previous project intact until the entire incoming edit is available.
    // Replacing the receiver makes rapid clicks and other navigation cancel the old request.
    pub fn request_video_open(&mut self, slug: &ProjectSlug, shots: bool) {
        let (tx, receiver) = mpsc::channel();
        let title = self.project_title(slug);
        let vault = self.vault.clone();
        let slug = slug.clone();
        let wake = Arc::clone(&self.bg_wake);
        self.refresh.opening = Some(Opening {
            slug: slug.clone(),
            shots,
            from: self.active_section,
            receiver,
        });
        std::thread::spawn(move || {
            let _ = tx.send(Project::open(&vault, &slug, &title));
            wake.notify();
        });
    }

    pub(super) fn poll_video_open(&mut self) -> bool {
        let Some(opening) = self.refresh.opening.take() else {
            return false;
        };
        if self.active_section != opening.from {
            return false;
        }
        match opening.receiver.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                self.refresh.opening = Some(opening);
                return false;
            }
            Ok(Some(details)) => {
                self.active_section = NavSection::Studio;
                self.film_tab = FilmTab::Review;
                self.select_with_details(&opening.slug, Some(details));
                self.inspector_open = true;
                self.inspector_tab = if opening.shots {
                    InspectorTab::Director
                } else {
                    InspectorTab::Chat
                };
            }
            _ => self.show_notice("Could not load this video"),
        }
        true
    }

    pub(super) fn apply_open_details(&mut self, slug: &ProjectSlug, details: Option<Project>) {
        self.jobs.clear_timeline_media();
        self.timeline_blocked = false;
        self.timeline_corrupt = false;
        self.timeline_warning = None;
        self.timeline_file_mtime = None;
        self.timeline_saver.bump_epoch();
        self.timeline_saver.clear_own_writes(slug);
        self.timeline_history = TimelineHistory::new(ProjectTimeline::default());
        if let Some((history, warning)) = self.unsaved_timelines.remove(slug) {
            self.timeline_history = history;
            self.timeline_warning = Some(warning);
            self.duration_ms = self
                .timeline_history
                .current
                .timeline
                .total_duration_ms()
                .max(1000);
            crate::views::timeline_view::sync_ui_track_flags_from_timeline(
                &self.timeline_history.current.timeline,
            );
        }
        let Some(mut project) =
            details.or_else(|| Project::open(&self.vault, slug, &self.project_title(slug)))
        else {
            if self.timeline_warning.is_none() {
                self.timeline_blocked = true;
                self.timeline_warning = Some("Timeline unavailable. Reopen this video.".into());
            }
            self.scenes.clear();
            self.annotations.clear();
            self.artifacts.clear();
            self.approvals.clear();
            self.approval_shots.clear();
            self.reviews.clear();
            self.questions.clear();
            self.project_files.clear();
            self.media_bin_assets.clear();
            self.show_notice("Could not load this video");
            return;
        };
        project.baseline = self.baseline();
        self.apply_project_refresh(slug, project);
        if self.timeline_warning.is_none()
            && self
                .timeline_history
                .current
                .timeline
                .video_clips
                .is_empty()
        {
            self.jobs.spawn_scan_disk_fallback_videos(
                slug.clone(),
                self.timeline_history.current.revision,
                self.vault.project_dir(slug),
            );
        }
        self.request_scorecard(slug);
    }

    pub fn refresh_from_ledger(&mut self) {
        if let Some(slug) = self.selected_slug.clone() {
            self.request_scorecard(&slug);
        }
        // Capture the edit baseline at request time, even when another read is in flight.
        // Never load timeline.json from disk while a save is queued, in flight, or undrained.
        let read_timeline = self
            .selected_slug
            .as_ref()
            .is_none_or(|s| !self.timeline_saver.has_pending_for(s));
        let request = Request {
            slug: self.selected_slug.clone(),
            conversation: self.active_conversation_id.clone(),
            baseline: self.baseline(),
            wiki: self.wiki_path(),
            read_timeline,
        };
        if self.refresh.pending.is_some() {
            self.refresh.queued = Some(request);
        } else {
            self.start_refresh(request);
        }
    }

    fn start_refresh(&mut self, request: Request) {
        let vault = self.vault.clone();
        let Request {
            slug,
            conversation,
            baseline,
            wiki,
            read_timeline,
        } = request;
        let read_timeline = read_timeline
            && slug
                .as_ref()
                .is_none_or(|s| !self.timeline_saver.has_pending_for(s));
        let (tx, rx) = mpsc::channel();
        self.refresh.pending = Some(rx);
        std::thread::spawn(move || {
            let result = Ledger::open(&vault.ledger_path()).ok().map(|ledger| {
                let project = slug
                    .as_ref()
                    .map(|slug| Project::read(&ledger, &vault, slug, baseline, read_timeline));
                let chat = conversation.as_ref().and_then(|id| {
                    let mut chat = Chat {
                        messages: ledger.list_messages(id).ok()?,
                        ..Chat::default()
                    };
                    let root = slug.as_ref().map(|s| vault.project_dir(s));
                    chat.previews = populate_message_media_cache(
                        &chat.messages,
                        root.as_deref(),
                        &mut chat.refs,
                        &mut chat.order,
                        &mut chat.attachments,
                        &mut chat.attachment_order,
                    );
                    Some(chat)
                });
                let mut documents = HashMap::new();
                let mut order = VecDeque::new();
                if let Some(path) = &wiki {
                    preload_knowledge_doc_entry(&mut documents, &mut order, path);
                }
                Snapshot {
                    projects: sidebar::listing(&ledger, &vault),
                    conversations: ledger.list_conversations().ok(),
                    conversation,
                    chat,
                    slug,
                    project,
                    wiki,
                    documents,
                    order,
                }
            });
            let _ = tx.send(result);
        });
    }

    /// Never wait for the reader. A later request invalidates its entire result.
    pub(crate) fn poll_refresh(&mut self) -> bool {
        let Some(rx) = &self.refresh.pending else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        self.refresh.pending = None;
        if let Some(request) = self.refresh.queued.take() {
            self.start_refresh(request);
            return false;
        }
        let Some(mut snapshot) = result else {
            self.refresh.deferred.clear();
            self.show_notice("Could not refresh the ledger");
            return true;
        };
        if let Some(projects) = snapshot.projects {
            self.load_listing(projects);
        }
        if let Some(conversations) = snapshot.conversations {
            self.conversations = conversations;
        }
        if snapshot.wiki == self.wiki_path() {
            self.knowledge_doc_cache = snapshot.documents;
            self.knowledge_doc_cache_order = snapshot.order;
        }
        if snapshot.slug == self.selected_slug {
            if let (Some(slug), Some(project)) = (snapshot.slug, snapshot.project) {
                self.apply_project_refresh(&slug, project);
            }
            if snapshot.conversation == self.active_conversation_id
                && let (Some(id), Some(mut chat)) = (snapshot.conversation, snapshot.chat.take())
            {
                if let Some(run) = self.active_run_for_conv(&id) {
                    chat.messages.retain(|m| m.id != run.message_id);
                }
                self.messages = chat.messages;
                self.msg_media_refs_cache = chat.refs;
                self.msg_media_refs_order = chat.order;
                for path in chat.attachment_order {
                    if let Some(meta) = chat.attachments.remove(&path) {
                        if !self.attachment_meta_cache.contains_key(&path) {
                            while self.attachment_meta_cache.len()
                                >= MAX_ATTACHMENT_META_CACHE_ENTRIES
                                && let Some(oldest) = self.attachment_meta_order.pop_front()
                            {
                                self.attachment_meta_cache.remove(&oldest);
                            }
                            self.attachment_meta_order.push_back(path.clone());
                        }
                        self.attachment_meta_cache.insert(path, meta);
                    }
                }
                self.queue_missing_chat_media_previews(&chat.previews);
            }
        }
        for event in std::mem::take(&mut self.refresh.deferred) {
            self.apply_known_event(event);
        }
        true
    }

    pub(super) fn submit_timeline_media(
        &mut self,
        slug: &ProjectSlug,
        mut clips: Vec<(String, PathBuf, f64, f64)>,
    ) {
        let current = &self.timeline_history.current;
        // Only resolved clips can deliver replacement tiles. Discard deleted
        // and missing sources even if the clip ID survived a trim.
        let resolved: std::collections::HashSet<_> =
            clips.iter().map(|(id, ..)| id.as_str()).collect();
        self.clip_filmstrips.retain(|id, _| resolved.contains(id.as_str()));
        if clips.is_empty() {
            self.waveform_peaks.clear();
        }
        let audio = clips
            .iter()
            .map(|(_, path, start, end)| (path.clone(), *start, *end))
            .collect();
        // The ruler scrolls inside the canvas after the fixed track headers
        // and dock padding. Before layout, timeline order is viewport order.
        let ruler = self.timeline_bounds.get();
        let width = f32::from(ruler.size.width);
        if self.timeline_zoom > 1. && width > 0. {
            let header = if self.studio_narrow { 92. } else { 108. };
            let left = f32::from(self.canvas_bounds.get().origin.x) + 12. + header;
            let offset = ((left - f32::from(ruler.origin.x)) / width).clamp(0., 1.);
            let total = self.duration_ms.max(1000) as f32;
            let start = (offset * total) as u64;
            let end = ((offset + (width + 20.) / self.timeline_zoom / width) * total) as u64;
            let visible = visible_ids(&current.timeline, start, end);
            clips.sort_by_key(|(id, ..)| !visible.contains(id));
        }
        let mut stamps = crate::jobs::MediaStamps::default();
        self.jobs.submit_filmstrips(
            slug.clone(),
            current.revision,
            clips,
            &self.clip_filmstrips,
            &mut stamps,
        );
        self.jobs
            .submit_waveform(slug.clone(), current.revision, audio, &mut stamps);
    }

    fn apply_project_refresh(&mut self, slug: &ProjectSlug, project: Project) {
        self.scenes = project.scenes;
        self.annotations = project.annotations;
        self.artifacts = project.artifacts;
        self.approvals = project.approvals;
        self.approval_shots = project.approval_shots;
        self.reviews = project.reviews;
        self.questions = project.questions;
        self.project_files = project.files;
        self.media_bin_assets = project.bin;
        self.queue_bin_thumbs(slug);
        let current = self.timeline_warning.is_none()
            && !self.timeline_saver.has_pending_for(slug)
            && project.baseline == self.baseline();
        let own_timeline_write = current
            && project.timeline.as_ref().is_some_and(|(history, _)| {
                self.timeline_history.saved_base().is_some()
                    && history.saved_base().is_some_and(|base| {
                        self.timeline_history.saved_base() == Some(base)
                            || self.timeline_saver.is_own_write(slug, base)
                    })
            });
        if own_timeline_write {
            if let Some((history, mtime)) = project.timeline
                && self.timeline_history.saved_base() == history.saved_base()
            {
                self.timeline_file_mtime = Some(mtime);
            }
        } else if current && let Some(error) = project.timeline_error {
            self.block_timeline(&error);
        } else if current
            && let Some((history, mtime)) = project.timeline
            && self.active_trim.is_none()
            && self.active_slip.is_none()
        {
            self.timeline_saver.bump_epoch();
            self.timeline_file_mtime = Some(mtime);
            if history.current.helper.is_some() {
                self.mark_external_edits(&history);
            }
            self.timeline_history = history;
            let tl = &self.timeline_history.current.timeline;
            if let Some(id) = &self.selected_timeline_clip_id
                && !tl.video_clips.iter().any(|clip| &clip.clip_id == id)
            {
                self.selected_timeline_clip_id = None;
            }
            crate::views::timeline_view::sync_ui_track_flags_from_timeline(tl);
            let duration = tl.total_duration_ms();
            if duration > 0 {
                self.duration_ms = duration;
            }
            self.queue_missing_chat_media_previews(&project.overlays);
            let clips = self
                .timeline_history
                .current
                .timeline
                .video_clips
                .iter()
                .filter_map(|clip| {
                    let path = project.media.paths.get(&clip.asset_path)?;
                    Some((
                        clip.clip_id.clone(),
                        path.clone(),
                        clip.source_in_ms as f64 / 1000.,
                        clip.source_out_ms as f64 / 1000.,
                    ))
                })
                .collect();
            self.submit_timeline_media(slug, clips);
            if let Some((id, path, ms)) = self.prepared_target(&project.media) {
                self.queue_stage_frame(slug, &id, path, ms);
            }
        }
        let has_clips = !self
            .timeline_history
            .current
            .timeline
            .video_clips
            .is_empty();
        self.refresh_project_media(slug, has_clips, &project.media);
    }
}

impl Project {
    fn open(vault: &StudioVault, slug: &ProjectSlug, title: &str) -> Option<Self> {
        let ledger = Ledger::open(&vault.ledger_path()).ok()?;
        let root = vault.project_dir(slug);
        if !root.is_dir() {
            return None;
        }
        let path = TimelineHistory::timeline_file(&root);
        if !path.try_exists().ok()? {
            let artifacts = ledger.list_artifacts(slug).unwrap_or_default();
            let seed = Self::seed(&root, &artifacts);
            TimelineHistory::load_or_init(&root, title, &seed).ok()?;
        }
        let project = Self::read(
            &ledger,
            vault,
            slug,
            Baseline {
                mtime: None,
                revision: 0,
                generation: 0,
                timestamp: String::new(),
                current: ProjectTimeline::default(),
            },
            true,
        );
        if project.timeline.is_none() && project.timeline_error.is_none() {
            return None;
        }
        Some(project)
    }

    fn seed(proj_dir: &Path, artifacts: &[ArtifactRecord]) -> Vec<(PathBuf, String, u64)> {
        artifacts
            .iter()
            .filter(|a| {
                Path::new(&a.rel_path)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
            })
            .filter_map(|a| {
                let resolved = resolve_confined_project_media(proj_dir, Path::new(&a.rel_path))?;
                let dur_ms = serde_json::from_str::<serde_json::Value>(&a.ffprobe_json)
                    .ok()
                    .and_then(|v| {
                        v.pointer("/format/duration")
                            .and_then(serde_json::Value::as_str)
                            .and_then(|s| s.parse::<f64>().ok())
                    })
                    .map_or(5_000, |sec| ((sec * 1000.0).round() as u64).max(500));
                let label = Path::new(&a.rel_path).file_stem().map_or_else(
                    || a.artifact_type.clone(),
                    |s| s.to_string_lossy().into_owned(),
                );
                Some((resolved, label, dur_ms))
            })
            .collect()
    }

    fn read(
        ledger: &Ledger,
        vault: &StudioVault,
        slug: &ProjectSlug,
        baseline: Baseline,
        read_timeline: bool,
    ) -> Self {
        // Never initialize or save a timeline from a refresh. A local edit can overlap this read.
        let path = TimelineHistory::timeline_file(&vault.project_dir(slug));
        let mut timeline_error = None;
        let timeline = if read_timeline {
            std::fs::symlink_metadata(&path)
                .ok()
                // The store rejects directories and symlinks. Surface that error on async open too.
                .and_then(|m| m.modified().ok())
                .filter(|mtime| Some(*mtime) != baseline.mtime)
                .and_then(
                    |mtime| match TimelineHistory::load_if_exists(&vault.project_dir(slug)) {
                        Ok(Some(history)) => Some((history, mtime)),
                        Ok(None) => None,
                        Err(error) => {
                            timeline_error = Some(error);
                            None
                        }
                    },
                )
        } else {
            None
        };
        let root = vault.project_dir(slug);
        let artifacts = ledger.list_artifacts(slug).unwrap_or_default();
        let tl = timeline
            .as_ref()
            .map_or(&baseline.current, |(hist, _)| &hist.current.timeline);
        let media = Media::read(&root, tl, &artifacts);
        let overlays = if timeline.is_some() {
            StudioApp::overlay_refs(&root, tl)
        } else {
            Vec::new()
        };
        let approvals = ledger.list_approvals(slug).unwrap_or_default();
        let paid = vh_codefilm::read_paid_jobs(&root).unwrap_or_default();
        let approval_shots = approvals
            .iter()
            .filter_map(|a| {
                let text = spend_card_text(&root, a).or_else(|| paid_card_text(&paid, a))?;
                Some((a.approval_id.clone(), text))
            })
            .collect();
        Self {
            media,
            overlays,
            scenes: ledger.list_scene_cards(slug).unwrap_or_default(),
            annotations: ledger.list_annotations(slug).unwrap_or_default(),
            artifacts,
            approvals,
            approval_shots,
            reviews: ledger.list_reviews(slug).unwrap_or_default(),
            questions: ledger.list_questions(slug).unwrap_or_default(),
            files: vault.scan_project_files(slug).unwrap_or_default(),
            bin: vault.scan_project_media_bin(slug).unwrap_or_default(),
            timeline,
            timeline_error,
            baseline,
        }
    }
}

pub(super) struct Media {
    pub(super) missing: HashSet<PathBuf>,
    pub(super) paths: HashMap<PathBuf, PathBuf>,
}

impl Media {
    pub(super) fn read(
        root: &Path,
        timeline: &ProjectTimeline,
        artifacts: &[ArtifactRecord],
    ) -> Self {
        let paths: HashMap<_, _> = timeline
            .video_clips
            .iter()
            .map(|clip| clip.asset_path.as_path())
            .chain(artifacts.iter().map(|art| Path::new(&art.rel_path)))
            .filter_map(|path| Some((path.to_owned(), resolve_confined_project_media(root, path)?)))
            .collect();
        let missing = timeline.video_clips.iter()
            .filter(|clip| !paths.contains_key(&clip.asset_path))
            .map(|clip| clip.asset_path.clone()).collect();
        Self { missing, paths }
    }
}
// Match the overlap rule in ProjectTimeline::clip_start_ms in a single pass.
// This avoids a fresh prefix scan for every clip on a zoomed timeline.
fn visible_ids(timeline: &ProjectTimeline, start: u64, end: u64) -> HashSet<&String> {
    let mut cursor = 0u64;
    let mut prev = 0;
    let mut visible = HashSet::new();
    for clip in &timeline.video_clips {
        let duration = clip.effective_duration_ms();
        if clip.transition_in != TransitionKind::Cut {
            cursor = cursor.saturating_sub(clip.transition_ms.min(prev / 2).min(duration / 2));
        }
        if cursor >= end {
            break;
        }
        cursor = cursor.saturating_add(duration);
        if cursor > start {
            visible.insert(&clip.clip_id);
        }
        prev = duration;
    }
    visible
}

#[core::prelude::v1::test]
fn w5_visible_first_after_scroll() {
    let mut timeline = ProjectTimeline::default();
    for i in 0..30 {
        let mut clip = vh_timeline::VideoTrackClip::new("a".into(), i.to_string(), 1000);
        clip.transition_in = TransitionKind::Fade;
        clip.transition_ms = 100;
        timeline.video_clips.push(clip);
    }
    let visible = visible_ids(&timeline, 18000, 19800);
    let mut ids: Vec<_> = timeline.video_clips.iter().map(|c| &c.clip_id).collect();
    ids.sort_by_key(|id| !visible.contains(*id));
    let expected: Vec<_> = timeline
        .video_clips
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            let left = timeline.clip_start_ms(*i);
            left < 19800 && left + c.effective_duration_ms() > 18000
        })
        .map(|(_, c)| &c.clip_id)
        .collect();
    assert_eq!(visible.len(), 3);
    assert_eq!(ids[..3], expected);
}

#[cfg(all(test, target_os = "linux"))]
mod media_tests {
    use crate::jobs::{BackgroundJobEvent, JobQueue, LiveAgentAssetKind};
    use crate::state::StudioApp;
    use crate::theme::apply_studio_theme;
    use gpui_kit::gpui::{self, RenderImage};
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use vh_core::ProjectSlug;
    use vh_mcp::StudioEventBus;
    use vh_vault::StudioVault;

    fn open_media_app(
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::Entity<StudioApp>,
        &mut gpui::VisualTestContext,
        StudioVault,
        tempfile::TempDir,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let bus = Arc::new(StudioEventBus::new());
        let v = vault.clone();
        let (view, cx_win) = cx.add_window_view(|window, cx| StudioApp::new(v, bus, window, cx));
        (view, cx_win, vault, tmp)
    }

    fn minimal_valid_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([240, 120, 40, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("encode png");
        out.into_inner()
    }

    fn make_test_render_image(rgba: [u8; 4]) -> Arc<RenderImage> {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba));
        Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
    }

    #[::core::prelude::v1::test]
    fn media_queue_project_switch_blocked_by_slow_filmstrips() {
        if std::env::var_os("W5_ATTACK_BLOCK_CHILD").is_none() {
            let dir = tempfile::tempdir().expect("tempdir");
            let png_path = dir.path().join("sample.png");
            std::fs::write(&png_path, minimal_valid_png()).expect("write png");
            let shim = dir.path().join("ffmpeg");
            std::fs::write(
                &shim,
                format!(
                    r#"#!/bin/sh
out=""
inp=""
prev=""
for arg do
  if [ "$prev" = "-i" ]; then inp="$arg"; fi
  prev="$arg"
  out="$arg"
done
case "$inp" in
  *slow_a*)
    echo "started" >> "{marker}"
    /usr/bin/sleep 2.0
    ;;
esac
d=$(/usr/bin/dirname "$out")
/usr/bin/cp "{png}" "$d/tile-01.png"
exit 0
"#,
                    marker = dir.path().join("slow_started").display(),
                    png = png_path.display(),
                ),
            )
            .expect("write shim");
            std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700)).expect("chmod");

            let out = std::process::Command::new(std::env::current_exe().expect("exe"))
            .args([
                "--exact",
                "state::ledger_refresh::media_tests::media_queue_project_switch_blocked_by_slow_filmstrips",
                "--nocapture",
            ])
            .env("W5_ATTACK_BLOCK_CHILD", "1")
            .env("W5_ATTACK_BLOCK_DIR", dir.path())
            .env("PATH", dir.path())
            .output()
            .expect("spawn child");
            assert!(
                out.status.success() && String::from_utf8_lossy(&out.stderr).contains("PROJECT_SWITCH_FILMSTRIP_BLOCKED_MS="),
                "child failed:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            eprint!("{}", String::from_utf8_lossy(&out.stderr));
            return;
        }

        let dir = PathBuf::from(std::env::var_os("W5_ATTACK_BLOCK_DIR").unwrap());
        let marker = dir.join("slow_started");
        let mut queue = JobQueue::new();
        let slug_a = ProjectSlug::parse("proj-a").unwrap();
        let slug_b = ProjectSlug::parse("proj-b").unwrap();

        let slow1 = dir.join("slow_a1.mp4");
        let slow2 = dir.join("slow_a2.mp4");
        let fast_b = dir.join("fast_b.mp4");
        for p in [&slow1, &slow2, &fast_b] {
            std::fs::write(p, b"v").unwrap();
        }

        // Fill both filmstrip worker slots with Project A slow extractions (2s each).
        queue.spawn_load_clip_filmstrip(
            slug_a,
            1,
            vec![
                ("a1".into(), slow1, 0.0, 2.0),
                ("a2".into(), slow2, 0.0, 2.0),
            ],
            &HashMap::new(),
        );
        let wait_start = Instant::now();
        while std::fs::read_to_string(&marker).map_or(0, |s| s.lines().count()) < 2 {
            assert!(wait_start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }

        // Switch to Project B and request a fast (0ms) clip.
        let switch_t0 = Instant::now();
        queue.clear_timeline_media();
        queue.spawn_load_clip_filmstrip(
            slug_b.clone(),
            1,
            vec![("b1".into(), fast_b, 0.0, 1.0)],
            &HashMap::new(),
        );

        let mut saw_b = false;
        let mut saw_stale_a = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while !saw_b {
            for ev in queue.poll_events(None) {
                if let BackgroundJobEvent::FilmstripReady { slug, clip_id, .. } = ev {
                    if slug == slug_b && clip_id == "b1" {
                        saw_b = true;
                    } else {
                        saw_stale_a = true;
                    }
                }
            }
            assert!(
                Instant::now() < deadline,
                "Project B filmstrip never arrived"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let blocked_ms = switch_t0.elapsed().as_millis();
        assert!(
            !saw_stale_a,
            "stale Project A filmstrip leaked after switch"
        );
        eprintln!("PROJECT_SWITCH_FILMSTRIP_BLOCKED_MS={blocked_ms}");
        assert!(
            blocked_ms < 500,
            "Project B fast filmstrip blocked for {blocked_ms}ms by obsolete Project A extractions (no filmstrip cancellation)"
        );
    }

    #[gpui::test]
    fn media_queue_stale_waveform_when_all_clips_deleted(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, _tmp) = open_media_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("EmptyWave").unwrap();
            app.timeline_add_clip("inputs/a.mp4".into(), "A".into(), 2_000);
            let rev = app.timeline_history.current.revision;
            app.jobs.inject(BackgroundJobEvent::StitchedWaveformReady {
                slug,
                revision: rev,
                peaks: vec![0.75; 96],
            });
            app.tick_background();
            assert_eq!(app.waveform_peaks.len(), 96);

            // Delete the only clip on the timeline.
            app.timeline_delete_selected_clip();
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 0);
            app.flush_timeline_saves();
            app.tick_background();

            assert!(
                app.waveform_peaks.is_empty(),
                "waveform_peaks left stale ({} non-zero bins) after all clips were deleted",
                app.waveform_peaks.len()
            );
        });
    }

    /// Ticks for as long as filmstrips or a refresh are being worked on. The limit is only for work
    /// that never ends: a busy machine makes a strip later, not wrong.
    fn tick_until_filmstrip(app: &mut StudioApp, clip_id: &str, missing: &str) {
        let limit = Instant::now() + Duration::from_secs(300);
        loop {
            assert!(Instant::now() < limit, "{missing}: the worker is stuck");
            // Read before the tick: the last thing the worker does is to send the strip.
            let working = app.jobs.filmstrips_running() || app.refreshing();
            app.tick_background();
            if app.clip_filmstrips.contains_key(clip_id) {
                return;
            }
            assert!(
                working || app.jobs.filmstrips_running() || app.refreshing(),
                "{missing}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn media_queue_stale_filmstrip_on_live_file_overwrite(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, _tmp) = open_media_app(cx);
        view.update_in(win, |app, _, _| {
        let (slug, _) = app.seed_idea_project("OverwriteStrip").unwrap();
        let root = vault.project_dir(&slug);
        let clip_abs = root.join("inputs/shot1.mp4");
        std::fs::create_dir_all(clip_abs.parent().unwrap()).unwrap();

        // Generate a real 1s RED video, add it, and wait for its filmstrip to land.
        let red_ok = std::process::Command::new("ffmpeg")
            .args([
                "-nostdin", "-hide_banner", "-v", "error", "-y", "-f", "lavfi", "-i",
                "color=c=red:s=64x64:r=10", "-t", "1", "-pix_fmt", "yuv420p", "-c:v", "libx264",
                "-preset", "ultrafast",
            ])
            .arg(&clip_abs)
            .status()
            .expect("ffmpeg red")
            .success();
        assert!(red_ok);
        #[cfg(unix)]
        let original = {
            let file = std::fs::File::options().write(true).open(&clip_abs).unwrap();
            file.set_len(8192).unwrap();
            file.metadata().unwrap()
        };

        app.timeline_add_clip("inputs/shot1.mp4".into(), "Shot 1".into(), 1_000);
        app.flush_timeline_saves();
        let clip_id = app.timeline_history.current.timeline.video_clips[0]
            .clip_id
            .clone();

        tick_until_filmstrip(app, &clip_id, "initial red filmstrip never arrived");
        let first_tile = app.clip_filmstrips[&clip_id][0].clone();

        // Overwrite inputs/shot1.mp4 in place with a 1s BLUE video (same path, same duration).
        let blue_ok = std::process::Command::new("ffmpeg")
            .args([
                "-nostdin", "-hide_banner", "-v", "error", "-y", "-f", "lavfi", "-i",
                "color=c=blue:s=64x64:r=10", "-t", "1", "-pix_fmt", "yuv420p", "-c:v", "libx264",
                "-preset", "ultrafast",
            ])
            .arg(&clip_abs)
            .status()
            .expect("ffmpeg blue")
            .success();
        assert!(blue_ok);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let file = std::fs::File::options().write(true).open(&clip_abs).unwrap();
            assert_eq!(file.metadata().unwrap().ino(), original.ino());
            assert!(file.metadata().unwrap().len() <= original.len());
            file.set_len(original.len()).unwrap();
            file.set_modified(original.modified().unwrap()).unwrap();
            assert_eq!(file.metadata().unwrap().modified().unwrap(), original.modified().unwrap());
        }

        // Trigger the exact live-agent video overwrite handler in StudioApp.
        app.jobs.inject(BackgroundJobEvent::LiveAgentAssetDetected {
            slug: slug.clone(),
            kind: LiveAgentAssetKind::Video,
            path: clip_abs,
            duration_ms: Some(1_000),
            preview_image: None,
            label: "shot1.mp4".into(),
        });
        app.tick_background();
        tick_until_filmstrip(app, &clip_id, "refreshed filmstrip never arrived");
        let second_tile = app.clip_filmstrips[&clip_id][0].clone();
        app.flush_timeline_saves();

        assert!(
            !Arc::ptr_eq(&first_tile, &second_tile),
            "live file overwrite re-published the stale cached filmstrip Arc instead of re-extracting"
        );
    });
    }

    #[gpui::test]
    fn media_queue_stale_filmstrip_after_trim_missing_source(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, _tmp) = open_media_app(cx);
        view.update_in(win, |app, _, _| {
        let (slug, _) = app.seed_idea_project("TrimMissing").unwrap();
        app.timeline_add_clip("inputs/missing.mp4".into(), "M".into(), 5_000);
        let clip_id = app.timeline_history.current.timeline.video_clips[0]
            .clip_id
            .clone();
        let rev1 = app.timeline_history.current.revision;
        let old_tile = make_test_render_image([255, 0, 0, 255]);
        app.jobs.inject(BackgroundJobEvent::FilmstripReady {
            slug,
            revision: rev1,
            clip_id: clip_id.clone(),
            tiles: vec![old_tile],
        });
        app.tick_background();
        assert!(app.clip_filmstrips.contains_key(&clip_id));

        // Trim the clip from [0, 5000] to [1000, 3000] while source is missing.
        app.timeline_apply_local_ops(
            "Trim clip",
            &[vh_timeline::TimelineOp::TrimClip {
                clip_id: clip_id.clone(),
                source_in_ms: 1_000,
                source_out_ms: 3_000,
            }],
        );
        app.flush_timeline_saves();
        app.tick_background();

        assert!(
            !app.clip_filmstrips.contains_key(&clip_id),
            "old pre-trim filmstrip remained displayed after trimming a clip with missing source"
        );
    });
    }
}
