mod ledger_refresh;
mod media_drop;
pub mod sidebar;
mod steering;
use media_drop::Draft;
pub use steering::Delivery;
#[cfg(test)]
mod gap_attack_transcript_lock;
use crate::chat_routing::{
    ChatRoutingSettings, LibraryChatAction, PrepareChatTurnParams, attach_routing_to_run_request,
    build_prompt_for_prepared_turn, prepare_chat_turn,
};
use crate::clipboard::{
    AttachmentKind, WaylandClipboardPayload, format_attachments_prompt_block,
    parse_clipboard_text_paths, probe_wayland_clipboard_fallback, save_clipboard_image,
    validate_safe_attachment_path,
};
use crate::doctor::{HuashuSuiteDoctorSnapshot, StudioDoctorSnapshot, collect_studio_doctor};
use crate::jobs::{
    BackgroundJobEvent, JobQueue, LiveAgentAssetKind, decode_bgra_to_render_image,
    redact_host_paths,
};
use crate::playback::AudioPlayback;
use crate::prompt_context::{
    AnnotationPromptEntry, ClipPromptEntry, DrawnOverlayPromptEntry, LiveStudioSnapshot,
    build_transcript_excerpt, read_bounded_video_md,
};
use crate::theme::{
    Palette, SIDEBAR_DEFAULT_WIDTH, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, apply_studio_theme,
};
use crate::views::primitives::{
    ChatMediaKind, ChatMediaRef, extract_local_media_refs, resolve_local_media_target,
};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{
    Arc,
    mpsc::{Receiver, TryRecvError},
};
use std::time::{Duration, Instant, SystemTime};
use vh_codefilm::{
    EngineDoctorReport, EngineRecommendation, EngineRouter, FlowDoctorReport, ProductionIntent,
    TwentyFirstSearchHit, init_flow_manifest, validate_flow_manifest,
};
use vh_core::{
    AgentId, AnnotationStatus, Aperture, ApprovalDecision, ArtifactHash, CameraBody,
    CameraMotionPreset, CameraOpticsSpec, ClientRequestId, ConfinedPath, ConversationId,
    EngineKind, ExecutionMode, FrameAnnotation, HybridStoryboard, LensMm, LifecycleStage,
    LightingWorld, MessageId, MessageRole, MixedMediaPass, ProjectKind, ProjectSlug,
    ProjectSummary, ReasoningEffort, ReviewVerdict, SceneCard, SceneStatus, StoryboardShot,
    StoryboardValidationReport, StudioArtifactCard, StudioEvent, ToolStepRecord, VideoEngineKind,
    VisualCarrierKind, validate_storyboard_anti_slop,
};
use vh_edl::{ExportOptions, ExportPresetKind};
use vh_ledger::{
    AgentQuestionRecord, ApprovalRecord, ArtifactRecord, ConversationRecord, Ledger, MessageRecord,
    MessageStatus, NewConversationParams, NewMessageParams, ReviewRecord,
};
use vh_mcp::StudioEventBus;
use vh_media::{
    GuardConfig, MediaDoctorReport, StreamPlayer, cache::CacheCleanupReport, guard_telemetry,
    pexels::PexelsItem,
};
use vh_runtime::{
    BackgroundWorkerPool, EngineRunner, HistoryTurn, PromptInput, RunHandle, RunRequest,
    StreamEvent, StudioDiagnosticsLog, WorkerSnapshot, build_handoff_context,
    format_skill_uri, plan_team_turns,
};
use vh_score::{Scorecard, VisualQcSummary};
use vh_timeline::{
    AudioTrackClip, ClipColorGrade, ClipTransform, MotionPreset, OverlayClip, OverlayKind,
    ProjectTimeline, TimelineHistory, TimelineOp, TransitionKind, VideoTrackClip,
    edit_model::{TrimEdge, build_snap_points_ms, preview_slip_clip, preview_trim_edge},
};
use vh_transcript::{
    WordStamp, apply_mishear_dictionary, build_cues_2x42, build_short_candidates,
    TranscriptDoc, write_transcript_files,
};
use vh_vault::{
    AiRoleContract, BrainNoteEntry, ConversationMarkdownSnapshot, ConversationMarkdownTurn,
    DesignBoardSummary, DesignDocEntry, DesignRepoPick, MediaAssetCard, SoundLibraryItem,
    StudioSkill, StudioVault, StudioWorkflow, VaultFileEntry, VaultHealthReport,
    write_conversation_markdown_atomic,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    NewConversation,
    Conversation,
    Studio,
    Projects,
    AiTeam,
    Library,
    Workflows,
    Components21st,
    DesignCraft,
    Settings,
}

impl NavSection {
    pub fn label(self) -> &'static str {
        match self {
            Self::NewConversation => "New Conversation",
            Self::Conversation => "Conversation",
            Self::Studio => "Studio",
            Self::Projects => "Projects",
            Self::AiTeam => "AI Team",
            Self::Library => "Library",
            Self::Workflows => "Workflows",
            Self::Components21st => "Motion & Engines",
            Self::DesignCraft => "Design Craft",
            Self::Settings => "Settings",
        }
    }

    pub fn icon_path(self) -> &'static str {
        match self {
            Self::NewConversation => "icons/plus.svg",
            Self::Conversation => "icons/message-square.svg",
            Self::Studio => "icons/film.svg",
            Self::Projects => "icons/folder.svg",
            Self::AiTeam => "icons/sparkles.svg",
            Self::Library => "icons/book-open.svg",
            Self::Workflows => "icons/zap.svg",
            Self::Components21st => "icons/code.svg",
            Self::DesignCraft => "icons/eye.svg",
            Self::Settings => "icons/settings.svg",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilmTab {
    Review,
    Media,
    Packaging,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Chat,
    Director,
    Clip,
    Quality,
    Gates,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AspectRatioGuide {
    Off,
    Ratio16x9,
    Ratio9x16,
    Ratio1x1,
}

impl AspectRatioGuide {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Ratio16x9 => "16:9",
            Self::Ratio9x16 => "9:16",
            Self::Ratio1x1 => "1:1",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Ratio16x9,
            Self::Ratio16x9 => Self::Ratio9x16,
            Self::Ratio9x16 => Self::Ratio1x1,
            Self::Ratio1x1 => Self::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawTool {
    Select,
    Arrow,
    Rect,
    Circle,
    Pin,
}

impl DrawTool {
    pub const PRIMARY: [Self; 5] = [
        Self::Select,
        Self::Arrow,
        Self::Rect,
        Self::Circle,
        Self::Pin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Arrow => "Arrow",
            Self::Rect => "Box",
            Self::Circle => "Circle",
            Self::Pin => "Pin",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderSpeedPreset {
    FullPower,
    Balanced,
    Quiet,
}

impl RenderSpeedPreset {
    fn guard_config(self) -> GuardConfig {
        match self {
            RenderSpeedPreset::FullPower => GuardConfig {
                niceness: 0,
                ..GuardConfig::default()
            },
            RenderSpeedPreset::Balanced => GuardConfig::default(),
            RenderSpeedPreset::Quiet => GuardConfig {
                niceness: 15,
                pause_mb: 3072,
                ..GuardConfig::default()
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct DrawnOverlay {
    pub tool: DrawTool,
    pub frame_ms: u64,
    pub start_x: f32,
    pub start_y: f32,
    pub end_x: f32,
    pub end_y: f32,
    pub color: u32,
}

const MAX_KNOWLEDGE_DOC_CACHE_ENTRIES: usize = 64;
const MAX_ATTACHMENT_META_CACHE_ENTRIES: usize = 256;
const MAX_MSG_MEDIA_REFS_CACHE_ENTRIES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CachedAttachmentMeta {
    pub size_bytes: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedKnowledgeDoc {
    pub modified: Option<std::time::SystemTime>,
    pub body: String,
}

#[derive(Clone)]
pub struct LiveAgentStill {
    pub path: PathBuf,
    pub canonical_path: PathBuf,
    pub label: String,
    pub image: Arc<RenderImage>,
}

struct PendingLiveTimelineAsset {
    kind: LiveAgentAssetKind,
    path: PathBuf,
    duration_ms: Option<u64>,
    preview_image: Option<Arc<RenderImage>>,
    label: String,
}

pub struct ActiveChatRun {
    pub run_id: u64,
    pub conv_id: ConversationId,
    pub agent_id: AgentId,
    pub engine: EngineKind,
    pub message_id: MessageId,
    pub handle: RunHandle,
    pub started_at: Instant,
    pub started_wall_time: SystemTime,
    pub streamed_text: String,
    pub thinking: Vec<String>,
    pub tool_steps: Vec<ToolStepRecord>,
    pub step_call_ids: Vec<Option<String>>,
    pub changed_files: Vec<String>,
    pub artifact_cards: Vec<StudioArtifactCard>,
    pub live_media_refs: Vec<ChatMediaRef>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub model: Option<String>,
    pub session_id: Option<String>,
    discard_session: bool,
    pub last_checkpoint_at: Instant,
    pub active_tool_label: Option<String>,
    /// When the engine last sent any event (text, thinking, tool step, usage).
    pub last_output_at: Instant,
}

pub struct PendingDeleteConv {
    pub conv: ConversationRecord,
    pub snapshot: vh_ledger::ConversationSnapshot,
}

#[derive(Debug, Clone)]
pub struct ActiveTrimDrag {
    pub total_duration_ms: u64,
    pub original_duration_ms: u64,
    pub clip_id: String,
    pub edge: TrimEdge,
    pub start_x: f32,
    pub orig_in_ms: u64,
    pub orig_out_ms: u64,
    pub orig_clip_start_ms: u64,
    pub source_total_ms: Option<u64>,
    pub preview_in_ms: u64,
    pub preview_out_ms: u64,
}

#[derive(Debug, Clone)]
pub struct ActiveSlipDrag {
    pub clip_id: String,
    pub start_x: f32,
    pub orig_in_ms: u64,
    pub orig_out_ms: u64,
    pub source_total_ms: Option<u64>,
    pub delta_source_ms: i64,
}

pub struct ChatVideoPlayback {
    pub path: PathBuf,
    pub title: String,
    pub playhead_ms: u64,
    pub duration_ms: u64,
    pub is_playing: bool,
    pub expanded_lightbox: bool,
    pub last_tick: Option<Instant>,
    pub current_frame: Option<Arc<RenderImage>>,
    pub scrub_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub scrubbing: bool,
}

pub struct ChatAudioPreview {
    pub path: PathBuf,
    pub title: String,
    pub started_at: Instant,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentTarget {
    Home,
    NewConversation,
    ActiveConversation,
    DockedChat,
}

#[derive(Debug, Clone)]
pub struct QueuedChatMessage {
    studio: Option<StudioTurn>,
    pub body: String,
    pub attachments: Vec<PathBuf>,
    timeline_tag: Option<TimelineTag>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct StudioTurn {
    lead: AgentId,
    manual: Option<AgentId>,
}

#[derive(Debug, Clone)]
pub struct AutocompleteItem {
    pub insert: String,
    pub label: String,
    pub subtitle: String,
    pub is_media: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub struct TranscriptGap {
    pub start_ms: u64,
    pub end_ms: u64,
    source: (u64, u64),
    clip: usize,
}

impl TranscriptGap {
    fn padded_cut(self) -> Option<(u64, u64)> {
        let cfg = vh_transcript::RoughCutConfig::default();
        let start = self.source.0.saturating_add(cfg.word_pad_tail_ms);
        let end = self.source.1.saturating_sub(cfg.word_pad_head_ms);
        (end.saturating_sub(start) >= cfg.min_cut_duration_ms).then_some((start, end))
    }
}

#[derive(Default)]
struct BackgroundWakeState {
    notified: bool,
    waker: Option<std::task::Waker>,
}

/// Thread-safe wakeup signal allowing background workers (project open, async timeline save)
/// to wake the GPUI foreground polling loop immediately without waiting for the timer interval.
#[derive(Default)]
pub(crate) struct BackgroundWake {
    state: std::sync::Mutex<BackgroundWakeState>,
}

impl BackgroundWake {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn notify(&self) {
        let waker = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.notified = true;
            guard.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn take_or_register(&self, waker: &std::task::Waker) -> bool {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.notified {
            guard.notified = false;
            true
        } else {
            guard.waker = Some(waker.clone());
            false
        }
    }
}

pub(crate) struct WakeOrTimer<'a, T> {
    signal: &'a BackgroundWake,
    timer: std::pin::Pin<Box<T>>,
}

impl<T: std::future::Future<Output = ()>> std::future::Future for WakeOrTimer<'_, T> {
    type Output = ();

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        if self.signal.take_or_register(cx.waker()) {
            return std::task::Poll::Ready(());
        }
        if self.timer.as_mut().poll(cx).is_ready() {
            return std::task::Poll::Ready(());
        }
        std::task::Poll::Pending
    }
}

pub(crate) fn wait_background_or_wake<T: std::future::Future<Output = ()>>(
    signal: &BackgroundWake,
    timer: T,
) -> WakeOrTimer<'_, T> {
    WakeOrTimer {
        signal,
        timer: Box::pin(timer),
    }
}

struct TimelineSaveRequest {
    seq: u64,
    epoch: u64,
    slug: ProjectSlug,
    root: PathBuf,
    journal_checkpoint: Option<(String, u64)>,
    history: TimelineHistory,
}

enum TimelineSaveCommand {
    Save(Box<TimelineSaveRequest>),
    Flush(std::sync::mpsc::Sender<()>),
    Shutdown,
}

struct TimelineSaveOutcome {
    seq: u64,
    epoch: u64,
    slug: ProjectSlug,
    root: PathBuf,
    journal_checkpoint: Option<(String, u64)>,
    history: TimelineHistory,
    result: Result<Option<SystemTime>, String>,
}

type PendingJournalEdit = (String, u64, std::sync::mpsc::Receiver<Result<(), String>>);

enum JournalCommand {
    Append {
        root: PathBuf,
        writer_id: String,
        seq: u64,
        base: Option<(u64, u64)>,
        generation: u64,
        undo_len: usize,
        redo_len: usize,
        current: Box<vh_timeline::TimelineRevision>,
        ack: std::sync::mpsc::Sender<Result<(), String>>,
    },
    Reset {
        root: PathBuf,
        writer_id: String,
        up_to_seq: u64,
        remove_file: bool,
    },
    Flush(std::sync::mpsc::Sender<()>),
    Shutdown,
}

/// Single-threaded FIFO worker that moves `TimelineHistory::save_atomic` off the UI thread,
/// paired with a dedicated crash-safe journal thread (`vhp-timeline-journal`) that synchronously
/// writes and `fdatasync`s each edit before `save_timeline` returns.
/// At most one full save is in flight at a time; newer edits while a save is running are still
/// durably journaled immediately, set `resave_slug`, and are dispatched in order once the active
/// save finishes and updates save bookkeeping.
#[derive(Default)]
struct TimelineSaveWorker {
    tx: Option<std::sync::mpsc::Sender<TimelineSaveCommand>>,
    rx: Option<std::sync::mpsc::Receiver<TimelineSaveOutcome>>,
    join: Option<std::thread::JoinHandle<()>>,
    journal_tx: Option<std::sync::mpsc::Sender<JournalCommand>>,
    journal_join: Option<std::thread::JoinHandle<()>>,
    writer_id: String,
    journal_seq: u64,
    last_journal_root: Option<PathBuf>,
    next_seq: u64,
    epoch: u64,
    in_flight: Option<(ProjectSlug, u64)>,
    pending_outcomes: usize,
    resave_slug: Option<ProjectSlug>,
    own_writes: VecDeque<(ProjectSlug, (u64, u64))>,
}

impl TimelineSaveWorker {
    fn ensure_journal_started(&mut self) {
        if self.journal_tx.is_some() {
            return;
        }
        let (jtx, jrx) = std::sync::mpsc::channel::<JournalCommand>();
        let handle = std::thread::Builder::new()
            .name("vhp-timeline-journal".to_owned())
            .spawn(move || {
                while let Ok(cmd) = jrx.recv() {
                    match cmd {
                        JournalCommand::Append {
                            root,
                            writer_id,
                            seq,
                            base,
                            generation,
                            undo_len,
                            redo_len,
                            current,
                            ack,
                        } => {
                            let res = if root.is_dir() {
                                TimelineHistory::append_journal_entry(
                                    &root, &writer_id, seq, base, generation, undo_len, redo_len,
                                    &current,
                                )
                                .map_err(|error| error.to_string())
                            } else {
                                Err("Project folder unavailable".to_owned())
                            };
                            let _ = ack.send(res);
                        }
                        JournalCommand::Reset {
                            root,
                            writer_id,
                            up_to_seq,
                            remove_file,
                        } => {
                            TimelineHistory::reset_journal(
                                &root,
                                &writer_id,
                                up_to_seq,
                                remove_file,
                            );
                        }
                        JournalCommand::Flush(done) => {
                            let _ = done.send(());
                        }
                        JournalCommand::Shutdown => break,
                    }
                }
            })
            .ok();
        if let Some(join) = handle {
            self.journal_tx = Some(jtx);
            self.journal_join = Some(join);
        }
    }

    fn start_journal_edit(
        &mut self,
        root: &Path,
        history: &TimelineHistory,
    ) -> Result<PendingJournalEdit, String> {
        if !root.is_dir() {
            return Err("Project folder unavailable".to_owned());
        }
        self.ensure_journal_started();
        let Some(tx) = self.journal_tx.as_ref() else {
            return Err("Timeline journal worker unavailable".to_owned());
        };
        if self.writer_id.is_empty() || self.last_journal_root.as_deref() != Some(root) {
            self.writer_id = ulid::Ulid::new().to_string();
            self.journal_seq = 0;
            self.last_journal_root = Some(root.to_path_buf());
        }
        self.journal_seq = self.journal_seq.saturating_add(1);
        let seq = self.journal_seq;
        let writer_id = self.writer_id.clone();
        let (ack_tx, ack_rx) = std::sync::mpsc::channel();
        if tx
            .send(JournalCommand::Append {
                root: root.to_path_buf(),
                writer_id: writer_id.clone(),
                seq,
                base: history.saved_base(),
                generation: history.generation,
                undo_len: history.undo_count(),
                redo_len: history.redo_count(),
                current: Box::new(history.current.clone()),
                ack: ack_tx,
            })
            .is_err()
        {
            return Err("Timeline journal worker disconnected".to_owned());
        }
        Ok((writer_id, seq, ack_rx))
    }

    fn finish_journal_edit(
        pending: Result<PendingJournalEdit, String>,
    ) -> Result<(String, u64), String> {
        let (writer_id, seq, ack_rx) = pending?;
        match ack_rx.recv() {
            Ok(Ok(())) => Ok((writer_id, seq)),
            Ok(Err(err)) => Err(err),
            Err(_) => Err("Timeline journal worker disconnected".to_owned()),
        }
    }

    #[cfg(test)]
    fn journal_edit(&mut self, root: &Path, history: &TimelineHistory) -> Option<(String, u64)> {
        let pending = self.start_journal_edit(root, history);
        Self::finish_journal_edit(pending).ok()
    }

    fn current_checkpoint(&self, root: &Path) -> Option<(String, u64)> {
        if !self.writer_id.is_empty()
            && self.journal_seq > 0
            && self.last_journal_root.as_deref() == Some(root)
        {
            Some((self.writer_id.clone(), self.journal_seq))
        } else {
            None
        }
    }

    fn reset_journal_async(
        &self,
        root: PathBuf,
        writer_id: String,
        up_to_seq: u64,
        remove_file: bool,
    ) {
        if let Some(tx) = &self.journal_tx {
            let _ = tx.send(JournalCommand::Reset {
                root,
                writer_id,
                up_to_seq,
                remove_file,
            });
        }
    }

    fn remove_idle_journal(&self) {
        if let Some(root) = &self.last_journal_root
            && !self.writer_id.is_empty()
            && self.journal_seq > 0
        {
            self.reset_journal_async(root.clone(), self.writer_id.clone(), self.journal_seq, true);
            self.flush_journal_barrier();
        }
    }

    fn flush_journal_barrier(&self) {
        if let Some(tx) = &self.journal_tx {
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            if tx.send(JournalCommand::Flush(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
    }

    fn ensure_started(&mut self, wake: Arc<BackgroundWake>) {
        self.ensure_journal_started();
        if self.tx.is_some() {
            return;
        }
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<TimelineSaveCommand>();
        let (res_tx, res_rx) = std::sync::mpsc::channel::<TimelineSaveOutcome>();
        let handle = std::thread::Builder::new()
            .name("vhp-timeline-save".to_owned())
            .spawn(move || {
                while let Ok(cmd) = cmd_rx.recv() {
                    match cmd {
                        TimelineSaveCommand::Save(mut req) => {
                            let result = if req.root.is_dir() {
                                let save_res = match &req.journal_checkpoint {
                                    Some((writer_id, seq)) => req
                                        .history
                                        .save_atomic_checkpoint(&req.root, writer_id, *seq),
                                    None => req.history.save_atomic(&req.root),
                                };
                                save_res
                                    .map(|path| {
                                        std::fs::metadata(path).and_then(|m| m.modified()).ok()
                                    })
                                    .map_err(|error| error.to_string())
                            } else {
                                Err("Project folder unavailable".to_owned())
                            };
                            let _ = res_tx.send(TimelineSaveOutcome {
                                seq: req.seq,
                                epoch: req.epoch,
                                slug: req.slug,
                                root: req.root,
                                journal_checkpoint: req.journal_checkpoint,
                                history: req.history,
                                result,
                            });
                            wake.notify();
                        }
                        TimelineSaveCommand::Flush(done) => {
                            let _ = done.send(());
                        }
                        TimelineSaveCommand::Shutdown => break,
                    }
                }
            })
            .ok();
        if let Some(join) = handle {
            self.tx = Some(cmd_tx);
            self.rx = Some(res_rx);
            self.join = Some(join);
        }
    }

    #[cfg(test)]
    fn enqueue(
        &mut self,
        slug: ProjectSlug,
        root: PathBuf,
        history: TimelineHistory,
        wake: Arc<BackgroundWake>,
    ) -> Result<u64, Box<TimelineHistory>> {
        let checkpoint = self.journal_edit(&root, &history);
        self.enqueue_with_checkpoint(slug, root, history, checkpoint, wake)
    }

    fn enqueue_with_checkpoint(
        &mut self,
        slug: ProjectSlug,
        root: PathBuf,
        history: TimelineHistory,
        journal_checkpoint: Option<(String, u64)>,
        wake: Arc<BackgroundWake>,
    ) -> Result<u64, Box<TimelineHistory>> {
        self.ensure_started(wake);
        let Some(tx) = &self.tx else {
            return Err(Box::new(history));
        };
        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        let req = Box::new(TimelineSaveRequest {
            seq,
            epoch: self.epoch,
            slug: slug.clone(),
            root,
            journal_checkpoint,
            history,
        });
        match tx.send(TimelineSaveCommand::Save(req)) {
            Ok(()) => {
                self.in_flight = Some((slug, seq));
                self.pending_outcomes = self.pending_outcomes.saturating_add(1);
                Ok(seq)
            }
            Err(std::sync::mpsc::SendError(TimelineSaveCommand::Save(req))) => {
                Err(Box::new(req.history))
            }
            Err(_) => unreachable!(),
        }
    }

    fn drain_outcomes(&mut self) -> Vec<TimelineSaveOutcome> {
        let Some(rx) = &self.rx else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(item) = rx.try_recv() {
            out.push(item);
        }
        self.pending_outcomes = self.pending_outcomes.saturating_sub(out.len());
        out
    }

    fn has_pending(&self) -> bool {
        self.in_flight.is_some() || self.pending_outcomes > 0 || self.resave_slug.is_some()
    }

    fn has_pending_for(&self, slug: &ProjectSlug) -> bool {
        self.in_flight.as_ref().is_some_and(|(s, _)| s == slug)
            || self.pending_outcomes > 0
            || self.resave_slug.as_ref() == Some(slug)
    }

    fn bump_epoch(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.resave_slug = None;
        self.writer_id = ulid::Ulid::new().to_string();
        self.journal_seq = 0;
    }

    fn record_own_write(&mut self, slug: &ProjectSlug, base: (u64, u64)) {
        const MAX_OWN_WRITES: usize = 64;
        let entry = (slug.clone(), base);
        if !self.own_writes.contains(&entry) {
            if self.own_writes.len() >= MAX_OWN_WRITES {
                self.own_writes.pop_front();
            }
            self.own_writes.push_back(entry);
        }
    }

    fn is_own_write(&self, slug: &ProjectSlug, base: (u64, u64)) -> bool {
        self.own_writes.iter().any(|(s, b)| s == slug && *b == base)
    }

    fn clear_own_writes(&mut self, slug: &ProjectSlug) {
        self.own_writes.retain(|(s, _)| s != slug);
    }

    fn flush_barrier(&self) {
        if let Some(tx) = &self.tx {
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            if tx.send(TimelineSaveCommand::Flush(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
    }

    fn shutdown(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(TimelineSaveCommand::Shutdown);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Some(tx) = self.journal_tx.take() {
            let _ = tx.send(JournalCommand::Shutdown);
        }
        if let Some(join) = self.journal_join.take() {
            let _ = join.join();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TimelineTag {
    project: ProjectSlug,
    revision: u64,
    anchor: u64,
    end: u64,
}

impl TimelineTag {
    fn label(&self) -> String {
        let stamp = |ms: u64| format!("{}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000);
        if self.anchor == self.end {
            stamp(self.anchor)
        } else {
            format!(
                "{} to {}",
                stamp(self.anchor.min(self.end)),
                stamp(self.anchor.max(self.end))
            )
        }
    }
}

pub struct StudioApp {
    atlas_images: RefCell<HashMap<gpui::ImageId, AtlasImage>>,
    timeline_tag: Option<TimelineTag>,
    #[cfg(test)]
    capture_requests: Option<Vec<RunRequest>>,
    #[cfg(test)]
    route_inputs: Vec<String>,
    pub focus_handle: FocusHandle,
    app_window: AnyWindowHandle,
    pending_draft_restore: Option<String>,
    /// Unsent Studio Direct text per project, and the project the box currently holds.
    studio_drafts: HashMap<ProjectSlug, String>,
    studio_draft_slug: Option<ProjectSlug>,
    pub vault: StudioVault,
    refresh: ledger_refresh::Refresh,
    pub diagnostics: StudioDiagnosticsLog,
    pub event_bus: Arc<StudioEventBus>,
    pub bus_rx: Option<Receiver<StudioEvent>>,
    ipc_wake_stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub chat_routing_settings: ChatRoutingSettings,
    pub pending_library_action: Option<LibraryChatAction>,

    // Shell & Theme State (Home v1.0 parity)
    pub is_dark: bool,
    pub reduce_motion: bool,
    pub active_section: NavSection,
    pub sidebar: sidebar::Sidebar,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub sidebar_resizing: bool,
    pub shell: crate::views::status_bar::Shell,
    pub renaming_conv_id: Option<ConversationId>,
    pub command_palette_open: bool,
    /// Highlighted palette row, with the query it belongs to (a new query starts at 0).
    palette_selected: (String, usize),
    pub split_studio_open: bool,
    pub lightbox_image: Option<(PathBuf, Arc<RenderImage>)>,
    pub lightbox_pending_path: Option<PathBuf>,
    pub lightbox_gallery: Vec<PathBuf>,
    pub lightbox_gallery_idx: usize,
    pub chat_media_thumbs: HashMap<PathBuf, Arc<RenderImage>>,
    pub chat_media_thumb_order: VecDeque<PathBuf>,
    pub chat_media_dimensions: HashMap<PathBuf, (u32, u32)>,
    pub chat_media_durations: HashMap<PathBuf, u64>,
    pub chat_media_pending: HashSet<PathBuf>,
    pub knowledge_doc_cache: HashMap<PathBuf, CachedKnowledgeDoc>,
    knowledge_doc_cache_order: VecDeque<PathBuf>,
    pub attachment_meta_cache: HashMap<PathBuf, CachedAttachmentMeta>,
    attachment_meta_order: VecDeque<PathBuf>,
    pub msg_media_refs_cache: HashMap<(MessageId, u64), Vec<ChatMediaRef>>,
    msg_media_refs_order: VecDeque<(MessageId, u64)>,
    pub chat_video_player: Option<ChatVideoPlayback>,
    pub chat_audio_preview: Option<ChatAudioPreview>,
    pub chat_stream_player: StreamPlayer,
    pub chat_audio_player: AudioPlayback,
    pub status_notice: Option<String>,
    pub status_notice_seq: u64,
    pub pending_delete: Option<PendingDeleteConv>,
    pub delete_seq: u64,

    // Real gpui-kit Input Entities
    pub new_conv_input: Entity<TextareaState>,
    pub conv_reply_input: Entity<TextareaState>,
    pub conv_search_input: Entity<InputState>,
    pub conv_rename_input: Entity<InputState>,
    pub command_input: Entity<InputState>,
    pub design_search_input: Entity<InputState>,
    pub in_chat_search_input: Entity<InputState>,
    pub pkg_title_a_input: Entity<InputState>,
    pub pkg_title_alt_input: Entity<InputState>,
    pub pending_pkg_inputs_reset: bool,
    pub search_21st_input: Entity<InputState>,
    pub media_search_input: Entity<InputState>,
    pub docked_chat_input: Entity<TextareaState>,
    pub edit_message_input: Entity<TextareaState>,
    pub _subscriptions: Vec<Subscription>,

    // New Conversation Composer & Popover State
    pub hero_emblem_hovered: bool,
    pub hero_emblem_interacted: bool,
    pub hero_suggestions_open: bool,
    pub new_conv_project: Option<ProjectSlug>,
    pub new_conv_agent: AgentId,
    pub new_conv_team: Vec<AgentId>,
    pub new_conv_engine: EngineKind,
    pub new_conv_model: String,
    pub new_conv_effort: ReasoningEffort,
    pub new_conv_mode: ExecutionMode,
    pending_imports: HashMap<Draft, usize>,
    conv_attachments: HashMap<Draft, Vec<PathBuf>>,
    pub conv_drafts: HashMap<ConversationId, String>,
    pub queued_messages: HashMap<ConversationId, VecDeque<QueuedChatMessage>>,
    /// Queued message whose "Stop and send" was clicked once. A second click stops the run.
    pub queued_stop_armed: Option<(ConversationId, usize)>,
    pub copied_feedback_key: Option<(SharedString, u64)>,
    pub copied_feedback_seq: u64,
    pub transcription_setup: Option<String>,
    pub skill_install_in_flight: bool,
    pub(crate) connect_agent: crate::views::settings::ConnectAgentViewState,
    pub project_menu_open: bool,
    pub agent_menu_open: bool,
    pub team_menu_open: bool,
    pub model_provider: Option<EngineKind>,
    pub model_menu_open: bool,
    pub mode_menu_open: bool,
    pub mention_menu_open: bool,
    pub slash_menu_open: bool,
    pub autocomplete_query: String,
    pub autocomplete_selected_idx: usize,
    /// Virtualized message lists: the full conversation page and Studio's Direct tab.
    chat_list_full: Entity<MessageScrollerState>,
    chat_list_studio: Entity<MessageScrollerState>,
    /// (conversation shown, row count) each list was last synced to.
    chat_list_keys: std::cell::RefCell<[(Option<ConversationId>, usize); 2]>,
    /// Set by `scroll_active_chat_to_bottom`; the next render jumps both lists to the end.
    chat_scroll_to_end: std::cell::Cell<[bool; 2]>,

    // Conversations, Multi-Specialist Room & Silent Background Workers
    #[cfg(test)]
    captured_requests: Option<Vec<RunRequest>>,
    pub engine_runner: EngineRunner,
    #[cfg(test)]
    mock_chat_engine: bool,
    pub worker_pool: Option<BackgroundWorkerPool>,
    pub active_workers: Vec<WorkerSnapshot>,
    pub pending_team_queues: HashMap<ConversationId, VecDeque<AgentId>>,
    rounds: HashMap<ConversationId, vh_runtime::protocol::RoundBarrier>,
    conv_round_leads: HashMap<ConversationId, (String, String)>,
    pub last_round_lead_name: String,
    pub last_round_lead_body: String,
    pub conversations: Vec<ConversationRecord>,
    pub active_conversation_id: Option<ConversationId>,
    pub messages: Vec<MessageRecord>,
    pub steering: steering::Steering,
    pub active_runs: HashMap<u64, ActiveChatRun>,
    pub conv_active_run: HashMap<ConversationId, u64>,
    next_run_id: u64,
    pub expanded_steps: HashSet<String>,
    pub expanded_files: HashSet<String>,
    pub expanded_thinking: HashSet<String>,
    pub editing_message_id: Option<MessageId>,
    pub in_chat_search_open: bool,

    // Studio & Film Workspace State
    pub film_tab: FilmTab,
    pub studio_narrow: bool,
    pub panel_resized: bool,
    pub confirm_stop: Option<(ProjectSlug, String)>,
    pub inspector_open: bool,
    pub inspector_tab: InspectorTab,
    pub inspector_width: f32,
    pub inspector_resizing: bool,
    pub hybrid_storyboard: Option<HybridStoryboard>,
    pub director_selected_shot_idx: usize,
    pub director_validation: Option<StoryboardValidationReport>,
    pub director_assembling: bool,
    director_storyboard_gen: u64,
    director_last_saved_gen: u64,
    director_assembly_seq: u64,
    active_director_assembly: Option<(ProjectSlug, u64)>,
    pub media_bin_drawer_open: bool,
    pub media_bin_category: usize,
    pub media_bin_assets: Vec<MediaAssetCard>,
    pub media_bin_thumbs: HashMap<String, Arc<RenderImage>>,
    pub sound_library: Vec<SoundLibraryItem>,
    pub sound_group_filter: usize,
    pub pexels_media_type: String,
    pub pexels_results: Vec<PexelsItem>,
    pub studio_routes: crate::studio_route::StudioRoute,
    /// Fallback for projects without role contracts.
    pub docked_chat_agent: AgentId,
    /// One-time route set by a "fix" button: the next Studio message goes to this specialist.
    pub studio_chat_route: Option<AgentId>,
    pub timeline_blocked: bool,
    timeline_corrupt: bool,
    pending_recordings: HashMap<ProjectSlug, Vec<TimelineOp>>,
    unsaved_timelines: HashMap<ProjectSlug, (TimelineHistory, String)>,
    pub timeline_warning: Option<String>,
    pub timeline_history: TimelineHistory,
    slider_drag: Option<(&'static str, ProjectSlug, Option<String>, u64)>,
    coalesce_slider_move: bool,
    pub timeline_file_mtime: Option<std::time::SystemTime>,
    timeline_saver: TimelineSaveWorker,
    pub(super) bg_wake: Arc<BackgroundWake>,
    pub(crate) timeline_layout_cache: RefCell<crate::views::timeline_view::TimelineLayoutCache>,
    pub timeline_scroll_handle: ScrollHandle,
    pub selected_timeline_clip_id: Option<String>,
    pub clip_poster: Option<crate::views::review::ClipPoster>,
    pub clip_filmstrips: HashMap<String, Vec<Arc<RenderImage>>>,
    pub timeline_zoom: f32,
    pub timeline_dock_height: f32,
    pub timeline_resizing: bool,
    pub active_trim: Option<ActiveTrimDrag>,
    pub active_slip: Option<ActiveSlipDrag>,
    pub active_snap_ms: Option<u64>,
    pub loop_playback: bool,
    pub fullscreen_preview: bool,
    pub stream_player: StreamPlayer,
    pub stream_player_active_clip: Option<String>,
    last_stream_error_shown: Option<String>,
    last_chat_stream_error_shown: Option<String>,
    fallback_disk_video: Option<PathBuf>,
    pub stage_overlay_thumbs: HashMap<PathBuf, Arc<RenderImage>>,
    pub last_play_tick: Option<Instant>,
    pub export_modal_open: bool,
    pub export_more: bool,
    pub export_result: bool,
    pub export_presets: HashMap<ProjectSlug, ExportPresetKind>,
    pub selected_export_preset: ExportPresetKind,
    pub export_use_nvenc: bool,
    pub export_burn_captions: bool,
    pub nvenc_supported: bool,
    nvenc_initialized: bool,
    pub export_in_progress: bool,
    pub export_handle: Option<crate::jobs::ExportHandle>,
    pub export_progress: f32,
    pub export_error: Option<String>,
    pub visual_qc_summary: Option<VisualQcSummary>,
    pub cache_report: Option<CacheCleanupReport>,
    pub projects: Vec<ProjectSummary>,
    pub selected_slug: Option<ProjectSlug>,
    pub scenes: Vec<SceneCard>,
    pub annotations: Vec<FrameAnnotation>,
    pub artifacts: Vec<ArtifactRecord>,
    pub approvals: Vec<ApprovalRecord>,
    /// What each waiting spend request would pay for, by approval id.
    pub approval_shots: HashMap<String, String>,
    pub reviews: Vec<ReviewRecord>,
    pub questions: Vec<AgentQuestionRecord>,
    pub project_files: Vec<VaultFileEntry>,
    pub scorecards: HashMap<ProjectSlug, Scorecard>,
    /// Scorecard jobs in flight per project; `true` means another evaluation was asked for
    /// meanwhile and runs when this one reports.
    scorecard_jobs: HashMap<ProjectSlug, bool>,
    /// The checker's verdict per project, from `work/check.json`.
    pub check_verdicts: HashMap<ProjectSlug, crate::final_check::CheckVerdict>,
    /// Final Check sheet (scorecard, checker verdict, approvals, questions).
    pub final_check_open: bool,
    /// The Projects start box: an idea, or a dropped recording.
    pub start_input: Entity<TextareaState>,
    /// A recording just added to a project: the chat offers "Transcribe and tighten" for it.
    pub recording_offers: HashMap<ProjectSlug, String>,
    /// Last `work/production.json` read for the open project.
    pub production_view: Option<(ProjectSlug, vh_produce::Production)>,
    production_read_inflight: bool,
    production_last_poll: Option<Instant>,
    /// Productions this app started; dropping one does not stop it.
    production_handles: HashMap<ProjectSlug, vh_produce::ProductionHandle>,
    /// Projects whose production start is in flight on the worker thread.
    production_starting: HashSet<ProjectSlug>,
    production_thumbs_requested: HashSet<String>,
    /// The person's fold choice for the production strip; `None` folds it once finished.
    pub production_strip_fold: Option<bool>,
    /// Productions whose end was already told in the chat this session.
    production_end_told: HashSet<String>,
    /// Shot whose "Redo with a note" box is open, and the note input.
    pub redo_note_shot: Option<String>,
    pub redo_note_input: Entity<InputState>,
    /// Defaults for new videos, saved in `_system/studio-defaults.json`.
    pub studio_defaults: crate::defaults::StudioDefaults,
    /// Projects whose explicit quality check should announce its result.
    scout_check_pending: HashSet<ProjectSlug>,

    // Vault, AI Team (23 Specialists) & Multi-Engine Catalog
    pub ai_roles: Vec<AiRoleContract>,
    pub portraits: HashMap<String, Arc<RenderImage>>,
    pub skills: Vec<StudioSkill>,
    pub workflows: Vec<StudioWorkflow>,
    pub brain_notes: Vec<BrainNoteEntry>,
    pub vault_health: Option<VaultHealthReport>,
    pub selected_role_idx: usize,
    pub selected_library_tab: usize,
    pub selected_wiki_idx: usize,
    pub selected_skill_idx: usize,
    pub selected_workflow_idx: usize,
    pub design_craft_tab: usize,
    pub selected_design_doc_idx: usize,
    pub design_catalog: Vec<DesignRepoPick>,
    pub design_boards: Vec<DesignBoardSummary>,
    pub design_docs: Vec<DesignDocEntry>,
    pub fframes_doctor: EngineDoctorReport,
    pub remotion_doctor: EngineDoctorReport,
    pub huashu_doctor: HuashuSuiteDoctorSnapshot,
    doctor_probe_gen: u64,
    pub studio_doctor: StudioDoctorSnapshot,
    pub search_21st_results: Vec<TwentyFirstSearchHit>,
    pub latest_recommendation: Option<EngineRecommendation>,
    pub latest_contact_sheet: Option<(PathBuf, Arc<RenderImage>)>,

    // Review Player, Timeline & Drawing Canvas
    pub playhead_ms: u64,
    pub duration_ms: u64,
    pub range_start_ms: Option<u64>,
    pub range_end_ms: Option<u64>,
    pub is_playing: bool,
    pub playback_speed: f32,
    pub volume_focus: FocusHandle,
    pub volume_open: Option<SharedString>,
    pub volume_drag: Option<Bounds<Pixels>>,
    volume_changed: Option<Instant>,
    pub aspect_guide: AspectRatioGuide,
    pub active_clip_idx: usize,
    pub active_tool: DrawTool,
    pub draw_color: u32,
    pub drag_start: Option<(f32, f32)>,
    pub drag_current: Option<(f32, f32)>,
    pub picture_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub timeline_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub timeline_scrub_start: Option<(Pixels, bool)>,
    pub overlays: Vec<DrawnOverlay>,
    pub undone_overlays: Vec<DrawnOverlay>,
    pub waveform_peaks: Vec<f32>,
    pub frame_image: Option<Arc<RenderImage>>,
    pub prev_frame_image: Option<Arc<RenderImage>>,
    pub loaded_media_sha: Option<ArtifactHash>,
    pub check_fixes_mode: bool,
    pub qa_first_img: Option<(PathBuf, Arc<RenderImage>)>,
    pub qa_last_img: Option<(PathBuf, Arc<RenderImage>)>,
    pub qa_eyes_img: Option<(PathBuf, Arc<RenderImage>)>,
    pub live_agent_stills: Vec<LiveAgentStill>,
    pub live_run_media: HashMap<ProjectSlug, Vec<LiveAgentStill>>,
    live_run_media_order: VecDeque<ProjectSlug>,
    pending_live_timeline_assets: HashMap<ProjectSlug, Vec<PendingLiveTimelineAsset>>,
    pub selected_live_still_path: Option<PathBuf>,
    pub user_locked_stage_frame: bool,
    pub agent_touched_clips: HashSet<String>,
    pub run_detected_project: HashMap<ConversationId, ProjectSlug>,
    pub transcript_source: Option<PathBuf>,
    pub missing_media: HashSet<PathBuf>,
    pub last_exports: HashMap<ProjectSlug, PathBuf>,
    pub export_owner: Option<ProjectSlug>,
    pub transcript_words: Vec<WordStamp>,
    pub audio_playback: AudioPlayback,
    pub jobs: JobQueue,

    // Render Guard
    pub speed_preset: RenderSpeedPreset,
    pub media_doctor: MediaDoctorReport,
}

struct AtlasImage {
    image: Arc<RenderImage>,
    used: bool,
}

impl StudioApp {
    // GPUI keys atlas tiles by image ID and keeps them after the last Arc drops.
    // Mark both ordinary image elements and direct canvas paints during view construction.
    pub fn track_image(&self, image: &Arc<RenderImage>) {
        self.atlas_images
            .borrow_mut()
            .entry(image.id)
            .or_insert_with(|| AtlasImage { image: image.clone(), used: false })
            .used = true;
    }

    pub fn media_image(&self, image: Arc<RenderImage>) -> gpui::Img {
        self.track_image(&image);
        img(image)
    }

    // Run once after building the entire tree so a thumbnail shared with a
    // lightbox or comparison view survives eviction from its original cache.
    pub fn release_unused_images(&mut self, window: &mut Window) {
        self.atlas_images.get_mut().retain(|_, entry| {
            if std::mem::take(&mut entry.used) {
                true
            } else {
                let _ = window.drop_image(entry.image.clone());
                false
            }
        });
    }
}

impl StudioApp {
    pub fn new(
        vault: StudioVault,
        event_bus: Arc<StudioEventBus>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_app_quit(|app, _| {
            app.jobs.shutdown_exports();
            std::future::ready(())
        })
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = weak.update(cx, |app, _| app.jobs.shutdown_exports());
            true
        });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        // A focused control can disappear with its panel or selection. Keep global
        // shortcuts reachable when the window loses its entire focus path.
        cx.on_focus_lost(window, |this, window, cx| {
            window.focus(&this.focus_handle, cx);
        })
        .detach();
        let bus_rx = event_bus.subscribe();

        let new_conv_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .placeholder("Describe a video, attach clips, or ask anything")
        });
        let conv_reply_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .placeholder("Ask for any change to this video")
        });
        let start_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .placeholder("Describe the video, attach images or drop a recording")
        });
        let redo_note_input = cx
            .new(|cx| InputState::new(window, cx).placeholder("What should change in this shot?"));
        let conv_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter conversations..."));
        let conv_rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Rename conversation..."));
        let command_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Go to a place, a video or an action")
        });
        let design_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter repos by name, category, or license...")
        });
        let in_chat_search_input = cx
            .new(|cx| InputState::new(window, cx).placeholder("Search messages in this thread..."));
        let pkg_title_a_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Title A (curiosity / concrete outcome, < 60 chars)")
        });
        let pkg_title_alt_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Title B (contrast / benchmark angle, < 60 chars)")
        });
        let search_21st_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search 21st.dev video components (e.g. cursor, counter, title)...")
        });
        let media_search_input = cx
            .new(|cx| InputState::new(window, cx).placeholder("Search clips, sounds, or stock..."));
        let docked_chat_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .placeholder("Ask for any change to this video")
        });
        let edit_message_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(false)
                .placeholder("Edit your message...")
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &new_conv_input,
            window,
            |this, state, ev, window, cx| match ev {
                InputEvent::PressEnter { shift: false, .. } => {
                    if (this.mention_menu_open || this.slash_menu_open)
                        && !this.autocomplete_items().is_empty()
                    {
                        let idx = this.autocomplete_selected_idx;
                        if this.accept_autocomplete_item(idx, window, cx) {
                            return;
                        }
                    }
                    this.submit_new_conversation(window, cx);
                }
                InputEvent::Change => {
                    let val = state.read(cx).value().to_string();
                    if val.trim().is_empty() {
                        this.pending_library_action = None;
                    }
                    this.update_autocomplete_from_text(&val);
                    cx.notify();
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &conv_reply_input,
            window,
            |this, state, ev, window, cx| match ev {
                InputEvent::PressEnter {
                    shift: false,
                    secondary,
                } => {
                    if (this.mention_menu_open || this.slash_menu_open)
                        && !this.autocomplete_items().is_empty()
                    {
                        let idx = this.autocomplete_selected_idx;
                        if this.accept_autocomplete_item(idx, window, cx) {
                            return;
                        }
                    }
                    this.submit_conversation_reply_as(
                        if *secondary {
                            Delivery::Queue
                        } else {
                            Delivery::Steer
                        },
                        window,
                        cx,
                    );
                }
                InputEvent::Change => {
                    let val = state.read(cx).value().to_string();
                    if let Some(cid) = this.active_conversation_id.clone() {
                        if val.is_empty() {
                            this.conv_drafts.remove(&cid);
                        } else {
                            this.conv_drafts.insert(cid, val.clone());
                        }
                    }
                    this.update_autocomplete_from_text(&val);
                    cx.notify();
                }
                _ => {}
            },
        ));
        subscriptions.push(
            cx.subscribe_in(&start_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { shift: false, .. }) {
                    this.submit_start_box(window, cx);
                }
            }),
        );
        subscriptions.push(
            cx.subscribe_in(&redo_note_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit_redo_note(window, cx);
                }
            }),
        );
        subscriptions.push(cx.subscribe_in(
            &conv_rename_input,
            window,
            |this, _, ev, _window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.commit_rename_conversation(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &search_21st_input,
            window,
            |this, _, ev, _window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.trigger_search_21st(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &media_search_input,
            window,
            |this, _, ev, _window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) && this.media_bin_category == 6 {
                    this.trigger_pexels_search(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &docked_chat_input,
            window,
            |this, state, ev, window, cx| match ev {
                InputEvent::PressEnter {
                    shift: false,
                    secondary,
                } => {
                    if (this.mention_menu_open || this.slash_menu_open)
                        && !this.autocomplete_items().is_empty()
                    {
                        let idx = this.autocomplete_selected_idx;
                        if this.accept_autocomplete_item(idx, window, cx) {
                            return;
                        }
                    }
                    this.submit_docked_studio_chat_as(
                        if *secondary {
                            Delivery::Queue
                        } else {
                            Delivery::Steer
                        },
                        window,
                        cx,
                    );
                }
                InputEvent::Change => {
                    let val = state.read(cx).value().to_string();
                    if let Some(cid) = this.active_conversation_id.clone() {
                        if val.is_empty() {
                            this.conv_drafts.remove(&cid);
                        } else {
                            this.conv_drafts.insert(cid, val.clone());
                        }
                    }
                    this.update_autocomplete_from_text(&val);
                    cx.notify();
                }
                _ => {}
            },
        ));

        let app_window = window.window_handle();
        let weak_self = cx.weak_entity();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != app_window {
                return;
            }
            let Some(entity) = weak_self.upgrade() else {
                return;
            };
            let consumed = entity.update(cx, |this, cx| {
                this.intercept_autocomplete_keystroke(&event.keystroke, window, cx)
                    || this.intercept_wayland_paste_keystroke(&event.keystroke, window, cx)
            });
            if consumed {
                cx.stop_propagation();
            }
        }));

        #[cfg(not(test))]
        if let Some(home) = std::env::home_dir() {
            vh_runtime::models::load_cache(&home);
            crate::views::model_picker::refresh(false, cx);
        }
        let studio_defaults = crate::views::settings::effective_defaults(
            crate::defaults::StudioDefaults::load(vault.root()),
        );
        apply_studio_theme(studio_defaults.is_dark, Some(window), cx);
        let guard_config = studio_defaults.speed_preset.guard_config();
        let media_doctor = MediaDoctorReport {
            ffmpeg_ok: false,
            ffprobe_ok: false,
            ffmpeg_version: String::from("probing in background..."),
            telemetry: guard_telemetry(&guard_config),
        };
        let ai_roles = vault.load_ai_team().unwrap_or_default();
        let skills = vault.load_skills().unwrap_or_default();
        let workflows = vault.load_workflows().unwrap_or_default();
        let brain_notes = vault.load_brain_notes().unwrap_or_default();
        let vault_health = vault.brain_health().ok();
        let design_catalog = load_hydrated_design_picks(&vault);
        let design_boards = vault.load_design_boards();
        let design_docs = vault.load_design_docs().unwrap_or_default();
        let sound_library = vault.scan_sound_library();

        // Zero synchronous subprocesses on the GPUI UI thread at startup: seed lightweight
        // pending snapshots and let `jobs.spawn_full_doctor(...)` probe everything off-thread.
        let fframes_doctor = EngineDoctorReport {
            engine: VideoEngineKind::FFrames,
            ready: false,
            backend_label: "probing in background...".to_owned(),
            licence_notice: "MIT".to_owned(),
            notes: Vec::new(),
        };
        let remotion_doctor = EngineDoctorReport {
            engine: VideoEngineKind::Remotion21st,
            ready: false,
            backend_label: "probing in background...".to_owned(),
            licence_notice: "https://www.remotion.dev/license".to_owned(),
            notes: Vec::new(),
        };
        let initial_herdr = vh_herdr::HerdrDetection {
            available: false,
            binary_path: None,
            socket_path: None,
            version: None,
            workspace: "clipnic".to_owned(),
        };
        let initial_flow = FlowDoctorReport {
            offline_scripts_ready: false,
            gemini_api_key_present: false,
            browser_automation_disabled: true,
            notes: Vec::new(),
        };
        let huashu_doctor = HuashuSuiteDoctorSnapshot::pending();
        let studio_doctor = collect_studio_doctor(
            &vault,
            &media_doctor,
            &fframes_doctor,
            &remotion_doctor,
            vault_health.as_ref(),
            design_catalog.len(),
            &initial_herdr,
            &initial_flow,
            &huashu_doctor,
        );

        let doctor_probe_gen = 1u64;
        let mut jobs = JobQueue::new();
        jobs.guard_config = guard_config;
        jobs.spawn_full_doctor(
            doctor_probe_gen,
            vault.clone(),
            jobs.guard_config.clone(),
            design_catalog.len(),
        );
        jobs.spawn_load_portraits(vault.clone());

        let nvenc_supported = false;
        let diagnostics = StudioDiagnosticsLog::for_vault(vault.root());

        let mut app = Self {
            focus_handle,
            app_window,
            pending_draft_restore: None,
            studio_drafts: HashMap::new(),
            studio_draft_slug: None,
            vault,
            refresh: ledger_refresh::Refresh::default(),
            diagnostics,
            event_bus,
            bus_rx: Some(bus_rx),
            ipc_wake_stop: None,
            chat_routing_settings: ChatRoutingSettings {
                attach_studio_mcp_per_run: studio_defaults.attach_studio_mcp_per_run,
                ..ChatRoutingSettings::default()
            },
            pending_library_action: None,
            is_dark: studio_defaults.is_dark,
            reduce_motion: studio_defaults.reduce_motion,
            active_section: crate::places::START_PLACE,
            sidebar: sidebar::Sidebar::default(),
            sidebar_collapsed: false,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            sidebar_resizing: false,
            shell: crate::views::status_bar::Shell::default(),
            renaming_conv_id: None,
            command_palette_open: false,
            palette_selected: (String::new(), 0),
            split_studio_open: false,
            lightbox_image: None,
            lightbox_pending_path: None,
            lightbox_gallery: Vec::new(),
            lightbox_gallery_idx: 0,
            chat_media_thumbs: HashMap::new(),
            chat_media_thumb_order: VecDeque::new(),
            chat_media_dimensions: HashMap::new(),
            chat_media_durations: HashMap::new(),
            chat_media_pending: HashSet::new(),
            knowledge_doc_cache: HashMap::new(),
            knowledge_doc_cache_order: VecDeque::new(),
            attachment_meta_cache: HashMap::new(),
            attachment_meta_order: VecDeque::new(),
            msg_media_refs_cache: HashMap::new(),
            msg_media_refs_order: VecDeque::new(),
            chat_video_player: None,
            chat_audio_preview: None,
            chat_stream_player: StreamPlayer::new(),
            chat_audio_player: AudioPlayback::default(),
            status_notice: None,
            status_notice_seq: 0,
            pending_delete: None,
            delete_seq: 0,
            new_conv_input,
            conv_reply_input,
            conv_search_input,
            conv_rename_input,
            command_input,
            design_search_input,
            in_chat_search_input,
            pkg_title_a_input,
            pkg_title_alt_input,
            pending_pkg_inputs_reset: false,
            search_21st_input,
            media_search_input,
            docked_chat_input,
            edit_message_input,
            _subscriptions: subscriptions,
            hero_emblem_hovered: false,
            hero_emblem_interacted: false,
            hero_suggestions_open: true,
            new_conv_project: None,
            new_conv_agent: AgentId::new("orchestrator"),
            new_conv_team: Vec::new(),
            new_conv_engine: studio_defaults.engine,
            new_conv_model: studio_defaults.model.clone(),
            new_conv_effort: studio_defaults.effort,
            new_conv_mode: studio_defaults.mode,
            pending_imports: HashMap::new(),
            conv_attachments: HashMap::new(),
            conv_drafts: HashMap::new(),
            queued_messages: HashMap::new(),
            queued_stop_armed: None,
            copied_feedback_key: None,
            copied_feedback_seq: 0,
            transcription_setup: None,
            skill_install_in_flight: false,
            connect_agent: crate::views::settings::ConnectAgentViewState::default(),
            project_menu_open: false,
            agent_menu_open: false,
            team_menu_open: false,
            model_provider: None,
            model_menu_open: false,
            mode_menu_open: false,
            mention_menu_open: false,
            slash_menu_open: false,
            autocomplete_query: String::new(),
            autocomplete_selected_idx: 0,
            chat_list_full: cx.new(|cx| MessageScrollerState::new(0, cx)),
            chat_list_studio: cx.new(|cx| MessageScrollerState::new(0, cx)),
            chat_list_keys: std::cell::RefCell::new([(None, 0), (None, 0)]),
            chat_scroll_to_end: std::cell::Cell::new([false, false]),
            #[cfg(test)]
            captured_requests: None,
            engine_runner: EngineRunner::new(),
            #[cfg(test)]
            mock_chat_engine: false,
            worker_pool: None,
            active_workers: Vec::new(),
            pending_team_queues: HashMap::new(),
            rounds: HashMap::new(),
            conv_round_leads: HashMap::new(),
            last_round_lead_name: String::new(),
            last_round_lead_body: String::new(),
            conversations: Vec::new(),
            active_conversation_id: None,
            messages: Vec::new(),
            steering: steering::Steering::default(),
            active_runs: HashMap::new(),
            conv_active_run: HashMap::new(),
            next_run_id: 1,
            expanded_steps: HashSet::new(),
            expanded_files: HashSet::new(),
            expanded_thinking: HashSet::new(),
            editing_message_id: None,
            in_chat_search_open: false,
            film_tab: FilmTab::Review,
            studio_narrow: false,
            panel_resized: false,
            confirm_stop: None,
            inspector_open: true,
            inspector_tab: InspectorTab::Chat,
            inspector_width: crate::views::metrics::PANEL_W,
            inspector_resizing: false,
            hybrid_storyboard: None,
            director_selected_shot_idx: 0,
            director_validation: None,
            director_assembling: false,
            director_storyboard_gen: 0,
            director_last_saved_gen: 0,
            director_assembly_seq: 0,
            active_director_assembly: None,
            media_bin_drawer_open: false,
            media_bin_category: 0,
            media_bin_assets: Vec::new(),
            media_bin_thumbs: HashMap::new(),
            sound_library,
            sound_group_filter: 0,
            pexels_media_type: "video".to_owned(),
            pexels_results: Vec::new(),
            docked_chat_agent: AgentId::new("orchestrator"),
            studio_chat_route: None,
            studio_routes: crate::studio_route::StudioRoute::default(),
            timeline_blocked: false,
            timeline_corrupt: false,
            pending_recordings: HashMap::new(),
            unsaved_timelines: HashMap::new(),
            timeline_warning: None,
            timeline_history: TimelineHistory::new(ProjectTimeline::default()),
            slider_drag: None,
            coalesce_slider_move: false,
            timeline_file_mtime: None,
            timeline_saver: TimelineSaveWorker::default(),
            bg_wake: Arc::new(BackgroundWake::new()),
            timeline_layout_cache: RefCell::new(
                crate::views::timeline_view::TimelineLayoutCache::default(),
            ),
            timeline_scroll_handle: ScrollHandle::new(),
            selected_timeline_clip_id: None,
            clip_poster: None,
            clip_filmstrips: HashMap::new(),
            timeline_zoom: 1.0,
            timeline_dock_height: 226.0,
            timeline_resizing: false,
            active_trim: None,
            active_slip: None,
            active_snap_ms: None,
            loop_playback: false,
            fullscreen_preview: false,
            stream_player: StreamPlayer::new(),
            stream_player_active_clip: None,
            last_stream_error_shown: None,
            last_chat_stream_error_shown: None,
            fallback_disk_video: None,
            stage_overlay_thumbs: HashMap::new(),
            last_play_tick: None,
            export_modal_open: false,
            export_more: false,
            export_result: false,
            export_presets: HashMap::new(),
            selected_export_preset: ExportPresetKind::Youtube1080pFast,
            export_use_nvenc: nvenc_supported,
            export_burn_captions: true,
            nvenc_supported,
            nvenc_initialized: false,
            export_in_progress: false,
            export_handle: None,
            export_progress: 0.0,
            export_error: None,
            visual_qc_summary: None,
            cache_report: None,
            projects: Vec::new(),
            selected_slug: None,
            scenes: Vec::new(),
            annotations: Vec::new(),
            artifacts: Vec::new(),
            approvals: Vec::new(),
            approval_shots: HashMap::new(),
            reviews: Vec::new(),
            questions: Vec::new(),
            project_files: Vec::new(),
            scorecards: HashMap::new(),
            scorecard_jobs: HashMap::new(),
            check_verdicts: HashMap::new(),
            final_check_open: false,
            start_input,
            recording_offers: HashMap::new(),
            production_view: None,
            production_read_inflight: false,
            production_last_poll: None,
            production_handles: HashMap::new(),
            production_starting: HashSet::new(),
            production_thumbs_requested: HashSet::new(),
            production_strip_fold: None,
            production_end_told: HashSet::new(),
            redo_note_shot: None,
            redo_note_input,
            studio_defaults: studio_defaults.clone(),
            scout_check_pending: HashSet::new(),
            ai_roles,
            portraits: HashMap::new(),
            skills,
            workflows,
            brain_notes,
            vault_health,
            selected_role_idx: 0,
            selected_library_tab: 0,
            selected_wiki_idx: 0,
            selected_skill_idx: 0,
            selected_workflow_idx: 0,
            design_craft_tab: 0,
            selected_design_doc_idx: 0,
            design_catalog,
            design_boards,
            design_docs,
            fframes_doctor,
            remotion_doctor,
            huashu_doctor,
            doctor_probe_gen,
            studio_doctor,
            search_21st_results: Vec::new(),
            latest_recommendation: None,
            latest_contact_sheet: None,
            playhead_ms: 0,
            duration_ms: 10_000,
            range_start_ms: None,
            range_end_ms: None,
            is_playing: false,
            playback_speed: 1.0,
            volume_focus: cx.focus_handle(),
            volume_open: None,
            volume_drag: None,
            volume_changed: None,
            aspect_guide: AspectRatioGuide::Off,
            active_clip_idx: 0,
            active_tool: DrawTool::Select,
            draw_color: 0xe0_a458,
            drag_start: None,
            drag_current: None,
            picture_bounds: Rc::new(Cell::new(Bounds::default())),
            canvas_bounds: Rc::new(Cell::new(Bounds::default())),
            timeline_bounds: Rc::new(Cell::new(Bounds::default())),
            timeline_tag: None,
            #[cfg(test)]
            capture_requests: None,
            #[cfg(test)]
            route_inputs: Vec::new(),
            timeline_scrub_start: None,
            overlays: Vec::new(),
            undone_overlays: Vec::new(),
            waveform_peaks: Vec::new(),
            atlas_images: RefCell::default(),
            frame_image: None,
            prev_frame_image: None,
            loaded_media_sha: None,
            check_fixes_mode: false,
            qa_first_img: None,
            qa_last_img: None,
            qa_eyes_img: None,
            live_agent_stills: Vec::new(),
            live_run_media: HashMap::new(),
            live_run_media_order: VecDeque::new(),
            pending_live_timeline_assets: HashMap::new(),
            selected_live_still_path: None,
            user_locked_stage_frame: false,
            agent_touched_clips: HashSet::new(),
            run_detected_project: HashMap::new(),
            transcript_source: None,
            missing_media: HashSet::new(),
            last_exports: HashMap::new(),
            export_owner: None,
            transcript_words: Vec::new(),
            audio_playback: AudioPlayback::default(),
            jobs,
            speed_preset: studio_defaults.speed_preset,
            media_doctor,
        };
        if let Ok(mut ledger) = Ledger::open(&app.vault.ledger_path()) {
            let _ = ledger.mark_orphaned_streaming_interrupted();
            let _ = ledger.sync_capability_routes_from_vault(app.vault.root());
            app.sidebar_collapsed = ledger.sidebar_collapsed().unwrap_or(false);
            app.load_listing(sidebar::listing(&ledger, &app.vault).unwrap_or_default());
            let vault = app.vault.clone();
            std::thread::spawn(move || {
                if let Ok(mut db) = Ledger::open(&vault.ledger_path()) {
                    let _ = db.purge_trash(vault.root(), jiff::Timestamp::now().as_second());
                }
            });
            app.conversations = ledger.list_conversations().unwrap_or_default();
        }
        if let Some(first) = app.projects.first().map(|p| p.slug.clone()) {
            app.select_project(&first);
        }
        app.preload_selected_wiki_doc();
        app
    }

    pub fn palette(&self) -> Palette {
        Palette::for_mode(self.is_dark)
    }

    pub fn show_notice(&mut self, msg: impl Into<String>) {
        self.sidebar.chat = None;
        self.sidebar.target = None;
        let raw = msg.into();
        let mut text = crate::views::status_bar::notice_text(&raw);
        for role in &self.ai_roles {
            if !role.id.is_empty()
                && role.id != role.name
                && text
                    .split_whitespace()
                    .any(|word| word.trim_matches(|ch: char| !ch.is_alphanumeric()) == role.id)
            {
                text = text.replace(&role.id, &role.name);
            }
        }
        self.status_notice = Some(text);
        self.status_notice_seq = self.status_notice_seq.wrapping_add(1);
    }

    pub fn close_all_popovers(&mut self) -> bool {
        let was_open = self.studio_routes.menu_open
            || self.project_menu_open
            || self.agent_menu_open
            || self.team_menu_open
            || self.model_menu_open
            || self.mode_menu_open
            || self.mention_menu_open
            || self.slash_menu_open;
        self.studio_routes.menu_open = false;
        self.project_menu_open = false;
        self.agent_menu_open = false;
        self.team_menu_open = false;
        self.model_provider = None;
        self.model_menu_open = false;
        self.mode_menu_open = false;
        self.mention_menu_open = false;
        self.slash_menu_open = false;
        self.autocomplete_selected_idx = 0;
        was_open
    }

    pub fn toggle_reduce_motion(&mut self) {
        self.reduce_motion = !self.reduce_motion;
        self.studio_defaults.reduce_motion = self.reduce_motion;
        self.save_preferences();
    }

    pub fn toggle_mcp_auto_attach(&mut self) {
        self.chat_routing_settings.attach_studio_mcp_per_run =
            !self.chat_routing_settings.attach_studio_mcp_per_run;
        self.studio_defaults.attach_studio_mcp_per_run =
            self.chat_routing_settings.attach_studio_mcp_per_run;
        self.save_preferences();
    }

    pub fn set_render_power(&mut self, preset: RenderSpeedPreset) {
        self.speed_preset = preset;
        self.jobs.guard_config = preset.guard_config();
        self.media_doctor.telemetry = guard_telemetry(&self.jobs.guard_config);
        self.studio_defaults.speed_preset = preset;
        self.save_preferences();
    }

    fn save_preferences(&mut self) {
        if let Err(err) = self.studio_defaults.save(self.vault.root()) {
            self.show_notice(format!("Could not save defaults: {err}"));
        }
    }

    pub fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_dark = !self.is_dark;
        self.studio_defaults.is_dark = self.is_dark;
        self.save_preferences();
        apply_studio_theme(self.is_dark, Some(window), cx);
        cx.notify();
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        if !Ledger::open(&self.vault.ledger_path())
            .is_ok_and(|db| db.set_sidebar_collapsed(self.sidebar_collapsed).is_ok())
        {
            self.show_notice("Could not save the sidebar preference");
        }
    }

    pub fn visible_sidebar_width(&self) -> f32 {
        if self.sidebar_collapsed {
            crate::theme::SIDEBAR_COLLAPSED_WIDTH
        } else {
            self.sidebar_width
        }
    }

    pub fn update_sidebar_width(&mut self, x: f32) {
        self.shell.sidebar_custom = true;
        self.sidebar_width = x.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
    }

    pub fn role_by_id(&self, id: &AgentId) -> Option<&AiRoleContract> {
        self.ai_roles.iter().find(|r| {
            r.id.eq_ignore_ascii_case(id.as_str()) || r.name.eq_ignore_ascii_case(id.as_str())
        })
    }

    pub fn portrait_for(&self, id: &AgentId) -> Option<Arc<RenderImage>> {
        let key = id.as_str().to_ascii_lowercase();
        if let Some(img) = self.portraits.get(&key) {
            return Some(Arc::clone(img));
        }
        if let Some(role) = self.role_by_id(id) {
            if let Some(img) = self.portraits.get(&role.id.to_ascii_lowercase()) {
                return Some(Arc::clone(img));
            }
            if let Some(ref pp) = role.portrait_path
                && let Some(stem) = pp.file_stem().and_then(|s| s.to_str())
                && let Some(img) = self.portraits.get(&stem.to_ascii_lowercase())
            {
                return Some(Arc::clone(img));
            }
            if let Some(img) = self.portraits.get(&role.name.to_ascii_lowercase()) {
                return Some(Arc::clone(img));
            }
        }
        None
    }

    fn refresh_project_media(
        &mut self,
        slug: &ProjectSlug,
        timeline_has_clips: bool,
        media: &ledger_refresh::Media,
    ) {
        self.missing_media
            .retain(|path| !media.paths.contains_key(path));
        self.missing_media.extend(media.missing.iter().cloned());
        // Load `work/storyboard.json` off-thread when no unsaved local storyboard edit is in flight.
        if self.director_storyboard_gen == self.director_last_saved_gen
            || self.hybrid_storyboard.is_none()
        {
            self.jobs.spawn_load_storyboard(
                self.vault.root().to_path_buf(),
                slug.clone(),
                self.director_storyboard_gen,
            );
        }

        if !self.artifacts.is_empty() && self.active_clip_idx >= self.artifacts.len() {
            self.active_clip_idx = 0;
        }
        if let Some(art) = self
            .artifacts
            .get(self.active_clip_idx)
            .or_else(|| self.artifacts.first())
        {
            let need_reload = self.loaded_media_sha != Some(art.sha256);
            if !timeline_has_clips
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&art.ffprobe_json)
                && let Some(dur) = val
                    .pointer("/format/duration")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| s.parse::<f64>().ok())
            {
                self.duration_ms = ((dur * 1000.0).round() as u64).max(1_000);
            }
            if need_reload {
                let target = self.prepared_target(media);
                if let Some((clip_id, media_path, preview_ms)) = target {
                    self.loaded_media_sha = Some(art.sha256);
                    self.queue_stage_frame(slug, &clip_id, media_path.clone(), preview_ms);
                    let cmp_idx = (self.artifacts.len() > 1)
                        .then_some(usize::from(self.active_clip_idx == 0));
                    let prev_path = cmp_idx
                        .and_then(|ci| self.artifacts.get(ci))
                        .and_then(|art| media.paths.get(Path::new(&art.rel_path)))
                        .cloned();
                    let checks_dir = self
                        .vault
                        .project_dir(slug)
                        .join("deliverables")
                        .join("checks");
                    self.jobs.spawn_load_media_assets(
                        slug.clone(),
                        art.sha256,
                        media_path,
                        prev_path,
                        checks_dir,
                        preview_ms,
                    );
                }
            }
        }
    }

    pub fn flush_pending_pkg_inputs_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_pkg_inputs_reset {
            return;
        }
        self.pending_pkg_inputs_reset = false;
        self.pkg_title_a_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.pkg_title_alt_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
    }

    /// Keeps the Studio Direct box with its own project: when the open project changed,
    /// puts the old text aside for that project and brings back the new project's text.
    /// Runs at the start of every frame and right after code that switches projects and
    /// then writes into the box.
    pub fn sync_studio_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.studio_draft_slug == self.selected_slug {
            return;
        }
        let current = self.docked_chat_input.read(cx).value().to_string();
        if let Some(old) = self.studio_draft_slug.take() {
            if current.trim().is_empty() {
                self.studio_drafts.remove(&old);
            } else {
                self.studio_drafts.insert(old, current);
            }
        }
        let next = self
            .selected_slug
            .as_ref()
            .and_then(|s| self.studio_drafts.remove(s))
            .unwrap_or_default();
        self.docked_chat_input
            .update(cx, |st, cx| st.set_value(next, window, cx));
        self.studio_draft_slug = self.selected_slug.clone();
    }

    pub fn select_project(&mut self, slug: &ProjectSlug) {
        self.select_with_details(slug, None);
    }

    fn select_with_details(
        &mut self,
        slug: &ProjectSlug,
        details: Option<ledger_refresh::Project>,
    ) {
        self.cancel_video_open();
        if self.timeline_saver.has_pending() {
            self.flush_timeline_saves();
        }
        if self.timeline_warning.is_none() {
            self.timeline_saver.remove_idle_journal();
        }
        if !self.timeline_blocked
            && let Some(previous) = &self.selected_slug
            && let Some(warning) = self.timeline_warning.take()
        {
            self.unsaved_timelines
                .insert(previous.clone(), (self.timeline_history.clone(), warning));
        }
        self.active_trim = None;
        self.active_slip = None;
        self.stop_playback_streams();
        if self.selected_slug.as_ref() != Some(slug) {
            self.timeline_tag = None;
            self.timeline_scrub_start = None;
        }
        self.selected_slug = Some(slug.clone());
        self.export_modal_open = false;
        crate::views::timeline_view::set_active_timeline_project(Some(slug.as_str()));
        self.inspector_tab = InspectorTab::Chat;
        self.media_bin_drawer_open = false;
        self.active_tool = DrawTool::Select;
        crate::views::timeline_view::update_ui_state(|ui| {
            ui.transcript_panel = false;
            ui.annotating = false;
        });
        if self.new_conv_project.is_none() {
            self.new_conv_project = Some(slug.clone());
        }
        self.playhead_ms = 0;
        self.timeline_scroll_handle
            .set_offset(point(px(0.0), px(0.0)));
        self.timeline_bounds.set(Bounds::default());
        self.timeline_layout_cache.borrow_mut().clear();
        self.duration_ms = 10_000;
        self.range_start_ms = None;
        self.range_end_ms = None;
        self.active_clip_idx = 0;
        self.loaded_media_sha = None;
        self.selected_timeline_clip_id = None;
        self.frame_image = None;
        self.prev_frame_image = None;
        self.waveform_peaks.clear();
        self.transcript_words.clear();
        self.transcript_source = None;
        self.missing_media.clear();
        self.shell.picture_check = None;
        self.visual_qc_summary = None;
        self.qa_first_img = None;
        self.qa_last_img = None;
        self.qa_eyes_img = None;
        self.latest_contact_sheet = None;
        self.overlays.clear();
        self.undone_overlays.clear();
        self.pending_pkg_inputs_reset = true;
        self.export_error = None;
        self.last_stream_error_shown = None;
        self.last_chat_stream_error_shown = None;
        self.fallback_disk_video = None;
        self.stage_overlay_thumbs.clear();
        self.live_agent_stills = self.live_run_media.get(slug).cloned().unwrap_or_default();
        self.selected_live_still_path = None;
        self.user_locked_stage_frame = false;
        self.agent_touched_clips.clear();
        self.steering.chips.clear();
        self.clip_poster = None;
        self.clip_filmstrips.clear();
        self.media_bin_thumbs.clear();
        self.production_view = None;
        self.confirm_stop = None;
        self.production_last_poll = None;
        self.production_thumbs_requested.clear();
        self.production_strip_fold = None;
        self.redo_note_shot = None;
        self.hybrid_storyboard = None;
        self.director_selected_shot_idx = 0;
        self.director_validation = None;
        self.director_assembling = false;
        self.active_director_assembly = None;
        self.director_storyboard_gen = self.director_storyboard_gen.wrapping_add(1);
        self.director_last_saved_gen = self.director_storyboard_gen;
        self.attachment_meta_cache
            .retain(|path, _| path.is_absolute());
        self.attachment_meta_order.retain(|path| path.is_absolute());
        self.apply_open_details(slug, details);
        self.restore_recordings(slug);
        if let Some(pending_assets) = self.pending_live_timeline_assets.remove(slug) {
            for asset in pending_assets {
                self.handle_live_agent_asset_detected(
                    slug,
                    asset.kind,
                    asset.path,
                    asset.duration_ms,
                    asset.preview_image,
                    &asset.label,
                );
            }
        }
        if self.frame_image.is_none()
            && let Some(newest) = self.live_agent_stills.last()
        {
            self.frame_image = Some(Arc::clone(&newest.image));
        }
        if self.active_section == NavSection::Studio {
            self.bind_docked_conversation_for_project(slug);
        }
        self.queue_chat_media_for_loaded_messages();
    }

    fn request_timeline_media(&mut self, slug: &ProjectSlug) {
        let root = self.vault.project_dir(slug);
        let clips = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .filter_map(|clip| {
                let path = root.join(&clip.asset_path);
                path.is_file().then(|| {
                    (
                        clip.clip_id.clone(),
                        path,
                        clip.source_in_ms as f64 / 1000.0,
                        clip.source_out_ms as f64 / 1000.0,
                    )
                })
            })
            .collect();
        self.submit_timeline_media(slug, clips);
    }

    pub fn open_studio_for_project(&mut self, slug: &ProjectSlug, tab: FilmTab) {
        if self.film_tab == FilmTab::Review && tab != FilmTab::Review {
            self.stop_playback_streams();
        }
        self.film_tab = tab;
        self.active_section = NavSection::Studio;
        if self.selected_slug.as_ref() == Some(slug) {
            self.bind_docked_conversation_for_project(slug);
        } else {
            self.select_project(slug);
        }
    }

    /// Returns the project slug linked to `conv_id` either statically in the ledger or
    /// dynamically inferred from files/tool steps touched by its live run.
    pub fn effective_conv_project_slug(&self, conv_id: &ConversationId) -> Option<ProjectSlug> {
        self.conversations
            .iter()
            .find(|c| &c.id == conv_id)
            .and_then(|c| c.project_slug.clone())
            .or_else(|| self.run_detected_project.get(conv_id).cloned())
    }

    /// Returns `true` when the currently active conversation belongs to the open Studio project,
    /// preventing Docked Studio Chat from showing messages from an unrelated film.
    pub fn docked_chat_matches_selected_project(&self) -> bool {
        let Some(ref selected) = self.selected_slug else {
            return self.active_conversation_id.is_some();
        };
        let Some(ref cid) = self.active_conversation_id else {
            return false;
        };
        self.effective_conv_project_slug(cid).as_ref() == Some(selected)
    }

    /// Returns the active streaming run currently editing the open Studio project, if any.
    pub fn active_run_for_selected_project(&self) -> Option<&ActiveChatRun> {
        let selected = self.selected_slug.as_ref()?;
        if let Some(run) = self.active_conv_run()
            && self.effective_conv_project_slug(&run.conv_id).as_ref() == Some(selected)
        {
            return Some(run);
        }
        self.active_runs
            .values()
            .find(|run| self.effective_conv_project_slug(&run.conv_id).as_ref() == Some(selected))
    }

    fn load_messages_for_conv(&mut self, conv_id: &ConversationId) {
        if let Ok(ledger) = Ledger::open(&self.vault.ledger_path())
            && let Ok(mut msgs) = ledger.list_messages(conv_id)
        {
            if let Some(live_msg_id) = self
                .active_run_for_conv(conv_id)
                .map(|r| r.message_id.clone())
            {
                msgs.retain(|m| m.id != live_msg_id);
            }
            self.messages = msgs;
            self.queue_chat_media_for_loaded_messages();
        }
    }

    fn bind_docked_conversation_for_project(&mut self, slug: &ProjectSlug) {
        // 1. Prefer any active running conversation linked to or touching this project.
        let running_for_slug = self
            .active_conv_run()
            .filter(|r| self.effective_conv_project_slug(&r.conv_id).as_ref() == Some(slug))
            .map(|r| r.conv_id.clone())
            .or_else(|| {
                self.active_runs
                    .values()
                    .find(|r| self.effective_conv_project_slug(&r.conv_id).as_ref() == Some(slug))
                    .map(|r| r.conv_id.clone())
            });
        if let Some(cid) = running_for_slug {
            if self.active_conversation_id.as_ref() != Some(&cid) {
                self.active_conversation_id = Some(cid.clone());
                self.load_messages_for_conv(&cid);
            }
            return;
        }

        // 2. Keep active conversation if it already belongs to this project.
        if self.docked_chat_matches_selected_project() {
            return;
        }

        // 3. Otherwise bind the newest non-archived conversation linked to this project.
        if let Some(cid) = self
            .conversations
            .iter()
            .find(|c| {
                !c.archived
                    && (c.project_slug.as_ref() == Some(slug)
                        || self.run_detected_project.get(&c.id) == Some(slug))
            })
            .map(|c| c.id.clone())
        {
            self.active_conversation_id = Some(cid.clone());
            self.load_messages_for_conv(&cid);
        }
    }

    /// Canonical entry into `NavSection::Studio` (used by Sidebar, Topbar, and Command Palette).
    /// Auto-links any active running conversation <-> Studio project so live agent work
    /// immediately appears on Stage, Timeline, and Docked Chat.
    pub fn enter_studio_workbench(&mut self, target_tab: Option<FilmTab>) {
        self.close_all_popovers();
        self.active_section = NavSection::Studio;
        if let Some(tab) = target_tab {
            self.film_tab = tab;
        } else if self.film_tab == FilmTab::Media {
            self.film_tab = FilmTab::Review;
        }

        if self.film_tab != FilmTab::Review {
            self.stop_playback_streams();
        }

        // Prefer the active conversation's running turn, otherwise any active run in `active_runs`.
        let candidate_run: Option<(ConversationId, ProjectSlug)> = self
            .active_conv_run()
            .and_then(|run| {
                self.effective_conv_project_slug(&run.conv_id)
                    .or_else(|| detect_project_slug_from_run(self.vault.root(), run))
                    .map(|slug| (run.conv_id.clone(), slug))
            })
            .or_else(|| {
                let mut runs: Vec<&ActiveChatRun> = self.active_runs.values().collect();
                runs.sort_by_key(|r| std::cmp::Reverse(r.run_id));
                runs.into_iter().find_map(|run| {
                    self.effective_conv_project_slug(&run.conv_id)
                        .or_else(|| detect_project_slug_from_run(self.vault.root(), run))
                        .map(|slug| (run.conv_id.clone(), slug))
                })
            });

        if let Some((run_conv_id, run_slug)) = candidate_run {
            self.run_detected_project
                .entry(run_conv_id.clone())
                .or_insert_with(|| run_slug.clone());
            if !self.projects.iter().any(|p| p.slug == run_slug) {
                self.refresh_from_ledger();
            }
            if self.selected_slug.as_ref() != Some(&run_slug) {
                self.select_project(&run_slug);
            }
            if self.active_conversation_id.as_ref() != Some(&run_conv_id) {
                self.active_conversation_id = Some(run_conv_id.clone());
                self.load_messages_for_conv(&run_conv_id);
            }
            self.sync_active_live_watchers();
            return;
        }

        if let Some(slug) = self.selected_slug.clone() {
            self.bind_docked_conversation_for_project(&slug);
        }
    }

    /// Jumps directly into Studio Edit with the right inspector open to the Hybrid Director panel.
    pub fn open_hybrid_director_panel(&mut self) {
        self.enter_studio_workbench(Some(FilmTab::Review));
        self.inspector_open = true;
        self.inspector_tab = InspectorTab::Director;
    }

    /// Returns the latest on-disk validation report when synced, or a live in-memory
    /// Design Brain anti-slop validation report for instant UI feedback without disk I/O.
    pub fn effective_director_validation(&self) -> Option<StoryboardValidationReport> {
        if let Some(ref rep) = self.director_validation {
            return Some(rep.clone());
        }
        self.hybrid_storyboard
            .as_ref()
            .map(|sb| validate_storyboard_anti_slop(sb, !self.media_bin_assets.is_empty()))
    }

    /// Initializes the 4-beat multi-engine Hybrid Director starter storyboard and persists it off-thread.
    pub fn create_starter_hybrid_storyboard(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select or create a film project first");
            return;
        };
        let title = self
            .projects
            .iter()
            .find(|p| p.slug == slug)
            .map_or_else(|| slug.to_string(), |p| p.title.clone());
        let sb = HybridStoryboard::starter_hybrid_template(&title);
        self.director_selected_shot_idx = 0;
        self.commit_hybrid_storyboard_mutation(slug, sb);
        self.show_notice("Created 4-beat Hybrid Storyboard (work/storyboard.json)");
    }

    fn commit_hybrid_storyboard_mutation(&mut self, slug: ProjectSlug, sb: HybridStoryboard) {
        if sb.shots.is_empty() {
            self.director_selected_shot_idx = 0;
        } else {
            self.director_selected_shot_idx = self
                .director_selected_shot_idx
                .min(sb.shots.len().saturating_sub(1));
        }
        self.director_validation = Some(validate_storyboard_anti_slop(
            &sb,
            !self.media_bin_assets.is_empty(),
        ));
        self.hybrid_storyboard = Some(sb.clone());
        self.director_storyboard_gen = self.director_storyboard_gen.wrapping_add(1);
        self.jobs.spawn_save_storyboard(
            self.vault.root().to_path_buf(),
            slug,
            sb,
            self.director_storyboard_gen,
        );
    }

    /// Applies an in-memory mutation to the currently selected beat and saves off-thread.
    /// Returns early without bumping generation or writing disk if the shot index is out of bounds.
    pub fn mutate_selected_storyboard_shot<F>(&mut self, mutate: F)
    where
        F: FnOnce(&mut StoryboardShot),
    {
        let idx = self.director_selected_shot_idx;
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let Some(mut sb) = self.hybrid_storyboard.clone() else {
            return;
        };
        let Some(shot) = sb.shots.get_mut(idx) else {
            return;
        };
        mutate(shot);
        self.commit_hybrid_storyboard_mutation(slug, sb);
    }

    /// Appends a valid new beat with a unique safe `shot-NN` ID and saves off-thread.
    pub fn add_hybrid_storyboard_shot(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let Some(mut sb) = self.hybrid_storyboard.clone() else {
            return;
        };
        if sb.shots.len() >= vh_core::storyboard::MAX_STORYBOARD_SHOTS {
            self.show_notice(format!(
                "Storyboard reached maximum of {} shots",
                vh_core::storyboard::MAX_STORYBOARD_SHOTS
            ));
            return;
        }
        let mut next_num = sb.shots.len() + 1;
        let shot_id = loop {
            let candidate = format!("shot-{next_num:02}");
            if !sb.shots.iter().any(|s| s.shot_id == candidate) {
                break candidate;
            }
            next_num += 1;
        };
        let beat_num = sb.shots.len() + 1;
        let (engine, carrier, title, optics, justification) = match beat_num % 4 {
            1 => (
                VideoEngineKind::Hybrid,
                VisualCarrierKind::CinemaHeroPlate,
                format!("Beat {beat_num:02}: Directed Cinema Plate"),
                CameraOpticsSpec {
                    camera_body: CameraBody::Film35mm,
                    lens_mm: LensMm::Mm50,
                    aperture: Aperture::F1_4Shallow,
                    camera_motion: CameraMotionPreset::SlowDollyIn,
                    lighting_world: LightingWorld::HighContrastEditorial,
                    mixed_media_pass: MixedMediaPass::FilmGrainHalation,
                },
                "Anchors the beat in directed physical camera optics and real subject scale."
                    .to_owned(),
            ),
            2 => (
                VideoEngineKind::Remotion21st,
                VisualCarrierKind::Real21stUiComponent,
                format!("Beat {beat_num:02}: Real Product UI Focus"),
                CameraOpticsSpec {
                    camera_body: CameraBody::ModernClean,
                    lens_mm: LensMm::Mm35,
                    aperture: Aperture::F2_8Balanced,
                    camera_motion: CameraMotionPreset::LockedTripod,
                    lighting_world: LightingWorld::DarkGraphiteScreen,
                    mixed_media_pass: MixedMediaPass::KineticTypeOverlay,
                },
                "Displays a crisp real product interface component with legible typography."
                    .to_owned(),
            ),
            3 => (
                VideoEngineKind::HuashuArtMotion,
                VisualCarrierKind::MixedMediaCutaway,
                format!("Beat {beat_num:02}: Mixed-Media Cutaway"),
                CameraOpticsSpec {
                    camera_body: CameraBody::Super16mm,
                    lens_mm: LensMm::Mm24,
                    aperture: Aperture::F2_8Balanced,
                    camera_motion: CameraMotionPreset::CrashZoom,
                    lighting_world: LightingWorld::OvercastSoft,
                    mixed_media_pass: MixedMediaPass::RisographInk,
                },
                "Resets visual cadence with a tactile mixed-media cutaway grounded in the story."
                    .to_owned(),
            ),
            _ => (
                VideoEngineKind::HuashuMotion,
                VisualCarrierKind::RealDataGraphic,
                format!("Beat {beat_num:02}: Kinetic Proof Beat"),
                CameraOpticsSpec {
                    camera_body: CameraBody::ModernClean,
                    lens_mm: LensMm::Mm50,
                    aperture: Aperture::F8_0Deep,
                    camera_motion: CameraMotionPreset::WhipPanRight,
                    lighting_world: LightingWorld::DarkGraphiteScreen,
                    mixed_media_pass: MixedMediaPass::None,
                },
                "Presents verified real metrics with decisive GSAP motion timing.".to_owned(),
            ),
        };
        sb.shots.push(StoryboardShot {
            shot_id,
            title,
            duration_ms: 2_500,
            engine,
            carrier,
            carrier_source_path: None,
            optics,
            alpha_overlay_engine: None,
            alpha_overlay_path: None,
            rendered_clip_path: None,
            sfx_cue: None,
            caption_text: None,
            direction: None,
            transition_in: None,
            transition_ms: None,
            design_brain_justification: justification,
        });
        self.director_selected_shot_idx = sb.shots.len().saturating_sub(1);
        self.commit_hybrid_storyboard_mutation(slug, sb);
    }

    /// Removes beat `idx` (refusing to remove the last remaining beat) and saves off-thread.
    pub fn delete_hybrid_storyboard_shot(&mut self, idx: usize) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let Some(mut sb) = self.hybrid_storyboard.clone() else {
            return;
        };
        if sb.shots.len() <= 1 {
            self.show_notice("Storyboard requires at least 1 shot");
            return;
        }
        if idx >= sb.shots.len() {
            return;
        }
        sb.shots.remove(idx);
        if idx < self.director_selected_shot_idx {
            self.director_selected_shot_idx = self.director_selected_shot_idx.saturating_sub(1);
        } else if self.director_selected_shot_idx >= sb.shots.len() {
            self.director_selected_shot_idx = sb.shots.len().saturating_sub(1);
        }
        self.commit_hybrid_storyboard_mutation(slug, sb);
    }

    /// Runs multi-track Hybrid Storyboard assembly off the UI thread.
    pub fn trigger_assemble_storyboard(&mut self) {
        if self.timeline_blocked {
            return;
        }
        if self.director_assembling {
            return;
        }
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        let Some(sb) = self.hybrid_storyboard.clone() else {
            self.show_notice("Create a Hybrid Storyboard first");
            return;
        };
        self.director_assembly_seq = self.director_assembly_seq.wrapping_add(1);
        let assembly_id = self.director_assembly_seq;
        self.active_director_assembly = Some((slug.clone(), assembly_id));
        self.director_assembling = true;
        self.jobs.spawn_assemble_storyboard(
            self.vault.root().to_path_buf(),
            slug,
            sb,
            self.director_storyboard_gen,
            assembly_id,
        );
    }

    /// Toggles Split Studio in Conversation view, auto-linking Studio to the active
    /// conversation's linked or dynamically detected project when opening.
    pub fn toggle_split_studio(&mut self) {
        self.split_studio_open = !self.split_studio_open;
        if !self.split_studio_open {
            return;
        }
        let target_slug = self
            .active_conversation_id
            .as_ref()
            .and_then(|cid| self.effective_conv_project_slug(cid))
            .or_else(|| {
                self.active_conv_run()
                    .and_then(|run| detect_project_slug_from_run(self.vault.root(), run))
            });
        if let Some(slug) = target_slug {
            if let Some(cid) = self.active_conversation_id.clone() {
                self.run_detected_project
                    .entry(cid)
                    .or_insert_with(|| slug.clone());
            }
            if !self.projects.iter().any(|p| p.slug == slug) {
                self.refresh_from_ledger();
            }
            if self.selected_slug.as_ref() != Some(&slug) {
                self.select_project(&slug);
            }
        }
    }

    fn sync_active_live_watchers(&mut self) {
        let mut active_projects: Vec<(ProjectSlug, PathBuf, SystemTime)> = Vec::new();
        let mut seen_slugs: HashSet<ProjectSlug> = HashSet::new();
        for run in self.active_runs.values() {
            let slug_opt = self
                .effective_conv_project_slug(&run.conv_id)
                .or_else(|| detect_project_slug_from_run(self.vault.root(), run));
            if let Some(slug) = slug_opt
                && seen_slugs.insert(slug.clone())
            {
                let dir = self.vault.project_dir(&slug);
                if dir.is_dir() {
                    active_projects.push((slug, dir, run.started_wall_time));
                }
            }
        }
        self.jobs.sync_live_project_watchers(&active_projects);
    }

    pub fn create_new_project(&mut self) {
        let short = ulid::Ulid::new().to_string()[20..].to_ascii_lowercase();
        let _ = self.create_project_titled(&format!("Untitled Film {short}"));
    }

    /// Creates a project with this title, opens it in Studio and returns its slug.
    pub fn create_project_titled(&mut self, title: &str) -> Option<ProjectSlug> {
        let short = ulid::Ulid::new().to_string()[20..].to_ascii_lowercase();
        let slug = ProjectSlug::parse(&format!("film-{short}")).ok()?;
        let mut ledger = Ledger::open(&self.vault.ledger_path()).ok()?;
        let title = title.to_owned();
        if let Ok(proj) = ledger.create_project(
            &slug,
            &title,
            ProjectKind::Hybrid,
            &format!("Projects/Active/{slug}"),
            &ClientRequestId::generate(),
        ) {
            let _ = self.vault.project_obsidian_view(&proj, &[], &[]);
            drop(ledger);
            self.sidebar.generation = self.sidebar.generation.wrapping_add(1);
            self.projects.insert(
                self.projects
                    .iter()
                    .take_while(|v| self.pinned(&v.slug))
                    .count(),
                ProjectSummary {
                    slug: slug.clone(),
                    title: title.clone(),
                    kind: proj.kind,
                    stage: proj.stage,
                    latest_sha256: None,
                    open_annotations: 0,
                    pending_approvals: 0,
                },
            );
            self.open_studio_for_project(&slug, FilmTab::Review);
            self.refresh_from_ledger();
            self.show_notice(format!("Created {title}"));
            self.sidebar.target = Some(slug.clone());
            return Some(slug);
        }
        None
    }

    /// The Projects start box: Enter with text starts a video from that idea.
    pub fn submit_start_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing(AttachmentTarget::Home) {
            return;
        }
        let idea = self.start_input.read(cx).value().trim().to_owned();
        if idea.is_empty() && self.staged_attachments(AttachmentTarget::Home).is_empty() {
            return;
        }
        self.start_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.start_from_idea(&idea);
        cx.notify();
    }

    /// Creates a project named after the idea, opens Studio on the Direct tab and sends the
    /// idea as the project chat's first message, with the defaults from Settings.
    pub fn start_from_idea(&mut self, idea: &str) -> Option<ProjectSlug> {
        let (slug, conv, prompt) = self.prepare_home_turn(idea)?;
        self.queue_and_launch_team_round(&conv, &prompt, idea, None);
        self.scroll_active_chat_to_bottom();
        Some(slug)
    }

    /// `seed_idea_project` for the render test in main.rs.
    #[cfg(test)]
    pub fn seed_idea_project_for_render(
        &mut self,
        idea: &str,
    ) -> Option<(ProjectSlug, vh_ledger::ConversationRecord)> {
        self.seed_idea_project(idea)
    }

    /// The part of `start_from_idea` that launches nothing: the project, its chat with the
    /// idea as first message, and Studio open on the Direct tab.
    #[cfg(test)]
    fn seed_idea_project(
        &mut self,
        idea: &str,
    ) -> Option<(ProjectSlug, vh_ledger::ConversationRecord)> {
        self.prepare_home_turn(idea)
            .map(|(slug, conv, _)| (slug, conv))
    }

    fn prepare_home_turn(
        &mut self,
        idea: &str,
    ) -> Option<(ProjectSlug, vh_ledger::ConversationRecord, String)> {
        let mut staged = self.staged_attachments(AttachmentTarget::Home);
        self.retain_available_attachments(&mut staged);
        if idea.trim().is_empty() && staged.is_empty() {
            self.conv_attachments.remove(&Draft::Home);
            return None;
        }
        let (body, attachments, prompt) = format_user_turn_parts(idea, &staged);
        let title = Self::derive_conv_title(&body);
        let slug = self.create_project_titled(&title)?;
        let lead = self.resolve_studio_lead(None, idea, None);
        let conv = {
            let mut ledger = Ledger::open(&self.vault.ledger_path()).ok()?;
            let conv = ledger
                .create_conversation(NewConversationParams {
                    title: title.clone(),
                    project_slug: Some(slug.clone()),
                    lead_agent_id: lead.clone(),
                    participants: vec![lead],
                    engine: self.studio_defaults.engine,
                    model: Some(self.studio_defaults.model.clone()),
                    reasoning_effort: self.studio_defaults.effort,
                    execution_mode: self.studio_defaults.mode,
                    parent_conversation_id: None,
                })
                .ok()?;
            let message = ledger.append_message(NewMessageParams {
                conversation_id: conv.id.clone(),
                role: MessageRole::User,
                agent_id: None,
                body,
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                duration_ms: 0,
                session_id: None,
                status: MessageStatus::Completed,
                attachments,
            });
            self.messages = vec![message.ok()?];
            self.conv_attachments.remove(&Draft::Home);
            self.conversations.insert(0, conv.clone());
            conv
        };
        self.active_conversation_id = Some(conv.id.clone());
        self.refresh_from_ledger();
        self.inspector_open = true;
        self.inspector_tab = InspectorTab::Chat;
        self.mirror_conversation_to_markdown(&conv.id);
        Some((slug, conv, prompt))
    }

    /// The Projects start box: a dropped recording becomes a new project. The file is copied
    /// into `inputs/` on a worker thread; `RecordingCopied` then puts it on the timeline.
    pub fn start_from_recording(&mut self, src: &Path) -> Option<ProjectSlug> {
        if !is_recording_file(src) {
            self.show_notice("Drop a video or audio recording (mp4, mov, mkv, webm, wav, mp3)");
            return None;
        }
        // Check the file before making a project, so a bad drop leaves nothing behind.
        if !std::fs::symlink_metadata(src).is_ok_and(|m| m.is_file()) {
            self.show_notice("That recording could not be read; drop the file itself");
            return None;
        }
        let title = src.file_stem().map_or_else(
            || "Recording".to_owned(),
            |s| s.to_string_lossy().into_owned(),
        );
        let slug = self.create_project_titled(&title)?;
        self.inspector_open = true;
        self.inspector_tab = InspectorTab::Chat;
        self.jobs.spawn_copy_recording(
            self.vault.project_dir(&slug),
            slug.clone(),
            src.to_path_buf(),
        );
        self.show_notice(format!("Copying {title} into the project..."));
        Some(slug)
    }

    /// Puts a copied recording on the timeline (unless a clip already uses it) and offers
    /// "Transcribe and tighten" in the chat.
    fn handle_recording_copied(
        &mut self,
        slug: &ProjectSlug,
        rel_path: &str,
        duration_ms: Option<u64>,
        is_audio: bool,
    ) {
        let rel_path = rel_path.to_owned();
        let proj_dir = self.vault.project_dir(slug);
        let label = Path::new(&rel_path)
            .file_stem()
            .map_or_else(|| rel_path.clone(), |s| s.to_string_lossy().into_owned());
        let op = if is_audio {
            TimelineOp::AddAudioBed {
                track: AudioTrackClip {
                    track_id: format!(
                        "aud-{}",
                        ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
                    ),
                    asset_path: PathBuf::from(&rel_path),
                    label: label.clone(),
                    start_ms: 0,
                    duration_ms: duration_ms.unwrap_or(5_000).max(500),
                    gain_db: 0.0,
                    duck_under_voice: false,
                    muted: false,
                },
            }
        } else {
            TimelineOp::AddClip {
                asset_path: PathBuf::from(&rel_path),
                label: label.clone(),
                duration_ms: duration_ms.unwrap_or(5_000).max(500),
                insert_at: None,
            }
        };
        let summary = format!("Added recording: {label}");
        if self.selected_slug.as_ref() != Some(slug) {
            if let Some((history, _)) = self.unsaved_timelines.get_mut(slug) {
                if let Err(error) = history.apply_ops("Person", &summary, &[op]) {
                    self.log_timeline_failure(slug, redact_host_paths(&error.to_string()));
                }
                return;
            }
            // Another video is open now (a second drop while this copy ran): put the
            // recording on its own project's saved timeline.
            let title = self
                .projects
                .iter()
                .find(|p| &p.slug == slug)
                .map_or_else(|| slug.to_string(), |p| p.title.clone());
            self.jobs
                .save_recording(slug.clone(), proj_dir, title, rel_path, op);
            return;
        }
        if self.timeline_blocked {
            self.recording_failure(
                slug,
                crate::jobs::RecordingFailure {
                    error: format!("Timeline blocked. Queued recording {rel_path}"),
                    history: None,
                    op,
                },
            );
            return;
        }
        self.recording_offers.insert(slug.clone(), rel_path.clone());
        if self
            .timeline_history
            .apply_ops("Person", &summary, &[op])
            .is_ok()
        {
            self.save_timeline(slug);
            let tl_dur = self.timeline_history.current.timeline.total_duration_ms();
            if tl_dur > 0 {
                self.duration_ms = tl_dur;
            }
            self.refresh_media_bin(slug);
            self.request_timeline_media(slug);
            self.request_stage_frame_for_playhead(slug);
        }
        self.show_notice(format!("{label} is on the timeline"));
    }

    /// The chat's offer for a fresh recording, worded as the message it sends.
    pub fn transcribe_and_tighten_prompt(rel_path: &str) -> String {
        format!(
            "Transcribe {rel_path} and tighten it: cut silences, filler words and retakes, \
             keep the best take of each line, and show the cut on the timeline."
        )
    }

    /// Sends the "Transcribe and tighten" offer as a chat message in Studio.
    pub fn accept_recording_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let Some(rel) = self.recording_offers.remove(&slug) else {
            return;
        };
        if self.selected_slug.as_ref() != Some(&slug) {
            self.open_studio_for_project(&slug, FilmTab::Review);
            self.sync_studio_draft(window, cx);
        }
        let text = Self::transcribe_and_tighten_prompt(&rel);
        self.docked_chat_input
            .update(cx, |st, cx| st.set_value(text, window, cx));
        self.submit_docked_studio_chat(window, cx);
    }

    pub fn start_new_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_video_stop();
        self.chat_audio_stop();
        self.close_all_popovers();
        self.editing_message_id = None;
        self.pending_library_action = None;
        let has_draft = !self.new_conv_input.read(cx).value().trim().is_empty()
            || !self
                .staged_attachments(AttachmentTarget::NewConversation)
                .is_empty();
        if !has_draft {
            self.new_conv_agent = AgentId::new("orchestrator");
            self.new_conv_team.clear();
            self.new_conv_engine = self.studio_defaults.engine;
            self.new_conv_model.clone_from(&self.studio_defaults.model);
            self.new_conv_effort = self.studio_defaults.effort;
            self.new_conv_mode = self.studio_defaults.mode;
        }
        self.active_section = NavSection::NewConversation;
        self.split_studio_open = false;
        let focus = self.new_conv_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn start_chat_with_specialist(
        &mut self,
        agent_id: AgentId,
        prompt: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_library_action = None;
        self.new_conv_agent = agent_id;
        self.active_section = NavSection::NewConversation;
        if let Some(p) = prompt {
            self.new_conv_input.update(cx, |st, cx| {
                st.set_value(p, window, cx);
            });
        }
        let focus = self.new_conv_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn start_chat_with_library_action(
        &mut self,
        agent_id: AgentId,
        action: LibraryChatAction,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_library_action = Some(action);
        self.new_conv_agent = agent_id;
        self.active_section = NavSection::NewConversation;
        self.new_conv_input.update(cx, |st, cx| {
            st.set_value(prompt, window, cx);
        });
        let focus = self.new_conv_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn open_conversation(&mut self, conv_id: &ConversationId, cx: &mut Context<Self>) {
        self.chat_video_stop();
        self.chat_audio_stop();
        self.close_all_popovers();
        self.editing_message_id = None;
        self.pending_library_action = None;

        if let Some(prev_id) = self.active_conversation_id.clone() {
            let prev_draft = self.conv_reply_input.read(cx).value().to_string();
            if prev_draft.is_empty() {
                self.conv_drafts.remove(&prev_id);
            } else {
                self.conv_drafts.insert(prev_id, prev_draft);
            }
        }

        self.active_conversation_id = Some(conv_id.clone());
        self.active_section = NavSection::Conversation;

        let next_draft = self.conv_drafts.get(conv_id).cloned().unwrap_or_default();
        self.pending_draft_restore = Some(next_draft);
        let win = self.app_window;
        let weak_self = cx.weak_entity();
        cx.defer(move |cx| {
            let Some(entity) = weak_self.upgrade() else {
                return;
            };
            let plan = entity.update(cx, |this, _cx| {
                this.pending_draft_restore
                    .take()
                    .map(|draft| (this.conv_reply_input.clone(), draft))
            });
            if let Some((reply_input, draft)) = plan {
                let _ = win.update(cx, |_, window, cx| {
                    reply_input.update(cx, |st, cx| {
                        st.set_value(draft, window, cx);
                    });
                });
            }
        });

        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let _ = ledger.update_conversation_flags(conv_id, None, None, Some(false), None);
            if let Ok(mut msgs) = ledger.list_messages(conv_id) {
                if let Some(live_msg_id) = self
                    .active_run_for_conv(conv_id)
                    .map(|r| r.message_id.clone())
                {
                    msgs.retain(|m| m.id != live_msg_id);
                }
                self.messages = msgs;
            }
            if let Ok(convs) = ledger.list_conversations() {
                self.conversations = convs;
            }
        }
        if let Some(proj) = self
            .conversations
            .iter()
            .find(|c| &c.id == conv_id)
            .and_then(|c| c.project_slug.clone())
            && self.selected_slug.as_ref() != Some(&proj)
        {
            self.select_project(&proj);
        }
        self.queue_chat_media_for_loaded_messages();
        self.scroll_active_chat_to_bottom();
        cx.notify();
    }

    pub fn scroll_active_chat_to_bottom(&self) {
        self.chat_scroll_to_end.set([true, true]);
    }

    /// The list state of a chat surface.
    pub fn chat_list_state(
        &self,
        surface: crate::views::conversation::ChatSurface,
    ) -> Entity<MessageScrollerState> {
        match surface {
            crate::views::conversation::ChatSurface::Full => self.chat_list_full.clone(),
            crate::views::conversation::ChatSurface::Studio => self.chat_list_studio.clone(),
        }
    }

    /// Brings a chat list in line with what it should show. Called while drawing; it only
    /// touches the list when the conversation or the row count changed, so it does not cause
    /// a redraw loop. Rows added to the same chat are appended, keeping the reading place.
    pub fn sync_chat_list(
        &self,
        surface: crate::views::conversation::ChatSurface,
        conv: Option<ConversationId>,
        count: usize,
        cx: &mut App,
    ) {
        let slot = usize::from(surface == crate::views::conversation::ChatSurface::Studio);
        let state = self.chat_list_state(surface);
        let mut keys = self.chat_list_keys.borrow_mut();
        let (prev_conv, prev_count) = keys[slot].clone();
        let mut jump = self.chat_scroll_to_end.get();
        let to_end = std::mem::take(&mut jump[slot]);
        self.chat_scroll_to_end.set(jump);
        if prev_conv != conv || count < prev_count {
            state.update(cx, |st, cx| st.reset(count, cx));
        } else if count > prev_count {
            state.update(cx, |st, cx| {
                st.append(count - prev_count, cx);
            });
        }
        if to_end {
            state.update(cx, MessageScrollerState::scroll_to_end);
        }
        keys[slot] = (conv, count);
    }

    pub fn copy_text_with_feedback(
        &mut self,
        key: impl Into<SharedString>,
        text: String,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied_feedback_seq = self.copied_feedback_seq.wrapping_add(1);
        let seq = self.copied_feedback_seq;
        self.copied_feedback_key = Some((key.into(), seq));
        self.show_notice("Copied to clipboard");
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .copied_feedback_key
                    .as_ref()
                    .is_some_and(|(_, active_seq)| *active_seq == seq)
                {
                    this.copied_feedback_key = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn staged_attachments(&self, target: AttachmentTarget) -> Vec<PathBuf> {
        self.conv_attachments
            .get(&self.draft(target))
            .cloned()
            .unwrap_or_default()
    }

    fn staged_attachments_mut(&mut self, target: AttachmentTarget) -> &mut Vec<PathBuf> {
        self.conv_attachments.entry(self.draft(target)).or_default()
    }

    pub fn attach_paths(&mut self, target: AttachmentTarget, paths: Vec<PathBuf>) {
        self.attach_to_draft(self.draft(target), paths);
    }

    fn attach_to_draft(&mut self, draft: Draft, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut added = Vec::new();
        {
            let list = self.conv_attachments.entry(draft).or_default();
            for path in paths {
                let Some(safe_path) = validate_safe_attachment_path(&path) else {
                    continue;
                };
                if !list.contains(&safe_path) {
                    list.push(safe_path.clone());
                    added.push(safe_path);
                }
            }
        }
        if added.is_empty() {
            return;
        }
        let media_refs: Vec<ChatMediaRef> = added
            .iter()
            .filter_map(|path| {
                let meta = self.cache_attachment_meta(path);
                let kind = match classify_attachment_kind_cached(path, meta) {
                    AttachmentKind::Image => ChatMediaKind::Image,
                    AttachmentKind::Video => ChatMediaKind::Video,
                    AttachmentKind::Audio => ChatMediaKind::Audio,
                    AttachmentKind::Folder | AttachmentKind::File => return None,
                };
                let display_name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                Some(ChatMediaRef {
                    path: path.clone(),
                    kind,
                    display_name,
                })
            })
            .collect();
        if !media_refs.is_empty() {
            self.queue_missing_chat_media_previews(&media_refs);
        }
        let count = added.len();
        if count == 1 {
            self.show_notice("Attached 1 file");
        } else {
            self.show_notice(format!("Attached {count} files"));
        }
    }

    pub fn remove_staged_attachment(&mut self, target: AttachmentTarget, idx: usize) {
        let draft = self.draft(target);
        if let Some(list) = self.conv_attachments.get_mut(&draft)
            && idx < list.len()
        {
            let path = list.remove(idx);
            if list.is_empty() {
                self.conv_attachments.remove(&draft);
            }
            self.prune_unreferenced_attachment_meta(&path);
        }
    }

    fn retain_available_attachments(&mut self, paths: &mut Vec<PathBuf>) {
        let count = paths.len();
        paths.retain(|path| validate_safe_attachment_path(path).is_some());
        if paths.len() != count {
            self.show_notice("Skipped missing or unavailable attachments");
        }
    }

    pub fn take_staged_attachments(&mut self, target: AttachmentTarget) -> Vec<PathBuf> {
        let mut paths = self
            .conv_attachments
            .remove(&self.draft(target))
            .unwrap_or_default();
        self.retain_available_attachments(&mut paths);
        paths
    }

    pub fn prompt_and_attach_paths(&mut self, target: AttachmentTarget, cx: &mut Context<Self>) {
        self.close_all_popovers();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Attach videos, images, audio, or folders".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.attach_paths(target, paths);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn spawn_wayland_clipboard_fallback(
        &self,
        target: AttachmentTarget,
        cx: &mut Context<Self>,
    ) {
        let draft = self.draft(target);
        cx.spawn(async move |this, cx| {
            let payload = cx
                .background_executor()
                .spawn(async move { probe_wayland_clipboard_fallback() })
                .await;
            let Some(payload) = payload else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.draft(target) != draft {
                    return;
                }
                match payload {
                    WaylandClipboardPayload::Paths(paths) if !paths.is_empty() => {
                        this.paste_paths(target, paths, cx);
                    }
                    WaylandClipboardPayload::Image { bytes, ext } => {
                        this.paste_image(target, bytes, ext, cx);
                    }
                    WaylandClipboardPayload::Paths(_) => return,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn focused_chat_attachment_target(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<AttachmentTarget> {
        if self
            .start_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            Some(AttachmentTarget::Home)
        } else if self
            .new_conv_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            Some(AttachmentTarget::NewConversation)
        } else if self
            .conv_reply_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            Some(AttachmentTarget::ActiveConversation)
        } else if self
            .docked_chat_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            Some(AttachmentTarget::DockedChat)
        } else {
            None
        }
    }

    fn intercept_wayland_paste_keystroke(
        &self,
        keystroke: &Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_paste = keystroke.key.eq_ignore_ascii_case("v")
            && (keystroke.modifiers.control || keystroke.modifiers.secondary(cx))
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.shift;
        if !is_paste {
            return false;
        }
        let Some(target) = self.focused_chat_attachment_target(window, cx) else {
            return false;
        };
        if cx.read_from_clipboard().is_some() {
            return false;
        }
        self.spawn_wayland_clipboard_fallback(target, cx);
        true
    }

    pub fn handle_clipboard_paste(
        &mut self,
        item: &ClipboardItem,
        target: AttachmentTarget,
        cx: &mut Context<Self>,
    ) -> bool {
        for entry in item.entries() {
            if let ClipboardEntry::Image(img) = entry {
                let ext = match img.format {
                    ImageFormat::Jpeg => "jpg",
                    ImageFormat::Webp => "webp",
                    ImageFormat::Gif => "gif",
                    ImageFormat::Bmp => "bmp",
                    _ => "png",
                };
                self.paste_image(target, img.bytes.clone(), ext.to_owned(), cx);
                return true;
            }
        }
        for entry in item.entries() {
            if let ClipboardEntry::ExternalPaths(ext_paths) = entry {
                let paths = ext_paths.paths().to_vec();
                if !paths.is_empty() {
                    self.paste_paths(target, paths, cx);
                    return true;
                }
            }
        }
        for entry in item.entries() {
            if let ClipboardEntry::String(s) = entry {
                let paths = parse_clipboard_text_paths(s.text());
                if !paths.is_empty() {
                    self.paste_paths(target, paths, cx);
                    return true;
                }
                if !s.text().trim().is_empty() {
                    return false;
                }
            }
        }
        self.spawn_wayland_clipboard_fallback(target, cx);
        true
    }

    pub fn autocomplete_items(&self) -> Vec<AutocompleteItem> {
        let q = &self.autocomplete_query;
        if self.mention_menu_open {
            let role_items: Vec<AutocompleteItem> = self
                .ai_roles
                .iter()
                .filter(|r| {
                    q.is_empty()
                        || r.id.to_ascii_lowercase().contains(q)
                        || r.name.to_ascii_lowercase().contains(q)
                        || r.role.to_ascii_lowercase().contains(q)
                })
                .map(|r| AutocompleteItem {
                    insert: format!("@{}", r.id),
                    label: r.name.clone(),
                    subtitle: r.role.clone(),
                    is_media: false,
                })
                .collect();

            let media_items: Vec<AutocompleteItem> = self
                .media_bin_assets
                .iter()
                .filter(|asset| {
                    q.is_empty()
                        || asset.rel_path.to_ascii_lowercase().contains(q)
                        || asset.title.to_ascii_lowercase().contains(q)
                        || asset.category.to_ascii_lowercase().contains(q)
                })
                .map(|asset| {
                    let label = Path::new(&asset.rel_path)
                        .file_name()
                        .map_or_else(|| asset.title.clone(), |n| n.to_string_lossy().into_owned());
                    let subtitle = if asset.category.is_empty() {
                        "Media".to_owned()
                    } else {
                        asset.category.clone()
                    };
                    AutocompleteItem {
                        insert: format!("@{}", asset.rel_path),
                        label,
                        subtitle,
                        is_media: true,
                    }
                })
                .collect();

            let mut out = Vec::with_capacity(10);
            if q.is_empty() && !media_items.is_empty() {
                let media_slots = media_items.len().min(3);
                let role_slots = 10usize.saturating_sub(media_slots);
                out.extend(role_items.into_iter().take(role_slots));
                out.extend(media_items.into_iter().take(media_slots));
            } else {
                out.extend(role_items);
                out.extend(media_items);
                out.truncate(10);
            }
            return out;
        }

        if self.slash_menu_open {
            const MAX_SLASH_ITEMS: usize = 24;
            let is_huashu_priority = |name: &str| {
                let lower = name.to_ascii_lowercase();
                lower.starts_with("huashu-")
                    || lower.starts_with("nuwa-")
                    || lower.starts_with("darwin-")
            };

            let mut huashu_skills: Vec<AutocompleteItem> = Vec::new();
            let mut other_skills: Vec<AutocompleteItem> = Vec::new();
            for s in &self.skills {
                let matches = q.is_empty()
                    || s.name.to_ascii_lowercase().contains(q)
                    || s.category.to_ascii_lowercase().contains(q)
                    || s.description.to_ascii_lowercase().contains(q);
                if !matches {
                    continue;
                }
                let item = AutocompleteItem {
                    insert: format!("/{}", s.name),
                    label: s.name.clone(),
                    subtitle: s.category.clone(),
                    is_media: false,
                };
                if is_huashu_priority(&s.name) {
                    huashu_skills.push(item);
                } else {
                    other_skills.push(item);
                }
            }

            let workflow_items: Vec<AutocompleteItem> = self
                .workflows
                .iter()
                .filter(|w| {
                    q.is_empty()
                        || w.id.to_ascii_lowercase().contains(q)
                        || w.title.to_ascii_lowercase().contains(q)
                        || w.description.to_ascii_lowercase().contains(q)
                })
                .map(|w| AutocompleteItem {
                    insert: format!("/{}", w.id),
                    label: w.title.clone(),
                    subtitle: "Workflow".to_owned(),
                    is_media: false,
                })
                .collect();

            let mut out = Vec::with_capacity(MAX_SLASH_ITEMS);
            if q.is_empty() {
                let wf_slots = workflow_items.len().min(6);
                let skill_budget = MAX_SLASH_ITEMS.saturating_sub(wf_slots);
                out.extend(huashu_skills.into_iter().take(skill_budget));
                let remaining_skills = skill_budget.saturating_sub(out.len());
                out.extend(other_skills.into_iter().take(remaining_skills));
                out.extend(workflow_items.into_iter().take(wf_slots));
            } else {
                out.extend(huashu_skills);
                out.extend(other_skills);
                out.extend(workflow_items);
                out.truncate(MAX_SLASH_ITEMS);
            }
            return out;
        }

        Vec::new()
    }

    pub fn update_autocomplete_from_text(&mut self, text: &str) {
        let prev_mention = self.mention_menu_open;
        let prev_slash = self.slash_menu_open;
        let prev_query = self.autocomplete_query.clone();

        let last_token = if text.ends_with(char::is_whitespace) {
            ""
        } else {
            text.split_whitespace().last().unwrap_or("")
        };
        if let Some(q) = last_token.strip_prefix('@') {
            self.mention_menu_open = true;
            self.slash_menu_open = false;
            self.autocomplete_query = q.to_ascii_lowercase();
        } else if let Some(q) = last_token.strip_prefix('/') {
            self.slash_menu_open = true;
            self.mention_menu_open = false;
            self.autocomplete_query = q.to_ascii_lowercase();
        } else {
            self.mention_menu_open = false;
            self.slash_menu_open = false;
            self.autocomplete_query.clear();
        }

        if prev_mention != self.mention_menu_open
            || prev_slash != self.slash_menu_open
            || prev_query != self.autocomplete_query
        {
            self.autocomplete_selected_idx = 0;
        }
    }

    fn intercept_autocomplete_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !(self.mention_menu_open || self.slash_menu_open) || self.command_palette_open {
            return false;
        }
        if keystroke.modifiers.control || keystroke.modifiers.alt || keystroke.modifiers.platform {
            return false;
        }
        match keystroke.key.as_str() {
            "escape" => {
                self.mention_menu_open = false;
                self.slash_menu_open = false;
                self.autocomplete_query.clear();
                self.autocomplete_selected_idx = 0;
                cx.notify();
                true
            }
            "up" if !keystroke.modifiers.shift => {
                let count = self.autocomplete_items().len();
                if count == 0 {
                    return false;
                }
                let cur = self.autocomplete_selected_idx % count;
                self.autocomplete_selected_idx = (cur + count - 1) % count;
                cx.notify();
                true
            }
            "down" if !keystroke.modifiers.shift => {
                let count = self.autocomplete_items().len();
                if count == 0 {
                    return false;
                }
                let cur = self.autocomplete_selected_idx % count;
                self.autocomplete_selected_idx = (cur + 1) % count;
                cx.notify();
                true
            }
            "tab" | "enter" if !keystroke.modifiers.shift => {
                let count = self.autocomplete_items().len();
                if count == 0 {
                    return false;
                }
                let idx = self.autocomplete_selected_idx % count;
                self.accept_autocomplete_item(idx, window, cx)
            }
            _ => false,
        }
    }

    pub fn accept_autocomplete_item(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let items = self.autocomplete_items();
        let Some(item) = items.get(idx).cloned() else {
            return false;
        };

        let (entity, attach_target) = if self
            .new_conv_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            (
                self.new_conv_input.clone(),
                AttachmentTarget::NewConversation,
            )
        } else if self
            .docked_chat_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            (self.docked_chat_input.clone(), AttachmentTarget::DockedChat)
        } else if self
            .conv_reply_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            (
                self.conv_reply_input.clone(),
                AttachmentTarget::ActiveConversation,
            )
        } else {
            match self.active_section {
                NavSection::NewConversation => (
                    self.new_conv_input.clone(),
                    AttachmentTarget::NewConversation,
                ),
                NavSection::Studio => {
                    (self.docked_chat_input.clone(), AttachmentTarget::DockedChat)
                }
                _ => (
                    self.conv_reply_input.clone(),
                    AttachmentTarget::ActiveConversation,
                ),
            }
        };

        self.mention_menu_open = false;
        self.slash_menu_open = false;
        self.autocomplete_query.clear();
        self.autocomplete_selected_idx = 0;

        let current = entity.read(cx).value().to_string();
        let prefix = current
            .rfind(char::is_whitespace)
            .and_then(|ws_idx| {
                let ch_len = current[ws_idx..].chars().next().map_or(1, char::len_utf8);
                current.get(..ws_idx + ch_len)
            })
            .unwrap_or("");
        let updated = format!("{prefix}{} ", item.insert);
        entity.update(cx, |st, cx| {
            st.set_value(updated.clone(), window, cx);
        });
        if attach_target == AttachmentTarget::ActiveConversation
            && let Some(cid) = self.active_conversation_id.clone()
        {
            self.conv_drafts.insert(cid, updated);
        }

        if item.is_media {
            let rel = item.insert.trim_start_matches('@');
            let resolved = self
                .media_bin_assets
                .iter()
                .find(|a| a.rel_path == rel)
                .map(|a| a.abs_path.clone())
                .or_else(|| self.active_project_dir().map(|dir| dir.join(rel)));
            if let Some(path) = resolved
                && std::fs::symlink_metadata(&path).is_ok()
            {
                self.attach_paths(attach_target, vec![path]);
            }
        }

        cx.notify();
        true
    }

    pub fn submit_new_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing(AttachmentTarget::NewConversation) {
            return;
        }
        let raw = self.new_conv_input.read(cx).value().trim().to_owned();
        let mut attachments = self.take_staged_attachments(AttachmentTarget::NewConversation);
        if raw.is_empty() && attachments.is_empty() {
            return;
        }
        self.close_all_popovers();
        self.mention_menu_open = false;
        self.slash_menu_open = false;
        self.autocomplete_query.clear();

        let target_slug = self.new_conv_project.clone();

        let pending_action = self.pending_library_action.take();
        match self.prepare_annotated_frame_plan(target_slug.as_ref(), false) {
            Some(AnnotatedFramePlan::Render {
                project_dir,
                video_path,
                source_ms,
                overlays,
            }) => {
                self.new_conv_input
                    .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                self.show_notice("Capturing annotated playhead frame...");
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let rendered = cx
                        .background_executor()
                        .spawn(async move {
                            render_annotated_playhead_frame_to_cache(
                                &project_dir,
                                &video_path,
                                source_ms,
                                &overlays,
                            )
                        })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        let mut final_attachments = attachments;
                        match rendered {
                            Ok(frame_path) => {
                                if !final_attachments.contains(&frame_path) {
                                    final_attachments.push(frame_path);
                                }
                            }
                            Err(err) => {
                                eprintln!("[vh-app] annotated playhead frame skipped: {err}");
                            }
                        }
                        this.finalize_new_conversation_submit(
                            &raw,
                            final_attachments,
                            target_slug,
                            pending_action.as_ref(),
                        );
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
            Some(AnnotatedFramePlan::Cached(frame_path)) if !attachments.contains(&frame_path) => {
                attachments.push(frame_path);
            }
            Some(AnnotatedFramePlan::Cached(_)) | None => {}
        }

        self.new_conv_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.finalize_new_conversation_submit(
            &raw,
            attachments,
            target_slug,
            pending_action.as_ref(),
        );
        cx.notify();
    }

    fn finalize_new_conversation_submit(
        &mut self,
        raw: &str,
        attachments: Vec<PathBuf>,
        target_slug: Option<ProjectSlug>,
        pending_action: Option<&LibraryChatAction>,
    ) {
        let (bubble_body, changed_files, prompt_turn) = format_user_turn_parts(raw, &attachments);

        // Update EngineRouter recommendation live for the prompt.
        self.latest_recommendation = Some(EngineRouter::recommend(&ProductionIntent {
            prompt_summary: bubble_body.clone(),
            ..Default::default()
        }));

        let title = Self::derive_conv_title(&bubble_body);
        let lead = if self.new_conv_agent.as_str() == "orchestrator"
            && self.new_conv_team.is_empty()
            && pending_action.is_none()
        {
            self.resolve_studio_lead(None, raw, None)
        } else {
            self.new_conv_agent.clone()
        };
        let mut participants = vec![lead.clone()];
        for extra in &self.new_conv_team {
            if !participants.contains(extra) {
                participants.push(extra.clone());
            }
        }

        let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) else {
            *self.staged_attachments_mut(AttachmentTarget::NewConversation) = attachments;
            self.show_notice("Failed to open studio ledger");
            return;
        };
        let Ok(conv) = ledger.create_conversation(NewConversationParams {
            title,
            project_slug: target_slug,
            lead_agent_id: lead,
            participants,
            engine: self.new_conv_engine,
            model: Some(self.new_conv_model.clone()),
            reasoning_effort: self.new_conv_effort,
            execution_mode: self.new_conv_mode,
            parent_conversation_id: None,
        }) else {
            *self.staged_attachments_mut(AttachmentTarget::NewConversation) = attachments;
            self.show_notice("Could not persist new conversation");
            return;
        };

        let message = ledger.append_message(NewMessageParams {
            conversation_id: conv.id.clone(),
            role: MessageRole::User,
            agent_id: None,
            body: bubble_body,
            thinking: Vec::new(),
            tool_steps: Vec::new(),
            changed_files: changed_files.clone(),
            artifact_cards: Vec::new(),
            input_tokens: 0,
            output_tokens: 0,
            duration_ms: 0,
            session_id: None,
            status: MessageStatus::Completed,
            attachments: changed_files,
        });
        self.conversations.insert(0, conv.clone());
        self.messages = message.into_iter().collect();

        drop(ledger);
        self.conv_drafts.remove(&conv.id);
        self.active_conversation_id = Some(conv.id.clone());
        self.active_section = NavSection::Conversation;
        self.refresh_from_ledger();
        self.mirror_conversation_to_markdown(&conv.id);
        self.queue_and_launch_team_round(&conv, &prompt_turn, raw, pending_action);
        self.scroll_active_chat_to_bottom();
    }

    pub fn submit_docked_studio_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_docked_studio_chat_as(Delivery::Steer, window, cx);
    }

    pub fn submit_docked_studio_chat_as(
        &mut self,
        delivery: Delivery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.importing(AttachmentTarget::DockedChat) {
            return;
        }
        let raw = self.docked_chat_input.read(cx).value().trim().to_owned();
        let mut staged = self.staged_attachments(AttachmentTarget::DockedChat);
        self.retain_available_attachments(&mut staged);
        if raw.is_empty() && staged.is_empty() {
            self.conv_attachments.remove(&self.draft(AttachmentTarget::DockedChat));
            return;
        }
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select or create a film project first");
            return;
        };
        self.close_all_popovers();
        self.mention_menu_open = false;
        self.slash_menu_open = false;
        self.autocomplete_query.clear();

        // Reuse active conversation if linked to (or detected for) this film, or find/create one.
        let conv = if let Some(c) = self.docked_conversation().cloned() {
            c
        } else {
            let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) else {
                self.show_notice("Failed to open studio ledger");
                return;
            };
            let proj_title = self
                .projects
                .iter()
                .find(|p| p.slug == slug)
                .map_or_else(|| slug.to_string(), |p| p.title.clone());
            let Ok(created) = ledger.create_conversation(NewConversationParams {
                title: format!("Live Edit: {proj_title}"),
                project_slug: Some(slug.clone()),
                lead_agent_id: self.docked_chat_agent.clone(),
                participants: vec![self.docked_chat_agent.clone()],
                engine: self.new_conv_engine,
                model: Some(self.new_conv_model.clone()),
                reasoning_effort: self.new_conv_effort,
                execution_mode: self.new_conv_mode,
                parent_conversation_id: None,
            }) else {
                self.show_notice("Could not start live edit conversation");
                return;
            };
            created
        };

        if let Some(pick) = self.studio_routes.drafts.remove(&slug) {
            self.studio_routes.picks.insert(conv.id.clone(), pick);
        }
        let manual = self
            .studio_pick(Some(&conv))
            .cloned()
            .or(self.studio_chat_route.take());
        let studio = StudioTurn {
            lead: self.resolve_studio_lead(Some(&conv), &raw, manual.as_ref()),
            manual,
        };
        // Freeze the context before any async frame capture or queued delivery.
        let timeline_tag = self.timeline_tag.take()
            .filter(|tag| self.selected_slug.as_ref() == Some(&tag.project));
        self.conv_attachments.remove(&self.draft(AttachmentTarget::DockedChat));
        let mut attachments = staged;
        let conv_switched = self.active_conversation_id.as_ref() != Some(&conv.id);
        self.active_conversation_id = Some(conv.id.clone());
        self.conv_drafts.remove(&conv.id);
        self.docked_chat_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));

        match self.prepare_annotated_frame_plan(
            conv.project_slug.as_ref().or(self.selected_slug.as_ref()),
            true,
        ) {
            Some(AnnotatedFramePlan::Render {
                project_dir,
                video_path,
                source_ms,
                overlays,
            }) => {
                self.show_notice("Capturing annotated playhead frame...");
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let rendered = cx
                        .background_executor()
                        .spawn(async move {
                            render_annotated_playhead_frame_to_cache(
                                &project_dir,
                                &video_path,
                                source_ms,
                                &overlays,
                            )
                        })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        let mut final_attachments = attachments;
                        match rendered {
                            Ok(frame_path) => {
                                if !final_attachments.contains(&frame_path) {
                                    final_attachments.push(frame_path);
                                }
                            }
                            Err(err) => {
                                eprintln!("[vh-app] annotated playhead frame skipped: {err}");
                            }
                        }
                        this.finalize_docked_studio_chat_submit(
                            &conv,
                            raw,
                            final_attachments,
                            timeline_tag,
                            conv_switched,
                            studio,
                            delivery,
                        );
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
            Some(AnnotatedFramePlan::Cached(frame_path)) if !attachments.contains(&frame_path) => {
                attachments.push(frame_path);
            }
            Some(AnnotatedFramePlan::Cached(_)) | None => {}
        }

        self.finalize_docked_studio_chat_submit(
            &conv,
            raw,
            attachments,
            timeline_tag,
            conv_switched,
            studio,
            delivery,
        );
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_docked_studio_chat_submit(
        &mut self,
        conv: &ConversationRecord,
        raw: String,
        attachments: Vec<PathBuf>,
        timeline_tag: Option<TimelineTag>,
        conv_switched: bool,
        studio: StudioTurn,
        delivery: Delivery,
    ) {
        if self.is_conv_running(&conv.id) {
            if conv_switched {
                self.load_messages_for_conv(&conv.id);
            }
            self.deliver_live(
                conv,
                QueuedChatMessage {
                    studio: Some(studio),
                    body: raw,
                    attachments,
                    timeline_tag,
                },
                delivery,
            );
            return;
        }

        let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) else {
            self.show_notice("Failed to open studio ledger");
            return;
        };

        let (bubble_body, changed_files, mut prompt_turn) = format_user_turn_parts(&raw, &attachments);
        self.append_timeline_context(&mut prompt_turn, timeline_tag.as_ref());

        let params = NewMessageParams {
            conversation_id: conv.id.clone(),
            role: MessageRole::User,
            agent_id: None,
            body: bubble_body,
            thinking: Vec::new(),
            tool_steps: Vec::new(),
            changed_files: changed_files.clone(),
            artifact_cards: Vec::new(),
            input_tokens: 0,
            output_tokens: 0,
            duration_ms: 0,
            session_id: None,
            status: MessageStatus::Completed,
            attachments: changed_files,
        };
        let message = ledger.append_message_with_context(params, Some(&(&studio, &timeline_tag)));
        if conv_switched {
            self.load_messages_for_conv(&conv.id);
        } else {
            self.messages.extend(message);
        }
        if !self.conversations.iter().any(|c| c.id == conv.id) {
            self.conversations.insert(0, conv.clone());
        }

        drop(ledger);
        self.refresh_from_ledger();
        self.mirror_conversation_to_markdown(&conv.id);

        self.pending_library_action = None;
        self.launch_studio_turn(conv, &raw, &prompt_turn, &studio);
        self.scroll_active_chat_to_bottom();
    }

    pub fn submit_conversation_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_conversation_reply_as(Delivery::Steer, window, cx);
    }

    pub fn submit_conversation_reply_as(
        &mut self,
        delivery: Delivery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.importing(AttachmentTarget::ActiveConversation) {
            return;
        }
        let Some(conv_id) = self.active_conversation_id.clone() else {
            return;
        };
        let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id).cloned() else {
            return;
        };
        let raw = self.conv_reply_input.read(cx).value().trim().to_owned();
        let attachments = self.take_staged_attachments(AttachmentTarget::ActiveConversation);
        if raw.is_empty() && attachments.is_empty() {
            return;
        }
        self.close_all_popovers();
        self.mention_menu_open = false;
        self.slash_menu_open = false;
        self.autocomplete_query.clear();
        self.conv_drafts.remove(&conv_id);
        self.conv_reply_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));

        if self.is_conv_running(&conv_id) {
            self.deliver_live(
                &conv,
                QueuedChatMessage {
                    studio: None,
                    body: raw,
                    attachments,
                    timeline_tag: None,
                },
                delivery,
            );
            cx.notify();
            return;
        }

        match self.prepare_annotated_frame_plan(
            conv.project_slug.as_ref().or(self.selected_slug.as_ref()),
            false,
        ) {
            Some(AnnotatedFramePlan::Render {
                project_dir,
                video_path,
                source_ms,
                overlays,
            }) => {
                self.show_notice("Capturing annotated playhead frame...");
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let rendered = cx
                        .background_executor()
                        .spawn(async move {
                            render_annotated_playhead_frame_to_cache(
                                &project_dir,
                                &video_path,
                                source_ms,
                                &overlays,
                            )
                        })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        let mut final_attachments = attachments;
                        match rendered {
                            Ok(frame_path) => {
                                if !final_attachments.contains(&frame_path) {
                                    final_attachments.push(frame_path);
                                }
                            }
                            Err(err) => {
                                eprintln!("[vh-app] annotated playhead frame skipped: {err}");
                            }
                        }
                        this.dispatch_conversation_user_turn(&conv, &raw, &final_attachments, None, None);
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
            Some(AnnotatedFramePlan::Cached(frame_path)) => {
                let mut final_attachments = attachments;
                if !final_attachments.contains(&frame_path) {
                    final_attachments.push(frame_path);
                }
                self.dispatch_conversation_user_turn(&conv, &raw, &final_attachments, None, None);
                cx.notify();
                return;
            }
            None => {}
        }

        self.dispatch_conversation_user_turn(&conv, &raw, &attachments, None, None);
        cx.notify();
    }

    fn append_timeline_context(&self, prompt: &mut String, tag: Option<&TimelineTag>) {
        let Some(tag) = tag else { return };
        let revision = if self.selected_slug.as_ref() == Some(&tag.project)
            && tag.revision == self.timeline_history.current.revision
        {
            "revision"
        } else {
            "old revision"
        };
        let _ = write!(
            prompt,
            "\n\nTimeline time: {} ({revision} {}, project {})",
            tag.label(),
            tag.revision,
            tag.project
        );
    }

    fn dispatch_conversation_user_turn(
        &mut self,
        conv: &ConversationRecord,
        body: &str,
        attachments: &[PathBuf],
        studio: Option<&StudioTurn>,
        timeline_tag: Option<&TimelineTag>,
    ) {
        let mut effective_attachments = attachments.to_vec();
        self.retain_available_attachments(&mut effective_attachments);
        if body.trim().is_empty() && effective_attachments.is_empty() {
            return;
        }
        if let Some(AnnotatedFramePlan::Cached(frame_path)) = self.prepare_annotated_frame_plan(
            conv.project_slug.as_ref().or(self.selected_slug.as_ref()),
            false,
        ) && !effective_attachments.contains(&frame_path)
        {
            effective_attachments.push(frame_path);
        }
        let (bubble_body, changed_files, mut prompt_turn) =
            format_user_turn_parts(body, &effective_attachments);
        self.append_timeline_context(&mut prompt_turn, timeline_tag);

        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let params = NewMessageParams {
                conversation_id: conv.id.clone(),
                role: MessageRole::User,
                agent_id: None,
                body: bubble_body,
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                changed_files: changed_files.clone(),
                artifact_cards: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                duration_ms: 0,
                session_id: None,
                status: MessageStatus::Completed,
                attachments: changed_files,
            };
            let context = studio.map(|turn| (turn, timeline_tag));
            let message = ledger.append_message_with_context(params, context.as_ref());
            if self.active_conversation_id.as_ref() == Some(&conv.id) {
                self.messages.extend(message);
            }
        }
        self.pending_library_action = None;
        self.refresh_from_ledger();
        self.mirror_conversation_to_markdown(&conv.id);
        if let Some(turn) = studio {
            self.launch_studio_turn(conv, body, &prompt_turn, turn);
        } else {
            self.queue_and_launch_team_round(conv, &prompt_turn, body, None);
        }
        self.scroll_active_chat_to_bottom();
    }

    pub fn send_queued_message_now(
        &mut self,
        conv_id: &ConversationId,
        idx: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.confirm_queued_send(conv_id, idx) {
            cx.notify();
            return;
        }
        let item = self
            .queued_messages
            .get_mut(conv_id)
            .and_then(|q| q.remove(idx));
        if self
            .queued_messages
            .get(conv_id)
            .is_some_and(VecDeque::is_empty)
        {
            self.queued_messages.remove(conv_id);
        }
        let Some(queued) = item else {
            return;
        };
        let Some(conv) = self
            .conversations
            .iter()
            .find(|c| &c.id == conv_id)
            .cloned()
        else {
            return;
        };
        self.stop_current_turn(conv_id);
        self.dispatch_conversation_user_turn(
            &conv,
            &queued.body,
            &queued.attachments,
            queued.studio.as_ref(),
            queued.timeline_tag.as_ref(),
        );
        cx.notify();
    }

    /// Sending a queued message while its run is live stops that run, so it takes two clicks:
    /// the first arms it and says what will happen, the second goes ahead. With no live run
    /// the first click sends. Returns whether the send should happen now.
    pub fn confirm_queued_send(&mut self, conv_id: &ConversationId, idx: usize) -> bool {
        if !self.is_conv_running(conv_id) {
            self.queued_stop_armed = None;
            return true;
        }
        let key = (conv_id.clone(), idx);
        if self.queued_stop_armed.as_ref() == Some(&key) {
            self.queued_stop_armed = None;
            return true;
        }
        self.queued_stop_armed = Some(key);
        self.show_notice("Click again to stop the agent and send now.");
        false
    }

    /// A message typed during a live run is queued, and the person gets the run's status at
    /// once, so asking "still working?" never needs a stop.
    fn show_queued_notice(&mut self, conv_id: &ConversationId) {
        let name = self
            .active_run_for_conv(conv_id)
            .map_or("the agent", |run| {
                self.role_by_id(&run.agent_id).map_or_else(
                    || {
                        if run.agent_id.as_str() == "secretary" {
                            "Nova"
                        } else {
                            "the agent"
                        }
                    },
                    |r| r.name.as_str(),
                )
            });
        self.show_notice(format!("Queued. Sends when {name} finishes."));
        self.sidebar.chat = Some(conv_id.clone());
    }

    pub fn cancel_queued_message(&mut self, conv_id: &ConversationId, idx: usize) {
        self.queued_stop_armed = None;
        if let Some(q) = self.queued_messages.get_mut(conv_id) {
            q.remove(idx);
            if q.is_empty() {
                self.queued_messages.remove(conv_id);
            }
        }
    }

    fn launch_studio_turn(
        &mut self,
        conv: &ConversationRecord,
        raw: &str,
        prompt: &str,
        turn: &StudioTurn,
    ) {
        let lead = self.valid_studio_agent(Some(conv), &turn.lead);
        self.studio_routes.last.insert(conv.id.clone(), lead.clone());
        let round = studio_round_conversation(conv.clone(), Some(lead));
        self.queue_and_launch_team_round(&round, prompt, raw, None);
    }

    fn queue_and_launch_team_round(
        &mut self,
        conv: &ConversationRecord,
        user_turn: &str,
        planning_text: &str,
        library_action: Option<&LibraryChatAction>,
    ) {
        let plan = plan_team_turns_for_roles(
            &conv.lead_agent_id,
            &conv.participants,
            planning_text,
            &self.ai_roles,
        );
        let first_agent = plan
            .first()
            .map_or_else(|| conv.lead_agent_id.clone(), |p| p.agent_id.clone());
        let mut queue = VecDeque::new();
        for step in plan.into_iter().skip(1) {
            queue.push_back(step.agent_id);
        }
        let coordinator = matches!(
            first_agent.as_str(),
            "orchestrator" | "atlas" | "secretary" | "nova"
        );
        if coordinator && queue.is_empty() && !planning_text.contains('@') {
            let (_, areas) = crate::studio_route::StudioRoute::areas(&self.ai_roles, planning_text);
            if areas.len() > 1 {
                queue.extend(
                    areas
                        .into_iter()
                        .take(vh_runtime::MAX_AUTO_SUMMONS_PER_ROUND),
                );
            }
        }
        let parallel = coordinator && !queue.is_empty();
        self.rounds.remove(&conv.id);
        if parallel {
            let names = queue
                .iter()
                .map(|a| a.as_str().to_owned())
                .collect::<Vec<_>>();
            self.rounds.insert(
                conv.id.clone(),
                vh_runtime::protocol::RoundBarrier::new(
                    &conv.id.to_string(),
                    first_agent.as_str(),
                    user_turn,
                    &names,
                ),
            );
        }
        let slots = Self::helper_limit().saturating_sub(self.steering.helpers.len());
        let helpers = if parallel {
            queue.drain(..slots.min(queue.len())).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        if queue.is_empty() {
            self.pending_team_queues.remove(&conv.id);
        } else {
            self.pending_team_queues.insert(conv.id.clone(), queue);
        }
        let lead_name = self.role_by_id(&first_agent).map_or_else(
            || first_agent.as_str().to_owned(),
            |r| format!("{} ({})", r.name, r.role),
        );
        self.last_round_lead_name.clone_from(&lead_name);
        self.last_round_lead_body.clear();
        let initial = if parallel {
            format!(
                "Plan only. Specialists are working independently. Wait for their reports before executing. Do not delegate.\n{user_turn}"
            )
        } else {
            user_turn.to_owned()
        };
        self.conv_round_leads.insert(
            conv.id.clone(),
            (
                lead_name,
                if !parallel && self.pending_team_queues.contains_key(&conv.id) {
                    format!("Original request: {user_turn}\n")
                } else {
                    String::new()
                },
            ),
        );
        self.launch_native_chat_run_for_agent(conv, &first_agent, &initial, None, library_action);
        if self.is_conv_running(&conv.id) {
            if parallel && self.pending_team_queues.contains_key(&conv.id) {
                self.steering.waiting.insert(conv.id.clone());
            }
            for helper in helpers {
                self.launch_specialist(conv, &helper, None);
            }
        } else {
            self.rounds.remove(&conv.id);
            self.pending_team_queues.remove(&conv.id);
        }
    }

    fn launch_specialist(
        &mut self,
        conv: &ConversationRecord,
        agent: &AgentId,
        retry: Option<String>,
    ) {
        let prompt = retry.unwrap_or_else(|| self.rounds[&conv.id].brief(agent.as_str()));
        let mut scoped = conv.clone();
        scoped.execution_mode = vh_core::ExecutionMode::ReadOnly;
        self.steering.spawn_error = None;
        self.launch_agent(&scoped, agent, &prompt, None, None, true);
        if let Some(error) = self.steering.spawn_error.take()
            && let Some(retry) = self.rounds.get_mut(&conv.id).unwrap().finish(
                agent.as_str(),
                vh_runtime::protocol::TaskStatus::FailedRetryable,
                &error,
            )
        {
            self.launch_specialist(conv, agent, Some(retry));
        }
    }

    pub fn delegate_reply_to_background(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conv_id) = self.active_conversation_id.clone() else {
            return;
        };
        let raw = self.conv_reply_input.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            self.show_notice("Write a specialist brief in the reply box first");
            return;
        }
        let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id).cloned() else {
            return;
        };
        let Some(slug) = conv
            .project_slug
            .clone()
            .or_else(|| self.selected_slug.clone())
        else {
            self.show_notice("Select or link a film project before delegating a background brief");
            return;
        };
        let role = self.role_by_id(&conv.lead_agent_id);
        let role_label = role.map_or_else(
            || "Studio Specialist".to_owned(),
            |r| format!("{} ({})", r.name, r.role),
        );
        let agent_slug = conv.lead_agent_id.as_str().to_owned();
        let agent_md_path = role.map_or_else(
            || {
                self.vault
                    .root()
                    .join("AI Team")
                    .join("Agents")
                    .join(&agent_slug)
                    .join("AGENT.md")
            },
            |r| r.path.clone(),
        );
        let skill_uris: Vec<String> =
            role.map_or_default(|r| r.skills.iter().map(|s| format_skill_uri(s)).collect());
        self.conv_reply_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        let link = vh_runtime::protocol::LinkedWorker::default();
        self.steering
            .workers
            .entry(conv_id)
            .or_default()
            .push(link.clone());
        self.jobs.spawn_delegate_background_worker(
            self.vault.clone(),
            slug,
            self.worker_pool.clone(),
            conv.engine,
            agent_slug,
            role_label,
            agent_md_path,
            skill_uris,
            raw,
            link,
        );
        cx.notify();
    }

    pub fn active_run_for_conv(&self, conv_id: &ConversationId) -> Option<&ActiveChatRun> {
        self.conv_active_run
            .get(conv_id)
            .and_then(|run_id| self.active_runs.get(run_id))
            .or_else(|| {
                self.active_runs
                    .values()
                    .find(|run| &run.conv_id == conv_id)
            })
    }

    pub fn is_conv_running(&self, conv_id: &ConversationId) -> bool {
        self.steering.waiting.contains(conv_id) || self.active_run_for_conv(conv_id).is_some()
    }

    pub fn active_conv_run(&self) -> Option<&ActiveChatRun> {
        self.active_conversation_id
            .as_ref()
            .and_then(|cid| self.active_run_for_conv(cid))
    }

    pub(crate) fn select_chat_model(
        &mut self,
        cid: &ConversationId,
        choice: &crate::defaults::StudioDefaults,
    ) {
        if self.active_run_for_conv(cid).is_some() {
            self.show_notice("Change models after this response finishes");
            return;
        }
        let Some(conv) = self.conversations.iter_mut().find(|c| &c.id == cid) else {
            return;
        };
        let changed = conv.engine != choice.engine;
        let result = persist_engine_switch(
            &self.vault.ledger_path(),
            cid,
            choice.engine,
            Some(&choice.model),
            choice.effort,
            conv.execution_mode,
            changed,
        );
        if result.is_err() {
            self.show_notice("Could not save this model");
            return;
        }
        conv.engine = choice.engine;
        conv.model = Some(choice.model.clone());
        conv.reasoning_effort = choice.effort;
    }

    pub fn begin_edit_message(
        &mut self,
        message_id: MessageId,
        initial_body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_message_id = Some(message_id);
        self.edit_message_input
            .update(cx, |st, cx| st.set_value(initial_body, window, cx));
        let focus = self.edit_message_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn cancel_edit_message(&mut self) {
        self.editing_message_id = None;
    }

    pub fn commit_edit_and_rerun(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let edited = self.edit_message_input.read(cx).value().trim().to_owned();
        let (Some(msg_id), Some(conv_id)) = (
            self.editing_message_id.clone(),
            self.active_conversation_id.clone(),
        ) else {
            self.cancel_edit_message();
            cx.notify();
            return;
        };
        if edited.is_empty() {
            self.cancel_edit_message();
            cx.notify();
            return;
        }
        let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id).cloned() else {
            self.cancel_edit_message();
            cx.notify();
            return;
        };

        self.stop_run_for_conv(&conv_id);
        self.queued_messages.remove(&conv_id);

        let attachments: Vec<PathBuf> = self
            .messages
            .iter()
            .find(|m| m.id == msg_id)
            .map(|m| {
                let raw_list = if m.attachments.is_empty() {
                    &m.changed_files
                } else {
                    &m.attachments
                };
                raw_list.iter().map(PathBuf::from).collect()
            })
            .unwrap_or_default();

        let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) else {
            self.show_notice("Failed to open studio ledger");
            cx.notify();
            return;
        };
        let saved = ledger
            .message_context::<(StudioTurn, Option<TimelineTag>)>(&msg_id)
            .unwrap_or_default();
        let studio = if let Some((turn, _)) = &saved {
            Some(StudioTurn {
                lead: self.resolve_studio_lead(Some(&conv), &edited, turn.manual.as_ref()),
                manual: turn.manual.clone(),
            })
        } else if self.active_section == NavSection::Studio {
            Some(StudioTurn {
                lead: self.studio_lead(Some(&conv), &edited, None),
                manual: self.studio_pick(Some(&conv)).cloned(),
            })
        } else {
            None
        };
        let tag = saved.and_then(|(_, tag)| tag);
        match ledger.truncate_messages_from(&conv_id, &msg_id) {
            Ok(0) => {
                self.show_notice("Could not locate message to edit");
                cx.notify();
                return;
            }
            Ok(_) => {}
            Err(err) => {
                self.show_notice(format!("Could not edit message: {err}"));
                cx.notify();
                return;
            }
        }
        let _ = ledger.clear_conversation_sessions(&conv_id, None);
        drop(ledger);

        self.editing_message_id = None;
        let focus = self.conv_reply_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);

        self.dispatch_conversation_user_turn(
            &conv,
            &edited,
            &attachments,
            studio.as_ref(),
            tag.as_ref(),
        );
        self.mirror_conversation_to_markdown(&conv_id);
        cx.notify();
    }

    #[allow(clippy::needless_pass_by_value)]
    pub fn regenerate_assistant_message(&mut self, message_id: MessageId, cx: &mut Context<Self>) {
        let Some(conv_id) = self.active_conversation_id.clone() else {
            return;
        };
        let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id).cloned() else {
            return;
        };

        self.stop_run_for_conv(&conv_id);

        let Some(target_idx) = self.messages.iter().position(|m| m.id == message_id) else {
            self.show_notice("Could not locate message to regenerate");
            cx.notify();
            return;
        };

        let target_agent = self.messages[target_idx]
            .agent_id
            .clone()
            .unwrap_or_else(|| conv.lead_agent_id.clone());

        let Some(preceding_user) = self.messages[..target_idx]
            .iter()
            .rev()
            .find(|m| m.role == MessageRole::User)
            .cloned()
        else {
            self.show_notice("No preceding user prompt found to regenerate");
            cx.notify();
            return;
        };

        let mut attachments: Vec<PathBuf> = {
            let raw_list = if preceding_user.attachments.is_empty() {
                &preceding_user.changed_files
            } else {
                &preceding_user.attachments
            };
            raw_list.iter().map(PathBuf::from).collect()
        };
        self.retain_available_attachments(&mut attachments);
        let (_, _, mut prompt_turn) = format_user_turn_parts(&preceding_user.body, &attachments);
        let target_agent = self.valid_studio_agent(Some(&conv), &target_agent);

        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            if let Ok(Some((_, tag))) = ledger
                .message_context::<(StudioTurn, Option<TimelineTag>)>(&preceding_user.id)
            {
                self.append_timeline_context(&mut prompt_turn, tag.as_ref());
            }
            let _ = ledger.truncate_messages_from(&conv_id, &message_id);
            let _ = ledger.clear_conversation_sessions(&conv_id, None);
        }

        self.refresh_from_ledger();
        self.mirror_conversation_to_markdown(&conv_id);
        self.launch_native_chat_run_for_agent(&conv, &target_agent, &prompt_turn, None, None);
        self.show_notice("Regenerating response");
        self.scroll_active_chat_to_bottom();
        cx.notify();
    }

    pub fn retry_interrupted_or_failed_message(
        &mut self,
        message_id: MessageId,
        cx: &mut Context<Self>,
    ) {
        self.regenerate_assistant_message(message_id, cx);
    }

    #[allow(clippy::needless_pass_by_value)]
    pub fn fork_conversation_from_message(
        &mut self,
        message_id: MessageId,
        cx: &mut Context<Self>,
    ) {
        let Some(conv_id) = self.active_conversation_id.clone() else {
            return;
        };
        let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) else {
            self.show_notice("Failed to open studio ledger");
            return;
        };
        match ledger.fork_conversation_up_to(&conv_id, &message_id, None) {
            Ok(forked) => {
                drop(ledger);
                self.conversations.insert(0, forked.clone());
                self.refresh_from_ledger();
                self.mirror_conversation_to_markdown(&forked.id);
                self.open_conversation(&forked.id, cx);
                self.show_notice(format!("Forked conversation: {}", forked.title));
            }
            Err(err) => {
                self.show_notice(format!("Could not fork conversation: {err}"));
                cx.notify();
            }
        }
    }

    pub fn toggle_thinking_disclosure(&mut self, key: String) {
        if !self.expanded_thinking.remove(&key) {
            self.expanded_thinking.insert(key);
        }
    }

    pub fn derive_conv_title(raw: &str) -> String {
        derive_conv_title(raw)
    }

    fn mirror_conversation_to_markdown(&self, conv_id: &ConversationId) {
        mirror_conversation_to_markdown_file(
            self.vault.root(),
            &self.vault.ledger_path(),
            conv_id,
            self.is_conv_running(conv_id),
        );
    }

    fn launch_native_chat_run_for_agent(
        &mut self,
        conv: &ConversationRecord,
        agent_id: &AgentId,
        user_turn: &str,
        resume_session_id: Option<String>,
        pending_library_action: Option<&LibraryChatAction>,
    ) {
        self.launch_agent(
            conv,
            agent_id,
            user_turn,
            resume_session_id,
            pending_library_action,
            false,
        );
    }

    fn launch_agent(
        &mut self,
        conv: &ConversationRecord,
        agent_id: &AgentId,
        user_turn: &str,
        resume_session_id: Option<String>,
        pending_library_action: Option<&LibraryChatAction>,
        helper: bool,
    ) {
        // Only stop a prior run in THIS conversation; never cancel runs in other conversations.
        if !helper && self.conv_active_run.contains_key(&conv.id) {
            self.stop_run_for_conv(&conv.id);
        }

        let ledger_path = self.vault.ledger_path();
        let round = self.rounds.get(&conv.id);
        let synthesis = round.is_some_and(|r| r.synthesizing);
        let planning = !helper && round.is_some() && !synthesis;
        // A resumed provider session retains its original permissions and prompt.
        let isolate =
            helper || (round.is_some() && conv.execution_mode != vh_core::ExecutionMode::ReadOnly);
        let execution_mode = if planning {
            vh_core::ExecutionMode::ReadOnly
        } else {
            conv.execution_mode
        };
        let stored_session = Ledger::open(&ledger_path).ok().and_then(|ledger| {
            ledger
                .get_conversation_session(&conv.id, agent_id, conv.engine)
                .ok()
                .flatten()
        });
        let effective_session_id = if isolate {
            None
        } else {
            stored_session.or(resume_session_id)
        };

        let conversation_history: Vec<HistoryTurn> = if effective_session_id.is_none() {
            Ledger::open(&ledger_path)
                .ok()
                .and_then(|ledger| ledger.list_messages(&conv.id).ok())
                .map(|mut msgs| {
                    if msgs.last().is_some_and(|m| m.role == MessageRole::User) {
                        msgs.pop();
                    }
                    msgs.into_iter()
                        .filter(|m| !m.body.trim().is_empty())
                        .map(|m| HistoryTurn {
                            role: m.role.as_str().to_owned(),
                            agent: m.agent_id.map(|a| a.as_str().to_owned()),
                            content: m.body,
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let role = self.role_by_id(agent_id);
        let role_name = role.map_or_else(
            || "Nova (Secretary)".to_owned(),
            |r| format!("{} ({})", r.name, r.role),
        );
        let role_contract = role.map_or_else(
            || "Lead Clipnic studio specialist.".to_owned(),
            |r| r.markdown.clone(),
        );
        let role_contract = crate::prompt_context::clamp_role_contract(&role_contract);
        let effective_slug = conv.project_slug.as_ref().or(self.selected_slug.as_ref());
        let project_dir = effective_slug.map(|slug| self.vault.project_dir(slug));
        let timeline_matches =
            effective_slug.is_some() && self.selected_slug.as_ref() == effective_slug;

        let (
            playhead_ms,
            total_duration_ms,
            timeline_revision,
            video_clip_count,
            overlay_count,
            selected_clip_id,
            range_start_ms,
            range_end_ms,
            clips,
            annotations,
            drawn_overlays,
            transcript_excerpt,
        ) = if timeline_matches {
            let tl = &self.timeline_history.current.timeline;
            let clips = tl
                .video_clips
                .iter()
                .enumerate()
                .map(|(idx, clip)| ClipPromptEntry {
                    clip_id: clip.clip_id.clone(),
                    label: clip.label.clone(),
                    timeline_start_ms: tl.clip_start_ms(idx),
                    source_in_ms: clip.source_in_ms,
                    source_out_ms: clip.source_out_ms,
                    speed: clip.speed,
                    muted: clip.muted,
                })
                .collect();
            let annotations = self
                .annotations
                .iter()
                .map(|ann| {
                    let kind = match ann.status {
                        AnnotationStatus::Open => "open",
                        AnnotationStatus::Dispatched => "dispatched",
                        AnnotationStatus::Fixed => "fixed",
                        AnnotationStatus::Verified => "verified",
                        _ => "frame",
                    };
                    AnnotationPromptEntry {
                        timestamp_ms: ann.frame_ms,
                        kind: kind.to_owned(),
                        x_norm: ann.x_norm,
                        y_norm: ann.y_norm,
                        note: ann.note.clone(),
                    }
                })
                .collect();
            let drawn_overlays = self
                .overlays
                .iter()
                .enumerate()
                .filter(|(_, ov)| ov.tool != DrawTool::Select)
                .map(|(idx, ov)| DrawnOverlayPromptEntry {
                    id: format!("ov-{}", idx + 1),
                    kind: ov.tool.label().to_owned(),
                    timestamp_ms: ov.frame_ms,
                    x1: ov.start_x,
                    y1: ov.start_y,
                    x2: ov.end_x,
                    y2: ov.end_y,
                    color: ov.color,
                    label: None,
                })
                .collect();
            (
                self.playhead_ms,
                tl.total_duration_ms(),
                self.timeline_history.current.revision,
                tl.video_clips.len(),
                tl.overlays.len(),
                self.selected_timeline_clip_id.clone(),
                self.range_start_ms,
                self.range_end_ms,
                clips,
                annotations,
                drawn_overlays,
                build_transcript_excerpt(&self.transcript_words),
            )
        } else {
            (
                0,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                None,
            )
        };

        let video_md_excerpt = project_dir.as_deref().and_then(read_bounded_video_md);
        let snapshot = LiveStudioSnapshot {
            stable_studio_context: self.vault.fixed_context_summary(),
            role_contract_bytes: role_contract.len(),
            project_slug: effective_slug.map(ToString::to_string),
            project_dir,
            playhead_ms,
            total_duration_ms,
            timeline_revision,
            video_clip_count,
            overlay_count,
            selected_clip_id,
            range_start_ms,
            range_end_ms,
            clips,
            annotations,
            drawn_overlays,
            transcript_excerpt,
            video_md_excerpt,
        };
        let ledger_opt = Ledger::open(&ledger_path).ok();
        let vh_bin = resolve_sibling_vh_bin();
        let sock = vh_mcp::socket_path_for_vault(self.vault.root());
        let params = PrepareChatTurnParams {
            vault_root: self.vault.root(),
            vh_bin: &vh_bin,
            socket_path: Some(&sock),
            project_slug: effective_slug.map(ProjectSlug::as_str),
            engine: conv.engine,
            role,
            raw_user_text: if helper || synthesis { "" } else { user_turn },
            library_action: pending_library_action,
            settings: &self.chat_routing_settings,
        };
        #[cfg(test)]
        let route_input = params.raw_user_text.to_owned();
        let mut prepared = prepare_chat_turn(ledger_opt.as_ref(), &snapshot, &params);
        // Keep protocol payloads intact, outside the skill and route scanners.
        if helper || synthesis {
            user_turn.clone_into(&mut prepared.effective_user_turn);
        }

        let built = build_prompt_for_prepared_turn(
            &PromptInput {
                engine: conv.engine,
                stable_studio_context: prepared.prompt_parts.stable_studio_context.clone(),
                project_context: prepared.prompt_parts.project_context.clone(),
                live_state_block: prepared.prompt_parts.live_state_block.clone(),
                role_name,
                role_contract,
                execution_mode,
                untrusted_blocks: prepared.prompt_parts.untrusted_blocks.clone(),
                conversation_history,
                user_turn: prepared.effective_user_turn.clone(),
            },
            &prepared,
        );

        let workdir = conv.project_slug.as_ref().map_or_else(
            || self.vault.root().to_path_buf(),
            |s| self.vault.project_dir(s),
        );
        let mut req = attach_routing_to_run_request(
            RunRequest::from_built_prompt(
                conv.engine,
                execution_mode,
                workdir,
                &built,
                conv.model.clone(),
                conv.reasoning_effort,
                effective_session_id.clone(),
            ),
            &prepared,
        );

        if helper {
            let key = "CLIPNIC_TIMELINE_HELPER".to_owned();
            req.studio_env
                .insert(key.clone(), agent_id.as_str().to_owned());
            if let Some(server) = &mut req.mcp_server_cmd {
                server.env.insert(key, agent_id.as_str().to_owned());
            }
        }

        #[cfg(test)]
        if let Some(requests) = &mut self.capture_requests {
            self.route_inputs.push(route_input);
            requests.push(req);
            return;
        }

        let run_id = self.next_run_id;
        self.next_run_id = self.next_run_id.wrapping_add(1).max(1);
        let run_id_str = run_id.to_string();
        let skill_tag = prepared
            .resolved_skill
            .as_ref()
            .map_or("none", |s| s.uri.as_str());
        let route_count = prepared
            .recommended_routes_block
            .as_deref()
            .map_or(0, |b| b.lines().count());
        let start_summary = format!(
            "conv={} agent={} mode={} skill={} routes={} turn={}",
            conv.id.as_str(),
            agent_id.as_str(),
            execution_mode.as_str(),
            skill_tag,
            route_count,
            derive_conv_title(&prepared.effective_user_turn)
        );
        let _ = self.diagnostics.log_run_start(
            &run_id_str,
            conv.engine.as_str(),
            conv.model.as_deref(),
            &start_summary,
        );

        #[cfg(test)]
        if let Some(requests) = &mut self.captured_requests {
            requests.push(req);
            return;
        }
        let spawn = || self.engine_runner.spawn_chat(&req);
        #[cfg(test)]
        let spawn = || {
            if self.mock_chat_engine {
                Ok(wave0_5_tests::make_mock_handle().0)
            } else {
                spawn()
            }
        };
        match spawn() {
            Ok(handle) => {
                let message_id = MessageId::generate();
                let now = Instant::now();

                if let Ok(mut ledger) = Ledger::open(&ledger_path) {
                    let _ = ledger.upsert_streaming_message(
                        &message_id,
                        NewMessageParams {
                            conversation_id: conv.id.clone(),
                            role: MessageRole::Assistant,
                            agent_id: Some(agent_id.clone()),
                            body: String::new(),
                            thinking: Vec::new(),
                            tool_steps: Vec::new(),
                            changed_files: Vec::new(),
                            artifact_cards: Vec::new(),
                            input_tokens: 0,
                            output_tokens: 0,
                            duration_ms: 0,
                            session_id: effective_session_id.clone(),
                            status: MessageStatus::Streaming,
                            attachments: Vec::new(),
                        },
                    );
                }

                let active_run = ActiveChatRun {
                    run_id,
                    conv_id: conv.id.clone(),
                    agent_id: agent_id.clone(),
                    engine: conv.engine,
                    message_id,
                    handle,
                    started_at: now,
                    started_wall_time: SystemTime::now(),
                    streamed_text: String::new(),
                    thinking: Vec::new(),
                    tool_steps: Vec::new(),
                    step_call_ids: Vec::new(),
                    changed_files: Vec::new(),
                    artifact_cards: Vec::new(),
                    live_media_refs: Vec::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    model: conv.model.clone(),
                    session_id: effective_session_id,
                    discard_session: helper || (isolate && planning),
                    last_checkpoint_at: now,
                    active_tool_label: None,
                    last_output_at: now,
                };
                self.active_runs.insert(run_id, active_run);
                if helper {
                    self.steering.helpers.insert(run_id);
                } else {
                    self.conv_active_run.insert(conv.id.clone(), run_id);
                }
                self.sync_active_live_watchers();
            }
            Err(err) => {
                let err_msg = format!(
                    "Engine runtime error ({}): {err}",
                    conv.engine.short_label()
                );
                if helper {
                    self.steering.spawn_error = Some(err_msg.clone());
                }
                let _ = self.diagnostics.log_run_error(
                    &run_id_str,
                    conv.engine.as_str(),
                    conv.model.as_deref(),
                    effective_session_id.as_deref(),
                    &err_msg,
                    None,
                );
                if let Ok(mut ledger) = Ledger::open(&ledger_path) {
                    let result = ledger.append_message(NewMessageParams {
                        conversation_id: conv.id.clone(),
                        role: MessageRole::Assistant,
                        agent_id: Some(agent_id.clone()),
                        body: err_msg,
                        thinking: Vec::new(),
                        tool_steps: Vec::new(),
                        changed_files: Vec::new(),
                        artifact_cards: Vec::new(),
                        input_tokens: 0,
                        output_tokens: 0,
                        duration_ms: 0,
                        session_id: None,
                        status: MessageStatus::Failed,
                        attachments: Vec::new(),
                    });
                    if helper && let Ok(message) = result {
                        self.steering.failures.insert(message.id);
                    }
                }
                self.refresh_from_ledger();
                self.mirror_conversation_to_markdown(&conv.id);
            }
        }
    }

    pub fn stop_run_for_conv(&mut self, conv_id: &ConversationId) {
        self.queued_messages.remove(conv_id);
        self.stop_current_turn(conv_id);
    }

    fn stop_current_turn(&mut self, conv_id: &ConversationId) {
        self.steering.waiting.remove(conv_id);
        self.steering.abandon_pending(conv_id);
        for worker in self.steering.workers.remove(conv_id).unwrap_or_default() {
            worker.cancel();
        }
        self.steering.productions.retain(|slug, owner| {
            if owner != conv_id {
                return true;
            }
            if self.production_starting.contains(slug) {
                self.steering.cancelled_starts.insert(slug.clone());
            } else if let Some(handle) = self.production_handles.get(slug) {
                handle.cancel();
            }
            false
        });
        self.rounds.remove(conv_id);
        self.steering.helpers.retain(|id| {
            self.active_runs.get(id).is_some_and(|r| &r.conv_id != conv_id)
        });
        self.steering.open.retain(|id| self.steering.helpers.contains(id));
        let stopped = stop_run_in_pool(
            &mut self.active_runs,
            &mut self.conv_active_run,
            &mut self.pending_team_queues,
            &self.vault.ledger_path(),
            &self.diagnostics,
            conv_id,
        );
        self.conv_round_leads.remove(conv_id);
        self.sync_active_live_watchers();
        if stopped {
            self.refresh_from_ledger();
            self.mirror_conversation_to_markdown(conv_id);
            self.show_notice("Stopped active agent run");
        }
    }

    fn cancel_helpers_for_conv(&mut self, conv_id: &ConversationId) {
        self.steering.waiting.remove(conv_id);
        self.steering.abandon_pending(conv_id);
        self.steering.helpers.retain(|id| {
            self.active_runs.get(id).is_some_and(|r| &r.conv_id != conv_id)
        });
        self.steering.open.retain(|id| self.steering.helpers.contains(id));
        let stopped = stop_run_in_pool(
            &mut self.active_runs,
            &mut self.conv_active_run,
            &mut self.pending_team_queues,
            &self.vault.ledger_path(),
            &self.diagnostics,
            conv_id,
        );
        self.sync_active_live_watchers();
        if stopped {
            self.refresh_from_ledger();
            self.mirror_conversation_to_markdown(conv_id);
        }
    }

    /// Closes the topmost overlay, menu or edit that Escape should dismiss. Returns whether
    /// anything was closed. Running agents are left alone on purpose.
    pub fn dismiss_on_escape(&mut self) -> bool {
        if self.confirm_stop.take().is_some() {
            return true;
        }
        if self.redo_note_shot.take().is_some() {
            return true;
        }
        if self.mention_menu_open || self.slash_menu_open {
            self.mention_menu_open = false;
            self.slash_menu_open = false;
            self.autocomplete_query.clear();
            self.autocomplete_selected_idx = 0;
            return true;
        }
        if self
            .chat_video_player
            .as_ref()
            .is_some_and(|p| p.expanded_lightbox)
        {
            self.dismiss_cinema_video_lightbox();
            return true;
        }
        if self.lightbox_image.is_some() || self.lightbox_pending_path.is_some() {
            self.close_image_lightbox();
            return true;
        }
        if self.final_check_open && !self.command_palette_open && !self.export_modal_open {
            if self.shell.details.take().is_none() {
                self.final_check_open = false;
            }
            return true;
        }
        if self.export_modal_open
            || self.fullscreen_preview
            || self.command_palette_open
            || self.in_chat_search_open
            || self.close_all_popovers()
        {
            self.export_modal_open = false;
            self.export_error = None;
            self.fullscreen_preview = false;
            self.command_palette_open = false;
            self.in_chat_search_open = false;
            return true;
        }
        if self.editing_message_id.is_some() {
            self.cancel_edit_message();
            return true;
        }
        if self.active_section == NavSection::Studio && self.film_tab == FilmTab::Review {
            let dismissed = crate::views::timeline_view::update_ui_state(|ui| {
                if ui.annotating {
                    ui.annotating = false;
                    self.active_tool = DrawTool::Select;
                    true
                } else if ui.transcript_panel {
                    ui.transcript_panel = false;
                    true
                } else {
                    false
                }
            });
            if dismissed {
                return true;
            }
            if self.inspector_tab != InspectorTab::Chat || self.media_bin_drawer_open {
                self.show_inspector(InspectorTab::Chat);
                return true;
            }
        }
        false
    }

    /// Shows how the conversation's live run is doing without touching it.
    pub fn show_run_status(&mut self, conv_id: &ConversationId) {
        self.show_notice(if self.active_run_for_conv(conv_id).is_some() {
            "Agent working. Open chat for details."
        } else {
            "No agent is running in this conversation"
        });
        self.sidebar.chat = Some(conv_id.clone());
    }

    /// Re-reads `work/production.json` for the open project about once a second, off the UI
    /// thread. Returns nothing; results arrive as `ProductionRead`.
    fn poll_production(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        if self.production_read_inflight {
            return;
        }
        let due = self.production_last_poll.is_none_or(|t| {
            t.elapsed() >= Duration::from_millis(crate::production::PRODUCTION_POLL_MS)
        });
        if !due {
            return;
        }
        self.production_last_poll = Some(Instant::now());
        self.production_read_inflight = true;
        self.jobs
            .spawn_read_production(slug.clone(), self.vault.project_dir(&slug));
    }

    fn handle_production_read(
        &mut self,
        slug: ProjectSlug,
        production: Option<vh_produce::Production>,
    ) -> bool {
        self.production_read_inflight = false;
        if self.selected_slug.as_ref() != Some(&slug) {
            return false;
        }
        let changed = self.production_view.as_ref().map(|(_, p)| p) != production.as_ref();
        let was_live = self
            .production_view
            .as_ref()
            .filter(|(s, _)| *s == slug)
            .is_some_and(|(_, p)| p.state.is_live());
        if let Some(p) = production.as_ref() {
            if p.state.is_live() && !was_live {
                // A new run unfolds the strip again.
                self.production_strip_fold = None;
            }
            if was_live
                && !p.state.is_live()
                && self.production_end_told.insert(p.production_id.clone())
                && let Some(body) = crate::production::finished_message(p)
            {
                self.tell_project_chat(&slug, body);
            }
        }
        if let Some(p) = production.as_ref() {
            let wanted: Vec<(String, PathBuf)> = crate::production::tiles(p)
                .into_iter()
                .filter_map(|t| t.output)
                .filter(|rel| {
                    Path::new(rel)
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| {
                            e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("mov")
                        })
                })
                .filter(|rel| self.production_thumbs_requested.insert(rel.clone()))
                .map(|rel| {
                    let abs = self.vault.project_dir(&slug).join(&rel);
                    (rel, abs)
                })
                .collect();
            if !wanted.is_empty() {
                self.jobs.spawn_load_media_bin_thumbs(slug.clone(), wanted);
            }
        }
        self.production_view = production.map(|p| (slug, p));
        changed
    }

    /// Whether the production strip shows only its head line.
    pub fn production_strip_folded(&self) -> bool {
        self.production_strip_fold.unwrap_or_else(|| {
            self.redo_note_shot.is_none()
                && self
                    .production_view
                    .as_ref()
                    .is_some_and(|(_, p)| !p.state.is_live())
        })
    }

    /// Adds one message from the studio to the project's chat, so the person does not have
    /// to notice the strip. Creates the chat when the project has none yet.
    fn tell_project_chat(&mut self, slug: &ProjectSlug, body: String) {
        let existing = self
            .conversations
            .iter()
            .find(|c| !c.archived && c.project_slug.as_ref() == Some(slug))
            .map(|c| c.id.clone());
        let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) else {
            self.show_notice(body);
            return;
        };
        let conv_id = if let Some(id) = existing {
            id
        } else {
            {
                let title = self
                    .projects
                    .iter()
                    .find(|p| &p.slug == slug)
                    .map_or_else(|| slug.to_string(), |p| p.title.clone());
                let lead = self.docked_chat_agent.clone();
                let created = ledger.create_conversation(NewConversationParams {
                    title,
                    project_slug: Some(slug.clone()),
                    lead_agent_id: lead.clone(),
                    participants: vec![lead],
                    engine: self.studio_defaults.engine,
                    model: Some(self.studio_defaults.model.clone()),
                    reasoning_effort: self.studio_defaults.effort,
                    execution_mode: self.studio_defaults.mode,
                    parent_conversation_id: None,
                });
                let Ok(created) = created else {
                    self.show_notice(body);
                    return;
                };
                created.id
            }
        };
        let appended = ledger.append_message(NewMessageParams {
            conversation_id: conv_id.clone(),
            role: MessageRole::System,
            agent_id: None,
            body: body.clone(),
            thinking: Vec::new(),
            tool_steps: Vec::new(),
            changed_files: Vec::new(),
            artifact_cards: Vec::new(),
            input_tokens: 0,
            output_tokens: 0,
            duration_ms: 0,
            session_id: None,
            status: MessageStatus::Completed,
            attachments: Vec::new(),
        });
        drop(ledger);
        if appended.is_err() {
            self.show_notice(body);
            return;
        }
        self.refresh_from_ledger();
        // On this project with no chat of it open: open its chat so the note shows in Direct.
        if self.selected_slug.as_ref() == Some(slug) && !self.docked_chat_matches_selected_project()
        {
            self.active_conversation_id = Some(conv_id.clone());
            self.load_messages_for_conv(&conv_id);
        }
        self.mirror_conversation_to_markdown(&conv_id);
        self.scroll_active_chat_to_bottom();
    }

    /// Whether a production of the open project is running now.
    pub fn production_is_live(&self) -> bool {
        self.selected_slug
            .as_ref()
            .is_some_and(|s| self.production_starting.contains(s))
            || self
                .production_view
                .as_ref()
                .is_some_and(|(s, p)| Some(s) == self.selected_slug.as_ref() && p.state.is_live())
    }

    /// Starts a production of the open project's shot plan through `vh-produce`. `only`
    /// limits it to those shots (every other shot must already be good).
    pub fn start_production(
        &mut self,
        only: Vec<String>,
        fixes: std::collections::BTreeMap<String, String>,
    ) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Open a video first");
            return;
        };
        if self.production_is_live() {
            self.show_notice("Shots are already being made for this video");
            return;
        }
        let ledger_path = self.vault.ledger_path();
        let last = vh_produce::last_conversation_engine(&ledger_path, slug.as_str()).or(Some((
            self.studio_defaults.engine,
            Some(self.studio_defaults.model.clone()),
        )));
        let (engine, model) = vh_produce::resolve_engine_and_model(None, None, last);
        let cfg = vh_produce::ProduceConfig {
            project_dir: self.vault.project_dir(&slug),
            vault_root: self.vault.root().to_path_buf(),
            slug: slug.as_str().to_owned(),
            engine,
            model,
            jobs: 4,
            only,
            fixes,
            out_rel: PathBuf::from(format!("work/out/{}.mp4", slug.as_str())),
            run_check: true,
            burn_captions: false,
            ledger_path: Some(ledger_path),
            vh_bin: Some(resolve_sibling_vh_bin()),
        };
        self.steering.productions.remove(&slug);
        if let Some(conv) = self.active_conversation_id.as_ref()
            && self
                .conversations
                .iter()
                .any(|c| &c.id == conv && c.project_slug.as_ref() == Some(&slug))
        {
            self.steering.productions.insert(slug.clone(), conv.clone());
        }
        self.production_starting.insert(slug.clone());
        self.jobs.spawn_start_production(slug, cfg);
        self.show_notice("Starting the shots...");
    }

    /// Palette entry: make every shot of the open project's shot plan.
    pub fn start_full_production(&mut self) {
        self.start_production(Vec::new(), std::collections::BTreeMap::new());
    }

    fn handle_production_started(
        &mut self,
        slug: ProjectSlug,
        result: Result<Box<vh_produce::ProductionHandle>, String>,
    ) {
        self.production_starting.remove(&slug);
        if self.steering.cancelled_starts.remove(&slug)
            && let Ok(handle) = &result
        {
            handle.cancel();
        }
        match result {
            Ok(handle) => {
                self.production_handles.insert(slug, *handle);
                self.production_last_poll = None;
            }
            Err(e) => self.show_notice(format!("Could not start the shots: {e}")),
        }
    }

    /// "Stop all": stops this app's production and asks any other process making this
    /// project's shots to stop too.
    pub fn stop_production(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        if let Some(handle) = self.production_handles.get(&slug) {
            handle.cancel();
        }
        crate::jobs::JobQueue::spawn_cancel_production(self.vault.project_dir(&slug));
        self.production_last_poll = None;
        self.show_notice("Stopping every shot...");
    }

    /// Opens the note box under one shot tile.
    pub fn open_redo_note(&mut self, shot_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.redo_note_shot = Some(shot_id.to_owned());
        self.redo_note_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        let focus = self.redo_note_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// Redoes the shot with the note typed in the box.
    pub fn submit_redo_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shot) = self.redo_note_shot.take() else {
            return;
        };
        let note = self.redo_note_input.read(cx).value().trim().to_owned();
        self.redo_note_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.redo_shot_with_note(&shot, &note);
        cx.notify();
    }

    /// Redoes one shot through `vh-produce`. A note becomes the shot's fix (the run's prompt
    /// gets it as what to change); without a note the shot is simply made again.
    pub fn redo_shot_with_note(&mut self, shot_id: &str, note: &str) {
        self.start_production(vec![shot_id.to_owned()], redo_fixes(shot_id, note));
    }

    /// Show a right panel. Quality and approvals open Final check.
    pub fn show_inspector(&mut self, tab: InspectorTab) {
        self.inspector_open = true;
        self.media_bin_drawer_open = false;
        self.confirm_stop = None;
        crate::views::timeline_view::update_ui_state(|ui| ui.transcript_panel = false);
        match tab {
            InspectorTab::Quality | InspectorTab::Gates => {
                self.open_final_check();
            }
            other => self.inspector_tab = other,
        }
    }

    /// Inspect the selected clip, falling back to Shots if selection changed.
    pub fn default_inspect_tab(&self) -> InspectorTab {
        if self.selected_timeline_clip_id.is_some() {
            InspectorTab::Clip
        } else {
            InspectorTab::Director
        }
    }

    /// Opens the Final Check sheet and refreshes its scorecard and checker verdict.
    pub fn open_final_check(&mut self) {
        self.stop_playback_streams();
        self.close_all_popovers();
        self.shell.details = None;
        self.final_check_open = true;
        if let Some(slug) = self.selected_slug.clone() {
            self.request_scorecard(&slug);
        }
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_palette_open = true;
        self.palette_selected = (String::new(), 0);
        window.focus(&self.command_input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Things waiting for the person in the open project: pending approvals, open questions
    /// and a "revise" verdict. Shown as the Final Check badge.
    pub fn final_check_attention_count(&self) -> usize {
        crate::final_check::attention_count(
            &self.approvals,
            &self.questions,
            self.selected_slug
                .as_ref()
                .filter(|s| !crate::views::final_check_sheet::stale_check(self, s))
                .and_then(|s| self.check_verdicts.get(s)),
        )
    }

    /// Changes the defaults for new videos, saves them and applies them to the next start.
    pub fn set_studio_defaults(&mut self, defaults: crate::defaults::StudioDefaults) {
        let defaults = crate::views::settings::effective_defaults(defaults);
        self.new_conv_engine = defaults.engine;
        self.new_conv_model.clone_from(&defaults.model);
        self.new_conv_effort = defaults.effort;
        self.new_conv_mode = defaults.mode;
        self.studio_defaults = defaults;
        self.save_preferences();
    }

    pub fn stop_active_run(&mut self) {
        if let Some(conv_id) = self.active_conversation_id.clone() {
            self.stop_run_for_conv(&conv_id);
        }
    }

    pub fn toggle_pin_conversation(&mut self, conv_id: &ConversationId) {
        let next = self
            .conversations
            .iter()
            .find(|c| &c.id == conv_id)
            .is_some_and(|c| !c.pinned);
        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let _ = ledger.update_conversation_flags(conv_id, None, Some(next), None, None);
        }
        self.refresh_from_ledger();
    }

    pub fn toggle_archive_conversation(&mut self, conv_id: &ConversationId) {
        let next = self
            .conversations
            .iter()
            .find(|c| &c.id == conv_id)
            .is_some_and(|c| !c.archived);
        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let _ = ledger.update_conversation_flags(conv_id, None, None, None, Some(next));
        }
        self.refresh_from_ledger();
        self.show_notice(if next {
            "Archived conversation"
        } else {
            "Unarchived conversation"
        });
    }

    pub fn start_rename_conversation(
        &mut self,
        conv_id: ConversationId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .conversations
            .iter()
            .find(|c| c.id == conv_id)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        self.renaming_conv_id = Some(conv_id);
        self.conv_rename_input
            .update(cx, |st, cx| st.set_value(title, window, cx));
        let focus = self.conv_rename_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn commit_rename_conversation(&mut self, cx: &mut Context<Self>) {
        if let Some(cid) = self.renaming_conv_id.take() {
            let next_title = self.conv_rename_input.read(cx).value().trim().to_owned();
            if !next_title.is_empty()
                && let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path())
            {
                let _ = ledger.update_conversation_flags(&cid, Some(&next_title), None, None, None);
                drop(ledger);
                self.mirror_conversation_to_markdown(&cid);
            }
            self.refresh_from_ledger();
        }
        cx.notify();
    }

    pub fn delete_conversation_with_undo(&mut self, conv_id: &ConversationId) {
        self.stop_run_for_conv(conv_id);
        self.chat_video_stop();
        self.chat_audio_stop();
        let Some(conv) = self
            .conversations
            .iter()
            .find(|c| &c.id == conv_id)
            .cloned()
        else {
            return;
        };
        let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) else {
            return;
        };
        let Ok(_msgs) = ledger.list_messages(conv_id) else {
            self.show_notice("Could not read messages. Conversation kept.");
            return;
        };
        let Ok(snapshot) = ledger.snapshot_conversation(conv_id) else {
            self.show_notice("Could not read messages. Conversation kept.");
            return;
        };
        if ledger.delete_conversation(conv_id).is_ok() {
            self.conversations.retain(|c| &c.id != conv_id);
            self.delete_seq = self.delete_seq.wrapping_add(1);
            self.pending_delete = Some(PendingDeleteConv { conv, snapshot });
            self.conv_attachments.remove(&Draft::Conversation(conv_id.clone()));
            self.conv_drafts.remove(conv_id);
            self.queued_messages.remove(conv_id);
            self.pending_team_queues.remove(conv_id);
            self.conv_round_leads.remove(conv_id);
            self.run_detected_project.remove(conv_id);
            if self.active_conversation_id.as_ref() == Some(conv_id) {
                self.active_conversation_id = None;
                self.editing_message_id = None;
                self.messages.clear();
                self.active_section = NavSection::NewConversation;
            }
            self.refresh_from_ledger();
        }
    }

    pub fn undo_delete_conversation(&mut self) {
        let Some(pending) = &self.pending_delete else {
            return;
        };
        if Ledger::open(&self.vault.ledger_path())
            .and_then(|mut db| db.restore_conversation_snapshot(&pending.snapshot))
            .is_err()
        {
            self.show_notice("Could not restore conversation. Try Undo again.");
            return;
        }
        let id = pending.conv.id.clone();
        self.pending_delete = None;
        self.refresh_from_ledger();
        self.mirror_conversation_to_markdown(&id);
        self.show_notice("Restored conversation");
    }

    pub fn fork_conversation(&mut self, conv_id: &ConversationId, cx: &mut Context<Self>) {
        self.chat_video_stop();
        self.chat_audio_stop();
        let Some(orig) = self
            .conversations
            .iter()
            .find(|c| &c.id == conv_id)
            .cloned()
        else {
            return;
        };
        let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) else {
            self.show_notice("Failed to open studio ledger");
            return;
        };
        let orig_msgs = ledger.list_messages(conv_id).unwrap_or_default();
        let fork_title = format!("{} (fork)", orig.title);
        let forked_res = if let Some(last_msg) = orig_msgs.last() {
            ledger.fork_conversation_up_to(conv_id, &last_msg.id, Some(fork_title))
        } else {
            ledger.create_conversation(NewConversationParams {
                title: fork_title,
                project_slug: orig.project_slug,
                lead_agent_id: orig.lead_agent_id,
                participants: orig.participants,
                engine: orig.engine,
                model: orig.model,
                reasoning_effort: orig.reasoning_effort,
                execution_mode: orig.execution_mode,
                parent_conversation_id: Some(orig.id),
            })
        };
        match forked_res {
            Ok(forked) => {
                drop(ledger);
                self.conversations.insert(0, forked.clone());
                self.refresh_from_ledger();
                self.mirror_conversation_to_markdown(&forked.id);
                self.open_conversation(&forked.id, cx);
                self.show_notice("Forked conversation");
            }
            Err(err) => {
                self.show_notice(format!("Could not fork conversation: {err}"));
                cx.notify();
            }
        }
    }

    fn fallback_artifact_media_path(&self) -> Option<PathBuf> {
        let slug = self.selected_slug.as_ref()?;
        let proj_dir = self.vault.project_dir(slug);
        if let Some(art) = self
            .artifacts
            .get(self.active_clip_idx)
            .or_else(|| self.artifacts.first())
            && let Some(p) = resolve_confined_project_media(&proj_dir, Path::new(&art.rel_path))
        {
            return Some(p);
        }
        if let Some(p) = self
            .artifacts
            .iter()
            .find_map(|a| resolve_confined_project_media(&proj_dir, Path::new(&a.rel_path)))
        {
            return Some(p);
        }
        self.fallback_disk_video.clone()
    }

    pub fn current_media_path(&self) -> Option<PathBuf> {
        if let Some((_, p, _)) = self.resolve_playback_target(self.playhead_ms)
            && p.is_file()
        {
            return Some(p);
        }
        self.fallback_artifact_media_path()
    }

    /// Plans an annotated playhead frame capture inside the active project's confined
    /// `.cache/annotated-frames/` directory without blocking the GPUI UI thread on `ffmpeg`.
    /// Returns `Cached(path)` when the deterministic frame is already on disk, or `Render { .. }`
    /// to execute off-thread on `cx.background_executor()`.
    fn prepare_annotated_frame_plan(
        &self,
        effective_slug: Option<&ProjectSlug>,
        include_without_overlays: bool,
    ) -> Option<AnnotatedFramePlan> {
        let slug = effective_slug?;
        if self.selected_slug.as_ref() != Some(slug) {
            return None;
        }
        // Preserve exact 1-based `ov-K` indices from `self.overlays` so PNG badge numbers
        // stay 1:1 with `drawn_overlay` IDs emitted in `<live_studio_state>`.
        let non_select_overlays: Vec<(usize, DrawnOverlay)> = self
            .overlays
            .iter()
            .enumerate()
            .filter(|(_, ov)| ov.tool != DrawTool::Select)
            .map(|(idx, ov)| (idx + 1, ov.clone()))
            .collect();
        let (target_ts_ms, frame_overlays) = if non_select_overlays.is_empty() {
            if !include_without_overlays {
                return None;
            }
            (self.playhead_ms, Vec::new())
        } else {
            let near_playhead: Vec<(usize, DrawnOverlay)> = non_select_overlays
                .iter()
                .filter(|(_, ov)| ov.frame_ms.abs_diff(self.playhead_ms) <= 1_000)
                .cloned()
                .collect();
            if near_playhead.is_empty() {
                let anchor_ms = non_select_overlays
                    .last()
                    .map_or(self.playhead_ms, |(_, ov)| ov.frame_ms);
                let near_anchor: Vec<(usize, DrawnOverlay)> = non_select_overlays
                    .iter()
                    .filter(|(_, ov)| ov.frame_ms.abs_diff(anchor_ms) <= 1_000)
                    .cloned()
                    .collect();
                (anchor_ms, near_anchor)
            } else {
                (self.playhead_ms, near_playhead)
            }
        };

        let (_, video_path, source_ms) = self.resolve_playback_target(target_ts_ms)?;
        let project_dir = self.vault.project_dir(slug);
        let validated_video =
            validate_local_ffmpeg_input_path(&video_path, Some(&project_dir)).ok()?;

        if let Some(cached) =
            find_cached_annotated_frame(&project_dir, &validated_video, source_ms, &frame_overlays)
        {
            return Some(AnnotatedFramePlan::Cached(cached));
        }

        Some(AnnotatedFramePlan::Render {
            project_dir,
            video_path: validated_video,
            source_ms,
            overlays: frame_overlays,
        })
    }

    pub fn effective_total_duration_ms(&self) -> u64 {
        self.timeline_history
            .current
            .timeline
            .total_duration_ms()
            .max(self.duration_ms)
            .max(1_000)
    }

    fn resolve_playback_target(&self, timeline_ms: u64) -> Option<(String, PathBuf, u64)> {
        let slug = self.selected_slug.as_ref()?;
        let proj_dir = self.vault.project_dir(slug);
        self.clip_target(timeline_ms, |path| {
            resolve_confined_project_media(&proj_dir, path)
        })
        .or_else(|| {
            Some((
                "active-artifact".to_owned(),
                self.fallback_artifact_media_path()?,
                timeline_ms,
            ))
        })
    }

    fn clip_target(
        &self,
        timeline_ms: u64,
        resolve: impl FnOnce(&Path) -> Option<PathBuf>,
    ) -> Option<(String, PathBuf, u64)> {
        let tl = &self.timeline_history.current.timeline;
        if let Some(idx) = tl.clip_index_at_ms(timeline_ms) {
            let clip = &tl.video_clips[idx];
            let clip_start = tl.clip_start_ms(idx);
            let offset_ms = timeline_ms.saturating_sub(clip_start);
            let speed = if clip.speed.is_finite() && clip.speed > 0.05 {
                f64::from(clip.speed)
            } else {
                1.0
            };
            let src_ms = clip
                .source_in_ms
                .saturating_add(((offset_ms as f64) * speed).round() as u64)
                .min(clip.source_out_ms);
            if let Some(path) = resolve(&clip.asset_path) {
                return Some((clip.clip_id.clone(), path, src_ms));
            }
        }
        None
    }

    fn prepared_target(&self, media: &ledger_refresh::Media) -> Option<(String, PathBuf, u64)> {
        self.clip_target(self.playhead_ms, |path| media.paths.get(path).cloned())
            .or_else(|| {
                let art = self.artifacts.get(self.active_clip_idx)?;
                Some((
                    "active-artifact".into(),
                    media.paths.get(Path::new(&art.rel_path))?.clone(),
                    self.playhead_ms,
                ))
            })
    }

    fn start_playback_streams(&mut self) {
        self.chat_video_stop();
        self.chat_audio_stop();
        self.last_stream_error_shown = None;
        self.start_timeline_streams(true);
    }

    fn start_timeline_streams(&mut self, include_video: bool) {
        if let Some((clip_id, media_path, src_ms)) = self.resolve_playback_target(self.playhead_ms)
        {
            let tl = &self.timeline_history.current.timeline;
            let clip_opt = tl.video_clips.iter().find(|c| c.clip_id == clip_id);
            let clip_speed = clip_opt.map_or(1.0, |c| {
                if c.speed.is_finite() && c.speed > 0.05 {
                    c.speed
                } else {
                    1.0
                }
            });
            let effective_speed = (self.playback_speed * clip_speed).clamp(0.25, 4.0);
            let (source_remaining_sec, output_remaining_sec) = clip_opt.map_or((None, None), |c| {
                compute_playback_durations(c.source_out_ms, src_ms, effective_speed)
            });
            let v1_visible = tl.is_track_visible("V1");
            let a1_audible = is_a1_audible_for_playback(tl);
            let clip_muted = clip_opt.is_some_and(|c| c.muted);

            // `ffplay -t` bounds input demux seconds (un-divided source time), while `ffmpeg`
            // output `-t` after `setpts=PTS/speed` bounds wall-clock output duration.
            self.audio_playback.start_with_duration(
                &media_path,
                src_ms,
                effective_speed,
                source_remaining_sec,
                if clip_muted || !a1_audible {
                    0
                } else {
                    self.studio_defaults.volume.effective()
                },
            );
            if !include_video {
                return;
            }
            if v1_visible {
                let vf_extra = clip_opt.and_then(build_clip_preview_vf);
                let (stream_w, stream_h, stream_fps) = crate::views::timeline_view::read_ui_state()
                    .preview_quality
                    .stream_dimensions_fps();
                if let Err(err) = self.stream_player.start_with_options(
                    &media_path,
                    src_ms,
                    effective_speed,
                    stream_w,
                    stream_h,
                    stream_fps,
                    output_remaining_sec,
                    vf_extra.as_deref(),
                ) {
                    let msg = redact_host_paths(&err.to_string());
                    self.last_stream_error_shown = Some(msg.clone());
                    self.show_notice(format!("Playback error: {msg}"));
                }
            } else {
                self.stream_player.stop();
            }
            self.stream_player_active_clip = Some(clip_id);
            self.last_play_tick = Some(Instant::now());
        }
    }

    pub fn stop_playback_streams(&mut self) {
        self.is_playing = false;
        self.last_play_tick = None;
        self.stream_player_active_clip = None;
        self.last_stream_error_shown = None;
        self.audio_playback.stop();
        self.stream_player.stop();
    }

    pub(crate) fn timeline_tag_label(&self) -> Option<String> {
        let tag = self.timeline_tag.as_ref()?;
        if self.selected_slug.as_ref() != Some(&tag.project) {
            return None;
        }
        let mut label = tag.label();
        if tag.revision != self.timeline_history.current.revision {
            let _ = write!(label, " (old revision {})", tag.revision);
        }
        Some(label)
    }

    pub(crate) fn remove_timeline_tag(&mut self) {
        self.timeline_tag = None;
    }

    pub(crate) fn tag_playhead(&mut self, extend: bool) {
        let Some(project) = self.selected_slug.clone() else {
            return;
        };
        let revision = self.timeline_history.current.revision;
        let end = self.playhead_ms;
        let anchor = self
            .timeline_tag
            .as_ref()
            .filter(|tag| extend && tag.project == project && tag.revision == revision)
            .map_or(end, |tag| tag.anchor);
        self.timeline_tag = Some(TimelineTag {
            project,
            revision,
            anchor,
            end,
        });
    }

    pub(crate) fn click_timeline(&mut self, event: &MouseDownEvent) {
        self.scrub_timeline_from_x(f32::from(event.position.x));
        self.tag_playhead(event.modifiers.shift);
    }

    pub fn scrub_timeline_from_x(&mut self, cursor_x: f32) {
        let b = self.timeline_bounds.get();
        let frac = crate::views::timeline_view::inset_bounds_x_to_frac(
            cursor_x,
            f32::from(b.origin.x),
            f32::from(b.size.width),
        );
        let dur = self.effective_total_duration_ms();
        self.seek_to(((dur as f32) * frac).round() as u64);
    }

    fn request_stage_frame_for_playhead(&self, slug: &ProjectSlug) {
        let tl = &self.timeline_history.current.timeline;
        if !tl.is_track_visible("V1") {
            return;
        }
        let Some((clip_id, media_path, src_ms)) = self.resolve_playback_target(self.playhead_ms)
        else {
            return;
        };
        if !media_path.is_file() {
            return;
        }
        self.queue_stage_frame(slug, &clip_id, media_path, src_ms);
    }

    fn queue_stage_frame(
        &self,
        slug: &ProjectSlug,
        clip_id: &str,
        media_path: PathBuf,
        src_ms: u64,
    ) {
        let tl = &self.timeline_history.current.timeline;
        if !tl.is_track_visible("V1") {
            return;
        }
        let vf_extra = tl
            .video_clips
            .iter()
            .find(|c| c.clip_id == clip_id)
            .and_then(build_clip_preview_vf);
        let max_width = crate::views::timeline_view::read_ui_state()
            .preview_quality
            .preview_max_width();
        self.jobs
            .request_frame_filtered(slug.clone(), media_path, src_ms, max_width, vf_extra);
    }

    pub fn refresh_stage_preview_after_clip_edit(&mut self) {
        if let Some(slug) = self.selected_slug.clone() {
            self.request_stage_frame_for_playhead(&slug);
            if self.is_playing {
                self.start_playback_streams();
            }
        }
    }

    fn queue_missing_overlay_image_thumbs(&mut self, slug: &ProjectSlug) {
        let proj_dir = self.vault.project_dir(slug);
        let refs = Self::overlay_refs(&proj_dir, &self.timeline_history.current.timeline);
        self.queue_missing_chat_media_previews(&refs);
    }

    fn overlay_refs(proj_dir: &Path, timeline: &ProjectTimeline) -> Vec<ChatMediaRef> {
        timeline
            .overlays
            .iter()
            .filter(|ov| ov.kind == OverlayKind::Image)
            .filter_map(|ov| {
                let raw = Path::new(ov.source_or_text.trim());
                let resolved = resolve_confined_project_media(proj_dir, raw)?;
                let display_name = resolved.file_name().map_or_else(
                    || "overlay".to_owned(),
                    |n| n.to_string_lossy().into_owned(),
                );
                Some(ChatMediaRef {
                    path: resolved,
                    kind: ChatMediaKind::Image,
                    display_name,
                })
            })
            .collect()
    }

    pub fn seek_to(&mut self, target_ms: u64) {
        if !self.live_agent_stills.is_empty() {
            self.user_locked_stage_frame = true;
            self.selected_live_still_path = None;
        }
        self.seek_to_internal(target_ms);
    }

    fn seek_to_internal(&mut self, target_ms: u64) {
        let total = self.effective_total_duration_ms();
        self.playhead_ms = target_ms.min(total);
        if let Some(slug) = self.selected_slug.clone() {
            self.request_stage_frame_for_playhead(&slug);
            if self.is_playing {
                self.start_playback_streams();
            }
        }
    }

    pub fn toggle_play(&mut self) {
        if self.is_playing {
            self.stop_playback_streams();
        } else {
            let total = self.effective_total_duration_ms();
            let end_ms = self.range_end_ms.unwrap_or(total).min(total);
            if self.range_start_ms.is_some_and(|start| start >= end_ms) {
                self.stop_playback_streams();
                return;
            }
            if self.playhead_ms >= end_ms.saturating_sub(60) {
                self.playhead_ms = self.range_start_ms.unwrap_or(0);
            }
            self.is_playing = true;
            self.start_playback_streams();
        }
    }

    pub fn cycle_playback_speed(&mut self) {
        self.playback_speed = if (self.playback_speed - 1.0).abs() < 0.05 {
            1.5
        } else if (self.playback_speed - 1.5).abs() < 0.05 {
            2.0
        } else {
            1.0
        };
        if self.is_playing {
            self.start_playback_streams();
        }
        self.show_notice(format!("Playback speed {:.1}x", self.playback_speed));
    }

    pub fn toggle_mute(&mut self) {
        self.studio_defaults.volume.toggle();
        self.volume_changed = None;
        self.save_preferences();
        let volume = self.studio_defaults.volume.effective();
        if volume == 0 {
            self.chat_audio_player.stop();
            self.audio_playback.stop();
        } else if self.is_playing {
            self.start_playback_streams();
        } else {
            self.restart_chat_audio();
        }
    }

    pub fn set_volume(&mut self, level: u8) {
        if level == self.studio_defaults.volume.effective() {
            return;
        }
        self.studio_defaults.volume.set(level);
        self.volume_changed = Some(Instant::now());
        if level == 0 {
            self.chat_audio_player.stop();
            self.audio_playback.stop();
        }
    }

    pub fn drag_volume(&mut self, x: Pixels) {
        if let Some(bounds) = self.volume_drag {
            let fraction = f32::from(x - bounds.origin.x) / f32::from(bounds.size.width);
            self.set_volume((fraction.clamp(0., 1.) * 100.).round() as u8);
        }
    }

    fn restart_chat_audio(&mut self) {
        let volume = self.studio_defaults.volume.effective();
        if let Some(player) = &self.chat_video_player
            && player.is_playing
            && !player.scrubbing
        {
            self.chat_audio_player
                .start(&player.path, player.playhead_ms, 1.0, volume);
        } else if let Some(audio) = &self.chat_audio_preview {
            self.chat_audio_player.start(
                &audio.path,
                audio.started_at.elapsed().as_millis() as u64,
                1.0,
                volume,
            );
        }
    }

    // Run after advancing the playhead. Never seek the video for a slider change.
    fn flush_volume(&mut self, now: Instant) {
        if self
            .volume_changed
            .is_some_and(|last| now.duration_since(last) >= Duration::from_millis(100))
        {
            self.volume_changed = None;
            self.save_preferences();
            if self.studio_defaults.volume.effective() > 0 {
                if self.is_playing {
                    self.start_timeline_streams(false);
                } else {
                    self.restart_chat_audio();
                }
            }
        }
    }

    // A failed load has no trustworthy history. Keep the operation until a valid
    // timeline is available, including after explicit corruption recovery.
    fn restore_recordings(&mut self, slug: &ProjectSlug) {
        if self.timeline_blocked {
            return;
        }
        if let Some(ops) = self.pending_recordings.remove(slug) {
            match self
                .timeline_history
                .apply_ops("Person", "Added recording", &ops)
            {
                Ok(_) => {
                    self.timeline_warning = Some("Not saved: recording restored in memory".into());
                    self.duration_ms = self
                        .timeline_history
                        .current
                        .timeline
                        .total_duration_ms()
                        .max(1000);
                }
                Err(error) => {
                    self.pending_recordings.insert(slug.clone(), ops);
                    self.timeline_failure(slug, &error.to_string());
                }
            }
        }
    }

    fn recording_failure(&mut self, slug: &ProjectSlug, failure: crate::jobs::RecordingFailure) {
        let warning = format!("Not saved: {}", redact_host_paths(&failure.error));
        self.log_timeline_failure(slug, warning.clone());
        // Never replace intervening edits with the worker's snapshot.
        if self.selected_slug.as_ref() != Some(slug)
            && !self.unsaved_timelines.contains_key(slug)
            && let Some(history) = failure.history
        {
            self.unsaved_timelines
                .insert(slug.clone(), (history, warning));
            return;
        }
        self.pending_recordings
            .entry(slug.clone())
            .or_default()
            .push(failure.op);
        if self.selected_slug.as_ref() == Some(slug) && !self.timeline_blocked {
            self.restore_recordings(slug);
            self.timeline_warning = Some(warning);
        }
    }

    fn timeline_failure(&mut self, slug: &ProjectSlug, reason: &str) {
        let message = format!("Not saved: {}", redact_host_paths(reason));
        self.log_timeline_failure(slug, message.clone());
        self.timeline_warning = Some(message);
    }

    fn log_timeline_failure(&self, slug: &ProjectSlug, message: String) {
        let _ = self
            .diagnostics
            .append_entry(&vh_runtime::diagnostics::DiagnosticsEntry {
                timestamp: jiff::Timestamp::now().to_string(),
                level: "error".into(),
                event: "timeline.save".into(),
                run_id: slug.to_string(),
                engine: None,
                model: None,
                session_id: None,
                message,
                duration_ms: None,
                tokens_in: None,
                tokens_out: None,
                exit_code: None,
            });
    }

    pub(crate) fn save_timeline(&mut self, slug: &ProjectSlug) {
        if self.timeline_blocked || self.selected_slug.as_ref() != Some(slug) {
            return;
        }
        let root = self.vault.project_dir(slug);
        let pending = self
            .timeline_saver
            .start_journal_edit(&root, &self.timeline_history);
        // Only one full save runs in flight at a time so each write finishes in strict order and
        // hands back its updated CAS base/history_slot before any follow-up save starts.
        if self.timeline_saver.in_flight.is_some() {
            if let Err(reason) = TimelineSaveWorker::finish_journal_edit(pending) {
                self.timeline_failure(slug, &reason);
            }
            self.timeline_saver.resave_slug = Some(slug.clone());
            return;
        }
        // Overlap cloning the 50-step undo history on the UI thread with the journal thread's
        // serialize + pwrite + fdatasync, then block until the journal is durable on disk.
        let snapshot = self.timeline_history.clone();
        let checkpoint = match TimelineSaveWorker::finish_journal_edit(pending) {
            Ok(cp) => Some(cp),
            Err(reason) => {
                self.timeline_failure(slug, &reason);
                None
            }
        };
        self.dispatch_timeline_snapshot(slug, root, snapshot, checkpoint);
    }

    fn dispatch_timeline_save_with_checkpoint(
        &mut self,
        slug: &ProjectSlug,
        checkpoint: Option<(String, u64)>,
    ) {
        if self.timeline_blocked || self.selected_slug.as_ref() != Some(slug) {
            return;
        }
        let root = self.vault.project_dir(slug);
        let snapshot = self.timeline_history.clone();
        self.dispatch_timeline_snapshot(slug, root, snapshot, checkpoint);
    }

    fn dispatch_timeline_snapshot(
        &mut self,
        slug: &ProjectSlug,
        root: PathBuf,
        snapshot: TimelineHistory,
        checkpoint: Option<(String, u64)>,
    ) {
        if let Err(mut snapshot) = self.timeline_saver.enqueue_with_checkpoint(
            slug.clone(),
            root.clone(),
            snapshot,
            checkpoint.clone(),
            Arc::clone(&self.bg_wake),
        ) {
            if !root.is_dir() {
                self.timeline_failure(slug, "Project folder unavailable");
                return;
            }
            let save_res = match &checkpoint {
                Some((wid, seq)) => snapshot.save_atomic_checkpoint(&root, wid, *seq),
                None => snapshot.save_atomic(&root),
            };
            match save_res {
                Ok(path) => {
                    self.timeline_history.adopt_save_bookkeeping(&snapshot);
                    if let Some(base) = snapshot.saved_base() {
                        self.timeline_saver.record_own_write(slug, base);
                    }
                    if let Some((wid, seq)) = checkpoint {
                        self.timeline_saver
                            .reset_journal_async(root, wid, seq, false);
                    }
                    self.timeline_warning = None;
                    self.timeline_file_mtime =
                        std::fs::metadata(path).and_then(|m| m.modified()).ok();
                }
                Err(error) => self.timeline_failure(slug, &error.to_string()),
            }
        }
    }

    pub(crate) fn poll_timeline_saves(&mut self) -> bool {
        let outcomes = self.timeline_saver.drain_outcomes();
        if outcomes.is_empty() {
            return false;
        }
        let mut dirty = false;
        for outcome in outcomes {
            if self.timeline_saver.in_flight == Some((outcome.slug.clone(), outcome.seq)) {
                self.timeline_saver.in_flight = None;
            }
            let same_epoch = outcome.epoch == self.timeline_saver.epoch;
            let has_followup = self.timeline_saver.resave_slug.as_ref() == Some(&outcome.slug);
            match outcome.result {
                Ok(mtime) => {
                    if let Some(base) = outcome.history.saved_base() {
                        self.timeline_saver.record_own_write(&outcome.slug, base);
                    }
                    if !has_followup && let Some((wid, seq)) = outcome.journal_checkpoint {
                        self.timeline_saver
                            .reset_journal_async(outcome.root, wid, seq, false);
                    }
                    if self.selected_slug.as_ref() == Some(&outcome.slug) && same_epoch {
                        if let Some(m) = mtime {
                            self.timeline_file_mtime = Some(m);
                        }
                        self.timeline_history
                            .adopt_save_bookkeeping(&outcome.history);
                        if !has_followup && !self.timeline_blocked {
                            self.timeline_warning = None;
                        }
                    } else if !has_followup {
                        self.unsaved_timelines.remove(&outcome.slug);
                    }
                    dirty = true;
                }
                Err(reason) => {
                    let message = format!("Not saved: {}", redact_host_paths(&reason));
                    self.log_timeline_failure(&outcome.slug, message.clone());
                    if !has_followup {
                        if self.selected_slug.as_ref() == Some(&outcome.slug) && same_epoch {
                            if !self.timeline_blocked {
                                self.timeline_warning = Some(message);
                            }
                        } else if self.selected_slug.as_ref() != Some(&outcome.slug) {
                            self.unsaved_timelines
                                .insert(outcome.slug, (outcome.history, message));
                        }
                        dirty = true;
                    }
                }
            }
        }
        if self.timeline_saver.in_flight.is_none()
            && let Some(next_slug) = self.timeline_saver.resave_slug.take()
        {
            let root = self.vault.project_dir(&next_slug);
            let checkpoint = self.timeline_saver.current_checkpoint(&root);
            self.dispatch_timeline_save_with_checkpoint(&next_slug, checkpoint);
        }
        dirty
    }

    pub(crate) fn flush_timeline_saves(&mut self) {
        loop {
            self.timeline_saver.flush_barrier();
            let _ = self.poll_timeline_saves();
            if !self.timeline_saver.has_pending() {
                break;
            }
        }
        self.timeline_saver.flush_journal_barrier();
    }

    pub(crate) fn can_recover_timeline(&self) -> bool {
        self.timeline_blocked && self.timeline_corrupt
    }

    fn block_timeline(&mut self, error: &vh_timeline::TimelineError) {
        self.timeline_blocked = true;
        self.timeline_corrupt = matches!(error, vh_timeline::TimelineError::Json(_));
        self.timeline_warning = Some(format!(
            "Cannot edit timeline.json: {}",
            redact_host_paths(&error.to_string())
        ));
    }

    pub(crate) fn recover_timeline(&mut self) {
        let Some(slug) = self
            .selected_slug
            .clone()
            .filter(|_| self.can_recover_timeline())
        else {
            return;
        };
        let root = self.vault.project_dir(&slug);
        let file = TimelineHistory::timeline_file(&root);
        let result = TimelineHistory::recover_corrupt(
            &root,
            ProjectTimeline {
                title: self.project_title(&slug),
                ..ProjectTimeline::default()
            },
        );
        match result {
            Ok((fresh, _)) => {
                self.timeline_saver.bump_epoch();
                self.timeline_saver.clear_own_writes(&slug);
                self.timeline_history = fresh;
                self.timeline_file_mtime = std::fs::metadata(file).and_then(|m| m.modified()).ok();
                self.timeline_blocked = false;
                self.timeline_corrupt = false;
                self.timeline_warning = None;
                self.restore_recordings(&slug);
                self.show_notice("Saved a backup of the original");
            }
            Err(error) => self.timeline_failure(&slug, &format!("Recovery failed. {error}")),
        }
    }

    fn finish_edit(&mut self, slug: &ProjectSlug, summary: &str, rev: u64, track_state_only: bool) {
        self.save_timeline(slug);
        let tl_dur = self.timeline_history.current.timeline.total_duration_ms();
        if tl_dur > 0 {
            self.duration_ms = tl_dur;
        }
        crate::views::timeline_view::sync_ui_track_flags_from_timeline(
            &self.timeline_history.current.timeline,
        );
        if !track_state_only {
            self.queue_missing_overlay_image_thumbs(slug);
        }
        self.request_timeline_media(slug);
        self.seek_to_internal(self.playhead_ms.min(self.effective_total_duration_ms()));
        self.show_notice(format!("{summary} (rev {rev})"));
    }

    pub(crate) fn scrub_slider(
        &mut self,
        id: &'static str,
        start: bool,
        set: impl FnOnce(&mut Self),
    ) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let generation = self.timeline_history.generation;
        let key = (id, slug, self.selected_timeline_clip_id.clone(), generation);
        if !start && self.slider_drag.as_ref() != Some(&key) {
            return;
        }
        self.coalesce_slider_move = !start;
        set(self);
        self.coalesce_slider_move = false;
        if generation != self.timeline_history.generation {
            self.slider_drag = Some((id, key.1, key.2, self.timeline_history.generation));
        }
    }

    pub(crate) fn end_slider_drag(&mut self) {
        self.slider_drag = None;
    }

    fn timeline_apply_local_ops(&mut self, summary: &str, ops: &[TimelineOp]) {
        self.end_slider_drag();
        if self.timeline_blocked {
            return;
        }
        let Some(slug) = self.selected_slug.clone() else {
            crate::views::timeline_view::sync_ui_track_flags_from_timeline(
                &self.timeline_history.current.timeline,
            );
            self.show_notice("Select a film project first");
            return;
        };
        let track_state_only = !ops.is_empty()
            && ops.iter().all(|op| {
                matches!(
                    op,
                    TimelineOp::SetTrackState { .. } | TimelineOp::SetTrackLock { .. }
                )
            });
        for op in ops {
            match op {
                TimelineOp::TrimClip { clip_id, .. }
                | TimelineOp::DeleteClip { clip_id, .. }
                | TimelineOp::SetTransition { clip_id, .. }
                | TimelineOp::SetColor { clip_id, .. }
                | TimelineOp::SetTransform { clip_id, .. }
                | TimelineOp::SetAudio { clip_id, .. }
                | TimelineOp::SlipClip { clip_id, .. }
                | TimelineOp::SetMotionPreset { clip_id, .. }
                | TimelineOp::SetKeyframes { clip_id, .. } => {
                    self.agent_touched_clips.remove(clip_id);
                }
                _ => {}
            }
        }
        let history = &mut self.timeline_history;
        let result = if self.coalesce_slider_move {
            // Validate with the same ops, keeping the first revision and stacks for
            // journal replay. Each saved value still needs a fresh generation.
            let mut scratch = TimelineHistory::new(history.current.timeline.clone());
            scratch.apply_ops("Human", summary, ops).map(|_| {
                scratch.current.revision = history.current.revision;
                history.current = scratch.current;
                history.generation = history.generation.saturating_add(1);
                history.current.revision
            })
        } else {
            history.apply_ops("Human", summary, ops)
        };
        match result {
            Ok(rev) => self.finish_edit(&slug, summary, rev, track_state_only),
            Err(e) => {
                crate::views::timeline_view::sync_ui_track_flags_from_timeline(
                    &self.timeline_history.current.timeline,
                );
                self.show_notice(format!(
                    "Timeline edit skipped: {}",
                    redact_host_paths(&e.to_string())
                ));
            }
        }
    }

    pub fn timeline_add_clip(&mut self, asset_path: PathBuf, label: String, duration_ms: u64) {
        let cached_dur = self
            .chat_media_durations
            .get(&asset_path)
            .copied()
            .filter(|&d| d >= 100);
        let dur = cached_dur.unwrap_or_else(|| duration_ms.max(1_000));
        self.timeline_apply_local_ops(
            &format!("Added clip '{label}'"),
            &[TimelineOp::AddClip {
                asset_path: asset_path.clone(),
                label,
                duration_ms: dur,
                insert_at: None,
            }],
        );
        if let Some(last) = self.timeline_history.current.timeline.video_clips.last() {
            let clip_id = last.clip_id.clone();
            self.selected_timeline_clip_id = Some(clip_id.clone());
            if cached_dur.is_none()
                && let Some(slug) = self.selected_slug.clone()
            {
                self.jobs.spawn_probe_timeline_clip_duration(
                    slug,
                    self.timeline_history.current.revision,
                    clip_id,
                    asset_path,
                    false,
                );
            }
        }
    }

    pub fn timeline_add_image_overlay(&mut self, asset_path: &Path, label: &str) {
        let overlay = OverlayClip {
            overlay_id: format!(
                "ov-{}",
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            ),
            kind: OverlayKind::Image,
            source_or_text: asset_path.to_string_lossy().into_owned(),
            start_ms: self.playhead_ms,
            duration_ms: 4_000,
            x_norm: 0.5,
            y_norm: 0.5,
            scale: 1.0,
            opacity: 1.0,
        };
        self.timeline_apply_local_ops(
            &format!("Added image overlay '{label}' on V2"),
            &[TimelineOp::AddOverlay { overlay }],
        );
    }

    pub fn timeline_split_at_playhead(&mut self) {
        let ms = self.playhead_ms;
        self.timeline_apply_local_ops(
            &format!("Split clip @ {:.2}s", ms as f64 / 1000.0),
            &[TimelineOp::SplitAt { timeline_ms: ms }],
        );
    }

    pub fn timeline_delete_selected_clip(&mut self) {
        let clip_id = self.selected_timeline_clip_id.clone();
        let Some(cid) = clip_id else {
            self.show_notice("No clip selected to delete");
            return;
        };
        self.timeline_apply_local_ops(
            "Ripple-deleted selected clip",
            &[TimelineOp::DeleteClip {
                clip_id: cid,
                ripple: true,
            }],
        );
        if !self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .any(|clip| Some(&clip.clip_id) == self.selected_timeline_clip_id.as_ref())
        {
            self.selected_timeline_clip_id = None;
            if self.inspector_tab == InspectorTab::Clip {
                self.show_inspector(InspectorTab::Chat);
            }
        }
    }

    pub fn timeline_undo(&mut self) {
        self.end_slider_drag();
        if self.timeline_blocked {
            return;
        }
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        if let Some(rev) = self.timeline_history.undo() {
            self.clip_filmstrips.clear();
            self.save_timeline(&slug);
            self.duration_ms = self
                .timeline_history
                .current
                .timeline
                .total_duration_ms()
                .max(1_000);
            crate::views::timeline_view::sync_ui_track_flags_from_timeline(
                &self.timeline_history.current.timeline,
            );
            self.queue_missing_overlay_image_thumbs(&slug);
            self.request_timeline_media(&slug);
            self.seek_to_internal(self.playhead_ms.min(self.effective_total_duration_ms()));
            self.refresh_from_ledger();
            self.show_notice(format!("Undid timeline edit (rev {rev})"));
        } else {
            self.show_notice("Nothing to undo");
        }
    }

    pub fn timeline_redo(&mut self) {
        self.end_slider_drag();
        if self.timeline_blocked {
            return;
        }
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        if let Some(rev) = self.timeline_history.redo() {
            self.clip_filmstrips.clear();
            self.save_timeline(&slug);
            self.duration_ms = self
                .timeline_history
                .current
                .timeline
                .total_duration_ms()
                .max(1_000);
            crate::views::timeline_view::sync_ui_track_flags_from_timeline(
                &self.timeline_history.current.timeline,
            );
            self.queue_missing_overlay_image_thumbs(&slug);
            self.request_timeline_media(&slug);
            self.seek_to_internal(self.playhead_ms.min(self.effective_total_duration_ms()));
            self.refresh_from_ledger();
            self.show_notice(format!("Redid timeline edit (rev {rev})"));
        } else {
            self.show_notice("Nothing to redo");
        }
    }

    pub fn timeline_reorder_clip(&mut self, from_idx: usize, to_idx: usize) {
        self.timeline_apply_local_ops(
            &format!("Moved clip #{} -> #{}", from_idx + 1, to_idx + 1),
            &[TimelineOp::ReorderClip { from_idx, to_idx }],
        );
    }

    pub fn timeline_nudge_trim(&mut self, clip_id: &str, delta_in_ms: i64, delta_out_ms: i64) {
        let Some(clip) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .find(|c| c.clip_id == clip_id)
            .cloned()
        else {
            return;
        };
        let next_in = clip
            .source_in_ms
            .cast_signed()
            .saturating_add(delta_in_ms)
            .max(0)
            .cast_unsigned();
        let min_out = next_in.saturating_add(250).cast_signed();
        let next_out = clip
            .source_out_ms
            .cast_signed()
            .saturating_add(delta_out_ms)
            .max(min_out)
            .cast_unsigned();
        self.timeline_apply_local_ops(
            &format!("Trimmed '{}'", clip.label),
            &[TimelineOp::TrimClip {
                clip_id: clip_id.to_owned(),
                source_in_ms: next_in,
                source_out_ms: next_out,
            }],
        );
    }

    pub fn timeline_set_track_state(
        &mut self,
        track_id: &str,
        visible: Option<bool>,
        locked: Option<bool>,
        muted: Option<bool>,
        solo: Option<bool>,
        summary: &str,
    ) {
        self.timeline_apply_local_ops(
            summary,
            &[TimelineOp::SetTrackState {
                track_id: track_id.to_owned(),
                visible,
                locked,
                muted,
                solo,
            }],
        );
    }

    pub fn start_clip_trim(&mut self, clip_id: String, edge: TrimEdge, start_x: f32) {
        if self.timeline_blocked {
            return;
        }
        let tl = &self.timeline_history.current.timeline;
        if tl.is_track_locked("V1") {
            self.show_notice("Track V1 is locked");
            return;
        }
        let Some((idx, clip)) = tl
            .video_clips
            .iter()
            .enumerate()
            .find(|(_, c)| c.clip_id == clip_id)
        else {
            return;
        };
        let orig_clip_start_ms = tl.clip_start_ms(idx);
        let source_total_ms = self.selected_slug.as_ref().and_then(|slug| {
            let p = if clip.asset_path.is_absolute() {
                clip.asset_path.clone()
            } else {
                self.vault.project_dir(slug).join(&clip.asset_path)
            };
            self.chat_media_durations.get(&p).copied()
        });
        self.agent_touched_clips.remove(&clip_id);
        self.selected_timeline_clip_id = Some(clip_id.clone());
        self.active_trim = Some(ActiveTrimDrag {
            total_duration_ms: self.effective_total_duration_ms(),
            original_duration_ms: self.duration_ms,
            clip_id,
            edge,
            start_x,
            orig_in_ms: clip.source_in_ms,
            orig_out_ms: clip.source_out_ms,
            orig_clip_start_ms,
            source_total_ms,
            preview_in_ms: clip.source_in_ms,
            preview_out_ms: clip.source_out_ms,
        });
    }

    pub fn update_clip_trim(&mut self, cursor_x: f32, bypass_snap: bool) {
        let Some(drag) = self.active_trim.clone() else {
            return;
        };
        let b = self.timeline_bounds.get();
        let w = f32::from(b.size.width).max(1.0);
        let total_ms = drag.total_duration_ms;
        let delta_ms = (((cursor_x - drag.start_x) / w) * (total_ms as f32)).round() as i64;
        let tl = &self.timeline_history.current.timeline;
        let Some(mut base_clip) = tl
            .video_clips
            .iter()
            .find(|c| c.clip_id == drag.clip_id)
            .cloned()
        else {
            return;
        };
        base_clip.source_in_ms = drag.orig_in_ms;
        base_clip.source_out_ms = drag.orig_out_ms;
        let snap_points = build_snap_points_ms(tl, self.playhead_ms, Some(&drag.clip_id));
        let threshold_ms = ((total_ms as f32) * 0.015).round().clamp(60.0, 260.0) as u64;
        let preview = preview_trim_edge(
            &base_clip,
            drag.orig_clip_start_ms,
            drag.edge,
            delta_ms,
            drag.source_total_ms,
            &snap_points,
            threshold_ms,
            !bypass_snap,
        );
        if preview.valid {
            if let Some(clip_mut) = self
                .timeline_history
                .current
                .timeline
                .video_clips
                .iter_mut()
                .find(|c| c.clip_id == drag.clip_id)
            {
                clip_mut.source_in_ms = preview.source_in_ms;
                clip_mut.source_out_ms = preview.source_out_ms;
            }
            if let Some(ref mut d) = self.active_trim {
                d.preview_in_ms = preview.source_in_ms;
                d.preview_out_ms = preview.source_out_ms;
            }
            self.active_snap_ms = preview.snapped_ms;
            let tl_dur = self.timeline_history.current.timeline.total_duration_ms();
            if tl_dur > 0 {
                self.duration_ms = tl_dur;
            }
        }
    }

    pub fn commit_clip_trim(&mut self) {
        let Some(drag) = self.active_trim.take() else {
            return;
        };
        self.active_snap_ms = None;
        if let Some(clip_mut) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter_mut()
            .find(|c| c.clip_id == drag.clip_id)
        {
            clip_mut.source_in_ms = drag.orig_in_ms;
            clip_mut.source_out_ms = drag.orig_out_ms;
        }
        self.duration_ms = drag.original_duration_ms;
        if drag.preview_in_ms != drag.orig_in_ms || drag.preview_out_ms != drag.orig_out_ms {
            self.timeline_apply_local_ops(
                "Trimmed clip edge",
                &[TimelineOp::TrimClip {
                    clip_id: drag.clip_id,
                    source_in_ms: drag.preview_in_ms,
                    source_out_ms: drag.preview_out_ms,
                }],
            );
        }
    }

    pub fn start_clip_slip(&mut self, clip_id: String, start_x: f32) {
        if self.timeline_blocked {
            return;
        }
        let tl = &self.timeline_history.current.timeline;
        if tl.is_track_locked("V1") {
            self.show_notice("Track V1 is locked");
            return;
        }
        let Some(clip) = tl.video_clips.iter().find(|c| c.clip_id == clip_id) else {
            return;
        };
        let source_total_ms = self.selected_slug.as_ref().and_then(|slug| {
            let p = if clip.asset_path.is_absolute() {
                clip.asset_path.clone()
            } else {
                self.vault.project_dir(slug).join(&clip.asset_path)
            };
            self.chat_media_durations.get(&p).copied()
        });
        self.agent_touched_clips.remove(&clip_id);
        self.active_slip = Some(ActiveSlipDrag {
            clip_id,
            start_x,
            orig_in_ms: clip.source_in_ms,
            orig_out_ms: clip.source_out_ms,
            source_total_ms,
            delta_source_ms: 0,
        });
    }

    pub fn update_clip_slip(&mut self, cursor_x: f32) {
        let Some(drag) = self.active_slip.clone() else {
            return;
        };
        let b = self.timeline_bounds.get();
        let w = f32::from(b.size.width).max(1.0);
        let total_ms = self.effective_total_duration_ms();
        let delta_ms = (((cursor_x - drag.start_x) / w) * (total_ms as f32)).round() as i64;
        let Some(mut base_clip) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .find(|c| c.clip_id == drag.clip_id)
            .cloned()
        else {
            return;
        };
        base_clip.source_in_ms = drag.orig_in_ms;
        base_clip.source_out_ms = drag.orig_out_ms;
        let (new_in, new_out) = preview_slip_clip(&base_clip, delta_ms, drag.source_total_ms);
        if let Some(clip_mut) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter_mut()
            .find(|c| c.clip_id == drag.clip_id)
        {
            clip_mut.source_in_ms = new_in;
            clip_mut.source_out_ms = new_out;
        }
        if let Some(ref mut d) = self.active_slip {
            d.delta_source_ms = new_in
                .cast_signed()
                .saturating_sub(drag.orig_in_ms.cast_signed());
        }
    }

    pub fn commit_clip_slip(&mut self) {
        let Some(drag) = self.active_slip.take() else {
            return;
        };
        if let Some(clip_mut) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter_mut()
            .find(|c| c.clip_id == drag.clip_id)
        {
            clip_mut.source_in_ms = drag.orig_in_ms;
            clip_mut.source_out_ms = drag.orig_out_ms;
        }
        if drag.delta_source_ms != 0 {
            self.timeline_apply_local_ops(
                "Slipped clip source window",
                &[TimelineOp::SlipClip {
                    clip_id: drag.clip_id,
                    delta_source_ms: drag.delta_source_ms,
                    source_total_ms: drag.source_total_ms,
                }],
            );
        }
    }

    pub fn timeline_cycle_clip_transition(&mut self, clip_id: &str) {
        let cur = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .find(|c| c.clip_id == clip_id)
            .map_or(TransitionKind::Cut, |c| c.transition_in);
        let next = match cur {
            TransitionKind::Cut => TransitionKind::Fade,
            TransitionKind::Fade => TransitionKind::Dissolve,
            TransitionKind::Dissolve => TransitionKind::WipeLeft,
            TransitionKind::WipeLeft => TransitionKind::SlideLeft,
            TransitionKind::SlideLeft => TransitionKind::ZoomIn,
            TransitionKind::ZoomIn => TransitionKind::SmoothLeft,
            TransitionKind::SmoothLeft
            | TransitionKind::WipeRight
            | TransitionKind::CircleOpen
            | TransitionKind::FadeWhite
            | TransitionKind::Radial
            | TransitionKind::DiagTl => TransitionKind::Cut,
        };
        self.timeline_set_clip_transition(clip_id, next, 400);
    }

    pub fn timeline_set_clip_transition(
        &mut self,
        clip_id: &str,
        kind: TransitionKind,
        duration_ms: u64,
    ) {
        self.timeline_apply_local_ops(
            &format!("Set transition to {}", kind.label()),
            &[TimelineOp::SetTransition {
                clip_id: clip_id.to_owned(),
                kind,
                duration_ms,
            }],
        );
    }

    pub fn timeline_set_color_channel(
        &mut self,
        clip_id: &str,
        exp: Option<f32>,
        con: Option<f32>,
        sat: Option<f32>,
        temp: Option<f32>,
    ) {
        let Some(clip) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .find(|c| c.clip_id == clip_id)
            .cloned()
        else {
            return;
        };
        let next = ClipColorGrade {
            exposure: exp.unwrap_or(clip.color.exposure).clamp(-1.0, 1.0),
            contrast: con.unwrap_or(clip.color.contrast).clamp(0.2, 2.5),
            saturation: sat.unwrap_or(clip.color.saturation).clamp(0.0, 2.5),
            temperature: temp.unwrap_or(clip.color.temperature).clamp(-0.35, 0.35),
            lut_path: clip.color.lut_path,
        };
        self.timeline_apply_local_ops(
            &format!("Graded '{}'", clip.label),
            &[TimelineOp::SetColor {
                clip_id: clip_id.to_owned(),
                color: next,
            }],
        );
    }

    pub fn timeline_reset_clip_color(&mut self, clip_id: &str) {
        self.timeline_apply_local_ops(
            "Reset clip color grade",
            &[TimelineOp::SetColor {
                clip_id: clip_id.to_owned(),
                color: ClipColorGrade::default(),
            }],
        );
    }

    pub fn timeline_reset_transform_and_audio(&mut self, clip_id: &str) {
        self.timeline_apply_local_ops(
            "Reset clip transform and audio",
            &[
                TimelineOp::SetTransform {
                    clip_id: clip_id.to_owned(),
                    transform: ClipTransform::default(),
                },
                TimelineOp::SetAudio {
                    clip_id: clip_id.to_owned(),
                    speed: 1.0,
                    gain_db: 0.0,
                    fade_in_ms: 0,
                    fade_out_ms: 0,
                    muted: false,
                },
            ],
        );
    }

    pub fn timeline_set_scale(&mut self, clip_id: &str, scale: f32) {
        let Some(clip) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .find(|c| c.clip_id == clip_id)
            .cloned()
        else {
            return;
        };
        let clamped = scale.clamp(0.5, 2.5);
        let next = ClipTransform {
            scale: clamped,
            ..clip.transform
        };
        self.timeline_apply_local_ops(
            &format!("Scaled '{}' to {clamped:.2}x", clip.label),
            &[TimelineOp::SetTransform {
                clip_id: clip_id.to_owned(),
                transform: next,
            }],
        );
    }

    pub fn timeline_toggle_flip_x(&mut self, clip_id: &str) {
        let Some(clip) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .find(|c| c.clip_id == clip_id)
            .cloned()
        else {
            return;
        };
        let next_flip = !clip.transform.flip_x;
        let next = ClipTransform {
            flip_x: next_flip,
            ..clip.transform
        };
        self.timeline_apply_local_ops(
            if next_flip {
                "Flipped clip horizontally"
            } else {
                "Unflipped clip horizontally"
            },
            &[TimelineOp::SetTransform {
                clip_id: clip_id.to_owned(),
                transform: next,
            }],
        );
    }

    pub fn timeline_set_motion_preset(&mut self, clip_id: &str, preset: MotionPreset) {
        self.timeline_apply_local_ops(
            &format!("Set camera motion to {}", preset.label()),
            &[TimelineOp::SetMotionPreset {
                clip_id: clip_id.to_owned(),
                preset,
            }],
        );
    }

    pub fn timeline_set_audio_params(
        &mut self,
        clip_id: &str,
        speed: Option<f32>,
        gain_db: Option<f32>,
        muted: Option<bool>,
    ) {
        let Some(clip) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter()
            .find(|c| c.clip_id == clip_id)
            .cloned()
        else {
            return;
        };
        let next_speed = speed.unwrap_or(clip.speed).clamp(0.25, 4.0);
        let next_gain = gain_db.unwrap_or(clip.gain_db).clamp(-36.0, 18.0);
        let next_muted = muted.unwrap_or(clip.muted);
        self.timeline_apply_local_ops(
            &format!("Updated audio/speed on '{}'", clip.label),
            &[TimelineOp::SetAudio {
                clip_id: clip_id.to_owned(),
                speed: next_speed,
                gain_db: next_gain,
                fade_in_ms: clip.fade_in_ms,
                fade_out_ms: clip.fade_out_ms,
                muted: next_muted,
            }],
        );
    }

    pub fn audition_sound_file(&mut self, path: &Path) {
        self.audio_playback
            .start(path, 0, 1.0, self.studio_defaults.volume.effective());
        let name = path
            .file_stem()
            .map_or_else(|| "sound".to_owned(), |s| s.to_string_lossy().into_owned());
        self.show_notice(format!("Previewing '{name}'"));
    }

    pub fn add_sound_effect_to_timeline(&mut self, src: &Path, title: &str) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        let imported = match self.vault.import_sound_into_project(&slug, src) {
            Ok(p) => p,
            Err(e) => {
                vh_core::failure::record(self.vault.root(), "app", "import", None);
                self.show_notice(format!(
                    "Sound import failed: {}",
                    redact_host_paths(&e.to_string())
                ));
                return;
            }
        };
        let cached_dur = self
            .chat_media_durations
            .get(&imported)
            .copied()
            .filter(|&d| d >= 100);
        let dur_ms = cached_dur.unwrap_or(1_500);
        let track_id = format!(
            "sfx-{}",
            ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
        );
        let track = AudioTrackClip {
            track_id: track_id.clone(),
            asset_path: imported.clone(),
            label: title.to_owned(),
            start_ms: self.playhead_ms,
            duration_ms: dur_ms,
            gain_db: -6.0,
            duck_under_voice: true,
            muted: false,
        };
        self.timeline_apply_local_ops(
            &format!("Added SFX '{title}' on A2"),
            &[TimelineOp::AddAudioBed { track }],
        );
        if cached_dur.is_none() {
            self.jobs.spawn_probe_timeline_clip_duration(
                slug,
                self.timeline_history.current.revision,
                track_id,
                imported,
                true,
            );
        }
        self.film_tab = FilmTab::Review;
    }

    pub fn trigger_pexels_search(&mut self, cx: &mut Context<Self>) {
        let q = self.media_search_input.read(cx).value().trim().to_owned();
        let query = if q.is_empty() {
            "minimal film studio".to_owned()
        } else {
            q
        };
        self.jobs
            .spawn_pexels_search(query, self.pexels_media_type.clone());
        cx.notify();
    }

    pub fn trigger_import_pexels_item(&mut self, item: PexelsItem) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        self.jobs
            .spawn_pexels_import(self.vault.clone(), slug, item);
    }

    pub fn trigger_visual_qc(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        let media = self.current_media_path();
        self.shell.picture_check = Some((slug.clone(), self.timeline_history.current.revision));
        self.visual_qc_summary = None;
        let tl = self.timeline_history.current.timeline.clone();
        self.jobs.spawn_visual_qc(
            self.vault.clone(),
            slug,
            self.timeline_history.current.revision,
            media,
            tl,
        );
    }

    pub fn trigger_mine_shorts(&mut self) {
        if self.transcript_words.is_empty() {
            self.show_notice("Run Transcribe first to mine 9:16 short candidates");
            return;
        }
        let count = build_short_candidates(&self.transcript_words, 12.0, 58.0, 6).len();
        if count == 0 {
            self.show_notice("No 12s to 58s candidate windows found in current transcript");
        } else {
            self.show_notice(format!("Mined {count} ranked 9:16 short candidate(s)"));
        }
    }

    pub fn trigger_cache_inspect(&mut self) {
        self.jobs.spawn_cache_lifecycle(self.vault.clone(), false);
    }

    pub fn trigger_cache_prune(&mut self) {
        self.jobs.spawn_cache_lifecycle(self.vault.clone(), true);
    }

    pub fn timeline_add_text_overlay(&mut self, kind: OverlayKind, text: &str) {
        let overlay = OverlayClip {
            overlay_id: format!("ov-{}", ulid::Ulid::new()),
            kind,
            source_or_text: text.to_owned(),
            start_ms: self.playhead_ms,
            duration_ms: 3_000,
            x_norm: 0.08,
            y_norm: 0.84,
            scale: 1.0,
            opacity: 0.96,
        };
        self.timeline_apply_local_ops(
            &format!("Added overlay '{text}'"),
            &[TimelineOp::AddOverlay { overlay }],
        );
    }

    pub fn timeline_remove_overlay(&mut self, overlay_id: &str) {
        self.timeline_apply_local_ops(
            "Removed V2 overlay",
            &[TimelineOp::RemoveOverlay {
                overlay_id: overlay_id.to_owned(),
            }],
        );
    }

    pub fn jump_prev_clip_boundary(&mut self) {
        let tl = &self.timeline_history.current.timeline;
        let mut target = 0u64;
        for i in 0..tl.video_clips.len() {
            let st = tl.clip_start_ms(i);
            if st + 80 < self.playhead_ms {
                target = st;
            }
        }
        self.seek_to(target);
    }

    pub fn jump_next_clip_boundary(&mut self) {
        let tl = &self.timeline_history.current.timeline;
        for i in 0..tl.video_clips.len() {
            let st = tl.clip_start_ms(i);
            if st > self.playhead_ms + 40 {
                self.seek_to(st);
                return;
            }
        }
        self.seek_to(self.effective_total_duration_ms());
    }

    pub fn active_project_dir(&self) -> Option<PathBuf> {
        self.selected_slug
            .as_ref()
            .map(|slug| self.vault.project_dir(slug))
    }

    fn cache_chat_media_thumb(&mut self, path: PathBuf, img: Arc<RenderImage>) {
        if !self.chat_media_thumbs.contains_key(&path) {
            while self.chat_media_thumbs.len() >= 48
                && let Some(oldest) = self.chat_media_thumb_order.pop_front()
            {
                self.chat_media_thumbs.remove(&oldest);
            }
            self.chat_media_thumb_order.push_back(path.clone());
        }
        self.chat_media_thumbs.insert(path, img);
    }

    fn resolve_chat_media_duration_ms(&mut self, path: &Path, kind: ChatMediaKind) -> u64 {
        if let Some(&cached) = self.chat_media_durations.get(path) {
            return cached;
        }
        if self.chat_media_pending.insert(path.to_path_buf()) {
            self.jobs
                .spawn_load_chat_media_preview(path.to_path_buf(), kind);
        }
        0
    }

    pub fn queue_missing_chat_media_previews(&mut self, refs: &[ChatMediaRef]) {
        for r in refs {
            if self.chat_media_pending.contains(&r.path) {
                continue;
            }
            let already_loaded = match r.kind {
                ChatMediaKind::Image => self.chat_media_thumbs.contains_key(&r.path),
                ChatMediaKind::Video => {
                    self.chat_media_thumbs.contains_key(&r.path)
                        && self.chat_media_durations.contains_key(&r.path)
                }
                ChatMediaKind::Audio => self.chat_media_durations.contains_key(&r.path),
            };
            if already_loaded {
                continue;
            }
            self.chat_media_pending.insert(r.path.clone());
            self.jobs
                .spawn_load_chat_media_preview(r.path.clone(), r.kind);
        }
    }

    pub fn preload_knowledge_doc(&mut self, path: &Path) {
        preload_knowledge_doc_entry(
            &mut self.knowledge_doc_cache,
            &mut self.knowledge_doc_cache_order,
            path,
        );
    }

    pub fn cached_knowledge_doc(&self, path: &Path) -> Option<&str> {
        self.knowledge_doc_cache
            .get(path)
            .map(|entry| entry.body.as_str())
    }

    pub fn preload_selected_wiki_doc(&mut self) {
        if let Some(rel_path) = self
            .brain_notes
            .get(self.selected_wiki_idx)
            .map(|note| note.rel_path.clone())
        {
            let full_path = self.vault.root().join(rel_path);
            self.preload_knowledge_doc(&full_path);
        }
    }

    pub fn cache_attachment_meta(&mut self, path: &Path) -> Option<CachedAttachmentMeta> {
        cache_attachment_meta_entry(
            &mut self.attachment_meta_cache,
            &mut self.attachment_meta_order,
            path,
        )
    }

    fn prune_unreferenced_attachment_meta(&mut self, path: &Path) {
        let still_staged = self
            .conv_attachments
            .values()
            .any(|list| list.iter().any(|p| p == path));
        if !still_staged {
            let raw = path.to_string_lossy();
            let in_messages = self.messages.iter().any(|m| {
                m.attachments.iter().any(|a| a == raw.as_ref())
                    || m.changed_files.iter().any(|a| a == raw.as_ref())
            });
            if !in_messages {
                self.attachment_meta_cache.remove(path);
                self.attachment_meta_order.retain(|p| p != path);
            }
        }
    }

    pub fn cached_message_media_refs(
        &self,
        msg: &MessageRecord,
        project_root: Option<&Path>,
    ) -> &[ChatMediaRef] {
        let key = message_media_cache_key(msg, project_root);
        self.msg_media_refs_cache
            .get(&key)
            .map_or(&[], Vec::as_slice)
    }

    pub fn queue_chat_media_for_loaded_messages(&mut self) {
        let project_root = self.active_project_dir();
        let all_refs = populate_message_media_cache(
            &self.messages,
            project_root.as_deref(),
            &mut self.msg_media_refs_cache,
            &mut self.msg_media_refs_order,
            &mut self.attachment_meta_cache,
            &mut self.attachment_meta_order,
        );
        self.queue_missing_chat_media_previews(&all_refs);
    }

    pub fn chat_video_toggle_play(&mut self, path: PathBuf, title: String, expanded: bool) {
        self.stop_playback_streams();
        self.chat_audio_stop();

        if let Some(ref mut player) = self.chat_video_player
            && player.path == path
        {
            player.expanded_lightbox = expanded || player.expanded_lightbox;
            if player.is_playing {
                player.is_playing = false;
                player.last_tick = None;
                self.chat_stream_player.stop();
                self.chat_audio_player.stop();
            } else {
                if player.duration_ms > 0
                    && player.playhead_ms >= player.duration_ms.saturating_sub(80)
                {
                    player.playhead_ms = 0;
                }
                let (w, h) = if player.expanded_lightbox {
                    (1280, 720)
                } else {
                    (640, 360)
                };
                let _ =
                    self.chat_stream_player
                        .start(&player.path, player.playhead_ms, 1.0, w, h, 25);
                self.chat_audio_player.start(
                    &player.path,
                    player.playhead_ms,
                    1.0,
                    self.studio_defaults.volume.effective(),
                );
                player.is_playing = true;
                player.last_tick = Some(Instant::now());
            }
            return;
        }

        self.chat_stream_player.stop();
        self.chat_audio_player.stop();
        let duration_ms = self.resolve_chat_media_duration_ms(&path, ChatMediaKind::Video);
        let current_frame = self.chat_media_thumbs.get(&path).cloned();
        let (w, h) = if expanded { (1280, 720) } else { (640, 360) };
        let _ = self.chat_stream_player.start(&path, 0, 1.0, w, h, 25);
        self.chat_audio_player
            .start(&path, 0, 1.0, self.studio_defaults.volume.effective());
        self.chat_video_player = Some(ChatVideoPlayback {
            path,
            title,
            playhead_ms: 0,
            duration_ms,
            is_playing: true,
            expanded_lightbox: expanded,
            last_tick: Some(Instant::now()),
            current_frame,
            scrub_bounds: Rc::new(Cell::new(Bounds::default())),
            scrubbing: false,
        });
    }

    pub fn chat_video_seek(&mut self, target_ms: u64) {
        let Some(ref mut player) = self.chat_video_player else {
            return;
        };
        let clamped = if player.duration_ms > 0 {
            target_ms.min(player.duration_ms)
        } else {
            target_ms
        };
        player.playhead_ms = clamped;
        if player.is_playing {
            player.last_tick = Some(Instant::now());
            let (w, h) = if player.expanded_lightbox {
                (1280, 720)
            } else {
                (640, 360)
            };
            let _ = self
                .chat_stream_player
                .start(&player.path, clamped, 1.0, w, h, 25);
            self.chat_audio_player.start(
                &player.path,
                clamped,
                1.0,
                self.studio_defaults.volume.effective(),
            );
        } else {
            player.last_tick = None;
            let max_width = if player.expanded_lightbox { 1280 } else { 640 };
            self.jobs
                .spawn_load_chat_video_frame(player.path.clone(), clamped, max_width);
        }
    }

    pub fn chat_video_scrub_from_x(&mut self, x: Pixels) {
        let Some(ref mut player) = self.chat_video_player else {
            return;
        };
        let bounds = player.scrub_bounds.get();
        let duration_ms = player.duration_ms;
        let width = f32::from(bounds.size.width);
        if width <= 1.0 || duration_ms == 0 {
            return;
        }
        let ratio = ((f32::from(x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
        let target_ms = ((f64::from(ratio) * (duration_ms as f64)).round() as u64).min(duration_ms);
        player.playhead_ms = target_ms;
        player.last_tick = None;
        let path = player.path.clone();
        let max_width = if player.expanded_lightbox { 1280 } else { 640 };

        // Pause streaming and audio during drag without flipping `player.is_playing`,
        // so `chat_video_finish_scrub` can resume cleanly on mouse release.
        self.chat_stream_player.stop();
        self.chat_audio_player.stop();
        self.jobs
            .spawn_load_chat_video_frame(path, target_ms, max_width);
    }

    pub fn chat_video_finish_scrub(&mut self) {
        let target_ms = {
            let Some(ref mut player) = self.chat_video_player else {
                return;
            };
            if !player.scrubbing {
                return;
            }
            player.scrubbing = false;
            player.playhead_ms
        };
        self.chat_video_seek(target_ms);
    }

    pub fn chat_video_set_expanded(&mut self, expanded: bool) {
        let Some(ref mut player) = self.chat_video_player else {
            return;
        };
        if player.expanded_lightbox == expanded {
            return;
        }
        player.expanded_lightbox = expanded;
        if player.is_playing {
            let (w, h) = if expanded { (1280, 720) } else { (640, 360) };
            let _ = self
                .chat_stream_player
                .start(&player.path, player.playhead_ms, 1.0, w, h, 25);
        } else if expanded {
            self.jobs
                .spawn_load_chat_video_frame(player.path.clone(), player.playhead_ms, 1280);
        }
    }

    pub fn has_mounted_inline_video_card(&self, path: &Path) -> bool {
        let chat_mounted = match self.active_section {
            NavSection::Conversation => true,
            NavSection::Studio => {
                self.film_tab == FilmTab::Review
                    && self.inspector_open
                    && self.inspector_tab == InspectorTab::Chat
                    && self.docked_chat_matches_selected_project()
            }
            _ => false,
        };
        if !chat_mounted {
            return false;
        }
        let project_root = self.active_project_dir();
        let target_norm = normalize_path_alias_in_memory(path);
        self.messages.iter().any(|msg| {
            self.cached_message_media_refs(msg, project_root.as_deref())
                .iter()
                .any(|m| {
                    m.kind == ChatMediaKind::Video
                        && (m.path == path
                            || normalize_path_alias_in_memory(&m.path) == target_norm)
                })
        })
    }

    /// Closes Cinema Video Lightbox: returns inline only when a visible inline chat player card
    /// is mounted for that video, otherwise stops video and audio completely to prevent invisible
    /// background audio leaks.
    pub fn dismiss_cinema_video_lightbox(&mut self) {
        let Some(path) = self.chat_video_player.as_ref().map(|p| p.path.clone()) else {
            return;
        };
        if self.has_mounted_inline_video_card(&path) {
            self.chat_video_set_expanded(false);
        } else {
            self.chat_video_stop();
        }
    }

    pub fn chat_video_stop(&mut self) {
        self.chat_stream_player.stop();
        self.chat_audio_player.stop();
        self.volume_open = None;
        self.volume_drag = None;
        self.chat_video_player = None;
    }

    pub fn chat_audio_toggle_play(&mut self, path: PathBuf, title: String) {
        if self
            .chat_audio_preview
            .as_ref()
            .is_some_and(|p| p.path == path)
        {
            self.chat_audio_stop();
            return;
        }
        self.stop_playback_streams();
        self.chat_video_stop();
        let duration_ms = self.resolve_chat_media_duration_ms(&path, ChatMediaKind::Audio);
        self.chat_audio_player
            .start(&path, 0, 1.0, self.studio_defaults.volume.effective());
        self.chat_audio_preview = Some(ChatAudioPreview {
            path,
            title,
            started_at: Instant::now(),
            duration_ms,
        });
        if let Some(ref preview) = self.chat_audio_preview {
            self.show_notice(format!("Playing {}", preview.title));
        }
    }

    pub fn chat_audio_stop(&mut self) {
        if self.chat_audio_preview.take().is_some() {
            self.chat_audio_player.stop();
        }
    }

    fn load_lightbox_image(&mut self, path: PathBuf) {
        if let Some(img) = self.chat_media_thumbs.get(&path) {
            self.lightbox_pending_path = None;
            self.lightbox_image = Some((path, Arc::clone(img)));
            return;
        }
        // Check live agent stills and QA strips already decoded off-thread before spawning a decode.
        if let Some(still) = self.live_agent_stills.iter().find(|s| s.path == path) {
            self.lightbox_pending_path = None;
            self.lightbox_image = Some((path, Arc::clone(&still.image)));
            return;
        }
        for qa in [
            self.qa_first_img.as_ref(),
            self.qa_last_img.as_ref(),
            self.qa_eyes_img.as_ref(),
            self.latest_contact_sheet.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if qa.0 == path {
                self.lightbox_pending_path = None;
                self.lightbox_image = Some((path, Arc::clone(&qa.1)));
                return;
            }
        }
        // Never synchronously read or decode images on the GPUI UI thread; decode off-thread.
        self.lightbox_image = None;
        self.lightbox_pending_path = Some(path.clone());
        if self.chat_media_pending.insert(path.clone()) {
            self.jobs
                .spawn_load_chat_media_preview(path, ChatMediaKind::Image);
        }
    }

    pub fn open_image_lightbox(&mut self, path: PathBuf, gallery: Vec<PathBuf>) {
        if let Some(idx) = gallery.iter().position(|p| p == &path) {
            self.lightbox_gallery = gallery;
            self.lightbox_gallery_idx = idx;
        } else {
            self.lightbox_gallery = vec![path.clone()];
            self.lightbox_gallery_idx = 0;
        }
        self.load_lightbox_image(path);
    }

    pub fn lightbox_step(&mut self, delta: isize) {
        let len = self.lightbox_gallery.len();
        if len <= 1 {
            return;
        }
        let next_idx = if delta >= 0 {
            (self.lightbox_gallery_idx + delta.unsigned_abs()) % len
        } else {
            let step = delta.unsigned_abs() % len;
            (self.lightbox_gallery_idx + len - step) % len
        };
        self.lightbox_gallery_idx = next_idx;
        if let Some(path) = self.lightbox_gallery.get(next_idx).cloned() {
            self.load_lightbox_image(path);
        }
    }

    pub fn close_image_lightbox(&mut self) {
        self.lightbox_image = None;
        self.lightbox_pending_path = None;
        self.lightbox_gallery.clear();
        self.lightbox_gallery_idx = 0;
    }

    pub fn handle_chat_media_link(&mut self, url: &str) -> bool {
        let project_root = self.active_project_dir();
        let Some(media) = resolve_local_media_target(url, project_root.as_deref()) else {
            return false;
        };
        match media.kind {
            ChatMediaKind::Image => {
                let path = media.path;
                self.open_image_lightbox(path.clone(), vec![path]);
            }
            ChatMediaKind::Video => {
                let launch_cinema = !self.has_mounted_inline_video_card(&media.path);
                self.chat_video_toggle_play(media.path, media.display_name, launch_cinema);
            }
            ChatMediaKind::Audio => {
                self.chat_audio_toggle_play(media.path, media.display_name);
            }
        }
        true
    }

    pub fn attach_media_to_chat(&mut self, path: PathBuf) {
        let target = if self.active_section == NavSection::NewConversation
            || self.active_conversation_id.is_none()
        {
            AttachmentTarget::NewConversation
        } else {
            AttachmentTarget::ActiveConversation
        };
        self.attach_paths(target, vec![path]);
    }

    pub fn timeline_add_audio_bed(&mut self, asset_path: PathBuf, label: String, duration_ms: u64) {
        let cached_dur = self
            .chat_media_durations
            .get(&asset_path)
            .copied()
            .filter(|&d| d >= 100);
        let dur_ms = cached_dur.unwrap_or_else(|| duration_ms.max(1_000));
        let summary = format!("Added audio '{label}' on A2");
        let track_id = format!(
            "aud-{}",
            ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
        );
        let track = AudioTrackClip {
            track_id: track_id.clone(),
            asset_path: asset_path.clone(),
            label,
            start_ms: self.playhead_ms,
            duration_ms: dur_ms,
            gain_db: -6.0,
            duck_under_voice: true,
            muted: false,
        };
        self.timeline_apply_local_ops(&summary, &[TimelineOp::AddAudioBed { track }]);
        if cached_dur.is_none()
            && let Some(slug) = self.selected_slug.clone()
        {
            self.jobs.spawn_probe_timeline_clip_duration(
                slug,
                self.timeline_history.current.revision,
                track_id,
                asset_path,
                true,
            );
        }
    }

    pub fn attach_media_to_docked_chat(&mut self, path: PathBuf) {
        self.attach_paths(AttachmentTarget::DockedChat, vec![path]);
        self.active_section = NavSection::Studio;
        self.film_tab = FilmTab::Review;
        self.inspector_open = true;
        self.inspector_tab = InspectorTab::Chat;
    }

    pub fn soft_trash_media_asset(&mut self, rel_path: &str) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        match self.vault.soft_trash_project_file(&slug, rel_path) {
            Ok(_) => {
                self.media_bin_thumbs.remove(rel_path);
                self.refresh_from_ledger();
                self.show_notice("Moved the file to trash");
            }
            Err(e) => self.show_notice(format!(
                "Trash failed: {}",
                redact_host_paths(&e.to_string())
            )),
        }
    }

    pub fn cancel_export(&mut self, job: &crate::jobs::ExportHandle) {
        if self
            .export_handle
            .as_ref()
            .is_some_and(|current| current.same_job(job))
            && job.cancel()
        {
            self.export_handle = None;
            self.export_owner = None;
            self.export_in_progress = false;
            self.export_progress = 0.0;
            self.show_notice("Export cancelled");
        }
    }

    pub fn trigger_timeline_export(&mut self) {
        self.export_timeline_as(self.selected_export_preset);
    }

    fn export_timeline_as(&mut self, preset: ExportPresetKind) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        if self.export_in_progress {
            self.show_notice("An export render is already running");
            return;
        }
        self.selected_export_preset = preset;
        let title = self
            .projects
            .iter()
            .find(|p| p.slug == slug)
            .map_or_else(|| slug.to_string(), |p| p.title.clone());
        let is_video_preset = matches!(
            self.selected_export_preset,
            ExportPresetKind::Youtube4kMaster
                | ExportPresetKind::Youtube1080pFast
                | ExportPresetKind::VerticalShort9x16
        );
        let ass_candidate = self
            .vault
            .project_dir(&slug)
            .join("work")
            .join("captions.ass");
        let mut export_timeline = self.timeline_history.current.timeline.clone();
        if is_video_preset && !self.export_burn_captions {
            export_timeline.captions.clear();
        }
        // Prefer edited `timeline.captions` (rendered by `vh-edl` at exact preset PlayRes,
        // including 9:16), falling back to `work/captions.ass` only when `timeline.captions` is empty.
        let burn_captions_ass = if is_video_preset
            && self.export_burn_captions
            && export_timeline.captions.is_empty()
            && Self::caption_file_exists(&ass_candidate)
        {
            Some(ass_candidate)
        } else {
            None
        };
        let opts = ExportOptions {
            preset: self.selected_export_preset,
            use_nvenc: self.export_use_nvenc,
            burn_captions_ass,
        };
        self.export_error = None;
        self.export_presets
            .insert(slug.clone(), self.selected_export_preset);
        self.export_result = false;
        self.export_owner = Some(slug.clone());
        self.export_in_progress = true;
        self.export_progress = 0.02;
        self.export_handle = Some(self.jobs.spawn_timeline_export(
            self.vault.clone(),
            slug,
            title,
            export_timeline,
            opts,
            self.scenes.clone(),
            self.annotations.clone(),
        ));
    }

    pub fn push_vector_overlay(&mut self, sx: f32, sy: f32, ex: f32, ey: f32) {
        if self.active_tool == DrawTool::Select {
            return;
        }
        let ov = DrawnOverlay {
            tool: self.active_tool,
            frame_ms: self.playhead_ms,
            start_x: sx,
            start_y: sy,
            end_x: ex,
            end_y: ey,
            color: self.draw_color,
        };
        self.overlays.push(ov);
        self.undone_overlays.clear();
        self.show_notice(format!("Pinned {} overlay", self.active_tool.label()));
    }

    pub fn undo_overlay(&mut self) {
        if let Some(last) = self.overlays.pop() {
            self.undone_overlays.push(last);
        }
    }

    pub fn approve_first_pending_scene(&mut self) {
        let Some(scene) = self
            .scenes
            .iter_mut()
            .find(|s| s.status != SceneStatus::Approved)
        else {
            self.show_notice("No pending scenes");
            return;
        };
        if self.selected_slug.as_ref() != Some(&scene.project_slug) {
            self.show_notice("Select a film project first");
            return;
        }
        let result = Ledger::open(&self.vault.ledger_path()).and_then(|mut ledger| {
            ledger.update_scene_status(
                &scene.project_slug,
                &scene.scene_id,
                SceneStatus::Approved,
                &ClientRequestId::generate(),
            )
        });
        match result {
            Ok(_) => {
                scene.status = SceneStatus::Approved;
                self.event_bus.notify_change();
            }
            Err(error) => self.show_notice(format!("Could not approve scene: {error}")),
        }
        self.refresh_from_ledger();
    }

    pub fn approve_all_scenes(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let mut updated = self.scenes.clone();
        for s in &mut updated {
            s.status = SceneStatus::Approved;
        }
        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let _ = ledger.upsert_scene_cards(&slug, &updated, &ClientRequestId::generate());
            self.event_bus.notify_change();
        }
        self.refresh_from_ledger();
        self.show_notice("Approved all plan scenes");
    }

    pub fn add_blank_scene(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        let next_idx = self.scenes.len() + 1;
        let next_start = self
            .scenes
            .last()
            .map_or(0, |s| s.start_ms.saturating_add(s.duration_ms));
        let mut updated = self.scenes.clone();
        updated.push(SceneCard {
            scene_id: format!(
                "scene-{next_idx:02}-{}",
                ulid::Ulid::new().to_string()[22..].to_ascii_lowercase()
            ),
            project_slug: slug.clone(),
            title: format!("Scene {next_idx:02}"),
            summary: "Draft beat ready for script, b-roll, or code-video composition.".to_owned(),
            acceptance_criteria: vec!["Clear framing and crisp audio".to_owned()],
            start_ms: next_start,
            duration_ms: 4_000,
            status: SceneStatus::Planned,
        });
        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let _ = ledger.upsert_scene_cards(&slug, &updated, &ClientRequestId::generate());
            self.event_bus.notify_change();
        }
        self.refresh_from_ledger();
        self.show_notice(format!("Added Scene {next_idx:02}"));
    }

    pub fn move_scene(&mut self, from_idx: usize, to_idx: usize) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        if from_idx >= self.scenes.len() || to_idx >= self.scenes.len() || from_idx == to_idx {
            return;
        }
        let mut updated = self.scenes.clone();
        updated.swap(from_idx, to_idx);
        let mut cursor = 0u64;
        for sc in &mut updated {
            sc.start_ms = cursor;
            cursor = cursor.saturating_add(sc.duration_ms);
        }
        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let _ = ledger.upsert_scene_cards(&slug, &updated, &ClientRequestId::generate());
            self.event_bus.notify_change();
        }
        self.refresh_from_ledger();
    }

    pub fn delete_scene(&mut self, scene_id: &str) {
        let Some(slug) = &self.selected_slug else {
            self.show_notice("Select a film project first");
            return;
        };
        let result = Ledger::open(&self.vault.ledger_path()).and_then(|mut ledger| {
            ledger.delete_scene_card(slug, scene_id, &ClientRequestId::generate())
        });
        self.refresh_from_ledger();
        match result {
            Ok(_) => {
                self.scenes.retain(|scene| scene.scene_id != scene_id);
                self.event_bus.notify_change();
                self.show_notice("Removed scene from plan");
            }
            Err(error) => self.show_notice(format!("Could not remove scene: {error}")),
        }
    }

    /// The only place an approval can be granted: a person clicking in the Clipnic window.
    /// Contract: the decision is recorded, or the person is told that it was not.
    pub fn decide_approval(&mut self, approval_id: &str, decision: ApprovalDecision) {
        let result = Ledger::open(&self.vault.ledger_path()).and_then(|mut ledger| {
            ledger.decide_approval(
                approval_id,
                decision,
                vh_core::DecisionChannel::StudioUi,
                &ClientRequestId::generate(),
            )
        });
        match result {
            Ok(()) => {
                self.event_bus.notify_change();
            }
            Err(vh_ledger::LedgerError::PolicyDenied { reason, .. }) => {
                self.show_notice(format!("Your decision was not recorded: {reason}"));
            }
            Err(_) => self.show_notice("Your decision was not recorded. Try again."),
        }
        self.refresh_from_ledger();
    }

    pub fn answer_question(&mut self, question_id: &str, answer: &str) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let _ =
                ledger.answer_question(&slug, question_id, answer, &ClientRequestId::generate());
            self.event_bus.notify_change();
        }
        self.refresh_from_ledger();
    }

    pub fn run_scout_verifier(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        self.scout_check_pending.insert(slug.clone());
        self.request_scorecard(&slug);
        self.show_notice("Scout quality check running...");
    }

    pub fn record_scout_pass(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let Some(sha) = self.artifacts.first().map(|a| a.sha256) else {
            self.show_notice("No promoted artifact to review yet");
            return;
        };
        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            let _ = ledger.record_review(
                &slug,
                sha,
                "Scout (Verifier)",
                ReviewVerdict::Pass,
                "{}",
                "Verified audio loudness, resolution, and ledger integrity.",
                &ClientRequestId::generate(),
            );
            self.event_bus.notify_change();
        }
        self.refresh_from_ledger();
        self.show_notice("Quick check recorded");
    }

    pub fn advance_stage_next(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let current = self
            .projects
            .iter()
            .find(|p| p.slug == slug)
            .map_or(LifecycleStage::Draft, |p| p.stage);
        let next = match current {
            LifecycleStage::Draft => LifecycleStage::TechnicalCheck,
            LifecycleStage::TechnicalCheck => LifecycleStage::EditorialReview,
            LifecycleStage::EditorialReview => LifecycleStage::HumanAccepted,
            LifecycleStage::HumanAccepted => LifecycleStage::Submitted,
            LifecycleStage::Submitted | LifecycleStage::Live | _ => LifecycleStage::Live,
        };
        let Some(sha) = self.artifacts.first().map(|a| a.sha256) else {
            self.show_notice("Promote a render before advancing stage");
            return;
        };
        if let Ok(mut ledger) = Ledger::open(&self.vault.ledger_path()) {
            match ledger.advance_stage(
                &slug,
                next,
                Some(sha),
                "Human",
                &ClientRequestId::generate(),
            ) {
                Ok(_) => {
                    self.event_bus.notify_change();
                    self.refresh_from_ledger();
                    self.show_notice(format!("Project moved to {}", next.as_str()));
                }
                Err(e) => {
                    self.show_notice(format!("Stage gate held: {e}"));
                }
            }
        }
    }

    pub fn trigger_polish(&mut self) {
        if let (Some(slug), Some(media)) = (self.selected_slug.clone(), self.current_media_path()) {
            self.jobs.spawn_polish(self.vault.clone(), slug, media);
        }
    }

    pub fn trigger_parakeet(&mut self) {
        if let (Some(slug), Some(media)) = (self.selected_slug.clone(), self.current_media_path()) {
            self.jobs.spawn_parakeet(self.vault.clone(), slug, media);
        }
    }

    // Keep the original word index for source cuts, even across reordered clips.
    fn mapped_words(&self) -> Vec<(usize, usize, WordStamp)> {
        let tl = &self.timeline_history.current.timeline;
        if self.transcript_words.is_empty() {
            return Vec::new();
        }
        if tl.video_clips.is_empty() {
            return self
                .transcript_words
                .iter()
                .cloned()
                .enumerate()
                .map(|(index, word)| (index, 0, word))
                .collect();
        }
        let root = self.active_project_dir().unwrap_or_default();
        let source = root.join(
            self.transcript_source
                .as_ref()
                .unwrap_or(&tl.video_clips[0].asset_path),
        );
        let mut words = Vec::new();
        for (i, clip) in tl.video_clips.iter().enumerate() {
            if root.join(&clip.asset_path) != source {
                continue;
            }
            let speed = if clip.speed > 0.05 {
                f64::from(clip.speed)
            } else {
                1.0
            };
            let start = tl.clip_start_ms(i);
            let project = |ms: u64| {
                let offset = ms
                    .max(clip.source_in_ms)
                    .min(clip.source_out_ms)
                    .saturating_sub(clip.source_in_ms);
                (start as f64 + (offset as f64 / speed).round()) / 1000.
            };
            let first = self
                .transcript_words
                .partition_point(|word| (word.end_sec * 1000.).round() as u64 <= clip.source_in_ms);
            for (index, word) in self.transcript_words.iter().enumerate().skip(first) {
                if (word.start_sec * 1000.).round() as u64 >= clip.source_out_ms {
                    break;
                }
                let a = (word.start_sec * 1000.).round() as u64;
                let b = (word.end_sec * 1000.).round() as u64;
                if (clip.source_in_ms..clip.source_out_ms).contains(&a.midpoint(b)) {
                    let mut mapped = word.clone();
                    mapped.start_sec = project(a);
                    mapped.end_sec = project(b);
                    words.push((index, i, mapped));
                }
            }
        }
        words
    }

    pub fn edited_words(&self) -> Vec<WordStamp> {
        self.mapped_words()
            .into_iter()
            .map(|(_, _, word)| word)
            .collect()
    }

    pub fn edited_transcript(
        &self,
    ) -> (
        Vec<WordStamp>,
        std::collections::BTreeMap<usize, TranscriptGap>,
    ) {
        let mapped = self.mapped_words();
        let mut gaps = std::collections::BTreeMap::new();
        let threshold = vh_transcript::RoughCutConfig::default().max_silence_ms;
        if !self
            .timeline_history
            .current
            .timeline
            .video_clips
            .is_empty()
        {
            for (i, pair) in mapped.windows(2).enumerate() {
                let (left, clip, prev) = &pair[0];
                let (right, next_clip, next) = &pair[1];
                // A join can skip speech or a different recording. Only mark intact pauses.
                if clip != next_clip || *right != left + 1 {
                    continue;
                }
                let from = (self.transcript_words[*left].end_sec * 1000.).round() as u64;
                let to = (self.transcript_words[*right].start_sec * 1000.).round() as u64;
                let start_ms = (prev.end_sec * 1000.).round() as u64;
                let end_ms = (next.start_sec * 1000.).round() as u64;
                if to.saturating_sub(from) > threshold && start_ms < end_ms {
                    gaps.insert(
                        i,
                        TranscriptGap {
                            start_ms,
                            end_ms,
                            source: (from, to),
                            clip: *clip,
                        },
                    );
                }
            }
        }
        (mapped.into_iter().map(|(_, _, word)| word).collect(), gaps)
    }

    pub fn cut_transcript_gap(&mut self, index: usize, gap: TranscriptGap) {
        if self.edited_transcript().1.get(&index) == Some(&gap)
            && (gap.start_ms..gap.end_ms).contains(&self.playhead_ms)
            && let Some(range) = gap.padded_cut()
        {
            self.cut_transcript_range(gap.clip, range, "Cut silence");
        }
    }

    pub fn trigger_cut_at_playhead(&mut self) {
        let tl = &self.timeline_history.current.timeline;
        let Some(i) = tl.clip_index_at_ms(self.playhead_ms) else {
            self.show_notice("Select a word on a recording first");
            return;
        };
        let Some((index, _, _)) = self.mapped_words().into_iter().find(|(_, _, w)| {
            ((w.start_sec * 1000.).round() as u64..(w.end_sec * 1000.).round() as u64)
                .contains(&self.playhead_ms)
        }) else {
            self.show_notice("Click a transcript word first");
            return;
        };
        let word = &self.transcript_words[index];
        let range = (
            (word.start_sec * 1000.).round() as u64,
            (word.end_sec * 1000.).round() as u64,
        );
        self.cut_transcript_range(i, range, "Cut word");
    }

    fn cut_transcript_range(&mut self, i: usize, range: (u64, u64), label: &str) {
        if self.timeline_blocked {
            return;
        }
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let tl = &self.timeline_history.current.timeline;
        let asset = &tl.video_clips[i].asset_path;
        if self.transcript_source.as_ref().is_some_and(|src| {
            self.vault.project_dir(&slug).join(src) != self.vault.project_dir(&slug).join(asset)
        }) {
            self.show_notice("This word belongs to a different recording");
            return;
        }
        match tl.plan_source_cuts(asset, &[range], &vh_timeline::SourceCutOptions::default()) {
            Ok((next, report)) if report.changes_timeline() => {
                let rev = self.timeline_history.commit_timeline("Human", label, next);
                self.clip_filmstrips.clear();
                self.waveform_peaks.clear();
                self.finish_edit(&slug, label, rev, false);
            }
            Ok(_) => self.show_notice("No audio could be removed safely"),
            Err(e) => self.show_notice(redact_host_paths(&e.to_string())),
        }
    }

    pub fn locate_media(&mut self, old: PathBuf, cx: &mut Context<Self>) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let revision = self.timeline_history.current.revision;
        let root = self.vault.project_dir(&slug);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose replacement video".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = rx.await else {
                return;
            };
            let Some(src) = paths.pop() else { return };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let duration = Self::replacement_duration(&src)
                        .ok_or_else(|| std::io::Error::other("Choose a readable video file"))?;
                    crate::jobs::copy_recording_into_inputs(&root, &src)
                        .map(|path| (path, duration))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.selected_slug.as_ref() != Some(&slug) {
                    return;
                }
                if app.timeline_history.current.revision != revision {
                    app.show_notice("Timeline changed. Choose the file again.");
                } else if let Ok((path, duration)) = result {
                    app.replace_media(&slug, &old, Path::new(&path), duration);
                } else {
                    app.show_notice("Choose a readable video that can be copied into the project");
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn replacement_duration(src: &Path) -> Option<u64> {
        let raw = vh_media::probe_json(src).ok()?;
        let data: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let video = data["streams"].as_array()?.iter().find(|stream| {
            stream["codec_type"] == "video" && stream["disposition"]["attached_pic"] != 1
        })?;
        // A soundtrack can outlast the picture. Some containers only report a file duration.
        let seconds = video["duration"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| data["format"]["duration"].as_str()?.parse::<f64>().ok())?;
        let ms = (seconds * 1000.).round();
        (ms.is_finite() && ms >= 1. && ms < u64::MAX as f64).then_some(ms as u64)
    }

    fn replace_media(&mut self, slug: &ProjectSlug, old: &Path, new: &Path, duration: u64) {
        if self.timeline_blocked {
            return;
        }
        let tl = &self.timeline_history.current.timeline;
        if tl.is_track_locked("V1") {
            self.show_notice("Unlock Picture first");
            return;
        }
        let root = self.vault.project_dir(slug);
        let mut clips = tl
            .video_clips
            .iter()
            .rev()
            .filter(|clip| clip.asset_path == old)
            .peekable();
        if clips.peek().is_none() {
            return;
        }
        let mut ops = Vec::new();
        let (mut shorter, mut removed) = (0, 0);
        for clip in clips {
            let start = clip.source_in_ms;
            // Extra footage is available for manual trims without moving later cuts.
            let end = clip.source_out_ms.min(duration);
            let mut candidate = clip.clone();
            candidate.source_out_ms = end;
            if end <= start || candidate.effective_duration_ms() == 0 {
                ops.push(TimelineOp::DeleteClip {
                    clip_id: clip.clip_id.clone(),
                    ripple: true,
                });
                removed += 1;
            } else if end != clip.source_out_ms {
                ops.push(TimelineOp::TrimClip {
                    clip_id: clip.clip_id.clone(),
                    source_in_ms: start,
                    source_out_ms: end,
                });
                shorter += 1;
            }
        }

        // Stage standard trim and ripple operations before committing the path change.
        let mut staged = TimelineHistory::new(tl.clone());
        if !ops.is_empty() && staged.apply_ops("Human", "Fit replacement", &ops).is_err() {
            self.show_notice("Could not fit the replacement to these cuts");
            return;
        }
        let mut next = staged.current.timeline;
        for clip in &mut next.video_clips {
            if clip.asset_path == old {
                new.clone_into(&mut clip.asset_path);
            }
        }
        if self
            .selected_timeline_clip_id
            .as_ref()
            .is_some_and(|id| !next.video_clips.iter().any(|clip| &clip.clip_id == id))
        {
            self.selected_timeline_clip_id = None;
            if self.inspector_tab == InspectorTab::Clip {
                self.show_inspector(InspectorTab::Chat);
            }
        }
        self.chat_media_durations.insert(root.join(new), duration);
        self.clip_filmstrips.clear();
        self.waveform_peaks.clear();
        self.duration_ms = next.total_duration_ms();
        let rev = self
            .timeline_history
            .commit_timeline("Human", "Replace missing video", next);
        self.finish_edit(slug, "Replace missing video", rev, false);
        self.refresh_from_ledger();
        let mut changes = Vec::new();
        for (count, action) in [(shorter, "shortened"), (removed, "removed")] {
            if count > 0 {
                let noun = if count == 1 { "clip" } else { "clips" };
                changes.push(format!("{action} {count} {noun}"));
            }
        }
        if changes.is_empty() {
            self.show_notice("Replaced the video and kept all cuts.");
        } else {
            let last = changes.pop().expect("nonempty changes");
            let mut message = String::from("Replaced the video");
            for change in changes {
                message.push_str(", ");
                message.push_str(&change);
            }
            self.show_notice(format!("{message} and {last} to fit its length."));
        }
    }

    pub fn trigger_import(&mut self) {
        if let Some(slug) = self.ensure_project_for_import() {
            self.jobs.spawn_import_video(self.vault.clone(), slug);
        }
    }

    /// The project an import lands in. With none selected, a new project is created and
    /// opened so the import is never silently dropped.
    pub fn ensure_project_for_import(&mut self) -> Option<ProjectSlug> {
        if self.selected_slug.is_none() {
            self.create_new_project();
        }
        if self.selected_slug.is_none() {
            self.show_notice("Could not create a project for the import. Create one in Projects.");
        }
        self.selected_slug.clone()
    }

    pub fn trigger_deliver(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let title = self
            .projects
            .iter()
            .find(|p| p.slug == slug)
            .map_or_else(|| slug.to_string(), |p| p.title.clone());
        let mp4s: Vec<(PathBuf, ArtifactHash)> = self
            .artifacts
            .iter()
            .filter(|a| {
                std::path::Path::new(&a.rel_path)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
            })
            .map(|a| (self.vault.project_dir(&slug).join(&a.rel_path), a.sha256))
            .filter(|(p, _)| p.is_file())
            .collect();
        if mp4s.is_empty() {
            self.show_notice("No promoted MP4 deliverables to export");
            return;
        }
        self.jobs
            .spawn_deliver(self.vault.clone(), slug, title, mp4s);
    }

    pub fn trigger_contact_sheet(&mut self) {
        if let (Some(slug), Some(media)) = (self.selected_slug.clone(), self.current_media_path()) {
            self.jobs
                .spawn_contact_sheet(self.vault.clone(), slug, media);
        }
    }

    pub fn trigger_scaffold_engine(&mut self, engine: VideoEngineKind) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select or create a film project first");
            return;
        };
        let title = self
            .projects
            .iter()
            .find(|p| p.slug == slug)
            .map_or_else(|| slug.to_string(), |p| p.title.clone());
        self.jobs
            .spawn_scaffold_engine(self.vault.clone(), slug, engine, title);
    }

    pub fn worker_pool_available(&self) -> bool {
        self.worker_pool
            .as_ref()
            .is_some_and(BackgroundWorkerPool::is_available)
    }

    pub fn refresh_full_doctor(&mut self) {
        if self.huashu_doctor.probe_in_flight {
            self.show_notice("Studio Doctor refresh already in progress...");
            return;
        }
        self.doctor_probe_gen = self.doctor_probe_gen.wrapping_add(1);
        self.huashu_doctor.probe_in_flight = true;
        self.studio_doctor.set_pending(true);
        self.jobs.spawn_full_doctor(
            self.doctor_probe_gen,
            self.vault.clone(),
            self.jobs.guard_config.clone(),
            self.design_catalog.len(),
        );
        self.show_notice("Checking the editing tools...");
    }

    pub fn trigger_search_21st(&mut self, cx: &mut Context<Self>) {
        let q = self.search_21st_input.read(cx).value().trim().to_owned();
        let query = if q.is_empty() {
            "remotion video title".to_owned()
        } else {
            q
        };
        self.jobs.spawn_search_21st(query);
        cx.notify();
    }

    pub fn trigger_install_21st_component(&mut self, component_ref: &str) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select or create a film project first");
            return;
        };
        self.jobs
            .spawn_install_21st(self.vault.clone(), slug, component_ref.to_owned());
    }

    pub fn trigger_smoke_render_sandbox(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        self.jobs
            .spawn_smoke_render_sandbox(self.vault.clone(), slug);
    }

    pub fn trigger_init_flow_packet(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        let title = self
            .projects
            .iter()
            .find(|p| p.slug == slug)
            .map_or_else(|| slug.to_string(), |p| p.title.clone());
        let proj_dir = self.vault.project_dir(&slug);
        match init_flow_manifest(&proj_dir, &title, &self.scenes) {
            Ok(path) => {
                let valid_msg = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .map(|manifest| validate_flow_manifest(&manifest, &proj_dir))
                    .map_or_else(
                        || "saved".to_owned(),
                        |rep| format!("{} shot(s), valid: {}", rep.shot_count, rep.ok),
                    );
                self.refresh_from_ledger();
                self.show_notice(format!(
                    "Google Flow packet ready at flow/shots.json ({valid_msg})"
                ));
            }
            Err(e) => self.show_notice(format!("Flow packet init failed: {e}")),
        }
    }

    pub fn trigger_import_flow_clip(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        self.jobs.spawn_import_flow_clip(self.vault.clone(), slug);
    }

    pub fn apply_caption_fixes_and_export(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let work = self.vault.project_dir(&slug).join("work");
        // Avoid waiting behind an active writer on the UI thread. Publication
        // takes its own exclusive lock after staging the complete set.
        if let Ok(dir) = std::fs::File::open(&work) {
            if dir.try_lock().is_err() {
                self.show_notice("Transcript busy. Try exporting captions again.");
                return;
            }
            let _ = dir.unlock();
        }
        let mut words = self.transcript_words.clone();
        let fixes = apply_mishear_dictionary(&mut words);
        let doc = TranscriptDoc {
            cues: build_cues_2x42(&words),
            words,
            applied_fixes: fixes,
        };
        if let Err(error) = write_transcript_files(&work, &doc) {
            self.show_notice(format!("Caption export failed ({error})"));
            return;
        }
        self.transcript_words = doc.words;
        self.show_notice(format!("Re-exported captions ({fixes} fixes)"));
    }

    pub fn trigger_whisper_recheck_at_playhead(&mut self) {
        let Some(media) = self.current_media_path() else {
            self.show_notice("No active clip to recheck");
            return;
        };
        let start_sec = (self.playhead_ms as f64 / 1000.0).max(0.0);
        self.jobs.spawn_whisper_recheck(media, start_sec);
    }

    fn caption_file_exists(path: &std::path::Path) -> bool {
        vh_transcript::lock_transcript_parent(path).is_ok_and(|_lock| path.is_file())
    }

    pub fn trigger_burn_in_captions(&mut self) {
        let (Some(slug), Some(media)) = (self.selected_slug.clone(), self.current_media_path())
        else {
            self.show_notice("Select a film with a rendered clip first");
            return;
        };
        let ass_path = self.vault.project_dir(&slug).join("work").join("captions.ass");
        if !Self::caption_file_exists(&ass_path) {
            self.show_notice("Generate captions with Parakeet first to create work/captions.ass");
            return;
        }
        self.jobs
            .spawn_burn_in_captions(self.vault.clone(), slug, media, ass_path);
    }

    pub fn trigger_voice_only_polish(&mut self) {
        let Some(media) = self.current_media_path() else {
            self.show_notice("No active clip for voice-only polish");
            return;
        };
        self.jobs.spawn_voice_only_polish(media);
    }

    pub fn trigger_sync_test(&mut self) {
        let Some(media) = self.current_media_path() else {
            self.show_notice("No active clip for lip-sync grid");
            return;
        };
        let t0 = (self.playhead_ms as f64 / 1000.0).max(0.0);
        self.jobs.spawn_sync_test(media, t0);
    }

    pub fn trigger_scaffold_saas_motion(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select or create a film project first");
            return;
        };
        let title = self
            .projects
            .iter()
            .find(|p| p.slug == slug)
            .map_or_else(|| slug.to_string(), |p| p.title.clone());
        self.jobs
            .spawn_scaffold_saas_motion(self.vault.clone(), slug, title);
    }

    pub fn trigger_style_teardown(&mut self) {
        let (Some(slug), Some(media)) = (self.selected_slug.clone(), self.current_media_path())
        else {
            self.show_notice("No active clip for style teardown");
            return;
        };
        self.jobs
            .spawn_style_teardown(self.vault.clone(), slug, media);
    }

    pub fn trigger_automated_blind_critic(&mut self) {
        let (Some(slug), Some(media)) = (self.selected_slug.clone(), self.current_media_path())
        else {
            self.show_notice("No promoted clip available for blind critic");
            return;
        };
        let sha = self
            .artifacts
            .get(self.active_clip_idx)
            .or_else(|| self.artifacts.first())
            .map(|a| a.sha256);
        self.jobs
            .spawn_automated_blind_critic(self.vault.clone(), slug, media, sha);
    }

    pub fn trigger_sync_design_brain(&mut self) {
        let upstream = std::env::var_os("DESIGN_BRAIN_ROOT").map_or_else(
            || {
                let home =
                    std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
                home.join("Desktop")
                    .join("Best design skills and repos")
                    .join("design-brain")
            },
            PathBuf::from,
        );
        if !upstream.is_dir() {
            self.show_notice(format!(
                "Design Brain folder not found at {}",
                upstream.display()
            ));
            return;
        }
        self.jobs
            .spawn_sync_design_brain(self.vault.clone(), upstream);
    }

    pub fn open_active_project_folder(&mut self) {
        let dir = self.selected_slug.as_ref().map_or_else(
            || self.vault.root().to_path_buf(),
            |s| self.vault.project_dir(s),
        );
        if !dir.is_dir() {
            self.show_notice("Project folder does not exist on disk");
            return;
        }
        self.open_output(&dir);
    }

    pub fn open_output(&mut self, dir: &Path) {
        match Command::new("xdg-open").arg(dir).spawn() {
            Ok(mut child) => {
                // Reap `xdg-open` in a detached reaper thread so no zombie child remains.
                let _ = std::thread::Builder::new()
                    .name("vhp-xdg-reap".to_owned())
                    .spawn(move || {
                        let _ = child.wait();
                    });
                let label = dir.file_name().map_or_else(
                    || "project folder".to_owned(),
                    |n| n.to_string_lossy().into_owned(),
                );
                self.show_notice(format!("Opened {label}"));
            }
            Err(e) => {
                self.show_notice(format!(
                    "Could not open folder: {}",
                    redact_host_paths(&e.to_string())
                ));
            }
        }
    }

    pub fn trigger_export_nle_fcpxml(&mut self) {
        self.export_timeline_as(ExportPresetKind::ResolveFcpxml);
    }

    pub fn trigger_export_nle_otio(&mut self) {
        self.export_timeline_as(ExportPresetKind::OtioJson);
    }

    pub fn clean_staging_leftovers(&mut self) {
        let Some(slug) = self.selected_slug.clone() else {
            return;
        };
        let base = self.vault.project_dir(&slug);
        let mut removed = 0usize;
        for sub in ["deliverables", "work", "inputs", "reviews"] {
            removed += vh_polish::cleanup_stale_staging_files(&base.join(sub));
        }
        self.refresh_from_ledger();
        self.show_notice(format!(
            "Cleaned {removed} temporary .vh-stage-* staging file(s)"
        ));
    }

    pub fn export_youtube_packaging_pack(&mut self, cx: &mut Context<Self>) {
        let Some(slug) = self.selected_slug.clone() else {
            self.show_notice("Select a film project first");
            return;
        };
        let proj_dir = self.vault.project_dir(&slug);
        if !proj_dir.is_dir() {
            self.show_notice("Project folder missing");
            cx.notify();
            return;
        }
        let content =
            crate::views::packaging::build_full_packaging_markdown_for_app(self, &slug, cx);
        let deliv_dir = proj_dir.join("deliverables");
        let _ = std::fs::create_dir_all(&deliv_dir);
        let dest = deliv_dir.join("PACKAGING.md");
        match std::fs::write(&dest, content) {
            Ok(()) => {
                self.refresh_from_ledger();
                self.show_notice("Saved the packaging notes");
            }
            Err(e) => self.show_notice(format!(
                "Failed writing packaging pack: {}",
                redact_host_paths(&e.to_string())
            )),
        }
        cx.notify();
    }

    /// Focus-scoped keyboard handler: never hijacks text typing inside `Textarea` or `Input`.
    pub fn handle_global_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_palette_open && matches!(ev.keystroke.key.as_str(), "enter" | "up" | "down")
        {
            self.palette_key(ev.keystroke.key.as_str(), window, cx);
            return;
        }
        if ev.keystroke.modifiers.control && ev.keystroke.key == "k" {
            if self.command_palette_open {
                self.command_palette_open = false;
                window.focus(&self.focus_handle, cx);
            } else {
                self.open_search(window, cx);
            }
            cx.notify();
            return;
        }
        if ev.keystroke.modifiers.control
            && !ev.keystroke.modifiers.shift
            && !ev.keystroke.modifiers.alt
            && ev.keystroke.key == "n"
        {
            self.command_palette_open = false;
            crate::places::open_place(self, NavSection::Projects);
            window.focus(&self.start_input.read(cx).focus_handle(cx), cx);
            cx.notify();
            return;
        }
        if (ev.keystroke.modifiers.control
            || (cfg!(target_os = "macos") && ev.keystroke.modifiers.platform))
            && !ev.keystroke.modifiers.shift
            && !ev.keystroke.modifiers.alt
            && ev.keystroke.key == "b"
        {
            self.toggle_sidebar();
            cx.notify();
            return;
        }
        if ev.keystroke.modifiers.control && ev.keystroke.key == "end" {
            self.scroll_active_chat_to_bottom();
            cx.notify();
            return;
        }
        if ev.keystroke.modifiers.control
            && ev.keystroke.key == "f"
            && self.active_section == NavSection::Conversation
        {
            self.in_chat_search_open = !self.in_chat_search_open;
            if self.in_chat_search_open {
                let focus = self.in_chat_search_input.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
            cx.notify();
            return;
        }
        if ev.keystroke.key == "escape" {
            // Escape only dismisses overlays and menus. It never stops a running agent: that
            // is the visible Stop button, so a stray key press cannot throw away a run.
            let palette_was_open = self.command_palette_open;
            let check_was_open = self.final_check_open;
            if self.dismiss_on_escape() {
                if (palette_was_open && !self.command_palette_open) || check_was_open {
                    let root = self.focus_handle.clone();
                    window.focus(&root, cx);
                }
                cx.notify();
            }
            return;
        }

        // Guard: if any text input currently holds focus, never run NLE single-key shortcuts.
        let input_focused = self.text_input_focused(window, cx);
        if input_focused {
            return;
        }
        if ev.keystroke.key == "tab"
            && !ev.keystroke.modifiers.control
            && !ev.keystroke.modifiers.alt
            && !ev.keystroke.modifiers.platform
        {
            if ev.keystroke.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.notify();
            return;
        }
        self.handle_unfocused_key(ev, cx);
    }

    /// The highlighted palette row for this query, kept inside the list.
    pub fn palette_selected_index(&self, query: &str, len: usize) -> usize {
        if self.palette_selected.0 != query {
            return 0;
        }
        self.palette_selected.1.min(len.saturating_sub(1))
    }

    /// Up and Down move the palette highlight; Enter runs the highlighted row.
    pub fn palette_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.command_input.read(cx).value().to_string();
        let items = crate::views::shell::overlays::palette_items(self, &query);
        let current = self.palette_selected_index(&query, items.len());
        match key {
            "up" => self.palette_selected = (query, current.saturating_sub(1)),
            "down" => {
                let next = (current + 1).min(items.len().saturating_sub(1));
                self.palette_selected = (query, next);
            }
            _ => {
                if let Some(item) = items.into_iter().nth(current) {
                    crate::views::shell::overlays::run_palette_action(
                        self,
                        item.action,
                        window,
                        cx,
                    );
                }
            }
        }
        cx.notify();
    }

    /// Whether the person is typing in any text box of the app, so single-key edit
    /// shortcuts (space, s, f, Backspace...) must not fire.
    pub fn text_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.sidebar
            .edit
            .as_ref()
            .is_some_and(|e| e.2.read(cx).focus_handle(cx).is_focused(window))
            || self
                .new_conv_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .conv_reply_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .start_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .redo_note_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || crate::views::media_bin::earshot_prompt_focused(window, cx)
            || self
                .docked_chat_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .edit_message_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .conv_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .conv_rename_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .command_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .design_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .in_chat_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .pkg_title_a_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .pkg_title_alt_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .search_21st_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            || self
                .media_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
    }

    fn handle_unfocused_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        if let Some((path, title, playhead_ms, duration_ms)) = self
            .chat_video_player
            .as_ref()
            .filter(|p| p.expanded_lightbox)
            .map(|p| {
                (
                    p.path.clone(),
                    p.title.clone(),
                    p.playhead_ms,
                    p.duration_ms,
                )
            })
        {
            match ev.keystroke.key.as_str() {
                "space" => {
                    self.chat_video_toggle_play(path, title, true);
                    cx.notify();
                }
                "left" => {
                    let target = playhead_ms.saturating_sub(1_000);
                    self.chat_video_seek(target);
                    cx.notify();
                }
                "right" => {
                    let target = if duration_ms > 0 {
                        playhead_ms.saturating_add(1_000).min(duration_ms)
                    } else {
                        playhead_ms.saturating_add(1_000)
                    };
                    self.chat_video_seek(target);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if self.lightbox_image.is_some() || self.lightbox_pending_path.is_some() {
            match ev.keystroke.key.as_str() {
                "left" => {
                    self.lightbox_step(-1);
                    cx.notify();
                }
                "right" => {
                    self.lightbox_step(1);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }

        let in_review = !self.export_modal_open
            && !self.sidebar.archive_open
            && !self.final_check_open
            && self.film_tab == FilmTab::Review
            && (self.active_section == NavSection::Studio
                || (self.active_section == NavSection::Conversation && self.split_studio_open));
        if !in_review {
            return;
        }

        match ev.keystroke.key.as_str() {
            "space" => {
                self.toggle_play();
                cx.notify();
            }
            "j" => {
                self.seek_to(self.playhead_ms.saturating_sub(1_000));
                cx.notify();
            }
            "k" => {
                if self.is_playing {
                    self.toggle_play();
                    cx.notify();
                }
            }
            "l" => {
                self.seek_to(self.playhead_ms.saturating_add(1_000));
                cx.notify();
            }
            "i" => {
                self.range_start_ms = Some(self.playhead_ms);
                self.show_notice("Marked In point");
                cx.notify();
            }
            "o" => {
                self.range_end_ms = Some(self.playhead_ms);
                self.show_notice("Marked Out point");
                cx.notify();
            }
            "s" if !ev.keystroke.modifiers.control => {
                self.timeline_split_at_playhead();
                cx.notify();
            }
            "f" if !ev.keystroke.modifiers.control => {
                self.fullscreen_preview = !self.fullscreen_preview;
                cx.notify();
            }
            "delete" | "backspace" => {
                self.timeline_delete_selected_clip();
                cx.notify();
            }
            "z" if ev.keystroke.modifiers.control && ev.keystroke.modifiers.shift => {
                self.timeline_redo();
                cx.notify();
            }
            "z" if ev.keystroke.modifiers.control => {
                if self.timeline_history.can_undo() {
                    self.timeline_undo();
                } else {
                    self.undo_overlay();
                }
                cx.notify();
            }
            _ => {}
        }
    }

    /// Non-blocking 100ms background poll driving playback, jobs, live IPC `StudioEventBus`,
    /// and streaming `vh-runtime` chat runs.
    /// Hands ownership of the `StudioEventBus` receiver to the dedicated 0 Hz event-driven
    /// background listener in `main.rs`.
    pub fn take_bus_rx(&mut self) -> Option<Receiver<StudioEvent>> {
        self.bus_rx.take()
    }

    /// Registers the shutdown flag for the dedicated 0 Hz IPC wake thread so dropping `StudioApp`
    /// stops the thread cleanly without leaking it.
    pub fn attach_ipc_shutdown(&mut self, stop: Arc<std::sync::atomic::AtomicBool>) {
        self.ipc_wake_stop = Some(stop);
    }

    pub(crate) fn background_wake(&self) -> Arc<BackgroundWake> {
        Arc::clone(&self.bg_wake)
    }

    /// Returns `true` when playback, scrubbing frame decodes, streaming chat, or background jobs need 25fps polling.
    pub fn has_active_background_work(&self) -> bool {
        self.volume_changed.is_some()
            || self.refreshing()
            || self.timeline_saver.has_pending()
            || self.is_playing
            || self.timeline_scrub_start.is_some()
            || self.jobs.has_pending_frame_decodes()
            || self
                .chat_video_player
                .as_ref()
                .is_some_and(|p| p.is_playing)
            || self.chat_audio_preview.is_some()
            || !self.active_runs.is_empty()
            || self.steering.needs_poll()
            || self.jobs.active_job.is_some()
            || !self.chat_media_pending.is_empty()
            || self.export_in_progress
            || self.director_assembling
            || self.huashu_doctor.probe_in_flight
            || self.transcription_setup.is_some()
            || self.skill_install_in_flight
    }

    /// Runs the local `clipnic install --target all --json` binary in a background job (never
    /// mutates `~/.claude.json`, `~/.codex/config.toml`, or `~/.gemini/config/mcp_config.json`).
    pub fn trigger_install_studio_skill(&mut self) {
        if self.skill_install_in_flight {
            self.show_notice("Studio skill installation already in progress...");
            return;
        }
        self.skill_install_in_flight = true;
        let vh_bin = resolve_sibling_vh_bin();
        self.jobs
            .spawn_install_studio_skill(self.vault.clone(), vh_bin);
        self.show_notice("Installing Studio Skill across targets (MCP configs untouched)...");
    }

    /// Applies one live `StudioEvent` delivered over the 0 Hz `StudioEventBus`.
    pub fn apply_studio_event(&mut self, studio_ev: StudioEvent) {
        if let StudioEvent::OpenProjectRequested { slug }
        | StudioEvent::SeekTimelineRequested { slug, .. }
        | StudioEvent::SuggestionBatchPosted { slug, .. } = &studio_ev
            && !self.projects.iter().any(|p| p.slug == *slug)
        {
            self.refresh.deferred.push(studio_ev);
            self.refresh_from_ledger();
            return;
        }
        self.apply_known_event(studio_ev);
    }

    fn apply_known_event(&mut self, studio_ev: StudioEvent) {
        match studio_ev {
            StudioEvent::PlanUpdated {
                project_slug,
                scene_count,
            } => {
                self.show_notice(format!(
                    "Plan updated for {} ({scene_count} scenes)",
                    self.project_title(&project_slug)
                ));
                self.sidebar.target = Some(project_slug);
                self.refresh_from_ledger();
            }
            StudioEvent::PreviewReady { project_slug, .. } => {
                self.loaded_media_sha = None;
                self.show_notice(format!(
                    "Preview ready for {}",
                    self.project_title(&project_slug)
                ));
                self.sidebar.target = Some(project_slug);
                self.refresh_from_ledger();
            }
            StudioEvent::QuestionAsked { project_slug, .. } => {
                self.show_notice(format!(
                    "Decision needed for {}",
                    self.project_title(&project_slug)
                ));
                self.sidebar.target = Some(project_slug);
                self.refresh_from_ledger();
            }
            StudioEvent::ApprovalDecided { .. } => {
                self.refresh_from_ledger();
            }
            StudioEvent::CriticVerdictRecorded {
                project_slug,
                status,
                ..
            } => {
                self.show_notice(format!(
                    "Review for {} is {}",
                    self.project_title(&project_slug),
                    status.as_str()
                ));
                self.sidebar.target = Some(project_slug);
                self.refresh_from_ledger();
            }
            StudioEvent::RenderJobUpdated {
                project_slug,
                status,
                ..
            } => {
                self.show_notice(format!(
                    "Render {status} for {}",
                    self.project_title(&project_slug)
                ));
                self.sidebar.target = Some(project_slug);
                self.refresh_from_ledger();
            }
            StudioEvent::TimelineUpdated { project_slug, .. } => {
                if self.selected_slug.as_ref() == Some(&project_slug) {
                    self.reload_active_project_timeline(&project_slug);
                } else {
                    let title = self
                        .projects
                        .iter()
                        .find(|project| project.slug == project_slug)
                        .map(|project| project.title.trim())
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| project_slug.as_str());
                    self.show_notice(format!("Agent updated {title}"));
                    self.sidebar.target = Some(project_slug);
                }
            }
            StudioEvent::FocusRequested => {
                // Handle silently: IPC focus should raise the window without popping a status toast.
            }
            StudioEvent::OpenProjectRequested { slug } => {
                if self.projects.iter().any(|p| p.slug == slug) {
                    self.open_studio_for_project(&slug, FilmTab::Review);
                    self.show_notice(format!("Opened {}", self.project_title(&slug)));
                } else {
                    self.show_notice("Project unavailable");
                }
            }
            StudioEvent::SeekTimelineRequested { slug, position_ms } => {
                if !self.projects.iter().any(|p| p.slug == slug) {
                    self.show_notice("Project unavailable");
                    return;
                }
                if self.selected_slug.as_ref() != Some(&slug) {
                    self.select_project(&slug);
                }
                let total_ms = self.effective_total_duration_ms();
                let clamped = if total_ms > 0 {
                    position_ms.min(total_ms)
                } else {
                    position_ms
                };
                self.seek_to(clamped);
            }
            StudioEvent::SuggestionBatchPosted { slug, batch_id } => {
                if !self.projects.iter().any(|p| p.slug == slug) {
                    self.show_notice("Project unavailable");
                    return;
                }
                if let Some(pending) = load_staged_suggestion_batch(&self.vault, &slug, &batch_id) {
                    let count = pending.ops.len();

                    crate::views::timeline_view::set_pending_suggestion_batch(pending);
                    if self.selected_slug.as_ref() != Some(&slug) {
                        self.select_project(&slug);
                    }
                    self.show_notice(format!("Timeline suggestions ready ({count})"));
                } else {
                    self.show_notice("Could not load suggestions");
                }
            }
            StudioEvent::PackagingUpdated { slug } => {
                crate::views::packaging::invalidate_packaging_draft(slug.as_str());
                self.refresh_from_ledger();
                self.show_notice(format!(
                    "Packaging updated for {}",
                    self.project_title(&slug)
                ));
                self.sidebar.target = Some(slug);
            }
            StudioEvent::TaskEvent {
                task_id,
                status,
                step,
                degraded,
            } => {
                self.jobs
                    .record_external_task_event(&task_id, &status, &step, degraded);
                self.show_notice(if degraded {
                    "Task needs attention"
                } else {
                    "Task updated"
                });
            }
        }
    }

    fn mark_external_edits(&mut self, hist: &TimelineHistory) {
        let prior = &self.timeline_history.current.timeline;
        let prev_video: HashMap<_, _> = prior
            .video_clips
            .iter()
            .enumerate()
            .map(|(i, clip)| (&clip.clip_id, (i, clip)))
            .collect();
        let prev_audio: HashMap<_, _> = prior
            .audio_tracks
            .iter()
            .map(|track| (&track.track_id, track))
            .collect();
        let helper = hist
            .current
            .helper
            .as_deref()
            .filter(|id| self.ai_roles.iter().any(|role| role.id == *id))
            .map(AgentId::new);
        {
            let mut mark = |id: &str| {
                self.agent_touched_clips.insert(id.to_owned());
                if let Some(agent) = &helper {
                    self.steering
                        .chips
                        .insert(id.to_owned(), (agent.clone(), Instant::now()));
                } else {
                    self.steering.chips.remove(id);
                }
            };
            for (i, clip) in hist.current.timeline.video_clips.iter().enumerate() {
                if prev_video.get(&clip.clip_id) != Some(&(i, clip)) {
                    mark(&clip.clip_id);
                }
            }
            for track in &hist.current.timeline.audio_tracks {
                if prev_audio.get(&track.track_id) != Some(&track) {
                    mark(&track.track_id);
                }
            }
        }
    }

    fn reload_active_project_timeline(&mut self, slug: &ProjectSlug) {
        if self.timeline_saver.has_pending_for(slug) {
            self.flush_timeline_saves();
        }
        if self.timeline_warning.is_some() {
            return;
        }
        let proj_dir = self.vault.project_dir(slug);
        if !proj_dir.is_dir() {
            return;
        }
        let tl_path = TimelineHistory::timeline_file(&proj_dir);
        let Ok(tl_meta) = std::fs::symlink_metadata(&tl_path) else {
            return;
        };
        if tl_meta.file_type().is_symlink() || !tl_meta.file_type().is_file() {
            return;
        }
        let hist = match TimelineHistory::load_if_exists(&proj_dir) {
            Ok(Some(history)) => history,
            Ok(None) => return,
            Err(error) => {
                self.block_timeline(&error);
                return;
            }
        };
        self.timeline_file_mtime = tl_meta.modified().ok();
        self.mark_external_edits(&hist);
        {
            self.timeline_saver.bump_epoch();
            self.timeline_saver.clear_own_writes(slug);
            self.timeline_history = hist;
            crate::views::timeline_view::sync_ui_track_flags_from_timeline(
                &self.timeline_history.current.timeline,
            );
            self.queue_missing_overlay_image_thumbs(slug);
            let tl_dur = self.timeline_history.current.timeline.total_duration_ms();
            if tl_dur > 0 {
                self.duration_ms = tl_dur;
            }
            self.request_timeline_media(slug);
        }
        self.refresh_from_ledger();
        self.seek_to_internal(self.playhead_ms.min(self.effective_total_duration_ms()));
    }

    pub fn tick_background(&mut self) -> bool {
        let mut dirty = self.poll_video_open();
        dirty |= self.poll_steers();
        dirty |= self.poll_timeline_saves();
        dirty |= self.poll_refresh();
        if self.active_section == NavSection::Studio {
            self.poll_production();
        }

        if self.is_playing {
            let now = Instant::now();
            let dt_ms = self.last_play_tick.map_or(40.0, |prev| {
                (now.duration_since(prev).as_secs_f64() * 1000.0).clamp(10.0, 200.0)
            });
            self.last_play_tick = Some(now);
            let step_ms = (dt_ms * f64::from(self.playback_speed)).round().max(10.0) as u64;
            let total_ms = self.effective_total_duration_ms();
            let next = self.playhead_ms.saturating_add(step_ms);

            let end_ms = self.range_end_ms.unwrap_or(total_ms).min(total_ms);
            if self.range_start_ms.is_some_and(|start| start >= end_ms) {
                self.stop_playback_streams();
            } else if next >= end_ms {
                if self.loop_playback && end_ms > 0 {
                    self.playhead_ms = self.range_start_ms.unwrap_or(0);
                    self.start_playback_streams();
                } else {
                    self.playhead_ms = end_ms;
                    self.stop_playback_streams();
                }
            } else {
                self.playhead_ms = next;
                if let Some((clip_id, _, _)) = self.resolve_playback_target(self.playhead_ms)
                    && self.stream_player_active_clip.as_deref() != Some(clip_id.as_str())
                {
                    self.start_playback_streams();
                }
                if let Some(raw_frame) = self.stream_player.latest_frame()
                    && let Some(img) = decode_bgra_to_render_image(raw_frame)
                {
                    self.frame_image = Some(img);
                }
                if let Some(err) = self.stream_player.last_error()
                    && self.last_stream_error_shown.as_deref() != Some(err.as_str())
                {
                    let redacted = redact_host_paths(&err);
                    self.last_stream_error_shown = Some(err);
                    self.show_notice(format!("Playback error: {redacted}"));
                }
            }
            dirty = true;
        }

        let mut chat_stream_notice: Option<String> = None;
        if let Some(ref mut player) = self.chat_video_player
            && player.is_playing
            && !player.scrubbing
        {
            let now = Instant::now();
            let dt_ms = player.last_tick.map_or(40, |prev| {
                let elapsed = now.duration_since(prev).as_millis();
                u64::try_from(elapsed).unwrap_or(200).clamp(10, 200)
            });
            player.last_tick = Some(now);
            player.playhead_ms = player.playhead_ms.saturating_add(dt_ms);

            if let Some(raw_frame) = self.chat_stream_player.latest_frame()
                && let Some(img) = decode_bgra_to_render_image(raw_frame)
            {
                player.current_frame = Some(img);
            }
            if let Some(err) = self.chat_stream_player.last_error()
                && self.last_chat_stream_error_shown.as_deref() != Some(err.as_str())
            {
                let redacted = redact_host_paths(&err);
                self.last_chat_stream_error_shown = Some(err);
                chat_stream_notice = Some(format!("Chat video playback error: {redacted}"));
            }

            if player.duration_ms > 0 && player.playhead_ms >= player.duration_ms {
                player.is_playing = false;
                player.playhead_ms = 0;
                player.last_tick = None;
                player.current_frame = None;
                self.chat_stream_player.stop();
                self.chat_audio_player.stop();
            }
            dirty = true;
        }
        if let Some(notice) = chat_stream_notice {
            self.show_notice(notice);
        }

        if let Some(finished) = self.chat_audio_preview.as_ref().map(|preview| {
            preview.duration_ms > 0
                && preview.started_at.elapsed().as_millis() >= u128::from(preview.duration_ms)
        }) {
            if finished {
                self.chat_audio_stop();
            }
            dirty = true;
        }

        self.flush_volume(Instant::now());

        // Drain any live MCP 2.0 / Unix socket events if `bus_rx` has not been moved to the
        // dedicated 0 Hz background listener (such as inside headless GPUI unit tests).
        let mut pending_bus_events = Vec::new();
        if let Some(ref rx) = self.bus_rx {
            while let Ok(studio_ev) = rx.try_recv() {
                pending_bus_events.push(studio_ev);
            }
        }
        for studio_ev in pending_bus_events {
            self.apply_studio_event(studio_ev);
            dirty = true;
        }

        // Poll all concurrent native streaming chat runs (bounded per run per tick).
        let prev_run_media_counts: Vec<(u64, usize, usize)> = self
            .active_runs
            .iter()
            .map(|(&run_id, run)| (run_id, run.changed_files.len(), run.artifact_cards.len()))
            .collect();
        let prev_changed_counts: Vec<(u64, usize)> =
            if !self.active_runs.is_empty() && !self.knowledge_doc_cache.is_empty() {
                self.active_runs
                    .iter()
                    .map(|(&run_id, run)| (run_id, run.changed_files.len()))
                    .collect()
            } else {
                Vec::new()
            };
        let (runs_dirty, mut completed_turns) = drain_active_runs_tick(
            &mut self.active_runs,
            &mut self.conv_active_run,
            self.active_conversation_id.as_ref(),
            &self.vault.ledger_path(),
            self.vault.root(),
            &self.diagnostics,
        );
        if runs_dirty {
            dirty = true;
            // Refresh cached live media refs off `render()` whenever changed_files or artifact_cards grow.
            let mut new_media_to_preview: Vec<ChatMediaRef> = Vec::new();
            let active_proj_dir = self.active_project_dir();
            for (run_id, prev_files, prev_cards) in prev_run_media_counts {
                let conv_slug_opt = self
                    .active_runs
                    .get(&run_id)
                    .and_then(|r| self.effective_conv_project_slug(&r.conv_id));
                let proj_root = conv_slug_opt
                    .as_ref()
                    .map(|s| self.vault.project_dir(s))
                    .or_else(|| active_proj_dir.clone());
                if let Some(run) = self.active_runs.get_mut(&run_id)
                    && (run.changed_files.len() != prev_files
                        || run.artifact_cards.len() != prev_cards)
                {
                    let artifact_paths: Vec<String> = run
                        .artifact_cards
                        .iter()
                        .filter_map(|c| c.preview_path.clone())
                        .collect();
                    let resolved = extract_local_media_refs(
                        "",
                        &run.changed_files,
                        &artifact_paths,
                        proj_root.as_deref(),
                    );
                    new_media_to_preview.extend(resolved.iter().cloned());
                    run.live_media_refs = resolved;
                }
            }
            if !new_media_to_preview.is_empty() {
                self.queue_missing_chat_media_previews(&new_media_to_preview);
            }

            // Smoothly detect project slugs created/touched during unlinked conversations so
            // Studio Stage, Timeline, and the scoped asset watcher follow live agent work.
            let mut newly_detected: Vec<(ConversationId, ProjectSlug)> = Vec::new();
            let mut needs_watcher_sync = false;
            for run in self.active_runs.values() {
                if let Some(existing_slug) = self.effective_conv_project_slug(&run.conv_id) {
                    if !self.jobs.has_live_watcher(&existing_slug)
                        && self.vault.project_dir(&existing_slug).is_dir()
                    {
                        needs_watcher_sync = true;
                    }
                } else if let Some(detected) = detect_project_slug_from_run(self.vault.root(), run)
                {
                    newly_detected.push((run.conv_id.clone(), detected));
                    needs_watcher_sync = true;
                }
            }
            if !newly_detected.is_empty() {
                let mut need_ledger_refresh = false;
                let mut auto_select_slug: Option<ProjectSlug> = None;
                for (cid, slug) in newly_detected {
                    self.run_detected_project.insert(cid.clone(), slug.clone());
                    if !self.projects.iter().any(|p| p.slug == slug) {
                        need_ledger_refresh = true;
                    }
                    let is_focused_conv = self.active_conversation_id.as_ref() == Some(&cid);
                    if (is_focused_conv || self.selected_slug.is_none())
                        && (self.active_section == NavSection::Studio
                            || self.split_studio_open
                            || self.selected_slug.is_none())
                    {
                        auto_select_slug = Some(slug);
                    }
                }
                if need_ledger_refresh {
                    self.refresh_from_ledger();
                }
                if let Some(slug) = auto_select_slug
                    && self.selected_slug.as_ref() != Some(&slug)
                {
                    self.select_project(&slug);
                }
            }
            if needs_watcher_sync {
                self.sync_active_live_watchers();
            }

            if !prev_changed_counts.is_empty() {
                let mut evicted_knowledge_doc = false;
                for (run_id, prev_len) in prev_changed_counts {
                    if let Some(run) = self.active_runs.get(&run_id) {
                        for changed in run.changed_files.iter().skip(prev_len) {
                            let direct = Path::new(changed);
                            if self.knowledge_doc_cache.remove(direct).is_some() {
                                self.knowledge_doc_cache_order.retain(|p| p != direct);
                                evicted_knowledge_doc = true;
                            }
                            if !direct.is_absolute() {
                                let joined = self.vault.root().join(direct);
                                if self.knowledge_doc_cache.remove(&joined).is_some() {
                                    self.knowledge_doc_cache_order.retain(|p| p != &joined);
                                    evicted_knowledge_doc = true;
                                }
                            }
                        }
                    }
                }
                if evicted_knowledge_doc {
                    self.preload_selected_wiki_doc();
                }
            }
        }
        if !completed_turns.is_empty()
            || (!self.steering.waiting.is_empty()
                && self.steering.helpers.len() < Self::helper_limit())
        {
            self.refresh_from_ledger();
            let mut finished = HashSet::new();
            // A helper can finish in the same tick. Resolve the lead before any handoff.
            completed_turns.sort_by_key(|turn| self.steering.helpers.contains(&turn.run_id));
            let mut ready = Vec::new();
            for turn in completed_turns {
                let conv_id = turn.conv_id;
                self.steering.open.remove(&turn.run_id);
                let helper = self.steering.helpers.remove(&turn.run_id);
                if helper && !turn.cancelled && turn.status != MessageStatus::Completed {
                    self.steering.failures.insert(turn.message_id.clone());
                }
                if helper && let Some(round) = self.rounds.get_mut(&conv_id) {
                    use vh_runtime::protocol::TaskStatus;
                    let status = if turn.cancelled {
                        TaskStatus::Cancelled
                    } else if turn.timed_out {
                        TaskStatus::TimedOut
                    } else if turn.status == MessageStatus::Completed {
                        TaskStatus::Ok
                    } else {
                        TaskStatus::FailedRetryable
                    };
                    if let Some(prompt) = round.finish(
                        turn.agent_id.as_str(),
                        status,
                        turn.error.as_deref().unwrap_or(&turn.saved_body),
                    ) && let Some(conv) =
                        self.conversations.iter().find(|c| c.id == conv_id).cloned()
                    {
                        self.launch_specialist(&conv, &turn.agent_id, Some(prompt));
                    }
                } else if !helper {
                    if let Some(round) = self.rounds.get_mut(&conv_id) {
                        if round.synthesizing {
                            self.rounds.remove(&conv_id);
                            self.pending_team_queues.remove(&conv_id);
                        } else if turn.status != MessageStatus::Completed {
                            self.rounds.remove(&conv_id);
                            self.pending_team_queues.remove(&conv_id);
                            self.cancel_helpers_for_conv(&conv_id);
                        } else {
                            round.lead_done = true;
                        }
                    } else if turn.status != MessageStatus::Completed {
                        self.pending_team_queues.remove(&conv_id);
                    }
                    if let Some((_, body)) = self.conv_round_leads.get_mut(&conv_id) {
                        body.push_str(turn.agent_id.as_str());
                        body.push_str(": ");
                        body.push_str(&turn.saved_body);
                        body.push('\n');
                    }
                }
                if !helper && self.active_conversation_id.as_ref() == Some(&conv_id)
                    && self.last_round_lead_body.is_empty()
                {
                    self.last_round_lead_body.clone_from(&turn.saved_body);
                }

                if finished.insert(conv_id.clone()) {
                    ready.push(conv_id);
                }
            }
            ready.extend(
                self.steering
                    .waiting
                    .drain()
                    .filter(|id| finished.insert(id.clone())),
            );
            'advance: for conv_id in ready {
                if self.rounds.contains_key(&conv_id)
                    && let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id).cloned()
                {
                    // Fill every free slot, even while the lead or another helper runs.
                    while let Some(queue) = self.pending_team_queues.get_mut(&conv_id) {
                        if self.steering.helpers.len() >= Self::helper_limit() {
                            self.steering.waiting.insert(conv_id);
                            continue 'advance;
                        }
                        let next = queue.pop_front();
                        if queue.is_empty() {
                            self.pending_team_queues.remove(&conv_id);
                        }
                        if let Some(agent) = next {
                            self.launch_specialist(&conv, &agent, None);
                        }
                    }
                    if self.is_conv_running(&conv_id) {
                        continue;
                    }
                    let round = self.rounds.get_mut(&conv_id).unwrap();
                    let lead = AgentId::new(&round.lead);
                    if let Some(prompt) = round.synthesis(&self.conv_round_leads[&conv_id].1) {
                        self.launch_native_chat_run_for_agent(&conv, &lead, &prompt, None, None);
                        if self.is_conv_running(&conv_id) {
                            continue;
                        }
                        self.rounds.remove(&conv_id);
                    }
                }
                if self.is_conv_running(&conv_id) {
                    continue;
                }
                let next_agent = self
                    .pending_team_queues
                    .get_mut(&conv_id)
                    .and_then(VecDeque::pop_front);
                if self
                    .pending_team_queues
                    .get(&conv_id)
                    .is_some_and(VecDeque::is_empty)
                {
                    self.pending_team_queues.remove(&conv_id);
                }

                if let Some(next_agent) = next_agent
                    && let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id).cloned()
                {
                    let target_role = self.role_by_id(&next_agent).map_or_else(
                        || next_agent.as_str().to_owned(),
                        |r| format!("{} ({})", r.name, r.role),
                    );
                    let (lead_name, lead_body) = self
                        .conv_round_leads
                        .get(&conv_id)
                        .cloned()
                        .unwrap_or_else(|| {
                            (
                                self.last_round_lead_name.clone(),
                                self.last_round_lead_body.clone(),
                            )
                        });
                    let handoff_prompt =
                        build_handoff_context(&lead_name, &lead_body, &target_role);
                    self.launch_native_chat_run_for_agent(
                        &conv,
                        &next_agent,
                        &handoff_prompt,
                        None,
                        None,
                    );
                } else {
                    self.conv_round_leads.remove(&conv_id);
                    if self
                        .queued_stop_armed
                        .as_ref()
                        .is_some_and(|(c, _)| c == &conv_id)
                    {
                        self.queued_stop_armed = None;
                    }
                    let next_queued = self
                        .queued_messages
                        .get_mut(&conv_id)
                        .and_then(VecDeque::pop_front);
                    if self
                        .queued_messages
                        .get(&conv_id)
                        .is_some_and(VecDeque::is_empty)
                    {
                        self.queued_messages.remove(&conv_id);
                    }
                    if let Some(queued) = next_queued
                        && let Some(conv) =
                            self.conversations.iter().find(|c| c.id == conv_id).cloned()
                    {
                        self.dispatch_conversation_user_turn(
                            &conv,
                            &queued.body,
                            &queued.attachments,
                            queued.studio.as_ref(),
                            queued.timeline_tag.as_ref(),
                        );
                    }
                }
            }
            self.sync_active_live_watchers();
            dirty = true;
        }

        // Poll background media/render jobs.
        let job_events = self.jobs.poll_events(self.export_handle.as_ref());
        for ev in job_events {
            if !matches!(ev, BackgroundJobEvent::ProductionRead { .. }) {
                dirty = true;
            }
            match ev {
                BackgroundJobEvent::Started { label } => {
                    self.show_notice(format!("Running: {label}"));
                }
                BackgroundJobEvent::Finished { message, .. } => {
                    self.show_notice(message);
                    self.loaded_media_sha = None;
                    self.refresh_from_ledger();
                }
                BackgroundJobEvent::TranscriptReady {
                    slug,
                    media_path,
                    words,
                    applied_fixes,
                } => {
                    if self.selected_slug.as_ref() != Some(&slug) {
                        continue;
                    }
                    self.transcript_source = Some(media_path);
                    self.transcript_words = words;
                    self.show_notice(format!(
                        "Captions exported with {applied_fixes} corrections"
                    ));
                }
                BackgroundJobEvent::Failed { label, error } => {
                    // Only fixed operation names may cross the log boundary.
                    let operation = if label.starts_with("Import ")
                        || label.starts_with("Copy recording into ")
                    {
                        "import"
                    } else if label.starts_with("Parakeet GPU transcript for ")
                        || label.starts_with("Whisper phrase recheck ")
                    {
                        "transcribe"
                    } else {
                        "job"
                    };
                    vh_core::failure::record(self.vault.root(), "app", operation, None);
                    let summary = match operation {
                        "import" => "Could not import the recording",
                        "transcribe" => "Could not transcribe this recording",
                        _ => "Could not finish this task",
                    };
                    let reason = redact_host_paths(&error)
                        .split_whitespace()
                        .map(|word| {
                            if word.contains(['/', '\\']) {
                                "<local>"
                            } else {
                                word
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    if reason.is_empty() {
                        self.show_notice(summary);
                    } else {
                        let short: String = reason.chars().take(120).collect();
                        // The status bar strips details after a colon in failure notices.
                        self.show_notice(format!("{summary}. {short}"));
                    }
                }
                BackgroundJobEvent::ExportFailed { slug, error, .. } => {
                    vh_core::failure::record(self.vault.root(), "app", "export", None);
                    if self
                        .export_owner
                        .as_ref()
                        .is_some_and(|owner| owner != &slug)
                    {
                        continue;
                    }
                    self.export_handle = None;
                    self.export_owner = None;
                    self.export_in_progress = false;
                    self.export_error =
                        (self.selected_slug.as_ref() == Some(&slug)).then(|| error.clone());
                    self.show_notice("Could not export the video");
                    self.sidebar.target = Some(slug);
                }
                BackgroundJobEvent::DiskFallbackVideoReady {
                    slug,
                    revision,
                    videos,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug) {
                        self.fallback_disk_video = videos.first().cloned();
                        let proj_dir = self.vault.project_dir(&slug);
                        if !self.timeline_blocked
                            && self.timeline_history.current.revision == revision
                            && self
                                .timeline_history
                                .current
                                .timeline
                                .video_clips
                                .is_empty()
                            && !videos.is_empty()
                            && proj_dir.is_dir()
                        {
                            let ops: Vec<TimelineOp> = videos
                                .iter()
                                .map(|p| {
                                    let label = p.file_stem().map_or_else(
                                        || "clip".to_owned(),
                                        |s| s.to_string_lossy().into_owned(),
                                    );
                                    TimelineOp::AddClip {
                                        asset_path: p.clone(),
                                        label,
                                        duration_ms: 5_000,
                                        insert_at: None,
                                    }
                                })
                                .collect();
                            if self
                                .timeline_history
                                .apply_ops("System", "Discovered project videos on disk", &ops)
                                .is_ok()
                            {
                                self.save_timeline(&slug);
                                for clip in &self.timeline_history.current.timeline.video_clips {
                                    if let Some(abs) =
                                        resolve_confined_project_media(&proj_dir, &clip.asset_path)
                                    {
                                        self.jobs.spawn_probe_timeline_clip_duration(
                                            slug.clone(),
                                            self.timeline_history.current.revision,
                                            clip.clip_id.clone(),
                                            abs,
                                            false,
                                        );
                                    }
                                }
                                let tl_dur =
                                    self.timeline_history.current.timeline.total_duration_ms();
                                if tl_dur > 0 {
                                    self.duration_ms = tl_dur;
                                }
                                self.request_timeline_media(&slug);
                            }
                        }
                        if self.frame_image.is_none() {
                            self.request_stage_frame_for_playhead(&slug);
                        }
                    }
                }
                BackgroundJobEvent::FrameReady {
                    generation,
                    slug,
                    image,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug)
                        && generation
                            == self
                                .jobs
                                .frame_generation
                                .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        self.frame_image = Some(image);
                    }
                }
                BackgroundJobEvent::PortraitsReady(map) => {
                    self.portraits = map;
                }
                BackgroundJobEvent::ContactSheetReady { slug, path, image } => {
                    if self.selected_slug.as_ref() == Some(&slug) {
                        self.latest_contact_sheet = Some((path, image));
                    }
                }
                BackgroundJobEvent::MediaAssetsReady {
                    slug,
                    sha256,
                    peaks,
                    prev_frame,
                    qa_first,
                    qa_last,
                    qa_eyes,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug)
                        && self.loaded_media_sha == Some(sha256)
                    {
                        if let Some(p) = peaks
                            && self
                                .timeline_history
                                .current
                                .timeline
                                .video_clips
                                .is_empty()
                        {
                            self.waveform_peaks = p;
                        }
                        self.prev_frame_image = prev_frame;
                        self.qa_first_img = qa_first;
                        self.qa_last_img = qa_last;
                        self.qa_eyes_img = qa_eyes;
                    }
                }
                BackgroundJobEvent::DoctorReady(mut report) => {
                    report.telemetry = guard_telemetry(&self.jobs.guard_config);
                    self.media_doctor = report;
                }
                BackgroundJobEvent::DesignCraftSynced {
                    catalog,
                    docs,
                    summary,
                } => {
                    let hydrated = load_hydrated_design_picks(&self.vault);
                    self.design_catalog = if hydrated.is_empty() {
                        catalog
                    } else {
                        hydrated
                    };
                    self.design_docs = docs;
                    self.show_notice(summary);
                }
                BackgroundJobEvent::CriticCompleted { slug, verdict } => {
                    self.show_notice(format!(
                        "Lens blind critic on `{slug}`: {} ({} flag(s))",
                        verdict.status.as_str(),
                        verdict.slop_flags.len()
                    ));
                    self.refresh_from_ledger();
                }
                BackgroundJobEvent::FullDoctorReady {
                    probe_gen,
                    studio,
                    vault_health,
                    huashu,
                    fframes,
                    remotion,
                    worker_pool,
                    workers,
                    nvenc_supported,
                } => {
                    if probe_gen == self.doctor_probe_gen {
                        self.studio_doctor = studio;
                        self.vault_health = vault_health.map(|health| *health);
                        self.huashu_doctor = *huashu;
                        self.fframes_doctor = fframes;
                        self.remotion_doctor = remotion;
                        self.worker_pool = Some(worker_pool);
                        self.active_workers = workers;
                        self.nvenc_supported = nvenc_supported;
                        if !self.nvenc_initialized {
                            self.export_use_nvenc = nvenc_supported;
                            self.nvenc_initialized = true;
                        }
                    }
                }
                BackgroundJobEvent::FullDoctorFailed { probe_gen } => {
                    if probe_gen == self.doctor_probe_gen {
                        self.huashu_doctor.probe_in_flight = false;
                        self.studio_doctor.set_pending(false);
                        self.show_notice("Check interrupted. Click Re-check to retry.");
                    }
                }
                BackgroundJobEvent::Search21stReady(hits) => {
                    let count = hits.len();
                    self.search_21st_results = hits;
                    self.show_notice(format!("Loaded {count} 21st.dev video component result(s)"));
                }
                BackgroundJobEvent::FilmstripReady {
                    slug,
                    revision,
                    clip_id,
                    tiles,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug)
                        && self.timeline_history.current.revision == revision
                    {
                        self.clip_filmstrips.insert(clip_id, tiles);
                    }
                }
                BackgroundJobEvent::ProductionRead { slug, production } => {
                    dirty |= self.handle_production_read(slug, production.map(|p| *p));
                }
                BackgroundJobEvent::ProductionStarted { slug, result } => {
                    self.handle_production_started(slug, result);
                    dirty = true;
                }
                BackgroundJobEvent::RecordingSaved {
                    slug,
                    rel_path,
                    result,
                } => {
                    dirty = true;
                    if let Err(failure) = result {
                        self.recording_failure(&slug, *failure);
                        self.show_notice("Could not add this recording");
                    } else {
                        self.recording_offers.insert(slug.clone(), rel_path);
                        if self.selected_slug.as_ref() == Some(&slug) {
                            self.refresh_from_ledger();
                        }
                    }
                }
                BackgroundJobEvent::RecordingCopied {
                    slug,
                    rel_path,
                    duration_ms,
                    is_audio,
                } => {
                    self.handle_recording_copied(&slug, &rel_path, duration_ms, is_audio);
                }
                BackgroundJobEvent::ScorecardReady {
                    slug,
                    revision,
                    card,
                    check,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug)
                        && revision != self.timeline_history.current.revision
                    {
                        self.scorecard_jobs.remove(&slug);
                        self.request_scorecard(&slug);
                        continue;
                    }
                    match check {
                        Some(v) => {
                            self.check_verdicts.insert(slug.clone(), v);
                        }
                        None => {
                            self.check_verdicts.remove(&slug);
                        }
                    }
                    self.handle_scorecard_ready(&slug, card);
                }
                BackgroundJobEvent::MediaBinThumbReady {
                    slug,
                    rel_path,
                    image,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug) {
                        self.media_bin_thumbs.insert(rel_path, image);
                    }
                }
                BackgroundJobEvent::ExportCancelled { .. } => {}
                BackgroundJobEvent::ExportProgress(job, prog) => {
                    if !self
                        .export_handle
                        .as_ref()
                        .is_some_and(|current| current.same_job(&job))
                    {
                        continue;
                    }
                    self.export_progress = prog.clamp(0.0, 1.0);
                }
                BackgroundJobEvent::ExportFinished {
                    slug,
                    path,
                    message,
                    ..
                } => {
                    self.last_exports.insert(slug.clone(), path);
                    if self
                        .export_owner
                        .as_ref()
                        .is_some_and(|owner| owner != &slug)
                    {
                        continue;
                    }
                    self.export_handle = None;
                    self.export_owner = None;
                    self.export_in_progress = false;
                    self.export_progress = 1.0;
                    self.export_error = None;
                    if self.selected_slug.as_ref() != Some(&slug) {
                        self.show_notice(format!("Exported {}", self.project_title(&slug)));
                        self.sidebar.target = Some(slug);
                        continue;
                    }
                    self.export_result = true;
                    self.export_modal_open = true;
                    self.loaded_media_sha = None;
                    self.refresh_from_ledger();
                    self.show_notice(message);
                }
                BackgroundJobEvent::TranscriptionSetup { message, finished } => {
                    if finished {
                        self.transcription_setup = None;
                        self.refresh_full_doctor();
                        self.show_notice(message);
                    } else {
                        self.transcription_setup = Some(message);
                    }
                }
                BackgroundJobEvent::StudioSkillInstalled { message } => {
                    self.skill_install_in_flight = false;
                    self.connect_agent.mark_probe_stale();
                    self.show_notice(message);
                }
                BackgroundJobEvent::StudioSkillInstallFailed { message } => {
                    self.skill_install_in_flight = false;
                    vh_core::failure::record(self.vault.root(), "app", "install", None);
                    self.show_notice(message);
                }
                BackgroundJobEvent::StitchedWaveformReady {
                    slug,
                    revision,
                    peaks,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug)
                        && self.timeline_history.current.revision == revision
                    {
                        self.waveform_peaks = peaks;
                    }
                }
                BackgroundJobEvent::VisualQcReady {
                    slug,
                    revision,
                    summary,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug)
                        && self.timeline_history.current.revision == revision
                        && self.shell.picture_check.as_ref() == Some(&(slug.clone(), revision))
                    {
                        let msg = format!(
                            "Visual QC: {} black, {} frozen, {} safe-zone, {} secret warning(s)",
                            summary.black_frame_count,
                            summary.frozen_frame_count,
                            summary.safe_zone_breaches.len(),
                            summary.secret_warnings.len()
                        );
                        self.visual_qc_summary = Some(summary);
                        self.show_notice(msg);
                    }
                }
                BackgroundJobEvent::PexelsSearchReady(items) => {
                    let count = items.len();
                    self.pexels_results = items;
                    self.show_notice(format!("Loaded {count} Pexels stock result(s)"));
                }
                BackgroundJobEvent::CacheReportReady(report) => {
                    let mb = report.reclaimed_bytes as f64 / 1_048_576.0;
                    let verb = if report.dry_run {
                        "reclaimable"
                    } else {
                        "moved to .trash"
                    };
                    self.cache_report = Some(report);
                    self.show_notice(format!("Cache audit: {mb:.1} MB {verb}"));
                }
                BackgroundJobEvent::ChatMediaPreviewReady {
                    path,
                    image,
                    duration_ms,
                    dimensions,
                } => {
                    self.chat_media_pending.remove(&path);
                    if let Some(dur) = duration_ms {
                        self.chat_media_durations.insert(path.clone(), dur);
                        if let Some(ref mut player) = self.chat_video_player
                            && player.path == path
                            && player.duration_ms == 0
                        {
                            player.duration_ms = dur;
                        }
                        if let Some(ref mut audio_prev) = self.chat_audio_preview
                            && audio_prev.path == path
                            && audio_prev.duration_ms == 0
                        {
                            audio_prev.duration_ms = dur;
                        }
                    }
                    if let Some(dims) = dimensions {
                        self.chat_media_dimensions.insert(path.clone(), dims);
                    }
                    if let Some(img) = image {
                        self.cache_chat_media_thumb(path.clone(), Arc::clone(&img));
                        // Pin active timeline V2 image overlays in dedicated cache so chat LRU cannot evict them.
                        if let Some(slug) = self.selected_slug.as_ref() {
                            let proj_dir = self.vault.project_dir(slug);
                            let is_overlay = self
                                .timeline_history
                                .current
                                .timeline
                                .overlays
                                .iter()
                                .any(|ov| {
                                    ov.kind == OverlayKind::Image
                                        && resolve_confined_project_media(
                                            &proj_dir,
                                            Path::new(ov.source_or_text.trim()),
                                        )
                                        .is_some_and(|p| p == path)
                                });
                            if is_overlay {
                                self.stage_overlay_thumbs
                                    .insert(path.clone(), Arc::clone(&img));
                            }
                        }
                        let pending_matches = self.lightbox_pending_path.as_ref() == Some(&path)
                            || self.lightbox_gallery.get(self.lightbox_gallery_idx) == Some(&path);
                        if pending_matches && self.lightbox_image.is_none() {
                            self.lightbox_pending_path = None;
                            self.lightbox_image = Some((path.clone(), Arc::clone(&img)));
                        }
                        if let Some(ref mut player) = self.chat_video_player
                            && player.path == path
                            && player.current_frame.is_none()
                        {
                            player.current_frame = Some(img);
                        }
                    } else if self.lightbox_pending_path.as_ref() == Some(&path) {
                        self.lightbox_pending_path = None;
                    }
                }
                BackgroundJobEvent::ChatVideoFrameReady {
                    path,
                    timestamp_ms,
                    image,
                } => {
                    if let Some(ref mut player) = self.chat_video_player
                        && player.path == path
                        && (!player.is_playing || player.scrubbing)
                        && timestamp_ms.abs_diff(player.playhead_ms) <= 500
                    {
                        player.current_frame = Some(image);
                    }
                }
                BackgroundJobEvent::LiveAgentAssetDetected {
                    slug,
                    kind,
                    path,
                    duration_ms,
                    preview_image,
                    label,
                } => {
                    self.handle_live_agent_asset_detected(
                        &slug,
                        kind,
                        path,
                        duration_ms,
                        preview_image,
                        &label,
                    );
                }
                BackgroundJobEvent::TimelineMediaDurationReady {
                    slug,
                    revision,
                    clip_id,
                    is_audio,
                    duration_ms,
                } => {
                    if revision != self.timeline_history.current.revision {
                        continue;
                    }
                    self.apply_probed_timeline_media_duration(
                        &slug,
                        &clip_id,
                        is_audio,
                        duration_ms,
                    );
                }
                BackgroundJobEvent::StoryboardLoaded {
                    slug,
                    generation,
                    storyboard,
                    validation,
                    error,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug)
                        && generation == self.director_storyboard_gen
                    {
                        self.hybrid_storyboard = storyboard;
                        self.director_validation = validation;
                        if let Some(ref sb) = self.hybrid_storyboard {
                            self.director_selected_shot_idx = self
                                .director_selected_shot_idx
                                .min(sb.shots.len().saturating_sub(1));
                        } else {
                            self.director_selected_shot_idx = 0;
                        }
                        if let Some(err) = error {
                            self.show_notice(format!("Storyboard load warning: {err}"));
                        }
                    }
                }
                BackgroundJobEvent::StoryboardSaved {
                    slug,
                    generation,
                    validation,
                    error,
                } => {
                    if self.selected_slug.as_ref() == Some(&slug)
                        && generation == self.director_storyboard_gen
                    {
                        if error.is_none() {
                            self.director_last_saved_gen = generation;
                        }
                        if let Some(rep) = validation {
                            self.director_validation = Some(rep);
                        }
                        if let Some(err) = error {
                            self.show_notice(format!("Storyboard save warning: {err}"));
                        }
                    }
                }
                BackgroundJobEvent::StoryboardAssembled {
                    slug,
                    generation,
                    assembly_id,
                    validation,
                    result,
                } => {
                    let is_active_request = self.active_director_assembly.as_ref().is_some_and(
                        |(active_slug, active_id)| {
                            active_slug == &slug && *active_id == assembly_id
                        },
                    );
                    if is_active_request {
                        self.active_director_assembly = None;
                        self.director_assembling = false;
                    }
                    if is_active_request && self.selected_slug.as_ref() == Some(&slug) {
                        if generation == self.director_storyboard_gen {
                            if let Some(rep) = validation {
                                self.director_validation = Some(rep);
                            }
                            match result {
                                Ok(payload) => {
                                    let summary = payload.summary;
                                    if let Some(hist) = payload.timeline_history {
                                        self.timeline_saver.bump_epoch();
                                        self.timeline_saver.clear_own_writes(&slug);
                                        self.timeline_history = hist;
                                        self.timeline_file_mtime = payload.timeline_mtime;
                                        self.clip_filmstrips.clear();
                                        crate::views::timeline_view::sync_ui_track_flags_from_timeline(
                                            &self.timeline_history.current.timeline,
                                        );
                                        let tl_dur = self
                                            .timeline_history
                                            .current
                                            .timeline
                                            .total_duration_ms();
                                        if tl_dur > 0 {
                                            self.duration_ms = tl_dur;
                                        }
                                        let has_sel = self
                                            .selected_timeline_clip_id
                                            .as_deref()
                                            .is_some_and(|id| {
                                                self.timeline_history
                                                    .current
                                                    .timeline
                                                    .video_clips
                                                    .iter()
                                                    .any(|c| c.clip_id == id)
                                            });
                                        if !has_sel {
                                            self.selected_timeline_clip_id = None;
                                        }
                                        // Queue off-thread previews using paths pre-resolved on the assembly worker
                                        // (zero UI-thread symlink_metadata / canonicalize / is_file calls).
                                        if !payload.resolved_overlay_images.is_empty() {
                                            let overlay_refs: Vec<ChatMediaRef> = payload
                                                .resolved_overlay_images
                                                .into_iter()
                                                .map(|path| {
                                                    let display_name =
                                                        path.file_name().map_or_else(
                                                            || "overlay".to_owned(),
                                                            |n| n.to_string_lossy().into_owned(),
                                                        );
                                                    ChatMediaRef {
                                                        path,
                                                        kind: ChatMediaKind::Image,
                                                        display_name,
                                                    }
                                                })
                                                .collect();
                                            self.queue_missing_chat_media_previews(&overlay_refs);
                                        }
                                        self.submit_timeline_media(
                                            &slug,
                                            payload.resolved_video_clips,
                                        );
                                        self.selected_live_still_path = None;
                                        self.user_locked_stage_frame = false;
                                        let clamped_ms = self
                                            .playhead_ms
                                            .min(self.effective_total_duration_ms());
                                        self.playhead_ms = clamped_ms;
                                        if let Some(preview_media) = payload.first_preview_media {
                                            let vf_extra = self
                                                .timeline_history
                                                .current
                                                .timeline
                                                .video_clips
                                                .first()
                                                .and_then(build_clip_preview_vf);
                                            let max_width =
                                                crate::views::timeline_view::read_ui_state()
                                                    .preview_quality
                                                    .preview_max_width();
                                            self.jobs.request_frame_filtered(
                                                slug.clone(),
                                                preview_media,
                                                0,
                                                max_width,
                                                vf_extra,
                                            );
                                        }
                                        self.show_notice(format!(
                                            "Assembled {} V1 beat(s), {} V2 overlay(s), {} SFX, {} caption(s) (rev {})",
                                            summary.v1_clip_count,
                                            summary.v2_overlay_count,
                                            summary.sounds_clip_count,
                                            summary.caption_count,
                                            summary.timeline_revision
                                        ));
                                    } else {
                                        self.show_notice(format!(
                                            "Assembled timeline on disk (rev {}), but failed to reload into Studio view.",
                                            summary.timeline_revision
                                        ));
                                    }
                                }
                                Err(err) => {
                                    self.show_notice(format!("Storyboard assembly blocked: {err}"));
                                }
                            }
                        } else {
                            self.show_notice("Storyboard changed. Click Assemble Timeline again.");
                        }
                    }
                }
            }
        }
        dirty
    }

    fn handle_live_agent_asset_detected(
        &mut self,
        slug: &ProjectSlug,
        kind: LiveAgentAssetKind,
        path: PathBuf,
        duration_ms: Option<u64>,
        preview_image: Option<Arc<RenderImage>>,
        label: &str,
    ) {
        let filename = path
            .file_name()
            .map_or_else(|| label.to_owned(), |n| n.to_string_lossy().into_owned());
        if let Some(dur) = duration_ms
            && dur >= 100
        {
            self.chat_media_durations.insert(path.clone(), dur);
        }
        if let Some(ref img) = preview_image {
            self.cache_chat_media_thumb(path.clone(), Arc::clone(img));
        }

        match kind {
            LiveAgentAssetKind::Still => {
                let Some(img) = preview_image else {
                    return;
                };
                self.touch_live_run_media_slug(slug);
                let stills = self.live_run_media.entry(slug.clone()).or_default();
                let canon_new = canonical_or_abs_path(&path);
                if let Some(existing) = stills.iter_mut().find(|s| s.canonical_path == canon_new) {
                    existing.image = Arc::clone(&img);
                    label.clone_into(&mut existing.label);
                } else {
                    stills.push(LiveAgentStill {
                        path: path.clone(),
                        canonical_path: canon_new,
                        label: label.to_owned(),
                        image: Arc::clone(&img),
                    });
                    if stills.len() > 12 {
                        let excess = stills.len() - 12;
                        stills.drain(0..excess);
                    }
                }
                let updated_list = stills.clone();
                if self.selected_slug.as_ref() == Some(slug) {
                    self.live_agent_stills = updated_list;
                    if !self.user_locked_stage_frame && !self.is_playing {
                        self.selected_live_still_path = None;
                        self.frame_image = Some(img);
                    }
                }
            }
            LiveAgentAssetKind::Audio => {
                if self.selected_slug.as_ref() != Some(slug) {
                    self.queue_pending_live_timeline_asset(
                        slug,
                        PendingLiveTimelineAsset {
                            kind,
                            path,
                            duration_ms,
                            preview_image: None,
                            label: label.to_owned(),
                        },
                    );
                    return;
                }
                if self.timeline_blocked {
                    return;
                }
                let proj_dir = self.vault.project_dir(slug);
                let canon_new = canonical_or_abs_path(&path);
                let existing_id = self
                    .timeline_history
                    .current
                    .timeline
                    .audio_tracks
                    .iter()
                    .find(|t| {
                        let abs = if t.asset_path.is_absolute() {
                            t.asset_path.clone()
                        } else {
                            proj_dir.join(&t.asset_path)
                        };
                        canonical_or_abs_path(&abs) == canon_new
                    })
                    .map(|t| t.track_id.clone());

                if let Some(track_id) = existing_id {
                    if let Some(dur) = duration_ms
                        && dur >= 100
                        && let Some(tr) = self
                            .timeline_history
                            .current
                            .timeline
                            .audio_tracks
                            .iter_mut()
                            .find(|t| t.track_id == track_id)
                    {
                        tr.duration_ms = dur;
                        self.save_timeline(slug);
                    }
                    self.agent_touched_clips.insert(track_id);
                    return;
                }

                // A new audio file is never put on the timeline by the watcher: agents and
                // people add tracks on purpose through timeline operations.
                self.note_live_media_outside_timeline(slug, &filename);
            }
            LiveAgentAssetKind::Video => {
                if self.selected_slug.as_ref() != Some(slug) {
                    self.queue_pending_live_timeline_asset(
                        slug,
                        PendingLiveTimelineAsset {
                            kind,
                            path,
                            duration_ms,
                            preview_image,
                            label: label.to_owned(),
                        },
                    );
                    return;
                }
                if self.timeline_blocked {
                    return;
                }
                let proj_dir = self.vault.project_dir(slug);
                let canon_new = canonical_or_abs_path(&path);
                let existing_id = self
                    .timeline_history
                    .current
                    .timeline
                    .video_clips
                    .iter()
                    .find(|c| {
                        let abs = if c.asset_path.is_absolute() {
                            c.asset_path.clone()
                        } else {
                            proj_dir.join(&c.asset_path)
                        };
                        canonical_or_abs_path(&abs) == canon_new
                    })
                    .map(|c| c.clip_id.clone());

                if let Some(clip_id) = existing_id {
                    self.clip_filmstrips.remove(&clip_id);
                    if let Some(dur) = duration_ms
                        && dur >= 100
                        && let Some(clip) = self
                            .timeline_history
                            .current
                            .timeline
                            .video_clips
                            .iter_mut()
                            .find(|c| c.clip_id == clip_id)
                        && clip.source_in_ms == 0
                    {
                        clip.source_out_ms = dur;
                        self.save_timeline(slug);
                    }
                    let tl_dur = self.timeline_history.current.timeline.total_duration_ms();
                    if tl_dur > 0 {
                        self.duration_ms = tl_dur;
                    }
                    self.agent_touched_clips.insert(clip_id);
                    self.request_timeline_media(slug);
                    if let Some(img) = preview_image
                        && !self.user_locked_stage_frame
                        && !self.is_playing
                    {
                        self.frame_image = Some(img);
                    } else {
                        self.request_stage_frame_for_playhead(slug);
                    }
                    self.show_notice(format!("Agent rendered video: {filename}"));
                    return;
                }

                // A new video file only reaches the media list and the live preview. The
                // watcher sees every intermediate an agent writes under `work/`, so adding them
                // to the timeline would pollute the edit.
                if let Some(img) = preview_image
                    && !self.user_locked_stage_frame
                    && !self.is_playing
                {
                    self.frame_image = Some(img);
                }
                self.note_live_media_outside_timeline(slug, &filename);
            }
            LiveAgentAssetKind::TimelineJson => {
                if self.selected_slug.as_ref() != Some(slug) {
                    self.queue_pending_live_timeline_asset(
                        slug,
                        PendingLiveTimelineAsset {
                            kind,
                            path,
                            duration_ms: None,
                            preview_image: None,
                            label: label.to_owned(),
                        },
                    );
                    return;
                }
                if self.timeline_saver.has_pending_for(slug) {
                    let _ = self.poll_timeline_saves();
                    if self.timeline_saver.has_pending_for(slug) {
                        return;
                    }
                }
                let disk_mtime = std::fs::metadata(&path)
                    .ok()
                    .and_then(|m| m.modified().ok());
                if disk_mtime.is_some() && disk_mtime == self.timeline_file_mtime {
                    return;
                }
                self.reload_active_project_timeline(slug);
            }
        }
    }

    /// Records that the live watcher found a media file that no timeline clip uses: the media
    /// list is rescanned so the file shows up there, and the timeline is left as it is.
    fn note_live_media_outside_timeline(&mut self, slug: &ProjectSlug, filename: &str) {
        self.refresh_media_bin(slug);
        self.show_notice(format!("New media ready: {filename}"));
    }

    fn refresh_media_bin(&mut self, slug: &ProjectSlug) {
        self.media_bin_assets = self.vault.scan_project_media_bin(slug).unwrap_or_default();
        self.queue_bin_thumbs(slug);
    }

    fn queue_bin_thumbs(&self, slug: &ProjectSlug) {
        let pending_bin_thumbs: Vec<(String, PathBuf)> = self
            .media_bin_assets
            .iter()
            .filter(|a| !self.media_bin_thumbs.contains_key(&a.rel_path))
            .map(|a| (a.rel_path.clone(), a.abs_path.clone()))
            .collect();
        if !pending_bin_thumbs.is_empty() {
            self.jobs
                .spawn_load_media_bin_thumbs(slug.clone(), pending_bin_thumbs);
        }
    }

    /// Starts a background scorecard evaluation for `slug`, or marks one to follow the job
    /// already in flight, so repeated refreshes never stack evaluations.
    fn request_scorecard(&mut self, slug: &ProjectSlug) {
        if let Some(rerun) = self.scorecard_jobs.get_mut(slug) {
            *rerun = true;
            return;
        }
        self.scorecard_jobs.insert(slug.clone(), false);
        self.jobs.spawn_evaluate_scorecard(
            self.vault.clone(),
            slug.clone(),
            self.timeline_history.current.revision,
        );
    }

    fn handle_scorecard_ready(&mut self, slug: &ProjectSlug, card: Option<Box<Scorecard>>) {
        let rerun = self.scorecard_jobs.remove(slug).unwrap_or(false);
        if let Some(card) = card {
            if self.scout_check_pending.remove(slug) {
                self.show_notice(format!(
                    "Scout quality check: {}/{} ({})",
                    card.total_score, card.max_score, card.grade
                ));
            }
            self.scorecards.insert(slug.clone(), *card);
        } else if self.scout_check_pending.remove(slug) {
            self.show_notice("Scout quality check could not evaluate this project");
        }
        if rerun {
            self.request_scorecard(slug);
        }
    }

    fn touch_live_run_media_slug(&mut self, slug: &ProjectSlug) {
        const MAX_LIVE_MEDIA_PROJECTS: usize = 4;
        self.live_run_media_order.retain(|s| s != slug);
        self.live_run_media_order.push_back(slug.clone());
        while self.live_run_media.len() >= MAX_LIVE_MEDIA_PROJECTS {
            let evict_pos = self.live_run_media_order.iter().position(|candidate| {
                candidate != slug
                    && self.selected_slug.as_ref() != Some(candidate)
                    && !self.jobs.has_live_watcher(candidate)
            });
            let Some(pos) = evict_pos else {
                break;
            };
            if let Some(evicted) = self.live_run_media_order.remove(pos) {
                self.live_run_media.remove(&evicted);
                self.pending_live_timeline_assets.remove(&evicted);
            }
        }
    }

    fn queue_pending_live_timeline_asset(
        &mut self,
        slug: &ProjectSlug,
        asset: PendingLiveTimelineAsset,
    ) {
        self.touch_live_run_media_slug(slug);
        let list = self
            .pending_live_timeline_assets
            .entry(slug.clone())
            .or_default();
        let canon = canonical_or_abs_path(&asset.path);
        if let Some(existing) = list
            .iter_mut()
            .find(|a| a.kind == asset.kind && canonical_or_abs_path(&a.path) == canon)
        {
            *existing = asset;
        } else {
            list.push(asset);
            if list.len() > 16 {
                let excess = list.len() - 16;
                list.drain(0..excess);
            }
        }
    }

    fn apply_probed_timeline_media_duration(
        &mut self,
        slug: &ProjectSlug,
        clip_id: &str,
        is_audio: bool,
        duration_ms: u64,
    ) {
        if self.timeline_blocked {
            return;
        }
        if self.selected_slug.as_ref() != Some(slug) || duration_ms < 100 {
            return;
        }
        let proj_dir = self.vault.project_dir(slug);
        let mut changed = false;
        if is_audio {
            if let Some(track) = self
                .timeline_history
                .current
                .timeline
                .audio_tracks
                .iter_mut()
                .find(|t| t.track_id == clip_id)
            {
                let abs = if track.asset_path.is_absolute() {
                    track.asset_path.clone()
                } else {
                    proj_dir.join(&track.asset_path)
                };
                self.chat_media_durations.insert(abs, duration_ms);
                if track.duration_ms != duration_ms {
                    track.duration_ms = duration_ms;
                    changed = true;
                }
            }
        } else if let Some(clip) = self
            .timeline_history
            .current
            .timeline
            .video_clips
            .iter_mut()
            .find(|c| c.clip_id == clip_id)
        {
            let abs = if clip.asset_path.is_absolute() {
                clip.asset_path.clone()
            } else {
                proj_dir.join(&clip.asset_path)
            };
            self.chat_media_durations.insert(abs, duration_ms);
            if clip.source_in_ms == 0 && clip.source_out_ms != duration_ms {
                clip.source_out_ms = duration_ms;
                changed = true;
            }
        }
        if changed {
            self.save_timeline(slug);
            let tl_dur = self.timeline_history.current.timeline.total_duration_ms();
            if tl_dur > 0 {
                self.duration_ms = tl_dur;
            }
            if !is_audio {
                self.clip_filmstrips.remove(clip_id);
                self.request_timeline_media(slug);
            }
        }
    }
}

impl Drop for StudioApp {
    fn drop(&mut self) {
        if self.volume_changed.is_some() {
            self.save_preferences();
        }
        self.flush_timeline_saves();
        if self.timeline_warning.is_none() {
            self.timeline_saver.remove_idle_journal();
        }
        self.timeline_saver.shutdown();
        self.jobs.shutdown_exports();
        if let Some(ref stop) = self.ipc_wake_stop {
            stop.store(true, std::sync::atomic::Ordering::Release);
            // Publish a wakeup event so a thread parked in `ipc_rx.recv()` exits immediately.
            self.event_bus.publish(StudioEvent::FocusRequested);
        }
        let active_entries: Vec<ActiveChatRun> =
            self.active_runs.drain().map(|(_, run)| run).collect();
        self.conv_active_run.clear();
        self.pending_team_queues.clear();

        let mut mirrored_convs: Vec<ConversationId> = Vec::new();
        if !active_entries.is_empty() {
            let mut ledger = Ledger::open(&self.vault.ledger_path()).ok();
            for run in active_entries {
                run.handle.cancel();
                let _ = self.diagnostics.log_run_cancel(
                    &run.run_id.to_string(),
                    run.engine.as_str(),
                    run.model.as_deref(),
                    run.session_id.as_deref(),
                    "application shutdown",
                );
                if let Some(ref mut l) = ledger {
                    let _ = l.upsert_streaming_message(
                        &run.message_id,
                        build_run_message_params(&run, MessageStatus::Interrupted, None),
                    );
                }
                if !mirrored_convs.contains(&run.conv_id) {
                    mirrored_convs.push(run.conv_id);
                }
            }
            drop(ledger);
            for conv_id in &mirrored_convs {
                self.mirror_conversation_to_markdown(conv_id);
            }
        }

        self.jobs.stop_all_live_watchers();
        self.stream_player.stop();
        self.audio_playback.stop();
        self.chat_stream_player.stop();
        self.chat_audio_player.stop();
    }
}

fn canonical_or_abs_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Pure in-memory path normalization (zero syscalls) mapping `/home/` <-> `/var/home/`
/// aliases into one comparable key for render-time checks.
fn normalize_path_alias_in_memory(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix("/var/home/") {
        format!("/home/{rest}")
    } else {
        raw.into_owned()
    }
}

/// Resolves `@mentions` matching either canonical `r.id` OR specialist display names
/// (e.g. `@Dash` -> `@motion`, `@Vega` -> `@story-editor`, `@Chroma` -> `@colour`,
/// `@Nova` -> `@secretary`, `@Echo` -> `@audio`, `@Scout` -> `@verifier`,
/// `@Pixel` -> `@screen-editor`, `@Lyra` -> `@script`) case-insensitively while ignoring
/// email addresses such as `user@dash.dev`.
pub(crate) fn resolve_display_name_mentions_to_ids(
    user_turn: &str,
    ai_roles: &[AiRoleContract],
) -> String {
    let mut alias_to_id: HashMap<String, String> = HashMap::new();
    for role in ai_roles {
        let id_low = role.id.trim().to_ascii_lowercase();
        if id_low.is_empty() {
            continue;
        }
        alias_to_id.insert(id_low.clone(), id_low.clone());
        let name_low = role.name.trim().to_ascii_lowercase();
        if !name_low.is_empty() {
            alias_to_id
                .entry(name_low.clone())
                .or_insert_with(|| id_low.clone());
            if let Some(first_word) = name_low.split_whitespace().next()
                && !first_word.is_empty()
            {
                alias_to_id
                    .entry(first_word.to_owned())
                    .or_insert_with(|| id_low.clone());
            }
        }
        if id_low == "colour" {
            alias_to_id
                .entry("color".to_owned())
                .or_insert_with(|| id_low.clone());
        }
    }
    if alias_to_id.is_empty() {
        return user_turn.to_owned();
    }

    let bytes = user_turn.as_bytes();
    let mut out = String::with_capacity(user_turn.len() + 16);
    let mut idx = 0usize;
    let mut last_copy = 0usize;

    while idx < bytes.len() {
        if bytes[idx] == b'@' {
            let boundary_ok = idx == 0
                || !(bytes[idx - 1].is_ascii_alphanumeric()
                    || matches!(bytes[idx - 1], b'.' | b'_' | b'+' | b'-'));
            if boundary_ok {
                let start = idx + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_'))
                {
                    end += 1;
                }
                if end > start {
                    let candidate = user_turn[start..end].to_ascii_lowercase();
                    if let Some(canonical_id) = alias_to_id.get(&candidate) {
                        out.push_str(&user_turn[last_copy..start]);
                        out.push_str(canonical_id);
                        last_copy = end;
                    }
                    idx = end;
                    continue;
                }
            }
        }
        idx += 1;
    }

    out.push_str(&user_turn[last_copy..]);
    out
}

/// The conversation as one docked chat round sees it: the docked agent leads, and the only
/// other agents that run are the ones the person @mentions in that message. Earlier thread
/// participants (such as the conversation's original lead) are not summoned again on their own.
pub(crate) fn docked_round_conversation(
    mut conv: ConversationRecord,
    docked_agent: &AgentId,
) -> ConversationRecord {
    conv.lead_agent_id = docked_agent.clone();
    conv.participants = vec![docked_agent.clone()];
    conv
}

/// Who answers a Studio message: the chat's own lead, unless a fix button routed it.
pub(crate) fn studio_round_conversation(
    conv: ConversationRecord,
    route: Option<AgentId>,
) -> ConversationRecord {
    match route {
        Some(agent) => docked_round_conversation(conv, &agent),
        None => conv,
    }
}

pub(crate) fn plan_team_turns_for_roles(
    lead: &AgentId,
    participants: &[AgentId],
    user_turn: &str,
    ai_roles: &[AiRoleContract],
) -> Vec<vh_runtime::SpecialistTurnPlan> {
    let known_ids: Vec<String> = ai_roles.iter().map(|r| r.id.clone()).collect();
    let normalized = resolve_display_name_mentions_to_ids(user_turn, ai_roles);
    plan_team_turns(lead, participants, &normalized, &known_ids)
}

/// Extracts a valid active project slug from any path or tool-step snippet referencing
/// `Projects/Active/<slug>/...` whose directory exists under `vault_root`.
pub(crate) fn extract_project_slug_from_text(raw: &str, vault_root: &Path) -> Option<ProjectSlug> {
    const NEEDLE: &str = "Projects/Active/";
    let normalized = raw.replace('\\', "/");
    let mut search = normalized.as_str();
    while let Some(pos) = search.find(NEEDLE) {
        let after = &search[pos + NEEDLE.len()..];
        let seg_end = after
            .find(|c: char| {
                matches!(
                    c,
                    '/' | ' ' | '\t' | '\n' | '\r' | '"' | '\'' | '`' | ')' | ']' | ',' | ';' | ':'
                )
            })
            .unwrap_or(after.len());
        let candidate = &after[..seg_end];
        if let Ok(slug) = ProjectSlug::parse(candidate)
            && vault_root
                .join("Projects")
                .join("Active")
                .join(slug.as_str())
                .is_dir()
        {
            return Some(slug);
        }
        search = &after[seg_end..];
    }
    None
}

fn detect_project_slug_from_run(vault_root: &Path, run: &ActiveChatRun) -> Option<ProjectSlug> {
    for card in run.artifact_cards.iter().rev() {
        if let Some(ref slug) = card.project_slug
            && vault_root
                .join("Projects")
                .join("Active")
                .join(slug.as_str())
                .is_dir()
        {
            return Some(slug.clone());
        }
        if let Some(ref preview) = card.preview_path
            && let Some(slug) = extract_project_slug_from_text(preview, vault_root)
        {
            return Some(slug);
        }
    }
    for path in run.changed_files.iter().rev() {
        if let Some(slug) = extract_project_slug_from_text(path, vault_root) {
            return Some(slug);
        }
    }
    for step in run.tool_steps.iter().rev() {
        if let Some(slug) = extract_project_slug_from_text(&step.summary, vault_root) {
            return Some(slug);
        }
    }
    None
}

fn mirror_conversation_with_ledger(
    vault_root: &Path,
    ledger: &Ledger,
    conv_id: &ConversationId,
    is_streaming: bool,
) {
    let Ok(convs) = ledger.list_conversations() else {
        return;
    };
    let Some(conv) = convs.into_iter().find(|c| &c.id == conv_id) else {
        return;
    };
    let Ok(messages) = ledger.list_messages(conv_id) else {
        return;
    };
    let session_id = ledger
        .get_conversation_session(conv_id, &conv.lead_agent_id, conv.engine)
        .ok()
        .flatten();
    let status = if is_streaming {
        "streaming".to_owned()
    } else {
        messages
            .iter()
            .rev()
            .find(|m| m.role == MessageRole::Assistant)
            .map_or("completed", |m| m.status.as_str())
            .to_owned()
    };

    let turns = messages
        .into_iter()
        .map(|msg| {
            let mut attachments =
                Vec::with_capacity(msg.attachments.len() + msg.changed_files.len());
            for item in msg.attachments.into_iter().chain(msg.changed_files) {
                if !item.trim().is_empty() && !attachments.contains(&item) {
                    attachments.push(item);
                }
            }
            let tool_steps = msg
                .tool_steps
                .into_iter()
                .map(|step| {
                    if step.summary.trim().is_empty() {
                        step.name
                    } else {
                        format!("{}: {}", step.name, step.summary)
                    }
                })
                .collect();
            ConversationMarkdownTurn {
                role: msg.role.as_str().to_owned(),
                agent_id: msg.agent_id.map(|id| id.as_str().to_owned()),
                body: msg.body,
                attachments,
                thinking: msg.thinking,
                tool_steps,
                tokens: msg.input_tokens.saturating_add(msg.output_tokens),
                duration_ms: msg.duration_ms,
                status: msg.status.as_str().to_owned(),
                created_at: msg.created_at,
            }
        })
        .collect();

    let snapshot = ConversationMarkdownSnapshot {
        id: conv.id.as_str().to_owned(),
        title: conv.title,
        project_slug: conv.project_slug.map(|slug| slug.as_str().to_owned()),
        lead_agent: conv.lead_agent_id.as_str().to_owned(),
        engine: conv.engine.as_str().to_owned(),
        model: conv.model,
        session_id,
        created_at: conv.created_at,
        updated_at: conv.updated_at,
        status,
        messages: turns,
    };
    let _ = write_conversation_markdown_atomic(vault_root, &snapshot);
}

fn mirror_conversation_to_markdown_file(
    vault_root: &Path,
    ledger_path: &Path,
    conv_id: &ConversationId,
    is_streaming: bool,
) {
    let Ok(ledger) = Ledger::open(ledger_path) else {
        return;
    };
    mirror_conversation_with_ledger(vault_root, &ledger, conv_id, is_streaming);
}

struct CompletedConvTurn {
    agent_id: AgentId,
    error: Option<String>,
    timed_out: bool,
    cancelled: bool,
    run_id: u64,
    message_id: MessageId,
    conv_id: ConversationId,
    saved_body: String,
    status: MessageStatus,
}

fn build_run_message_params(
    run: &ActiveChatRun,
    status: MessageStatus,
    explicit_duration_ms: Option<u64>,
) -> NewMessageParams {
    let body = if run.streamed_text.trim().is_empty() && status == MessageStatus::Completed {
        "(Completed with no text output)".to_owned()
    } else {
        run.streamed_text.clone()
    };
    let duration_ms = explicit_duration_ms
        .unwrap_or_else(|| u64::try_from(run.started_at.elapsed().as_millis()).unwrap_or(u64::MAX));
    NewMessageParams {
        conversation_id: run.conv_id.clone(),
        role: MessageRole::Assistant,
        agent_id: Some(run.agent_id.clone()),
        body,
        thinking: run.thinking.clone(),
        tool_steps: run.tool_steps.clone(),
        changed_files: run.changed_files.clone(),
        artifact_cards: run.artifact_cards.clone(),
        input_tokens: run.input_tokens,
        output_tokens: run.output_tokens,
        duration_ms,
        session_id: run.session_id.clone(),
        status,
        attachments: Vec::new(),
    }
}

fn persist_engine_switch(
    ledger_path: &Path,
    conv_id: &ConversationId,
    engine: EngineKind,
    model: Option<&str>,
    effort: ReasoningEffort,
    mode: ExecutionMode,
    changed_engine: bool,
) -> Result<(), vh_ledger::LedgerError> {
    let mut ledger = Ledger::open(ledger_path)?;
    ledger.update_conversation_runtime(conv_id, engine, model, effort, mode)?;
    if changed_engine {
        ledger.clear_conversation_sessions(conv_id, None)?;
    }
    Ok(())
}

fn stop_run_in_pool(
    active_runs: &mut HashMap<u64, ActiveChatRun>,
    conv_active_run: &mut HashMap<ConversationId, u64>,
    pending_team_queues: &mut HashMap<ConversationId, VecDeque<AgentId>>,
    ledger_path: &Path,
    diagnostics: &StudioDiagnosticsLog,
    conv_id: &ConversationId,
) -> bool {
    pending_team_queues.remove(conv_id);
    conv_active_run.remove(conv_id);
    let ids: Vec<_> = active_runs.iter()
        .filter_map(|(id, run)| (&run.conv_id == conv_id).then_some(*id))
        .collect();
    let stopped = !ids.is_empty();
    vh_runtime::protocol::ControlSignal::Cancel {
        parent_turn_id: conv_id.to_string(),
        reason: "user stopped conversation".into(),
    }
    .send(ids.iter().map(|id| {
        let r = &active_runs[id];
        (r.agent_id.to_string(), &r.handle)
    }));
    for id in ids {
        let Some(run) = active_runs.remove(&id) else {
            continue;
        };
        let _ = diagnostics.log_run_cancel(
            &run.run_id.to_string(),
            run.engine.as_str(),
            run.model.as_deref(),
            run.session_id.as_deref(),
            "user cancelled active run",
        );
        if let Ok(mut ledger) = Ledger::open(ledger_path) {
            let _ = ledger.upsert_streaming_message(
                &run.message_id,
                build_run_message_params(&run, MessageStatus::Interrupted, None),
            );
        }
    }
    stopped
}

/// `ProduceConfig.fixes` for a redo of one shot: the note as its fix, or nothing when the
/// person left the note empty (`vh-produce` refuses an empty note).
pub fn redo_fixes(shot_id: &str, note: &str) -> std::collections::BTreeMap<String, String> {
    let mut fixes = std::collections::BTreeMap::new();
    let note = note.trim();
    if !note.is_empty() {
        fixes.insert(shot_id.to_owned(), note.to_owned());
    }
    fixes
}

/// Files the start box accepts as a recording.
pub fn is_recording_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|e| {
            matches!(
                e.as_str(),
                "mp4" | "mov" | "mkv" | "webm" | "m4v" | "wav" | "mp3" | "m4a" | "flac"
            )
        })
}

/// Seconds without any engine event after which a run counts as quiet rather than producing.
const RUN_QUIET_AFTER_SECS: u64 = 30;

fn format_run_secs(secs: u64) -> String {
    if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// One line for a live run: elapsed time, the last step, and whether output is still arriving.
pub fn run_status_line(run: &ActiveChatRun, now: Instant) -> String {
    let elapsed = now.saturating_duration_since(run.started_at).as_secs();
    let silent = now.saturating_duration_since(run.last_output_at).as_secs();
    let last_step = run
        .active_tool_label
        .clone()
        .or_else(|| {
            run.tool_steps.last().map(|s| {
                if s.summary.trim().is_empty() {
                    s.name.clone()
                } else {
                    format!("{}: {}", s.name, s.summary.trim())
                }
            })
        })
        .map_or_else(|| "none yet".to_owned(), |s| s.chars().take(120).collect());
    let output = if silent < RUN_QUIET_AFTER_SECS {
        format!("Producing output (last event {silent}s ago)")
    } else {
        format!("No output for {}", format_run_secs(silent))
    };
    format!(
        "{} running for {}. Last step: {last_step}. {output}.",
        run.agent_id.as_str(),
        format_run_secs(elapsed),
    )
}

fn drain_active_runs_tick(
    active_runs: &mut HashMap<u64, ActiveChatRun>,
    conv_active_run: &mut HashMap<ConversationId, u64>,
    active_conversation_id: Option<&ConversationId>,
    ledger_path: &Path,
    vault_root: &Path,
    diagnostics: &StudioDiagnosticsLog,
) -> (bool, Vec<CompletedConvTurn>) {
    const MAX_EVENTS_PER_RUN_PER_TICK: usize = 64;

    if active_runs.is_empty() {
        return (false, Vec::new());
    }

    let mut run_ids: Vec<u64> = active_runs.keys().copied().collect();
    run_ids.sort_unstable();

    let mut dirty = false;
    let mut session_updates: Vec<(ConversationId, AgentId, EngineKind, String)> = Vec::new();
    let mut checkpoint_run_ids: Vec<u64> = Vec::new();
    let mut errors = HashMap::new();
    let mut expired = HashSet::new();
    let limit = vh_runtime::protocol::timeout_secs();
    let mut finished_runs: Vec<(u64, MessageStatus, Option<u64>)> = Vec::new();

    for run_id in run_ids {
        let Some(run) = active_runs.get_mut(&run_id) else {
            continue;
        };
        let hard_limit = limit.saturating_mul(4);
        let hard_timeout = run.started_at.elapsed().as_secs() >= hard_limit;
        if !run.handle.is_cancelled()
            && (hard_timeout || run.last_output_at.elapsed().as_secs() >= limit)
        {
            run.handle.cancel();
            let error = if hard_timeout {
                format!("Task timed out after {hard_limit} seconds")
            } else {
                format!("Task timed out after {limit} seconds without output")
            };
            run.streamed_text.clone_from(&error);
            errors.insert(run_id, error);
            expired.insert(run_id);
            finished_runs.push((run_id, MessageStatus::Failed, None));
            dirty = true;
            continue;
        }
        let mut saw_finished = false;

        for _ in 0..MAX_EVENTS_PER_RUN_PER_TICK {
            match run.handle.rx.try_recv() {
                Ok(ev) => {
                    dirty = true;
                    run.last_output_at = Instant::now();
                    match ev {
                        StreamEvent::SessionStarted(sid) => {
                            if !run.discard_session
                                && run.session_id.as_deref() != Some(sid.as_str())
                            {
                                let _ = diagnostics.log_run_session(
                                    &run.run_id.to_string(),
                                    run.engine.as_str(),
                                    run.model.as_deref(),
                                    &sid,
                                );
                                run.session_id = Some(sid.clone());
                                session_updates.push((
                                    run.conv_id.clone(),
                                    run.agent_id.clone(),
                                    run.engine,
                                    sid,
                                ));
                            }
                        }
                        StreamEvent::TextDelta(chunk) => {
                            run.streamed_text.push_str(&chunk);
                            run.active_tool_label = None;
                        }
                        StreamEvent::ThinkingDelta(thought) => {
                            run.thinking.push(thought);
                        }
                        StreamEvent::ToolStep { call_id, record } => {
                            let merged_record = if let Some(ref cid) = call_id
                                && let Some(idx) = run
                                    .step_call_ids
                                    .iter()
                                    .position(|existing| existing.as_deref() == Some(cid.as_str()))
                            {
                                let existing = &mut run.tool_steps[idx];
                                let preserve_name = record.name == "tool_result"
                                    && !existing.name.is_empty()
                                    && existing.name != "tool_result";
                                if !preserve_name && !record.name.is_empty() {
                                    existing.name = record.name;
                                }
                                if !record.summary.is_empty() {
                                    existing.summary = record.summary;
                                }
                                existing.ok = record.ok;
                                if record.duration_ms.is_some() {
                                    existing.duration_ms = record.duration_ms;
                                }
                                existing.clone()
                            } else {
                                run.tool_steps.push(record.clone());
                                run.step_call_ids.push(call_id);
                                record
                            };
                            let label = format!("{} {}", merged_record.name, merged_record.summary)
                                .trim()
                                .to_owned();
                            run.active_tool_label =
                                if label.is_empty() { None } else { Some(label) };
                        }
                        StreamEvent::ChangedFile(path) => {
                            if !run.changed_files.contains(&path) {
                                run.changed_files.push(path);
                            }
                        }
                        StreamEvent::ArtifactCard(card) => {
                            run.artifact_cards.push(card);
                        }
                        StreamEvent::Usage {
                            input_tokens,
                            output_tokens,
                        } => {
                            run.input_tokens = input_tokens;
                            run.output_tokens = output_tokens;
                        }
                        StreamEvent::Finished {
                            ok,
                            exit_code,
                            error,
                            duration_ms,
                        } => {
                            let effective_duration_ms = if duration_ms > 0 {
                                duration_ms
                            } else {
                                u64::try_from(run.started_at.elapsed().as_millis())
                                    .unwrap_or(u64::MAX)
                            };
                            let final_status = if ok {
                                let _ = diagnostics.log_run_complete(
                                    &run.run_id.to_string(),
                                    run.engine.as_str(),
                                    run.model.as_deref(),
                                    run.session_id.as_deref(),
                                    effective_duration_ms,
                                    run.input_tokens,
                                    run.output_tokens,
                                );
                                MessageStatus::Completed
                            } else {
                                let err_msg = error
                                    .unwrap_or_else(|| "Agent run exited with error.".to_owned());
                                let _ = diagnostics.log_run_error(
                                    &run.run_id.to_string(),
                                    run.engine.as_str(),
                                    run.model.as_deref(),
                                    run.session_id.as_deref(),
                                    &err_msg,
                                    Some(exit_code),
                                );
                                errors.insert(run_id, err_msg.clone());
                                if run.streamed_text.trim().is_empty() {
                                    run.streamed_text = err_msg;
                                } else if !err_msg.trim().is_empty() {
                                    run.streamed_text.push_str("\n\n**Error:** ");
                                    run.streamed_text.push_str(&err_msg);
                                }
                                MessageStatus::Failed
                            };
                            let dur_opt = if duration_ms > 0 {
                                Some(duration_ms)
                            } else {
                                None
                            };
                            finished_runs.push((run_id, final_status, dur_opt));
                            saw_finished = true;
                            break;
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    dirty = true;
                    let (detail, final_status) = if run.streamed_text.trim().is_empty() {
                        "Agent worker disconnected before completing the turn. Click Retry to continue."
                            .clone_into(&mut run.streamed_text);
                        (
                            "worker stream disconnected with no output",
                            MessageStatus::Failed,
                        )
                    } else {
                        (
                            "worker stream disconnected after partial output",
                            MessageStatus::Interrupted,
                        )
                    };
                    errors.insert(run_id, detail.to_owned());
                    let _ = diagnostics.log_run_disconnect(
                        &run.run_id.to_string(),
                        run.engine.as_str(),
                        run.model.as_deref(),
                        run.session_id.as_deref(),
                        detail,
                    );
                    finished_runs.push((run_id, final_status, None));
                    saw_finished = true;
                    break;
                }
            }
        }

        if !saw_finished
            && run.last_checkpoint_at.elapsed() >= Duration::from_secs(2)
            && (!run.streamed_text.is_empty() || !run.tool_steps.is_empty())
        {
            run.last_checkpoint_at = Instant::now();
            checkpoint_run_ids.push(run_id);
        }
    }

    let mut completed_turns: Vec<CompletedConvTurn> = Vec::new();
    let needs_ledger =
        !session_updates.is_empty() || !checkpoint_run_ids.is_empty() || !finished_runs.is_empty();

    if needs_ledger {
        let mut ledger = Ledger::open(ledger_path).ok();

        for (conv_id, agent_id, engine, sid) in session_updates {
            if let Some(ref mut l) = ledger {
                let _ = l.upsert_conversation_session(&conv_id, &agent_id, engine, &sid);
            }
        }

        for run_id in checkpoint_run_ids {
            if let Some(run) = active_runs.get(&run_id)
                && let Some(ref mut l) = ledger
            {
                let _ = l.upsert_streaming_message(
                    &run.message_id,
                    build_run_message_params(run, MessageStatus::Streaming, None),
                );
            }
        }

        for (run_id, final_status, dur_opt) in finished_runs {
            let Some(run) = active_runs.remove(&run_id) else {
                continue;
            };
            if conv_active_run.get(&run.conv_id) == Some(&run_id) {
                conv_active_run.remove(&run.conv_id);
                if let Some(next) = active_runs
                    .values()
                    .filter(|r| r.conv_id == run.conv_id)
                    .map(|r| r.run_id)
                    .min()
                {
                    conv_active_run.insert(run.conv_id.clone(), next);
                }
            }
            let params = build_run_message_params(&run, final_status, dur_opt);
            let saved_body = params.body.clone();
            if let Some(ref mut l) = ledger {
                let _ = l.upsert_streaming_message(&run.message_id, params);
                if active_conversation_id != Some(&run.conv_id) {
                    let _ = l.update_conversation_flags(&run.conv_id, None, None, Some(true), None);
                }
                let still_streaming = conv_active_run.contains_key(&run.conv_id);
                mirror_conversation_with_ledger(vault_root, l, &run.conv_id, still_streaming);
            }
            completed_turns.push(CompletedConvTurn {
                agent_id: run.agent_id,
                error: errors.remove(&run_id),
                timed_out: expired.contains(&run_id),
                cancelled: run.handle.is_cancelled() && !expired.contains(&run_id),
                run_id,
                message_id: run.message_id,
                conv_id: run.conv_id,
                saved_body,
                status: final_status,
            });
        }
    }

    (dirty, completed_turns)
}

fn format_user_turn_parts(raw: &str, attachments: &[PathBuf]) -> (String, Vec<String>, String) {
    let trimmed = raw.trim();
    let bubble_body = if !trimmed.is_empty() {
        trimmed.to_owned()
    } else if attachments.len() == 1 {
        "Attached media".to_owned()
    } else {
        format!("Attached {} files", attachments.len())
    };
    let changed_files: Vec<String> = attachments
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let attach_block = format_attachments_prompt_block(attachments);
    let prompt_turn = if attach_block.is_empty() {
        bubble_body.clone()
    } else if trimmed.is_empty() {
        attach_block
    } else {
        format!("{trimmed}\n\n{attach_block}")
    };
    (bubble_body, changed_files, prompt_turn)
}

const MAX_ANNOTATED_FRAME_CACHE_FILES: usize = 48;
const ANNOTATED_FRAME_FFMPEG_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_ANNOTATED_FRAME_PNG_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ANNOTATED_FRAME_STDERR_BYTES: u64 = 64 * 1024;

enum AnnotatedFramePlan {
    Cached(PathBuf),
    Render {
        project_dir: PathBuf,
        video_path: PathBuf,
        source_ms: u64,
        overlays: Vec<(usize, DrawnOverlay)>,
    },
}

fn load_hydrated_design_picks(vault: &StudioVault) -> Vec<DesignRepoPick> {
    let unified = vh_vault::load_unified_repo_catalog(vault.root());
    if !unified.is_empty() {
        return unified
            .into_iter()
            .map(|entry| DesignRepoPick {
                category: entry.category,
                name: entry.name,
                repo_or_url: entry.repo_url,
                license: entry.license,
                flags: entry.short_description,
            })
            .collect();
    }
    vault.load_design_catalog().unwrap_or_default()
}

fn has_ascii_protocol_prefix(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        return true;
    }
    let first_slash = trimmed.find('/').unwrap_or(trimmed.len());
    let head = &trimmed[..first_slash];
    let Some((scheme, _)) = head.split_once(':') else {
        return false;
    };
    !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

pub(crate) fn validate_local_ffmpeg_input_path(
    video_path: &Path,
    project_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    use std::path::Component;

    let raw = video_path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty media path".to_owned());
    }
    if trimmed.starts_with('-') {
        return Err("media path cannot start with '-'".to_owned());
    }
    if has_ascii_protocol_prefix(trimmed) {
        return Err(format!("protocol prefix rejected in media path: {trimmed}"));
    }
    if video_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("parent directory traversal ('..') rejected in media path".to_owned());
    }

    vh_media::reject_url_or_symlink(video_path).map_err(|e| format!("rejected media path: {e}"))?;

    // Check relative path components (and any path components under project_dir)
    // so symlinked intermediate directories cannot bypass the leaf symlink check.
    if video_path.is_relative() {
        let mut prefix = PathBuf::new();
        for comp in video_path.components() {
            prefix.push(comp.as_os_str());
            if matches!(comp, Component::Normal(_))
                && let Ok(meta) = std::fs::symlink_metadata(&prefix)
                && meta.file_type().is_symlink()
            {
                return Err(format!(
                    "symlinked path component rejected: {}",
                    prefix.display()
                ));
            }
        }
    } else if let Some(proj_dir) = project_dir {
        let check_rel = video_path.strip_prefix(proj_dir).ok().or_else(|| {
            std::fs::canonicalize(proj_dir)
                .ok()
                .and_then(|canon| video_path.strip_prefix(&canon).ok().map(Path::to_path_buf))
                .map(|_| video_path)
                .and(None)
        });
        if let Some(rel) = check_rel {
            let mut prefix = proj_dir.to_path_buf();
            for comp in rel.components() {
                prefix.push(comp.as_os_str());
                if matches!(comp, Component::Normal(_))
                    && let Ok(meta) = std::fs::symlink_metadata(&prefix)
                    && meta.file_type().is_symlink()
                {
                    return Err(format!(
                        "symlinked project media ancestor rejected: {}",
                        prefix.display()
                    ));
                }
            }
        }
    }

    let leaf_meta =
        std::fs::symlink_metadata(video_path).map_err(|e| format!("inspect media path: {e}"))?;
    if leaf_meta.file_type().is_symlink() {
        return Err("symlinked media file rejected".to_owned());
    }
    if !leaf_meta.file_type().is_file() {
        return Err("media path is not a regular file".to_owned());
    }

    // Also inspect immediate parent directory of an absolute path when not under
    // an OS-managed root link (e.g. rejects `/tmp/foo/symlink_dir/clip.mp4`).
    if video_path.is_absolute()
        && let Some(parent) = video_path.parent()
        && let Ok(parent_meta) = std::fs::symlink_metadata(parent)
        && parent_meta.file_type().is_symlink()
    {
        return Err("symlinked media parent directory rejected".to_owned());
    }

    let canonical =
        std::fs::canonicalize(video_path).map_err(|e| format!("canonicalize media path: {e}"))?;
    let canon_str = canonical.to_string_lossy();
    if !canonical.is_absolute() || canon_str.starts_with('-') {
        return Err("canonicalized media path must be absolute and safe".to_owned());
    }
    let canon_meta = std::fs::symlink_metadata(&canonical)
        .map_err(|e| format!("inspect canonical media path: {e}"))?;
    if !canon_meta.file_type().is_file() {
        return Err("canonical media path is not a regular file".to_owned());
    }

    Ok(canonical)
}

fn find_cached_annotated_frame(
    project_dir: &Path,
    video_path: &Path,
    timestamp_ms: u64,
    overlays: &[(usize, DrawnOverlay)],
) -> Option<PathBuf> {
    let cache_dir = ensure_confined_annotated_cache_dir(project_dir).ok()?;
    let hash_hex = compute_annotated_frame_cache_hash(video_path, timestamp_ms, overlays);
    let dest = cache_dir.join(format!("frame-{timestamp_ms}-{hash_hex}.png"));
    let meta = std::fs::symlink_metadata(&dest).ok()?;
    if !meta.file_type().is_symlink() && meta.is_file() && meta.len() > 0 {
        Some(dest)
    } else {
        None
    }
}

fn fnv1a_update(state: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *state ^= u64::from(b);
        *state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn compute_annotated_frame_cache_hash(
    video_path: &Path,
    timestamp_ms: u64,
    overlays: &[(usize, DrawnOverlay)],
) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;

    let path_str = video_path.to_string_lossy();
    fnv1a_update(&mut h1, b"vhp-annotated-v2:");
    fnv1a_update(&mut h1, path_str.as_bytes());
    fnv1a_update(&mut h2, path_str.as_bytes());
    fnv1a_update(&mut h1, &timestamp_ms.to_le_bytes());
    fnv1a_update(&mut h2, &timestamp_ms.to_be_bytes());

    if let Ok(meta) = std::fs::metadata(video_path) {
        fnv1a_update(&mut h1, &meta.len().to_le_bytes());
        if let Ok(modified) = meta.modified()
            && let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH)
        {
            fnv1a_update(&mut h2, &dur.as_secs().to_le_bytes());
            fnv1a_update(&mut h2, &dur.subsec_nanos().to_le_bytes());
        }
    }

    for (ov_index, ov) in overlays {
        if ov.tool == DrawTool::Select {
            continue;
        }
        let tool_tag: u8 = match ov.tool {
            DrawTool::Select => 0,
            DrawTool::Arrow => 1,
            DrawTool::Rect => 2,
            DrawTool::Circle => 3,
            DrawTool::Pin => 4,
        };
        let mut rec = [0u8; 37];
        rec[0] = tool_tag;
        rec[1..9].copy_from_slice(&(*ov_index as u64).to_le_bytes());
        rec[9..17].copy_from_slice(&ov.frame_ms.to_le_bytes());
        rec[17..21].copy_from_slice(&ov.start_x.to_bits().to_le_bytes());
        rec[21..25].copy_from_slice(&ov.start_y.to_bits().to_le_bytes());
        rec[25..29].copy_from_slice(&ov.end_x.to_bits().to_le_bytes());
        rec[29..33].copy_from_slice(&ov.end_y.to_bits().to_le_bytes());
        rec[33..37].copy_from_slice(&ov.color.to_le_bytes());
        fnv1a_update(&mut h1, &rec);
        fnv1a_update(&mut h2, &rec);
    }

    let combined = h1 ^ h2.rotate_left(17);
    format!("{combined:016x}")
}

fn ensure_non_symlink_subdir(dir: &Path, label: &str) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "{label} must be a regular directory inside project_dir"
                ));
            }
            Ok(())
        }
        Err(_) => match std::fs::create_dir(dir) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let meta = std::fs::symlink_metadata(dir)
                    .map_err(|e| format!("inspect {label} dir: {e}"))?;
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(format!(
                        "{label} must be a regular directory inside project_dir"
                    ));
                }
                Ok(())
            }
            Err(err) => Err(format!("create {label} dir: {err}")),
        },
    }
}

fn ensure_confined_annotated_cache_dir(project_dir: &Path) -> Result<PathBuf, String> {
    let root_meta =
        std::fs::symlink_metadata(project_dir).map_err(|e| format!("inspect project_dir: {e}"))?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err("project_dir must be a regular directory".to_owned());
    }
    let canonical_root =
        std::fs::canonicalize(project_dir).map_err(|e| format!("canonicalize project_dir: {e}"))?;
    if !canonical_root.is_dir() {
        return Err("project_dir is not a directory".to_owned());
    }

    let cache_dir = canonical_root.join(".cache");
    ensure_non_symlink_subdir(&cache_dir, ".cache")?;

    let frames_dir = cache_dir.join("annotated-frames");
    ensure_non_symlink_subdir(&frames_dir, ".cache/annotated-frames")?;

    let canonical_frames = std::fs::canonicalize(&frames_dir)
        .map_err(|e| format!("canonicalize .cache/annotated-frames: {e}"))?;
    if !canonical_frames.starts_with(&canonical_root) {
        return Err("annotated frame cache escaped project root".to_owned());
    }
    Ok(canonical_frames)
}

fn prune_annotated_frame_cache(cache_dir: &Path, keep_path: &Path, max_files: usize) {
    let Ok(read_dir) = std::fs::read_dir(cache_dir) else {
        return;
    };
    let mut entries: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path == keep_path {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let is_png = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
        if !name.starts_with("frame-") || !is_png {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        entries.push((modified, path));
    }
    let keep_budget = max_files.saturating_sub(1);
    if entries.len() <= keep_budget {
        return;
    }
    entries.sort_by_key(|(mtime, _)| *mtime);
    let remove_count = entries.len().saturating_sub(keep_budget);
    for (_, old_path) in entries.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(old_path);
    }
}

fn extract_playhead_frame_png_bounded(
    video_path: &Path,
    project_dir: Option<&Path>,
    timestamp_ms: u64,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    use std::process::Stdio;

    let safe_video_path = validate_local_ffmpeg_input_path(video_path, project_dir)?;

    let secs = (timestamp_ms as f64) / 1000.0;
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file",
        "-ss",
        &format!("{secs:.3}"),
        "-i",
    ])
    .arg(&safe_video_path)
    .args([
        "-vf",
        "scale='min(1280,iw)':-2",
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-vcodec",
        "png",
        "pipe:1",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child =
        vh_core::proc::spawn_media_child(&mut cmd).map_err(|e| format!("spawn ffmpeg: {e}"))?;

    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg stdout pipe missing".to_owned())?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "ffmpeg stderr pipe missing".to_owned())?;

    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe
            .take(MAX_ANNOTATED_FRAME_PNG_BYTES)
            .read_to_end(&mut buf);
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe
            .take(MAX_ANNOTATED_FRAME_STDERR_BYTES)
            .read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    vh_core::proc::kill_process_group_and_child(&mut child);
                    let _ = child.wait();
                    break Err(format!(
                        "ffmpeg frame extraction timed out after {}s",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(err) => {
                vh_core::proc::kill_process_group_and_child(&mut child);
                let _ = child.wait();
                break Err(format!("ffmpeg wait error: {err}"));
            }
        }
    };

    let png_bytes = stdout_thread.join().unwrap_or_default();
    let stderr_bytes = stderr_thread.join().unwrap_or_default();

    let exit_status = status?;
    if !exit_status.success() {
        let stderr_text = String::from_utf8_lossy(&stderr_bytes);
        return Err(format!(
            "ffmpeg exited with {exit_status}: {}",
            stderr_text.trim()
        ));
    }
    if png_bytes.is_empty() {
        return Err("ffmpeg produced empty png output".to_owned());
    }
    if png_bytes.len() as u64 >= MAX_ANNOTATED_FRAME_PNG_BYTES {
        return Err("ffmpeg png output exceeded size limit".to_owned());
    }
    Ok(png_bytes)
}

fn overlay_rgba_color(hex: u32) -> image::Rgba<u8> {
    let effective = if hex.trailing_zeros() >= 24 {
        0xe0_a458
    } else {
        hex & 0x00ff_ffff
    };
    let r = ((effective >> 16) & 0xff) as u8;
    let g = ((effective >> 8) & 0xff) as u8;
    let b = (effective & 0xff) as u8;
    image::Rgba([r, g, b, 255])
}

fn blend_rgba_pixel(
    img: &mut image::RgbaImage,
    x: i32,
    y: i32,
    src: image::Rgba<u8>,
    coverage: f32,
) {
    if x < 0 || y < 0 || coverage <= 0.001 {
        return;
    }
    let ux = x as u32;
    let uy = y as u32;
    if ux >= img.width() || uy >= img.height() {
        return;
    }
    let alpha = ((f32::from(src[3]) / 255.0) * coverage.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let dst = img.get_pixel_mut(ux, uy);
    let inv = 1.0 - alpha;
    dst[0] = (f32::from(src[0]) * alpha + f32::from(dst[0]) * inv).round() as u8;
    dst[1] = (f32::from(src[1]) * alpha + f32::from(dst[1]) * inv).round() as u8;
    dst[2] = (f32::from(src[2]) * alpha + f32::from(dst[2]) * inv).round() as u8;
    dst[3] = 255;
}

fn draw_filled_disc(
    img: &mut image::RgbaImage,
    cx: f32,
    cy: f32,
    radius: f32,
    color: image::Rgba<u8>,
) {
    let min_x = (cx - radius - 1.5).floor() as i32;
    let max_x = (cx + radius + 1.5).ceil() as i32;
    let min_y = (cy - radius - 1.5).floor() as i32;
    let max_y = (cy + radius + 1.5).ceil() as i32;
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let dist = ((px as f32 + 0.5) - cx).hypot((py as f32 + 0.5) - cy);
            let cov = (radius + 0.75 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_rgba_pixel(img, px, py, color, cov);
            }
        }
    }
}

fn draw_thick_segment(
    img: &mut image::RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    color: image::Rgba<u8>,
) {
    let half = (thickness * 0.5).max(0.75);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;
    let min_x = (x0.min(x1) - half - 1.5).floor() as i32;
    let max_x = (x0.max(x1) + half + 1.5).ceil() as i32;
    let min_y = (y0.min(y1) - half - 1.5).floor() as i32;
    let max_y = (y0.max(y1) + half + 1.5).ceil() as i32;
    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let t = if len_sq > 1e-6 {
                (((fx - x0) * dx + (fy - y0) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let proj_x = x0 + dx * t;
            let proj_y = y0 + dy * t;
            let dist = (fx - proj_x).hypot(fy - proj_y);
            let cov = (half + 0.75 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_rgba_pixel(img, px, py, color, cov);
            }
        }
    }
}

fn draw_thick_circle(
    img: &mut image::RgbaImage,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    color: image::Rgba<u8>,
) {
    let half = (thickness * 0.5).max(0.75);
    let outer = radius + half + 1.5;
    let min_x = (cx - outer).floor() as i32;
    let max_x = (cx + outer).ceil() as i32;
    let min_y = (cy - outer).floor() as i32;
    let max_y = (cy + outer).ceil() as i32;
    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let ring_dist = ((fx - cx).hypot(fy - cy) - radius).abs();
            let cov = (half + 0.75 - ring_dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_rgba_pixel(img, px, py, color, cov);
            }
        }
    }
}

fn draw_thick_rect(
    img: &mut image::RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    color: image::Rgba<u8>,
) {
    let left = x0.min(x1);
    let right = x0.max(x1);
    let top = y0.min(y1);
    let bottom = y0.max(y1);
    draw_thick_segment(img, left, top, right, top, thickness, color);
    draw_thick_segment(img, right, top, right, bottom, thickness, color);
    draw_thick_segment(img, right, bottom, left, bottom, thickness, color);
    draw_thick_segment(img, left, bottom, left, top, thickness, color);
}

fn draw_bitmap_digit_3x5(
    img: &mut image::RgbaImage,
    digit: u8,
    origin_x: i32,
    origin_y: i32,
    scale: i32,
    color: image::Rgba<u8>,
) {
    const GLYPHS: [[u8; 5]; 10] = [
        [0b111, 0b101, 0b101, 0b101, 0b111], // 0
        [0b010, 0b110, 0b010, 0b010, 0b111], // 1
        [0b111, 0b001, 0b111, 0b100, 0b111], // 2
        [0b111, 0b001, 0b111, 0b001, 0b111], // 3
        [0b101, 0b101, 0b111, 0b001, 0b001], // 4
        [0b111, 0b100, 0b111, 0b001, 0b111], // 5
        [0b111, 0b100, 0b111, 0b101, 0b111], // 6
        [0b111, 0b001, 0b010, 0b010, 0b010], // 7
        [0b111, 0b101, 0b111, 0b101, 0b111], // 8
        [0b111, 0b101, 0b111, 0b001, 0b111], // 9
    ];
    let Some(rows) = GLYPHS.get(usize::from(digit)) else {
        return;
    };
    for (row_idx, &bits) in rows.iter().enumerate() {
        let row_i32 = i32::try_from(row_idx).unwrap_or(0);
        for col_idx in 0..3 {
            if (bits & (1 << (2 - col_idx))) != 0 {
                for sy in 0..scale {
                    for sx in 0..scale {
                        blend_rgba_pixel(
                            img,
                            origin_x + col_idx * scale + sx,
                            origin_y + row_i32 * scale + sy,
                            color,
                            1.0,
                        );
                    }
                }
            }
        }
    }
}

fn draw_overlay_index_badge(
    img: &mut image::RgbaImage,
    anchor_x: f32,
    anchor_y: f32,
    index_1based: usize,
    accent: image::Rgba<u8>,
) {
    let min_dim = (img.width().min(img.height()) as f32).max(64.0);
    let scale = if min_dim >= 540.0 { 2 } else { 1 };
    let radius = if scale == 2 { 11.0 } else { 7.0 };
    let cx = anchor_x
        .max(radius + 2.0)
        .min((img.width() as f32 - radius - 2.0).max(radius));
    let cy = anchor_y
        .max(radius + 2.0)
        .min((img.height() as f32 - radius - 2.0).max(radius));

    draw_filled_disc(img, cx, cy, radius + 1.5, image::Rgba([10, 10, 14, 225]));
    draw_filled_disc(img, cx, cy, radius, accent);

    let text_color = image::Rgba([12, 12, 16, 255]);
    let clamped = index_1based.min(99);
    let digit_h = 5 * scale;
    let oy = (cy.round() as i32) - digit_h / 2;
    if clamped < 10 {
        let digit_w = 3 * scale;
        let ox = (cx.round() as i32) - digit_w / 2;
        draw_bitmap_digit_3x5(img, clamped as u8, ox, oy, scale, text_color);
    } else {
        let tens = (clamped / 10) as u8;
        let ones = (clamped % 10) as u8;
        let total_w = 7 * scale;
        let ox = (cx.round() as i32) - total_w / 2;
        draw_bitmap_digit_3x5(img, tens, ox, oy, scale, text_color);
        draw_bitmap_digit_3x5(img, ones, ox + 4 * scale, oy, scale, text_color);
    }
}

fn clamp_finite_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Draws active vector callout overlays (`Arrow`, `Box`/`Rect`, `Circle`, `Pin`) onto an
/// `RgbaImage` using exact 1-based `ov-K` badge indices and normalized coordinates matching
/// `views/review.rs`.
pub fn draw_indexed_overlays_on_rgba_image(
    img: &mut image::RgbaImage,
    overlays: &[(usize, DrawnOverlay)],
) {
    let w = img.width();
    let h = img.height();
    if w < 2 || h < 2 {
        return;
    }
    let wf = (w - 1) as f32;
    let hf = (h - 1) as f32;
    let min_dim = wf.min(hf);
    let stroke = (min_dim * 0.005).clamp(3.0, 7.0);
    let outline_stroke = stroke + 3.0;
    let outline_color = image::Rgba([10, 10, 14, 215]);
    let head_len = (min_dim * 0.028).clamp(14.0, 32.0);
    let pin_radius = (min_dim * 0.018).clamp(10.0, 22.0);

    for (badge_num, ov) in overlays {
        if ov.tool == DrawTool::Select {
            continue;
        }
        let x0 = clamp_finite_unit(ov.start_x) * wf;
        let y0 = clamp_finite_unit(ov.start_y) * hf;
        let x1 = clamp_finite_unit(ov.end_x) * wf;
        let y1 = clamp_finite_unit(ov.end_y) * hf;
        let color = overlay_rgba_color(ov.color);
        let badge = (*badge_num).max(1);

        match ov.tool {
            DrawTool::Rect => {
                draw_thick_rect(img, x0, y0, x1, y1, outline_stroke, outline_color);
                draw_thick_rect(img, x0, y0, x1, y1, stroke, color);
                draw_overlay_index_badge(img, x0.min(x1), y0.min(y1), badge, color);
            }
            DrawTool::Circle => {
                // Matches views/review.rs: Circle is centered at (start_x, start_y) with
                // radius equal to distance to (end_x, end_y).
                let radius = (x1 - x0).hypot(y1 - y0).max(pin_radius);
                draw_thick_circle(img, x0, y0, radius, outline_stroke, outline_color);
                draw_thick_circle(img, x0, y0, radius, stroke, color);
                draw_overlay_index_badge(img, x0, (y0 - radius).max(8.0), badge, color);
            }
            DrawTool::Pin => {
                let stem_end_y = (y0 + pin_radius * 1.45).min(hf);
                draw_thick_segment(img, x0, y0, x0, stem_end_y, outline_stroke, outline_color);
                draw_thick_circle(img, x0, y0, pin_radius, outline_stroke, outline_color);
                draw_thick_segment(img, x0, y0, x0, stem_end_y, stroke, color);
                draw_thick_circle(img, x0, y0, pin_radius, stroke, color);
                draw_filled_disc(img, x0, y0, (pin_radius * 0.35).max(3.5), color);
                draw_overlay_index_badge(img, x0 + pin_radius, y0 - pin_radius, badge, color);
            }
            DrawTool::Arrow => {
                let dx = x1 - x0;
                let dy = y1 - y0;
                let len = dx.hypot(dy);
                let ang = dy.atan2(dx);
                let spread = 0.45_f32;
                let wing1_x = x1 - head_len * (ang - spread).cos();
                let wing1_y = y1 - head_len * (ang - spread).sin();
                let wing2_x = x1 - head_len * (ang + spread).cos();
                let wing2_y = y1 - head_len * (ang + spread).sin();

                draw_thick_segment(img, x0, y0, x1, y1, outline_stroke, outline_color);
                if len > 6.0 {
                    draw_thick_segment(
                        img,
                        wing1_x,
                        wing1_y,
                        x1,
                        y1,
                        outline_stroke,
                        outline_color,
                    );
                    draw_thick_segment(
                        img,
                        wing2_x,
                        wing2_y,
                        x1,
                        y1,
                        outline_stroke,
                        outline_color,
                    );
                }

                draw_thick_segment(img, x0, y0, x1, y1, stroke, color);
                if len > 6.0 {
                    draw_thick_segment(img, wing1_x, wing1_y, x1, y1, stroke, color);
                    draw_thick_segment(img, wing2_x, wing2_y, x1, y1, stroke, color);
                }
                draw_overlay_index_badge(img, x0, y0, badge, color);
            }
            DrawTool::Select => {}
        }
    }
}

/// Renders indexed `overlays` onto decoded `png_bytes` and writes the result atomically to
/// `<project_dir>/.cache/annotated-frames/frame-<ts>-<hash>.png` inside the confined project root.
pub fn render_annotated_frame_from_png_bytes_indexed(
    png_bytes: &[u8],
    project_dir: &Path,
    video_path: &Path,
    timestamp_ms: u64,
    overlays: &[(usize, DrawnOverlay)],
) -> Result<PathBuf, String> {
    let cache_dir = ensure_confined_annotated_cache_dir(project_dir)?;
    let hash_hex = compute_annotated_frame_cache_hash(video_path, timestamp_ms, overlays);
    let filename = format!("frame-{timestamp_ms}-{hash_hex}.png");
    let dest = cache_dir.join(&filename);

    if let Ok(meta) = std::fs::symlink_metadata(&dest) {
        if meta.file_type().is_symlink() {
            return Err("refusing to overwrite symlinked annotated frame".to_owned());
        }
        if meta.is_file() && meta.len() > 0 {
            return Ok(dest);
        }
    }

    let mut rgba = image::load_from_memory(png_bytes)
        .map_err(|e| format!("decode playhead png: {e}"))?
        .into_rgba8();
    draw_indexed_overlays_on_rgba_image(&mut rgba, overlays);

    let mut encoded = std::io::Cursor::new(Vec::new());
    rgba.write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|e| format!("encode annotated png: {e}"))?;
    let out_bytes = encoded.into_inner();

    let mut operation = "write";
    vh_core::fs::write_atomic_checked(&dest, &out_bytes, |_| {
        operation = "rename";
        Ok::<_, std::io::Error>(())
    })
    .map_err(|err| format!("{operation} temp annotated png: {err}"))?;

    prune_annotated_frame_cache(&cache_dir, &dest, MAX_ANNOTATED_FRAME_CACHE_FILES);
    Ok(dest)
}

fn finite_clamp_f32(val: f32, min: f32, max: f32, default: f32) -> f32 {
    if val.is_finite() {
        val.max(min).min(max)
    } else {
        default
    }
}

/// Builds a lightweight, strictly validated `FFmpeg` preview filter chain from a clip's
/// color grade (`exposure`, `contrast`, `saturation`, `temperature`) and spatial transform
/// (`crop`, `flip_x`/`flip_y`, `rotation_deg`) for WYSIWYG Stage frames and `StreamPlayer`.
pub fn build_clip_preview_vf(clip: &VideoTrackClip) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();

    let exp = finite_clamp_f32(clip.color.exposure, -1.0, 1.0, 0.0);
    let con = finite_clamp_f32(clip.color.contrast, 0.0, 3.0, 1.0);
    let sat = finite_clamp_f32(clip.color.saturation, 0.0, 3.0, 1.0);
    if exp.abs() > 0.005 || (con - 1.0).abs() > 0.005 || (sat - 1.0).abs() > 0.005 {
        parts.push(format!(
            "eq=brightness={exp:.3}:contrast={con:.3}:saturation={sat:.3}"
        ));
    }

    let temp = finite_clamp_f32(clip.color.temperature, -0.35, 0.35, 0.0);
    if temp.abs() > 0.01 {
        let inv_temp = -temp;
        parts.push(format!("colorbalance=rs={temp:.3}:bs={inv_temp:.3}"));
    }

    let crop_top = finite_clamp_f32(clip.transform.crop.top, 0.0, 0.45, 0.0);
    let crop_right = finite_clamp_f32(clip.transform.crop.right, 0.0, 0.45, 0.0);
    let crop_bottom = finite_clamp_f32(clip.transform.crop.bottom, 0.0, 0.45, 0.0);
    let crop_left = finite_clamp_f32(clip.transform.crop.left, 0.0, 0.45, 0.0);
    if crop_top > 0.005 || crop_right > 0.005 || crop_bottom > 0.005 || crop_left > 0.005 {
        let keep_w = (1.0 - crop_left - crop_right).max(0.1);
        let keep_h = (1.0 - crop_top - crop_bottom).max(0.1);
        parts.push(format!(
            "crop=w=iw*{keep_w:.4}:h=ih*{keep_h:.4}:x=iw*{crop_left:.4}:y=ih*{crop_top:.4}"
        ));
    }

    if clip.transform.flip_x {
        parts.push("hflip".to_owned());
    }
    if clip.transform.flip_y {
        parts.push("vflip".to_owned());
    }

    let rot_deg = finite_clamp_f32(clip.transform.rotation_deg, -360.0, 360.0, 0.0);
    if rot_deg.abs() > 0.1 {
        let radians = f64::from(rot_deg).to_radians();
        parts.push(format!("rotate={radians:.5}:fillcolor=black"));
    }

    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(",");
    vh_media::validate_preview_vf_extra(&joined)
        .ok()
        .flatten()
        .map(str::to_owned)
}

fn is_a1_audible_for_playback(timeline: &ProjectTimeline) -> bool {
    if timeline.is_track_muted("A1") {
        return false;
    }
    let any_audio_solo = timeline.has_any_audio_solo()
        || timeline.is_track_solo("SOUNDS")
        || timeline.is_track_solo("VOICE");
    if any_audio_solo {
        timeline.is_track_solo("A1")
    } else {
        true
    }
}

fn compute_playback_durations(
    source_out_ms: u64,
    src_ms: u64,
    effective_speed: f32,
) -> (Option<f64>, Option<f64>) {
    let speed = if effective_speed.is_finite() {
        effective_speed.clamp(0.25, 4.0)
    } else {
        1.0
    };
    let source_sec = (source_out_ms.saturating_sub(src_ms)) as f64 / 1000.0;
    if !source_sec.is_finite() || source_sec <= 0.05 {
        return (None, None);
    }
    let output_sec = source_sec / f64::from(speed);
    (
        Some(source_sec),
        (output_sec.is_finite() && output_sec > 0.05).then_some(output_sec),
    )
}

fn resolve_confined_project_media(proj_dir: &Path, raw: &Path) -> Option<PathBuf> {
    if raw.as_os_str().is_empty()
        || raw
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    if vh_media::reject_url_or_symlink(raw).is_err() {
        return None;
    }
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        ConfinedPath::new(proj_dir, raw)
            .ok()?
            .as_path()
            .to_path_buf()
    };
    if vh_media::reject_url_or_symlink(&candidate).is_err() {
        return None;
    }
    let meta = std::fs::symlink_metadata(&candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    if raw.is_relative() {
        let canon_root = std::fs::canonicalize(proj_dir).ok()?;
        let canon_target = std::fs::canonicalize(&candidate).ok()?;
        if !canon_target.starts_with(&canon_root) {
            return None;
        }
    }
    Some(candidate)
}

fn collect_confined_mp4s_in_dir(
    dir: &Path,
    canon_root: &Path,
    remaining_budget: &mut usize,
    out: &mut Vec<PathBuf>,
) {
    if *remaining_budget == 0 {
        return;
    }
    if std::fs::symlink_metadata(dir).map_or(true, |m| m.file_type().is_symlink() || !m.is_dir()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    files.sort();
    for path in files {
        if *remaining_budget == 0 {
            break;
        }
        *remaining_budget = remaining_budget.saturating_sub(1);
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
        {
            continue;
        }
        if std::fs::canonicalize(&path).map_or(true, |c| !c.starts_with(canon_root)) {
            continue;
        }
        out.push(path);
    }
}

/// Scans confined non-symlink MP4 videos on disk in priority order:
/// `deliverables/*.mp4`, `ready ones/*.mp4`, `work/**/out/*.mp4` (depth <= 3), `inputs/*.mp4`.
/// Fails closed if `proj_dir` cannot be canonicalized and enforces a strict visited-entry cap.
/// The video an empty timeline is seeded with: the newest `.mp4` in `deliverables/` only.
/// Intermediates in `work/`, raw `inputs/` and `ready ones/` are never seeded. Returns at
/// most one path.
pub(crate) fn scan_project_disk_fallback_videos(proj_dir: &Path) -> Vec<PathBuf> {
    const MAX_SCAN_ENTRIES: usize = 2_000;
    if std::fs::symlink_metadata(proj_dir)
        .map_or(true, |m| m.file_type().is_symlink() || !m.is_dir())
    {
        return Vec::new();
    }
    let Ok(canon_root) = std::fs::canonicalize(proj_dir) else {
        return Vec::new();
    };
    let mut remaining_budget = MAX_SCAN_ENTRIES;
    let mut found = Vec::new();
    collect_confined_mp4s_in_dir(
        &proj_dir.join("deliverables"),
        &canon_root,
        &mut remaining_budget,
        &mut found,
    );
    found
        .into_iter()
        .filter_map(|p| {
            let modified = std::fs::symlink_metadata(&p).ok()?.modified().ok()?;
            Some((modified, p))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
        .map(|(_, p)| p)
        .into_iter()
        .collect()
}

/// Renders `overlays` onto decoded `png_bytes` and writes the result atomically to
/// `<project_dir>/.cache/annotated-frames/frame-<ts>-<hash>.png` inside the confined project root.
#[cfg(test)]
pub fn render_annotated_frame_from_png_bytes(
    png_bytes: &[u8],
    project_dir: &Path,
    video_path: &Path,
    timestamp_ms: u64,
    overlays: &[DrawnOverlay],
) -> Result<PathBuf, String> {
    let indexed: Vec<(usize, DrawnOverlay)> = overlays
        .iter()
        .enumerate()
        .filter(|(_, ov)| ov.tool != DrawTool::Select)
        .map(|(idx, ov)| (idx + 1, ov.clone()))
        .collect();
    render_annotated_frame_from_png_bytes_indexed(
        png_bytes,
        project_dir,
        video_path,
        timestamp_ms,
        &indexed,
    )
}

fn render_annotated_playhead_frame_to_cache(
    project_dir: &Path,
    video_path: &Path,
    timestamp_ms: u64,
    overlays: &[(usize, DrawnOverlay)],
) -> Result<PathBuf, String> {
    let cache_dir = ensure_confined_annotated_cache_dir(project_dir)?;
    let hash_hex = compute_annotated_frame_cache_hash(video_path, timestamp_ms, overlays);
    let dest = cache_dir.join(format!("frame-{timestamp_ms}-{hash_hex}.png"));
    if let Ok(meta) = std::fs::symlink_metadata(&dest) {
        if meta.file_type().is_symlink() {
            return Err("refusing to use symlinked annotated frame".to_owned());
        }
        if meta.is_file() && meta.len() > 0 {
            return Ok(dest);
        }
    }

    let raw_png = extract_playhead_frame_png_bounded(
        video_path,
        Some(project_dir),
        timestamp_ms,
        ANNOTATED_FRAME_FFMPEG_TIMEOUT,
    )?;
    render_annotated_frame_from_png_bytes_indexed(
        &raw_png,
        project_dir,
        video_path,
        timestamp_ms,
        overlays,
    )
}

const TITLE_MEDIA_DOC_EXTS: &[&str] = &[
    ".mp4", ".mkv", ".mov", ".webm", ".avi", ".m4v", ".ts", ".mts", ".wav", ".mp3", ".m4a",
    ".flac", ".ogg", ".aac", ".opus", ".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".bmp",
    ".tif", ".tiff", ".pdf", ".md", ".txt", ".srt", ".vtt", ".ass", ".json", ".csv", ".xml",
    ".fcpxml", ".otio", ".yaml", ".yml", ".toml",
];

fn strip_attached_files_blocks(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let lower = raw.to_ascii_lowercase();
    let open_tag = "<attached_files>";
    let close_tag = "</attached_files>";
    let mut cursor = 0usize;

    while let Some(rel_start) = lower[cursor..].find(open_tag) {
        let start = cursor + rel_start;
        out.push_str(&raw[cursor..start]);
        let after_open = start + open_tag.len();
        if let Some(rel_end) = lower[after_open..].find(close_tag) {
            cursor = after_open + rel_end + close_tag.len();
            out.push(' ');
        } else {
            cursor = raw.len();
            break;
        }
    }
    if cursor < raw.len() {
        out.push_str(&raw[cursor..]);
    }
    out
}

fn ends_with_media_or_doc_ext(token: &str) -> bool {
    let cleaned =
        token.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | ']' | '>'));
    let lower = cleaned.to_ascii_lowercase();
    TITLE_MEDIA_DOC_EXTS.iter().any(|ext| lower.ends_with(ext))
}

fn starts_with_http_scheme(s: &str) -> bool {
    s.as_bytes()
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
        || s.as_bytes()
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
}

fn is_windows_path_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/'))
        || (bytes.len() >= 3 && bytes[0] == b'\\' && bytes[1] == b'\\')
}

fn extract_path_basename(token: &str) -> Option<String> {
    let stripped = token.trim().trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>'
        )
    });
    let without_scheme = if stripped
        .as_bytes()
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file://"))
    {
        &stripped[7..]
    } else {
        stripped
    };
    let name = without_scheme
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(name.to_owned())
}

fn is_leading_slash_skill_token(token: &str) -> bool {
    let trimmed = token.trim();
    if let Some(rest) = trimmed.strip_prefix('/') {
        !rest.is_empty()
            && !rest.contains('/')
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
            && rest.chars().any(|c| c.is_ascii_alphabetic())
    } else {
        trimmed
            .as_bytes()
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"skill://"))
    }
}

fn humanize_skill_slug(token: &str) -> Option<String> {
    let raw_slug = if let Some(rest) = token.trim().strip_prefix('/') {
        rest
    } else {
        token.trim().rsplit('/').next().unwrap_or_default()
    };
    let words: Vec<String> = raw_slug
        .split(['-', '_', ':'])
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if words.is_empty() {
        return None;
    }
    let mut joined = words.join(" ");
    if let Some(first) = joined.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    Some(joined)
}

fn split_title_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            chars.next();
            let mut quoted = String::new();
            let mut closed = false;
            for next in chars.by_ref() {
                if next == quote {
                    closed = true;
                    break;
                }
                quoted.push(next);
            }
            if closed && is_raw_path_token(&quoted) {
                tokens.push(quoted);
            } else {
                for word in quoted.split_whitespace() {
                    tokens.push(word.to_owned());
                }
            }
            continue;
        }
        let mut word = String::new();
        while let Some(&next) = chars.peek() {
            if next.is_whitespace() {
                break;
            }
            word.push(next);
            chars.next();
        }
        if !word.is_empty() {
            tokens.push(word);
        }
    }
    tokens
}

fn is_raw_path_token(token: &str) -> bool {
    let stripped = token.trim().trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>'
        )
    });
    if stripped.is_empty() || starts_with_http_scheme(stripped) {
        return false;
    }
    if stripped
        .as_bytes()
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file://"))
    {
        return true;
    }
    if is_windows_path_prefix(stripped) {
        return true;
    }
    if stripped.starts_with("~/") || stripped.starts_with("./") || stripped.starts_with("../") {
        return stripped.len() > 2;
    }
    if let Some(rest) = stripped.strip_prefix('/') {
        // Multi-segment absolute Unix paths (e.g. /var/home/..., /home/..., /tmp/foo.mp4)
        // are always raw filesystem paths even without a media file extension.
        if rest.contains('/') {
            return true;
        }
        return ends_with_media_or_doc_ext(stripped);
    }
    (stripped.contains('/') || stripped.contains('\\')) && ends_with_media_or_doc_ext(stripped)
}

fn looks_like_path_continuation(tok: &str) -> bool {
    let stripped = tok.trim().trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>'
        )
    });
    if stripped.is_empty() || starts_with_http_scheme(stripped) {
        return false;
    }
    stripped.contains('/') || stripped.contains('\\') || ends_with_media_or_doc_ext(stripped)
}

fn coalesce_unquoted_path_spans(tokens: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    while i < tokens.len() {
        if is_raw_path_token(&tokens[i]) {
            let mut end = i;
            // Extend across space-separated folder/file segments (e.g.
            // `/var/home/editor/Desktop/Clipnic Studio/Projects/take 01.mp4`)
            // while a near lookahead token continues the path with `/` or `\` or a file ext.
            while !ends_with_media_or_doc_ext(&tokens[end]) {
                let lookahead_limit = (end + 5).min(tokens.len());
                let mut next_anchor: Option<usize> = None;
                for (k, candidate) in tokens
                    .iter()
                    .enumerate()
                    .take(lookahead_limit)
                    .skip(end + 1)
                {
                    if is_raw_path_token(candidate) && candidate.starts_with('/') {
                        break;
                    }
                    if looks_like_path_continuation(candidate) {
                        next_anchor = Some(k);
                        break;
                    }
                }
                if let Some(anchor) = next_anchor {
                    end = anchor;
                } else {
                    break;
                }
            }
            if end > i {
                out.push(tokens[i..=end].join(" "));
                i = end + 1;
                continue;
            }
        }
        out.push(tokens[i].clone());
        i += 1;
    }
    out
}

pub fn derive_conv_title(raw: &str) -> String {
    let without_blocks = strip_attached_files_blocks(raw);
    let mut fallback_basename: Option<String> = None;
    let mut fallback_skill: Option<String> = None;
    let mut cleaned_lines: Vec<String> = Vec::new();

    for line in without_blocks.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let remainder = if let Some((before, after)) = trimmed.split_once("<<<") {
            let before_trimmed = before.trim();
            if !before_trimmed.is_empty()
                && (before_trimmed.contains('/')
                    || before_trimmed.contains('\\')
                    || before_trimmed.to_ascii_lowercase().starts_with("file://")
                    || ends_with_media_or_doc_ext(before_trimmed))
            {
                if fallback_basename.is_none() {
                    fallback_basename = extract_path_basename(before_trimmed);
                }
                after.trim()
            } else {
                trimmed
            }
        } else {
            trimmed
        };
        if !remainder.is_empty() {
            cleaned_lines.push(remainder.to_owned());
        }
    }

    let joined = cleaned_lines.join(" ");
    let mut kept_tokens: Vec<String> = Vec::new();
    let split_tokens = split_title_tokens(&joined);
    for token in coalesce_unquoted_path_spans(&split_tokens) {
        if token == "<<<" {
            continue;
        }
        if kept_tokens.is_empty() && is_leading_slash_skill_token(&token) {
            if fallback_skill.is_none() {
                fallback_skill = humanize_skill_slug(&token);
            }
            continue;
        }
        if is_raw_path_token(&token) {
            if fallback_basename.is_none() {
                fallback_basename = extract_path_basename(&token);
            }
            continue;
        }
        kept_tokens.push(token);
    }

    let word = |token: &str| {
        token.trim_matches([',', '.', '!', '?', ':']).to_ascii_lowercase()
    };
    let original_len = kept_tokens.len();
    kept_tokens.retain(|token| !matches!(word(token).as_str(), "uh" | "um"));
    let mut words = kept_tokens.as_slice();
    while let Some(first) = words.first() {
        let second = words.get(1).map(|s| word(s));
        let count = match word(first).as_str() {
            "hey" | "hi" | "hello" | "please" => 1,
            "can" | "could" | "would" if second.as_deref() == Some("you") => 2,
            "help" if second.as_deref() == Some("me") => 2,
            "create" | "make" if second.as_deref() == Some("for")
                && words.get(2).is_some_and(|s| word(s) == "me") => 3,
            _ => break,
        };
        words = &words[count..];
    }
    let candidate = if !words.is_empty() {
        let mut title = words.join(" ");
        if words.len() != original_len && let Some(first) = title.chars().next() {
            title.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        }
        title
    } else if let (Some(skill), Some(base)) = (&fallback_skill, &fallback_basename) {
        format!("{skill}: {base}")
    } else if let Some(base) = fallback_basename {
        base
    } else if let Some(skill) = fallback_skill {
        skill
    } else {
        "New video conversation".to_owned()
    };

    let char_count = candidate.chars().count();
    if char_count <= 56 {
        candidate
    } else {
        let prefix: String = candidate.chars().take(53).collect();
        format!("{}...", prefix.trim_end())
    }
}

pub fn preload_knowledge_doc_entry(
    cache: &mut HashMap<PathBuf, CachedKnowledgeDoc>,
    order: &mut VecDeque<PathBuf>,
    path: &Path,
) {
    let current_modified = std::fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok());
    if let Some(existing) = cache.get(path)
        && current_modified.is_some()
        && existing.modified == current_modified
    {
        return;
    }
    if let Ok(body) = std::fs::read_to_string(path) {
        if !cache.contains_key(path) {
            while cache.len() >= MAX_KNOWLEDGE_DOC_CACHE_ENTRIES
                && let Some(oldest) = order.pop_front()
            {
                cache.remove(&oldest);
            }
            order.push_back(path.to_path_buf());
        }
        cache.insert(
            path.to_path_buf(),
            CachedKnowledgeDoc {
                modified: current_modified,
                body,
            },
        );
    } else if cache.remove(path).is_some() {
        order.retain(|p| p != path);
    }
}

pub fn cache_attachment_meta_entry(
    cache: &mut HashMap<PathBuf, CachedAttachmentMeta>,
    order: &mut VecDeque<PathBuf>,
    path: &Path,
) -> Option<CachedAttachmentMeta> {
    let meta = std::fs::metadata(path).ok()?;
    let entry = CachedAttachmentMeta {
        size_bytes: meta.len(),
        is_dir: meta.is_dir(),
    };
    if !cache.contains_key(path) {
        while cache.len() >= MAX_ATTACHMENT_META_CACHE_ENTRIES
            && let Some(oldest) = order.pop_front()
        {
            cache.remove(&oldest);
        }
        order.push_back(path.to_path_buf());
    }
    cache.insert(path.to_path_buf(), entry);
    Some(entry)
}

pub fn classify_attachment_kind_cached(
    path: &Path,
    meta: Option<CachedAttachmentMeta>,
) -> AttachmentKind {
    if meta.is_some_and(|m| m.is_dir) {
        return AttachmentKind::Folder;
    }
    let ext = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg") => AttachmentKind::Image,
        Some("mp4" | "mov" | "mkv" | "webm") => AttachmentKind::Video,
        Some("wav" | "mp3" | "flac" | "ogg" | "m4a") => AttachmentKind::Audio,
        _ => AttachmentKind::File,
    }
}

fn hex_nibble_local(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_local(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                hex_nibble_local(bytes[i + 1]),
                hex_nibble_local(bytes[i + 2]),
            )
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Pure in-memory path normalization matching `resolve_local_media_target` output paths
/// without any filesystem syscalls (safe to call during GPUI render).
pub fn normalize_local_path_for_match(raw: &str, project_root: Option<&Path>) -> Option<PathBuf> {
    let mut s = raw.trim();
    loop {
        let next = s
            .trim()
            .trim_matches(|c: char| matches!(c, '`' | '\'' | '"' | '<' | '>'))
            .trim_end_matches([',', ';', '.', ':'])
            .trim();
        if next.len() == s.len() {
            break;
        }
        s = next;
    }

    if s.starts_with("file://localhost/") {
        s = &s["file://localhost".len()..];
    } else if let Some(rest) = s.strip_prefix("file://") {
        s = rest;
    }
    if s.contains("://") {
        return None;
    }
    if let Some(idx) = s.find(['#', '?']) {
        s = s[..idx].trim();
    }
    if s.is_empty() {
        return None;
    }

    let decoded = percent_decode_local(s)?;
    let raw_path = Path::new(&decoded);
    if raw_path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    if raw_path.is_absolute() {
        return Some(raw_path.to_path_buf());
    }
    let root = project_root?;
    let mut cur = root.to_path_buf();
    for comp in raw_path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(part) => cur.push(part),
            _ => return None,
        }
    }
    Some(cur)
}

pub fn message_media_cache_key(
    msg: &MessageRecord,
    project_root: Option<&Path>,
) -> (MessageId, u64) {
    use std::hash::{Hash as _, Hasher as _};

    struct Fnv1a64(u64);
    impl std::hash::Hasher for Fnv1a64 {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.0 ^= u64::from(b);
                self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }

    let mut h = Fnv1a64(0xcbf2_9ce4_8422_2325);
    msg.role.as_str().hash(&mut h);
    msg.body.len().hash(&mut h);
    msg.body.hash(&mut h);
    msg.changed_files.len().hash(&mut h);
    for f in &msg.changed_files {
        f.hash(&mut h);
    }
    msg.attachments.len().hash(&mut h);
    for a in &msg.attachments {
        a.hash(&mut h);
    }
    msg.artifact_cards.len().hash(&mut h);
    for card in &msg.artifact_cards {
        card.preview_path.hash(&mut h);
    }
    project_root.hash(&mut h);
    (msg.id.clone(), h.finish())
}

fn dedup_message_attachments(msg: &MessageRecord) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    for path in msg.attachments.iter().chain(msg.changed_files.iter()) {
        let trimmed = path.trim();
        if !trimmed.is_empty() && seen.insert(trimmed) {
            out.push(path.clone());
        }
    }
    out
}

fn compute_message_media_refs(
    msg: &MessageRecord,
    project_root: Option<&Path>,
) -> Vec<ChatMediaRef> {
    match msg.role {
        MessageRole::User => {
            let all_attachments = dedup_message_attachments(msg);
            if all_attachments.is_empty() {
                Vec::new()
            } else {
                extract_local_media_refs("", &all_attachments, &[], project_root)
            }
        }
        MessageRole::Assistant | MessageRole::System => {
            let artifact_paths: Vec<String> = msg
                .artifact_cards
                .iter()
                .filter_map(|card| card.preview_path.clone())
                .collect();
            extract_local_media_refs(&msg.body, &msg.changed_files, &artifact_paths, project_root)
        }
    }
}

pub fn populate_message_media_cache(
    messages: &[MessageRecord],
    project_root: Option<&Path>,
    cache: &mut HashMap<(MessageId, u64), Vec<ChatMediaRef>>,
    order: &mut VecDeque<(MessageId, u64)>,
    attachment_meta_cache: &mut HashMap<PathBuf, CachedAttachmentMeta>,
    attachment_meta_order: &mut VecDeque<PathBuf>,
) -> Vec<ChatMediaRef> {
    let mut all_refs = Vec::new();
    for msg in messages {
        if msg.role == MessageRole::User {
            for raw in dedup_message_attachments(msg) {
                let p = PathBuf::from(&raw);
                if p.is_absolute() {
                    if !attachment_meta_cache.contains_key(&p) {
                        cache_attachment_meta_entry(
                            attachment_meta_cache,
                            attachment_meta_order,
                            &p,
                        );
                    }
                } else if let Some(root) = project_root {
                    let joined = root.join(&p);
                    if let Some(meta) = cache_attachment_meta_entry(
                        attachment_meta_cache,
                        attachment_meta_order,
                        &joined,
                    ) {
                        if !attachment_meta_cache.contains_key(&p) {
                            while attachment_meta_cache.len() >= MAX_ATTACHMENT_META_CACHE_ENTRIES
                                && let Some(oldest) = attachment_meta_order.pop_front()
                            {
                                attachment_meta_cache.remove(&oldest);
                            }
                            attachment_meta_order.push_back(p.clone());
                        }
                        attachment_meta_cache.insert(p, meta);
                    } else if attachment_meta_cache.remove(&p).is_some() {
                        attachment_meta_order.retain(|existing| existing != &p);
                    }
                }
            }
        }
        let key = message_media_cache_key(msg, project_root);
        if let Some(existing) = cache.get(&key) {
            all_refs.extend(existing.iter().cloned());
            continue;
        }
        let refs = compute_message_media_refs(msg, project_root);
        all_refs.extend(refs.iter().cloned());
        cache.retain(|(id, _), _| id != &key.0);
        order.retain(|(id, _)| id != &key.0);
        while cache.len() >= MAX_MSG_MEDIA_REFS_CACHE_ENTRIES
            && let Some(oldest) = order.pop_front()
        {
            cache.remove(&oldest);
        }
        order.push_back(key.clone());
        cache.insert(key, refs);
    }
    all_refs
}

/// Resolves the sibling `clipnic` binary next to the running `clipnic-app` executable (refusing
/// symlinks), falling back to `"clipnic"` on `PATH`.
fn resolve_sibling_vh_bin() -> PathBuf {
    std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("clipnic"))
        .filter(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
        })
        .unwrap_or_else(|| PathBuf::from("clipnic"))
}

fn describe_timeline_op_short(op: &TimelineOp) -> String {
    match op {
        TimelineOp::AddClip {
            label, duration_ms, ..
        } => format!("Add clip '{label}' ({duration_ms} ms)"),
        TimelineOp::SplitAt { timeline_ms } => format!("Split timeline at {timeline_ms} ms"),
        TimelineOp::TrimClip {
            clip_id,
            source_in_ms,
            source_out_ms,
        } => format!("Trim {clip_id} to {source_in_ms}..{source_out_ms} ms"),
        TimelineOp::ReorderClip { from_idx, to_idx } => {
            format!("Reorder clip {from_idx} -> {to_idx}")
        }
        TimelineOp::DeleteClip { clip_id, ripple } => {
            format!("Delete clip {clip_id} (ripple={ripple})")
        }
        TimelineOp::SetTransition {
            clip_id,
            kind,
            duration_ms,
        } => format!("Set transition {kind:?} ({duration_ms} ms) on {clip_id}"),
        TimelineOp::SetColor { clip_id, .. } => format!("Adjust color grade on {clip_id}"),
        TimelineOp::SetTransform { clip_id, .. } => format!("Update transform on {clip_id}"),
        TimelineOp::SetAudio { clip_id, .. } => format!("Adjust audio on {clip_id}"),
        TimelineOp::AddOverlay { overlay } => format!("Add overlay '{}'", overlay.overlay_id),
        TimelineOp::RemoveOverlay { overlay_id } => format!("Remove overlay {overlay_id}"),
        TimelineOp::AddAudioBed { track } => format!("Add audio bed '{}'", track.label),
        TimelineOp::UpdateCaption { cue_id, .. } => format!("Update caption cue {cue_id}"),
        TimelineOp::SlipClip {
            clip_id,
            delta_source_ms,
            ..
        } => format!("Slip {clip_id} by {delta_source_ms} ms"),
        TimelineOp::SetTrackLock { track_id, locked } => {
            format!("Set track '{track_id}' lock={locked}")
        }
        TimelineOp::SetMarker { marker } => {
            format!("Set marker '{}' at {} ms", marker.label, marker.timeline_ms)
        }
        TimelineOp::SetMotionPreset { clip_id, preset } => {
            format!("Apply motion preset {preset:?} on {clip_id}")
        }
        TimelineOp::SetKeyframes { clip_id, keyframes } => {
            format!("Set {} keyframe(s) on {clip_id}", keyframes.len())
        }
        TimelineOp::SetCanvasSpec { width, height, fps } => {
            format!("Set canvas {width}x{height} @ {fps}fps")
        }
        TimelineOp::SetTrackState { track_id, .. } => format!("Update track state '{track_id}'"),
        TimelineOp::SetClipSyncLink { clip_id, sync_link } => {
            format!("Set sync link on {clip_id} -> {sync_link:?}")
        }
    }
}

/// Safely loads a staged `TimelineSuggestionBatch` from
/// `<vault>/Projects/Active/<slug>/work/suggestions/<batch_id>.json` using `O_NOFOLLOW | O_NONBLOCK`,
/// full ancestor symlink refusal from `vault.root()`, bounded read (`<= 1 MiB`), strict batch ID
/// matching, op count cap (`<= 256`), and full `TimelineOp` path confinement validation.
fn load_staged_suggestion_batch(
    vault: &StudioVault,
    slug: &ProjectSlug,
    batch_id: &str,
) -> Option<crate::views::timeline_view::PendingTimelineSuggestion> {
    let proj_dir = vault.project_dir(slug);
    let batch = vh_timeline::load_suggestion_batch(&proj_dir, batch_id).ok()?;
    if vh_mcp::validate_timeline_ops_confined(&proj_dir, &batch.ops).is_err() {
        return None;
    }
    let diff_lines = batch.ops.iter().map(describe_timeline_op_short).collect();
    Some(crate::views::timeline_view::PendingTimelineSuggestion {
        project_slug: Some(slug.clone()),
        batch_id: batch.id,
        author: batch.author,
        summary: batch.summary,
        diff_lines,
        ops: batch.ops,
    })
}

#[cfg(test)]
mod wave0_5_tests {
    #[test]
    fn silence_cut_keeps_both_word_margins() {
        let gap = super::TranscriptGap {
            start_ms: 0,
            end_ms: 900,
            source: (100, 1000),
            clip: 0,
        };
        assert_eq!(gap.padded_cut(), Some((150, 965)));
        assert_eq!(
            super::TranscriptGap {
                source: (100, 264),
                ..gap
            }
            .padded_cut(),
            None
        );
    }

    use super::{
        ActiveChatRun, AttachmentKind, CachedAttachmentMeta, ChatMediaKind, StudioApp,
        cache_attachment_meta_entry, classify_attachment_kind_cached, drain_active_runs_tick,
        message_media_cache_key, mirror_conversation_to_markdown_file,
        normalize_local_path_for_match, persist_engine_switch, populate_message_media_cache,
        preload_knowledge_doc_entry, stop_run_in_pool,
    };
    use std::collections::{HashMap, VecDeque};
    use std::path::Path;
    use std::sync::{Mutex, mpsc};
    use std::time::{Instant, SystemTime};
    use vh_core::{
        AgentId, ConversationId, EngineKind, ExecutionMode, MessageId, MessageRole, ProjectSlug,
        ReasoningEffort, ToolStepRecord,
    };
    use vh_ledger::{
        ConversationRecord, Ledger, MessageStatus, NewConversationParams, NewMessageParams,
    };
    use vh_runtime::{
        DiagnosticsEntry, EngineRunner, PromptInput, RunHandle, RunRequest, StreamEvent,
        StudioDiagnosticsLog, build_prompt, read_recent_log_lines,
    };

    static MOCK_BIN_LOCK: Mutex<()> = Mutex::new(());

    pub(super) fn make_mock_handle() -> (RunHandle, mpsc::Sender<StreamEvent>) {
        let _guard = MOCK_BIN_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let true_bin = if Path::new("/usr/bin/true").is_file() {
            "/usr/bin/true"
        } else {
            "/bin/true"
        };
        let prev = vh_core::compat::var_os("CLIPNIC_CODEX_BIN");
        // SAFETY: serialized under MOCK_BIN_LOCK across all tests in this module.
        unsafe {
            std::env::set_var("CLIPNIC_CODEX_BIN", true_bin);
        }
        let built = build_prompt(&PromptInput {
            engine: EngineKind::Codex,
            stable_studio_context: String::new(),
            project_context: None,
            live_state_block: None,
            role_name: "Test".to_owned(),
            role_contract: "Test".to_owned(),
            execution_mode: ExecutionMode::ReadOnly,
            untrusted_blocks: Vec::new(),
            conversation_history: Vec::new(),
            user_turn: "noop".to_owned(),
        });
        let req = RunRequest::from_built_prompt(
            EngineKind::Codex,
            ExecutionMode::ReadOnly,
            std::env::temp_dir(),
            &built,
            None,
            ReasoningEffort::Low,
            None,
        );
        let runner = EngineRunner::new();
        let mut handle = runner.spawn(&req).expect("spawn /usr/bin/true mock handle");
        // Drain until /usr/bin/true worker thread exits cleanly so zero child processes linger.
        while let Ok(ev) = handle.rx.recv() {
            if matches!(ev, StreamEvent::Finished { .. }) {
                break;
            }
        }
        // SAFETY: serialized under MOCK_BIN_LOCK across all tests in this module.
        unsafe {
            match prev {
                Some(val) => std::env::set_var("CLIPNIC_CODEX_BIN", val),
                None => std::env::remove_var("CLIPNIC_CODEX_BIN"),
            }
        }
        let (tx, rx) = mpsc::channel::<StreamEvent>();
        handle.rx = rx;
        (handle, tx)
    }

    fn create_test_conv(
        ledger: &mut Ledger,
        title: &str,
        engine: EngineKind,
    ) -> ConversationRecord {
        ledger
            .create_conversation(NewConversationParams {
                title: title.to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("secretary"),
                participants: vec![AgentId::new("secretary")],
                engine,
                model: Some("claude-sonnet-5-5-high".to_owned()),
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .expect("create conversation")
    }

    #[test]
    fn derive_conv_title_strips_paths_markers_and_attached_files() {
        assert_eq!(
            StudioApp::derive_conv_title(
                "/var/home/editor/Videos/demo.mkv <<< Fix the intro"
            ),
            "Fix the intro"
        );
        assert_eq!(
            StudioApp::derive_conv_title("file:///tmp/take_01.mp4 trim silence at start"),
            "trim silence at start"
        );
        assert_eq!(
            StudioApp::derive_conv_title(
                "<attached_files>\n/tmp/clip.mp4\n</attached_files>\nColor grade hook"
            ),
            "Color grade hook"
        );
        assert_eq!(
            StudioApp::derive_conv_title("/var/home/editor/Videos/launch_demo.mkv"),
            "launch_demo.mkv"
        );
        assert_eq!(
            StudioApp::derive_conv_title("   \n\t  "),
            "New video conversation"
        );
        let long_unicode = format!("{} cut pacing tighter", "🎬".repeat(50));
        let truncated = StudioApp::derive_conv_title(&long_unicode);
        assert!(truncated.chars().count() <= 56);
        assert!(truncated.ends_with("..."));
    }

    #[test]
    fn concurrent_pool_stop_isolates_conversations_and_checkpoints_interrupted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.sqlite");
        let mut ledger = Ledger::open(&ledger_path).expect("open ledger");
        let conv_a = create_test_conv(&mut ledger, "Chat A", EngineKind::Agy);
        let conv_b = create_test_conv(&mut ledger, "Chat B", EngineKind::Agy);
        drop(ledger);

        let (handle_a, tx_a) = make_mock_handle();
        let (handle_b, tx_b) = make_mock_handle();
        let msg_a = MessageId::generate();
        let msg_b = MessageId::generate();

        let mut active_runs: HashMap<u64, ActiveChatRun> = HashMap::new();
        let mut conv_active_run: HashMap<ConversationId, u64> = HashMap::new();
        let mut pending_team_queues: HashMap<ConversationId, VecDeque<AgentId>> = HashMap::new();
        pending_team_queues.insert(conv_a.id.clone(), VecDeque::from([AgentId::new("lens")]));
        pending_team_queues.insert(conv_b.id.clone(), VecDeque::from([AgentId::new("chroma")]));

        let now = Instant::now();
        active_runs.insert(
            1,
            ActiveChatRun {
                run_id: 1,
                conv_id: conv_a.id.clone(),
                agent_id: AgentId::new("secretary"),
                engine: EngineKind::Agy,
                message_id: msg_a.clone(),
                handle: handle_a,
                started_at: now,
                started_wall_time: SystemTime::now(),
                streamed_text: "Working on Chat A".to_owned(),
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                step_call_ids: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                live_media_refs: Vec::new(),
                input_tokens: 10,
                output_tokens: 20,
                model: None,
                session_id: None,
                discard_session: false,
                last_checkpoint_at: now,
                active_tool_label: None,
                last_output_at: now,
            },
        );
        conv_active_run.insert(conv_a.id.clone(), 1);

        active_runs.insert(
            2,
            ActiveChatRun {
                run_id: 2,
                conv_id: conv_b.id.clone(),
                agent_id: AgentId::new("secretary"),
                engine: EngineKind::Agy,
                message_id: msg_b.clone(),
                handle: handle_b,
                started_at: now,
                started_wall_time: SystemTime::now(),
                streamed_text: "Partial answer for Chat B".to_owned(),
                thinking: vec!["Checking clips".to_owned()],
                tool_steps: Vec::new(),
                step_call_ids: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                live_media_refs: Vec::new(),
                input_tokens: 15,
                output_tokens: 25,
                model: None,
                session_id: None,
                discard_session: false,
                last_checkpoint_at: now,
                active_tool_label: None,
                last_output_at: now,
            },
        );
        conv_active_run.insert(conv_b.id.clone(), 2);

        let diagnostics = StudioDiagnosticsLog::for_vault(dir.path());
        let stopped = stop_run_in_pool(
            &mut active_runs,
            &mut conv_active_run,
            &mut pending_team_queues,
            &ledger_path,
            &diagnostics,
            &conv_b.id,
        );
        assert!(stopped);
        assert!(!conv_active_run.contains_key(&conv_b.id));
        assert!(!active_runs.contains_key(&2));
        assert!(!pending_team_queues.contains_key(&conv_b.id));

        // Chat A must remain running and untouched!
        assert_eq!(conv_active_run.get(&conv_a.id), Some(&1));
        assert!(active_runs.contains_key(&1));
        assert!(pending_team_queues.contains_key(&conv_a.id));

        let ledger = Ledger::open(&ledger_path).expect("reopen ledger");
        let saved_b = ledger.list_messages(&conv_b.id).expect("list chat b msgs");
        assert_eq!(saved_b.len(), 1);
        assert_eq!(saved_b[0].id, msg_b);
        assert_eq!(saved_b[0].status, MessageStatus::Interrupted);
        assert_eq!(saved_b[0].body, "Partial answer for Chat B");

        let log_lines = read_recent_log_lines(diagnostics.log_path(), 16);
        assert!(
            log_lines.iter().any(|line| {
                serde_json::from_str::<DiagnosticsEntry>(line)
                    .is_ok_and(|e| e.event == "run.cancel" && e.run_id == "2")
            }),
            "expected run.cancel entry for stopped run 2 in studio.log"
        );

        drop(tx_a);
        drop(tx_b);
    }

    #[test]
    fn disconnected_worker_recovers_cleanly_without_hanging() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.sqlite");
        let mut ledger = Ledger::open(&ledger_path).expect("open ledger");
        let conv_partial = create_test_conv(&mut ledger, "Partial Disconnect", EngineKind::Agy);
        let conv_empty = create_test_conv(&mut ledger, "Empty Disconnect", EngineKind::Agy);
        drop(ledger);

        let (handle_partial, tx_partial) = make_mock_handle();
        let (handle_empty, tx_empty) = make_mock_handle();
        let msg_partial = MessageId::generate();
        let msg_empty = MessageId::generate();

        tx_partial
            .send(StreamEvent::SessionStarted("sess-abc".to_owned()))
            .expect("send session");
        tx_partial
            .send(StreamEvent::SessionStarted("sess-abc".into()))
            .unwrap();
        tx_partial
            .send(StreamEvent::TextDelta(
                "Recovered partial output".to_owned(),
            ))
            .expect("send delta");
        tx_partial
            .send(StreamEvent::ToolStep {
                call_id: Some("call-1".to_owned()),
                record: ToolStepRecord {
                    name: "ffprobe".to_owned(),
                    summary: "probing clip".to_owned(),
                    ok: true,
                    duration_ms: None,
                },
            })
            .expect("send tool step 1");
        tx_partial
            .send(StreamEvent::ToolStep {
                call_id: Some("call-1".to_owned()),
                record: ToolStepRecord {
                    name: "ffprobe".to_owned(),
                    summary: "probed 1080p60".to_owned(),
                    ok: true,
                    duration_ms: Some(42),
                },
            })
            .expect("send tool step 1 update");
        // Drop both senders without sending Finished to simulate worker crash/disconnect!
        drop(tx_partial);
        drop(tx_empty);

        let mut active_runs: HashMap<u64, ActiveChatRun> = HashMap::new();
        let mut conv_active_run: HashMap<ConversationId, u64> = HashMap::new();
        let now = Instant::now();

        active_runs.insert(
            1,
            ActiveChatRun {
                run_id: 1,
                conv_id: conv_partial.id.clone(),
                agent_id: AgentId::new("secretary"),
                engine: EngineKind::Agy,
                message_id: msg_partial.clone(),
                handle: handle_partial,
                started_at: now,
                started_wall_time: SystemTime::now(),
                streamed_text: String::new(),
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                step_call_ids: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                live_media_refs: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                model: Some("test-model".into()),
                session_id: None,
                discard_session: false,
                last_checkpoint_at: now,
                active_tool_label: None,
                last_output_at: now,
            },
        );
        conv_active_run.insert(conv_partial.id.clone(), 1);

        active_runs.insert(
            2,
            ActiveChatRun {
                run_id: 2,
                conv_id: conv_empty.id.clone(),
                agent_id: AgentId::new("secretary"),
                engine: EngineKind::Agy,
                message_id: msg_empty.clone(),
                handle: handle_empty,
                started_at: now,
                started_wall_time: SystemTime::now(),
                streamed_text: String::new(),
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                step_call_ids: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                live_media_refs: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                model: None,
                session_id: None,
                discard_session: false,
                last_checkpoint_at: now,
                active_tool_label: None,
                last_output_at: now,
            },
        );
        conv_active_run.insert(conv_empty.id.clone(), 2);

        let diagnostics = StudioDiagnosticsLog::for_vault(dir.path());
        diagnostics
            .log_run_start(
                "1",
                EngineKind::Agy.as_str(),
                None,
                "partial disconnect test",
            )
            .expect("log start 1");
        diagnostics
            .log_run_start("2", EngineKind::Agy.as_str(), None, "empty disconnect test")
            .expect("log start 2");

        let (dirty, completed) = drain_active_runs_tick(
            &mut active_runs,
            &mut conv_active_run,
            Some(&conv_partial.id),
            &ledger_path,
            dir.path(),
            &diagnostics,
        );
        assert!(dirty);
        assert_eq!(completed.len(), 2);
        assert!(active_runs.is_empty());
        assert!(conv_active_run.is_empty());

        let ledger = Ledger::open(&ledger_path).expect("reopen ledger");
        // Session was immediately persisted before disconnect.
        let stored_sid = ledger
            .get_conversation_session(
                &conv_partial.id,
                &AgentId::new("secretary"),
                EngineKind::Agy,
            )
            .expect("get session");
        assert_eq!(stored_sid.as_deref(), Some("sess-abc"));

        let saved_partial = ledger
            .list_messages(&conv_partial.id)
            .expect("list partial msgs");
        assert_eq!(saved_partial.len(), 1);
        assert_eq!(saved_partial[0].id, msg_partial);
        assert_eq!(saved_partial[0].status, MessageStatus::Interrupted);
        assert_eq!(saved_partial[0].body, "Recovered partial output");
        // ToolStep with same call_id deduplicated in place!
        assert_eq!(saved_partial[0].tool_steps.len(), 1);
        assert_eq!(saved_partial[0].tool_steps[0].summary, "probed 1080p60");

        let saved_empty = ledger
            .list_messages(&conv_empty.id)
            .expect("list empty msgs");
        assert_eq!(saved_empty.len(), 1);
        assert_eq!(saved_empty[0].id, msg_empty);
        assert_eq!(saved_empty[0].status, MessageStatus::Failed);
        assert!(saved_empty[0].body.contains("disconnected"));

        // Non-active conversation was flagged unread when it finished!
        let convs = ledger.list_conversations().expect("list convs");
        let empty_rec = convs
            .iter()
            .find(|c| c.id == conv_empty.id)
            .expect("find empty conv");
        assert!(empty_rec.unread);

        // Structured diagnostics log records run.start, run.session, and run.disconnect!
        let log_path = dir.path().join("_system").join("logs").join("studio.log");
        assert!(
            log_path.is_file(),
            "studio.log should exist under _system/logs/"
        );
        let entries: Vec<DiagnosticsEntry> = read_recent_log_lines(&log_path, 32)
            .into_iter()
            .map(|line| serde_json::from_str::<DiagnosticsEntry>(&line).expect("parse jsonl"))
            .collect();
        assert_eq!(
            entries
                .iter()
                .filter(|e| e.event == "run.session" && e.run_id == "1")
                .count(),
            1
        );
        assert!(
            entries
                .iter()
                .any(|e| e.event == "run.start" && e.run_id == "1")
        );
        assert!(
            entries
                .iter()
                .any(|e| e.event == "run.start" && e.run_id == "2")
        );
        assert!(entries.iter().any(|e| {
            e.event == "run.session"
                && e.run_id == "1"
                && e.session_id.as_deref() == Some("sess-abc")
        }));
        assert!(
            entries
                .iter()
                .any(|e| e.event == "run.disconnect" && e.run_id == "1"
                    && e.model.as_deref() == Some("test-model")
                    && e.session_id.as_deref() == Some("sess-abc"))
        );
        assert!(
            entries
                .iter()
                .any(|e| e.event == "run.disconnect" && e.run_id == "2")
        );

        // Finalized runs were mirrored to Markdown under <vault_root>/Conversations/.
        let conv_dir = dir.path().join("Conversations");
        let md_files: Vec<_> = std::fs::read_dir(&conv_dir)
            .expect("read Conversations dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "md"))
            .collect();
        assert_eq!(md_files.len(), 2);
    }

    #[test]
    fn mirror_conversation_to_markdown_writes_valid_obsidian_file_without_dashes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.sqlite");
        let mut ledger = Ledger::open(&ledger_path).expect("open ledger");
        let slug = ProjectSlug::parse("launch-film").expect("valid slug");
        let conv = ledger
            .create_conversation(NewConversationParams {
                title: "Tighten hook \u{2014} v1 \u{2013} intro".to_owned(),
                project_slug: Some(slug),
                lead_agent_id: AgentId::new("secretary"),
                participants: vec![AgentId::new("secretary"), AgentId::new("story-editor")],
                engine: EngineKind::Agy,
                model: Some("gemini-4-neon-high".to_owned()),
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .expect("create conversation");

        ledger
            .upsert_conversation_session(
                &conv.id,
                &AgentId::new("secretary"),
                EngineKind::Agy,
                "sess-mirror-77",
            )
            .expect("upsert session");

        ledger
            .append_message(NewMessageParams {
                conversation_id: conv.id.clone(),
                role: MessageRole::User,
                agent_id: None,
                body: "Trim dead air \u{2014} keep the punchline".to_owned(),
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                changed_files: vec!["clips/take1.mp4".to_owned(), "clips/take2.mp4".to_owned()],
                artifact_cards: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                duration_ms: 0,
                session_id: None,
                status: MessageStatus::Completed,
                attachments: vec!["clips/take1.mp4".to_owned()],
            })
            .expect("append user msg");

        ledger
            .append_message(NewMessageParams {
                conversation_id: conv.id.clone(),
                role: MessageRole::Assistant,
                agent_id: Some(AgentId::new("story-editor")),
                body: "Cut 1.4s from intro \u{2013} pacing is sharper now.".to_owned(),
                thinking: vec!["Checking waveform peaks \u{2014} found silence".to_owned()],
                tool_steps: vec![ToolStepRecord {
                    name: "ffprobe".to_owned(),
                    summary: "probed 1080p60".to_owned(),
                    ok: true,
                    duration_ms: Some(35),
                }],
                changed_files: vec!["exports/rough.mp4".to_owned()],
                artifact_cards: Vec::new(),
                input_tokens: 120,
                output_tokens: 80,
                duration_ms: 940,
                session_id: Some("sess-mirror-77".to_owned()),
                status: MessageStatus::Completed,
                attachments: Vec::new(),
            })
            .expect("append assistant msg");
        drop(ledger);

        mirror_conversation_to_markdown_file(dir.path(), &ledger_path, &conv.id, false);

        let conv_dir = dir.path().join("Conversations");
        let md_files: Vec<_> = std::fs::read_dir(&conv_dir)
            .expect("read Conversations dir")
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "md"))
            .collect();
        assert_eq!(md_files.len(), 1);

        let content = std::fs::read_to_string(&md_files[0]).expect("read markdown mirror");
        assert!(content.starts_with("---\n"));
        assert!(content.contains("type: \"conversation\""));
        assert!(content.contains(&format!("id: \"{}\"", conv.id.as_str())));
        assert!(content.contains("project_slug: \"launch-film\""));
        assert!(content.contains("session_id: \"sess-mirror-77\""));
        assert!(content.contains("status: \"completed\""));
        assert!(content.contains("## Turn 1: User"));
        assert!(content.contains("## Turn 2: Assistant (story-editor)"));
        assert!(content.contains("ffprobe: probed 1080p60"));
        assert!(content.contains("Tokens: 200 | Duration: 940 ms"));
        assert!(content.contains("<summary>Thinking</summary>"));
        // Deduplicated attachments union changed_files: take1.mp4 appears only once in Turn 1.
        assert_eq!(content.matches("- clips/take1.mp4").count(), 1);
        assert_eq!(content.matches("- clips/take2.mp4").count(), 1);
        assert!(!content.contains('\u{2014}'), "must contain zero em dashes");
        assert!(!content.contains('\u{2013}'), "must contain zero en dashes");

        // Streaming flag sets status to "streaming".
        mirror_conversation_to_markdown_file(dir.path(), &ledger_path, &conv.id, true);
        let streaming_content = std::fs::read_to_string(&md_files[0]).expect("read streaming md");
        assert!(streaming_content.contains("status: \"streaming\""));

        // Renaming updates filename and deduplicates old title-slug file.
        let mut ledger = Ledger::open(&ledger_path).expect("reopen ledger");
        ledger
            .update_conversation_flags(&conv.id, Some("Final Hook Cut"), None, None, None)
            .expect("rename conv");
        drop(ledger);
        mirror_conversation_to_markdown_file(dir.path(), &ledger_path, &conv.id, false);
        let renamed_files: Vec<_> = std::fs::read_dir(&conv_dir)
            .expect("read Conversations dir after rename")
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "md"))
            .collect();
        assert_eq!(renamed_files.len(), 1);
        assert!(
            renamed_files[0]
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.contains("final-hook-cut"))
        );
    }

    #[test]
    fn engine_switch_persists_runtime_and_clears_stale_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.sqlite");
        let mut ledger = Ledger::open(&ledger_path).expect("open ledger");
        let conv = create_test_conv(&mut ledger, "Engine Switch Test", EngineKind::Claude);
        ledger
            .upsert_conversation_session(
                &conv.id,
                &AgentId::new("secretary"),
                EngineKind::Claude,
                "claude-session-99",
            )
            .expect("upsert session");
        drop(ledger);

        persist_engine_switch(
            &ledger_path,
            &conv.id,
            EngineKind::Agy,
            None,
            ReasoningEffort::High,
            ExecutionMode::Auto,
            true,
        ).unwrap();

        let ledger = Ledger::open(&ledger_path).expect("reopen ledger");
        let updated = ledger
            .list_conversations()
            .expect("list convs")
            .into_iter()
            .find(|c| c.id == conv.id)
            .expect("find conv");
        assert_eq!(updated.engine, EngineKind::Agy);
        assert_eq!(updated.model, None);
        let stale = ledger
            .get_conversation_session(&conv.id, &AgentId::new("secretary"), EngineKind::Claude)
            .expect("get session");
        assert_eq!(stale, None);
    }

    #[test]
    fn drain_appends_error_after_partial_text_and_preserves_tool_name_on_tool_result() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger_path = dir.path().join("ledger.sqlite");
        let mut ledger = Ledger::open(&ledger_path).expect("open ledger");
        let conv = create_test_conv(&mut ledger, "Partial Error & Tool Dedup", EngineKind::Agy);
        drop(ledger);

        let (handle, tx) = make_mock_handle();
        let msg_id = MessageId::generate();

        tx.send(StreamEvent::TextDelta("Drafting scene 1...".to_owned()))
            .expect("send text");
        tx.send(StreamEvent::ToolStep {
            call_id: Some("gem-call-7".to_owned()),
            record: ToolStepRecord {
                name: "write_file".to_owned(),
                summary: "out/scene.json".to_owned(),
                ok: true,
                duration_ms: None,
            },
        })
        .expect("send tool_use");
        tx.send(StreamEvent::ToolStep {
            call_id: Some("gem-call-7".to_owned()),
            record: ToolStepRecord {
                name: "tool_result".to_owned(),
                summary: String::new(),
                ok: false,
                duration_ms: Some(125),
            },
        })
        .expect("send tool_result");
        tx.send(StreamEvent::Finished {
            ok: false,
            exit_code: 1,
            duration_ms: 410,
            error: Some("rate limit exceeded".to_owned()),
        })
        .expect("send failed finished");
        drop(tx);

        let mut active_runs: HashMap<u64, ActiveChatRun> = HashMap::new();
        let mut conv_active_run: HashMap<ConversationId, u64> = HashMap::new();
        let now = Instant::now();
        active_runs.insert(
            1,
            ActiveChatRun {
                run_id: 1,
                conv_id: conv.id.clone(),
                agent_id: AgentId::new("secretary"),
                engine: EngineKind::Agy,
                message_id: msg_id.clone(),
                handle,
                started_at: now,
                started_wall_time: SystemTime::now(),
                streamed_text: String::new(),
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                step_call_ids: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                live_media_refs: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                model: None,
                session_id: None,
                discard_session: false,
                last_checkpoint_at: now,
                active_tool_label: None,
                last_output_at: now,
            },
        );
        conv_active_run.insert(conv.id.clone(), 1);

        let diagnostics = StudioDiagnosticsLog::for_vault(dir.path());
        let (dirty, completed) = drain_active_runs_tick(
            &mut active_runs,
            &mut conv_active_run,
            Some(&conv.id),
            &ledger_path,
            dir.path(),
            &diagnostics,
        );
        assert!(dirty);
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].status, MessageStatus::Failed);

        let ledger = Ledger::open(&ledger_path).expect("reopen ledger");
        let saved = ledger.list_messages(&conv.id).expect("list msgs");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, msg_id);
        assert_eq!(saved[0].status, MessageStatus::Failed);
        assert_eq!(
            saved[0].body,
            "Drafting scene 1...\n\n**Error:** rate limit exceeded"
        );
        assert_eq!(saved[0].tool_steps.len(), 1);
        assert_eq!(saved[0].tool_steps[0].name, "write_file");
        assert_eq!(saved[0].tool_steps[0].summary, "out/scene.json");
        assert!(!saved[0].tool_steps[0].ok);
        assert_eq!(saved[0].tool_steps[0].duration_ms, Some(125));
    }

    #[test]
    fn msg_media_refs_cache_populates_and_invalidates_on_body_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let img_a = dir.path().join("frame-a.png");
        let vid_b = dir.path().join("cut-b.mp4");
        let doc_c = dir.path().join("notes.txt");
        let sub_dir = dir.path().join("b-roll");
        std::fs::write(&img_a, b"png-bytes-12345").expect("write img_a");
        std::fs::write(&vid_b, b"mp4-bytes").expect("write vid_b");
        std::fs::write(&doc_c, b"hello").expect("write doc_c");
        std::fs::create_dir_all(&sub_dir).expect("create b-roll dir");

        let ledger_path = dir.path().join("ledger.sqlite");
        let mut ledger = Ledger::open(&ledger_path).expect("open ledger");
        let conv = create_test_conv(&mut ledger, "Render Cache Test", EngineKind::Agy);
        let mut user_msg = ledger
            .append_message(NewMessageParams {
                conversation_id: conv.id.clone(),
                role: MessageRole::User,
                agent_id: None,
                body: "Review these assets".to_owned(),
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                duration_ms: 0,
                session_id: None,
                status: MessageStatus::Completed,
                attachments: vec![
                    img_a.to_string_lossy().into_owned(),
                    doc_c.to_string_lossy().into_owned(),
                    sub_dir.to_string_lossy().into_owned(),
                ],
            })
            .expect("append user msg");
        let mut assistant_msg = ledger
            .append_message(NewMessageParams {
                conversation_id: conv.id.clone(),
                role: MessageRole::Assistant,
                agent_id: Some(AgentId::new("secretary")),
                body: format!("Rendered frame: {}", img_a.display()),
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                duration_ms: 0,
                session_id: None,
                status: MessageStatus::Completed,
                attachments: Vec::new(),
            })
            .expect("append assistant msg");

        let mut media_cache = HashMap::new();
        let mut media_order = VecDeque::new();
        let mut meta_cache = HashMap::new();
        let mut meta_order = VecDeque::new();

        let refs = populate_message_media_cache(
            &[user_msg.clone(), assistant_msg.clone()],
            Some(dir.path()),
            &mut media_cache,
            &mut media_order,
            &mut meta_cache,
            &mut meta_order,
        );
        assert_eq!(refs.len(), 2);

        let user_key = message_media_cache_key(&user_msg, Some(dir.path()));
        let user_cached = media_cache.get(&user_key).expect("user media cached");
        assert_eq!(user_cached.len(), 1);
        assert_eq!(user_cached[0].path, img_a);
        assert_eq!(user_cached[0].kind, ChatMediaKind::Image);

        let asst_key_v1 = message_media_cache_key(&assistant_msg, Some(dir.path()));
        let asst_cached_v1 = media_cache.get(&asst_key_v1).expect("assistant v1 cached");
        assert_eq!(asst_cached_v1.len(), 1);
        assert_eq!(asst_cached_v1[0].path, img_a);

        // User non-media folder metadata is also pre-cached for zero-IO file pills.
        assert_eq!(
            meta_cache.get(&sub_dir),
            Some(&CachedAttachmentMeta {
                size_bytes: std::fs::metadata(&sub_dir).expect("dir meta").len(),
                is_dir: true,
            })
        );

        // Mutating msg.body must automatically invalidate the old cache key.
        assistant_msg.body = format!("Updated clip: {}", vid_b.display());
        let asst_key_v2 = message_media_cache_key(&assistant_msg, Some(dir.path()));
        assert_ne!(asst_key_v1, asst_key_v2);
        assert!(!media_cache.contains_key(&asst_key_v2));

        // Re-populating replaces the stale entry for the same MessageId.
        populate_message_media_cache(
            &[assistant_msg.clone()],
            Some(dir.path()),
            &mut media_cache,
            &mut media_order,
            &mut meta_cache,
            &mut meta_order,
        );
        assert!(!media_cache.contains_key(&asst_key_v1));
        let asst_cached_v2 = media_cache.get(&asst_key_v2).expect("assistant v2 cached");
        assert_eq!(asst_cached_v2.len(), 1);
        assert_eq!(asst_cached_v2[0].path, vid_b);
        assert_eq!(asst_cached_v2[0].kind, ChatMediaKind::Video);

        // Mutating user attachments also invalidates user cache key.
        user_msg
            .attachments
            .push(vid_b.to_string_lossy().into_owned());
        assert_ne!(
            user_key,
            message_media_cache_key(&user_msg, Some(dir.path()))
        );
    }

    #[test]
    fn attachment_meta_and_knowledge_doc_caches_populate_and_classify_without_io() {
        let dir = tempfile::tempdir().expect("tempdir");
        let clip_path = dir.path().join("hero shot.mp4");
        let folder_path = dir.path().join("footage");
        let note_path = dir.path().join("guide.md");
        std::fs::write(&clip_path, b"0123456789abcdef").expect("write clip");
        std::fs::create_dir_all(&folder_path).expect("create folder");
        std::fs::write(&note_path, "# Studio Guide\nZero IO in render.").expect("write note");

        let mut meta_cache = HashMap::new();
        let mut meta_order = VecDeque::new();
        let clip_meta = cache_attachment_meta_entry(&mut meta_cache, &mut meta_order, &clip_path)
            .expect("clip meta cached");
        let folder_meta =
            cache_attachment_meta_entry(&mut meta_cache, &mut meta_order, &folder_path)
                .expect("folder meta cached");

        assert_eq!(
            clip_meta,
            CachedAttachmentMeta {
                size_bytes: 16,
                is_dir: false,
            }
        );
        assert!(folder_meta.is_dir);
        assert_eq!(
            classify_attachment_kind_cached(&clip_path, Some(clip_meta)),
            AttachmentKind::Video
        );
        assert_eq!(
            classify_attachment_kind_cached(&folder_path, Some(folder_meta)),
            AttachmentKind::Folder
        );

        let mut doc_cache = HashMap::new();
        let mut doc_order = VecDeque::new();
        preload_knowledge_doc_entry(&mut doc_cache, &mut doc_order, &note_path);
        assert_eq!(
            doc_cache.get(&note_path).map(|entry| entry.body.as_str()),
            Some("# Studio Guide\nZero IO in render.")
        );
        let prev_mtime = doc_cache
            .get(&note_path)
            .and_then(|entry| entry.modified)
            .expect("initial note mtime recorded");

        // Modifying a cached wiki note must refresh its cached body on next preload.
        std::fs::write(&note_path, "# Studio Guide v2\nReloaded on mtime change.")
            .expect("update note");
        let bumped_mtime = prev_mtime + std::time::Duration::from_secs(2);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&note_path)
            .expect("open note to bump mtime")
            .set_modified(bumped_mtime)
            .expect("bump note mtime");
        preload_knowledge_doc_entry(&mut doc_cache, &mut doc_order, &note_path);
        assert_eq!(
            doc_cache.get(&note_path).map(|entry| entry.body.as_str()),
            Some("# Studio Guide v2\nReloaded on mtime change.")
        );
        assert_eq!(doc_order.len(), 1);

        // Relative attachment metadata refreshes cleanly when switching project roots.
        let proj_a = dir.path().join("proj-a");
        let proj_b = dir.path().join("proj-b");
        std::fs::create_dir_all(&proj_a).expect("create proj-a");
        std::fs::create_dir_all(&proj_b).expect("create proj-b");
        std::fs::write(proj_a.join("shared.mp4"), b"1234").expect("write proj-a clip");
        std::fs::write(proj_b.join("shared.mp4"), b"1234567890").expect("write proj-b clip");
        let ledger_path = dir.path().join("rel-ledger.sqlite");
        let mut ledger = Ledger::open(&ledger_path).expect("open ledger");
        let conv = create_test_conv(&mut ledger, "Relative Meta Test", EngineKind::Agy);
        let rel_msg = ledger
            .append_message(NewMessageParams {
                conversation_id: conv.id,
                role: MessageRole::User,
                agent_id: None,
                body: "Check shared clip".to_owned(),
                thinking: Vec::new(),
                tool_steps: Vec::new(),
                changed_files: Vec::new(),
                artifact_cards: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                duration_ms: 0,
                session_id: None,
                status: MessageStatus::Completed,
                attachments: vec!["shared.mp4".to_owned()],
            })
            .expect("append rel msg");
        let mut rel_media_cache = HashMap::new();
        let mut rel_media_order = VecDeque::new();
        populate_message_media_cache(
            std::slice::from_ref(&rel_msg),
            Some(&proj_a),
            &mut rel_media_cache,
            &mut rel_media_order,
            &mut meta_cache,
            &mut meta_order,
        );
        assert_eq!(
            meta_cache
                .get(Path::new("shared.mp4"))
                .map(|m| m.size_bytes),
            Some(4)
        );
        populate_message_media_cache(
            std::slice::from_ref(&rel_msg),
            Some(&proj_b),
            &mut rel_media_cache,
            &mut rel_media_order,
            &mut meta_cache,
            &mut meta_order,
        );
        assert_eq!(
            meta_cache
                .get(Path::new("shared.mp4"))
                .map(|m| m.size_bytes),
            Some(10)
        );

        let uri = format!("file://{}", clip_path.to_string_lossy().replace(' ', "%20"));
        assert_eq!(
            normalize_local_path_for_match(&uri, None),
            Some(clip_path.clone())
        );
        assert_eq!(
            normalize_local_path_for_match("./hero shot.mp4", Some(dir.path())),
            Some(clip_path)
        );
    }

    #[test]
    fn load_staged_suggestion_batch_parses_valid_and_refuses_escape() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = vh_vault::StudioVault::new(dir.path().to_path_buf());
        let slug = ProjectSlug::parse("sugg-demo").expect("slug");
        let proj = vault.project_dir(&slug);
        let sugg_dir = proj.join("work/suggestions");
        std::fs::create_dir_all(&sugg_dir).expect("mkdir");

        let batch = vh_timeline::TimelineSuggestionBatch {
            id: "batch-101".to_owned(),
            author: "Vega".to_owned(),
            summary: "Tighten pacing".to_owned(),
            ops: vec![vh_timeline::TimelineOp::SplitAt { timeline_ms: 1_500 }],
            created_ms: 1_700_000_000_000,
        };
        std::fs::write(
            sugg_dir.join("batch-101.json"),
            serde_json::to_string(&batch).expect("json"),
        )
        .expect("write");

        let loaded = super::load_staged_suggestion_batch(&vault, &slug, "batch-101")
            .expect("valid suggestion batch must load");
        assert_eq!(loaded.project_slug.as_ref(), Some(&slug));
        assert_eq!(loaded.batch_id, "batch-101");
        assert_eq!(loaded.author, "Vega");
        assert_eq!(loaded.ops.len(), 1);
        assert_eq!(loaded.diff_lines.len(), 1);

        // Mismatched batch.id inside JSON must be rejected
        let mismatched = vh_timeline::TimelineSuggestionBatch {
            id: "different-id".to_owned(),
            ..batch.clone()
        };
        std::fs::write(
            sugg_dir.join("batch-mismatch.json"),
            serde_json::to_string(&mismatched).expect("json"),
        )
        .expect("write mismatch");
        assert!(super::load_staged_suggestion_batch(&vault, &slug, "batch-mismatch").is_none());

        // Unconfined asset path inside TimelineOp::AddClip must be rejected
        let escaped_op_batch = vh_timeline::TimelineSuggestionBatch {
            id: "batch-evil-op".to_owned(),
            author: "Attacker".to_owned(),
            summary: "Host read".to_owned(),
            ops: vec![vh_timeline::TimelineOp::AddClip {
                asset_path: std::path::PathBuf::from("/etc/passwd"),
                label: "Evil".to_owned(),
                duration_ms: 1_000,
                insert_at: None,
            }],
            created_ms: 1_700_000_000_000,
        };
        std::fs::write(
            sugg_dir.join("batch-evil-op.json"),
            serde_json::to_string(&escaped_op_batch).expect("json"),
        )
        .expect("write evil op");
        assert!(super::load_staged_suggestion_batch(&vault, &slug, "batch-evil-op").is_none());

        // Traversal and invalid batch IDs must be rejected
        assert!(super::load_staged_suggestion_batch(&vault, &slug, "../escape").is_none());
        assert!(super::load_staged_suggestion_batch(&vault, &slug, "sub/batch").is_none());
        assert!(super::load_staged_suggestion_batch(&vault, &slug, "").is_none());

        #[cfg(unix)]
        {
            let outside = dir.path().join("outside.json");
            std::fs::write(&outside, serde_json::to_string(&batch).expect("json")).expect("write");
            std::os::unix::fs::symlink(&outside, sugg_dir.join("sym-batch.json")).expect("symlink");
            assert!(super::load_staged_suggestion_batch(&vault, &slug, "sym-batch").is_none());
        }
    }

    #[test]
    fn derive_conv_title_strips_raw_paths_and_leading_slash_skills() {
        assert_eq!(
            StudioApp::derive_conv_title("/video-polish Fix eye contact and room echo"),
            "Fix eye contact and room echo"
        );
        assert_eq!(
            StudioApp::derive_conv_title("/thumbnail Create 3 bold variants"),
            "Create 3 bold variants"
        );
        assert_eq!(
            StudioApp::derive_conv_title(
                "/pro-blog /var/home/editor/Desktop/notes/launch.md Turn notes into article"
            ),
            "Turn notes into article"
        );
        assert_eq!(
            StudioApp::derive_conv_title("/video-polish"),
            "Video polish"
        );
        assert_eq!(
            StudioApp::derive_conv_title(
                "/video-polish /var/home/editor/Videos/raw_take.mp4"
            ),
            "Video polish: raw_take.mp4"
        );
        assert_eq!(
            StudioApp::derive_conv_title(
                "/var/home/editor/Desktop/shoot_02 Trim dead air at start"
            ),
            "Trim dead air at start"
        );
        assert_eq!(
            StudioApp::derive_conv_title("~/Videos/demo_reel Color grade warm"),
            "Color grade warm"
        );
        assert_eq!(
            StudioApp::derive_conv_title(
                "\"/var/home/editor/Desktop/Clipnic Studio/take 1.mp4\" Tighten hook"
            ),
            "Tighten hook"
        );
        assert_eq!(
            StudioApp::derive_conv_title("/home/editor/Videos/raw-shoot"),
            "raw-shoot"
        );
        assert_eq!(
            StudioApp::derive_conv_title("Compare before/after pacing on 16:9 hook"),
            "Compare before/after pacing on 16:9 hook"
        );
        assert_eq!(
            StudioApp::derive_conv_title(
                "/var/home/editor/Desktop/Clipnic Studio/clip.mp4 Fix eye contact"
            ),
            "Fix eye contact"
        );
        assert_eq!(
            StudioApp::derive_conv_title(
                "/var/home/editor/Desktop/Clipnic Studio/Projects/Active/demo/media/take 01.mp4 Tighten hook"
            ),
            "Tighten hook"
        );
        assert_eq!(
            StudioApp::derive_conv_title(r"C:\Users\editor\Videos\My Take 01.mp4 Color grade warm"),
            "Color grade warm"
        );
        assert_eq!(
            StudioApp::derive_conv_title("Check https://docs.site/guide.md for API"),
            "Check https://docs.site/guide.md for API"
        );
    }

    #[test]
    fn ffmpeg_input_path_validator_blocks_injection_traversal_and_symlinks() {
        let project_tmp = tempfile::tempdir().expect("create project tempdir");
        let media_dir = project_tmp.path().join("media");
        std::fs::create_dir_all(&media_dir).expect("mkdir media");
        let good_file = media_dir.join("clip.mp4");
        std::fs::write(&good_file, b"fake mp4").expect("write clip");

        let validated =
            super::validate_local_ffmpeg_input_path(&good_file, Some(project_tmp.path()))
                .expect("regular local clip accepted");
        assert!(validated.is_absolute());

        // Reject leading '-', protocol prefixes, parent traversal, and directories.
        assert!(super::validate_local_ffmpeg_input_path(Path::new("-foo.mp4"), None).is_err());
        assert!(
            super::validate_local_ffmpeg_input_path(Path::new("file:/etc/passwd"), None).is_err()
        );
        assert!(super::validate_local_ffmpeg_input_path(Path::new("lavfi:testsrc"), None).is_err());
        assert!(
            super::validate_local_ffmpeg_input_path(
                &media_dir.join("../media/clip.mp4"),
                Some(project_tmp.path())
            )
            .is_err()
        );
        assert!(
            super::validate_local_ffmpeg_input_path(&media_dir, Some(project_tmp.path())).is_err()
        );

        // Reject symlinked file and symlinked ancestor directory inside project.
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().expect("outside dir");
            let outside_clip = outside.path().join("secret.mp4");
            std::fs::write(&outside_clip, b"outside").expect("write outside");

            let sym_file = media_dir.join("sym.mp4");
            std::os::unix::fs::symlink(&outside_clip, &sym_file).expect("symlink file");
            assert!(
                super::validate_local_ffmpeg_input_path(&sym_file, Some(project_tmp.path()))
                    .is_err()
            );

            let sym_dir = media_dir.join("sym_dir");
            std::os::unix::fs::symlink(outside.path(), &sym_dir).expect("symlink dir");
            assert!(
                super::validate_local_ffmpeg_input_path(
                    &sym_dir.join("secret.mp4"),
                    Some(project_tmp.path())
                )
                .is_err()
            );
        }
    }

    #[test]
    fn annotated_frame_renderer_draws_all_overlay_shapes_and_confines_cache() {
        use super::{DrawTool, DrawnOverlay};

        let project_tmp = tempfile::tempdir().expect("create project tempdir");
        let base_rgba = image::RgbaImage::from_pixel(320, 180, image::Rgba([24, 24, 28, 255]));
        let mut png_cursor = std::io::Cursor::new(Vec::new());
        base_rgba
            .write_to(&mut png_cursor, image::ImageFormat::Png)
            .expect("encode base png");
        let base_png = png_cursor.into_inner();

        let overlays = vec![
            DrawnOverlay {
                tool: DrawTool::Arrow,
                frame_ms: 2_500,
                start_x: 0.10,
                start_y: 0.20,
                end_x: 0.35,
                end_y: 0.20,
                color: 0xe0_a458,
            },
            DrawnOverlay {
                tool: DrawTool::Rect,
                frame_ms: 2_500,
                start_x: 0.50,
                start_y: 0.15,
                end_x: 0.85,
                end_y: 0.45,
                color: 0x3b_82f6,
            },
            DrawnOverlay {
                tool: DrawTool::Circle,
                frame_ms: 2_500,
                start_x: 0.25,
                start_y: 0.72,
                end_x: 0.35,
                end_y: 0.72,
                color: 0x22_c55e,
            },
            DrawnOverlay {
                tool: DrawTool::Pin,
                frame_ms: 2_500,
                start_x: 0.75,
                start_y: 0.75,
                end_x: 0.75,
                end_y: 0.75,
                color: 0xef_4444,
            },
        ];

        let fake_video = project_tmp.path().join("media/take01.mp4");
        let saved = super::render_annotated_frame_from_png_bytes(
            &base_png,
            project_tmp.path(),
            &fake_video,
            2_500,
            &overlays,
        )
        .expect("render annotated png");

        let canonical_root = std::fs::canonicalize(project_tmp.path()).expect("canonical root");
        let expected_cache_dir = canonical_root.join(".cache").join("annotated-frames");
        assert_eq!(saved.parent(), Some(expected_cache_dir.as_path()));
        let file_name = saved
            .file_name()
            .and_then(|n| n.to_str())
            .expect("filename");
        assert!(
            file_name.starts_with("frame-2500-"),
            "unexpected name: {file_name}"
        );
        assert_eq!(
            saved.extension().and_then(|ext| ext.to_str()),
            Some("png"),
            "unexpected ext: {file_name}"
        );
        assert!(saved.starts_with(&canonical_root));

        // Deterministic cache hit returns exact same path.
        let cached = super::render_annotated_frame_from_png_bytes(
            &base_png,
            project_tmp.path(),
            &fake_video,
            2_500,
            &overlays,
        )
        .expect("cache hit");
        assert_eq!(saved, cached);

        // Reload saved PNG and verify pixels changed for every shape (Arrow, Box, Circle, Pin).
        let decoded = image::open(&saved)
            .expect("open annotated png")
            .into_rgba8();
        assert_eq!(decoded.dimensions(), (320, 180));
        let bg = image::Rgba([24, 24, 28, 255]);
        let region_changed = |x_min: u32, y_min: u32, x_max: u32, y_max: u32| -> bool {
            for y in y_min..=y_max {
                for x in x_min..=x_max {
                    if *decoded.get_pixel(x, y) != bg {
                        return true;
                    }
                }
            }
            false
        };
        // Arrow shaft midpoint around (0.225 * 319, 0.20 * 179) = (72, 36)
        assert!(
            region_changed(65, 30, 80, 42),
            "arrow pixels did not change"
        );
        // Box top edge around (0.675 * 319, 0.15 * 179) = (215, 27)
        assert!(
            region_changed(205, 22, 225, 32),
            "box pixels did not change"
        );
        // Circle right edge around (0.35 * 319, 0.72 * 179) = (112, 129)
        assert!(
            region_changed(104, 122, 120, 136),
            "circle pixels did not change"
        );
        // Pin center around (0.75 * 319, 0.75 * 179) = (239, 134)
        assert!(
            region_changed(232, 127, 246, 141),
            "pin pixels did not change"
        );

        // Symlink escape guard: .cache/annotated-frames pointing outside project_dir must be rejected.
        #[cfg(unix)]
        {
            let escape_project = tempfile::tempdir().expect("escape project");
            let outside_dir = tempfile::tempdir().expect("outside dir");
            let cache_parent = escape_project.path().join(".cache");
            std::fs::create_dir_all(&cache_parent).expect("mkdir .cache");
            std::os::unix::fs::symlink(outside_dir.path(), cache_parent.join("annotated-frames"))
                .expect("symlink annotated-frames");
            let escaped_err = super::render_annotated_frame_from_png_bytes(
                &base_png,
                escape_project.path(),
                &fake_video,
                2_500,
                &overlays,
            );
            assert!(
                escaped_err.is_err(),
                "symlinked annotated-frames dir must be rejected"
            );
        }
    }

    #[test]
    fn resolves_display_name_mentions_to_canonical_specialist_ids() {
        let vault_root =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault");
        let vault = vh_vault::StudioVault::new(vault_root);
        let roles = vault.load_ai_team().expect("load studio-vault ai team");
        assert!(roles.len() >= 15);

        let normalized = super::resolve_display_name_mentions_to_ids(
            "Ask @Dash, @Vega, @Chroma, @Nova, @Echo, @Scout, @Pixel, @Lyra and ignore ops@dash.dev",
            &roles,
        );
        assert!(normalized.contains("@motion"), "got: {normalized}");
        assert!(normalized.contains("@story-editor"), "got: {normalized}");
        assert!(normalized.contains("@colour"), "got: {normalized}");
        assert!(normalized.contains("@secretary"), "got: {normalized}");
        assert!(normalized.contains("@audio"), "got: {normalized}");
        assert!(normalized.contains("@verifier"), "got: {normalized}");
        assert!(normalized.contains("@screen-editor"), "got: {normalized}");
        assert!(normalized.contains("@script"), "got: {normalized}");
        assert!(
            normalized.contains("ops@dash.dev"),
            "email must remain intact"
        );

        let plan = super::plan_team_turns_for_roles(
            &AgentId::new("secretary"),
            &[],
            "Have @Dash animate the opening and @Chroma grade it",
            &roles,
        );
        let ids: Vec<&str> = plan.iter().map(|s| s.agent_id.as_str()).collect();
        assert_eq!(ids, vec!["secretary", "motion", "colour"]);
    }

    #[test]
    fn extract_project_slug_from_text_matches_existing_active_project_only() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let active_dir = tmp.path().join("Projects/Active/brainstein-showcase/work");
        std::fs::create_dir_all(&active_dir).expect("mkdir");

        let found = super::extract_project_slug_from_text(
            "write_file /var/home/editor/Desktop/Clipnic Studio/studio-vault/Projects/Active/brainstein-showcase/work/index.html",
            tmp.path(),
        );
        assert_eq!(
            found.as_ref().map(ProjectSlug::as_str),
            Some("brainstein-showcase")
        );

        let missing = super::extract_project_slug_from_text(
            "Example path: Projects/Active/does-not-exist/work/index.html",
            tmp.path(),
        );
        assert!(missing.is_none());
    }

    #[test]
    fn build_clip_preview_vf_builds_validated_grade_and_transform_filters() {
        let mut clip = vh_timeline::VideoTrackClip {
            clip_id: "c1".into(),
            asset_path: std::path::PathBuf::from("deliverables/clip.mp4"),
            label: "Clip".into(),
            source_in_ms: 0,
            source_out_ms: 4_000,
            transition_in: vh_timeline::TransitionKind::Cut,
            transition_ms: 0,
            color: vh_timeline::ClipColorGrade::default(),
            transform: vh_timeline::ClipTransform::default(),
            speed: 1.0,
            gain_db: 0.0,
            fade_in_ms: 0,
            fade_out_ms: 0,
            muted: false,
            keyframes: Vec::new(),
            sync_link: None,
            generation_meta: None,
        };
        assert_eq!(super::build_clip_preview_vf(&clip), None);

        clip.color.exposure = 0.25;
        clip.color.contrast = 1.15;
        clip.color.saturation = 1.20;
        clip.color.temperature = 0.12;
        clip.transform.flip_x = true;
        clip.transform.flip_y = true;
        clip.transform.crop.left = 0.1;
        clip.transform.crop.right = 0.1;
        clip.transform.rotation_deg = 15.0;

        let vf = super::build_clip_preview_vf(&clip).expect("non-empty preview vf");
        assert!(
            vf.contains("eq=brightness=0.250:contrast=1.150:saturation=1.200"),
            "got {vf}"
        );
        assert!(vf.contains("colorbalance=rs=0.120:bs=-0.120"), "got {vf}");
        assert!(
            vf.contains("crop=w=iw*0.8000:h=ih*1.0000:x=iw*0.1000:y=ih*0.0000"),
            "got {vf}"
        );
        assert!(vf.contains("hflip"), "got {vf}");
        assert!(vf.contains("vflip"), "got {vf}");
        assert!(vf.contains("rotate="), "got {vf}");
        assert!(vh_media::validate_preview_vf_extra(&vf).is_ok());
    }

    #[test]
    fn disk_fallback_video_scan_seeds_only_the_newest_deliverable() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(proj.join("deliverables")).expect("deliv");
        std::fs::create_dir_all(proj.join("ready ones")).expect("ready");
        std::fs::create_dir_all(proj.join("work/showcase/out")).expect("work out");
        std::fs::create_dir_all(proj.join("inputs")).expect("inputs");

        let set_age = |path: &Path, secs_ago: u64| {
            let f = std::fs::File::options()
                .write(true)
                .open(path)
                .expect("open");
            f.set_modified(
                std::time::SystemTime::now()
                    .checked_sub(std::time::Duration::from_secs(secs_ago))
                    .expect("time"),
            )
            .expect("set mtime");
        };
        std::fs::write(proj.join("deliverables/a-old.mp4"), b"m").expect("m");
        set_age(&proj.join("deliverables/a-old.mp4"), 600);
        std::fs::write(proj.join("deliverables/b-new.mp4"), b"n").expect("n");
        set_age(&proj.join("deliverables/b-new.mp4"), 60);
        std::fs::write(proj.join("deliverables/.vh-stage-tmp.mp4"), b"s").expect("s");
        std::fs::write(proj.join("ready ones/c-ready.mp4"), b"r").expect("r");
        std::fs::write(proj.join("work/showcase/out/d-out.mp4"), b"o").expect("o");
        std::fs::write(proj.join("inputs/e-raw.mp4"), b"i").expect("i");

        #[cfg(unix)]
        {
            let outside = tmp.path().join("escape.mp4");
            std::fs::write(&outside, b"e").expect("e");
            std::os::unix::fs::symlink(&outside, proj.join("deliverables/z-symlink.mp4"))
                .expect("sym");
        }

        let found = super::scan_project_disk_fallback_videos(&proj);
        let names: Vec<String> = found
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_owned))
            .collect();
        assert_eq!(names, vec!["b-new.mp4"]);

        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(empty.join("work/out")).expect("work");
        std::fs::write(empty.join("work/out/x.mp4"), b"x").expect("x");
        assert_eq!(
            super::scan_project_disk_fallback_videos(&empty),
            Vec::<std::path::PathBuf>::new()
        );
    }

    #[test]
    fn a1_audibility_respects_mute_and_audio_track_solo() {
        let mut tl = vh_timeline::ProjectTimeline::default();
        assert!(super::is_a1_audible_for_playback(&tl));

        let mut a1_muted = vh_timeline::TrackState::new("A1");
        a1_muted.muted = true;
        tl.tracks.push(a1_muted);
        assert!(!super::is_a1_audible_for_playback(&tl));

        tl.tracks.clear();
        let mut sounds_solo = vh_timeline::TrackState::new("SOUNDS");
        sounds_solo.solo = true;
        tl.tracks.push(sounds_solo);
        assert!(!super::is_a1_audible_for_playback(&tl));

        let mut a1_solo = vh_timeline::TrackState::new("A1");
        a1_solo.solo = true;
        tl.tracks.push(a1_solo);
        assert!(super::is_a1_audible_for_playback(&tl));
    }

    #[test]
    fn playback_durations_split_source_audio_from_wall_clock_video() {
        let (src_2x, out_2x) = super::compute_playback_durations(6_000, 2_000, 2.0);
        assert!((src_2x.expect("src") - 4.0).abs() < 1e-6);
        assert!((out_2x.expect("out") - 2.0).abs() < 1e-6);

        let (src_half, out_half) = super::compute_playback_durations(4_000, 2_000, 0.5);
        assert!((src_half.expect("src") - 2.0).abs() < 1e-6);
        assert!((out_half.expect("out") - 4.0).abs() < 1e-6);

        assert_eq!(
            super::compute_playback_durations(1_000, 1_000, 1.0),
            (None, None)
        );
    }
}

#[cfg(test)]
mod work_safety_tests {
    mod studio_walk {
        include!("state/studio_walk.rs");
        include!("state/drop_tests.rs");
        mod ui_attack {
            include!("ui_attack.rs");
        }
        mod atk2 {
            use super::*;
            include!("state/atk2_tests.rs");
        }

        use crate::views::shell::overlays::{PaletteAction, palette_items, run_palette_action};

        fn settle(app: &mut StudioApp) {
            let start = Instant::now();
            while app.refreshing() {
                assert!(start.elapsed() < Duration::from_secs(5));
                app.poll_refresh();
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn command_test(test: impl FnOnce(&mut StudioApp, &mut Window, &mut Context<StudioApp>)) {
            let (_, _tmp, mut cx, handle, view) = setup_headless_window();
            cx.update_window(handle, |_, w, cx| {
                view.update(cx, |app, cx| {
                    app.create_new_project();
                    // Let GPUI finish the entity update before propagating an assertion failure.
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(app, w, cx)))
                })
            })
            .unwrap()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        }

        fn choose(
            app: &mut StudioApp,
            w: &mut Window,
            cx: &mut Context<StudioApp>,
            query: &str,
            id: &str,
        ) {
            let row = palette_items(app, query)
                .into_iter()
                .find(|r| r.id == id)
                .unwrap();
            run_palette_action(app, row.action, w, cx);
        }

        #[core::prelude::v1::test]
        fn w4_remove_persists() {
            command_test(|app, w, cx| {
                app.add_blank_scene();
                settle(app);
                app.add_blank_scene();
                settle(app);
                let first = app.scenes[0].scene_id.clone();
                choose(app, w, cx, "remove last", "cmd-act-scene-delete");
                settle(app);
                let ledger = vh_ledger::Ledger::open(&app.vault.ledger_path()).unwrap();
                let rows = ledger
                    .list_scene_cards(app.selected_slug.as_ref().unwrap())
                    .unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].scene_id, first);
                assert_eq!(app.scenes.len(), 1);
            });
        }

        #[core::prelude::v1::test]
        fn w4_missing_scene_is_not_success() {
            command_test(|app, w, cx| {
                app.add_blank_scene();
                settle(app);
                app.scenes[0].scene_id = "missing".into();
                choose(app, w, cx, "remove last", "cmd-act-scene-delete");
                settle(app);
                assert!(
                    app.status_notice
                        .as_deref()
                        .unwrap()
                        .contains("Could not remove")
                );
            });
        }

        #[core::prelude::v1::test]
        fn w4_first_pending() {
            use vh_core::SceneStatus::{Approved, Planned};
            command_test(|app, w, cx| {
                for _ in 0..3 {
                    app.add_blank_scene();
                    settle(app);
                }
                for _ in 0..2 {
                    choose(app, w, cx, "first pending", "cmd-act-scene-approve");
                }
                settle(app);
                assert_eq!(
                    app.scenes.iter().map(|s| s.status).collect::<Vec<_>>(),
                    [Approved, Approved, Planned]
                );
                app.approve_all_scenes();
                settle(app);
                choose(app, w, cx, "first pending", "cmd-act-scene-approve");
                assert_eq!(app.status_notice.as_deref(), Some("No pending scenes"));
            });
        }

        #[core::prelude::v1::test]
        fn w4_new_video() {
            let (_, _tmp, mut cx, handle, view) = setup_headless_window();
            let result = cx
                .update_window(handle, |_, w, cx| {
                    view.update(cx, |app, cx| {
                        app.active_section = NavSection::Settings;
                        w.focus(&app.focus_handle, cx);
                        cx.notify();
                    });
                    w.render_frame(cx);
                    w.dispatch_keystroke(Keystroke::parse("ctrl-n").unwrap(), cx);
                    view.update(cx, |app, cx| {
                        (
                            app.active_section,
                            app.start_input.read(cx).focus_handle(cx).is_focused(w),
                        )
                    })
                })
                .unwrap();
            assert_eq!(result, (NavSection::Projects, true));
        }

        #[core::prelude::v1::test]
        fn w4_vertical_export() {
            command_test(|app, w, cx| {
                choose(app, w, cx, "vertical short", "cmd-act-short-9x16");
                assert!(app.export_modal_open);
                assert_eq!(
                    app.selected_export_preset,
                    vh_edl::ExportPresetKind::VerticalShort9x16
                );
            });
        }

        #[core::prelude::v1::test]
        fn w4_no_raw_join() {
            command_test(|app, _, _| {
                assert!(
                    palette_items(app, "join the clips")
                        .iter()
                        .all(|r| r.id != "cmd-act-edl-assemble")
                );
            });
        }

        #[core::prelude::v1::test]
        fn w4_no_voice_placeholders() {
            command_test(|app, _, _| {
                assert!(
                    crate::views::studio_menu::commands(app)
                        .iter()
                        .all(|(group, _, _)| *group != "Record")
                );
                assert!(palette_items(app, "").iter().all(|r| r.group != "Record"));
            });
        }

        #[core::prelude::v1::test]
        fn w4_unique_navigation() {
            command_test(|app, _, _| {
                use crate::views::studio_menu::StudioCommand::{Libraries, Shots};
                let rows = palette_items(app, "");
                assert!(rows.iter().any(|r| r.id == "older-media"));
                assert!(
                    rows.iter()
                        .any(|r| matches!(r.action, PaletteAction::Menu(Shots)))
                );
                assert!(
                    !rows
                        .iter()
                        .any(|r| matches!(r.action, PaletteAction::Menu(Libraries)))
                );
                assert!(!rows.iter().any(|r| r.id == "older-shots"));
            });
        }

        #[core::prelude::v1::test]
        fn w1_equal_clips() {
            draw_cut(&[1000; 34]);
        }

        #[core::prelude::v1::test]
        fn w1_short_tail() {
            draw_cut(&[594_000, 6000]);
        }

        #[core::prelude::v1::test]
        fn w5_m15_timeline_scroll_builds_visible_clips_only() {
            let (_, _tmp, mut cx, handle, view) = setup_headless_window();
            let total_clips = 300usize;
            cx.update(|cx| {
                view.update(cx, |app, cx| {
                    app.create_new_project();
                    app.active_section = NavSection::Studio;
                    let ops: Vec<_> = (0..total_clips)
                        .map(|i| vh_timeline::TimelineOp::AddClip {
                            asset_path: "inputs/test.mp4".into(),
                            label: format!("Clip {i}"),
                            duration_ms: if i + 1 == total_clips { 30_000 } else { 1_906 },
                            insert_at: None,
                        })
                        .collect();
                    app.timeline_history
                        .apply_ops("Human", "Long cut", &ops)
                        .unwrap();
                    app.duration_ms = app.timeline_history.current.timeline.total_duration_ms();
                    app.timeline_zoom = 2.0;
                    cx.notify();
                });
            });
            let draw = |cx: &mut HeadlessAppContext| {
                cx.run_until_parked();
                cx.update_window(handle, |_, w, cx| {
                    w.refresh();
                    w.render_frame(cx);
                })
                .unwrap();
            };
            // First frame measures viewport bounds; second frame draws at zoom=2.0.
            draw(&mut cx);
            draw(&mut cx);

            let bounds_before = cx.update(|cx| view.read(cx).timeline_bounds.get());
            crate::views::timeline_view::reset_test_built_clips();
            cx.update_window(handle, |_, w, cx| {
                w.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: point(
                            bounds_before.origin.x + px(100.),
                            bounds_before.origin.y + px(10.),
                        ),
                        delta: ScrollDelta::Pixels(point(px(-40.), px(0.))),
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .unwrap();
            cx.run_until_parked();
            let built_after_scroll = crate::views::timeline_view::take_test_built_clips();
            let bounds_after = cx.update(|cx| view.read(cx).timeline_bounds.get());
            let dx = f32::from(bounds_before.origin.x - bounds_after.origin.x);
            assert!(
                dx > 0.0,
                "wheel did not scroll timeline: {bounds_before:?} -> {bounds_after:?}"
            );

            // At 2x zoom only about half of the 300 clips are visible plus a small margin.
            assert!(
                built_after_scroll.len() < 210,
                "expected only visible clips plus margin at 2x zoom, built {} of {total_clips}",
                built_after_scroll.len()
            );

            // Every clip overlapping the visible viewport must appear in the built set.
            let expected_visible: Vec<usize> = cx.update(|cx| {
                let app = view.read(cx);
                let tl = &app.timeline_history.current.timeline;
                let dur_f = app.effective_total_duration_ms().max(1) as f32;
                let track_w = f32::from(bounds_after.size.width).max(1.0);
                let viewport_left = f32::from(bounds_before.origin.x);
                let viewport_w = f32::from(bounds_before.size.width) / app.timeline_zoom;
                let vis_min =
                    ((viewport_left - f32::from(bounds_after.origin.x)) / track_w).clamp(0.0, 1.0);
                let vis_max = ((viewport_left + viewport_w - f32::from(bounds_after.origin.x))
                    / track_w)
                    .clamp(0.0, 1.0);
                (0..tl.video_clips.len())
                    .filter(|&i| {
                        let start = tl.clip_start_ms(i);
                        let dur = tl.video_clips[i].effective_duration_ms().max(250);
                        let end = if i + 1 < tl.video_clips.len() {
                            tl.clip_start_ms(i + 1)
                        } else {
                            start.saturating_add(dur)
                        }
                        .max(start.saturating_add(250));
                        let left = (start as f32 / dur_f).clamp(0.0, 0.97);
                        let width = ((end.saturating_sub(start).max(250) as f32) / dur_f)
                            .max(0.03)
                            .min(1.0 - left);
                        left + width >= vis_min && left <= vis_max
                    })
                    .collect()
            });
            assert_ne!(expected_visible, [] as [usize; 0]);
            for idx in &expected_visible {
                assert!(
                    built_after_scroll.contains(idx),
                    "visible clip {idx} missing from built range {built_after_scroll:?}"
                );
            }

            // Zooming in further builds even fewer clips.
            cx.update(|cx| {
                view.update(cx, |app, cx| {
                    app.timeline_zoom = 3.0;
                    cx.notify();
                });
            });
            crate::views::timeline_view::reset_test_built_clips();
            draw(&mut cx);
            let built_at_3x = crate::views::timeline_view::take_test_built_clips();
            assert!(
                built_at_3x.len() < 150,
                "expected fewer clips at 3x zoom, built {} of {total_clips}",
                built_at_3x.len()
            );

            // Clip start positions are computed once for this timeline revision, not per scroll/zoom.
            let recomputes = cx.update(|cx| {
                view.read(cx)
                    .timeline_layout_cache
                    .borrow()
                    .recompute_count()
            });
            assert_eq!(
                recomputes, 1,
                "expected clip starts to be computed once per timeline revision"
            );
        }

        #[core::prelude::v1::test]
        fn w5r_timeline_scroll_across_projects_and_single_frame_zoom() {
            let (_, tmp, mut cx, handle, view) = setup_headless_window();
            macro_rules! app {
                ($a:ident, $body:expr) => {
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
            let vault = StudioVault::new(tmp.path().to_owned());
            frame!();

            for (i, n) in [30usize, 300, 30, 300].into_iter().enumerate() {
                let slug = vh_core::ProjectSlug::parse(&format!("wave-{i}")).unwrap();
                let root = vault.project_dir(&slug);
                std::fs::create_dir_all(&root).unwrap();
                vh_ledger::Ledger::open(&vault.ledger_path())
                    .unwrap()
                    .create_project(
                        &slug,
                        "Wave",
                        vh_core::ProjectKind::Hybrid,
                        &format!("Projects/Active/{slug}"),
                        &vh_core::ClientRequestId::generate(),
                    )
                    .unwrap();
                let mut timeline = vh_timeline::ProjectTimeline::default();
                for c in 0..n {
                    let ms = if c + 1 == n {
                        30_000
                    } else {
                        570_000 / (n - 1)
                    };
                    timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
                        "source.mp4".into(),
                        format!("Clip {c}"),
                        ms as u64,
                    ));
                }
                vh_timeline::TimelineHistory::new(timeline)
                    .save_atomic(&root)
                    .unwrap();

                app!(a, a.active_section = NavSection::Projects);
                frame!();

                app!(a, crate::places::open_video(a, &slug, false));
                let start = Instant::now();
                while !app!(a, {
                    a.tick_background();
                    a.selected_slug.as_ref() == Some(&slug)
                        && a.active_section == NavSection::Studio
                }) {
                    assert!(
                        start.elapsed() < Duration::from_secs(5),
                        "timed out opening {slug}"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
                frame!();
                assert_eq!(
                    app!(a, a.timeline_history.current.timeline.video_clips.len()),
                    n
                );

                // Set zoom to 2.0 and draw ONE frame before wheel scrolling.
                crate::views::timeline_view::reset_test_built_clips();
                app!(a, a.timeline_zoom = 2.0);
                frame!();
                let built_on_zoom_frame = crate::views::timeline_view::take_test_built_clips();
                if n == 300 {
                    assert!(
                        built_on_zoom_frame.len() < 210,
                        "project {i} ({n} clips): expected culled build on first zoom frame, built {} of {n}",
                        built_on_zoom_frame.len()
                    );
                }

                let bounds_before = app!(a, a.timeline_bounds.get());
                let scroll_offset_before = app!(a, a.timeline_scroll_handle.offset());
                assert_eq!(
                    scroll_offset_before.x,
                    px(0.0),
                    "project {i} ({n} clips): scroll offset leaked from previous project"
                );
                let scroll_bounds_before = app!(a, a.timeline_scroll_handle.bounds());
                let scroll_max_before = app!(a, a.timeline_scroll_handle.max_offset());
                crate::views::timeline_view::reset_test_built_clips();
                cx.update_window(handle, |_, w, cx| {
                    w.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: point(
                                bounds_before.origin.x + px(100.),
                                bounds_before.origin.y + px(10.),
                            ),
                            delta: ScrollDelta::Pixels(point(px(-40.), px(0.))),
                            ..Default::default()
                        }),
                        cx,
                    );
                })
                .unwrap();
                cx.run_until_parked();

                let built_after_scroll = crate::views::timeline_view::take_test_built_clips();
                let bounds_after = app!(a, a.timeline_bounds.get());
                let dx = f32::from(bounds_before.origin.x - bounds_after.origin.x);
                assert!(
                    dx > 0.0,
                    "project {i} ({n} clips): wheel did not move ruler: \
                     before={bounds_before:?} after={bounds_after:?} \
                     scroll_offset={scroll_offset_before:?} scroll_bounds={scroll_bounds_before:?} \
                     scroll_max={scroll_max_before:?} built_len={}",
                    built_after_scroll.len()
                );

                if n == 300 {
                    assert!(
                        built_after_scroll.len() < 210,
                        "project {i} ({n} clips): expected culled clip build at 2x zoom, built {} of {n}",
                        built_after_scroll.len()
                    );
                }

                let expected_visible: Vec<usize> = cx.update(|cx| {
                    let app = view.read(cx);
                    let tl = &app.timeline_history.current.timeline;
                    let dur_f = app.effective_total_duration_ms().max(1) as f32;
                    let track_w = f32::from(bounds_after.size.width).max(1.0);
                    let viewport_left = f32::from(app.timeline_scroll_handle.bounds().origin.x);
                    let viewport_w = f32::from(app.timeline_scroll_handle.bounds().size.width);
                    let vis_min = ((viewport_left - f32::from(bounds_after.origin.x)) / track_w)
                        .clamp(0.0, 1.0);
                    let vis_max = ((viewport_left + viewport_w - f32::from(bounds_after.origin.x))
                        / track_w)
                        .clamp(0.0, 1.0);
                    (0..tl.video_clips.len())
                        .filter(|&idx| {
                            let start = tl.clip_start_ms(idx);
                            let dur = tl.video_clips[idx].effective_duration_ms().max(250);
                            let end = if idx + 1 < tl.video_clips.len() {
                                tl.clip_start_ms(idx + 1)
                            } else {
                                start.saturating_add(dur)
                            }
                            .max(start.saturating_add(250));
                            let left = (start as f32 / dur_f).clamp(0.0, 0.97);
                            let width = ((end.saturating_sub(start).max(250) as f32) / dur_f)
                                .max(0.03)
                                .min(1.0 - left);
                            left + width >= vis_min && left <= vis_max
                        })
                        .collect()
                });
                assert!(
                    !expected_visible.is_empty(),
                    "project {i} ({n} clips): expected non-empty visible range"
                );
                for idx in &expected_visible {
                    assert!(
                        built_after_scroll.contains(idx),
                        "project {i} ({n} clips): visible clip {idx} missing from built {built_after_scroll:?}"
                    );
                }

                app!(a, a.timeline_zoom += 0.25);
                frame!();
            }
        }

        fn draw_cut(durations: &[u64]) {
            let (_, _tmp, mut cx, handle, view) = setup_headless_window();
            cx.update(|cx| {
                view.update(cx, |app, cx| {
                    app.create_new_project();
                    app.active_section = NavSection::Studio;
                    let ops = durations
                        .iter()
                        .map(|&duration_ms| vh_timeline::TimelineOp::AddClip {
                            asset_path: "inputs/test.mp4".into(),
                            label: "clip".into(),
                            duration_ms,
                            insert_at: None,
                        })
                        .collect::<Vec<_>>();
                    app.timeline_history
                        .apply_ops("Human", "Cut", &ops)
                        .unwrap();
                    app.duration_ms = durations.iter().sum();
                    cx.notify();
                });
            });
            cx.update_window(handle, |_, w, cx| {
                w.refresh();
                w.render_frame(cx);
            })
            .unwrap();
        }
    }
    use super::{
        ActiveChatRun, StudioApp, docked_round_conversation, run_status_line,
        studio_round_conversation,
    };
    use crate::theme::apply_studio_theme;
    use gpui_kit::gpui;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime};
    use vh_core::{
        AgentId, ApprovalDecision, ClientRequestId, ConversationId, EngineKind, ExecutionMode,
        MessageId, ProjectSlug, ReasoningEffort, ToolStepRecord,
    };
    use vh_ledger::{ConversationRecord, Ledger};
    use vh_mcp::StudioEventBus;
    use vh_vault::StudioVault;

    #[test]
    fn w1r_tiny_badge() {
        let mut img = image::RgbaImage::new(8, 8);
        super::draw_overlay_index_badge(&mut img, 0., 0., 1, image::Rgba([255; 4]));
        assert!(img.pixels().any(|pixel| pixel[3] > 0));
    }

    #[gpui::test]
    fn w1r_refresh_corruption(cx: &mut gpui::TestAppContext) {
        check_corruption(cx, true);
    }

    #[gpui::test]
    fn w1r_reload_corruption(cx: &mut gpui::TestAppContext) {
        check_corruption(cx, false);
    }

    fn check_corruption(cx: &mut gpui::TestAppContext, refresh: bool) {
        let (view, win, vault, tmp) = open_app(cx);
        let (file, original) = view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("Broken").unwrap();
            let file = vh_timeline::TimelineHistory::timeline_file(&vault.project_dir(&slug));
            let original = app.timeline_file_mtime;
            std::fs::write(&file, b"{bad").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(SystemTime::now() + Duration::from_secs(5))
                .unwrap();
            if refresh {
                app.refresh_from_ledger();
            } else {
                app.reload_active_project_timeline(&slug);
            }
            (file, original)
        });
        tick_until(&view, win, "refresh", |app| !app.refreshing());
        view.update_in(win, |app, _, _| {
            assert_eq!(app.timeline_file_mtime, original);
            assert!(app.timeline_blocked);
            assert!(app.timeline_warning.as_deref().unwrap().contains("line 1"));
            app.timeline_add_clip("inputs/test.mp4".into(), "test".into(), 1000);
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 0);
            assert_eq!(std::fs::read(file).unwrap(), b"{bad");
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w1r_unavailable_is_not_corrupt(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("Fault").unwrap();
            let file = vh_timeline::TimelineHistory::timeline_file(&vault.project_dir(&slug));
            std::fs::rename(&file, file.with_extension("orig")).unwrap();
            std::fs::create_dir(&file).unwrap();
            app.select_project(&slug);
            assert!(app.timeline_blocked);
            assert!(!app.can_recover_timeline());
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w2r_studio_recovers_corrupt_sidecar(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("CorruptSidecar").unwrap();
            app.timeline_add_clip("inputs/a.mp4".into(), "a".into(), 2000);
            app.flush_timeline_saves();
            let root = vault.project_dir(&slug);
            let raw = vh_timeline::read_timeline_json(&root)
                .unwrap()
                .expect("timeline");
            let doc: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let slot = doc["history_slot"].as_bool().unwrap();
            let sidecar = root.join("work").join(if slot {
                "timeline.history.1.json"
            } else {
                "timeline.history.0.json"
            });
            std::fs::write(&sidecar, b"{corrupt sidecar").unwrap();

            // Reloading sees corrupt JSON and enables recovery.
            app.reload_active_project_timeline(&slug);
            assert!(app.timeline_blocked);
            assert!(app.can_recover_timeline());

            app.recover_timeline();
            assert!(!app.timeline_blocked);
            assert!(
                vh_timeline::TimelineHistory::load_if_exists(&root)
                    .unwrap()
                    .is_some()
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w2r_blocked_recording_is_logged_and_restored(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("BlockedRec").unwrap();
            let file = vh_timeline::TimelineHistory::timeline_file(&vault.project_dir(&slug));
            std::fs::write(&file, b"{corrupt").unwrap();
            app.reload_active_project_timeline(&slug);
            assert!(app.timeline_blocked);
            assert!(app.can_recover_timeline());

            // Drop a recording onto the currently selected, blocked project.
            app.handle_recording_copied(&slug, "inputs/dropped.mp4", Some(4000), false);

            assert_eq!(app.pending_recordings[&slug].len(), 1);
            let log = std::fs::read_to_string(app.diagnostics.log_path()).unwrap();
            assert!(log.contains("timeline.save") && log.contains("dropped.mp4"));
            app.recover_timeline();
            assert!(!app.timeline_blocked);
            assert!(!app.pending_recordings.contains_key(&slug));
            let clips = &app.timeline_history.current.timeline.video_clips;
            assert_eq!(clips.len(), 1);
            assert_eq!(
                clips[0].asset_path,
                std::path::Path::new("inputs/dropped.mp4")
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w1r_persistent_fault(cx: &mut gpui::TestAppContext) {
        check_persistent_fault(cx, false);
    }

    #[gpui::test]
    fn w1r_async_persistent_fault(cx: &mut gpui::TestAppContext) {
        check_persistent_fault(cx, true);
    }

    fn check_persistent_fault(cx: &mut gpui::TestAppContext, asynchronous: bool) {
        let (view, win, vault, tmp) = open_app(cx);
        let (slug, file) = view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("Fault").unwrap();
            let file = vh_timeline::TimelineHistory::timeline_file(&vault.project_dir(&slug));
            std::fs::rename(&file, file.with_extension("orig")).unwrap();
            std::fs::create_dir(&file).unwrap();
            app.timeline_add_clip("inputs/test.mp4".into(), "test".into(), 1000);
            app.create_new_project();
            if asynchronous {
                app.request_video_open(&slug, false);
            } else {
                app.select_project(&slug);
            }
            (slug, file)
        });
        tick_until(&view, win, "reopen", |app| !app.refreshing());
        view.update_in(win, |app, _, _| {
            assert_eq!(app.selected_slug.as_ref(), Some(&slug));
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            assert!(!app.timeline_blocked);
            assert!(
                app.timeline_warning
                    .as_deref()
                    .unwrap()
                    .starts_with("Not saved")
            );
            std::fs::remove_dir(&file).unwrap();
            std::fs::rename(file.with_extension("orig"), &file).unwrap();
            app.save_timeline(&slug);
            app.flush_timeline_saves();
            assert!(app.timeline_warning.is_none());
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w1r_recording_load_failure(cx: &mut gpui::TestAppContext) {
        check_recording(cx, true);
    }

    #[gpui::test]
    fn w1r_recording_save_failure(cx: &mut gpui::TestAppContext) {
        check_recording(cx, false);
    }

    fn check_recording(cx: &mut gpui::TestAppContext, corrupt: bool) {
        let (view, win, vault, tmp) = open_app(cx);
        let (slug, file) = view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("Recording").unwrap();
            let file = vh_timeline::TimelineHistory::timeline_file(&vault.project_dir(&slug));
            if corrupt {
                std::fs::write(&file, b"{bad").unwrap();
            } else {
                let inactive = (0..2)
                    .map(|i| file.with_file_name(format!("timeline.history.{i}.json")))
                    .find(|p| !p.exists())
                    .unwrap();
                std::fs::create_dir(inactive).unwrap();
            }
            app.create_new_project();
            app.handle_recording_copied(&slug, "inputs/rec.mp4", Some(2000), false);
            (slug, file)
        });
        tick_until(&view, win, "recording error", |app| {
            app.status_notice
                .as_deref()
                .is_some_and(|n| n.contains("Could not add"))
        });
        view.update_in(win, |app, _, _| {
            assert!(app.timeline_warning.is_none());
            if corrupt {
                assert_eq!(std::fs::read(file).unwrap(), b"{bad");
                app.select_project(&slug);
                assert!(app.timeline_blocked);
                app.recover_timeline();
                assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
                assert!(app.timeline_warning.is_some());
            } else {
                assert!(app.unsaved_timelines.contains_key(&slug));
                app.select_project(&slug);
                assert!(app.timeline_warning.is_some());
                assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            }
            let log = std::fs::read_to_string(app.diagnostics.log_path()).unwrap_or_default();
            assert!(log.contains("timeline.save") && log.contains(slug.as_str()));
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w5_unchanged_production_poll_does_not_mark_dirty(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, tmp) = open_app(cx);
        let slug = view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            app.active_section = super::NavSection::Studio;
            app.production_view = None;
            app.production_last_poll = Some(Instant::now());
            slug
        });
        view.update_in(win, |app, _, _| {
            app.production_last_poll = Some(Instant::now());
            app.tick_background();
            // Startup jobs (portraits, doctor, fallback scan, scorecard, listing) report to these.
            // With new ones, the only job event left is the ProductionRead under test.
            app.jobs = crate::jobs::JobQueue::new();
            app.refresh = super::ledger_refresh::Refresh::default();
            app.scorecard_jobs.clear();

            // Unchanged None -> None production poll must not mark the view dirty.
            app.jobs
                .inject(crate::jobs::BackgroundJobEvent::ProductionRead {
                    slug: slug.clone(),
                    production: None,
                });
            assert!(
                !app.tick_background(),
                "unchanged ProductionRead(None) must not mark the view dirty"
            );

            // Changing from None -> Some(prod) must mark the view dirty.
            let prod = vh_produce::Production {
                schema_version: 1,
                production_id: "prod-1".to_owned(),
                slug: slug.to_string(),
                state: vh_produce::ProductionState::Done,
                pid: 1,
                pid_start_ticks: None,
                started_at: String::new(),
                finished_at: None,
                elapsed_ms: 1_000,
                engine: "agy".to_owned(),
                model: None,
                jobs: 1,
                round: 1,
                output: None,
                output_sha256: None,
                verdict: None,
                check_summary: None,
                anti_slideshow: None,
                error: None,
                notes: Vec::new(),
                phases: Vec::new(),
                units: Vec::new(),
            };
            app.jobs
                .inject(crate::jobs::BackgroundJobEvent::ProductionRead {
                    slug: slug.clone(),
                    production: Some(Box::new(prod.clone())),
                });
            assert!(
                app.tick_background(),
                "changed ProductionRead(Some) must mark the view dirty"
            );

            // Identical Some(prod) -> Some(prod) must not mark the view dirty.
            app.jobs
                .inject(crate::jobs::BackgroundJobEvent::ProductionRead {
                    slug,
                    production: Some(Box::new(prod)),
                });
            assert!(
                !app.tick_background(),
                "unchanged ProductionRead(Some) must not mark the view dirty"
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w5_m16_open_video_wakes_without_poll_clock_advance(cx: &mut gpui::TestAppContext) {
        cx.background_executor.allow_parking();
        let (view, win, _vault, tmp) = open_app(cx);
        let slug = view.update_in(win, |app, _, _| {
            let (first, _) = app.seed_idea_project("WakeTarget").unwrap();
            app.seed_idea_project("Other").unwrap();
            app.active_section = super::NavSection::Projects;
            first
        });
        // Start the background loop in idle mode (250ms timer) and park it before clicking.
        let loop_ticks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let loop_ticks_task = Arc::clone(&loop_ticks);
        let loop_task = win.update(|_, cx| {
            let weak = view.downgrade();
            let bg_wake = view.read(cx).background_wake();
            cx.spawn(async move |cx| {
                let mut fast_mode = false;
                loop {
                    let interval_ms = if fast_mode { 40 } else { 250 };
                    super::wait_background_or_wake(
                        &bg_wake,
                        cx.background_executor()
                            .timer(Duration::from_millis(interval_ms)),
                    )
                    .await;
                    loop_ticks_task.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let ok = weak.update(cx, |this, cx| {
                        let dirty = this.tick_background();
                        fast_mode = dirty || this.has_active_background_work();
                        if dirty {
                            cx.notify();
                        }
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            })
        });
        win.run_until_parked();

        view.update_in(win, |app, _, _| {
            crate::places::open_video(app, &slug, false);
        });

        // Do NOT advance the GPUI test clock at all; wait up to 5s wall time for the
        // worker thread to finish and wake the foreground task.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut opened = false;
        while Instant::now() < deadline {
            win.run_until_parked();
            if view.read_with(win, |app, _| {
                app.selected_slug.as_ref() == Some(&slug)
                    && app.active_section == super::NavSection::Studio
            }) {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let diag = view.read_with(win, |app, _| {
            (
                app.selected_slug.clone(),
                app.active_section,
                app.refreshing(),
                loop_ticks.load(std::sync::atomic::Ordering::Relaxed),
            )
        });
        drop(loop_task);
        let _ = std::fs::remove_dir_all(tmp);
        assert!(
            opened,
            "open_video did not show Studio without advancing the test clock by a poll interval; diag={diag:?}"
        );
    }

    /// Ticks until every queued timeline save has landed, and says whether a tick changed the
    /// view. Each round waits for the writer thread and not for a clock, so a slow disk only
    /// makes it later.
    fn poll_saves(app: &mut StudioApp) -> bool {
        let mut dirty = false;
        for _ in 0..20 {
            app.timeline_saver.flush_barrier();
            dirty |= app.tick_background();
            if !app.timeline_saver.has_pending() {
                return dirty;
            }
        }
        panic!("timeline saves are still queued after 20 rounds of the writer");
    }

    #[gpui::test]
    fn w5_timeline_save_off_ui_thread_ordered_with_banner(cx: &mut gpui::TestAppContext) {
        let read_thread_wchar = || -> u64 {
            std::fs::read_to_string("/proc/thread-self/io")
                .expect("proc thread io")
                .lines()
                .find_map(|l| l.strip_prefix("wchar: "))
                .expect("wchar")
                .parse()
                .expect("u64")
        };
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("AsyncSave").unwrap();
            let root = vault.project_dir(&slug);
            for i in 0..10 {
                let mut next = app.timeline_history.current.timeline.clone();
                next.video_clips.push(vh_timeline::VideoTrackClip::new(
                    "inputs/clip.mp4".into(),
                    format!("Clip {i}"),
                    2_000,
                ));
                app.timeline_history.commit_timeline("Human", "seed", next);
            }
            let before_wchar = read_thread_wchar();
            app.save_timeline(&slug);
            let after_wchar = read_thread_wchar();
            assert_eq!(
                after_wchar - before_wchar,
                0,
                "save_timeline must not perform file writes on the UI thread (wrote {} bytes)",
                after_wchar - before_wchar
            );
            // Queue several rapid updates; the latest one must win on disk (ordered writes).
            for rev_i in 1..=8 {
                let mut next = app.timeline_history.current.timeline.clone();
                next.title = format!("Revision {rev_i}");
                app.timeline_history
                    .commit_timeline("Human", "rename", next);
                app.save_timeline(&slug);
            }
            // Wait until all queued saves complete via background polling.
            poll_saves(app);
            let landed = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("saved timeline");
            assert_eq!(landed.current.timeline.title, "Revision 8");
            // Verify strict ordering: even after flushing, earlier revisions never overwrite Revision 8.
            app.flush_timeline_saves();
            let final_saved = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("saved timeline");
            assert_eq!(final_saved.current.timeline.title, "Revision 8");
            assert!(app.timeline_warning.is_none());

            // Force a save failure and confirm the visible failure banner arrives via tick_background
            // and clears once fixed and saved again.
            let file = vh_timeline::TimelineHistory::timeline_file(&root);
            std::fs::rename(&file, file.with_extension("bak")).unwrap();
            std::fs::create_dir(&file).unwrap();
            app.timeline_add_clip("inputs/fail.mp4".into(), "fail".into(), 1_000);
            assert!(
                poll_saves(app),
                "failed async save must mark view dirty to show banner"
            );
            assert!(
                app.timeline_warning
                    .as_deref()
                    .unwrap()
                    .starts_with("Not saved: ")
            );

            // Restore file and confirm next save clears the failure banner.
            std::fs::remove_dir(&file).unwrap();
            std::fs::rename(file.with_extension("bak"), &file).unwrap();
            app.save_timeline(&slug);
            poll_saves(app);
            assert_eq!(app.timeline_warning, None, "failure banner never cleared");
            app.flush_timeline_saves();

            // Verify external concurrent edit still triggers H2/H3 conflict detection and banner.
            let mut external = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("saved timeline");
            let mut ext_tl = external.current.timeline.clone();
            ext_tl.title = "External CLI edit".to_owned();
            external.commit_timeline("CLI", "external", ext_tl);
            external.save_atomic(&root).unwrap();

            app.timeline_add_clip("inputs/conflict.mp4".into(), "conflict".into(), 1_000);
            app.flush_timeline_saves();
            assert!(
                app.timeline_warning
                    .as_deref()
                    .unwrap()
                    .starts_with("Not saved: "),
                "concurrent external edit must surface conflict banner"
            );
            let on_disk = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("external timeline preserved");
            assert_eq!(on_disk.current.timeline.title, "External CLI edit");
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    fn lock_timeline_file_exclusive_for_test(root: &std::path::Path) -> std::fs::File {
        let work = root.join("work");
        std::fs::create_dir_all(&work).expect("work dir");
        let lock_path = work.join("timeline.lock");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .expect("open timeline.lock");
        file.lock().expect("exclusive lock timeline.lock");
        file
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn ga_neon_journal_write_failure_on_return(cx: &mut gpui::TestAppContext) {
        use std::os::unix::process::ExitStatusExt as _;
        let slug = vh_core::ProjectSlug::parse("limited").unwrap();
        if let Some(path) = std::env::var_os("GA_NEON_LIMITED") {
            cx.update(|cx| {
                gpui_kit::init(cx);
                apply_studio_theme(true, None, cx);
            });
            let vault = StudioVault::new(PathBuf::from(path));
            let root = vault.project_dir(&slug);
            let bus = Arc::new(StudioEventBus::new());
            let (view, win) =
                cx.add_window_view(|window, cx| StudioApp::new(vault, bus, window, cx));
            view.update_in(win, |app, _, _| {
                unsafe extern "C" {
                    fn raise(sig: std::ffi::c_int) -> std::ffi::c_int;
                }
                app.select_project(&slug);
                app.flush_timeline_saves();
                let _lock = lock_timeline_file_exclusive_for_test(&root);
                app.timeline_add_clip("inputs/x.mp4".into(), "Limited".into(), 1000);
                assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
                assert!(!root.join("work/timeline.journal").exists());
                if app.timeline_warning.is_some() {
                    std::process::exit(42);
                }
                // SAFETY: only terminate this disposable test child.
                unsafe { raise(9) };
            });
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(dir.path().to_path_buf());
        let root = vault.project_dir(&slug);
        std::fs::create_dir_all(vault.ledger_path().parent().unwrap()).unwrap();
        drop(vh_ledger::Ledger::open(&vault.ledger_path()).unwrap());
        vh_timeline::TimelineHistory::load_or_init(&root, "Before", &[]).unwrap();
        let status = std::process::Command::new("/bin/bash")
            .args([
                "-c",
                "trap '' XFSZ; exec prlimit --fsize=262144 -- \"$@\"",
                "limited",
            ])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "state::work_safety_tests::ga_neon_journal_write_failure_on_return",
            ])
            .env("GA_NEON_LIMITED", dir.path())
            .status()
            .unwrap();
        if status.code() == Some(42) {
            return;
        }
        assert_eq!(status.signal(), Some(9));
        let disk = vh_timeline::TimelineHistory::load_if_exists(&root)
            .unwrap()
            .unwrap();
        assert_eq!(
            disk.current.timeline.video_clips.len(),
            1,
            "edit returned without warning and was lost"
        );
    }

    #[gpui::test]
    fn ga_neon_quick_switch(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (a, _) = app.seed_idea_project("Alpha").unwrap();
            let (b, _) = app.seed_idea_project("Beta").unwrap();
            for _ in 0..5 {
                for slug in [&a, &b] {
                    app.select_project(slug);
                    app.timeline_add_clip("inputs/test.mp4".into(), slug.as_str().into(), 1000);
                }
            }
            app.select_project(&a);
            for slug in [&a, &b] {
                let root = vault.project_dir(slug);
                let h = vh_timeline::TimelineHistory::load_if_exists(&root)
                    .unwrap()
                    .unwrap();
                assert_eq!(h.current.timeline.video_clips.len(), 5);
                assert!(
                    h.current
                        .timeline
                        .video_clips
                        .iter()
                        .all(|c| c.label == slug.as_str())
                );
                assert!(!root.join("work/timeline.journal").exists());
            }
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w5r2_async_save_preserves_inplace_duration_probe_while_in_flight(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("ProbePreserve").unwrap();
            app.flush_timeline_saves();
            let root = vault.project_dir(&slug);

            // Stall Save 1 on timeline.lock while an in-place duration probe arrives.
            let lock = lock_timeline_file_exclusive_for_test(&root);
            app.timeline_add_clip("inputs/clip.mp4".into(), "Clip".into(), 1_000);
            let rev = app.timeline_history.current.revision;
            let clip_id = app.timeline_history.current.timeline.video_clips[0]
                .clip_id
                .clone();
            assert_eq!(
                app.timeline_history.current.timeline.video_clips[0].source_out_ms,
                1_000
            );

            app.jobs
                .inject(crate::jobs::BackgroundJobEvent::TimelineMediaDurationReady {
                    slug: slug.clone(),
                    revision: rev,
                    clip_id,
                    is_audio: false,
                    duration_ms: 5_000,
                });
            app.tick_background();
            assert_eq!(
                app.timeline_history.current.timeline.video_clips[0].source_out_ms,
                5_000,
                "probe must update in-memory duration before save finishes"
            );
            assert_eq!(app.timeline_saver.resave_slug.as_ref(), Some(&slug));

            drop(lock);
            app.flush_timeline_saves();

            let mem_out = app.timeline_history.current.timeline.video_clips[0].source_out_ms;
            let disk = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("saved");
            let disk_out = disk.current.timeline.video_clips[0].source_out_ms;
            assert_eq!(
                (mem_out, disk_out),
                (5_000, 5_000),
                "finished background save must preserve and persist in-place probed duration (mem={mem_out}, disk={disk_out})"
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w5r2_async_save_undo_plus_refresh_preserves_undo(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("UndoPreserve").unwrap();
            app.flush_timeline_saves();
            let settle_deadline = Instant::now() + Duration::from_secs(5);
            while app.refreshing() {
                app.tick_background();
                assert!(Instant::now() < settle_deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            let root = vault.project_dir(&slug);

            // Ensure filesystem mtime of rev 2 is distinct from rev 1.
            std::thread::sleep(Duration::from_millis(20));

            // Edit 1 writes to disk on the worker thread before poll_timeline_saves drains it.
            app.timeline_add_clip("inputs/u1.mp4".into(), "U1".into(), 2_000);
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Ok(Some(disk)) = vh_timeline::TimelineHistory::load_if_exists(&root)
                    && disk.current.timeline.video_clips.len() == 1
                {
                    break;
                }
                assert!(Instant::now() < deadline, "rev 1 never landed on disk");
                std::thread::sleep(Duration::from_millis(5));
            }

            // User immediately hits Undo, which queues a follow-up save and calls refresh_from_ledger.
            app.timeline_undo();
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 0);

            // Give the refresh background thread time to complete.
            std::thread::sleep(Duration::from_millis(100));

            app.tick_background();
            app.flush_timeline_saves();

            let mem_clips = app.timeline_history.current.timeline.video_clips.len();
            let disk = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("disk");
            let disk_clips = disk.current.timeline.video_clips.len();
            assert_eq!(
                (mem_clips, disk_clips),
                (0, 0),
                "refresh during pending/undrained save must preserve in-memory undo and persist it (mem_clips={mem_clips}, disk_clips={disk_clips})"
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w5r2_async_save_external_cli_conflict_between_saves(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("ConflictBetween").unwrap();
            app.flush_timeline_saves();
            let root = vault.project_dir(&slug);

            app.timeline_add_clip("inputs/s1.mp4".into(), "S1".into(), 1_000);
            app.flush_timeline_saves();

            let mut cli = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("saved");
            let mut cli_tl = cli.current.timeline.clone();
            cli_tl.title = "CLI-Wrote-Between".to_owned();
            cli.commit_timeline("CLI", "cli-edit", cli_tl);
            cli.save_atomic(&root).unwrap();

            let lock = lock_timeline_file_exclusive_for_test(&root);
            app.timeline_add_clip("inputs/s2.mp4".into(), "S2".into(), 1_000);
            app.timeline_add_clip("inputs/s3.mp4".into(), "S3".into(), 1_000);
            drop(lock);
            app.flush_timeline_saves();

            assert!(
                app.timeline_warning
                    .as_deref()
                    .is_some_and(|w| w.starts_with("Not saved: ")),
                "expected conflict banner, got {:?}",
                app.timeline_warning
            );
            let disk = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("disk");
            assert_eq!(disk.current.timeline.title, "CLI-Wrote-Between");
            assert_eq!(disk.current.timeline.video_clips.len(), 1);
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w5r2_async_save_slow_lock_orders_many_edits_and_flushes(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug_a, _) = app.seed_idea_project("SlowOrderA").unwrap();
            app.flush_timeline_saves();
            let root_a = vault.project_dir(&slug_a);

            let lock = lock_timeline_file_exclusive_for_test(&root_a);
            app.timeline_add_clip("inputs/c0.mp4".into(), "C0".into(), 2_000);
            assert!(app.timeline_saver.in_flight.is_some());

            for i in 1..=20u64 {
                let mut next = app.timeline_history.current.timeline.clone();
                next.title = format!("SlowRev-{i}");
                app.timeline_history
                    .commit_timeline("Human", "rename", next);
                app.save_timeline(&slug_a);
            }
            assert_eq!(app.timeline_saver.resave_slug.as_ref(), Some(&slug_a));

            let release = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                drop(lock);
            });
            let (slug_b, _) = app.seed_idea_project("SlowOrderB").unwrap();
            release.join().unwrap();

            let disk_a = vh_timeline::TimelineHistory::load_if_exists(&root_a)
                .unwrap()
                .expect("disk A");
            assert_eq!(disk_a.current.timeline.title, "SlowRev-20");
            assert_eq!(disk_a.current.timeline.video_clips.len(), 1);
            assert!(app.timeline_warning.is_none());

            app.flush_timeline_saves();
            let root_b = vault.project_dir(&slug_b);
            let lock_b = lock_timeline_file_exclusive_for_test(&root_b);
            app.timeline_add_clip("inputs/b1.mp4".into(), "B1".into(), 1_500);
            let release_b = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                drop(lock_b);
            });
            app.reload_active_project_timeline(&slug_b);
            release_b.join().unwrap();
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            let disk_b = vh_timeline::TimelineHistory::load_if_exists(&root_b)
                .unwrap()
                .expect("disk B");
            assert_eq!(disk_b.current.timeline.video_clips.len(), 1);
        });

        let (slug_drop, root_drop) = view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("DropFlush").unwrap();
            app.flush_timeline_saves();
            let root = vault.project_dir(&slug);
            (slug, root)
        });
        let lock_drop = lock_timeline_file_exclusive_for_test(&root_drop);
        view.update_in(win, |app, _, _| {
            let mut next = app.timeline_history.current.timeline.clone();
            next.title = "SavedOnDrop".to_owned();
            app.timeline_history.commit_timeline("Human", "drop", next);
            app.save_timeline(&slug_drop);
            assert!(app.timeline_saver.has_pending());
        });
        let release_drop = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            drop(lock_drop);
        });
        drop(view);
        cx.update(|cx| {
            for w in cx.windows() {
                let _ = w.update(cx, |_, window, _| window.remove_window());
            }
        });
        release_drop.join().unwrap();

        let disk_drop = vh_timeline::TimelineHistory::load_if_exists(&root_drop)
            .unwrap()
            .expect("disk drop");
        assert_eq!(
            disk_drop.current.timeline.title, "SavedOnDrop",
            "Drop must flush pending async timeline save"
        );
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w5r2_async_save_own_write_not_treated_as_external_refresh(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("OwnWriteRefresh").unwrap();
            app.flush_timeline_saves();
            let settle = Instant::now() + Duration::from_secs(5);
            while app.refreshing() {
                app.tick_background();
                assert!(Instant::now() < settle);
                std::thread::sleep(Duration::from_millis(5));
            }
            let root = vault.project_dir(&slug);

            // Stall Save 1, then trigger a refresh while Save 1 is in flight and also inject
            // an in-place probe duration change + a refresh when mtime is stale.
            let lock = lock_timeline_file_exclusive_for_test(&root);
            app.timeline_add_clip("inputs/own.mp4".into(), "Own".into(), 1_000);
            let rev = app.timeline_history.current.revision;
            let clip_id = app.timeline_history.current.timeline.video_clips[0]
                .clip_id
                .clone();
            app.refresh_from_ledger();
            app.jobs.inject(
                crate::jobs::BackgroundJobEvent::TimelineMediaDurationReady {
                    slug: slug.clone(),
                    revision: rev,
                    clip_id,
                    is_audio: false,
                    duration_ms: 4_500,
                },
            );
            app.tick_background();
            drop(lock);
            app.flush_timeline_saves();

            // Even if timeline_file_mtime is cleared so refresh reads our own saved file from disk,
            // our own write must not trigger an external reload or wipe an active in-place edit.
            let epoch_before = app.timeline_saver.epoch;
            app.timeline_file_mtime = None;
            app.refresh_from_ledger();
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.refreshing() {
                app.tick_background();
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(
                app.timeline_saver.epoch, epoch_before,
                "own write must be recognized as ours rather than externally reloaded"
            );
            assert_eq!(
                app.timeline_history.current.timeline.video_clips[0].source_out_ms,
                4_500
            );
            assert!(
                app.timeline_file_mtime.is_some(),
                "own write recognition must resync timeline_file_mtime"
            );

            // External CLI write after our save must still be detected and loaded by refresh.
            let mut external = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("disk");
            let mut ext_tl = external.current.timeline.clone();
            ext_tl.title = "ExternalAfterOwn".to_owned();
            external.commit_timeline("CLI", "ext", ext_tl);
            std::thread::sleep(Duration::from_millis(20));
            external.save_atomic(&root).unwrap();

            app.refresh_from_ledger();
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.refreshing() {
                app.tick_background();
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_ne!(
                app.timeline_saver.epoch, epoch_before,
                "external CLI write must be loaded as an external change"
            );
            assert_eq!(
                app.timeline_history.current.timeline.title,
                "ExternalAfterOwn"
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[cfg(target_os = "linux")]
    #[::core::prelude::v1::test]
    fn w5r2_async_save_sigkill_window_measurement() {
        use super::{BackgroundWake, TimelineSaveWorker};
        use vh_core::ProjectSlug;

        unsafe extern "C" {
            fn raise(sig: std::ffi::c_int) -> std::ffi::c_int;
        }
        if let Some(root_str) = std::env::var_os("W5R2_SIGKILL_CHILD_ROOT") {
            let root = PathBuf::from(root_str);
            let slug = ProjectSlug::parse("sigkill-proj").unwrap();
            let mut hist = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("seed timeline");
            let mut worker = TimelineSaveWorker::default();
            let wake = Arc::new(BackgroundWake::new());
            worker.ensure_started(Arc::clone(&wake));
            worker.flush_barrier();

            let mut next = hist.current.timeline.clone();
            next.title = "EditedBeforeSigkill".to_owned();
            hist.commit_timeline("Human", "edit", next);
            let _ = worker.enqueue(slug, root, hist, wake);
            unsafe {
                raise(9);
            }
            unreachable!();
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let trials = 20usize;
        let mut persisted = 0usize;
        let mut lost = 0usize;

        for i in 0..trials {
            let root = tmp.path().join(format!("trial-{i}"));
            vh_timeline::TimelineHistory::load_or_init(&root, "InitialTitle", &[]).unwrap();

            let status = std::process::Command::new(std::env::current_exe().expect("exe"))
                .args([
                    "--exact",
                    "state::work_safety_tests::w5r2_async_save_sigkill_window_measurement",
                    "--nocapture",
                ])
                .env("W5R2_SIGKILL_CHILD_ROOT", &root)
                .status()
                .expect("spawn sigkill child");
            assert!(
                !status.success(),
                "child must be terminated by SIGKILL, got {status:?}"
            );

            let disk = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("timeline must remain valid JSON on disk");
            if disk.current.timeline.title == "EditedBeforeSigkill" {
                persisted += 1;
            } else {
                assert_eq!(disk.current.timeline.title, "InitialTitle");
                lost += 1;
            }
        }

        let mut windows_us = Vec::with_capacity(trials);
        let mut worker = TimelineSaveWorker::default();
        let wake = Arc::new(BackgroundWake::new());
        worker.ensure_started(Arc::clone(&wake));
        worker.flush_barrier();
        let slug = ProjectSlug::parse("window-proj").unwrap();
        let win_root = tmp.path().join("window");
        let mut hist = vh_timeline::TimelineHistory::load_or_init(&win_root, "Start", &[]).unwrap();
        for i in 1..=trials {
            let expected = format!("Win-{i}");
            let mut next = hist.current.timeline.clone();
            next.title = expected.clone();
            hist.commit_timeline("Human", "win", next);
            let t0 = Instant::now();
            let _ = worker.enqueue(
                slug.clone(),
                win_root.clone(),
                hist.clone(),
                Arc::clone(&wake),
            );
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Ok(Some(disk)) = vh_timeline::TimelineHistory::load_if_exists(&win_root)
                    && disk.current.timeline.title == expected
                {
                    windows_us.push(t0.elapsed().as_micros());
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            worker.flush_barrier();
            let outcomes = worker.drain_outcomes();
            hist = outcomes.into_iter().last().unwrap().history;
        }
        worker.shutdown();
        windows_us.sort_unstable();
        let min_us = windows_us[0];
        let med_us = windows_us[windows_us.len() / 2];
        let max_us = windows_us[windows_us.len() - 1];
        eprintln!(
            "SIGKILL_ASYNC_WINDOW: trials={trials} persisted={persisted} lost={lost} window_us(min={min_us}, median={med_us}, max={max_us})"
        );
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn g_neon_studio_edit_survives_immediate_sigkill_20_trials(cx: &mut gpui::TestAppContext) {
        use vh_core::ProjectSlug;
        unsafe extern "C" {
            fn raise(sig: std::ffi::c_int) -> std::ffi::c_int;
        }
        if let Some(vault_str) = std::env::var_os("CLIPNIC_GNEON_SIGKILL_VAULT") {
            let vault_dir = PathBuf::from(vault_str);
            cx.update(|cx| {
                gpui_kit::init(cx);
                apply_studio_theme(true, None, cx);
            });
            let vault = StudioVault::new(vault_dir);
            let bus = Arc::new(StudioEventBus::new());
            let (view, win) =
                cx.add_window_view(|window, cx| StudioApp::new(vault, bus, window, cx));
            let slug = ProjectSlug::parse("sigkill-edit").expect("slug");
            view.update_in(win, |app, _, _| {
                app.select_project(&slug);
                app.timeline_add_clip(
                    "inputs/after_edit.mp4".into(),
                    "SurvivedSigkill".into(),
                    2_500,
                );
                // Immediately SIGKILL the Studio process right after the edit call returns.
                unsafe {
                    raise(9);
                }
                unreachable!();
            });
            return;
        }

        let trials = 20usize;
        let mut persisted = 0usize;
        let mut lost = 0usize;
        let slug = ProjectSlug::parse("sigkill-edit").expect("slug");

        for i in 0..trials {
            let tmp = std::env::temp_dir().join(format!(
                "vh-gneon-sigkill-{i}-{}",
                ulid::Ulid::new().to_string().to_ascii_lowercase()
            ));
            std::fs::create_dir_all(&tmp).expect("tmp");
            let vault = StudioVault::new(tmp.clone());
            let root = vault.project_dir(&slug);
            std::fs::create_dir_all(vault.ledger_path().parent().expect("ledger parent"))
                .expect("system dir");
            let _ = vh_ledger::Ledger::open(&vault.ledger_path()).expect("ledger");
            vh_timeline::TimelineHistory::load_or_init(&root, "BeforeSigkill", &[]).unwrap();

            let status = std::process::Command::new(std::env::current_exe().expect("exe"))
                .args([
                    "--exact",
                    "state::work_safety_tests::g_neon_studio_edit_survives_immediate_sigkill_20_trials",
                ])
                .env("CLIPNIC_GNEON_SIGKILL_VAULT", &tmp)
                .status()
                .expect("spawn studio sigkill child");
            assert!(
                !status.success(),
                "trial {i}: child must die by SIGKILL, got {status:?}"
            );

            let disk = vh_timeline::TimelineHistory::load_if_exists(&root)
                .unwrap()
                .expect("timeline must remain valid after SIGKILL");
            let survived_disk = disk
                .current
                .timeline
                .video_clips
                .first()
                .is_some_and(|c| c.label == "SurvivedSigkill")
                && disk.can_undo();
            if survived_disk {
                // On the first surviving trial, also verify StudioApp reopen sees the edit.
                if persisted == 0 {
                    cx.update(|cx| {
                        gpui_kit::init(cx);
                        apply_studio_theme(true, None, cx);
                    });
                    let bus = Arc::new(StudioEventBus::new());
                    let v = vault.clone();
                    let (view, win) =
                        cx.add_window_view(|window, cx| StudioApp::new(v, bus, window, cx));
                    view.update_in(win, |app, _, _| {
                        app.select_project(&slug);
                        assert_eq!(
                            app.timeline_history
                                .current
                                .timeline
                                .video_clips
                                .first()
                                .map(|c| c.label.as_str()),
                            Some("SurvivedSigkill"),
                            "reopened StudioApp must restore the journaled edit"
                        );
                        assert!(app.timeline_history.can_undo());
                    });
                }
                persisted += 1;
            } else {
                lost += 1;
            }
            let _ = std::fs::remove_dir_all(&tmp);
        }

        eprintln!("GNEON_STUDIO_SIGKILL: trials={trials} persisted={persisted} lost={lost}");
        assert_eq!(
            (persisted, lost),
            (trials, 0),
            "every Studio edit must survive immediate SIGKILL after return (persisted={persisted}/{trials}, lost={lost})"
        );
    }

    #[gpui::test]
    fn g_neon_ui_save_cost_300_clips_50_undos(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("Bench300").unwrap();
            app.flush_timeline_saves();

            // Build a 300-clip base timeline.
            let mut base = app.timeline_history.current.timeline.clone();
            for i in 0..300 {
                base.video_clips.push(vh_timeline::VideoTrackClip::new(
                    format!("inputs/clip_{i:03}.mp4").into(),
                    format!("Clip {i:03}"),
                    2_000,
                ));
            }
            app.timeline_history
                .commit_timeline("Human", "seed-300", base);

            // Populate all 50 undo steps at 300 clips each.
            for step in 0..50 {
                let mut next = app.timeline_history.current.timeline.clone();
                next.title = format!("Warmup-{step}");
                app.timeline_history
                    .commit_timeline("Human", "warmup", next);
            }
            app.save_timeline(&slug);
            app.flush_timeline_saves();

            let mut save_us = Vec::with_capacity(20);
            for i in 0..20 {
                let mut next = app.timeline_history.current.timeline.clone();
                next.title = format!("Edit-{i}");
                app.timeline_history.commit_timeline("Human", "edit", next);
                let t0 = Instant::now();
                app.save_timeline(&slug);
                save_us.push(t0.elapsed().as_micros());
                // Let the background full save settle between edits to measure the full
                // uncoalesced path (and also test steady-state).
                app.flush_timeline_saves();
            }
            save_us.sort_unstable();
            eprintln!(
                "GNEON_UI_SAVE_300x50_SETTLED_US: min={} median={} p90={} max={}",
                save_us[0],
                save_us[save_us.len() / 2],
                save_us[(save_us.len() * 9) / 10],
                save_us[save_us.len() - 1],
            );

            // Also measure rapid edits (without flushing between edits).
            let mut rapid_us = Vec::with_capacity(20);
            for i in 0..20 {
                let mut next = app.timeline_history.current.timeline.clone();
                next.title = format!("Rapid-{i}");
                app.timeline_history.commit_timeline("Human", "rapid", next);
                let t0 = Instant::now();
                app.save_timeline(&slug);
                rapid_us.push(t0.elapsed().as_micros());
            }
            app.flush_timeline_saves();
            rapid_us.sort_unstable();
            eprintln!(
                "GNEON_UI_SAVE_300x50_RAPID_US: min={} median={} p90={} max={}",
                rapid_us[0],
                rapid_us[rapid_us.len() / 2],
                rapid_us[(rapid_us.len() * 9) / 10],
                rapid_us[rapid_us.len() - 1],
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w1_save_failure(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, _tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("Save").unwrap();
            let file = vh_timeline::TimelineHistory::timeline_file(&vault.project_dir(&slug));
            std::fs::rename(&file, file.with_extension("original")).unwrap();
            std::fs::create_dir(&file).unwrap();
            app.timeline_add_clip("inputs/test.mp4".into(), "test".into(), 1000);
            app.flush_timeline_saves();
            assert_eq!(app.status_notice.as_deref(), Some("Added clip 'test'"));
            app.show_notice("Another notice");
            assert!(
                app.timeline_warning
                    .as_deref()
                    .unwrap()
                    .starts_with("Not saved: ")
            );
            assert!(
                std::fs::read_to_string(app.diagnostics.log_path())
                    .unwrap()
                    .contains("timeline.save")
            );
            app.timeline_undo();
            app.flush_timeline_saves();
            assert!(app.timeline_warning.is_some());
            std::fs::remove_dir(&file).unwrap();
            std::fs::rename(file.with_extension("original"), &file).unwrap();
            app.create_new_project();
            assert!(app.timeline_warning.is_none());
            app.select_project(&slug);
            assert!(app.timeline_warning.is_some());
            app.timeline_redo();
            app.flush_timeline_saves();
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            assert!(app.timeline_warning.is_none());
            assert!(file.is_file());
        });
    }

    #[gpui::test]
    fn disk_regression_job_log(cx: &mut gpui::TestAppContext) {
        use crate::jobs::BackgroundJobEvent;
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let slug = vh_core::ProjectSlug::parse("private").unwrap();
            app.selected_slug = Some(slug.clone());
            app.add_sound_effect_to_timeline(
                std::path::Path::new("/private/missing.wav"),
                "private",
            );
            for label in [
                "private",
                "Copy recording into `private`",
                "Import private",
                "Parakeet GPU transcript for `private`",
            ] {
                app.jobs.inject(BackgroundJobEvent::Failed {
                    label: label.into(),
                    error: "/private/token".into(),
                });
            }
            let job = crate::jobs::ExportHandle::default();
            app.export_handle = Some(job.clone());
            app.jobs.inject(BackgroundJobEvent::ExportFailed {
                job,
                slug,
                label: "private".into(),
                error: "/private/token".into(),
            });
            app.tick_background();
            let log =
                std::fs::read_to_string(vault.root().join("_system/logs/failures.jsonl")).unwrap();
            assert!(!log.contains("private"));
            let operations: Vec<_> = log
                .lines()
                .map(|line| {
                    let entry: serde_json::Value = serde_json::from_str(line).unwrap();
                    assert_eq!(entry["source"], "app");
                    entry["operation"].as_str().unwrap().to_owned()
                })
                .collect();
            assert_eq!(
                operations,
                ["import", "job", "import", "import", "transcribe", "export"]
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w1_corrupt_open(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, _tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("Broken").unwrap();
            let root = vault.project_dir(&slug);
            let file = vh_timeline::TimelineHistory::timeline_file(&root);
            let bad = b"{bad json";
            std::fs::write(&file, bad).unwrap();
            app.select_project(&slug);
            app.timeline_add_clip("inputs/test.mp4".into(), "test".into(), 1000);
            app.handle_recording_copied(&slug, "inputs/test.mp4", None, false);
            app.jobs
                .inject(crate::jobs::BackgroundJobEvent::DiskFallbackVideoReady {
                    slug: slug.clone(),
                    revision: app.timeline_history.current.revision,
                    videos: vec!["inputs/fallback.mp4".into()],
                });
            app.tick_background();
            assert_eq!(std::fs::read(&file).unwrap(), bad);
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 0);
            assert!(app.timeline_warning.as_deref().unwrap().contains("line 1"));
            app.request_video_open(&slug, false);
        });
        tick_until(&view, win, "open corrupt timeline", |app| !app.refreshing());
        view.update_in(win, |app, _, _| {
            let slug = app.selected_slug.clone().unwrap();
            let root = vault.project_dir(&slug);
            let file = vh_timeline::TimelineHistory::timeline_file(&root);
            assert!(app.timeline_blocked);
            assert!(app.timeline_warning.as_deref().unwrap().contains("line 1"));
            app.recover_timeline();
            assert_eq!(
                app.timeline_warning.as_deref(),
                Some("Not saved: recording restored in memory")
            );
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            let backup = std::fs::read_dir(file.parent().unwrap())
                .unwrap()
                .flatten()
                .find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("timeline.json.broken-")
                })
                .unwrap();
            assert_eq!(std::fs::read(backup.path()).unwrap(), b"{bad json");
            app.timeline_add_clip("inputs/next.mp4".into(), "next".into(), 1000);
            app.flush_timeline_saves();
            let saved = vh_timeline::TimelineHistory::load_or_init(&root, "", &[]).unwrap();
            let clips = &saved.current.timeline.video_clips;
            assert_eq!(clips.len(), 2);
            assert_eq!(clips[0].asset_path, std::path::Path::new("inputs/test.mp4"));
            assert_eq!(clips[1].asset_path, std::path::Path::new("inputs/next.mp4"));
        });
    }

    #[gpui::test]
    fn transcript_cut_is_one_history_step(cx: &mut gpui::TestAppContext) {
        let (view, win, _, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.create_new_project();
            app.timeline_history
                .apply_ops(
                    "Person",
                    "recording",
                    &[vh_timeline::TimelineOp::AddClip {
                        asset_path: "inputs/test.mp4".into(),
                        label: "test".into(),
                        duration_ms: 4000,
                        insert_at: None,
                    }],
                )
                .expect("clip");
            for (word, start_sec, end_sec) in [("cut", 1.5, 2.5), ("again", 2.6, 2.9)] {
                app.transcript_words.push(vh_transcript::WordStamp {
                    word: word.into(),
                    start_sec,
                    end_sec,
                    flagged_mishear: None,
                    confidence: None,
                });
            }
            // Match the CLI's strict threshold at the millisecond boundary.
            app.transcript_words[0].end_sec = 1.95;
            assert!(app.edited_transcript().1.is_empty());
            app.transcript_words[0].end_sec = 1.949;
            assert_eq!(app.edited_transcript().1[&0].source, (1949, 2600));
            app.transcript_words[0].end_sec = 2.5;
            app.playhead_ms = 1500;
            let duration =
                |app: &StudioApp| app.timeline_history.current.timeline.total_duration_ms();
            app.trigger_cut_at_playhead();
            assert!(duration(app).abs_diff(3000) < 40);
            let words = app.edited_words();
            assert_eq!(words.len(), 1);
            assert_eq!(words[0].word, "again");
            assert!((words[0].start_sec - 1.6).abs() < 0.04);
            app.timeline_undo();
            assert_eq!(app.edited_words().len(), 2);
            assert_eq!(duration(app), 4000);
            app.timeline_redo();
            assert!(duration(app).abs_diff(3000) < 40);
            let tl = &mut app.timeline_history.current.timeline;
            tl.video_clips[1].speed = 2.;
            tl.video_clips.insert(
                0,
                vh_timeline::VideoTrackClip::new("inputs/intro.mp4".into(), "intro".into(), 700),
            );
            app.transcript_source = Some("inputs/test.mp4".into());
            let edited = app.edited_words();
            assert_eq!(edited.len(), 1);
            assert!((edited[0].start_sec - 2.25).abs() < 0.04);
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn late_jobs_are_scoped_to_their_owner(cx: &mut gpui::TestAppContext) {
        use crate::jobs::BackgroundJobEvent as Event;
        let (view, win, _, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let other = vh_core::ProjectSlug::parse("other").expect("slug");
            let revision = app.timeline_history.current.revision;
            app.shell.picture_check = Some((slug.clone(), revision));
            app.jobs.inject(Event::TranscriptReady {
                slug: other.clone(),
                media_path: "foreign.mp4".into(),
                words: vec![vh_transcript::WordStamp {
                    word: "foreign".into(),
                    start_sec: 0.,
                    end_sec: 0.2,
                    flagged_mishear: None,
                    confidence: None,
                }],
                applied_fixes: 0,
            });
            app.jobs.inject(Event::VisualQcReady {
                slug: slug.clone(),
                revision: revision + 1,
                summary: super::VisualQcSummary::default(),
            });
            app.jobs.inject(Event::StitchedWaveformReady {
                slug: slug.clone(),
                revision: revision + 1,
                peaks: vec![1.],
            });
            let job = crate::jobs::ExportHandle::default();
            app.export_handle = Some(job.clone());
            app.jobs.inject(Event::ExportFinished {
                job,
                slug: other.clone(),
                path: "other.mp4".into(),
                message: "done".into(),
            });
            app.tick_background();
            assert!(app.transcript_words.is_empty());
            assert!(app.visual_qc_summary.is_none());
            assert_eq!(app.waveform_peaks, Vec::<f32>::new());
            assert!(!app.export_modal_open);
            assert_eq!(app.last_exports[&other], PathBuf::from("other.mp4"));
            app.jobs.inject(Event::VisualQcReady {
                slug: slug.clone(),
                revision,
                summary: super::VisualQcSummary::default(),
            });
            let job = crate::jobs::ExportHandle::default();
            app.export_handle = Some(job.clone());
            app.jobs.inject(Event::ExportFinished {
                job,
                slug: slug.clone(),
                path: "film.mp4".into(),
                message: "done".into(),
            });
            app.tick_background();
            assert!(app.visual_qc_summary.is_some());
            assert!(app.export_modal_open);
            app.export_modal_open = false;
            assert_eq!(app.last_exports[&slug], PathBuf::from("film.mp4"));
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn stale_export_results_do_not_touch_replacement(cx: &mut gpui::TestAppContext) {
        use crate::jobs::{BackgroundJobEvent as Event, ExportHandle};
        let (view, win, _, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().unwrap();
            let current = ExportHandle::default();
            app.export_handle = Some(current.clone());
            app.export_owner = Some(slug.clone());
            app.export_in_progress = true;
            app.jobs.active_job = Some("replacement".into());
            let job = ExportHandle::default();
            app.jobs.inject(Event::ExportFailed {
                job: job.clone(),
                slug: slug.clone(),
                label: "old".into(),
                error: "old failure".into(),
            });
            app.jobs.inject(Event::ExportFinished {
                job,
                slug: slug.clone(),
                path: "old.mp4".into(),
                message: "old success".into(),
            });
            app.tick_background();
            assert!(app.export_in_progress && app.export_error.is_none());
            assert!(app.export_handle.as_ref().unwrap().same_job(&current));
            assert!(!app.last_exports.contains_key(&slug));
            assert_eq!(app.jobs.active_job.as_deref(), Some("replacement"));
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn followup_audio_tail_does_not_extend_picture(cx: &mut gpui::TestAppContext) {
        let (_view, _win, _, tmp) = open_app(cx);
        let src = tmp.join("audio-tail.mp4");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=size=64x64:duration=1:rate=25",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=2",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(status.success());
        assert_eq!(vh_media::probe_duration_ms(&src).expect("container"), 2000);
        assert_eq!(StudioApp::replacement_duration(&src), Some(1000));
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn followup_keep_known_head_cut_and_drop_zero_playback(cx: &mut gpui::TestAppContext) {
        use vh_timeline::VideoTrackClip;
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let old = PathBuf::from("inputs/lost.mp4");
            let new = PathBuf::from("inputs/new.mp4");
            app.chat_media_durations
                .insert(vault.project_dir(&slug).join(&old), 5000);
            let head = VideoTrackClip::new(old.clone(), "head".into(), 1000);
            let mut tail = VideoTrackClip::new(old.clone(), "tail".into(), 3500);
            tail.source_in_ms = 1999;
            tail.speed = 4.;
            app.selected_timeline_clip_id = Some(tail.clip_id.clone());
            app.timeline_history.current.timeline.video_clips = vec![head, tail];
            app.replace_media(&slug, &old, &new, 2000);
            assert!(app.selected_timeline_clip_id.is_none());
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            app.replace_media(&slug, &new, &old, 8000);
            assert_eq!(
                app.timeline_history.current.timeline.video_clips[0].source_out_ms,
                1000
            );
            assert_eq!(
                app.status_notice.as_deref(),
                Some("Replaced the video and kept all cuts.")
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn followup_foreign_finish_keeps_export(cx: &mut gpui::TestAppContext) {
        foreign_export(cx, None);
    }

    #[gpui::test]
    fn followup_foreign_failure_keeps_export(cx: &mut gpui::TestAppContext) {
        foreign_export(cx, Some("encoder failed"));
    }

    #[gpui::test]
    fn followup_foreign_cancellation_keeps_export(cx: &mut gpui::TestAppContext) {
        foreign_export(cx, Some("cancelled"));
    }

    fn foreign_export(cx: &mut gpui::TestAppContext, error: Option<&str>) {
        use crate::jobs::BackgroundJobEvent as Event;
        let (view, win, _, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.create_new_project();
            let owner = app.selected_slug.clone();
            let slug = vh_core::ProjectSlug::parse("other").expect("slug");
            app.export_owner.clone_from(&owner);
            app.export_in_progress = true;
            app.export_progress = 0.4;
            let job = crate::jobs::ExportHandle::default();
            app.export_handle = Some(job.clone());
            app.jobs.inject(if let Some(error) = error {
                Event::ExportFailed {
                    job,
                    slug: slug.clone(),
                    label: "Export".into(),
                    error: error.into(),
                }
            } else {
                Event::ExportFinished {
                    job,
                    slug: slug.clone(),
                    path: "other.mp4".into(),
                    message: "done".into(),
                }
            });
            app.tick_background();
            assert!(app.export_in_progress);
            assert_eq!(app.export_owner, owner);
            assert_eq!(app.export_progress.to_bits(), 0.4_f32.to_bits());
            assert_eq!(app.last_exports.contains_key(&slug), error.is_none());
            assert!(!app.export_modal_open && app.export_error.is_none());
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn followup_short_silent_replacement(cx: &mut gpui::TestAppContext) {
        replacement_case(cx, 2, 24);
    }

    #[gpui::test]
    fn followup_long_silent_replacement(cx: &mut gpui::TestAppContext) {
        replacement_case(cx, 8, 60);
    }

    fn replacement_case(cx: &mut gpui::TestAppContext, seconds: u64, fps: u32) {
        use vh_timeline::VideoTrackClip;
        let (view, win, vault, tmp) = open_app(cx);
        let src = tmp.join("replacement.mp4");
        let status = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("color=size=64x64:duration={seconds}:rate={fps}"))
            .args(["-an", "-c:v", "mpeg4"])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(status.success());
        let duration = StudioApp::replacement_duration(&src).expect("duration");
        assert_eq!(duration, seconds * 1000);
        view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let root = vault.project_dir(&slug);
            let old = PathBuf::from("inputs/lost.mp4");
            let new = PathBuf::from(crate::jobs::copy_recording_into_inputs(&root, &src).expect("copy"));
            let clip = |start, end| {
                let mut c = VideoTrackClip::new(old.clone(), "lost".into(), end);
                c.source_in_ms = start;
                c
            };
            let tl = &mut app.timeline_history.current.timeline;
            tl.video_clips = vec![
                clip(0, 5000),
                clip(3000, 5000),
                clip(500, 1500),
                clip(1500, 3500),
                VideoTrackClip::new("other.mp4".into(), "other".into(), 1000),
            ];
            let before = tl.clone();
            app.replace_media(&slug, &old, &new, duration);
            let tl = &app.timeline_history.current.timeline;
            let spans: Vec<_> = tl.video_clips.iter().filter(|c| c.asset_path == new)
                .map(|c| (c.source_in_ms, c.source_out_ms)).collect();
            if seconds == 2 {
                assert_eq!(spans, [(0, 2000), (500, 1500), (1500, 2000)]);
                assert_eq!(tl.clip_start_ms(3), 3500);
                assert_eq!(app.status_notice.as_deref(), Some("Replaced the video, shortened 2 clips and removed 1 clip to fit its length."));
            } else {
                assert_eq!(spans, [(0, 5000), (3000, 5000), (500, 1500), (1500, 3500)]);
                assert_eq!(tl.clip_start_ms(4), before.clip_start_ms(4));
                assert_eq!(tl.total_duration_ms(), before.total_duration_ms());
                assert_eq!(app.chat_media_durations.get(&root.join(&new)), Some(&8000));
                assert_eq!(app.status_notice.as_deref(), Some("Replaced the video and kept all cuts."));
            }
            assert_eq!(tl.video_clips.last(), before.video_clips.last());
            assert_eq!(tl.fps, before.fps);
            app.timeline_undo();
            assert_eq!(app.timeline_history.current.timeline, before);
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn missing_recording_can_be_replaced_and_undone(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let root = vault.project_dir(&slug);
            let old = PathBuf::from("inputs/lost.mp4");
            app.timeline_history.current.timeline.video_clips.push(
                vh_timeline::VideoTrackClip::new(old.clone(), "lost".into(), 4000),
            );
            let media = super::ledger_refresh::Media::read(
                &root,
                &app.timeline_history.current.timeline,
                &[],
            );
            app.refresh_project_media(&slug, true, &media);
            assert!(app.missing_media.contains(&old));
            let src = tmp.join("found.mp4");
            std::fs::write(&src, b"sample").expect("source");
            let new = crate::jobs::copy_recording_into_inputs(&root, &src).expect("copy");
            app.replace_media(&slug, &old, std::path::Path::new(&new), 4000);
            assert_eq!(
                app.timeline_history.current.timeline.video_clips[0].asset_path,
                PathBuf::from(new)
            );
            app.timeline_undo();
            assert_eq!(
                app.timeline_history.current.timeline.video_clips[0].asset_path,
                old
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn video_navigation_waits_for_details_and_keeps_latest_click(cx: &mut gpui::TestAppContext) {
        let (view, win, _, tmp) = open_app(cx);
        let latest = view.update_in(win, |app, _, _| {
            let (first, _) = app.seed_idea_project("First").expect("first");
            let (second, _) = app.seed_idea_project("Second").expect("second");
            let (third, _) = app.seed_idea_project("Third").expect("third");
            crate::places::open_video(app, &first, false);
            crate::places::open_video(app, &second, true);
            assert_eq!(app.selected_slug.as_ref(), Some(&third));
            second
        });
        tick_until(&view, win, "open video", |app| {
            app.selected_slug.as_ref() == Some(&latest)
        });
        view.update_in(win, |app, _, _| {
            assert_eq!(app.timeline_history.current.timeline.title, "Second");
            assert_eq!(app.inspector_tab, super::InspectorTab::Director);
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn cancel_background_export_then_immediately_render_again(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        let slug = view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let root = vault.project_dir(&slug);
            let status = std::process::Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
                .args([
                    "color=size=64x64:duration=1:rate=30",
                    "-an",
                    "-c:v",
                    "mpeg4",
                ])
                .arg(root.join("source.mp4"))
                .status()
                .expect("ffmpeg");
            assert!(status.success());
            app.timeline_history
                .apply_ops(
                    "Studio",
                    "Add source",
                    &[vh_timeline::TimelineOp::AddClip {
                        asset_path: "source.mp4".into(),
                        label: "source".into(),
                        duration_ms: 1000,
                        insert_at: None,
                    }],
                )
                .expect("edit");
            let history = serde_json::to_value(&app.timeline_history).expect("history");
            let prior = root.join("deliverables/previous.mp4");
            std::fs::write(&prior, b"previous").expect("previous");
            app.last_exports.insert(slug.clone(), prior.clone());
            app.open_export_modal();
            app.export_use_nvenc = false;
            app.trigger_timeline_export();
            let first = app.export_handle.clone().expect("export");
            assert!(app.dismiss_on_escape());
            assert!(!app.export_modal_open && app.export_in_progress && first.running());
            app.cancel_export(&first);
            assert_eq!(app.status_notice.as_deref(), Some("Export cancelled"));
            assert_eq!(
                serde_json::to_value(&app.timeline_history).expect("history"),
                history
            );
            assert_eq!(app.last_exports[&slug], prior);
            assert_eq!(std::fs::read(prior).expect("previous"), b"previous");
            app.trigger_timeline_export();
            app.cancel_export(&first);
            assert!(app.export_in_progress);
            slug
        });
        tick_until(&view, win, "second export", |app| !app.export_in_progress);
        view.update_in(win, |app, _, _| {
            assert!(app.export_result, "{:?}", app.export_error);
            let video = &app.last_exports[&slug];
            assert!(vh_media::probe_duration_ms(video).expect("duration") > 0);
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    fn verify_real_clip(name: &str) -> PathBuf {
        crate::jobs::fixtures::clip(name)
    }

    #[cfg(target_os = "linux")]
    fn export_ffmpeg_for_dir(folder: &std::path::Path) -> Vec<String> {
        let needle = folder.to_string_lossy().to_string();
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let pid = entry.path();
                if std::fs::read(pid.join("comm")).ok().as_deref() != Some(b"ffmpeg\n") {
                    return None;
                }
                let args = std::fs::read(pid.join("cmdline")).ok()?;
                let cmdline = args
                    .split(|b| *b == 0)
                    .filter(|a| !a.is_empty())
                    .filter_map(|a| std::str::from_utf8(a).ok())
                    .collect::<Vec<_>>()
                    .join(" ");
                (cmdline.contains(&needle)
                    && (cmdline.contains(".vh-export-") || cmdline.contains(".vh-stage-tl-")))
                .then_some(cmdline)
            })
            .collect()
    }

    fn count_staging_entries(deliv_dir: &std::path::Path) -> usize {
        std::fs::read_dir(deliv_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with(".vh-export-") || n.starts_with(".vh-stage-tl-"))
            })
            .count()
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn verify_window_close_cleans_running_export(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        let (deliverables, handle) = view.update_in(win, |app, _, _| {
            app.create_new_project();
            let root = vault.project_dir(app.selected_slug.as_ref().unwrap());
            std::fs::copy(
                verify_real_clip("short-real-6s.mp4"),
                root.join("source.mp4"),
            )
            .unwrap();
            app.timeline_history
                .apply_ops(
                    "Studio",
                    "Add source",
                    &[vh_timeline::TimelineOp::AddClip {
                        asset_path: "source.mp4".into(),
                        label: "source".into(),
                        duration_ms: 6000,
                        insert_at: None,
                    }],
                )
                .unwrap();
            app.export_use_nvenc = false;
            app.trigger_timeline_export();
            (
                root.join("deliverables"),
                app.export_handle.clone().unwrap(),
            )
        });
        while export_ffmpeg_for_dir(&deliverables).is_empty() {
            assert!(handle.running(), "the export ended before the window was closed");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(win.simulate_close());
        assert!(!handle.running());
        assert_eq!(export_ffmpeg_for_dir(&deliverables), Vec::<String>::new());
        assert_eq!(std::fs::read_dir(deliverables).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn verify_cancel_then_reexport_20_times_clean_and_history_identical(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, win, vault, tmp) = open_app(cx);
        let clip_2s = verify_real_clip("short-real-2s.mp4");
        let (slug, deliv_dir, baseline_history, baseline_timeline) =
            view.update_in(win, |app, _, _| {
                app.create_new_project();
                let slug = app.selected_slug.clone().expect("project");
                let root = vault.project_dir(&slug);
                std::fs::copy(&clip_2s, root.join("source.mp4")).expect("copy clip");
                app.timeline_history
                    .apply_ops(
                        "Studio",
                        "Add source",
                        &[vh_timeline::TimelineOp::AddClip {
                            asset_path: "source.mp4".into(),
                            label: "source".into(),
                            duration_ms: 2000,
                            insert_at: None,
                        }],
                    )
                    .expect("add clip");
                app.timeline_history
                    .apply_ops(
                        "Studio",
                        "Add second clip",
                        &[vh_timeline::TimelineOp::AddClip {
                            asset_path: "source.mp4".into(),
                            label: "source-2".into(),
                            duration_ms: 2000,
                            insert_at: None,
                        }],
                    )
                    .expect("add second clip");
                let _ = app.timeline_history.undo();
                app.export_use_nvenc = false;
                let h = serde_json::to_vec(&app.timeline_history).expect("history bytes");
                let t =
                    serde_json::to_vec(&app.timeline_history.current.timeline).expect("tl bytes");
                (slug, root.join("deliverables"), h, t)
            });

        for i in 0..20usize {
            let handle = view.update_in(win, |app, _, _| {
                app.jobs.recent_logs.clear();
                app.open_export_modal();
                app.trigger_timeline_export();
                app.export_handle.clone().expect("handle")
            });

            // Wait briefly for worker/ffmpeg to start (up to 300ms), then cancel.
            let spin_deadline = Instant::now() + Duration::from_millis(300);
            while Instant::now() < spin_deadline {
                if !export_ffmpeg_for_dir(&deliv_dir).is_empty()
                    || count_staging_entries(&deliv_dir) > 0
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }

            view.update_in(win, |app, _, _| {
                app.cancel_export(&handle);
                assert_eq!(app.status_notice.as_deref(), Some("Export cancelled"));
                assert!(!app.export_in_progress);
            });

            // Wait for the cancelled worker to reap its child, drop staging, and post ExportCancelled.
            tick_through_exports(&view, win, &format!("cancel log {i}"), |app| {
                app.jobs
                    .recent_logs
                    .iter()
                    .any(|l| l.starts_with("[cancelled]"))
            });

            view.update_in(win, |app, _, _| {
                let left = export_ffmpeg_for_dir(&deliv_dir);
                assert!(
                    left.is_empty(),
                    "cycle {i}: export ffmpeg survived cancel: {left:?}"
                );
                assert_eq!(
                    count_staging_entries(&deliv_dir),
                    0,
                    "cycle {i}: staging folder survived cancel"
                );
                assert_eq!(
                    serde_json::to_vec(&app.timeline_history).unwrap(),
                    baseline_history,
                    "cycle {i}: undo history changed after cancel"
                );
                assert_eq!(
                    serde_json::to_vec(&app.timeline_history.current.timeline).unwrap(),
                    baseline_timeline,
                    "cycle {i}: timeline changed after cancel"
                );

                // Re-export immediately.
                app.trigger_timeline_export();
                assert!(app.export_in_progress);
            });

            tick_through_exports(&view, win, &format!("re-export {i}"), |app| {
                !app.export_in_progress
            });

            view.update_in(win, |app, _, _| {
                assert!(
                    app.export_result,
                    "cycle {i}: re-export failed: {:?}",
                    app.export_error
                );
                let out = &app.last_exports[&slug];
                assert!(out.is_file(), "cycle {i}: output missing");
                assert!(vh_media::probe_duration_ms(out).expect("probe") > 0);
                let left = export_ffmpeg_for_dir(&deliv_dir);
                assert!(
                    left.is_empty(),
                    "cycle {i}: export ffmpeg survived re-export: {left:?}"
                );
                assert_eq!(
                    count_staging_entries(&deliv_dir),
                    0,
                    "cycle {i}: staging folder survived re-export"
                );
                assert_eq!(
                    serde_json::to_vec(&app.timeline_history).unwrap(),
                    baseline_history,
                    "cycle {i}: undo history changed after re-export"
                );
                assert_eq!(
                    serde_json::to_vec(&app.timeline_history.current.timeline).unwrap(),
                    baseline_timeline,
                    "cycle {i}: timeline changed after re-export"
                );
            });
        }
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn verify_stale_cancel_from_run_n_does_not_stop_run_n_plus_1(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        let clip_6s = verify_real_clip("short-real-6s.mp4");
        let clip_2s = verify_real_clip("short-real-2s.mp4");
        let (slug, handle_n, handle_n1) = view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let root = vault.project_dir(&slug);
            std::fs::copy(&clip_6s, root.join("long.mp4")).expect("copy 6s");
            std::fs::copy(&clip_2s, root.join("short.mp4")).expect("copy 2s");
            app.timeline_history
                .apply_ops(
                    "Studio",
                    "Add long",
                    &[vh_timeline::TimelineOp::AddClip {
                        asset_path: "long.mp4".into(),
                        label: "long".into(),
                        duration_ms: 6000,
                        insert_at: None,
                    }],
                )
                .expect("add long");
            app.export_use_nvenc = false;
            app.open_export_modal();
            app.trigger_timeline_export();
            let h_n = app.export_handle.clone().expect("run N handle");
            app.cancel_export(&h_n);
            assert_eq!(app.status_notice.as_deref(), Some("Export cancelled"));
            assert!(!app.export_in_progress);

            // Switch timeline to shorter 2s clip for run N+1.
            let _ = app.timeline_history.undo();
            app.timeline_history
                .apply_ops(
                    "Studio",
                    "Add short",
                    &[vh_timeline::TimelineOp::AddClip {
                        asset_path: "short.mp4".into(),
                        label: "short".into(),
                        duration_ms: 2000,
                        insert_at: None,
                    }],
                )
                .expect("add short");
            app.status_notice = None;
            app.trigger_timeline_export();
            let h_n1 = app.export_handle.clone().expect("run N+1 handle");
            assert!(!h_n.same_job(&h_n1));

            // Stale cancel from run N while modal is open.
            app.cancel_export(&h_n);
            assert!(app.export_in_progress);
            assert!(h_n1.running());
            assert_ne!(app.status_notice.as_deref(), Some("Export cancelled"));

            // Dismiss modal (Escape) and fire stale cancel from top bar context.
            assert!(app.dismiss_on_escape());
            assert!(!app.export_modal_open);
            app.cancel_export(&h_n);
            assert!(app.export_in_progress);
            assert!(h_n1.running());
            assert!(
                app.export_handle
                    .as_ref()
                    .is_some_and(|c| c.same_job(&h_n1))
            );
            (slug, h_n, h_n1)
        });

        // Fire one more stale cancel mid-flight during run N+1.
        std::thread::sleep(Duration::from_millis(50));
        view.update_in(win, |app, _, _| {
            app.cancel_export(&handle_n);
            assert!(app.export_in_progress);
            assert!(
                app.export_handle
                    .as_ref()
                    .is_some_and(|c| c.same_job(&handle_n1))
            );
        });

        tick_through_exports(&view, win, "run N+1 finish", |app| !app.export_in_progress);
        view.update_in(win, |app, _, _| {
            assert!(app.export_result, "run N+1 failed: {:?}", app.export_error);
            let out = &app.last_exports[&slug];
            assert!(vh_media::probe_duration_ms(out).expect("probe") > 0);
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn verify_restart_after_aborted_export_has_no_stuck_state(cx: &mut gpui::TestAppContext) {
        let clip_2s = verify_real_clip("short-real-2s.mp4");
        let (view1, win1, vault, tmp) = open_app(cx);
        let slug = view1.update_in(win1, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let root = vault.project_dir(&slug);
            std::fs::copy(&clip_2s, root.join("source.mp4")).expect("copy clip");
            app.timeline_history
                .apply_ops(
                    "Studio",
                    "Add source",
                    &[vh_timeline::TimelineOp::AddClip {
                        asset_path: "source.mp4".into(),
                        label: "source".into(),
                        duration_ms: 2000,
                        insert_at: None,
                    }],
                )
                .expect("add clip");
            // Simulate a leftover staging dir from a process-tree crash mid-export.
            let stale_stage = root.join("deliverables/.vh-export-crashed123");
            std::fs::create_dir_all(&stale_stage).expect("stage");
            std::fs::write(stale_stage.join(".vh-stage-tl-partial.mp4"), b"partial")
                .expect("partial");
            slug
        });

        // Open a brand new StudioApp window on the same vault (simulating next app start).
        let bus2 = Arc::new(StudioEventBus::new());
        let v2 = vault.clone();
        let (view2, win2) = cx.add_window_view(|window, cx| StudioApp::new(v2, bus2, window, cx));
        view2.update_in(win2, |app, _, _| {
            app.select_project(&slug);
            assert!(
                !app.export_in_progress,
                "next start must not show stuck export"
            );
            assert!(app.export_handle.is_none());
            assert!(app.export_owner.is_none());
            assert!(app.export_error.is_none());
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn interchange_export_retains_the_written_path(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        let slug = view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let root = vault.project_dir(&slug);
            std::fs::write(root.join("source.mp4"), b"sample").expect("source");
            app.timeline_history.current.timeline.video_clips.push(
                vh_timeline::VideoTrackClip::new("source.mp4".into(), "source".into(), 3000),
            );
            app.selected_export_preset = vh_edl::ExportPresetKind::OtioJson;
            app.trigger_timeline_export();
            slug
        });
        tick_until(&view, win, "export", |app| !app.export_in_progress);
        view.update_in(win, |app, _, _| {
            assert!(app.export_modal_open, "{:?}", app.export_error);
            let path = &app.last_exports[&slug];
            assert!(path.is_file());
            assert_eq!(path.extension().expect("extension"), "otio");
            assert!(app.export_result);
            app.export_more = true;
            app.selected_export_preset = vh_edl::ExportPresetKind::Youtube1080pFast;
            app.open_export_modal();
            assert!(!app.export_result && !app.export_more);
            assert_eq!(
                app.selected_export_preset,
                vh_edl::ExportPresetKind::OtioJson
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w4_files_export_edited_cut(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        let slug = view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().unwrap();
            for name in ["second.mp4", "first.mp4"] {
                std::fs::write(vault.project_dir(&slug).join(name), b"source").unwrap();
                app.timeline_history
                    .apply_ops(
                        "Studio",
                        "Add",
                        &[vh_timeline::TimelineOp::AddClip {
                            asset_path: name.into(),
                            label: name.into(),
                            duration_ms: 3000,
                            insert_at: None,
                        }],
                    )
                    .unwrap();
            }
            let clip = &mut app.timeline_history.current.timeline.video_clips[0];
            clip.source_in_ms = 1000;
            clip.source_out_ms = 2500;
            slug
        });
        for (export, ext) in [
            (
                StudioApp::trigger_export_nle_fcpxml as fn(&mut StudioApp),
                "fcpxml",
            ),
            (StudioApp::trigger_export_nle_otio, "otio"),
        ] {
            view.update_in(win, |app, _, _| {
                export(app);
                assert!(app.export_in_progress, "{:?}", app.status_notice);
            });
            tick_until(&view, win, ext, |app| !app.export_in_progress);
            view.update_in(win, |app, _, _| {
                assert!(app.export_result, "{:?}", app.export_error);
                let path = &app.last_exports[&slug];
                assert_eq!(path.extension().unwrap(), ext);
                let data = std::fs::read_to_string(path).unwrap();
                assert!(data.find("second.mp4").unwrap() < data.find("first.mp4").unwrap());
                if ext == "fcpxml" {
                    assert_eq!(data.matches("<asset-clip ").count(), 2);
                    assert!(data.contains(r#"start="3000/3000s" duration="4500/3000s""#));
                } else {
                    let json: serde_json::Value = serde_json::from_str(&data).unwrap();
                    let clips = &json["tracks"]["children"][0]["children"];
                    assert_eq!(clips.as_array().unwrap().len(), 2);
                    let range = &clips[0]["source_range"];
                    assert_eq!(range["start_time"]["value"], 30.0);
                    assert_eq!(range["duration"]["value"], 45.0);
                }
            });
        }
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w4_palette_reduce_motion_restart(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        let before = view.update_in(win, |app, _, _| app.reduce_motion);
        draw(win);
        win.simulate_keystrokes("ctrl-k");
        draw(win);
        win.simulate_input("Reduce motion");
        draw(win);
        win.simulate_keystrokes("enter");
        view.update_in(win, |app, _, _| assert_eq!(app.reduce_motion, !before));

        let (reopened, win) = cx.add_window_view(|window, cx| {
            StudioApp::new(vault, Arc::new(StudioEventBus::new()), window, cx)
        });
        reopened.update_in(win, |app, _, _| assert_eq!(app.reduce_motion, !before));
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn w4_settings_restart(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        view.update_in(win, |app, window, cx| {
            app.toggle_theme(window, cx);
            app.toggle_reduce_motion();
            app.set_render_power(super::RenderSpeedPreset::Quiet);
            app.toggle_mcp_auto_attach();
        });
        let (reopened, win) = cx.add_window_view(|window, cx| {
            StudioApp::new(vault, Arc::new(StudioEventBus::new()), window, cx)
        });
        reopened.update_in(win, |app, _, _| {
            assert_eq!(app.jobs.guard_config.niceness, 15);
            assert_eq!(
                (
                    app.is_dark,
                    app.reduce_motion,
                    app.speed_preset,
                    app.chat_routing_settings.attach_studio_mcp_per_run
                ),
                (false, true, super::RenderSpeedPreset::Quiet, false)
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn w4_worker_power(cx: &mut gpui::TestAppContext) {
        use super::RenderSpeedPreset::{Balanced, FullPower, Quiet};
        fn child_nice() -> i32 {
            let output = std::process::Command::new("nice").output().unwrap();
            String::from_utf8(output.stdout)
                .unwrap()
                .trim()
                .parse()
                .unwrap()
        }
        let (view, win, _, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let baseline = child_nice();
            for (preset, adjustment) in [(FullPower, 0), (Balanced, 10), (Quiet, 15)] {
                app.set_render_power(preset);
                let worker = app.jobs.spawn_media_worker(child_nice);
                assert_eq!(worker.join().unwrap(), (baseline + adjustment).min(19));
                assert_eq!(app.jobs.guard_config.niceness, adjustment);
                assert_eq!(child_nice(), baseline);
            }
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    fn open_app(
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::Entity<StudioApp>,
        &mut gpui::VisualTestContext,
        StudioVault,
        PathBuf,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = std::env::temp_dir().join(format!(
            "vh-app-safety-{}",
            ulid::Ulid::new().to_string().to_ascii_lowercase()
        ));
        std::fs::create_dir_all(&tmp).expect("tmp");
        let vault = StudioVault::new(tmp.clone());
        let bus = Arc::new(StudioEventBus::new());
        let v = vault.clone();
        let (view, cx_win) = cx.add_window_view(|window, cx| StudioApp::new(v, bus, window, cx));
        (view, cx_win, vault, tmp)
    }

    fn fake_run(conv_id: &ConversationId, started_secs_ago: u64, quiet_secs: u64) -> ActiveChatRun {
        let (handle, _tx) = super::wave0_5_tests::make_mock_handle();
        let now = Instant::now();
        ActiveChatRun {
            run_id: 7,
            conv_id: conv_id.clone(),
            agent_id: AgentId::new("pixel"),
            engine: EngineKind::Codex,
            message_id: MessageId::parse("msg-test").expect("id"),
            handle,
            started_at: now
                .checked_sub(Duration::from_secs(started_secs_ago))
                .expect("instant"),
            started_wall_time: SystemTime::now(),
            streamed_text: String::new(),
            thinking: Vec::new(),
            tool_steps: vec![ToolStepRecord {
                name: "shell".to_owned(),
                summary: "ffmpeg render beat-03".to_owned(),
                ok: true,
                duration_ms: None,
            }],
            step_call_ids: Vec::new(),
            changed_files: Vec::new(),
            artifact_cards: Vec::new(),
            live_media_refs: Vec::new(),
            input_tokens: 0,
            output_tokens: 0,
            model: None,
            session_id: None,
            discard_session: false,
            last_checkpoint_at: now,
            active_tool_label: None,
            last_output_at: now
                .checked_sub(Duration::from_secs(quiet_secs))
                .expect("instant"),
        }
    }

    #[gpui::test]
    fn live_watcher_keeps_new_media_off_the_timeline_and_refreshes_used_clips(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            let work = vault.project_dir(&slug).join("work");
            std::fs::create_dir_all(&work).expect("work");
            let clip = work.join("beat-03-pass2.mp4");
            let audio = work.join("sfx-draft.wav");
            std::fs::write(&clip, b"not decoded in this test").expect("clip");
            std::fs::write(&audio, b"not decoded in this test").expect("audio");
            let clips_before = app.timeline_history.current.timeline.video_clips.len();
            let tracks_before = app.timeline_history.current.timeline.audio_tracks.len();
            let rev_before = app.timeline_history.current.revision;

            app.handle_live_agent_asset_detected(
                &slug,
                super::LiveAgentAssetKind::Video,
                clip.clone(),
                Some(3_000),
                None,
                "beat-03-pass2",
            );
            app.handle_live_agent_asset_detected(
                &slug,
                super::LiveAgentAssetKind::Audio,
                audio.clone(),
                Some(2_000),
                None,
                "sfx-draft",
            );
            assert_eq!(
                app.timeline_history.current.timeline.video_clips.len(),
                clips_before,
                "an intermediate video must not be added to the timeline"
            );
            assert_eq!(
                app.timeline_history.current.timeline.audio_tracks.len(),
                tracks_before,
                "an intermediate audio file must not be added to the timeline"
            );
            assert_eq!(app.timeline_history.current.revision, rev_before);
            assert!(
                app.media_bin_assets
                    .iter()
                    .any(|a| a.rel_path.ends_with("beat-03-pass2.mp4")),
                "the new clip must show in the media list"
            );

            // A clip that the timeline already uses refreshes in place.
            app.timeline_history
                .apply_ops(
                    "Person",
                    "add clip on purpose",
                    &[vh_timeline::TimelineOp::AddClip {
                        asset_path: clip.clone(),
                        label: "beat-03".to_owned(),
                        duration_ms: 3_000,
                        insert_at: None,
                    }],
                )
                .expect("add clip");
            app.handle_live_agent_asset_detected(
                &slug,
                super::LiveAgentAssetKind::Video,
                clip.clone(),
                Some(4_200),
                None,
                "beat-03-pass2",
            );
            let clips = &app.timeline_history.current.timeline.video_clips;
            assert_eq!(clips.len(), clips_before + 1);
            assert_eq!(clips.last().map(|c| c.source_out_ms), Some(4_200));
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn escape_never_stops_a_live_run(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        let conv_id = ConversationId::parse("conv-escape-test").expect("conv id");
        view.update_in(cx_win, |app, window, cx| {
            app.active_conversation_id = Some(conv_id.clone());
            app.active_section = super::NavSection::Conversation;
            app.active_runs.insert(7, fake_run(&conv_id, 60, 1));
            app.conv_active_run.insert(conv_id.clone(), 7);
            window.focus(&app.focus_handle, cx);
        });
        cx_win.run_until_parked();
        cx_win.simulate_keystrokes("escape");
        cx_win.simulate_keystrokes("escape");
        view.read_with(cx_win, |app, _| {
            assert!(
                app.is_conv_running(&conv_id),
                "Escape must not stop the run"
            );
        });
        // Escape still closes menus.
        view.update_in(cx_win, |app, _w, _cx| {
            app.mention_menu_open = true;
            assert!(app.dismiss_on_escape());
            assert!(!app.mention_menu_open);
            assert!(!app.dismiss_on_escape());
            assert!(app.is_conv_running(&conv_id));
            app.active_runs.clear();
            app.conv_active_run.clear();
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn queued_send_during_a_live_run_needs_a_second_click(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        let conv_id = ConversationId::parse("conv-queue-test").expect("conv id");
        view.update_in(cx_win, |app, _w, _cx| {
            app.active_runs.insert(7, fake_run(&conv_id, 400, 2));
            app.conv_active_run.insert(conv_id.clone(), 7);
            assert!(
                !app.confirm_queued_send(&conv_id, 0),
                "first click only arms"
            );
            assert!(app.is_conv_running(&conv_id));
            assert!(
                !app.confirm_queued_send(&conv_id, 1),
                "another item re-arms"
            );
            assert!(
                app.confirm_queued_send(&conv_id, 1),
                "second click on the same item"
            );
            app.active_runs.clear();
            app.conv_active_run.clear();
            assert!(
                app.confirm_queued_send(&conv_id, 0),
                "no live run sends at once"
            );
            assert_eq!(
                crate::views::chat_composer::queued_send_label(true, false),
                "Stop and send"
            );
            assert_eq!(
                crate::views::chat_composer::queued_send_label(false, false),
                "Send now"
            );
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn sidebar_blocks_agent_and_links_queue(cx: &mut gpui::TestAppContext) {
        let (view, win, _, tmp) = open_app(cx);
        let id = ConversationId::parse("conv-sidebar").unwrap();
        view.update_in(win, |app, _, _| {
            let slug = app.create_project_titled("Title").unwrap();
            let mut run = fake_run(&id, 220, 43);
            run.agent_id = AgentId::new("secretary");
            app.active_runs.insert(7, run);
            app.conv_active_run.insert(id.clone(), 7);
            app.run_detected_project.insert(id.clone(), slug.clone());
            app.show_queued_notice(&id);
            assert_eq!(
                app.status_notice.as_deref(),
                Some("Queued. Sends when Nova finishes.")
            );
            assert_eq!(app.sidebar.chat.as_ref(), Some(&id));
            for action in [
                super::sidebar::Action::Archive,
                super::sidebar::Action::Delete,
            ] {
                app.project_action(&slug, action);
                assert!(app.projects.iter().any(|p| p.slug == slug));
                assert!(app.vault.project_dir(&slug).exists());
            }
            app.active_runs.clear();
            app.conv_active_run.clear();
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn status_reports_elapsed_last_step_and_output(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        let conv_id = ConversationId::parse("conv-status-test").expect("conv id");
        let busy = fake_run(&conv_id, 125, 3);
        let line = run_status_line(&busy, Instant::now());
        assert!(line.contains("running for 2m 05s"), "{line}");
        assert!(line.contains("shell: ffmpeg render beat-03"), "{line}");
        assert!(line.contains("Producing output"), "{line}");
        let quiet = fake_run(&conv_id, 400, 95);
        let line = run_status_line(&quiet, Instant::now());
        assert!(line.contains("No output for 1m 35s"), "{line}");
        view.update_in(cx_win, |app, _w, _cx| {
            app.active_runs.insert(7, busy);
            app.conv_active_run.insert(conv_id.clone(), 7);
            app.show_run_status(&conv_id);
            assert!(
                app.is_conv_running(&conv_id),
                "asking for status keeps the run"
            );
            assert!(
                app.status_notice
                    .as_deref()
                    .is_some_and(|n| n == "Agent working. Open chat for details."),
                "{:?}",
                app.status_notice
            );
            app.active_runs.clear();
            app.conv_active_run.clear();
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn docked_reply_runs_only_the_docked_agent_and_mentions() {
        let conv = ConversationRecord {
            id: ConversationId::parse("conv-docked").expect("id"),
            title: "Live Edit".to_owned(),
            project_slug: None,
            lead_agent_id: AgentId::new("orchestrator"),
            participants: vec![AgentId::new("orchestrator"), AgentId::new("secretary")],
            engine: EngineKind::Codex,
            model: None,
            reasoning_effort: ReasoningEffort::High,
            execution_mode: ExecutionMode::Auto,
            pinned: false,
            unread: false,
            archived: false,
            parent_conversation_id: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        // With no route the project's own lead answers and keeps its collaborators.
        let own = studio_round_conversation(conv.clone(), None);
        assert_eq!(own.lead_agent_id.as_str(), "orchestrator");
        assert_eq!(own.participants.len(), 2);
        let docked = AgentId::new("secretary");
        let round = studio_round_conversation(conv.clone(), Some(docked.clone()));
        assert_eq!(
            round.lead_agent_id,
            docked_round_conversation(conv.clone(), &docked).lead_agent_id
        );
        let known: Vec<String> = ["orchestrator", "secretary", "producer"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let plan = vh_runtime::plan_team_turns(
            &round.lead_agent_id,
            &round.participants,
            "tighten the hook",
            &known,
        );
        let ids: Vec<&str> = plan.iter().map(|p| p.agent_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["secretary"],
            "the original lead must not be queued"
        );
        let plan = vh_runtime::plan_team_turns(
            &round.lead_agent_id,
            &round.participants,
            "tighten the hook @producer",
            &known,
        );
        let ids: Vec<&str> = plan.iter().map(|p| p.agent_id.as_str()).collect();
        assert_eq!(ids, vec!["secretary", "producer"]);
    }

    #[gpui::test]
    fn import_without_a_project_creates_one(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            assert!(app.selected_slug.is_none());
            let slug = app
                .ensure_project_for_import()
                .expect("a project for the import");
            assert_eq!(app.selected_slug.as_ref(), Some(&slug));
            assert!(app.projects.iter().any(|p| p.slug == slug));
            assert_eq!(
                app.ensure_project_for_import(),
                Some(slug),
                "reuses the selection"
            );
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn ledger_refresh_preserves_edits_and_switches(cx: &mut gpui::TestAppContext) {
        let (view, win, vault, tmp) = open_app(cx);
        let first = view.update_in(win, |app, _, _| {
            let (first, _) = app.seed_idea_project("First").expect("first project");
            app.seed_idea_project("Second").expect("second project");
            first
        });
        tick_until(&view, win, "initial refresh", |app| !app.refreshing());
        view.update_in(win, |app, _, _| {
            // Force a real timeline read, then commit an edit before polling the result.
            app.timeline_file_mtime = None;
            app.refresh_from_ledger();
            app.refresh_from_ledger();
            let mut next = app.timeline_history.current.timeline.clone();
            next.title = "Local edit".into();
            app.timeline_history
                .commit_timeline("Editor", "Rename", next);
        });
        tick_until(&view, win, "read after edit", |app| !app.refreshing());
        view.update_in(win, |app, _, _| {
            assert_eq!(app.timeline_history.current.timeline.title, "Local edit");
            app.refresh_from_ledger();
            app.select_project(&first);
        });
        tick_until(&view, win, "read after switch", |app| !app.refreshing());
        view.update_in(win, |app, _, _| {
            assert_eq!(app.timeline_history.current.timeline.title, "First");
            assert_eq!(app.messages[0].body, "First");
            let mut external = app.timeline_history.clone();
            external.current.timeline.title = "External edit".into();
            external
                .save_atomic(&vault.project_dir(&first))
                .expect("external timeline");
            app.timeline_file_mtime = None;
            app.refresh_from_ledger();
            app.refresh_from_ledger();
        });
        tick_until(&view, win, "coalesced refresh", |app| !app.refreshing());
        view.update_in(win, |app, _, _| {
            assert_eq!(app.timeline_history.current.timeline.title, "External edit");
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn refresh_does_not_evaluate_the_scorecard_on_the_ui_thread(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            app.scorecards.clear();
            app.scorecard_jobs.clear();
            app.refresh_from_ledger();
            app.refresh_from_ledger();
            assert!(
                !app.scorecards.contains_key(&slug),
                "refresh must hand the scorecard to a worker, not compute it inline"
            );
            assert_eq!(
                app.scorecard_jobs.get(&slug),
                Some(&true),
                "second refresh coalesces"
            );
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let done = view.update_in(cx_win, |app, _w, _cx| {
                app.tick_background();
                app.selected_slug.as_ref().is_some_and(|s| {
                    app.scorecards.contains_key(s) && app.scorecard_jobs.is_empty()
                })
            });
            if done {
                break;
            }
            assert!(Instant::now() < deadline, "scorecard job never reported");
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn an_idea_on_the_start_box_creates_a_project_and_its_first_message(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            assert_eq!(app.active_section, crate::places::START_PLACE);
            let (slug, conv) = app
                .seed_idea_project("A 60 second tour of the new export screen")
                .expect("seeded");
            assert_eq!(app.selected_slug.as_ref(), Some(&slug));
            assert_eq!(app.active_section, super::NavSection::Studio);
            assert_eq!(app.inspector_tab, super::InspectorTab::Chat);
            assert_eq!(conv.project_slug.as_ref(), Some(&slug));
            assert_eq!(conv.engine, app.studio_defaults.engine);
            assert_eq!(conv.execution_mode, app.studio_defaults.mode);
            let ledger = vh_ledger::Ledger::open(&vault.ledger_path()).expect("ledger");
            let msgs = ledger.list_messages(&conv.id).expect("messages");
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0].body, "A 60 second tour of the new export screen");
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn a_dropped_recording_is_copied_into_inputs_and_put_on_the_timeline(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let src_dir = tmp.join("outside");
        std::fs::create_dir_all(&src_dir).expect("src dir");
        let src = src_dir.join("take one.mp4");
        std::fs::write(&src, b"not really a video").expect("src");
        let notes = src_dir.join("notes.txt");
        std::fs::write(&notes, b"x").expect("notes");

        let slug = view.update_in(cx_win, |app, _w, _cx| {
            assert!(
                app.start_from_recording(&notes).is_none(),
                "text files are refused"
            );
            app.start_from_recording(&src).expect("project")
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let done = view.update_in(cx_win, |app, _w, _cx| {
                app.tick_background();
                !app.recording_offers.is_empty()
            });
            if done {
                break;
            }
            assert!(Instant::now() < deadline, "copy job never reported");
            std::thread::sleep(Duration::from_millis(20));
        }
        view.update_in(cx_win, |app, _w, _cx| {
            let (offer_slug, rel) = app
                .recording_offers
                .iter()
                .next()
                .map(|(s, r)| (s.clone(), r.clone()))
                .expect("offer");
            assert_eq!(offer_slug, slug);
            assert_eq!(rel, "inputs/take one.mp4");
            let clips = &app.timeline_history.current.timeline.video_clips;
            assert_eq!(clips.len(), 1);
            assert_eq!(clips[0].asset_path, PathBuf::from("inputs/take one.mp4"));
            assert!(
                StudioApp::transcribe_and_tighten_prompt(&rel).starts_with("Transcribe inputs/")
            );
        });
        let copied = vault.project_dir(&slug).join("inputs/take one.mp4");
        assert_eq!(
            std::fs::read(&copied).expect("copied"),
            b"not really a video"
        );
        assert!(src.exists(), "the original stays where it was");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn a_second_drop_before_the_first_copy_ends_keeps_both_recordings(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let src_dir = tmp.join("outside");
        std::fs::create_dir_all(&src_dir).expect("src dir");
        let a = src_dir.join("first.mp4");
        let b = src_dir.join("second.mp4");
        std::fs::write(&a, b"a").expect("a");
        std::fs::write(&b, b"b").expect("b");
        let (slug_a, slug_b) = view.update_in(cx_win, |app, _w, _cx| {
            let slug_a = app.start_from_recording(&a).expect("a");
            let slug_b = app.start_from_recording(&b).expect("b");
            (slug_a, slug_b)
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while view.update_in(cx_win, |app, _w, _cx| {
            app.tick_background();
            app.recording_offers.len() < 2
        }) {
            assert!(Instant::now() < deadline, "copies never reported");
            std::thread::sleep(Duration::from_millis(20));
        }
        let saved_a =
            vh_timeline::TimelineHistory::load_or_init(&vault.project_dir(&slug_a), "first", &[])
                .expect("timeline A");
        let clips_a = &saved_a.current.timeline.video_clips;
        assert_eq!(clips_a.len(), 1, "A keeps its recording");
        assert_eq!(clips_a[0].asset_path, PathBuf::from("inputs/first.mp4"));
        view.update_in(cx_win, |app, _w, _cx| {
            assert_eq!(app.selected_slug.as_ref(), Some(&slug_b));
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            assert_eq!(
                app.recording_offers.get(&slug_a).map(String::as_str),
                Some("inputs/first.mp4")
            );
            assert_eq!(
                app.recording_offers.get(&slug_b).map(String::as_str),
                Some("inputs/second.mp4")
            );
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn the_studio_draft_stays_with_its_own_project(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        let draw = |cx_win: &mut gpui::VisualTestContext| {
            cx_win.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let (slug_a, slug_b) = view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            let a = app.selected_slug.clone().expect("a");
            app.create_new_project();
            let b = app.selected_slug.clone().expect("b");
            app.open_studio_for_project(&a, super::FilmTab::Review);
            (a, b)
        });
        draw(cx_win);
        view.update_in(cx_win, |app, window, cx| {
            app.docked_chat_input
                .update(cx, |st, cx| st.set_value("Unsent draft for A", window, cx));
            app.open_studio_for_project(&slug_b, super::FilmTab::Review);
        });
        draw(cx_win);
        view.update_in(cx_win, |app, _w, cx| {
            assert_eq!(
                app.docked_chat_input.read(cx).value().to_string(),
                "",
                "B starts empty"
            );
            app.open_studio_for_project(&slug_a, super::FilmTab::Review);
        });
        draw(cx_win);
        view.update_in(cx_win, |app, _w, cx| {
            assert_eq!(
                app.docked_chat_input.read(cx).value().to_string(),
                "Unsent draft for A",
                "A gets its draft back"
            );
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn copying_a_recording_never_overwrites_and_refuses_symlinks() {
        let tmp = tempfile::tempdir().expect("tmp");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(&proj).expect("proj");
        let src = tmp.path().join("clip.mov");
        std::fs::write(&src, b"a").expect("src");
        assert_eq!(
            crate::jobs::copy_recording_into_inputs(&proj, &src).expect("first"),
            "inputs/clip.mov"
        );
        assert_eq!(
            crate::jobs::copy_recording_into_inputs(&proj, &src).expect("second"),
            "inputs/clip-2.mov"
        );
        #[cfg(unix)]
        {
            let link = tmp.path().join("link.mov");
            std::os::unix::fs::symlink(&src, &link).expect("symlink");
            assert!(crate::jobs::copy_recording_into_inputs(&proj, &link).is_err());
        }
        assert!(super::is_recording_file(std::path::Path::new("a.MP4")));
        assert!(!super::is_recording_file(std::path::Path::new("a.txt")));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_inputs_folder_is_refused_and_nothing_lands_outside() {
        let tmp = tempfile::tempdir().expect("tmp");
        let proj = tmp.path().join("proj");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&proj).expect("proj");
        std::fs::create_dir_all(&outside).expect("outside");
        std::os::unix::fs::symlink(&outside, proj.join("inputs")).expect("link");
        let src = tmp.path().join("clip.mp4");
        std::fs::write(&src, b"a").expect("src");
        assert!(crate::jobs::copy_recording_into_inputs(&proj, &src).is_err());
        assert_eq!(std::fs::read_dir(&outside).expect("outside").count(), 0);
    }

    #[test]
    fn long_and_hidden_recording_names_copy_cleanly() {
        let tmp = tempfile::tempdir().expect("tmp");
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(&proj).expect("proj");
        // 250 bytes: a valid name, near the 255-byte limit.
        let long = format!("{}.mp4", "a".repeat(246));
        let src = tmp.path().join(&long);
        std::fs::write(&src, b"a").expect("src");
        assert_eq!(
            crate::jobs::copy_recording_into_inputs(&proj, &src).expect("long name"),
            format!("inputs/{long}")
        );
        let hidden = tmp.path().join(".hidden.mp4");
        std::fs::write(&hidden, b"h").expect("hidden");
        assert_eq!(
            crate::jobs::copy_recording_into_inputs(&proj, &hidden).expect("hidden"),
            "inputs/hidden.mp4"
        );
        let leftovers: Vec<_> = std::fs::read_dir(proj.join("inputs"))
            .expect("inputs")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[gpui::test]
    fn a_drop_that_cannot_be_read_makes_no_project(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            let before = app.projects.len();
            assert!(app.start_from_recording(&tmp.join("missing.mp4")).is_none());
            assert_eq!(app.projects.len(), before, "no empty project left behind");
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn final_check_opens_from_the_top_bar_and_counts_what_needs_the_person(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            assert_eq!(app.final_check_attention_count(), 0);
            app.check_verdicts.insert(
                slug.clone(),
                crate::final_check::CheckVerdict {
                    outcome: crate::final_check::CheckOutcome::Revise,
                    summary: "Shot 2 is soft".to_owned(),
                    fixes: vec![("shot-02".to_owned(), "sharper".to_owned())],
                },
            );
            assert_eq!(
                app.final_check_attention_count(),
                1,
                "a revise verdict needs the person"
            );
            app.open_final_check();
            assert!(app.final_check_open);
            assert!(app.dismiss_on_escape(), "Escape closes the sheet");
            assert!(!app.final_check_open);
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn notice_regression_timeline_updates(cx: &mut gpui::TestAppContext) {
        let (view, win, _, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            let other = app.create_project_titled("Rooftop rain").unwrap();
            let current = app.create_project_titled("Current").unwrap();
            app.status_notice = None;
            let update = |project_slug| super::StudioEvent::TimelineUpdated {
                project_slug,
                revision: 3,
                actor: "MCP".into(),
                summary: "Timeline updated to revision 3".into(),
            };
            app.apply_studio_event(update(current));
            let selected = app.status_notice.clone();
            app.apply_studio_event(update(other));
            let background = app.status_notice.clone();
            app.apply_studio_event(update(vh_core::ProjectSlug::parse("unknown").unwrap()));
            assert_eq!(
                [selected, background, app.status_notice.clone()],
                [
                    None,
                    Some("Agent updated Rooftop rain".into()),
                    Some("Agent updated unknown".into())
                ]
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn notice_regression_studio_bounds(cx: &mut gpui::TestAppContext) {
        use gpui::{px, size};
        let (view, win, _, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.create_project_titled("Current").unwrap();
            app.inspector_tab = super::InspectorTab::Chat;
            app.show_notice("Long notice ".repeat(25));
        });
        let mut overlaps = Vec::new();
        for (width, height) in [(1600., 1000.), (1000., 700.)] {
            win.simulate_resize(size(px(width), px(height)));
            for open in [true, false] {
                view.update_in(win, |app, _, _| app.inspector_open = open);
                win.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
                let notice = win.debug_bounds("status-notice").expect("notice");
                let bar = win.debug_bounds("status-bar").expect("status bar");
                assert_eq!(notice.intersect(&bar), notice);
                let left = win.debug_bounds("status-left").unwrap();
                assert!(!left.intersects(&notice));
                assert!(notice.size.height <= px(32.));
                let composer = win.debug_bounds("chat-composer");
                assert_eq!(composer.is_some(), open);
                if let Some(composer) = composer
                    && notice.intersects(&composer)
                {
                    overlaps.push((width, notice, composer));
                }
            }
        }
        let dismiss = win.debug_bounds("notice-dismiss").expect("dismiss");
        win.simulate_click(dismiss.center(), gpui::Modifiers::default());
        view.update_in(win, |app, _, _| assert!(app.status_notice.is_none()));
        let _ = std::fs::remove_dir_all(tmp);
        assert!(overlaps.is_empty(), "{overlaps:?}");
    }

    #[gpui::test]
    fn shell_only_reports_work_and_attention(cx: &mut gpui::TestAppContext) {
        use crate::views::status_bar::{VideoStatus, status_text};
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _, _| {
            let (slug, _) = app.seed_idea_project("Test video").expect("seed");
            assert_eq!(status_text(app), "Nothing running");
            app.jobs.active_job = Some("Exporting".into());
            assert_eq!(status_text(app), "Exporting");
            app.jobs.active_job = None;
            app.shell.videos.insert(
                slug.clone(),
                VideoStatus {
                    progress: Some((1, 3)),
                    ..VideoStatus::default()
                },
            );
            assert!(
                status_text(app).is_empty(),
                "the strip already shows this film"
            );
            app.active_section = super::NavSection::Projects;
            assert!(status_text(app).contains("1 of 3 shots ready"));
            app.shell.videos.insert(
                slug,
                VideoStatus {
                    attention: true,
                    ..VideoStatus::default()
                },
            );
            assert!(status_text(app).contains("needs attention"));
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn start_labels_match_generated_agent_arguments(cx: &mut gpui::TestAppContext) {
        use crate::defaults::StudioDefaults;
        use crate::views::settings::start_label;
        use ReasoningEffort::{High, Low, Medium, XHigh};
        let (view, cx_win, vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _, _| {
            for (engine, model, effort, label, expected_id, flag) in [
                (
                    EngineKind::Agy,
                    "gemini-4-neon-high",
                    Medium,
                    "Gemini 4 Neon · Medium",
                    Some("gemini-4-neon-medium"),
                    None,
                ),
                (
                    EngineKind::Agy,
                    "gemini-4-neon-medium",
                    High,
                    "Gemini 4 Neon · High",
                    Some("gemini-4-neon-high"),
                    None,
                ),
                (
                    EngineKind::Agy,
                    "gemini-4-neon-high",
                    XHigh,
                    "Gemini 4 Neon · Highest",
                    Some("gemini-4-neon-xhigh"),
                    None,
                ),
                (
                    EngineKind::Agy,
                    "gemini-4-neon-high",
                    Low,
                    "Gemini 4 Neon · Low",
                    Some("gemini-4-neon-low"),
                    None,
                ),
                (
                    EngineKind::Agy,
                    "gemini-pro-orchestrator-neon",
                    High,
                    "Orchestrator (Neon)",
                    Some("gemini-pro-orchestrator-neon"),
                    None,
                ),
                (
                    EngineKind::Claude,
                    "claude-sonnet-5-5",
                    Medium,
                    "Claude Sonnet 5.5 · Medium",
                    Some("claude-sonnet-5-5"),
                    Some("medium"),
                ),
                (
                    EngineKind::Claude,
                    "claude-opus-5-5",
                    XHigh,
                    "Claude Opus 5.5 · High",
                    Some("claude-opus-5-5"),
                    Some("high"),
                ),
                (
                    EngineKind::Codex,
                    "gpt-6.3-astra",
                    XHigh,
                    "GPT-6.3 Astra · Highest",
                    Some("gpt-6.3-astra"),
                    Some("xhigh"),
                ),
                (
                    EngineKind::Codex,
                    "gpt-6.2-sol",
                    Low,
                    "GPT-6.2 Sol · Low",
                    Some("gpt-6.2-sol"),
                    Some("low"),
                ),
            ] {
                app.set_studio_defaults(StudioDefaults {
                    engine,
                    model: model.into(),
                    effort,
                    mode: ExecutionMode::Edit,
                    ..Default::default()
                });
                let saved = StudioDefaults::load(vault.root());
                assert_eq!(saved, app.studio_defaults);
                assert_eq!(start_label(&saved), label);
                let (_, conv) = app.seed_idea_project(label).expect("seed");
                let request = vh_runtime::RunRequest {
                    engine: conv.engine,
                    model: conv.model,
                    reasoning_effort: conv.reasoning_effort,
                    execution_mode: conv.execution_mode,
                    working_dir: tmp.clone(),
                    system_prompt: String::new(),
                    prompt: "Preview".into(),
                    session_id: None,
                    allowed_tools: Vec::new(),
                    mcp_server_cmd: None,
                    isolate_mcp: false,
                    studio_env: std::collections::BTreeMap::new(),
                    prepend_path: None,
                };
                let cmd = vh_runtime::build_command(std::path::Path::new("preview"), &request);
                let args: Vec<_> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
                let value = |key| {
                    args.windows(2)
                        .find(|pair| pair[0] == key)
                        .map(|pair| pair[1])
                };
                if engine == EngineKind::Codex {
                    assert_eq!(value("-m"), expected_id);
                    let cfg = format!("model_reasoning_effort=\"{}\"", flag.unwrap());
                    assert!(args.windows(2).any(|pair| pair == ["-c", &cfg]));
                } else {
                    assert_eq!(value("--model"), expected_id);
                    assert_eq!(value("--effort"), flag);
                }
                if engine == EngineKind::Agy {
                    assert_eq!(saved.model, expected_id.unwrap());
                }
            }
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn studio_defaults_apply_to_new_chats_and_persist(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            let chosen = crate::defaults::StudioDefaults {
                engine: EngineKind::Claude,
                model: crate::defaults::default_model_for(EngineKind::Claude),
                effort: ReasoningEffort::Medium,
                mode: ExecutionMode::Edit,
                ..Default::default()
            };
            app.set_studio_defaults(chosen.clone());
            assert_eq!(app.new_conv_engine, EngineKind::Claude);
            assert_eq!(app.new_conv_mode, ExecutionMode::Edit);
            assert_eq!(crate::defaults::StudioDefaults::load(vault.root()), chosen);
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Writes a production record. `owner` makes it a running one owned by a real live
    /// process holding the lock; a live state with no owner reads back as stopped.
    fn write_production_record(
        project_dir: &std::path::Path,
        live: bool,
        owner: Option<&crate::production::TestOwner>,
    ) {
        let mut shot = vh_produce::UnitStatus::new("shot-01", vh_produce::UnitKind::Shot);
        shot.state = vh_produce::UnitState::Ok;
        let p = vh_produce::Production {
            schema_version: 1,
            production_id: "p1".to_owned(),
            slug: "x".to_owned(),
            state: if live {
                vh_produce::ProductionState::Producing
            } else {
                vh_produce::ProductionState::Done
            },
            pid: owner.map_or(1, |o| o.pid),
            pid_start_ticks: owner.and_then(|o| o.start_ticks),
            started_at: String::new(),
            finished_at: None,
            elapsed_ms: 3_000,
            engine: "agy".to_owned(),
            model: None,
            jobs: 1,
            round: 1,
            output: None,
            output_sha256: None,
            verdict: None,
            check_summary: None,
            anti_slideshow: None,
            error: None,
            notes: Vec::new(),
            phases: Vec::new(),
            units: vec![shot],
        };
        std::fs::create_dir_all(project_dir.join("work")).expect("work");
        std::fs::write(
            project_dir.join(vh_produce::PRODUCTION_REL),
            serde_json::to_vec(&p).expect("json"),
        )
        .expect("write");
    }

    /// A running production with a real owner, or a finished one. Keep the owner alive while
    /// the record should read as running.
    fn write_production_file(
        project_dir: &std::path::Path,
        live: bool,
    ) -> Option<crate::production::TestOwner> {
        let owner = live.then(|| crate::production::TestOwner::hold(project_dir));
        write_production_record(project_dir, live, owner.as_ref());
        owner
    }

    #[gpui::test]
    fn studio_reads_the_production_file_and_draws_the_strip(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let slug = view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            app.selected_slug.clone().expect("project")
        });
        let _owner = write_production_file(&vault.project_dir(&slug), true);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let done = view.update_in(cx_win, |app, _w, _cx| {
                app.tick_background();
                app.production_view.is_some()
            });
            if done {
                break;
            }
            assert!(Instant::now() < deadline, "production file never read");
            std::thread::sleep(Duration::from_millis(20));
        }
        view.update_in(cx_win, |app, _w, _cx| {
            assert!(app.production_is_live());
            let (_, p) = app.production_view.as_ref().expect("view");
            assert_eq!(
                crate::production::head_line(p).0,
                "Making the shots · 1 of 1 shot ready"
            );
        });
        cx_win.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Ticks until `done` holds, for as long as an export worker runs. The limit is only for one
    /// that never ends: a busy machine makes an export later, not wrong.
    fn tick_through_exports(
        view: &gpui::Entity<StudioApp>,
        cx_win: &mut gpui::VisualTestContext,
        what: &str,
        mut done: impl FnMut(&mut StudioApp) -> bool,
    ) {
        let limit = Instant::now() + Duration::from_secs(600);
        loop {
            assert!(Instant::now() < limit, "{what}: the export is stuck");
            // Read before the tick: the last thing a worker does is to send its result.
            let ended = view.read_with(cx_win, |app, _| !app.jobs.exports_running());
            let ok = view.update_in(cx_win, |app, _w, _cx| {
                app.tick_background();
                done(app)
            });
            if ok {
                return;
            }
            assert!(!ended, "{what}: the export ended without it");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Ticks until `done` holds, re-polling the production file at once each time.
    fn tick_until(
        view: &gpui::Entity<StudioApp>,
        cx_win: &mut gpui::VisualTestContext,
        what: &str,
        mut done: impl FnMut(&mut StudioApp) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let ok = view.update_in(cx_win, |app, _w, _cx| {
                app.production_last_poll = None;
                app.tick_background();
                done(app)
            });
            if ok {
                return;
            }
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[gpui::test]
    fn a_finished_production_tells_the_chat_once_and_folds_the_strip(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let slug = view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            app.selected_slug.clone().expect("project")
        });
        let dir = vault.project_dir(&slug);
        // Started elsewhere (for example `clipnic produce start`): the app only reads the file.
        let owner = write_production_file(&dir, true);
        tick_until(&view, cx_win, "live production never read", |app| {
            app.production_view.is_some()
        });
        view.update_in(cx_win, |app, _w, _cx| {
            assert!(app.production_is_live());
            assert!(!app.production_strip_folded(), "open while it runs");
        });

        write_production_file(&dir, false);
        drop(owner);
        tick_until(&view, cx_win, "finished production never read", |app| {
            !app.production_is_live()
        });
        let studio_notes = |app: &StudioApp| {
            app.messages
                .iter()
                .filter(|m| m.role == vh_core::MessageRole::System && m.agent_id.is_none())
                .count()
        };
        view.update_in(cx_win, |app, _w, _cx| {
            assert_eq!(studio_notes(app), 1, "one message from the studio");
            let note = app.messages.last().expect("note");
            assert!(
                note.body.starts_with("The video is ready to watch"),
                "{}",
                note.body
            );
            assert!(
                app.production_strip_folded(),
                "folds to its head line once done"
            );
            app.production_strip_fold = Some(false);
            assert!(!app.production_strip_folded(), "and opens by hand");
        });
        // Reading the same finished file again adds nothing.
        tick_until(&view, cx_win, "re-read", |_| true);
        tick_until(&view, cx_win, "re-read", |app| {
            !app.production_read_inflight
        });
        view.update_in(cx_win, |app, _w, _cx| assert_eq!(studio_notes(app), 1));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn a_production_whose_owner_died_reads_as_stopped_and_can_continue(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let slug = view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            app.selected_slug.clone().expect("project")
        });
        // Running, then its owner is killed: the record still says "producing".
        let dir = vault.project_dir(&slug);
        let owner = write_production_file(&dir, true);
        tick_until(&view, cx_win, "record never read", |app| {
            app.production_is_live()
        });
        drop(owner);
        tick_until(
            &view,
            cx_win,
            "a dead owner still reads as running",
            |app| !app.production_is_live(),
        );
        view.update_in(cx_win, |app, _w, _cx| {
            let (_, p) = app.production_view.as_ref().expect("view");
            assert_eq!(p.state, vh_produce::ProductionState::Stopped);
            let (head, _) = crate::production::head_line(p);
            assert!(head.starts_with("Stopped before it finished"), "{head}");
            let told = app
                .messages
                .last()
                .map(|m| m.body.clone())
                .unwrap_or_default();
            assert!(told.contains("The ready shots are kept"), "{told}");
            // Stop all on it is harmless.
            app.stop_production();
            app.status_notice = None;
            app.start_full_production();
            assert_ne!(
                app.status_notice.as_deref(),
                Some("Shots are already being made for this video"),
                "a new start is allowed"
            );
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn escape_closes_the_note_box_and_a_start_elsewhere_blocks_nothing(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, window, cx| {
            app.create_new_project();
            let a = app.selected_slug.clone().expect("a");
            app.open_redo_note("shot-01", window, cx);
            assert!(app.dismiss_on_escape(), "Escape is used by the note box");
            assert!(app.redo_note_shot.is_none());

            app.start_full_production();
            assert!(app.production_is_live(), "starting on A");
            app.create_new_project();
            let b = app.selected_slug.clone().expect("b");
            assert_ne!(a, b);
            assert!(
                !app.production_is_live(),
                "B is not busy because A is starting"
            );
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn the_palette_works_from_the_keyboard(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        let draw = |cx_win: &mut gpui::VisualTestContext| {
            cx_win.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        draw(cx_win);
        cx_win.simulate_keystrokes("ctrl-k");
        draw(cx_win);
        cx_win.simulate_input("Settings");
        draw(cx_win);
        cx_win.simulate_keystrokes("enter");
        view.update_in(cx_win, |app, _w, _cx| {
            assert!(!app.command_palette_open, "Enter closes the palette");
            assert_eq!(
                app.active_section,
                super::NavSection::Settings,
                "and opens the match"
            );
        });

        // Down moves to the next match; Enter opens that one.
        cx_win.simulate_keystrokes("ctrl-k");
        draw(cx_win);
        let (first, second) = view.update_in(cx_win, |app, window, cx| {
            app.command_input
                .update(cx, |st, cx| st.set_value("o", window, cx));
            let items = crate::views::shell::overlays::palette_items(app, "o");
            assert!(items.len() >= 2, "need two matches");
            (items[0].id.clone(), items[1].id.clone())
        });
        assert_ne!(first, second);
        draw(cx_win);
        cx_win.simulate_keystrokes("down");
        view.update_in(cx_win, |app, _w, cx| {
            let q = app.command_input.read(cx).value().to_string();
            assert_eq!(app.palette_selected_index(&q, 99), 1);
        });
        cx_win.simulate_keystrokes("escape");
        draw(cx_win);
        cx_win.simulate_keystrokes("ctrl-k");
        view.update_in(cx_win, |app, _w, _cx| {
            assert!(
                app.command_palette_open,
                "Ctrl+K opens it again after Escape"
            );
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn only_picture_and_sound_show_until_add_or_content(cx: &mut gpui::TestAppContext) {
        use crate::views::timeline_view::{TrackKind, read_ui_state, shown_lanes, update_ui_state};
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            crate::views::timeline_view::set_active_timeline_project(
                app.selected_slug.as_ref().map(vh_core::ProjectSlug::as_str),
            );
            let shown = shown_lanes(app, &read_ui_state());
            assert_eq!(
                shown,
                [true, false, true, false, false, false],
                "Picture and Sound"
            );
            update_ui_state(|ui| ui.add_voice_block_at(0, 2500, None, false));
            app.transcript_words.push(vh_transcript::WordStamp {
                word: "hello".to_owned(),
                start_sec: 0.0,
                end_sec: 0.4,
                flagged_mishear: None,
                confidence: None,
            });
            let shown = shown_lanes(app, &read_ui_state());
            assert!(shown[TrackKind::Voice.index()], "added from the menu");
            assert!(shown[TrackKind::T1.index()], "words make captions show");
            assert!(!shown[TrackKind::V2.index()]);
        });
        cx_win.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn key(k: &'static str) -> gpui::KeyDownEvent {
        gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(k).expect("key"),
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[gpui::test]
    fn regression_logs_notice(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.active_section = super::NavSection::Studio;
            app.film_tab = super::FilmTab::Review;
            app.jobs.inject(crate::jobs::BackgroundJobEvent::Failed {
                label: "Parakeet GPU transcript for demo".into(),
                error: "No speech detected in /home/private/file.wav".into(),
            });
            app.tick_background();
            let notice = app.status_notice.as_deref().unwrap();
            assert!(
                notice.contains("No speech detected") && !notice.contains("private"),
                "{notice}"
            );
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn regression_logs_modal(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, tmp) = open_app(cx);
        view.update_in(win, |app, window, cx| {
            app.active_section = super::NavSection::Studio;
            app.film_tab = super::FilmTab::Review;
            window.blur(cx);
            let clip = vh_timeline::VideoTrackClip::new("test.mp4".into(), "test".into(), 4000);
            app.selected_timeline_clip_id = Some(clip.clip_id.clone());
            app.timeline_history.current.timeline.video_clips = vec![clip];
            app.playhead_ms = 1000;
            for export in [true, false] {
                app.export_modal_open = export;
                app.sidebar.archive_open = !export;
                for k in ["f", "space", "s", "backspace", "delete", "ctrl-z"] {
                    app.handle_global_key(&key(k), window, cx);
                    assert!(!app.fullscreen_preview && !app.is_playing);
                    assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
                }
            }
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn regression_logs_leave(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, tmp) = open_app(cx);
        view.update_in(win, |app, window, cx| {
            for path in 0..4 {
                app.active_section = super::NavSection::Studio;
                app.film_tab = super::FilmTab::Review;
                app.is_playing = true;
                match path {
                    0 => crate::places::open_place(app, super::NavSection::Projects),
                    1 => crate::places::OlderScreen::AiTeam.open(app, window, cx),
                    2 => app.enter_studio_workbench(Some(super::FilmTab::Media)),
                    _ => app.open_final_check(),
                }
                assert!(!app.is_playing, "path {path}");
            }
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn regression_logs_trim(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.active_section = super::NavSection::Studio;
            app.film_tab = super::FilmTab::Review;
            let clip = vh_timeline::VideoTrackClip::new("test.mp4".into(), "test".into(), 4000);
            let id = clip.clip_id.clone();
            app.timeline_history.current.timeline.video_clips = vec![clip];
            app.duration_ms = 6000;
            let w = f32::from(app.timeline_bounds.get().size.width).max(1.);
            app.start_clip_trim(id, super::TrimEdge::Right, 0.);
            app.update_clip_trim(-0.2 * w, true);
            let first = app.active_trim.as_ref().unwrap().preview_out_ms;
            assert!(first < 4000);
            app.update_clip_trim(-0.2 * w, true);
            assert_eq!(app.active_trim.as_ref().unwrap().preview_out_ms, first);
            app.update_clip_trim(0., true);
            app.commit_clip_trim();
            assert_eq!(app.duration_ms, 6000);
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn regression_logs_out(cx: &mut gpui::TestAppContext) {
        let (view, win, _vault, tmp) = open_app(cx);
        view.update_in(win, |app, _, _| {
            app.active_section = super::NavSection::Studio;
            app.film_tab = super::FilmTab::Review;
            app.duration_ms = 4000;
            app.range_end_ms = Some(1000);
            app.range_start_ms = Some(250);
            for looping in [false, true] {
                app.loop_playback = looping;
                app.playhead_ms = 999;
                app.is_playing = true;
                app.tick_background();
                assert_eq!(app.playhead_ms, if looping { 250 } else { 1000 });
                assert_eq!(app.is_playing, looping);
            }
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[gpui::test]
    fn typing_a_redo_note_never_runs_edit_shortcuts(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, window, cx| {
            app.create_new_project();
            let slug = app.selected_slug.clone().expect("project");
            app.open_studio_for_project(&slug, super::FilmTab::Review);
            app.open_redo_note("shot-01", window, cx);
            assert!(app.text_input_focused(window, cx), "the note box has focus");
            for k in ["f", "s", "i", "space", "backspace", "delete"] {
                app.handle_global_key(&key(k), window, cx);
            }
            assert!(
                !app.fullscreen_preview,
                "f typed into the note, not fullscreen"
            );
            assert!(!app.is_playing, "space typed into the note, not play");
            assert_eq!(app.redo_note_shot.as_deref(), Some("shot-01"));
            // Without focus in a box, the same key is a shortcut again.
            window.blur(cx);
            app.handle_global_key(&key("f"), window, cx);
            assert!(app.fullscreen_preview);
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn redo_with_a_note_passes_the_note_and_reports_a_refused_start(cx: &mut gpui::TestAppContext) {
        assert_eq!(
            super::redo_fixes("shot-01", "  warmer light  "),
            std::collections::BTreeMap::from([("shot-01".to_owned(), "warmer light".to_owned())])
        );
        assert!(super::redo_fixes("shot-01", "   ").is_empty());

        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            app.redo_shot_with_note("shot-01", "warmer light, slower push in");
            assert!(app.production_is_live(), "starting counts as live");
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let done = view.update_in(cx_win, |app, _w, _cx| {
                app.tick_background();
                app.production_starting.is_empty()
            });
            if done {
                break;
            }
            assert!(Instant::now() < deadline, "start never reported");
            std::thread::sleep(Duration::from_millis(20));
        }
        view.update_in(cx_win, |app, _w, _cx| {
            assert!(
                app.production_handles.is_empty(),
                "no shot plan, nothing started"
            );
            assert!(
                app.status_notice
                    .as_deref()
                    .is_some_and(|m| m.starts_with("Could not start the shots")),
                "got {:?}",
                app.status_notice
            );
            app.stop_production();
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn add_messages(vault: &StudioVault, conv: &ConversationId, n: usize) {
        let mut ledger = vh_ledger::Ledger::open(&vault.ledger_path()).expect("ledger");
        for i in 0..n {
            ledger
                .append_message(vh_ledger::NewMessageParams {
                    conversation_id: conv.clone(),
                    role: if i % 2 == 0 {
                        vh_core::MessageRole::User
                    } else {
                        vh_core::MessageRole::Assistant
                    },
                    agent_id: (i % 2 == 1).then(|| AgentId::new("story-editor")),
                    body: format!("Message {i}: tighten the second beat and warm the grade."),
                    thinking: Vec::new(),
                    tool_steps: Vec::new(),
                    changed_files: Vec::new(),
                    artifact_cards: Vec::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    duration_ms: 0,
                    session_id: None,
                    status: vh_ledger::MessageStatus::Completed,
                    attachments: Vec::new(),
                })
                .expect("append");
        }
    }

    fn draw(cx_win: &mut gpui::VisualTestContext) {
        cx_win.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    #[gpui::test]
    fn shell_search_and_final_check_keep_the_selected_project(cx: &mut gpui::TestAppContext) {
        use crate::views::shell::overlays::{palette_items, run_palette_action};
        use crate::views::status_bar::{Details, on_stage};
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, window, cx| {
            let (slug, _) = app.seed_idea_project("Winter rain").expect("seed");
            let title = app
                .projects
                .iter()
                .find(|p| p.slug == slug)
                .unwrap()
                .title
                .clone();
            let row = palette_items(app, &title)
                .into_iter()
                .find(|r| r.group == "Videos")
                .unwrap();
            run_palette_action(app, row.action, window, cx);
            assert_eq!(on_stage(app), Some(&slug));
            let rows = palette_items(app, "");
            for (_, title, command) in crate::views::studio_menu::commands(app) {
                if command == crate::views::studio_menu::StudioCommand::Libraries {
                    assert!(rows.iter().any(|r| r.id == "older-media"));
                    assert!(!rows.iter().any(|r| r.title == title));
                    continue;
                }
                assert!(rows.iter().any(|r| r.title == title), "missing {title}");
            }
            let panel = palette_items(app, "hide panel")
                .into_iter()
                .find(|r| r.title == "Hide panel")
                .unwrap();
            run_palette_action(app, panel.action, window, cx);
            assert!(!app.inspector_open);
            let panel = palette_items(app, "show panel")
                .into_iter()
                .find(|r| r.title == "Show panel")
                .unwrap();
            run_palette_action(app, panel.action, window, cx);
            assert!(app.inspector_open);
            assert!(palette_items(app, "theme").iter().any(|r| r.id == "theme"));
            assert!(
                palette_items(app, "conversations")
                    .iter()
                    .any(|r| r.group == "Conversations")
            );
            app.open_final_check();
            assert!(on_stage(app).is_none());
            app.shell.details = Some(Details::History);
            app.export_modal_open = true;
            assert!(app.dismiss_on_escape());
            assert!(app.final_check_open && !app.export_modal_open);
            assert!(app.dismiss_on_escape());
            assert!(app.final_check_open && app.shell.details.is_none());
            assert!(app.dismiss_on_escape());
            assert_eq!(on_stage(app), Some(&slug));
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn studio_refresh_with_200_messages(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let conv = view.update_in(cx_win, |app, _, _| {
            app.seed_idea_project("Refresh sample").expect("seed").1.id
        });
        add_messages(&vault, &conv, 199);
        let start = Instant::now();
        view.update_in(cx_win, |app, _, _| app.refresh_from_ledger());
        tick_until(&view, cx_win, "200 messages from ledger", |app| {
            !app.refreshing()
        });
        eprintln!(
            "200 messages including worker and test polling: {:?}",
            start.elapsed()
        );
        draw(cx_win);
        view.update_in(cx_win, |app, _, cx| {
            let surface = crate::views::conversation::ChatSurface::Studio;
            assert_eq!(app.chat_list_state(surface).read(cx).item_count(), 200);
        });
        let samples = std::array::from_fn::<_, 10, _>(|_| {
            let start = std::time::Instant::now();
            draw(cx_win);
            start.elapsed()
        });
        eprintln!("200 messages, 10 warm draws: {samples:?}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn studio_menu_and_clip_round_trip_keep_200_messages(cx: &mut gpui::TestAppContext) {
        use super::{AttachmentTarget, InspectorTab};
        use crate::views::conversation::ChatSurface;
        use crate::views::studio_menu::{StudioCommand, commands};
        let (view, win, vault, tmp) = open_app(cx);
        let conv = view.update_in(win, |app, _, _| {
            let (_, conv) = app.seed_idea_project("Rain").expect("seed");
            conv.id
        });
        add_messages(&vault, &conv, 199);
        view.update_in(win, |app, _, _| app.load_messages_for_conv(&conv));
        draw(win);
        let target = AttachmentTarget::DockedChat;
        let path = tmp.join("attachment.txt");
        let list = view.update_in(win, |app, window, cx| {
            let rows = commands(app);
            for group in [
                "View",
                "Playback",
                "Timeline",
                "Add",
                "Compare",
                "Chat suggestions",
            ] {
                assert!(rows.iter().any(|r| r.0 == group), "missing {group}");
            }
            assert!(!rows.iter().any(|r| r.0 == "Record"));
            assert!(!rows.iter().any(|r| r.2 == StudioCommand::Clip));
            let clip = vh_timeline::VideoTrackClip::new("film.mp4".into(), "Opening".into(), 2000);
            let id = clip.clip_id.clone();
            app.timeline_history.current.timeline.video_clips.push(clip);
            app.timeline_delete_selected_clip();
            assert_eq!(app.timeline_history.current.timeline.video_clips.len(), 1);
            app.selected_timeline_clip_id = Some(id);
            app.docked_chat_input
                .update(cx, |st, cx| st.set_value("draft", window, cx));
            app.staged_attachments_mut(target).push(path.clone());
            let list = app.chat_list_state(ChatSurface::Studio);
            assert_eq!(list.read(cx).item_count(), 200);
            list.update(cx, |st, cx| st.scroll_to_item(20, cx));
            list
        });
        draw(win);
        let before = view.update_in(win, |app, window, cx| {
            let pos = list.read(cx).logical_scroll_top();
            assert!(list.read(cx).is_scrolled_up());
            assert!(commands(app).iter().any(|r| r.2 == StudioCommand::Clip));
            StudioCommand::Clip.run(app, window, cx);
            assert_eq!(app.inspector_tab, InspectorTab::Clip);
            pos.item_ix
        });
        draw(win);
        view.update_in(win, |app, window, cx| {
            StudioCommand::Chat.run(app, window, cx);
            assert_eq!(app.inspector_tab, InspectorTab::Chat);
            assert!(app.selected_timeline_clip_id.is_some());
            assert_eq!(app.staged_attachments(target), vec![path]);
            assert_eq!(app.docked_chat_input.read(cx).value().to_string(), "draft");
        });
        draw(win);
        view.update_in(win, |_, _, cx| {
            assert_eq!(list.read(cx).logical_scroll_top().item_ix, before);
        });
        let mut samples = Vec::new();
        for _ in 0..10 {
            let start = Instant::now();
            draw(win);
            samples.push(start.elapsed());
        }
        eprintln!("Studio draws with 200 messages {samples:?}");
        view.update_in(win, |app, window, cx| {
            StudioCommand::Transcript.run(app, window, cx);
            assert!(crate::views::timeline_view::read_ui_state().transcript_panel);
            assert!(app.dismiss_on_escape());
            assert!(!crate::views::timeline_view::read_ui_state().transcript_panel);
            StudioCommand::Shots.run(app, window, cx);
            assert_eq!(app.inspector_tab, InspectorTab::Director);
            app.confirm_stop = app
                .selected_slug
                .clone()
                .map(|slug| (slug, "run".to_owned()));
            assert!(app.dismiss_on_escape());
            assert!(app.confirm_stop.is_none());
            assert_eq!(app.inspector_tab, InspectorTab::Director);
            assert!(app.dismiss_on_escape());
            assert_eq!(app.inspector_tab, InspectorTab::Chat);
        });
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn studio_direct_and_the_full_chat_share_one_virtualized_list(cx: &mut gpui::TestAppContext) {
        use crate::views::conversation::ChatSurface;
        let (view, cx_win, vault, tmp) = open_app(cx);
        let conv = view.update_in(cx_win, |app, _w, _cx| {
            let (_, conv) = app
                .seed_idea_project("A short film about rain")
                .expect("seed");
            conv.id
        });
        draw(cx_win);
        let count = |cx_win: &mut gpui::VisualTestContext, surface| {
            view.update_in(cx_win, |app, _w, cx| {
                app.chat_list_state(surface).read(cx).item_count()
            })
        };
        assert_eq!(
            count(cx_win, ChatSurface::Studio),
            1,
            "the idea is the first row"
        );

        add_messages(&vault, &conv, 40);
        view.update_in(cx_win, |app, _w, _cx| app.load_messages_for_conv(&conv));
        draw(cx_win);
        assert_eq!(
            count(cx_win, ChatSurface::Studio),
            41,
            "new rows are appended"
        );

        view.update_in(cx_win, |app, _w, _cx| {
            app.inspector_tab = super::InspectorTab::Director;
        });
        draw(cx_win);
        view.update_in(cx_win, |app, _w, _cx| {
            app.active_section = super::NavSection::Conversation;
        });
        draw(cx_win);
        assert_eq!(
            count(cx_win, ChatSurface::Full),
            41,
            "the full page uses the same rows"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Requests approval for `target`, bound to `content`, as the MCP server or CLI does.
    fn request_spend(vault: &StudioVault, slug: &ProjectSlug, target: &str, content: &[u8]) -> String {
        Ledger::open(&vault.ledger_path())
            .expect("ledger")
            .request_approval(
                slug,
                vh_core::ActionClass::Spend,
                vh_core::ArtifactHash::of_slice(content),
                target,
                "$1.00",
                "one clip",
                "delete",
                600,
                &ClientRequestId::generate(),
            )
            .expect("request")
            .approval_id
    }

    #[gpui::test]
    fn spend_card_shows_the_prompt_it_would_pay_for(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let slug = view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            app.selected_slug.clone().expect("project")
        });
        let root = vault.project_dir(&slug);
        let list = vh_codefilm::init_flow_manifest(&root, "Demo", &[]).expect("shots");
        let set_prompt = |prompt: &str| {
            let raw = std::fs::read_to_string(&list).expect("read");
            let mut shots: serde_json::Value = serde_json::from_str(&raw).expect("json");
            shots["shots"][0]["prompt"] = prompt.into();
            shots["shots"][0]["duration_sec"] = 8.into();
            shots["shots"][0]["negative_prompt"] = format!("people\u{202e}{}", "x".repeat(700)).into();
            std::fs::write(&list, shots.to_string()).expect("write");
        };
        // The end of a long prompt is where a surprise would hide, so the cut must be visible.
        // A direction mark could turn the text around, so it must show.
        set_prompt(&format!("A calm lake\u{202e} at dawn. {}LAST WORDS", "slow pan ".repeat(80)));
        let target = "shot-01";
        let spend = vh_core::ActionClass::Spend;
        let hash = vh_codefilm::approval_action_hash(&root, spend, &slug, target);
        let request = |hash| {
            Ledger::open(&vault.ledger_path())
                .expect("ledger")
                .request_approval(
                    &slug,
                    spend,
                    hash,
                    target,
                    "$1.00",
                    "one clip",
                    "delete",
                    600,
                    &ClientRequestId::generate(),
                )
                .expect("request")
                .approval_id
        };
        let id = request(hash);
        let read = |cx_win: &mut gpui::VisualTestContext, id: &str| {
            view.update_in(cx_win, |app, _w, _cx| {
                app.refresh_from_ledger();
                let deadline = Instant::now() + Duration::from_secs(60);
                while app.refreshing() {
                    assert!(Instant::now() < deadline, "refresh");
                    app.poll_refresh();
                    std::thread::sleep(Duration::from_millis(2));
                }
                let text = app.approval_shots.get(id).cloned().expect("card text");
                if let Some(why) = vh_core::paid_video::why_off() {
                    assert!(text.starts_with(&why), "the card says first that the call is off: {text}");
                    assert!(!text.contains("new request"), "{text}");
                }
                text
            })
        };
        let read_card = |cx_win: &mut gpui::VisualTestContext| read(cx_win, &id);
        let text = read_card(cx_win);
        assert!(text.contains("8 seconds, 16:9. Prompt: A calm lake\u{fffd} at dawn."), "{text}");
        assert!(!text.contains("LAST WORDS"), "{text}");
        assert!(text.contains("... (cut: 152 more characters in flow/shots.json)"), "{text}");
        let (_, leave_out) = text.split_once("\nLeave out: ").expect("negative prompt");
        assert!(leave_out.starts_with("people\u{fffd}"), "{text}");
        assert!(leave_out.ends_with("... (cut: 107 more characters in flow/shots.json)"), "{text}");
        let selector: &'static str = Box::leak(format!("spend-subject-{id}").into_boxed_str());
        view.update_in(cx_win, |app, _w, _cx| app.show_inspector(super::InspectorTab::Gates));
        for details in [None, Some(crate::views::status_bar::Details::History)] {
            view.update_in(cx_win, |app, _w, _cx| app.shell.details = details);
            draw(cx_win);
            let bounds = cx_win.debug_bounds(selector).expect("prompt on the card");
            assert!(
                bounds.size.height > gpui::px(40.0),
                "a long prompt wraps instead of being cut off: {bounds:?}"
            );
        }
        set_prompt("Something else");
        let text = read_card(cx_win);
        assert!(text.contains("does not match the shot as it is now"), "{text}");
        assert!(!text.contains("Something else"), "{text}");
        // Whoever can hide the shot from the card can bring it back after the click.
        let good = std::fs::read_to_string(&list).expect("read");
        for hidden in ["{", &good.replace("shot-01", "shot-99")] {
            std::fs::write(&list, hidden).expect("write");
            let text = read_card(cx_win);
            assert!(text.contains("Do not approve it"), "{text}");
        }
        std::fs::remove_file(&list).expect("remove");
        assert!(read_card(cx_win).contains("Do not approve it"));
        // The format is text from the same file, so it must not be able to pose as the prompt.
        std::fs::write(&list, good.replace("16:9", "16:9\u{202e}. Prompt: a calm lake")).expect("write");
        let posing = request(vh_codefilm::approval_action_hash(&root, spend, &slug, target));
        let text = read(cx_win, &posing);
        assert!(text.contains("Veo does not accept") && !text.contains("a calm lake"), "{text}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn the_card_of_a_paid_shot_says_whether_the_video_is_here(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let slug = view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            app.selected_slug.clone().expect("project")
        });
        let id = request_spend(&vault, &slug, "shot-01", b"take");
        let records = vault.project_dir(&slug).join("flow/paid");
        std::fs::create_dir_all(&records).expect("folder");
        let set_state = |state: &str| {
            let job = serde_json::json!({
                "id": "job-1", "state": state, "operation_name": "operations/a",
                "shot_id": "shot-01", "approval_id": id, "request_hash": "",
                "output": "deliverables/flow-api-shot-01.mp4", "answer_file": "deliverables/.vh-stage-veo-a.mp4",
                "sent_at": jiff::Timestamp::now(), "answer": null,
            });
            std::fs::write(records.join("job-1.json"), job.to_string()).expect("record");
        };
        set_state("not-fetched");
        let card = |cx_win: &mut gpui::VisualTestContext| {
            view.update_in(cx_win, |app, _w, _cx| {
                app.refresh_from_ledger();
                let deadline = Instant::now() + Duration::from_secs(60);
                while app.refreshing() {
                    assert!(Instant::now() < deadline, "refresh");
                    app.poll_refresh();
                    std::thread::sleep(Duration::from_millis(2));
                }
                app.approval_shots.get(&id).cloned().unwrap_or_default()
            })
        };
        assert!(!card(cx_win).contains("Paid,"), "nothing is paid before the approval is used");
        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        let hash = ledger.get_approval(&id).expect("read").expect("approval").action_hash;
        view.update_in(cx_win, |app, _w, _cx| {
            app.decide_approval(&id, ApprovalDecision::Approved);
        });
        ledger
            .authorize_and_consume(vh_core::ActionClass::Spend, hash, "shot-01", Some(&id))
            .expect("consume");
        let text = card(cx_win);
        assert!(text.starts_with("Paid, video not fetched yet."), "{text}");
        view.update_in(cx_win, |app, _w, _cx| {
            app.show_inspector(super::InspectorTab::Gates);
            app.shell.details = Some(crate::views::status_bar::Details::History);
        });
        draw(cx_win);
        let selector: &'static str = Box::leak(format!("spend-subject-{id}").into_boxed_str());
        assert!(cx_win.debug_bounds(selector).is_some(), "on the card of an approved request");
        set_state("saved");
        assert_eq!(card(cx_win), "Paid, video saved as deliverables/flow-api-shot-01.mp4.");
        std::fs::write(records.join("job-1.json"), "{").expect("damage");
        assert!(card(cx_win).contains("cannot be read"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn a_decision_that_was_not_recorded_is_reported(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let slug = view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            app.selected_slug.clone().expect("project")
        });
        let id = request_spend(&vault, &slug, "shot-01", b"take");
        let decide = |cx_win: &mut gpui::VisualTestContext, decision| {
            view.update_in(cx_win, |app, _w, _cx| {
                app.status_notice = None;
                app.decide_approval(&id, decision);
                app.status_notice.clone()
            })
        };
        assert_eq!(decide(cx_win, ApprovalDecision::Denied), None, "recorded");
        let notice = decide(cx_win, ApprovalDecision::Approved).expect("a notice");
        assert!(notice.contains("not recorded"), "{notice}");
        assert!(notice.contains("already decided"), "{notice}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn approval_card_says_why_an_edited_shot_asks_again(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, vault, tmp) = open_app(cx);
        let slug = view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            app.selected_slug.clone().expect("project")
        });
        let first = request_spend(&vault, &slug, "shot-01", b"first take");
        view.update_in(cx_win, |app, _w, _cx| {
            app.decide_approval(&first, ApprovalDecision::Approved);
        });
        let edited = request_spend(&vault, &slug, "shot-01", b"edited take");
        let other = request_spend(&vault, &slug, "shot-02", b"another shot");
        view.update_in(cx_win, |app, _w, _cx| {
            app.approvals = Ledger::open(&vault.ledger_path())
                .expect("ledger")
                .list_approvals(&slug)
                .expect("approvals");
            app.show_inspector(super::InspectorTab::Gates);
        });
        draw(cx_win);
        let shown = |cx_win: &mut gpui::VisualTestContext, id: &str| {
            let selector: &'static str = Box::leak(format!("asks-again-{id}").into_boxed_str());
            cx_win.debug_bounds(selector).is_some()
        };
        // The card in Final check, then the same request in its history section.
        for details in [None, Some(crate::views::status_bar::Details::History)] {
            view.update_in(cx_win, |app, _w, _cx| app.shell.details = details);
            draw(cx_win);
            assert!(shown(cx_win, &edited), "the edited shot explains itself");
            assert!(!shown(cx_win, &other), "a first request has nothing to explain");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn chat_rows_leave_out_the_message_the_live_turn_is_showing() {
        use crate::views::conversation::chat_rows;
        let msg = |id: &str, status| vh_ledger::MessageRecord {
            id: MessageId::parse(id).expect("id"),
            conversation_id: ConversationId::parse("conv-a").expect("conv"),
            role: vh_core::MessageRole::Assistant,
            agent_id: None,
            body: String::new(),
            thinking: Vec::new(),
            tool_steps: Vec::new(),
            changed_files: Vec::new(),
            artifact_cards: Vec::new(),
            input_tokens: 0,
            output_tokens: 0,
            duration_ms: 0,
            session_id: None,
            status,
            attachments: Vec::new(),
            created_at: String::new(),
        };
        let msgs = vec![
            msg("msg-1", vh_ledger::MessageStatus::Completed),
            msg("msg-2", vh_ledger::MessageStatus::Streaming),
            msg("msg-3", vh_ledger::MessageStatus::Streaming),
        ];
        let live = MessageId::parse("msg-2").expect("id");
        assert_eq!(chat_rows(&msgs, Some(&live)), vec![0, 2]);
        assert_eq!(chat_rows(&msgs, None), vec![0, 1, 2]);
    }

    #[gpui::test]
    fn studio_right_pane_has_direct_and_inspect(cx: &mut gpui::TestAppContext) {
        let (view, cx_win, _vault, tmp) = open_app(cx);
        view.update_in(cx_win, |app, _w, _cx| {
            app.create_new_project();
            assert_eq!(app.default_inspect_tab(), super::InspectorTab::Director);
            app.show_inspector(super::InspectorTab::Gates);
            assert!(
                app.final_check_open,
                "approvals open in the Final Check sheet"
            );
            assert_ne!(app.inspector_tab, super::InspectorTab::Gates);
            app.final_check_open = false;
        });
        draw(cx_win);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[::core::prelude::v1::test]
fn playhead_frame_ffmpeg_dies_with_parent() {
    crate::playback::parent_death::check("ffmpeg", |path| {
        let _ =
            extract_playhead_frame_png_bounded(path, None, 0, std::time::Duration::from_secs(10));
        std::thread::sleep(std::time::Duration::from_secs(10));
    });
}
