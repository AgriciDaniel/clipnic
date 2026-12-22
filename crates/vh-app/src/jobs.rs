use crate::doctor::{
    HuashuSuiteDoctorSnapshot, StudioDoctorSnapshot, collect_studio_doctor,
    probe_huashu_suite_doctor,
};
use crate::views::primitives::ChatMediaKind;
use gpui_kit::RenderImage;
use image::Frame;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc, Condvar, Mutex, OnceLock,
    atomic::{AtomicU8, AtomicUsize, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::time::{Duration, Instant, SystemTime};
use vh_codefilm::{
    DesignTokenSet, EngineDoctorReport, FFramesAdapter, HuashuMotionAdapter, PreviewRequest,
    Remotion21stAdapter, RemotionTemplateKind, RenderAdapter, ScaffoldRequest,
    StoryboardAssemblyOptions, StoryboardAssemblyResult, TwentyFirstSearchHit,
    assemble_storyboard_to_timeline, extract_style_teardown, flow_doctor, generate_contact_sheet,
    import_flow_clip, install_21st_component_scanned, load_storyboard, save_storyboard_atomic,
    search_21st_components, validate_storyboard_in_project,
};
use vh_core::{
    ArtifactHash, ClientRequestId, ConfinedPath, CriticStatus, CriticVerdict, EngineKind,
    HybridStoryboard, ProjectSlug, StoryboardValidationReport,
    VideoEngineKind,
};
use vh_edl::{export_ready_ones_and_handoff, nvenc_available, write_attributions_md};
use vh_ledger::Ledger;
use vh_media::{
    FramePreviewCache, GuardConfig, MediaDoctorReport, RawBgraFrame,
    cache::{CacheCleanupReport, studio_cache},
    doctor, extract_audio_peaks, extract_clip_filmstrip_cancelable, extract_preview_frame_png,
    extract_stitched_waveform_peaks_cancelable, guarded_trim_and_promote,
    pexels::{PexelsItem, download_pexels_to_confined, search_pexels},
    probe_duration_ms, probe_json,
};
use vh_score::{VisualQcSummary, run_visual_qc_summary};
use vh_timeline::{ProjectTimeline, TimelineHistory};
use vh_polish::{
    PolishConfig, VoiceOnlyConfig, burn_in_ass_captions,
    run_native_finish_chain, run_sync_test_script, run_voice_only_script,
    run_whisper_recheck_script,
};
use vh_herdr::{WorkerBriefSpec, WorkerLaunchOptions};
use vh_runtime::{BackgroundWorkerPool, WorkerSnapshot};
use vh_transcript::{WordStamp, transcribe_with_parakeet, write_transcript_files};
use vh_vault::{AssetRightsRecord, DesignDocEntry, DesignRepoPick, StudioVault, VaultHealthReport};

mod export;
pub use export::ExportHandle;

pub struct RecordingFailure {
    pub error: String,
    pub history: Option<TimelineHistory>,
    pub op: vh_timeline::TimelineOp,
}

pub enum BackgroundJobEvent {
    Started { label: String },
    Finished { label: String, message: String },
    TranscriptReady { slug: ProjectSlug, media_path: PathBuf, words: Vec<WordStamp>, applied_fixes: usize },
    Failed { label: String, error: String },
    FrameReady { generation: usize, slug: ProjectSlug, image: Arc<RenderImage> },
    PortraitsReady(HashMap<String, Arc<RenderImage>>),
    ContactSheetReady {
        slug: ProjectSlug,
        path: PathBuf,
        image: Arc<RenderImage>,
    },
    MediaAssetsReady {
        slug: ProjectSlug,
        sha256: ArtifactHash,
        peaks: Option<Vec<f32>>,
        prev_frame: Option<Arc<RenderImage>>,
        qa_first: Option<(PathBuf, Arc<RenderImage>)>,
        qa_last: Option<(PathBuf, Arc<RenderImage>)>,
        qa_eyes: Option<(PathBuf, Arc<RenderImage>)>,
    },
    DoctorReady(MediaDoctorReport),
    DesignCraftSynced {
        catalog: Vec<DesignRepoPick>,
        docs: Vec<DesignDocEntry>,
        summary: String,
    },
    CriticCompleted {
        slug: ProjectSlug,
        verdict: CriticVerdict,
    },
    FullDoctorReady {
        probe_gen: u64,
        studio: StudioDoctorSnapshot,
        vault_health: Option<Box<VaultHealthReport>>,
        huashu: Box<HuashuSuiteDoctorSnapshot>,
        fframes: EngineDoctorReport,
        remotion: EngineDoctorReport,
        worker_pool: BackgroundWorkerPool,
        workers: Vec<WorkerSnapshot>,
        nvenc_supported: bool,
    },
    FullDoctorFailed {
        probe_gen: u64,
    },
    Search21stReady(Vec<TwentyFirstSearchHit>),
    FilmstripReady {
        revision: u64,
        slug: ProjectSlug,
        clip_id: String,
        tiles: Vec<Arc<RenderImage>>,
    },
    MediaBinThumbReady {
        slug: ProjectSlug,
        rel_path: String,
        image: Arc<RenderImage>,
    },
    /// `work/production.json` of a project was read (None when there is no file).
    ProductionRead {
        slug: ProjectSlug,
        production: Option<Box<vh_produce::Production>>,
    },
    /// A production started through `vh-produce`, or failed to start.
    ProductionStarted {
        slug: ProjectSlug,
        result: Result<Box<vh_produce::ProductionHandle>, String>,
    },
    /// A recording dropped on the start box was copied into the project's `inputs/`.
    RecordingSaved {
        slug: ProjectSlug,
        rel_path: String,
        result: Result<(), Box<RecordingFailure>>,
    },
    RecordingCopied {
        slug: ProjectSlug,
        rel_path: String,
        duration_ms: Option<u64>,
        is_audio: bool,
    },
    /// Project scorecard evaluated off the UI thread (hashing, decode and loudness take seconds).
    ScorecardReady {
        revision: u64,
        slug: ProjectSlug,
        card: Option<Box<vh_score::Scorecard>>,
        /// The checker's verdict from `work/check.json`, read on the same worker.
        check: Option<crate::final_check::CheckVerdict>,
    },
    ExportProgress(ExportHandle, f32),
    ExportCancelled { label: String },
    ExportFinished {
        job: ExportHandle,
        slug: ProjectSlug,
        path: PathBuf,
        message: String,
    },
    StitchedWaveformReady {
        revision: u64,
        slug: ProjectSlug,
        peaks: Vec<f32>,
    },
    VisualQcReady {
        revision: u64,
        slug: ProjectSlug,
        summary: VisualQcSummary,
    },
    PexelsSearchReady(Vec<PexelsItem>),
    CacheReportReady(CacheCleanupReport),
    ChatMediaPreviewReady {
        path: PathBuf,
        image: Option<Arc<RenderImage>>,
        duration_ms: Option<u64>,
        dimensions: Option<(u32, u32)>,
    },
    ChatVideoFrameReady {
        path: PathBuf,
        timestamp_ms: u64,
        image: Arc<RenderImage>,
    },
    TranscriptionSetup {
        message: String,
        finished: bool,
    },
    StudioSkillInstalled {
        message: String,
    },
    StudioSkillInstallFailed {
        message: String,
    },
    LiveAgentAssetDetected {
        slug: ProjectSlug,
        kind: LiveAgentAssetKind,
        path: PathBuf,
        duration_ms: Option<u64>,
        preview_image: Option<Arc<RenderImage>>,
        label: String,
    },
    TimelineMediaDurationReady {
        revision: u64,
        slug: ProjectSlug,
        clip_id: String,
        is_audio: bool,
        duration_ms: u64,
    },
    ExportFailed {
        job: ExportHandle,
        slug: ProjectSlug,
        label: String,
        error: String,
    },
    DiskFallbackVideoReady {
        revision: u64,
        slug: ProjectSlug,
        videos: Vec<PathBuf>,
    },
    StoryboardLoaded {
        slug: ProjectSlug,
        generation: u64,
        storyboard: Option<HybridStoryboard>,
        validation: Option<StoryboardValidationReport>,
        error: Option<String>,
    },
    StoryboardSaved {
        slug: ProjectSlug,
        generation: u64,
        validation: Option<StoryboardValidationReport>,
        error: Option<String>,
    },
    StoryboardAssembled {
        slug: ProjectSlug,
        generation: u64,
        assembly_id: u64,
        validation: Option<StoryboardValidationReport>,
        result: Result<Box<AssembledStoryboardPayload>, String>,
    },
}

pub struct AssembledStoryboardPayload {
    pub summary: StoryboardAssemblyResult,
    pub timeline_history: Option<TimelineHistory>,
    pub timeline_mtime: Option<SystemTime>,
    pub resolved_video_clips: Vec<(String, PathBuf, f64, f64)>,
    pub resolved_overlay_images: Vec<PathBuf>,
    pub first_preview_media: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveAgentAssetKind {
    Still,
    Audio,
    Video,
    TimelineJson,
}

const WATCHER_RUN: u8 = 0;
const WATCHER_GRACEFUL_STOP: u8 = 1;
const WATCHER_IMMEDIATE_STOP: u8 = 2;

struct LiveProjectWatcherHandle {
    project_dir: PathBuf,
    stop: Arc<AtomicU8>,
}

struct FrameDecodeRequest {
    generation: usize,
    slug: ProjectSlug,
    path: PathBuf,
    ms: u64,
    max_width: u32,
    vf_extra: Option<String>,
}

struct PendingDecodeGuard(Arc<AtomicUsize>);

impl Drop for PendingDecodeGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct DecodeSlot<T> {
    pending: Option<T>,
    closed: bool,
}

type Decoder<T> = Arc<(Mutex<DecodeSlot<T>>, Condvar)>;
type SeekSlot = Decoder<FrameDecodeRequest>;
type ChatSeekSlot = Decoder<(PathBuf, u64, u32)>;

fn decoder<T>() -> Decoder<T> {
    Arc::new((
        Mutex::new(DecodeSlot {
            pending: None,
            closed: false,
        }),
        Condvar::new(),
    ))
}

fn close_decoder<T>(slot: &Decoder<T>) {
    let (lock, ready) = &**slot;
    let mut state = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.closed = true;
    state.pending = None;
    ready.notify_all();
}

fn next_decode<T>(slot: &Decoder<T>) -> Option<T> {
    let (lock, ready) = &**slot;
    let state = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ready
        .wait_while(state, |s| !s.closed && s.pending.is_none())
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .pending
        .take()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
struct FileIdentity {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    change: (u64, i64, i64),
}

type FileStamp = Option<FileIdentity>;

#[derive(Default)]
pub(crate) struct MediaStamps(HashMap<PathBuf, FileStamp>);

impl MediaStamps {
    fn get(&mut self, path: &Path) -> FileStamp {
        if let Some(stamp) = self.0.get(path) {
            return *stamp;
        }
        let stamp = file_stamp(path);
        self.0.insert(path.to_owned(), stamp);
        stamp
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static STAMP_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn file_stamp(path: &Path) -> FileStamp {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt as _;
    #[cfg(test)]
    STAMP_COUNT.set(STAMP_COUNT.get() + 1);
    let metadata = std::fs::metadata(path).ok()?;
    Some(FileIdentity {
        len: metadata.len(),
        modified: metadata.modified().ok()?,
        #[cfg(unix)]
        // Metadata-only changes intentionally rebuild both caches to avoid stale media.
        change: (metadata.ino(), metadata.ctime(), metadata.ctime_nsec()),
    })
}

type AudioCuts = Vec<(PathBuf, f64, f64)>;
type Tiles = Vec<Arc<RenderImage>>;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct Strip(PathBuf, u64, u64, FileStamp);

#[derive(Default)]
struct Filmstrips {
    target: Option<(ProjectSlug, u64)>,
    waiting: std::collections::VecDeque<Strip>,
    // Only the latest snapshot owns these tokens. A removed strip can be
    // requested again while the previous process group is being reaped.
    running: HashMap<Strip, Arc<()>>,
    recipients: HashMap<Strip, Vec<String>>,
    ready: HashMap<Strip, Tiles>,
    workers: usize,
}

impl Filmstrips {
    fn publish(&self, strip: &Strip, tx: &Sender<BackgroundJobEvent>) {
        if let (Some((slug, revision)), Some(ids), Some(tiles)) = (
            &self.target,
            self.recipients.get(strip),
            self.ready.get(strip),
        ) {
            for clip_id in ids {
                let _ = tx.send(BackgroundJobEvent::FilmstripReady {
                    slug: slug.clone(),
                    revision: *revision,
                    clip_id: clip_id.clone(),
                    tiles: tiles.clone(),
                });
            }
        }
    }
}

struct WaveRequest {
    slug: ProjectSlug,
    revision: u64,
    cuts: Arc<AudioCuts>,
    stamps: Vec<FileStamp>,
    ready: Option<Vec<f32>>,
}

#[derive(Default)]
struct Waveforms {
    latest: Option<WaveRequest>,
    running: bool,
}

pub struct JobQueue {
    strips: Arc<Mutex<Filmstrips>>,
    waves: Arc<Mutex<Waveforms>>,
    pub guard_config: GuardConfig,
    #[cfg(test)]
    worker_probe: Option<Arc<dyn Fn() + Send + Sync>>,
    exports: Vec<(ExportHandle, std::thread::JoinHandle<()>)>,
    pub frame_generation: AtomicUsize,
    tx: Sender<BackgroundJobEvent>,
    rx: Receiver<BackgroundJobEvent>,
    seek_slot: SeekSlot,
    pending_frame_decodes: Arc<AtomicUsize>,
    chat_seek_slot: ChatSeekSlot,
    live_watchers: HashMap<ProjectSlug, LiveProjectWatcherHandle>,
    cache_lock: Arc<Mutex<()>>,
    storyboard_io_lock: Arc<Mutex<()>>,
    storyboard_save_gens: Arc<Mutex<HashMap<ProjectSlug, u64>>>,
    pub active_job: Option<String>,
    pub recent_logs: Vec<String>,
}

impl Drop for JobQueue {
    fn drop(&mut self) {
        close_decoder(&self.seek_slot);
        close_decoder(&self.chat_seek_slot);
        self.clear_timeline_media();
        self.shutdown_exports();
        self.stop_all_live_watchers();
    }
}

impl JobQueue {
    fn spawn_media_job(&self, work: impl FnOnce() + Send + 'static) {
        #[cfg(test)]
        let work = {
            let probe = self.worker_probe.clone();
            move || match probe {
                Some(observe) => observe(),
                None => work(),
            }
        };
        self.spawn_media_worker(work);
    }

    pub(super) fn spawn_media_worker<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> std::thread::JoinHandle<T> {
        #[cfg(target_os = "linux")]
        let guard = self.guard_config.clone();
        std::thread::spawn(move || {
            // Linux niceness is per thread. Only this dedicated worker and
            // its descendants (including FFmpeg) inherit the adjustment.
            #[cfg(target_os = "linux")]
            {
                unsafe extern "C" {
                    fn nice(increment: std::ffi::c_int) -> std::ffi::c_int;
                }
                // If startup fails, the spawn path retries with the worker's priority.
                if guard.niceness > 0 {
                    let _ = vh_core::proc::prepare_media_launcher();
                }
                // SAFETY: nice takes a scalar and touches no Rust memory.
                unsafe { nice(guard.niceness) };
            }
            work()
        })
    }

    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let seek_slot: SeekSlot = decoder();
        let pending_frame_decodes = Arc::new(AtomicUsize::new(0));
        let chat_seek_slot: ChatSeekSlot = decoder();

        // Coalescing frame decoder backed by bounded LRU `FramePreviewCache`.
        let worker_slot = Arc::clone(&seek_slot);
        let worker_pending = Arc::clone(&pending_frame_decodes);
        let worker_tx = tx.clone();
        std::thread::spawn(move || {
            let mut cache = FramePreviewCache::new(64);
            while let Some(req) = next_decode(&worker_slot) {
                let _pending_guard = PendingDecodeGuard(Arc::clone(&worker_pending));
                let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    cache
                        .get_or_extract_filtered(
                            &req.path,
                            req.ms,
                            req.max_width,
                            req.vf_extra.as_deref(),
                        )
                        .ok()
                        .and_then(|png| decode_png_to_render_image(&png))
                }));
                if let Ok(Some(image)) = decoded {
                    let _ = worker_tx.send(BackgroundJobEvent::FrameReady {
                        generation: req.generation,
                        slug: req.slug,
                        image,
                    });
                }
            }
        });

        // Coalescing single-worker frame decoder for chat video scrubbing so rapid drag
        // updates never spawn unbounded ffmpeg processes.
        let chat_worker_slot = Arc::clone(&chat_seek_slot);
        let chat_worker_tx = tx.clone();
        std::thread::spawn(move || {
            while let Some((path, timestamp_ms, max_width)) = next_decode(&chat_worker_slot) {
                if let Ok(png) = extract_preview_frame_png(&path, timestamp_ms, max_width)
                    && let Some(image) = decode_png_to_render_image(&png)
                    && chat_worker_tx
                        .send(BackgroundJobEvent::ChatVideoFrameReady {
                            path,
                            timestamp_ms,
                            image,
                        })
                        .is_err()
                {
                    break;
                }
            }
        });

        Self {
            guard_config: GuardConfig::default(),
            #[cfg(test)]
            worker_probe: None,
            strips: Arc::default(),
            waves: Arc::default(),
            exports: Vec::new(),
            tx,
            rx,
            seek_slot,
            frame_generation: AtomicUsize::new(0),
            pending_frame_decodes,
            chat_seek_slot,
            live_watchers: HashMap::new(),
            cache_lock: Arc::default(),
            storyboard_io_lock: Arc::new(Mutex::new(())),
            storyboard_save_gens: Arc::new(Mutex::new(HashMap::new())),
            active_job: None,
            recent_logs: Vec::new(),
        }
    }

    /// Synchronizes scoped off-thread project asset watchers strictly with the currently
    /// running agent turns. When `active_projects` is empty, all watcher threads are stopped
    /// so idle CPU/disk overhead is strictly 0 Hz.
    pub fn sync_live_project_watchers(
        &mut self,
        active_projects: &[(ProjectSlug, PathBuf, SystemTime)],
    ) {
        let wanted: HashSet<ProjectSlug> = active_projects
            .iter()
            .map(|(slug, _, _)| slug.clone())
            .collect();

        self.live_watchers.retain(|slug, handle| {
            let keep = wanted.contains(slug)
                && active_projects
                    .iter()
                    .any(|(s, dir, _)| s == slug && dir == &handle.project_dir);
            if !keep {
                // Graceful stop: let watcher perform one final bounded stability flush then exit.
                handle.stop.store(WATCHER_GRACEFUL_STOP, Ordering::Release);
            }
            keep
        });

        for (slug, project_dir, run_started_at) in active_projects {
            if self.live_watchers.contains_key(slug) {
                continue;
            }
            if !project_dir.is_dir() {
                continue;
            }
            let stop = Arc::new(AtomicU8::new(WATCHER_RUN));
            self.spawn_live_project_watcher(
                slug.clone(),
                project_dir.clone(),
                *run_started_at,
                Arc::clone(&stop),
            );
            self.live_watchers.insert(
                slug.clone(),
                LiveProjectWatcherHandle {
                    project_dir: project_dir.clone(),
                    stop,
                },
            );
        }
    }

    pub fn has_live_watcher(&self, slug: &ProjectSlug) -> bool {
        self.live_watchers.contains_key(slug)
    }

    pub fn stop_all_live_watchers(&mut self) {
        for (_, handle) in self.live_watchers.drain() {
            handle.stop.store(WATCHER_IMMEDIATE_STOP, Ordering::Release);
        }
    }

    #[cfg(test)]
    pub fn live_watcher_count(&self) -> usize {
        self.live_watchers.len()
    }

    /// Probes real media duration off-thread after a clip or audio bed has been inserted
    /// immediately with a provisional duration on the UI thread.
    pub fn spawn_probe_timeline_clip_duration(
        &self,
        slug: ProjectSlug,
        revision: u64,
        clip_id: String,
        asset_path: PathBuf,
        is_audio: bool,
    ) {
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            if let Ok(dur_ms) = probe_duration_ms(&asset_path)
                && dur_ms >= 100
            {
                let _ = tx.send(BackgroundJobEvent::TimelineMediaDurationReady {
                    slug,
                    revision,
                    clip_id,
                    is_audio,
                    duration_ms: dur_ms,
                });
            }
        });
    }

    pub fn spawn_scan_disk_fallback_videos(
        &self,
        slug: ProjectSlug,
        revision: u64,
        proj_dir: PathBuf,
    ) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let videos = crate::state::scan_project_disk_fallback_videos(&proj_dir);
            let _ = tx.send(BackgroundJobEvent::DiskFallbackVideoReady {
                slug,
                revision,
                videos,
            });
        });
    }

    /// Loads `work/storyboard.json` and runs on-disk anti-slop validation off the UI thread.
    pub fn spawn_load_storyboard(
        &self,
        vault_root: PathBuf,
        slug: ProjectSlug,
        generation: u64,
    ) {
        let tx = self.tx.clone();
        let io_lock = Arc::clone(&self.storyboard_io_lock);
        std::thread::spawn(move || {
            let _guard = io_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let proj_dir = match verify_existing_project_dir_confined(&vault_root, &slug) {
                Ok(dir) => dir,
                Err(ProjectDirLookupError::NotFound) => {
                    let _ = tx.send(BackgroundJobEvent::StoryboardLoaded {
                        slug,
                        generation,
                        storyboard: None,
                        validation: None,
                        error: None,
                    });
                    return;
                }
                Err(ProjectDirLookupError::Invalid(reason)) => {
                    let _ = tx.send(BackgroundJobEvent::StoryboardLoaded {
                        slug,
                        generation,
                        storyboard: None,
                        validation: None,
                        error: Some(redact_host_paths(&reason)),
                    });
                    return;
                }
            };

            match load_storyboard(&proj_dir) {
                Ok(sb) => {
                    let validation = validate_storyboard_in_project(&proj_dir, &sb);
                    let _ = tx.send(BackgroundJobEvent::StoryboardLoaded {
                        slug,
                        generation,
                        storyboard: Some(sb),
                        validation: Some(validation),
                        error: None,
                    });
                }
                Err(vh_codefilm::CodeFilmError::Io(io_err))
                    if io_err.kind() == std::io::ErrorKind::NotFound =>
                {
                    let _ = tx.send(BackgroundJobEvent::StoryboardLoaded {
                        slug,
                        generation,
                        storyboard: None,
                        validation: None,
                        error: None,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BackgroundJobEvent::StoryboardLoaded {
                        slug,
                        generation,
                        storyboard: None,
                        validation: None,
                        error: Some(redact_host_paths(&err.to_string())),
                    });
                }
            }
        });
    }

    /// Atomically persists `work/storyboard.json` off-thread without resurrecting deleted
    /// project directories, serializing writes and coalescing superseded mutations per project.
    pub fn spawn_save_storyboard(
        &self,
        vault_root: PathBuf,
        slug: ProjectSlug,
        storyboard: HybridStoryboard,
        generation: u64,
    ) {
        {
            let mut gens = self
                .storyboard_save_gens
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            gens.insert(slug.clone(), generation);
        }
        let tx = self.tx.clone();
        let io_lock = Arc::clone(&self.storyboard_io_lock);
        let save_gens = Arc::clone(&self.storyboard_save_gens);
        std::thread::spawn(move || {
            let _guard = io_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let latest_for_slug = save_gens
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&slug)
                .copied();
            if latest_for_slug != Some(generation) {
                return;
            }
            let proj_dir = match verify_existing_project_dir_confined(&vault_root, &slug) {
                Ok(dir) => dir,
                Err(ProjectDirLookupError::NotFound) => {
                    let _ = tx.send(BackgroundJobEvent::StoryboardSaved {
                        slug,
                        generation,
                        validation: None,
                        error: Some(
                            "Project directory is missing on disk; storyboard save cancelled."
                                .to_owned(),
                        ),
                    });
                    return;
                }
                Err(ProjectDirLookupError::Invalid(reason)) => {
                    let _ = tx.send(BackgroundJobEvent::StoryboardSaved {
                        slug,
                        generation,
                        validation: None,
                        error: Some(redact_host_paths(&reason)),
                    });
                    return;
                }
            };

            match save_storyboard_atomic(&proj_dir, &storyboard) {
                Ok(_) => {
                    let validation = validate_storyboard_in_project(&proj_dir, &storyboard);
                    let _ = tx.send(BackgroundJobEvent::StoryboardSaved {
                        slug,
                        generation,
                        validation: Some(validation),
                        error: None,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BackgroundJobEvent::StoryboardSaved {
                        slug,
                        generation,
                        validation: None,
                        error: Some(redact_host_paths(&err.to_string())),
                    });
                }
            }
        });
    }

    /// Saves the latest storyboard and assembles V1/V2/SOUNDS/T1 onto `work/timeline.json`
    /// completely off the GPUI UI thread, pre-resolving clip/overlay media paths for zero
    /// UI-thread I/O on completion and guarding against panics via an RAII drop guard.
    pub fn spawn_assemble_storyboard(
        &self,
        vault_root: PathBuf,
        slug: ProjectSlug,
        storyboard: HybridStoryboard,
        generation: u64,
        assembly_id: u64,
    ) {
        let tx = self.tx.clone();
        let io_lock = Arc::clone(&self.storyboard_io_lock);
        let save_gens = Arc::clone(&self.storyboard_save_gens);
        let label = format!("Assemble Hybrid Storyboard for `{slug}`");
        self.spawn_media_job(move || {
            struct AssemblePanicGuard {
                tx: Sender<BackgroundJobEvent>,
                slug: ProjectSlug,
                generation: u64,
                assembly_id: u64,
                completed: bool,
            }
            impl Drop for AssemblePanicGuard {
                fn drop(&mut self) {
                    if !self.completed {
                        let _ = self.tx.send(BackgroundJobEvent::StoryboardAssembled {
                            slug: self.slug.clone(),
                            generation: self.generation,
                            assembly_id: self.assembly_id,
                            validation: None,
                            result: Err(
                                "Hybrid storyboard assembly interrupted unexpectedly.".to_owned(),
                            ),
                        });
                    }
                }
            }

            let mut guard = AssemblePanicGuard {
                tx: tx.clone(),
                slug: slug.clone(),
                generation,
                assembly_id,
                completed: false,
            };

            let _ = tx.send(BackgroundJobEvent::Started {
                label: label.clone(),
            });
            let _io_guard = io_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            // Abort cleanly if a newer storyboard edit for this same project already arrived.
            let latest_for_slug = save_gens
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&slug)
                .copied();
            if latest_for_slug.is_some_and(|latest| latest != generation) {
                guard.completed = true;
                let _ = tx.send(BackgroundJobEvent::StoryboardAssembled {
                    slug,
                    generation,
                    assembly_id,
                    validation: None,
                    result: Err(
                        "Storyboard changed while assembly was queued; click Assemble Timeline again."
                            .to_owned(),
                    ),
                });
                return;
            }

            let proj_dir = match verify_existing_project_dir_confined(&vault_root, &slug) {
                Ok(dir) => dir,
                Err(ProjectDirLookupError::NotFound) => {
                    guard.completed = true;
                    let _ = tx.send(BackgroundJobEvent::StoryboardAssembled {
                        slug,
                        generation,
                        assembly_id,
                        validation: None,
                        result: Err(
                            "Project directory is missing on disk; assembly cancelled.".to_owned(),
                        ),
                    });
                    return;
                }
                Err(ProjectDirLookupError::Invalid(reason)) => {
                    guard.completed = true;
                    let _ = tx.send(BackgroundJobEvent::StoryboardAssembled {
                        slug,
                        generation,
                        assembly_id,
                        validation: None,
                        result: Err(redact_host_paths(&reason)),
                    });
                    return;
                }
            };

            if let Err(err) = save_storyboard_atomic(&proj_dir, &storyboard) {
                guard.completed = true;
                let _ = tx.send(BackgroundJobEvent::StoryboardAssembled {
                    slug,
                    generation,
                    assembly_id,
                    validation: None,
                    result: Err(redact_host_paths(&err.to_string())),
                });
                return;
            }

            let validation = validate_storyboard_in_project(&proj_dir, &storyboard);
            let opts = StoryboardAssemblyOptions {
                render_out_rel: None,
                actor: "HybridDirector".to_owned(),
                ..StoryboardAssemblyOptions::default()
            };
            match assemble_storyboard_to_timeline(&proj_dir, &storyboard, &opts) {
                Ok(summary) => {
                    let (timeline_history, timeline_mtime) =
                        load_assembled_timeline_bounded(&proj_dir);
                    let resolved = timeline_history
                        .as_ref()
                        .map(|hist| resolve_assembled_media_offthread(&proj_dir, hist))
                        .unwrap_or_default();
                    guard.completed = true;
                    let _ = tx.send(BackgroundJobEvent::StoryboardAssembled {
                        slug,
                        generation,
                        assembly_id,
                        validation: Some(validation),
                        result: Ok(Box::new(AssembledStoryboardPayload {
                            summary,
                            timeline_history,
                            timeline_mtime,
                            resolved_video_clips: resolved.video_clips,
                            resolved_overlay_images: resolved.overlay_images,
                            first_preview_media: resolved.first_preview_media,
                        })),
                    });
                }
                Err(err) => {
                    guard.completed = true;
                    let _ = tx.send(BackgroundJobEvent::StoryboardAssembled {
                        slug,
                        generation,
                        assembly_id,
                        validation: Some(validation),
                        result: Err(redact_host_paths(&err.to_string())),
                    });
                }
            }
        });
    }

    pub fn has_pending_frame_decodes(&self) -> bool {
        self.pending_frame_decodes.load(Ordering::Acquire) > 0
    }

    pub fn request_frame_filtered(
        &self,
        slug: ProjectSlug,
        path: PathBuf,
        ms: u64,
        max_width: u32,
        vf_extra: Option<String>,
    ) {
        let (lock, cvar) = &*self.seek_slot;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.pending.is_none() {
            self.pending_frame_decodes.fetch_add(1, Ordering::Release);
        }
        guard.pending = Some(FrameDecodeRequest {
            generation: self.frame_generation.fetch_add(1, Ordering::Relaxed) + 1,
            slug,
            path,
            ms,
            max_width: max_width.clamp(320, 1920),
            vf_extra,
        });
        cvar.notify_one();
    }

    pub fn spawn_load_portraits(&self, vault: StudioVault) {
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            let thumbs_dir = vault.root().join("AI Team").join("Portraits").join("thumbs");
            let fallback_dir = vault.root().join("AI Team").join("Portraits");
            let source_dir = if thumbs_dir.is_dir() {
                thumbs_dir
            } else {
                fallback_dir
            };
            let mut map = HashMap::new();
            if let Ok(entries) = std::fs::read_dir(&source_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file()
                        && path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                        && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                        && let Ok(bytes) = std::fs::read(&path)
                        && let Some(img) = decode_png_to_render_image(&bytes)
                    {
                        map.insert(stem.to_ascii_lowercase(), img);
                    }
                }
            }
            if !map.is_empty() {
                let _ = tx.send(BackgroundJobEvent::PortraitsReady(map));
            }
        });
    }

    pub fn spawn_load_media_assets(
        &self,
        slug: ProjectSlug,
        sha256: ArtifactHash,
        media_path: PathBuf,
        prev_path: Option<PathBuf>,
        checks_dir: PathBuf,
        playhead_ms: u64,
    ) {
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            let peaks = extract_audio_peaks(&media_path, 72).ok();
            let prev_frame = prev_path.and_then(|p| {
                extract_preview_frame_png(&p, playhead_ms, 960)
                    .ok()
                    .and_then(|b| decode_png_to_render_image(&b))
            });
            let qa_first = find_qa_png(&checks_dir, "-first.png");
            let qa_last = find_qa_png(&checks_dir, "-last.png");
            let qa_eyes = find_qa_png(&checks_dir, "-eyes-strip.png")
                .or_else(|| find_qa_png(&checks_dir, "-sheet.png"));
            let _ = tx.send(BackgroundJobEvent::MediaAssetsReady {
                slug,
                sha256,
                peaks,
                prev_frame,
                qa_first,
                qa_last,
                qa_eyes,
            });
        });
    }

    pub fn spawn_contact_sheet(&self, vault: StudioVault, slug: ProjectSlug, media_path: PathBuf) {
        let tx = self.tx.clone();
        let label = format!("Generate 3x2 contact sheet for `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let checks_dir = vault.project_dir(&slug).join("deliverables").join("checks");
            let _ = std::fs::create_dir_all(&checks_dir);
            let fname = format!(
                "contact-{}-sheet.png",
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            );
            let res = ConfinedPath::new(&checks_dir, Path::new(&fname))
                .map_err(vh_codefilm::CodeFilmError::Core)
                .and_then(|dest| generate_contact_sheet(&media_path, &dest, 3, 2));
            match res {
                Ok(cs) => {
                    if let Ok(bytes) = std::fs::read(&cs.image_path)
                        && let Some(img) = decode_png_to_render_image(&bytes)
                    {
                        let _ = tx.send(BackgroundJobEvent::ContactSheetReady {
                            slug: slug.clone(),
                            path: cs.image_path.clone(),
                            image: img,
                        });
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!(
                            "Saved {}",
                            project_relative_display(&vault.project_dir(&slug), &cs.image_path)
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_scaffold_engine(
        &self,
        vault: StudioVault,
        slug: ProjectSlug,
        engine: VideoEngineKind,
        title: String,
    ) {
        let tx = self.tx.clone();
        let label = engine_scaffold_label(engine, &slug);
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let ulid_full = ulid::Ulid::new().to_string();
            let comp_id = ulid_full
                .get(20..)
                .unwrap_or(&ulid_full)
                .to_ascii_lowercase();
            let req = ScaffoldRequest {
                project_root: vault.project_dir(&slug),
                composition_id: comp_id,
                title,
                subtitle: "Clipnic studio scene".to_owned(),
                width: 1920,
                height: 1080,
                fps: 30,
                duration_secs: 8.0,
                tokens: DesignTokenSet::default(),
            };
            match scaffold_engine_workspace(engine, &req) {
                Ok((_dir, summary)) => {
                    if let Ok(mut ledger) = Ledger::open(&vault.ledger_path()) {
                        let _ =
                            ledger.record_render_job(&slug, engine, "scaffolded", None, None, None);
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: summary,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn poll_events(&mut self, current_export: Option<&ExportHandle>) -> Vec<BackgroundJobEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            // Reject stale runs before updating the activity log or forwarding to Studio.
            if let BackgroundJobEvent::ExportFinished { job, .. }
            | BackgroundJobEvent::ExportFailed { job, .. }
            | BackgroundJobEvent::ExportProgress(job, _) = &ev
                && !current_export.is_some_and(|current| current.same_job(job))
            {
                continue;
            }
            match &ev {
                BackgroundJobEvent::Started { label } => {
                    self.active_job = Some(label.clone());
                    self.recent_logs.insert(0, format!("[running] {label}"));
                }
                BackgroundJobEvent::Finished { label, message } => {
                    self.active_job = None;
                    let safe_msg = redact_host_paths(message);
                    self.recent_logs
                        .insert(0, format!("[done] {label}: {safe_msg}"));
                }
                BackgroundJobEvent::TranscriptReady { applied_fixes, .. } => {
                    self.active_job = None;
                    self.recent_logs.insert(
                        0,
                        format!("[done] Parakeet captions ({applied_fixes} mishears fixed)"),
                    );
                }
                BackgroundJobEvent::Failed { label, error }
                | BackgroundJobEvent::ExportFailed { label, error, .. } => {
                    self.active_job = None;
                    self.recent_logs.insert(0, format!("[failed] {label}: {error}"));
                }
                BackgroundJobEvent::FrameReady { .. }
                | BackgroundJobEvent::PortraitsReady(_)
                | BackgroundJobEvent::ContactSheetReady { .. }
                | BackgroundJobEvent::MediaAssetsReady { .. }
                | BackgroundJobEvent::DoctorReady(_)
                | BackgroundJobEvent::FullDoctorReady { .. }
                | BackgroundJobEvent::FullDoctorFailed { .. }
                | BackgroundJobEvent::FilmstripReady { .. }
                | BackgroundJobEvent::MediaBinThumbReady { .. }
                | BackgroundJobEvent::ScorecardReady { .. }
                | BackgroundJobEvent::RecordingCopied { .. }
                | BackgroundJobEvent::RecordingSaved { .. }
                | BackgroundJobEvent::ProductionRead { .. }
                | BackgroundJobEvent::ProductionStarted { .. }
                | BackgroundJobEvent::StitchedWaveformReady { .. }
                | BackgroundJobEvent::ChatMediaPreviewReady { .. }
                | BackgroundJobEvent::ChatVideoFrameReady { .. }
                | BackgroundJobEvent::LiveAgentAssetDetected { .. }
                | BackgroundJobEvent::TimelineMediaDurationReady { .. }
                | BackgroundJobEvent::DiskFallbackVideoReady { .. }
                | BackgroundJobEvent::ExportProgress(..) => {}
                BackgroundJobEvent::VisualQcReady { slug, summary, .. } => {
                    self.active_job = None;
                    self.recent_logs.insert(
                        0,
                        format!(
                            "[done] Visual QC `{slug}`: {} black, {} frozen, VFR={}",
                            summary.black_frame_count, summary.frozen_frame_count, summary.is_vfr
                        ),
                    );
                }
                BackgroundJobEvent::PexelsSearchReady(items) => {
                    self.active_job = None;
                    self.recent_logs.insert(
                        0,
                        format!("[done] Pexels search ({} result(s))", items.len()),
                    );
                }
                BackgroundJobEvent::CacheReportReady(rep) => {
                    self.active_job = None;
                    self.recent_logs.insert(
                        0,
                        format!(
                            "[done] Cache {}: {:.1} MB total, {:.1} MB {}",
                            if rep.dry_run { "inspect" } else { "prune" },
                            rep.total_bytes as f64 / 1_048_576.0,
                            rep.reclaimed_bytes as f64 / 1_048_576.0,
                            if rep.dry_run { "reclaimable" } else { "quarantined" }
                        ),
                    );
                }
                BackgroundJobEvent::ExportCancelled { label } => {
                    if self.active_job.as_ref() == Some(label) {
                        self.active_job = None;
                    }
                    self.recent_logs.insert(0, format!("[cancelled] {label}"));
                }
                BackgroundJobEvent::ExportFinished { message, .. } => {
                    self.active_job = None;
                    self.recent_logs
                        .insert(0, format!("[done] Export: {message}"));
                }
                BackgroundJobEvent::TranscriptionSetup { message, .. } => {
                    self.recent_logs.insert(0, message.clone());
                }
                BackgroundJobEvent::StudioSkillInstalled { message } => {
                    self.active_job = None;
                    self.recent_logs
                        .insert(0, format!("[done] Studio Skill: {message}"));
                }
                BackgroundJobEvent::StudioSkillInstallFailed { message } => {
                    self.active_job = None;
                    self.recent_logs
                        .insert(0, format!("[failed] Studio Skill: {message}"));
                }
                BackgroundJobEvent::Search21stReady(hits) => {
                    self.active_job = None;
                    self.recent_logs
                        .insert(0, format!("[done] 21st.dev search ({} result(s))", hits.len()));
                }
                BackgroundJobEvent::DesignCraftSynced { summary, .. } => {
                    self.active_job = None;
                    self.recent_logs.insert(0, format!("[done] {summary}"));
                }
                BackgroundJobEvent::CriticCompleted { slug, verdict } => {
                    self.active_job = None;
                    self.recent_logs.insert(
                        0,
                        format!(
                            "[done] Blind critic on `{slug}`: {}",
                            verdict.status.as_str()
                        ),
                    );
                }
                BackgroundJobEvent::StoryboardLoaded { error, .. } => {
                    if let Some(err) = error {
                        self.recent_logs
                            .insert(0, format!("[failed] Storyboard load: {err}"));
                    }
                }
                BackgroundJobEvent::StoryboardSaved { error, .. } => {
                    if let Some(err) = error {
                        self.recent_logs
                            .insert(0, format!("[failed] Storyboard save: {err}"));
                    }
                }
                BackgroundJobEvent::StoryboardAssembled { slug, result, .. } => {
                    self.active_job = None;
                    match result {
                        Ok(payload) => {
                            self.recent_logs.insert(
                                0,
                                format!(
                                    "[done] Hybrid assembly `{slug}`: {} V1, {} V2, {} SFX, {} T1 (rev {})",
                                    payload.summary.v1_clip_count,
                                    payload.summary.v2_overlay_count,
                                    payload.summary.sounds_clip_count,
                                    payload.summary.caption_count,
                                    payload.summary.timeline_revision
                                ),
                            );
                        }
                        Err(err) => {
                            self.recent_logs
                                .insert(0, format!("[failed] Hybrid assembly `{slug}`: {err}"));
                        }
                    }
                }
            }
            self.recent_logs.truncate(24);
            out.push(ev);
        }
        out
    }

    pub fn record_external_task_event(
        &mut self,
        task_id: &str,
        status: &str,
        step: &str,
        degraded: bool,
    ) {
        let norm = status.trim().to_ascii_lowercase();
        let degraded_tag = if degraded { " [degraded]" } else { "" };
        let line = format!("[task:{norm}] {task_id} ({step}){degraded_tag}");
        self.recent_logs.insert(0, line);
        self.recent_logs.truncate(24);
        match norm.as_str() {
            "working" | "input_required" | "running" => {
                self.active_job = Some(format!("Task {task_id}: {step}{degraded_tag}"));
            }
            "completed" | "failed" | "cancelled" | "done" => {
                self.active_job = None;
            }
            _ => {}
        }
    }

    pub fn spawn_polish(&self, vault: StudioVault, slug: ProjectSlug, src: PathBuf) {
        let tx = self.tx.clone();
        let label = format!("Polish `{slug}` (-14 LUFS + QA strips)");
        self.spawn_media_worker(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let deliv_dir = vault.project_dir(&slug).join("deliverables");
            let stem = format!(
                "polished-{}",
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            );
            let cfg = PolishConfig::default();
            match run_native_finish_chain(&src, &deliv_dir, &stem, &cfg) {
                Ok(res) => {
                    if let Ok(mut ledger) = Ledger::open(&vault.ledger_path()) {
                        let probe = probe_json(&res.clean_mp4).unwrap_or_else(|_| "{}".to_owned());
                        let _ = ledger.record_promoted_artifact(
                            &slug,
                            res.sha256,
                            &format!("deliverables/{stem}.clean.mp4"),
                            "polished-master",
                            &probe,
                            "Echo (Audio Engineer)",
                            &ClientRequestId::generate(),
                        );
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!(
                            "{stem}.clean.mp4 ({}, sha256:{})",
                            res.measured_lufs.map_or_else(
                                || "loudness unmeasured".to_owned(),
                                |value| format!("{value:.1} LUFS"),
                            ),
                            res.sha256.short_hex()
                        ),
                    });
                }
                Err(e) => {
                    let _ = vh_polish::cleanup_stale_staging_files(&deliv_dir);
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_parakeet(&self, vault: StudioVault, slug: ProjectSlug, media_path: PathBuf) {
        let tx = self.tx.clone();
        let label = format!("Parakeet GPU transcript for `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            match transcribe_with_parakeet(&media_path) {
                Ok(doc) => {
                    let work_dir = vault.project_dir(&slug).join("work");
                    // One writer for every transcript file, including `transcript.words.json`
                    // that the CLI, MCP and rough-cut commands read.
                    if let Err(e) = write_transcript_files(&work_dir, &doc) {
                        let _ = tx.send(BackgroundJobEvent::Failed {
                            label,
                            error: redact_host_paths(&e.to_string()),
                        });
                        return;
                    }
                    let _ = tx.send(BackgroundJobEvent::TranscriptReady {
                        slug, media_path, words: doc.words,
                        applied_fixes: doc.applied_fixes,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_import_video(&self, vault: StudioVault, slug: ProjectSlug) {
        let tx = self.tx.clone();
        // guarded_trim_and_promote runs FFmpeg through nice itself.
        let guard = self.guard_config.clone();
        let label = String::from("Import video via native picker");
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let Some(src) = pick_video_file_dialog() else {
                let _ = tx.send(BackgroundJobEvent::Finished {
                    label,
                    message: String::from("Import cancelled"),
                });
                return;
            };
            let deliv_dir = vault.project_dir(&slug).join("deliverables");
            let fname = format!(
                "import-{}.mp4",
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            );
            let res = ConfinedPath::new(&deliv_dir, Path::new(&fname))
                .map_err(vh_media::MediaError::Core)
                .and_then(|dest| guarded_trim_and_promote(&src, &dest, 0.0, None, &guard));
            match res {
                Ok((sha, probe)) => {
                    if let Ok(mut ledger) = Ledger::open(&vault.ledger_path()) {
                        let _ = ledger.record_promoted_artifact(
                            &slug,
                            sha,
                            &format!("deliverables/{fname}"),
                            "imported-source",
                            &probe,
                            "Rune (Media Engineer)",
                            &ClientRequestId::generate(),
                        );
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!("Imported {fname} (sha256:{})", sha.short_hex()),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_deliver(
        &self,
        vault: StudioVault,
        slug: ProjectSlug,
        title: String,
        mp4s: Vec<(PathBuf, ArtifactHash)>,
    ) {
        let tx = self.tx.clone();
        let label = format!("Export ready ones/ + HANDOFF.md for `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let proj_dir = vault.project_dir(&slug);
            match export_ready_ones_and_handoff(
                &proj_dir,
                &title,
                &mp4s,
                "Exported via Clipnic. WAVs and intermediates preserved in project folder.",
                |copy| vh_produce::verify::measure_loudness(copy).0,
            ) {
                Ok(sum) => {
                    let mut message = format!(
                        "{} MP4s exported to ready ones/ + HANDOFF.md",
                        sum.delivered_mp4s.len()
                    );
                    if sum.has_unmeasured {
                        message.push_str(". Loudness was unmeasured.");
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished { label, message });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_voice_only_polish(&self, src: PathBuf) {
        let tx = self.tx.clone();
        let label = String::from("Voice-only polish (polish.sh voice)");
        self.spawn_media_worker(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            match run_voice_only_script(&src, &VoiceOnlyConfig::default()) {
                Ok(out) => {
                    let summary = out
                        .lines()
                        .last()
                        .map_or_else(|| "Voice-only polish finished".to_owned(), str::to_owned);
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: redact_host_paths(&summary),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_sync_test(&self, src: PathBuf, t0_sec: f64) {
        let tx = self.tx.clone();
        let label = format!("Lip-sync offset grid @ {t0_sec:.1}s");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            match run_sync_test_script(&src, Some(t0_sec), None) {
                Ok(out) => {
                    let summary = out
                        .lines()
                        .last()
                        .map_or_else(|| "Lip-sync test clips rendered".to_owned(), str::to_owned);
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: redact_host_paths(&summary),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_whisper_recheck(&self, src: PathBuf, start_sec: f64) {
        let tx = self.tx.clone();
        let label = format!("Whisper phrase recheck @ {start_sec:.1}s");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            match run_whisper_recheck_script(&src, start_sec, 6.0) {
                Ok(out) => {
                    let line = out
                        .lines()
                        .rfind(|l| !l.trim().is_empty())
                        .map_or_else(|| "Recheck finished".to_owned(), str::to_owned);
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: redact_host_paths(&line),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_burn_in_captions(
        &self,
        vault: StudioVault,
        slug: ProjectSlug,
        src: PathBuf,
        ass_path: PathBuf,
    ) {
        let tx = self.tx.clone();
        let label = format!("Burn .ass captions for `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let deliv_dir = vault.project_dir(&slug).join("deliverables");
            let fname = format!(
                "captioned-{}.mp4",
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            );
            let res = ConfinedPath::new(&deliv_dir, Path::new(&fname))
                .map_err(vh_polish::PolishError::Core)
                .and_then(|dest| {
                    let _lock = vh_transcript::lock_transcript_parent(&ass_path)?;
                    let sha = burn_in_ass_captions(&src, &ass_path, &dest)?;
                    Ok((sha, dest.as_path().to_path_buf()))
                });
            match res {
                Ok((sha, out_mp4)) => {
                    if let Ok(mut ledger) = Ledger::open(&vault.ledger_path()) {
                        let probe = probe_json(&out_mp4).unwrap_or_else(|_| "{}".to_owned());
                        let _ = ledger.record_promoted_artifact(
                            &slug,
                            sha,
                            &format!("deliverables/{fname}"),
                            "captioned-master",
                            &probe,
                            "Lumen (Captions)",
                            &ClientRequestId::generate(),
                        );
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!("Promoted {fname} (sha256:{})", sha.short_hex()),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_scaffold_saas_motion(
        &self,
        vault: StudioVault,
        slug: ProjectSlug,
        title: String,
    ) {
        let tx = self.tx.clone();
        let label = format!("Scaffold SaaS Motion System for `{slug}`");
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let comp_id = ulid::Ulid::new().to_string()[20..].to_ascii_lowercase();
            let req = ScaffoldRequest {
                project_root: vault.project_dir(&slug),
                composition_id: comp_id,
                title,
                subtitle: "Clipnic SaaS Motion System".to_owned(),
                width: 1920,
                height: 1080,
                fps: 30,
                duration_secs: 10.0,
                tokens: DesignTokenSet::default(),
            };
            match Remotion21stAdapter
                .scaffold_with_template(&req, RemotionTemplateKind::SaasMotionSystem)
            {
                Ok(dir) => {
                    if let Ok(mut ledger) = Ledger::open(&vault.ledger_path()) {
                        let _ = ledger.record_render_job(
                            &slug,
                            VideoEngineKind::Remotion21st,
                            "scaffolded-saas-motion",
                            None,
                            None,
                            None,
                        );
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!(
                            "SaaS Motion System ready at {}",
                            project_relative_display(&vault.project_dir(&slug), &dir)
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_style_teardown(&self, vault: StudioVault, slug: ProjectSlug, src: PathBuf) {
        let tx = self.tx.clone();
        let label = format!("Style teardown on `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let out_dir = vault.project_dir(&slug).join("reviews").join("teardown");
            match extract_style_teardown(&src, &out_dir) {
                Ok(rep) => {
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!(
                            "{}x{} @ {:.1}fps, {} cuts, {} sample frames in reviews/teardown/",
                            rep.width,
                            rep.height,
                            rep.fps,
                            rep.scene_cut_times_sec.len(),
                            rep.sample_frames.len()
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_sync_design_brain(&self, vault: StudioVault, upstream_dir: PathBuf) {
        let tx = self.tx.clone();
        let label = String::from("Sync Design Craft Brain from upstream");
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            match vault.sync_design_craft_from(&upstream_dir) {
                Ok(rep) => {
                    let catalog = vault.load_design_catalog().unwrap_or_default();
                    let docs = vault.load_design_docs().unwrap_or_default();
                    let summary = format!(
                        "Synced {} files and {} Design Minds from {}",
                        rep.copied_files,
                        rep.minds_copied,
                        rep.source_root.display()
                    );
                    let _ = tx.send(BackgroundJobEvent::DesignCraftSynced {
                        catalog,
                        docs,
                        summary,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_automated_blind_critic(
        &self,
        vault: StudioVault,
        slug: ProjectSlug,
        media_path: PathBuf,
        artifact_sha: Option<ArtifactHash>,
    ) {
        let tx = self.tx.clone();
        let label = format!("Lens automated blind critic on `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let checks_dir = vault.project_dir(&slug).join("deliverables").join("checks");
            let _ = std::fs::create_dir_all(&checks_dir);
            let fname = format!(
                "critic-{}-sheet.png",
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            );
            let cs_res = ConfinedPath::new(&checks_dir, Path::new(&fname))
                .map_err(vh_codefilm::CodeFilmError::Core)
                .and_then(|dest| generate_contact_sheet(&media_path, &dest, 3, 2));

            let Ok(cs) = cs_res else {
                let err = cs_res
                    .err()
                    .map_or_else(|| "contact sheet failed".to_owned(), |e| redact_host_paths(&e.to_string()));
                let _ = tx.send(BackgroundJobEvent::Failed { label, error: err });
                return;
            };

            if let Ok(bytes) = std::fs::read(&cs.image_path)
                && let Some(img) = decode_png_to_render_image(&bytes)
            {
                let _ = tx.send(BackgroundJobEvent::ContactSheetReady {
                    slug: slug.clone(),
                    path: cs.image_path.clone(),
                    image: img,
                });
            }

            // Evaluate measurable frame, resolution, duration, and audio loudness gates cleanly
            // against SLOP-BANLIST.md & Clipnic quality standards.
            let mut slop_flags = Vec::new();
            let mut findings = Vec::new();

            if let Ok(raw_probe) = probe_json(&media_path)
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_probe)
            {
                let dur = val
                    .pointer("/format/duration")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let vstream = val
                    .get("streams")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|arr| {
                        arr.iter().find(|s| {
                            s.get("codec_type").and_then(serde_json::Value::as_str) == Some("video")
                        })
                    });
                let w = vstream
                    .and_then(|s| s.get("width"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                let h = vstream
                    .and_then(|s| s.get("height"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                if w < 1280 || h < 720 {
                    slop_flags.push(format!("Low resolution render ({w}x{h} < 720p)"));
                } else {
                    findings.push(format!("Resolution gate clean: {w}x{h}"));
                }
                if dur < 0.8 {
                    slop_flags.push(format!("Suspiciously short clip ({dur:.2}s)"));
                } else {
                    findings.push(format!("Runtime verified: {dur:.2}s across 3x2 contact sheet"));
                }
            }

            match vh_polish::measure_stereo_lufs(&media_path) {
                Ok(lufs) => {
                    if (-16.5..=-11.5).contains(&lufs) {
                        findings.push(format!("Stereo loudness within window: {lufs:.1} LUFS"));
                    } else {
                        slop_flags.push(format!(
                            "Loudness out of YouTube window ({lufs:.1} LUFS vs -14.0 target)"
                        ));
                    }
                }
                Err(_) => {
                    findings.push("No stereo audio stream measured (visual-only clip)".to_owned());
                }
            }

            let status = if slop_flags.is_empty() {
                CriticStatus::Ship
            } else {
                CriticStatus::Revise
            };
            let verdict = CriticVerdict {
                reviewer_role: "Lens (Visual Design Critic)".to_owned(),
                status,
                slop_flags,
                findings,
                contact_sheet_path: Some(cs.image_path.to_string_lossy().into_owned()),
                evaluated_at: jiff::Timestamp::now().to_string(),
            };

            if let Ok(mut ledger) = Ledger::open(&vault.ledger_path()) {
                let _ = ledger.record_critic_verdict(&slug, artifact_sha, &verdict);
            }
            let _ = tx.send(BackgroundJobEvent::CriticCompleted { slug, verdict });
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_full_doctor(
        &self,
        probe_gen: u64,
        vault: StudioVault,
        guard_cfg: GuardConfig,
        design_repo_count: usize,
    ) {
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            struct DoctorPanicGuard {
                tx: Sender<BackgroundJobEvent>,
                probe_gen: u64,
                completed: bool,
            }
            impl Drop for DoctorPanicGuard {
                fn drop(&mut self) {
                    if !self.completed {
                        let _ = self.tx.send(BackgroundJobEvent::FullDoctorFailed {
                            probe_gen: self.probe_gen,
                        });
                    }
                }
            }

            let mut guard = DoctorPanicGuard {
                tx: tx.clone(),
                probe_gen,
                completed: false,
            };

            let (media, fframes, remotion, worker_pool, flow, huashu, nvenc_supported) =
                std::thread::scope(|scope| {
                    let t_media = scope.spawn(|| doctor(&guard_cfg));
                    let t_fframes = scope.spawn(|| {
                        FFramesAdapter::default()
                            .preflight()
                            .unwrap_or_else(|_| EngineDoctorReport {
                                engine: VideoEngineKind::FFrames,
                                ready: false,
                                backend_label: "fframes".to_owned(),
                                licence_notice: "MIT".to_owned(),
                                notes: Vec::new(),
                            })
                    });
                    let t_remotion = scope.spawn(|| {
                        Remotion21stAdapter
                            .preflight()
                            .unwrap_or_else(|_| EngineDoctorReport {
                                engine: VideoEngineKind::Remotion21st,
                                ready: false,
                                backend_label: "Remotion v4 + 21st.dev".to_owned(),
                                licence_notice: "https://www.remotion.dev/license".to_owned(),
                                notes: Vec::new(),
                            })
                    });
                    let t_pool = scope.spawn(BackgroundWorkerPool::detect);
                    let vault_root_for_flow = vault.root().to_path_buf();
                    let t_flow = scope.spawn(move || flow_doctor(&vault_root_for_flow));
                    let t_huashu = scope.spawn(probe_huashu_suite_doctor);
                    let t_nvenc = scope.spawn(nvenc_available);

                    let media = t_media.join().unwrap_or_else(|_| MediaDoctorReport {
                        ffmpeg_ok: false,
                        ffprobe_ok: false,
                        ffmpeg_version: "probe interrupted".to_owned(),
                        telemetry: vh_media::guard_telemetry(&guard_cfg),
                    });
                    let fframes = t_fframes.join().unwrap_or_else(|_| EngineDoctorReport {
                        engine: VideoEngineKind::FFrames,
                        ready: false,
                        backend_label: "fframes".to_owned(),
                        licence_notice: "MIT".to_owned(),
                        notes: Vec::new(),
                    });
                    let remotion = t_remotion.join().unwrap_or_else(|_| EngineDoctorReport {
                        engine: VideoEngineKind::Remotion21st,
                        ready: false,
                        backend_label: "Remotion v4 + 21st.dev".to_owned(),
                        licence_notice: "https://www.remotion.dev/license".to_owned(),
                        notes: Vec::new(),
                    });
                    let worker_pool = t_pool.join().unwrap_or_else(|_| BackgroundWorkerPool::detect());
                    let flow = t_flow.join().unwrap_or_else(|_| vh_codefilm::FlowDoctorReport {
                        offline_scripts_ready: false,
                        gemini_api_key_present: false,
                        browser_automation_disabled: true,
                        notes: Vec::new(),
                    });
                    let huashu = t_huashu.join().unwrap_or_default();
                    let nvenc_supported = t_nvenc.join().unwrap_or(false);
                    (media, fframes, remotion, worker_pool, flow, huashu, nvenc_supported)
                });

            let vault_health = vault.brain_health().ok();
            let herdr = worker_pool.detection();
            let studio = collect_studio_doctor(
                &vault,
                &media,
                &fframes,
                &remotion,
                vault_health.as_ref(),
                design_repo_count,
                &herdr,
                &flow,
                &huashu,
            );
            let workers = worker_pool.poll_workers();
            let _ = tx.send(BackgroundJobEvent::DoctorReady(media));
            let _ = tx.send(BackgroundJobEvent::FullDoctorReady {
                probe_gen,
                studio,
                vault_health: vault_health.map(Box::new),
                huashu: Box::new(huashu),
                fframes,
                remotion,
                worker_pool,
                workers,
                nvenc_supported,
            });
            guard.completed = true;
        });
    }

    pub fn spawn_search_21st(&self, query: String) {
        let tx = self.tx.clone();
        let label = format!("Search 21st.dev for '{query}'");
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            match search_21st_components(&query) {
                Ok(hits) => {
                    let _ = tx.send(BackgroundJobEvent::Search21stReady(hits));
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_install_21st(
        &self,
        vault: StudioVault,
        slug: ProjectSlug,
        component_ref: String,
    ) {
        let tx = self.tx.clone();
        let label = format!("Install 21st component '{component_ref}' (CaMeL scan)");
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let sandboxes = vault.project_dir(&slug).join("sandboxes");
            let mut target_sandbox = find_latest_sandbox(&sandboxes, "remotion-");
            if target_sandbox.is_none() {
                let req = ScaffoldRequest {
                    project_root: vault.project_dir(&slug),
                    composition_id: ulid::Ulid::new().to_string()[20..].to_ascii_lowercase(),
                    title: slug.to_string(),
                    subtitle: "21st.dev Remotion scene".to_owned(),
                    width: 1920,
                    height: 1080,
                    fps: 30,
                    duration_secs: 8.0,
                    tokens: DesignTokenSet::default(),
                };
                target_sandbox = Remotion21stAdapter
                    .scaffold_with_template(&req, RemotionTemplateKind::Minimal21st)
                    .ok();
            }
            let Some(sandbox_dir) = target_sandbox else {
                let _ = tx.send(BackgroundJobEvent::Failed {
                    label,
                    error: "Could not locate or scaffold a Remotion sandbox".to_owned(),
                });
                return;
            };
            match install_21st_component_scanned(&component_ref, &sandbox_dir) {
                Ok(report) => {
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!(
                            "Installed `{component_ref}` into {} (CaMeL clean: {} file(s) scanned)",
                            project_relative_display(&vault.project_dir(&slug), &sandbox_dir),
                            report.files_scanned
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_smoke_render_sandbox(&self, vault: StudioVault, slug: ProjectSlug) {
        let tx = self.tx.clone();
        let label = format!("Smoke render latest sandbox for `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let sandboxes = vault.project_dir(&slug).join("sandboxes");
            let sandbox_dir = find_latest_sandbox(&sandboxes, "remotion-")
                .or_else(|| find_latest_sandbox(&sandboxes, "fframes-"));
            let Some(sandbox_dir) = sandbox_dir else {
                let _ = tx.send(BackgroundJobEvent::Failed {
                    label,
                    error: "No Remotion or FFrames sandbox scaffolded yet for this film".to_owned(),
                });
                return;
            };
            let is_fframes = sandbox_dir
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("fframes-"));
            let checks_dir = vault.project_dir(&slug).join("deliverables").join("checks");
            let _ = std::fs::create_dir_all(&checks_dir);
            let fname = format!(
                "smoke-{}-sheet.png",
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            );
            let res = ConfinedPath::new(&checks_dir, Path::new(&fname))
                .map_err(vh_codefilm::CodeFilmError::Core)
                .and_then(|dest| {
                    let req = PreviewRequest {
                        sandbox_dir: sandbox_dir.clone(),
                        contact_sheet_dest: dest,
                    };
                    if is_fframes {
                        FFramesAdapter::default().render_preview_stills(&req)
                    } else {
                        Remotion21stAdapter.render_preview_stills(&req)
                    }
                });
            match res {
                Ok(cs) => {
                    if let Ok(bytes) = std::fs::read(&cs.image_path)
                        && let Some(img) = decode_png_to_render_image(&bytes)
                    {
                        let _ = tx.send(BackgroundJobEvent::ContactSheetReady {
                            slug: slug.clone(),
                            path: cs.image_path.clone(),
                            image: img,
                        });
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!(
                            "Smoke render contact sheet saved: {}",
                            project_relative_display(&vault.project_dir(&slug), &cs.image_path)
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_import_flow_clip(&self, vault: StudioVault, slug: ProjectSlug) {
        let tx = self.tx.clone();
        let label = format!("Import Google Flow clip into `{slug}`");
        self.spawn_media_worker(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let Some(src) = pick_video_file_dialog() else {
                let _ = tx.send(BackgroundJobEvent::Finished {
                    label,
                    message: String::from("Flow clip import cancelled"),
                });
                return;
            };
            let deliv_dir = vault.project_dir(&slug).join("deliverables");
            let _ = std::fs::create_dir_all(&deliv_dir);
            let fname = format!(
                "flow-{}.mp4",
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            );
            let res = ConfinedPath::new(&deliv_dir, Path::new(&fname))
                .map_err(vh_codefilm::CodeFilmError::Core)
                .and_then(|dest| import_flow_clip(&src, &dest));
            match res {
                Ok((sha, probe)) => {
                    if let Ok(mut ledger) = Ledger::open(&vault.ledger_path()) {
                        let _ = ledger.record_promoted_artifact(
                            &slug,
                            sha,
                            &format!("deliverables/{fname}"),
                            "google-flow-clip",
                            &probe,
                            "Aster (Generation Director)",
                            &ClientRequestId::generate(),
                        );
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!("Imported Flow clip {fname} (sha256:{})", sha.short_hex()),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_delegate_background_worker(
        &self,
        vault: StudioVault,
        slug: ProjectSlug,
        pool: Option<BackgroundWorkerPool>,
        engine: EngineKind,
        agent_slug: String,
        role_label: String,
        agent_md_path: PathBuf,
        skill_uris: Vec<String>,
        prompt: String,
        link: vh_runtime::protocol::LinkedWorker,
    ) {
        let tx = self.tx.clone();
        let label = format!("Delegate `{role_label}` to background specialist worker");
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let pool = pool.unwrap_or_else(BackgroundWorkerPool::detect);
            if !is_safe_agent_slug(&agent_slug) {
                let _ = tx.send(BackgroundJobEvent::Failed {
                    label,
                    error: format!("Refused unsafe specialist slug '{agent_slug}'"),
                });
                return;
            }
            let workdir = match ensure_confined_project_subdir(vault.root(), &slug, &[]) {
                Ok(dir) => dir,
                Err(err) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&err),
                    });
                    return;
                }
            };
            if let Err(err) =
                ensure_confined_project_subdir(vault.root(), &slug, &["work", "briefs"])
            {
                let _ = tx.send(BackgroundJobEvent::Failed {
                    label,
                    error: redact_host_paths(&err),
                });
                return;
            }
            let short = ulid::Ulid::new().to_string()[20..].to_ascii_lowercase();
            let brief_id = format!("brief-{agent_slug}-{short}");
            let rel_brief = format!("work/briefs/{brief_id}.md");
            let Ok(confined_brief) = ConfinedPath::new(&workdir, Path::new(&rel_brief)) else {
                let _ = tx.send(BackgroundJobEvent::Failed {
                    label,
                    error: "Refused unconfined brief output path".to_owned(),
                });
                return;
            };
            let safe_agent_md = match validate_confined_agent_md(vault.root(), &agent_md_path) {
                Ok(p) => p,
                Err(err) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&err),
                    });
                    return;
                }
            };
            let brief_path = confined_brief.as_path().to_path_buf();
            let worker_name = format!("vhp-{agent_slug}-{short}");
            let launch_opts = WorkerLaunchOptions {
                studio_vault_root: Some(vault.root().to_path_buf()),
                socket_path: Some(vh_mcp::socket_path_for_vault(vault.root())),
                project_slug: Some(slug.as_str().to_owned()),
                extra_env: std::collections::BTreeMap::new(),
            };
            let brief_spec = WorkerBriefSpec {
                role_name: role_label.clone(),
                agent_md_path: safe_agent_md,
                studio_vault_root: vault.root().to_path_buf(),
                skill_uris,
                project_slug: Some(slug.as_str().to_owned()),
                user_task_brief: prompt,
            };
            match pool.spawn_specialist_worker_with_options(
                &role_label,
                &worker_name,
                engine,
                &workdir,
                &launch_opts,
            ) {
                Ok(spawned) => {
                    let owner = pool.clone();
                    let tab = spawned.tab_id;
                    if !link.attach(move || {
                        std::thread::spawn(move || {
                            if let Err(e) = owner.stop_tab(&tab) {
                                eprintln!("Could not stop linked worker: {e}");
                            }
                        });
                    }) {
                        let _ = tx.send(BackgroundJobEvent::Finished {
                            label,
                            message: "Worker cancelled during startup".into(),
                        });
                        return;
                    }
                    match pool.dispatch_structured_brief(&spawned.pane_id, &brief_path, &brief_spec)
                    {
                        Ok(()) => {
                            let _ = tx.send(BackgroundJobEvent::Finished {
                                label,
                                message: format!(
                                    "Dispatched {role_label} in background with structured brief {}",
                                    brief_path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                ),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BackgroundJobEvent::Failed {
                                label,
                                error: redact_host_paths(&e.to_string()),
                            });
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn install_transcription(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = vh_transcript::engine::install(|message| {
                let _ = tx.send(BackgroundJobEvent::TranscriptionSetup {
                    message: message.to_owned(),
                    finished: false,
                });
            });
            let message =
                result.map_or_else(|e| e.to_string(), |()| "Transcription installed".to_owned());
            let _ = tx.send(BackgroundJobEvent::TranscriptionSetup {
                message,
                finished: true,
            });
        });
    }

    /// Runs the local `clipnic install --target all --json` binary in a background thread with a
    /// bounded timeout (Brainstein Contract A36c: installs skills only, never mutates
    /// `~/.claude.json`, `~/.codex/config.toml`, or `~/.gemini/config/mcp_config.json`).
    pub fn spawn_install_studio_skill(&self, vault: StudioVault, vh_bin: PathBuf) {
        let tx = self.tx.clone();
        let label = "Install Clipnic Studio Skill (all targets)".to_owned();
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started {
                label: label.clone(),
            });
            let mut cmd = Command::new(&vh_bin);
            cmd.arg("--vault")
                .arg(vault.root())
                .args(["install", "--target", "all", "--json"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt as _;
                cmd.process_group(0);
            }
            let Ok(mut child) = cmd.spawn() else {
                let _ = tx.send(BackgroundJobEvent::StudioSkillInstallFailed {
                    message: "Could not launch Studio Skill installer".to_owned(),
                });
                return;
            };

            let stdout_handle = child.stdout.take().map(|mut reader| {
                std::thread::spawn(move || {
                    use std::io::Read as _;
                    let mut buf = Vec::new();
                    let _ = reader.by_ref().take(262_144).read_to_end(&mut buf);
                    buf
                })
            });
            let stderr_handle = child.stderr.take().map(|mut reader| {
                std::thread::spawn(move || {
                    use std::io::Read as _;
                    let mut buf = Vec::new();
                    let _ = reader.by_ref().take(262_144).read_to_end(&mut buf);
                    buf
                })
            });

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let status = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break Ok(st),
                    Ok(None) => {
                        if std::time::Instant::now() >= deadline {
                            vh_core::proc::kill_process_group_and_reap(&mut child);
                            break Err("clipnic install timed out after 30s".to_owned());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                    Err(e) => {
                        vh_core::proc::kill_process_group_and_reap(&mut child);
                        break Err(format!("failed waiting on clipnic install: {e}"));
                    }
                }
            };

            let stdout_bytes = stdout_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            let stderr_bytes = stderr_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default();

            match status {
                Ok(st) if st.success() => {
                    let valid_count =
                        serde_json::from_slice::<serde_json::Value>(&stdout_bytes)
                            .ok()
                            .and_then(|v| {
                                if v.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
                                    return None;
                                }
                                v.get("results")
                                    .and_then(serde_json::Value::as_array)
                                    .map(Vec::len)
                            });
                    if let Some(installed_count) = valid_count {
                        let _ = tx.send(BackgroundJobEvent::StudioSkillInstalled {
                            message: format!(
                                "Installed Studio Skill to {installed_count} target(s); client MCP configs untouched"
                            ),
                        });
                    } else {
                        let _ = tx.send(BackgroundJobEvent::StudioSkillInstallFailed {
                            message: "Studio Skill install failed: invalid response".to_owned(),
                        });
                    }
                }
                Ok(st) => {
                    let err_text = String::from_utf8_lossy(&stderr_bytes).trim().to_owned();
                    let detail = if err_text.is_empty() {
                        format!("clipnic install exited with code {:?}", st.code())
                    } else {
                        err_text
                    };
                    let _ = tx.send(BackgroundJobEvent::StudioSkillInstallFailed {
                        message: redact_host_paths(&detail),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::StudioSkillInstallFailed {
                        message: redact_host_paths(&e),
                    });
                }
            }
        });
    }

    pub fn clear_timeline_media(&self) {
        let mut pool = self.strips.lock().unwrap();
        pool.waiting.clear();
        pool.recipients.clear();
        pool.running.clear();
        pool.ready.clear();
        pool.target = None;
        self.waves.lock().unwrap().latest = None;
    }

    // Submit a complete snapshot. Replacing the pending list drops obsolete
    // work even on undo (revision numbers need not increase).
    #[cfg(test)]
    pub fn spawn_load_clip_filmstrip(
        &self,
        slug: ProjectSlug,
        revision: u64,
        clips: impl IntoIterator<Item = (String, PathBuf, f64, f64)>,
        displayed: &HashMap<String, Tiles>,
    ) {
        self.submit_filmstrips(
            slug,
            revision,
            clips,
            displayed,
            &mut MediaStamps::default(),
        );
    }

    pub fn submit_filmstrips(
        &self,
        slug: ProjectSlug,
        revision: u64,
        clips: impl IntoIterator<Item = (String, PathBuf, f64, f64)>,
        displayed: &HashMap<String, Tiles>,
        stamps: &mut MediaStamps,
    ) {
        let keys = clips
            .into_iter()
            .map(|(id, path, start, end)| {
                let stamp = stamps.get(&path);
                (id, Strip(path, start.to_bits(), end.to_bits(), stamp))
            })
            .collect::<Vec<_>>();
        let mut pool = self.strips.lock().unwrap();
        let old = std::mem::take(&mut pool.recipients);
        pool.target = Some((slug, revision));
        pool.waiting.clear();
        for (id, key) in keys {
            if !pool.recipients.contains_key(&key)
                && !pool.running.contains_key(&key)
                && !pool.ready.contains_key(&key)
            {
                pool.waiting.push_back(key.clone());
            }
            pool.recipients.entry(key).or_default().push(id);
        }
        let Filmstrips {
            ready, recipients, running, ..
        } = &mut *pool;
        running.retain(|key, _| recipients.contains_key(key));
        ready.retain(|key, _| recipients.contains_key(key));
        for key in pool.ready.keys() {
            if old.get(key) != pool.recipients.get(key)
                || pool.recipients[key]
                    .iter()
                    .any(|id| !displayed.contains_key(id))
            {
                pool.publish(key, &self.tx);
            }
        }
        let needed = (pool.waiting.len() + pool.running.len()).min(2);
        while pool.workers < needed {
            pool.workers += 1;
            let strips = self.strips.clone();
            let tx = self.tx.clone();
            self.spawn_media_job(move || {
                loop {
                    let (key, token) = {
                        let mut pool = strips.lock().unwrap();
                        let Some(key) = pool.waiting.pop_front() else {
                            pool.workers -= 1;
                            return;
                        };
                        let token = Arc::downgrade(pool.running.entry(key.clone()).or_default());
                        (key, token)
                    };
                    let mut tiles = Vec::new();
                    if let Ok(raw_tiles) = extract_clip_filmstrip_cancelable(
                        &key.0,
                        f64::from_bits(key.1),
                        f64::from_bits(key.2),
                        6,
                        64,
                        &|| token.strong_count() == 0,
                    ) {
                        tiles.extend(
                            raw_tiles
                                .iter()
                                .filter_map(|b| decode_png_to_render_image(b)),
                        );
                    }
                    let mut pool = strips.lock().unwrap();
                    if token.strong_count() == 0 {
                        continue;
                    }
                    pool.running.remove(&key);
                    if !tiles.is_empty() && pool.recipients.contains_key(&key) {
                        pool.ready.insert(key.clone(), tiles);
                        pool.publish(&key, &tx);
                    }
                }
            });
        }
    }

    #[cfg(test)]
    pub fn filmstrips_running(&self) -> bool {
        self.strips.lock().unwrap().workers > 0
    }

    /// Reads `work/production.json` through `vh-produce` off the UI thread. A file that does
    /// not parse counts as no production.
    pub fn spawn_read_production(&self, slug: ProjectSlug, project_dir: PathBuf) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let production = vh_produce::read_production(&project_dir)
                .ok()
                .flatten()
                .map(Box::new);
            let _ = tx.send(BackgroundJobEvent::ProductionRead { slug, production });
        });
    }

    /// Starts a production through the library on a worker thread (start validates the shot
    /// plan and takes the project lock, then runs in its own background thread).
    pub fn spawn_start_production(&self, slug: ProjectSlug, cfg: vh_produce::ProduceConfig) {
        let tx = self.tx.clone();
        let guard = self.guard_config.clone();
        self.spawn_media_job(move || {
            let result = vh_produce::ProductionHandle::start_with_guard(
                cfg,
                vh_produce::DEFAULT_UNIT_TIMEOUT,
                guard,
            )
            .map(Box::new)
            .map_err(|e| redact_host_paths(&e.to_string()));
            let _ = tx.send(BackgroundJobEvent::ProductionStarted { slug, result });
        });
    }

    /// Asks any live production of this project, in this or another process, to stop.
    pub fn spawn_cancel_production(project_dir: PathBuf) {
        std::thread::spawn(move || {
            let _ = vh_produce::request_cancel(&project_dir);
        });
    }

    pub fn save_recording(
        &self,
        slug: ProjectSlug,
        root: PathBuf,
        title: String,
        rel_path: String,
        op: vh_timeline::TimelineOp,
    ) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut edited = None;
            let result = TimelineHistory::load_or_init(&root, &title, &[])
                .and_then(|mut history| {
                    history.apply_ops("Person", "Added recording", std::slice::from_ref(&op))?;
                    edited.insert(history).save_atomic(&root).map(|_| ())
                })
                .map_err(|error| {
                    Box::new(RecordingFailure {
                        error: error.to_string(),
                        history: edited,
                        op,
                    })
                });
            let _ = tx.send(BackgroundJobEvent::RecordingSaved {
                slug,
                rel_path,
                result,
            });
        });
    }

    #[cfg(test)]
    pub fn inject(&self, event: BackgroundJobEvent) {
        self.tx.send(event).expect("test event");
    }

    /// Copies a dropped recording into `<project>/inputs/` (never overwriting a file there),
    /// probes its length, and reports `RecordingCopied`.
    pub fn spawn_copy_recording(&self, project_dir: PathBuf, slug: ProjectSlug, src: PathBuf) {
        let tx = self.tx.clone();
        let label = format!("Copy recording into `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            match copy_recording_into_inputs(&project_dir, &src) {
                Ok(rel_path) => {
                    let abs = project_dir.join(&rel_path);
                    let duration_ms = probe_duration_ms(&abs).ok().filter(|&ms| ms >= 100);
                    let is_audio = abs
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(str::to_ascii_lowercase)
                        .is_some_and(|e| matches!(e.as_str(), "wav" | "mp3" | "m4a" | "flac"));
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!("Copied {rel_path}"),
                    });
                    let _ = tx.send(BackgroundJobEvent::RecordingCopied {
                        slug,
                        rel_path,
                        duration_ms,
                        is_audio,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    /// Evaluates the project scorecard on a worker thread and reports `ScorecardReady`.
    pub fn spawn_evaluate_scorecard(&self, vault: StudioVault, slug: ProjectSlug, revision: u64) {
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            let card = Ledger::open(&vault.ledger_path())
                .ok()
                .and_then(|ledger| vh_score::evaluate_project(&vault, &ledger, &slug).ok())
                .map(Box::new);
            let check = crate::final_check::CheckVerdict::read(&vault.project_dir(&slug));
            let _ = tx.send(BackgroundJobEvent::ScorecardReady { slug, revision, card, check });
        });
    }

    pub fn spawn_load_media_bin_thumbs(&self, slug: ProjectSlug, items: Vec<(String, PathBuf)>) {
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            for (rel_path, path) in items.into_iter().take(36) {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                let img = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
                    std::fs::read(&path)
                        .ok()
                        .and_then(|b| decode_png_to_render_image(&b))
                } else if matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm") {
                    extract_preview_frame_png(&path, 400, 320)
                        .ok()
                        .and_then(|b| decode_png_to_render_image(&b))
                } else {
                    None
                };
                if let Some(image) = img {
                    let _ = tx.send(BackgroundJobEvent::MediaBinThumbReady {
                        slug: slug.clone(),
                        rel_path,
                        image,
                    });
                }
            }
        });
    }

    #[cfg(test)]
    pub fn spawn_stitched_waveform(&self, slug: ProjectSlug, revision: u64, clips: AudioCuts) {
        self.submit_waveform(slug, revision, clips, &mut MediaStamps::default());
    }

    pub fn submit_waveform(
        &self,
        slug: ProjectSlug,
        revision: u64,
        clips: AudioCuts,
        cache: &mut MediaStamps,
    ) {
        let stamps: Vec<_> = clips.iter().map(|(path, ..)| cache.get(path)).collect();
        let mut state = self.waves.lock().unwrap();
        if clips.is_empty() {
            state.latest = None;
            return;
        }
        if let Some(request) = &mut state.latest
            && request.slug == slug
            && *request.cuts == clips
            && request.stamps == stamps
        {
            if request.revision != revision
                && let Some(peaks) = &request.ready
            {
                let _ = self.tx.send(BackgroundJobEvent::StitchedWaveformReady {
                    slug,
                    revision,
                    peaks: peaks.clone(),
                });
            }
            request.revision = revision;
            return;
        }
        state.latest = Some(WaveRequest {
            slug,
            revision,
            cuts: Arc::new(clips),
            stamps,
            ready: None,
        });
        if state.running {
            return;
        }
        state.running = true;
        let waves = self.waves.clone();
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            loop {
                let cuts = {
                    let mut state = waves.lock().unwrap();
                    let Some(request) = &state.latest else {
                        state.running = false;
                        return;
                    };
                    request.cuts.clone()
                };
                // Arc identity also detects A -> B -> A during a single decode.
                let cancelled = || {
                    waves
                        .lock()
                        .unwrap()
                        .latest
                        .as_ref()
                        .is_none_or(|r| !Arc::ptr_eq(&cuts, &r.cuts))
                };
                let peaks = extract_stitched_waveform_peaks_cancelable(&cuts, 96, &cancelled);
                let mut state = waves.lock().unwrap();
                if let Some(request) = &mut state.latest
                    && Arc::ptr_eq(&cuts, &request.cuts)
                {
                    let _ = tx.send(BackgroundJobEvent::StitchedWaveformReady {
                        slug: request.slug.clone(),
                        revision: request.revision,
                        peaks: peaks.clone(),
                    });
                    request.ready = Some(peaks);
                    state.running = false;
                    return;
                }
            }
        });
    }

    pub fn spawn_visual_qc(
        &self,
        vault: StudioVault,
        slug: ProjectSlug,
        revision: u64,
        media_path: Option<PathBuf>,
        timeline: ProjectTimeline,
    ) {
        let tx = self.tx.clone();
        let label = format!("Visual & Continuity QC for `{slug}`");
        self.spawn_media_job(move || {
            let _ = tx.send(BackgroundJobEvent::Started {
                label: label.clone(),
            });
            let summary =
                run_visual_qc_summary(&vault, &slug, media_path.as_deref(), Some(&timeline));
            let _ = tx.send(BackgroundJobEvent::VisualQcReady {
                slug,
                revision,
                summary,
            });
        });
    }

    pub fn spawn_pexels_search(&self, query: String, media_type: String) {
        let tx = self.tx.clone();
        let label = format!("Search Pexels ({media_type}) for '{query}'");
        std::thread::spawn(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            match search_pexels(&query, &media_type, 12) {
                Ok(items) => {
                    let _ = tx.send(BackgroundJobEvent::PexelsSearchReady(items));
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_pexels_import(&self, vault: StudioVault, slug: ProjectSlug, item: PexelsItem) {
        let tx = self.tx.clone();
        let label = format!("Import Pexels '{}' into `{slug}`", item.title);
        self.spawn_media_worker(move || {
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let proj_dir = vault.project_dir(&slug);
            let stock_dir = proj_dir.join("inputs").join("stock");
            let _ = std::fs::create_dir_all(&stock_dir);
            let ext = if item.media_type.eq_ignore_ascii_case("photo") {
                "jpg"
            } else {
                "mp4"
            };
            let clean_id: String = item
                .id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            let fname = format!(
                "pexels-{}-{}.{ext}",
                if clean_id.is_empty() { "clip" } else { clean_id.as_str() },
                ulid::Ulid::new().to_string()[20..].to_ascii_lowercase()
            );
            let rel_path = format!("inputs/stock/{fname}");
            let res = ConfinedPath::new(&stock_dir, Path::new(&fname))
                .map_err(vh_media::MediaError::Core)
                .and_then(|dest| {
                    let sha = download_pexels_to_confined(&item, &dest)?;
                    Ok((sha, dest.as_path().to_path_buf()))
                });
            match res {
                Ok((sha, written)) => {
                    let mut rights = vault.load_asset_rights(&slug).unwrap_or_default();
                    rights.push(AssetRightsRecord {
                        rel_path: rel_path.clone(),
                        status: "cleared".to_owned(),
                        basis: "Pexels License".to_owned(),
                        license: "https://www.pexels.com/license/".to_owned(),
                        attribution: item.attribution.clone(),
                        reviewer: "Human".to_owned(),
                        updated_at: jiff::Timestamp::now().to_string(),
                    });
                    let _ = vault.save_asset_rights(&slug, &rights);
                    let attr_rows: Vec<(String, String, String)> = rights
                        .iter()
                        .map(|r| (r.rel_path.clone(), r.attribution.clone(), r.license.clone()))
                        .collect();
                    let _ = write_attributions_md(&proj_dir, &attr_rows);
                    if ext == "mp4"
                        && let Ok(mut ledger) = Ledger::open(&vault.ledger_path())
                    {
                        let probe = probe_json(&written).unwrap_or_else(|_| "{}".to_owned());
                        let _ = ledger.record_promoted_artifact(
                            &slug,
                            sha,
                            &rel_path,
                            "pexels-stock",
                            &probe,
                            "Juno (B-roll Director)",
                            &ClientRequestId::generate(),
                        );
                    }
                    let _ = tx.send(BackgroundJobEvent::Finished {
                        label,
                        message: format!(
                            "Imported {fname} + saved ATTRIBUTIONS.md (sha256:{})",
                            sha.short_hex()
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_cache_lifecycle(&self, vault: StudioVault, prune: bool) {
        let cache_lock = self.cache_lock.clone();
        let tx = self.tx.clone();
        let label = if prune {
            "Prune expired cache to .trash/".to_owned()
        } else {
            "Inspect studio render cache".to_owned()
        };
        std::thread::spawn(move || {
            let Ok(_guard) = cache_lock.try_lock() else { return };
            let _ = tx.send(BackgroundJobEvent::Started { label: label.clone() });
            let res = (|| -> Result<_, Box<dyn std::error::Error>> {
                let mut live = std::collections::BTreeSet::new();
                if vault.ledger_path().try_exists()? {
                    let ledger = Ledger::open_read_only(&vault.ledger_path())?;
                    for (project, _) in ledger.sidebar_projects()? {
                        for artifact in ledger.list_artifacts(&project.slug)? {
                            let path = artifact.rel_path.trim_start_matches("./");
                            live.insert(path.to_owned());
                            for area in ["Active", "Archived"] {
                                live.insert(format!("Projects/{area}/{}/{path}", project.slug.as_str()));
                            }
                        }
                    }
                }
                Ok(studio_cache(vault.root(), &live, prune)?)
            })();
            match res {
                Ok(report) => {
                    let _ = tx.send(BackgroundJobEvent::CacheReportReady(report));
                }
                Err(e) => {
                    let _ = tx.send(BackgroundJobEvent::Failed {
                        label,
                        error: redact_host_paths(&e.to_string()),
                    });
                }
            }
        });
    }

    pub fn spawn_load_chat_media_preview(&self, path: PathBuf, kind: ChatMediaKind) {
        const MAX_PREVIEW_IMAGE_BYTES: u64 = 25 * 1024 * 1024;
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            if vh_media::reject_url_or_symlink(&path).is_err()
                || std::fs::symlink_metadata(&path)
                    .map_or(true, |m| m.file_type().is_symlink() || !m.is_file())
            {
                let _ = tx.send(BackgroundJobEvent::ChatMediaPreviewReady {
                    path,
                    image: None,
                    duration_ms: None,
                    dimensions: None,
                });
                return;
            }
            match kind {
                ChatMediaKind::Image => {
                    use std::io::Read as _;
                    let read_bounded = std::fs::File::open(&path).ok().and_then(|file| {
                        if file
                            .metadata()
                            .map_or(true, |m| !m.is_file() || m.len() > MAX_PREVIEW_IMAGE_BYTES)
                        {
                            return None;
                        }
                        let mut buf = Vec::new();
                        let mut limited = file.take(MAX_PREVIEW_IMAGE_BYTES + 1);
                        limited.read_to_end(&mut buf).ok()?;
                        if (buf.len() as u64) > MAX_PREVIEW_IMAGE_BYTES {
                            return None;
                        }
                        Some(buf)
                    });
                    let decoded = read_bounded
                        .and_then(|bytes| decode_image_bytes_bounded(&bytes, 1280))
                        .or_else(|| {
                            extract_preview_frame_png(&path, 0, 1280)
                                .ok()
                                .filter(|b| !b.is_empty())
                                .and_then(|png| decode_image_bytes_bounded(&png, 1280))
                        });
                    let (image, dimensions) =
                        decoded.map_or((None, None), |(img, dims)| (Some(img), Some(dims)));
                    let _ = tx.send(BackgroundJobEvent::ChatMediaPreviewReady {
                        path,
                        image,
                        duration_ms: None,
                        dimensions,
                    });
                }
                ChatMediaKind::Video => {
                    let duration_ms = probe_duration_ms(&path).ok();
                    let sample_ms = duration_ms.map_or(500, |d| (d / 4).min(500));
                    let png_bytes = extract_preview_frame_png(&path, sample_ms, 720)
                        .ok()
                        .filter(|b| !b.is_empty())
                        .or_else(|| {
                            if sample_ms > 0 {
                                extract_preview_frame_png(&path, 0, 720)
                                    .ok()
                                    .filter(|b| !b.is_empty())
                            } else {
                                None
                            }
                        });
                    let (image, dimensions) = png_bytes
                        .as_deref()
                        .and_then(|png| decode_image_bytes_bounded(png, 720))
                        .map_or((None, None), |(img, dims)| (Some(img), Some(dims)));
                    let _ = tx.send(BackgroundJobEvent::ChatMediaPreviewReady {
                        path,
                        image,
                        duration_ms,
                        dimensions,
                    });
                }
                ChatMediaKind::Audio => {
                    let duration_ms = probe_duration_ms(&path).ok();
                    let _ = tx.send(BackgroundJobEvent::ChatMediaPreviewReady {
                        path,
                        image: None,
                        duration_ms,
                        dimensions: None,
                    });
                }
            }
        });
    }

    pub fn spawn_load_chat_video_frame(&self, path: PathBuf, timestamp_ms: u64, max_width: u32) {
        let (lock, cvar) = &*self.chat_seek_slot;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.pending = Some((path, timestamp_ms, max_width));
        cvar.notify_one();
    }
}

pub fn decode_bgra_to_render_image(frame: RawBgraFrame) -> Option<Arc<RenderImage>> {
    let img = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(img)])))
}

fn find_latest_sandbox(sandboxes_dir: &Path, prefix: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(sandboxes_dir).ok()?;
    let mut matched: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(prefix))
        })
        .collect();
    matched.sort();
    matched.pop()
}

pub fn decode_image_bytes_bounded(
    bytes: &[u8],
    max_dim: u32,
) -> Option<(Arc<RenderImage>, (u32, u32))> {
    let img = image::load_from_memory(bytes).ok()?;
    let dims = (img.width(), img.height());
    let bounded = if max_dim > 0 && (dims.0 > max_dim || dims.1 > max_dim) {
        img.resize(max_dim, max_dim, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let mut bgra = bounded.into_rgba8();
    for px in bgra.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some((Arc::new(RenderImage::new(vec![Frame::new(bgra)])), dims))
}

pub fn decode_png_to_render_image(png_bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let img = image::load_from_memory(png_bytes).ok()?.into_rgba8();
    let mut bgra = img;
    for px in bgra.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(bgra)])))
}

fn find_qa_png(checks_dir: &Path, suffix: &str) -> Option<(PathBuf, Arc<RenderImage>)> {
    let entries = std::fs::read_dir(checks_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = std::fs::symlink_metadata(&path)
            && !meta.file_type().is_symlink()
            && meta.file_type().is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(suffix))
            && let Ok(bytes) = std::fs::read(&path)
            && let Some(img) = decode_png_to_render_image(&bytes)
        {
            return Some((path, img));
        }
    }
    None
}

/// Copies `src` into `<project>/inputs/`, adding `-2`, `-3`... to the name instead of
/// overwriting. Refuses a symlinked or missing source, and an `inputs` that is a symlink or
/// not a folder, so nothing is written outside the project. A hidden name loses its leading
/// dot. Returns the project-relative path.
pub fn copy_recording_into_inputs(project_dir: &Path, src: &Path) -> std::io::Result<String> {
    let meta = std::fs::symlink_metadata(src)?;
    if !meta.is_file() {
        return Err(std::io::Error::other("the dropped item is not a regular file"));
    }
    let inputs = project_dir.join("inputs");
    std::fs::create_dir_all(&inputs)?;
    let inputs_meta = std::fs::symlink_metadata(&inputs)?;
    if inputs_meta.file_type().is_symlink() || !inputs_meta.is_dir() {
        return Err(std::io::Error::other(
            "the project's inputs folder is a link or not a folder",
        ));
    }
    let raw = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| std::io::Error::other("the recording has no usable file name"))?;
    let ext = Path::new(raw).extension().and_then(|e| e.to_str());
    let shown = raw.trim_start_matches('.');
    let name = if Path::new(shown).file_stem().is_some_and(|s| !s.is_empty()) && !shown.is_empty() {
        shown.to_owned()
    } else {
        ext.map_or_else(|| "recording".to_owned(), |e| format!("recording.{e}"))
    };
    let stem = Path::new(&name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("recording")
        .to_owned();
    let mut candidate = name.clone();
    let mut n = 2;
    while inputs.join(&candidate).exists() {
        candidate = match ext {
            Some(ext) => format!("{stem}-{n}.{ext}"),
            None => format!("{stem}-{n}"),
        };
        n += 1;
    }
    vh_core::fs::copy_atomic(src, &inputs.join(&candidate))?;
    Ok(format!("inputs/{candidate}"))
}

const LIVE_WATCHER_MAX_DEPTH: usize = 5;
const LIVE_WATCHER_MAX_ENTRIES: usize = 2_000;
const LIVE_WATCHER_STABILITY_MS: u64 = 350;
const LIVE_WATCHER_MAX_STILL_BYTES: u64 = 25 * 1024 * 1024;
const LIVE_WATCHER_ALLOWED_SUBDIRS: [&str; 7] = [
    "work",
    "stills",
    "assets",
    "deliverables",
    "ready ones",
    "reviews",
    "thumbnails",
];
const LIVE_WATCHER_SKIP_DIRS: [&str; 7] = [
    "node_modules",
    ".git",
    ".cache",
    ".trash",
    ".venv",
    "venv",
    "target",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WatchedFileSig {
    len: u64,
    modified: Option<SystemTime>,
}

fn classify_live_project_file(rel: &Path) -> Option<LiveAgentAssetKind> {
    let file_name = rel.file_name()?.to_str()?;
    let lower_name = file_name.to_ascii_lowercase();
    if lower_name.starts_with('.')
        || lower_name.contains(".vh-stage-")
        || rel.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("tmp") || e.eq_ignore_ascii_case("part")
        })
    {
        return None;
    }

    if rel == Path::new("work/timeline.json") {
        return Some(LiveAgentAssetKind::TimelineJson);
    }

    let first_comp = rel
        .components()
        .next()
        .and_then(|c| c.as_os_str().to_str())
        .map(str::to_ascii_lowercase);
    let ext = rel
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        let in_still_dir = rel.components().any(|c| {
            c.as_os_str().to_str().is_some_and(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "stills" | "reviews" | "thumbnails" | "checks" | "renders"
                )
            })
        });
        let still_name = lower_name == "spec.png"
            || lower_name.starts_with("contact-sheet")
            || lower_name.starts_with("still")
            || lower_name.starts_with("beat")
            || lower_name.starts_with("frame");
        if in_still_dir || still_name {
            return Some(LiveAgentAssetKind::Still);
        }
        return None;
    }

    if matches!(ext.as_str(), "wav" | "mp3" | "flac" | "ogg" | "m4a") {
        if matches!(
            first_comp.as_deref(),
            Some("assets" | "deliverables" | "work")
        ) {
            return Some(LiveAgentAssetKind::Audio);
        }
        return None;
    }

    if matches!(ext.as_str(), "mp4" | "webm" | "mov") {
        if matches!(
            first_comp.as_deref(),
            Some("deliverables" | "ready ones" | "work")
        ) {
            return Some(LiveAgentAssetKind::Video);
        }
        return None;
    }

    None
}

fn scan_live_project_tree(
    project_dir: &Path,
) -> Vec<(PathBuf, PathBuf, LiveAgentAssetKind, WatchedFileSig)> {
    let mut out = Vec::new();
    let Ok(root_meta) = std::fs::symlink_metadata(project_dir) else {
        return out;
    };
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return out;
    }
    let Ok(canon_root) = std::fs::canonicalize(project_dir) else {
        return out;
    };

    let mut visited = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = Vec::new();

    // Scan regular files directly in project_dir and queue only allowed top-level subdirs.
    if let Ok(entries) = std::fs::read_dir(project_dir) {
        for entry in entries.flatten() {
            if visited >= LIVE_WATCHER_MAX_ENTRIES {
                break;
            }
            visited += 1;
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let Some(name_str) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if meta.file_type().is_dir() {
                let lower = name_str.to_ascii_lowercase();
                if LIVE_WATCHER_ALLOWED_SUBDIRS.contains(&lower.as_str()) {
                    stack.push((path, 1));
                }
            } else if meta.file_type().is_file()
                && meta.len() > 0
                && let Ok(rel) = path.strip_prefix(project_dir)
                && let Some(kind) = classify_live_project_file(rel)
                && let Ok(canon_file) = std::fs::canonicalize(&path)
                && canon_file.starts_with(&canon_root)
            {
                out.push((
                    path.clone(),
                    rel.to_path_buf(),
                    kind,
                    WatchedFileSig {
                        len: meta.len(),
                        modified: meta.modified().ok(),
                    },
                ));
            }
        }
    }

    while let Some((dir, depth)) = stack.pop() {
        if depth > LIVE_WATCHER_MAX_DEPTH || visited >= LIVE_WATCHER_MAX_ENTRIES {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if visited >= LIVE_WATCHER_MAX_ENTRIES {
                break;
            }
            visited += 1;
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.file_type().is_dir() {
                if depth < LIVE_WATCHER_MAX_DEPTH
                    && let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && !LIVE_WATCHER_SKIP_DIRS.contains(&name.to_ascii_lowercase().as_str())
                {
                    stack.push((path, depth + 1));
                }
            } else if meta.file_type().is_file()
                && meta.len() > 0
                && let Ok(rel) = path.strip_prefix(project_dir)
                && let Some(kind) = classify_live_project_file(rel)
                && let Ok(canon_file) = std::fs::canonicalize(&path)
                && canon_file.starts_with(&canon_root)
            {
                out.push((
                    path.clone(),
                    rel.to_path_buf(),
                    kind,
                    WatchedFileSig {
                        len: meta.len(),
                        modified: meta.modified().ok(),
                    },
                ));
            }
        }
    }

    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn live_asset_label(rel: &Path) -> String {
    let mut parts: Vec<String> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str().map(ToOwned::to_owned))
        .collect();
    if parts.len() > 2 {
        parts = parts.split_off(parts.len() - 2);
    }
    let joined = parts.join("/");
    if joined.is_empty() {
        "asset".to_owned()
    } else {
        joined
    }
}

fn reverify_confined_regular_file(
    canon_root: &Path,
    path: &Path,
    max_bytes: Option<u64>,
) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() == 0 {
        return false;
    }
    if let Some(cap) = max_bytes
        && meta.len() > cap
    {
        return false;
    }
    std::fs::canonicalize(path).is_ok_and(|canon| canon.starts_with(canon_root))
}

impl JobQueue {
    fn spawn_live_project_watcher(
        &self,
        slug: ProjectSlug,
        project_dir: PathBuf,
        run_started_at: SystemTime,
        stop: Arc<AtomicU8>,
    ) {
        let tx = self.tx.clone();
        self.spawn_media_job(move || {
            let Ok(canon_root) = std::fs::canonicalize(&project_dir) else {
                return;
            };
            let mut emitted: HashMap<PathBuf, WatchedFileSig> = HashMap::new();
            let mut pending: HashMap<PathBuf, (WatchedFileSig, Instant)> = HashMap::new();
            let cutoff = run_started_at
                .checked_sub(Duration::from_secs(1))
                .unwrap_or(run_started_at);

            // Seed baseline so pre-run files are not falsely emitted as newly generated,
            // while files already modified during THIS active run are queued for stability check.
            for (path, _rel, _kind, sig) in scan_live_project_tree(&project_dir) {
                let is_recent = sig.modified.is_some_and(|m| m >= cutoff);
                if is_recent {
                    pending.insert(path, (sig, Instant::now()));
                } else {
                    emitted.insert(path, sig);
                }
            }

            let stability_window = Duration::from_millis(LIVE_WATCHER_STABILITY_MS);
            let mut graceful_flush_remaining: u8 = 0;

            loop {
                let state = stop.load(Ordering::Acquire);
                if state == WATCHER_IMMEDIATE_STOP {
                    return;
                }
                if state == WATCHER_GRACEFUL_STOP {
                    if graceful_flush_remaining == 0 {
                        // Run at most two quick passes (~380ms) to flush final deliverables written
                        // just before the agent exited, then exit cleanly (0 Hz idle).
                        graceful_flush_remaining = 2;
                    } else if graceful_flush_remaining == 1 {
                        return;
                    } else {
                        graceful_flush_remaining -= 1;
                    }
                }

                // Sleep in short interruptible slices (~360ms total) so immediate shutdown exits fast.
                for _ in 0..6 {
                    if stop.load(Ordering::Acquire) == WATCHER_IMMEDIATE_STOP {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(60));
                }
                if stop.load(Ordering::Acquire) == WATCHER_IMMEDIATE_STOP {
                    return;
                }

                let found = scan_live_project_tree(&project_dir);
                let live_paths: HashSet<PathBuf> =
                    found.iter().map(|(p, _, _, _)| p.clone()).collect();
                pending.retain(|p, _| live_paths.contains(p));

                for (path, rel, kind, sig) in found {
                    if stop.load(Ordering::Acquire) == WATCHER_IMMEDIATE_STOP {
                        return;
                    }
                    if emitted.get(&path) == Some(&sig) {
                        continue;
                    }
                    match pending.get(&path) {
                        Some((prev_sig, first_seen))
                            if *prev_sig == sig && first_seen.elapsed() >= stability_window =>
                        {
                            pending.remove(&path);
                            let label = live_asset_label(&rel);
                            let event = match kind {
                                LiveAgentAssetKind::Still => {
                                    if !reverify_confined_regular_file(
                                        &canon_root,
                                        &path,
                                        Some(LIVE_WATCHER_MAX_STILL_BYTES),
                                    ) {
                                        emitted.insert(path, sig);
                                        continue;
                                    }
                                    let Ok(bytes) = std::fs::read(&path) else {
                                        emitted.insert(path, sig);
                                        continue;
                                    };
                                    let Some((img, _)) = decode_image_bytes_bounded(&bytes, 1280)
                                    else {
                                        emitted.insert(path, sig);
                                        continue;
                                    };
                                    emitted.insert(path.clone(), sig);
                                    BackgroundJobEvent::LiveAgentAssetDetected {
                                        slug: slug.clone(),
                                        kind,
                                        path,
                                        duration_ms: None,
                                        preview_image: Some(img),
                                        label,
                                    }
                                }
                                LiveAgentAssetKind::Audio => {
                                    if !reverify_confined_regular_file(&canon_root, &path, None) {
                                        emitted.insert(path, sig);
                                        continue;
                                    }
                                    let Ok(dur) = probe_duration_ms(&path) else {
                                        emitted.insert(path, sig);
                                        continue;
                                    };
                                    if dur < 100 {
                                        emitted.insert(path, sig);
                                        continue;
                                    }
                                    emitted.insert(path.clone(), sig);
                                    BackgroundJobEvent::LiveAgentAssetDetected {
                                        slug: slug.clone(),
                                        kind,
                                        path,
                                        duration_ms: Some(dur),
                                        preview_image: None,
                                        label,
                                    }
                                }
                                LiveAgentAssetKind::Video => {
                                    if !reverify_confined_regular_file(&canon_root, &path, None) {
                                        emitted.insert(path, sig);
                                        continue;
                                    }
                                    let Ok(dur) = probe_duration_ms(&path) else {
                                        emitted.insert(path, sig);
                                        continue;
                                    };
                                    if dur < 100 {
                                        emitted.insert(path, sig);
                                        continue;
                                    }
                                    let sample_ms = (dur / 4).min(500);
                                    let preview_image = extract_preview_frame_png(
                                        &path,
                                        sample_ms,
                                        1280,
                                    )
                                    .ok()
                                    .filter(|b| !b.is_empty())
                                    .and_then(|png| {
                                        decode_image_bytes_bounded(&png, 1280).map(|(im, _)| im)
                                    });
                                    emitted.insert(path.clone(), sig);
                                    BackgroundJobEvent::LiveAgentAssetDetected {
                                        slug: slug.clone(),
                                        kind,
                                        path,
                                        duration_ms: Some(dur),
                                        preview_image,
                                        label,
                                    }
                                }
                                LiveAgentAssetKind::TimelineJson => {
                                    if !reverify_confined_regular_file(&canon_root, &path, None) {
                                        emitted.insert(path, sig);
                                        continue;
                                    }
                                    emitted.insert(path.clone(), sig);
                                    BackgroundJobEvent::LiveAgentAssetDetected {
                                        slug: slug.clone(),
                                        kind,
                                        path,
                                        duration_ms: None,
                                        preview_image: None,
                                        label,
                                    }
                                }
                            };
                            if tx.send(event).is_err() {
                                return;
                            }
                        }
                        Some((prev_sig, _)) if *prev_sig == sig => {
                            // Preserve original `first_seen` timestamp while waiting for stability_window.
                        }
                        _ => {
                            pending.insert(path, (sig, Instant::now()));
                        }
                    }
                }
            }
        });
    }
}

fn is_safe_agent_slug(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && !raw.starts_with('.')
        && !raw.starts_with('-')
        && !raw.contains("..")
        && raw
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// Walks every directory segment from `vault_root` down through `Projects/Active/<slug>` and
/// `extra_segments`, refusing any symlinked directory before creating missing subdirectories.
fn ensure_confined_project_subdir(
    vault_root: &Path,
    slug: &ProjectSlug,
    extra_segments: &[&str],
) -> Result<PathBuf, String> {
    let root_meta = std::fs::symlink_metadata(vault_root)
        .map_err(|e| format!("failed to inspect vault root: {e}"))?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err("refusing symlinked or non-directory vault root".to_owned());
    }
    let canon_root = std::fs::canonicalize(vault_root)
        .map_err(|e| format!("failed to canonicalize vault root: {e}"))?;

    let mut cur = vault_root.to_path_buf();
    let mut all_segments = vec!["Projects", "Active", slug.as_str()];
    all_segments.extend_from_slice(extra_segments);

    for seg in all_segments {
        cur.push(seg);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!("refusing symlinked directory segment `{seg}`"));
                }
                if !meta.file_type().is_dir() {
                    return Err(format!("expected directory at segment `{seg}`"));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&cur)
                    .map_err(|e| format!("failed creating directory segment `{seg}`: {e}"))?;
                let created_meta = std::fs::symlink_metadata(&cur)
                    .map_err(|e| format!("failed verifying directory segment `{seg}`: {e}"))?;
                if created_meta.file_type().is_symlink() || !created_meta.file_type().is_dir() {
                    return Err(format!("refusing non-directory segment `{seg}`"));
                }
            }
            Err(err) => {
                return Err(format!("failed inspecting directory segment `{seg}`: {err}"));
            }
        }
    }

    let canon_cur = std::fs::canonicalize(&cur)
        .map_err(|e| format!("failed to canonicalize project subdir: {e}"))?;
    if !canon_cur.starts_with(&canon_root) {
        return Err("project directory escapes studio vault root".to_owned());
    }
    Ok(cur)
}

/// Validates that `agent_md_path` is a non-symlink regular file confined inside
/// `<vault_root>/AI Team/Agents` (refusing any symlink along the relative path).
fn validate_confined_agent_md(vault_root: &Path, agent_md_path: &Path) -> Result<PathBuf, String> {
    let agents_root = vault_root.join("AI Team").join("Agents");
    let agents_meta = std::fs::symlink_metadata(&agents_root)
        .map_err(|_| "AI Team/Agents directory not found in studio vault".to_owned())?;
    if agents_meta.file_type().is_symlink() || !agents_meta.file_type().is_dir() {
        return Err("refusing symlinked AI Team/Agents directory".to_owned());
    }
    let canon_agents = std::fs::canonicalize(&agents_root)
        .map_err(|e| format!("failed to canonicalize AI Team/Agents: {e}"))?;

    let rel = agent_md_path
        .strip_prefix(&agents_root)
        .or_else(|_| agent_md_path.strip_prefix(&canon_agents))
        .map_err(|_| "AGENT.md path must reside inside studio vault AI Team/Agents".to_owned())?;

    let mut cur = agents_root;
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(seg) => {
                cur.push(seg);
                let meta = std::fs::symlink_metadata(&cur)
                    .map_err(|e| format!("failed inspecting AGENT.md path: {e}"))?;
                if meta.file_type().is_symlink() {
                    return Err("refusing symlinked AGENT.md path".to_owned());
                }
            }
            std::path::Component::CurDir => {}
            _ => return Err("refusing path traversal in AGENT.md path".to_owned()),
        }
    }

    let final_meta = std::fs::symlink_metadata(&cur)
        .map_err(|e| format!("failed inspecting AGENT.md file: {e}"))?;
    if final_meta.file_type().is_symlink() || !final_meta.file_type().is_file() {
        return Err("AGENT.md must be a regular non-symlink file".to_owned());
    }
    let canon_file = std::fs::canonicalize(&cur)
        .map_err(|e| format!("failed to canonicalize AGENT.md: {e}"))?;
    if !canon_file.starts_with(&canon_agents) {
        return Err("AGENT.md escapes AI Team/Agents directory".to_owned());
    }
    Ok(cur)
}

fn pick_video_file_dialog() -> Option<PathBuf> {
    let start_dir = std::env::var_os("HOME")
        .map_or_else(|| PathBuf::from("."), |h| PathBuf::from(h).join("Videos"));
    if let Ok(out) = Command::new("kdialog")
        .args([
            "--getopenfilename",
            &start_dir.to_string_lossy(),
            "*.mp4 *.mkv *.mov *.webm|Video files",
        ])
        .stdin(Stdio::null())
        .output()
        && out.status.success()
    {
        let p = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    if let Ok(out) = Command::new("zenity")
        .args(["--file-selection", "--title=Import Video"])
        .stdin(Stdio::null())
        .output()
        && out.status.success()
    {
        let p = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    None
}

pub(crate) fn engine_scaffold_label(engine: VideoEngineKind, slug: &ProjectSlug) -> String {
    match engine {
        VideoEngineKind::HuashuMotion => {
            format!("Initialize Huashu Motion project for `{slug}` (om.js)")
        }
        VideoEngineKind::HuashuArtMotion => {
            format!("Initialize Huashu Art Motion workspace for `{slug}` (53 styles \u{00b7} 8 grammars)")
        }
        VideoEngineKind::HuashuDesign => {
            format!("Initialize Huashu Design workspace for `{slug}` (HTML \u{00b7} PPTX \u{00b7} PDF)")
        }
        VideoEngineKind::FFrames => {
            format!("Scaffold FFrames (Native Rust) sandbox for `{slug}`")
        }
        VideoEngineKind::Remotion21st => {
            format!("Scaffold Remotion v4 + 21st.dev sandbox for `{slug}`")
        }
        VideoEngineKind::Sculta => {
            format!("Initialize Sculta 3D CAD workspace for `{slug}` (work/3d)")
        }
        VideoEngineKind::Hybrid => {
            format!("Scaffold Hybrid overlay sandbox for `{slug}`")
        }
        VideoEngineKind::TalkingHead => {
            format!("Prepare Talking-Head polish workspace for `{slug}`")
        }
        _ => format!("Scaffold {} workspace for `{slug}`", engine.label()),
    }
}

fn validate_composition_id(raw: &str) -> Result<&str, vh_codefilm::CodeFilmError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || trimmed.starts_with('.')
        || trimmed.starts_with('-')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(vh_codefilm::CodeFilmError::SandboxRejected(
            "invalid composition id for engine workspace".to_owned(),
        ));
    }
    Ok(trimmed)
}

enum ProjectDirLookupError {
    NotFound,
    Invalid(String),
}

fn verify_existing_project_dir_confined(
    vault_root: &Path,
    slug: &ProjectSlug,
) -> Result<PathBuf, ProjectDirLookupError> {
    let vault_meta = std::fs::symlink_metadata(vault_root).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ProjectDirLookupError::NotFound
        } else {
            ProjectDirLookupError::Invalid(format!("vault root unreadable: {err}"))
        }
    })?;
    if !vault_meta.is_dir() {
        return Err(ProjectDirLookupError::Invalid(
            "vault root must be a directory".to_owned(),
        ));
    }
    let canon_vault = std::fs::canonicalize(vault_root).map_err(|err| {
        ProjectDirLookupError::Invalid(format!("vault root canonicalize failed: {err}"))
    })?;

    let mut cur = canon_vault.clone();
    for segment in ["Projects", "Active", slug.as_str()] {
        cur.push(segment);
        let meta = std::fs::symlink_metadata(&cur).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                ProjectDirLookupError::NotFound
            } else {
                ProjectDirLookupError::Invalid(format!("project path metadata failed: {err}"))
            }
        })?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(ProjectDirLookupError::Invalid(
                "project directory failed non-symlink directory confinement".to_owned(),
            ));
        }
    }

    let canon_proj = std::fs::canonicalize(&cur).map_err(|err| {
        ProjectDirLookupError::Invalid(format!("project directory canonicalize failed: {err}"))
    })?;
    if !canon_proj.starts_with(&canon_vault) {
        return Err(ProjectDirLookupError::Invalid(
            "project directory escapes vault root".to_owned(),
        ));
    }
    Ok(canon_proj)
}

fn load_assembled_timeline_bounded(
    project_dir: &Path,
) -> (Option<TimelineHistory>, Option<SystemTime>) {
    let Ok(Some(hist)) = TimelineHistory::load_if_exists(project_dir) else {
        return (None, None);
    };
    let mtime = std::fs::symlink_metadata(TimelineHistory::timeline_file(project_dir))
        .ok()
        .filter(|m| !m.file_type().is_symlink() && m.file_type().is_file())
        .and_then(|m| m.modified().ok());
    (Some(hist), mtime)
}

fn resolve_confined_regular_media_offthread(project_dir: &Path, rel_or_abs: &Path) -> Option<PathBuf> {
    if rel_or_abs.as_os_str().is_empty()
        || rel_or_abs
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let canon_root = std::fs::canonicalize(project_dir).ok()?;
    let candidate = if rel_or_abs.is_absolute() {
        rel_or_abs.to_path_buf()
    } else {
        let mut cur = canon_root.clone();
        for comp in rel_or_abs.components() {
            if let std::path::Component::Normal(seg) = comp {
                cur.push(seg);
                let meta = std::fs::symlink_metadata(&cur).ok()?;
                if meta.file_type().is_symlink() {
                    return None;
                }
            }
        }
        cur
    };
    let meta = std::fs::symlink_metadata(&candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let canon = std::fs::canonicalize(&candidate).ok()?;
    if !canon.starts_with(&canon_root) {
        return None;
    }
    Some(canon)
}

#[derive(Default)]
struct ResolvedAssembledMedia {
    video_clips: Vec<(String, PathBuf, f64, f64)>,
    overlay_images: Vec<PathBuf>,
    first_preview_media: Option<PathBuf>,
}

fn resolve_assembled_media_offthread(
    project_dir: &Path,
    hist: &TimelineHistory,
) -> ResolvedAssembledMedia {
    let mut video_clips = Vec::new();
    for clip in &hist.current.timeline.video_clips {
        if let Some(abs) = resolve_confined_regular_media_offthread(project_dir, &clip.asset_path) {
            video_clips.push((
                clip.clip_id.clone(),
                abs,
                clip.source_in_ms as f64 / 1000.0,
                clip.source_out_ms as f64 / 1000.0,
            ));
        }
    }
    let mut overlay_images = Vec::new();
    for ov in &hist.current.timeline.overlays {
        if ov.kind == vh_timeline::OverlayKind::Image
            && let Some(abs) = resolve_confined_regular_media_offthread(
                project_dir,
                Path::new(ov.source_or_text.trim()),
            )
        {
            overlay_images.push(abs);
        }
    }
    let first_preview_media = video_clips.first().map(|(_, p, _, _)| p.clone());
    ResolvedAssembledMedia {
        video_clips,
        overlay_images,
        first_preview_media,
    }
}

fn cached_host_path_prefixes() -> &'static [String] {
    static PREFIXES: OnceLock<Vec<String>> = OnceLock::new();
    PREFIXES
        .get_or_init(|| {
            let mut out = Vec::new();
            for env_key in ["HOME", "CLIPNIC_DATA_DIR", "XDG_DATA_HOME"] {
                if let Some(val) = vh_core::compat::var_os(env_key) {
                    let raw = val.to_string_lossy().into_owned();
                    if !raw.is_empty() && raw != "/" && !out.contains(&raw) {
                        out.push(raw.clone());
                    }
                    if let Ok(canon) = std::fs::canonicalize(Path::new(&raw)) {
                        let c_str = canon.to_string_lossy().into_owned();
                        if !c_str.is_empty() && c_str != "/" && !out.contains(&c_str) {
                            out.push(c_str);
                        }
                    }
                }
            }
            // Replace longest prefixes first so nested paths do not leave fragments behind.
            out.sort_by_key(|p| std::cmp::Reverse(p.len()));
            out
        })
        .as_slice()
}

/// Redacts all host home/data path prefixes without truncating content (safe for UI copy,
/// compiled optics directives, and chat briefs with zero per-call filesystem syscalls).
pub(crate) fn redact_host_paths_unbounded(text: &str) -> String {
    let mut out = text.to_owned();
    for prefix in cached_host_path_prefixes() {
        if out.contains(prefix.as_str()) {
            out = out.replace(prefix.as_str(), "<local>");
        }
    }
    for prefix in ["/var/home/", "/home/", "/Users/", "C:\\Users\\"] {
        while let Some(pos) = out.find(prefix) {
            let after_prefix = pos + prefix.len();
            let user_len = out
                .get(after_prefix..)
                .and_then(|s| {
                    s.find([
                        '/', '\\', ' ', '\t', '\r', '\n', '"', '\'', '`', ')', ']', ',', ';', ':',
                    ])
                })
                .unwrap_or_else(|| out.len().saturating_sub(after_prefix));
            let end = (after_prefix + user_len).min(out.len());
            out.replace_range(pos..end, "<local>");
        }
    }
    out
}

pub(crate) fn redact_host_paths(text: &str) -> String {
    let out = redact_host_paths_unbounded(text);
    let char_count = out.chars().count();
    if char_count > 600 {
        let tail: String = out.chars().skip(char_count - 597).collect();
        format!("...{tail}")
    } else {
        out
    }
}

fn project_relative_display(project_root: &Path, target: &Path) -> String {
    if let Ok(rel) = target.strip_prefix(project_root) {
        return rel.display().to_string();
    }
    if let (Ok(canon_root), Ok(canon_target)) = (
        std::fs::canonicalize(project_root),
        std::fs::canonicalize(target),
    ) && let Ok(rel) = canon_target.strip_prefix(&canon_root)
    {
        return rel.display().to_string();
    }
    target
        .file_name()
        .map_or_else(
            || "workspace".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
}

fn write_confined_json_no_symlink(
    project_root: &Path,
    rel_file: &Path,
    value: &serde_json::Value,
) -> Result<(), vh_codefilm::CodeFilmError> {
    let confined = ConfinedPath::new(project_root, rel_file)?;
    if let Ok(meta) = std::fs::symlink_metadata(confined.as_path())
        && (meta.file_type().is_symlink() || !meta.file_type().is_file())
    {
        return Err(vh_codefilm::CodeFilmError::SandboxRejected(
            "refusing to overwrite symlink or non-regular file in workspace".to_owned(),
        ));
    }
    std::fs::write(confined.as_path(), serde_json::to_string_pretty(value)?)?;
    Ok(())
}

fn ensure_confined_subdir_no_symlink(
    project_root: &Path,
    rel_dir: &Path,
) -> Result<ConfinedPath, vh_codefilm::CodeFilmError> {
    let confined = ConfinedPath::new(project_root, rel_dir)?;
    if let Ok(meta) = std::fs::symlink_metadata(confined.as_path())
        && (meta.file_type().is_symlink() || !meta.file_type().is_dir())
    {
        return Err(vh_codefilm::CodeFilmError::SandboxRejected(
            "refusing symlinked or non-directory workspace path".to_owned(),
        ));
    }
    std::fs::create_dir_all(confined.as_path())?;
    Ok(confined)
}

pub(crate) fn scaffold_engine_workspace(
    engine: VideoEngineKind,
    req: &ScaffoldRequest,
) -> Result<(PathBuf, String), vh_codefilm::CodeFilmError> {
    std::fs::create_dir_all(&req.project_root)?;
    if engine != VideoEngineKind::TalkingHead {
        validate_composition_id(&req.composition_id)?;
    }
    match engine {
        VideoEngineKind::HuashuMotion => {
            let comp_id = validate_composition_id(&req.composition_id)?;
            let rel_parent = Path::new("huashu-motion");
            let _parent = ensure_confined_subdir_no_symlink(&req.project_root, rel_parent)?;
            let rel_dir = rel_parent.join(comp_id);
            let confined_dir = ConfinedPath::new(&req.project_root, &rel_dir)?;
            let adapter = HuashuMotionAdapter::default();
            let om_ready = adapter.engine_root.join("cli").join("om.js").is_file()
                && adapter.node_bin.as_ref().is_some_and(|p| p.is_file());
            if om_ready {
                let out = adapter.new_project(&req.project_root, &rel_dir, None, false)?;
                if !out.ok {
                    return Err(vh_codefilm::CodeFilmError::RenderFailed(format!(
                        "om new exited with {}: {}",
                        out.exit_code,
                        redact_host_paths(out.stderr.trim())
                    )));
                }
                let dir = confined_dir.as_path().to_path_buf();
                let rel_display = project_relative_display(&req.project_root, &dir);
                let msg = format!(
                    "Huashu Motion om.js project ready at {rel_display} (data-om-signature=off)"
                );
                Ok((dir, msg))
            } else {
                let confined = ensure_confined_subdir_no_symlink(&req.project_root, &rel_dir)?;
                let _om_home =
                    ensure_confined_subdir_no_symlink(&req.project_root, Path::new(".om"))?;
                let manifest = serde_json::json!({
                    "engine": "huashu-motion",
                    "composition_id": comp_id,
                    "title": req.title,
                    "subtitle": req.subtitle,
                    "width": req.width,
                    "height": req.height,
                    "fps": req.fps,
                    "duration_secs": req.duration_secs,
                    "data_om_signature": "off"
                });
                write_confined_json_no_symlink(
                    &req.project_root,
                    &rel_dir.join("manifest.json"),
                    &manifest,
                )?;
                let dir = confined.as_path().to_path_buf();
                let rel_display = project_relative_display(&req.project_root, &dir);
                let msg = format!(
                    "Huashu Motion workspace initialized at {rel_display} (install huashu-motion runtime for om.js)"
                );
                Ok((dir, msg))
            }
        }
        VideoEngineKind::HuashuArtMotion => {
            let comp_id = validate_composition_id(&req.composition_id)?;
            let rel_parent = Path::new("huashu-art-motion");
            let _parent = ensure_confined_subdir_no_symlink(&req.project_root, rel_parent)?;
            let rel_dir = rel_parent.join(comp_id);
            let confined_dir = ensure_confined_subdir_no_symlink(&req.project_root, &rel_dir)?;
            for sub in ["stills", "clips", "audio"] {
                ensure_confined_subdir_no_symlink(&req.project_root, &rel_dir.join(sub))?;
            }
            let spec = serde_json::json!({
                "engine": "huashu-art-motion",
                "composition_id": comp_id,
                "title": req.title,
                "subtitle": req.subtitle,
                "style_id": "08_impressionism",
                "grammar_id": "y1_kurzgesagt",
                "theme": "paper",
                "width": req.width,
                "height": req.height,
                "fps": req.fps,
                "duration_secs": req.duration_secs,
                "qa_gates": [
                    "storyboard_lint",
                    "clip_lint",
                    "qa",
                    "subzone_gate",
                    "film_gate",
                    "check_release"
                ]
            });
            write_confined_json_no_symlink(
                &req.project_root,
                &rel_dir.join("spec.json"),
                &spec,
            )?;
            let dir_buf = confined_dir.as_path().to_path_buf();
            let rel_display = project_relative_display(&req.project_root, &dir_buf);
            let msg = format!(
                "Huashu Art Motion workspace ready at {rel_display} (spec.json + stills/clips/audio)"
            );
            Ok((dir_buf, msg))
        }
        VideoEngineKind::HuashuDesign => {
            let comp_id = validate_composition_id(&req.composition_id)?;
            let rel_parent = Path::new("huashu-design");
            let _parent = ensure_confined_subdir_no_symlink(&req.project_root, rel_parent)?;
            let rel_dir = rel_parent.join(comp_id);
            let confined_dir = ensure_confined_subdir_no_symlink(&req.project_root, &rel_dir)?;
            ensure_confined_subdir_no_symlink(&req.project_root, &rel_dir.join("exports"))?;
            ensure_confined_subdir_no_symlink(&req.project_root, Path::new(".huashu-design"))?;
            let brief = serde_json::json!({
                "engine": "huashu-design",
                "composition_id": comp_id,
                "title": req.title,
                "subtitle": req.subtitle,
                "specimen": "ppt/01-neo-swiss-billboard",
                "width": req.width,
                "height": req.height,
                "offline_default": true,
                "mit_safe_only": true
            });
            write_confined_json_no_symlink(
                &req.project_root,
                &rel_dir.join("brief.json"),
                &brief,
            )?;
            let dir_buf = confined_dir.as_path().to_path_buf();
            let rel_display = project_relative_display(&req.project_root, &dir_buf);
            let msg = format!(
                "Huashu Design workspace ready at {rel_display} (offline-first HTML/PPTX/PDF)"
            );
            Ok((dir_buf, msg))
        }
        VideoEngineKind::FFrames => {
            let dir = FFramesAdapter::default().scaffold_project(req)?;
            let rel_display = project_relative_display(&req.project_root, &dir);
            let msg = format!("FFrames (Native Rust) sandbox ready at {rel_display}");
            Ok((dir, msg))
        }
        VideoEngineKind::Remotion21st => {
            let dir = Remotion21stAdapter.scaffold_project(req)?;
            let rel_display = project_relative_display(&req.project_root, &dir);
            let msg = format!("Remotion v4 + 21st.dev sandbox ready at {rel_display}");
            Ok((dir, msg))
        }
        VideoEngineKind::Sculta => {
            let comp_id = validate_composition_id(&req.composition_id)?;
            let rel_parent = Path::new("work").join("3d");
            let _work = ensure_confined_subdir_no_symlink(&req.project_root, Path::new("work"))?;
            let _parent = ensure_confined_subdir_no_symlink(&req.project_root, &rel_parent)?;
            let rel_dir = rel_parent.join(comp_id);
            let confined_dir = ensure_confined_subdir_no_symlink(&req.project_root, &rel_dir)?;
            let manifest = serde_json::json!({
                "engine": "sculta",
                "asset_slug": comp_id,
                "title": req.title,
                "subtitle": req.subtitle,
                "width": req.width,
                "height": req.height,
                "fps": req.fps,
                "duration_secs": req.duration_secs,
                "strict_manifold": true,
                "blend_bridge_disabled": true
            });
            write_confined_json_no_symlink(
                &req.project_root,
                &rel_dir.join("brief.json"),
                &manifest,
            )?;
            let dir_buf = confined_dir.as_path().to_path_buf();
            let rel_display = project_relative_display(&req.project_root, &dir_buf);
            let msg = format!(
                "Sculta 3D CAD workspace ready at {rel_display} (strict manifold GLB + zero-GPU render-video)"
            );
            Ok((dir_buf, msg))
        }
        VideoEngineKind::Hybrid => {
            let dir = Remotion21stAdapter.scaffold_project(req)?;
            let rel_display = project_relative_display(&req.project_root, &dir);
            let msg = format!(
                "Hybrid overlay sandbox ready at {rel_display} (pair with Talking-Head footage in vh-edl)"
            );
            Ok((dir, msg))
        }
        VideoEngineKind::TalkingHead => {
            let deliv =
                ensure_confined_subdir_no_symlink(&req.project_root, Path::new("deliverables"))?;
            let _work = ensure_confined_subdir_no_symlink(&req.project_root, Path::new("work"))?;
            let dir = deliv.as_path().to_path_buf();
            let msg = "Talking-Head polish workspace ready (deliverables/ + work/)".to_owned();
            Ok((dir, msg))
        }
        _ => {
            let dir = Remotion21stAdapter.scaffold_project(req)?;
            let rel_display = project_relative_display(&req.project_root, &dir);
            let msg = format!("{} workspace ready at {rel_display}", engine.label());
            Ok((dir, msg))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave4_decoder_shutdown() {
        let workers: Vec<_> = (0..20)
            .map(|_| {
                let q = JobQueue::new();
                (
                    Arc::downgrade(&q.seek_slot),
                    Arc::downgrade(&q.chat_seek_slot),
                )
            })
            .collect();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while workers
            .iter()
            .any(|(a, b)| a.strong_count() + b.strong_count() != 0)
        {
            assert!(
                std::time::Instant::now() < deadline,
                "decoder workers still alive"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn w4r2_quiet_media_workers() {
        fn priority() -> i32 {
            let out = Command::new("nice").output().unwrap();
            String::from_utf8(out.stdout)
                .unwrap()
                .trim()
                .parse()
                .unwrap()
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("input.mp4");
        let vault = StudioVault::new(tmp.path().to_owned());
        let slug = ProjectSlug::parse("quiet-test").unwrap();
        let mut queue = JobQueue::new();
        queue.guard_config = GuardConfig {
            niceness: 15,
            pause_mb: 3072,
            ..Default::default()
        };
        let baseline = priority();
        let mut failures = vec![];
        // Observe each actual dispatch before running any media, model or provider code.
        macro_rules! check {
            ($method:ident($($arg:expr),* $(,)?)) => {{
                let (tx, rx) = mpsc::channel();
                queue.worker_probe = Some(Arc::new(move || tx.send(priority()).unwrap()));
                queue.$method($($arg),*);
                let observed = rx.recv_timeout(Duration::from_secs(3)).ok();
                if observed != Some((baseline + 15).min(19)) {
                    failures.push((stringify!($method), observed));
                }
            }};
        }
        check!(sync_live_project_watchers(&[(
            slug.clone(),
            tmp.path().to_owned(),
            SystemTime::now(),
        )]));
        check!(spawn_parakeet(vault.clone(), slug.clone(), path.clone()));
        check!(spawn_deliver(
            vault.clone(),
            slug.clone(),
            String::new(),
            vec![]
        ));
        check!(spawn_sync_test(path.clone(), 0.0));
        check!(spawn_whisper_recheck(path.clone(), 0.0));
        check!(spawn_burn_in_captions(
            vault.clone(),
            slug.clone(),
            path.clone(),
            path.clone()
        ));
        check!(spawn_smoke_render_sandbox(vault.clone(), slug.clone()));
        check!(spawn_load_clip_filmstrip(
            slug.clone(), 0, [(String::new(),path.clone(),0.0,1.0)], &HashMap::new()
        ));
        check!(spawn_stitched_waveform(slug.clone(), 0, vec![(path.clone(),0.0,1.0)]));
        check!(spawn_visual_qc(
            vault.clone(),
            slug.clone(),
            0,
            None,
            ProjectTimeline::default()
        ));
        check!(spawn_start_production(
            slug.clone(),
            vh_produce::ProduceConfig {
                project_dir: vault.project_dir(&slug),
                vault_root: tmp.path().to_owned(),
                slug: slug.to_string(),
                engine: EngineKind::Agy,
                model: None,
                jobs: 1,
                only: vec![],
                fixes: std::collections::BTreeMap::new(),
                out_rel: "output.mp4".into(),
                run_check: false,
                burn_captions: false,
                ledger_path: None,
                vh_bin: None,
            }
        ));
        check!(spawn_probe_timeline_clip_duration(
            slug.clone(),
            0,
            String::new(),
            path.clone(),
            false
        ));
        check!(spawn_assemble_storyboard(
            tmp.path().to_owned(),
            slug.clone(),
            HybridStoryboard::starter_hybrid_template("test"),
            0,
            0
        ));
        check!(spawn_load_portraits(vault.clone()));
        check!(spawn_load_media_assets(
            slug.clone(),
            ArtifactHash::of_slice(b"test"),
            path.clone(),
            None,
            tmp.path().to_owned(),
            0
        ));
        check!(spawn_contact_sheet(
            vault.clone(),
            slug.clone(),
            path.clone()
        ));
        check!(spawn_style_teardown(
            vault.clone(),
            slug.clone(),
            path.clone()
        ));
        check!(spawn_automated_blind_critic(
            vault.clone(),
            slug.clone(),
            path.clone(),
            None
        ));
        check!(spawn_copy_recording(
            tmp.path().to_owned(),
            slug.clone(),
            path.clone()
        ));
        check!(spawn_evaluate_scorecard(vault.clone(), slug.clone(), 0));
        check!(spawn_load_media_bin_thumbs(slug.clone(), vec![]));
        check!(spawn_load_chat_media_preview(path, ChatMediaKind::Video));
        check!(spawn_full_doctor(
            0,
            vault,
            queue.guard_config.clone(),
            0
        ));
        assert_eq!(priority(), baseline);
        assert!(failures.is_empty(), "unexpected niceness: {failures:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn w4r2_export_uses_active_ram_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let slug = ProjectSlug::parse("ram-test").unwrap();
        let root = vault.scaffold_project_dirs(&slug).unwrap();
        std::fs::copy(
            fixtures::clip("short-real-2s.mp4"),
            root.join("source.mp4"),
        )
        .unwrap();
        let mut timeline = ProjectTimeline::default();
        timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
            "source.mp4".into(),
            "clip".into(),
            200,
        ));
        let mut queue = JobQueue::new();
        // Quiet only changes the pause threshold. Force a visible critical error
        // without relying on the machine actually being short of RAM.
        queue.guard_config = GuardConfig {
            niceness: 15,
            pause_mb: 3072,
            critical_mb: u64::MAX,
        };
        queue.spawn_timeline_export(
            vault,
            slug,
            "Test".into(),
            timeline,
            vh_edl::ExportOptions::default(),
            vec![],
            vec![],
        );
        queue.guard_config = GuardConfig::default();
        loop {
            match queue.rx.recv_timeout(Duration::from_secs(60)).unwrap() {
                BackgroundJobEvent::ExportFinished { .. } => panic!("render ignored active guard"),
                BackgroundJobEvent::ExportFailed { error, .. } => {
                    assert!(
                        error.contains(&format!("critical threshold {} MiB", u64::MAX)),
                        "{error}"
                    );
                    break;
                }
                _ => {}
            }
        }
    }

    #[test]
    fn delivery_reports_missing_loudness() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let slug = ProjectSlug::parse("delivery-test").unwrap();
        let project = vault.project_dir(&slug);
        std::fs::create_dir_all(&project).unwrap();
        let path = project.join("final.mp4");
        std::fs::write(&path, b"no audio stream").unwrap();
        let sha = vh_media::sha256_file(&path).unwrap();
        let queue = JobQueue::new();
        queue.spawn_deliver(vault, slug, "Test".into(), vec![(path, sha)]);
        let wait = std::time::Duration::from_secs(10);
        assert!(matches!(
            queue.rx.recv_timeout(wait).unwrap(),
            BackgroundJobEvent::Started { .. }
        ));
        assert!(
            matches!(queue.rx.recv_timeout(wait).unwrap(), BackgroundJobEvent::Finished { message, .. } if message.contains("Loudness was unmeasured."))
        );
        let md = std::fs::read_to_string(project.join("HANDOFF.md")).unwrap();
        assert!(
            md.contains("not measured") && !md.contains("-14.0 LUFS"),
            "{md}"
        );
    }

    #[test]
    fn engine_scaffold_labels_and_huashu_workspaces_are_accurate() {
        let slug = ProjectSlug::parse("launch-demo").expect("valid slug");
        for engine in VideoEngineKind::ALL {
            let label = engine_scaffold_label(engine, &slug);
            assert!(label.contains("launch-demo"));
            assert!(!label.contains('\u{2013}') && !label.contains('\u{2014}'));
        }
        assert!(engine_scaffold_label(VideoEngineKind::HuashuMotion, &slug).contains("om.js"));
        assert!(
            engine_scaffold_label(VideoEngineKind::HuashuArtMotion, &slug).contains("53 styles")
        );
        assert!(engine_scaffold_label(VideoEngineKind::HuashuDesign, &slug).contains("PPTX"));
        assert!(engine_scaffold_label(VideoEngineKind::Sculta, &slug).contains("work/3d"));
        assert!(engine_scaffold_label(VideoEngineKind::TalkingHead, &slug).contains("polish"));

        let tmp = tempfile::tempdir().expect("tempdir");
        let base_req = ScaffoldRequest {
            project_root: tmp.path().to_path_buf(),
            composition_id: "comp01".to_owned(),
            title: "Launch Film".to_owned(),
            subtitle: "Studio test".to_owned(),
            width: 1920,
            height: 1080,
            fps: 30,
            duration_secs: 8.0,
            tokens: DesignTokenSet::default(),
        };

        let (art_dir, art_msg) =
            scaffold_engine_workspace(VideoEngineKind::HuashuArtMotion, &base_req)
                .expect("scaffold huashu art");
        assert!(art_dir.join("spec.json").is_file());
        assert!(art_dir.join("stills").is_dir());
        assert!(art_msg.contains("huashu-art-motion/comp01"));
        assert!(!art_msg.contains("/var/home/"));
        assert!(!art_msg.contains("/tmp/"));

        let (des_dir, des_msg) =
            scaffold_engine_workspace(VideoEngineKind::HuashuDesign, &base_req)
                .expect("scaffold huashu design");
        assert!(des_dir.join("brief.json").is_file());
        assert!(des_dir.join("exports").is_dir());
        assert!(des_msg.contains("huashu-design/comp01"));
        assert!(!des_msg.contains("/var/home/"));

        let (th_dir, th_msg) =
            scaffold_engine_workspace(VideoEngineKind::TalkingHead, &base_req)
                .expect("scaffold talking head");
        assert!(th_dir.is_dir());
        assert!(tmp.path().join("work").is_dir());
        assert!(th_msg.contains("Talking-Head"));
        assert!(!th_msg.contains("/var/home/"));

        let (sc_dir, sc_msg) =
            scaffold_engine_workspace(VideoEngineKind::Sculta, &base_req)
                .expect("scaffold sculta");
        assert!(sc_dir.join("brief.json").is_file());
        assert!(sc_msg.contains("work/3d/comp01"));
        assert!(!sc_msg.contains("/var/home/"));

        // Reject path traversal in composition_id for ALL composition-based engines.
        let mut bad_req = base_req.clone();
        bad_req.composition_id = "../escape".to_owned();
        for engine in [
            VideoEngineKind::HuashuMotion,
            VideoEngineKind::HuashuArtMotion,
            VideoEngineKind::HuashuDesign,
            VideoEngineKind::FFrames,
            VideoEngineKind::Remotion21st,
            VideoEngineKind::Sculta,
            VideoEngineKind::Hybrid,
        ] {
            assert!(
                scaffold_engine_workspace(engine, &bad_req).is_err(),
                "must reject traversal for {engine:?}"
            );
        }

        // Verify host path redaction strips /var/home and /home prefixes cleanly.
        let leaked = "Error at `/var/home/alice/Desktop/Clipnic Studio/file.js`: fail";
        let redacted = redact_host_paths(leaked);
        assert!(!redacted.contains("/var/home/"));
        assert!(!redacted.contains("alice"));

        // Reject symlink overwrite inside pre-existing workspace directory.
        #[cfg(unix)]
        {
            let outside_secret = tmp.path().join("outside-target.json");
            std::fs::write(&outside_secret, "KEEP").expect("write outside");
            let pre_dir = tmp.path().join("huashu-design").join("symcomp");
            std::fs::create_dir_all(&pre_dir).expect("mkdir pre");
            std::os::unix::fs::symlink(&outside_secret, pre_dir.join("brief.json"))
                .expect("symlink brief");
            let mut sym_req = base_req;
            sym_req.composition_id = "symcomp".to_owned();
            assert!(scaffold_engine_workspace(VideoEngineKind::HuashuDesign, &sym_req).is_err());
            assert_eq!(
                std::fs::read_to_string(&outside_secret).expect("read outside"),
                "KEEP"
            );

            let pre_sculta_dir = tmp.path().join("work").join("3d").join("symcomp");
            std::fs::create_dir_all(&pre_sculta_dir).expect("mkdir pre sculta");
            std::os::unix::fs::symlink(&outside_secret, pre_sculta_dir.join("brief.json"))
                .expect("symlink sculta brief");
            assert!(scaffold_engine_workspace(VideoEngineKind::Sculta, &sym_req).is_err());
            assert_eq!(
                std::fs::read_to_string(&outside_secret).expect("read outside"),
                "KEEP"
            );
        }
    }

    #[test]
    fn live_asset_watcher_is_idle_zero_hz_symlink_safe_and_detects_stable_stills() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("Projects/Active/live-demo");
        std::fs::create_dir_all(proj.join("stills")).expect("mkdir stills");
        std::fs::create_dir_all(proj.join("work/showcase-10s/assets")).expect("mkdir assets");
        std::fs::create_dir_all(proj.join("deliverables")).expect("mkdir deliverables");
        std::fs::create_dir_all(proj.join("work/node_modules/pkg")).expect("mkdir node_modules");

        // Classification sanity checks.
        assert_eq!(
            classify_live_project_file(Path::new("stills/beat-01.png")),
            Some(LiveAgentAssetKind::Still)
        );
        assert_eq!(
            classify_live_project_file(Path::new("work/showcase-10s/spec.png")),
            Some(LiveAgentAssetKind::Still)
        );
        assert_eq!(
            classify_live_project_file(Path::new("work/showcase-10s/assets/score-144bpm.wav")),
            Some(LiveAgentAssetKind::Audio)
        );
        assert_eq!(
            classify_live_project_file(Path::new("deliverables/showcase.mp4")),
            Some(LiveAgentAssetKind::Video)
        );
        assert_eq!(
            classify_live_project_file(Path::new("work/timeline.json")),
            Some(LiveAgentAssetKind::TimelineJson)
        );
        assert_eq!(
            classify_live_project_file(Path::new("work/.vh-stage-123.mp4")),
            None
        );

        // Symlinked file inside stills/ must be rejected by scan_live_project_tree.
        #[cfg(unix)]
        {
            let outside = tmp.path().join("outside.png");
            std::fs::write(&outside, b"fake").expect("write outside");
            std::os::unix::fs::symlink(&outside, proj.join("stills/escape.png"))
                .expect("symlink escape");
            std::fs::write(proj.join("work/node_modules/pkg/still-ignored.png"), b"fake")
                .expect("write ignored");
            let scanned = scan_live_project_tree(&proj);
            assert!(
                !scanned.iter().any(|(_, rel, _, _)| rel == Path::new("stills/escape.png")),
                "symlinked still must never be scanned"
            );
            assert!(
                !scanned
                    .iter()
                    .any(|(_, rel, _, _)| rel.to_string_lossy().contains("node_modules")),
                "node_modules must be skipped"
            );
        }

        // Start watcher strictly while active, write a real 2x2 PNG, wait for stability, then stop to 0 Hz.
        let mut queue = JobQueue::new();
        assert_eq!(queue.live_watcher_count(), 0);

        let slug = ProjectSlug::parse("live-demo").expect("slug");
        let started = SystemTime::now();
        queue.sync_live_project_watchers(&[(slug.clone(), proj.clone(), started)]);
        assert_eq!(queue.live_watcher_count(), 1);

        let mut png_bytes = Vec::new();
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([240, 240, 240, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .expect("encode png");
        let still_path = proj.join("stills/beat-01.png");
        std::fs::write(&still_path, &png_bytes).expect("write still");

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut detected_still = false;
        while Instant::now() < deadline {
            for ev in queue.poll_events(None) {
                if let BackgroundJobEvent::LiveAgentAssetDetected {
                    slug: ev_slug,
                    kind: LiveAgentAssetKind::Still,
                    path,
                    preview_image,
                    ..
                } = ev
                    && ev_slug == slug
                    && path == still_path
                    && preview_image.is_some()
                {
                    detected_still = true;
                }
            }
            if detected_still {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(detected_still, "watcher should detect stable still off-thread");

        // Going idle stops all watcher threads immediately.
        queue.sync_live_project_watchers(&[]);
        assert_eq!(queue.live_watcher_count(), 0);
    }

    #[test]
    fn redact_host_paths_preserves_trailing_600_chars_and_frame_decode_counter_clears() {
        let prefix = "ffmpeg banner noise ".repeat(60);
        let tail_err = "Invalid filtergraph at /var/home/alice/proj/clip.mp4: exit 234";
        let combined = format!("{prefix}{tail_err}");
        let redacted = redact_host_paths(&combined);
        assert!(redacted.starts_with("..."), "expected leading ellipsis: {redacted}");
        assert!(
            redacted.chars().count() <= 600,
            "expected <= 600 chars, got {}",
            redacted.chars().count()
        );
        assert!(redacted.contains("exit 234"), "tail error must survive: {redacted}");
        assert!(!redacted.contains("/var/home/"), "host path must be redacted: {redacted}");
        assert!(!redacted.contains("alice"), "username must be redacted: {redacted}");

        // Verify pending_frame_decodes transitions back to 0 even when decode fails on missing file.
        let queue = JobQueue::new();
        let slug = ProjectSlug::parse("decode-check").expect("slug");
        queue.request_frame_filtered(
            slug,
            PathBuf::from("/nonexistent-vh-frame-test.mp4"),
            0,
            640,
            None,
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while queue.has_pending_frame_decodes() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(
            !queue.has_pending_frame_decodes(),
            "pending_frame_decodes must decrement to 0 via RAII guard after worker finishes"
        );
    }

    #[test]
    fn offthread_storyboard_load_save_assemble_and_ghost_dir_guard_work() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault_root = tmp.path().to_path_buf();
        let slug = ProjectSlug::parse("hybrid-job-test").expect("valid slug");
        let proj_dir = vault_root.join("Projects/Active").join(slug.as_str());
        std::fs::create_dir_all(proj_dir.join("inputs")).expect("mkdir inputs");

        // Write two real 2x2 PNG carriers inside project inputs/.
        let mut png_bytes = Vec::new();
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([28, 30, 34, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .expect("encode png");
        std::fs::write(proj_dir.join("inputs/hero.png"), &png_bytes).expect("write hero");
        std::fs::write(proj_dir.join("inputs/ui.png"), &png_bytes).expect("write ui");

        let mut sb = HybridStoryboard::starter_hybrid_template("Job Test");
        sb.shots.truncate(2);
        sb.shots[0].carrier_source_path = Some("inputs/hero.png".to_owned());
        sb.shots[1].carrier = vh_core::VisualCarrierKind::RealProductCapture;
        sb.shots[1].carrier_source_path = Some("inputs/ui.png".to_owned());

        let mut queue = JobQueue::new();
        queue.spawn_save_storyboard(vault_root.clone(), slug.clone(), sb.clone(), 1);
        let save_deadline = Instant::now() + Duration::from_secs(3);
        let mut saved_ok = false;
        while Instant::now() < save_deadline {
            for ev in queue.poll_events(None) {
                if let BackgroundJobEvent::StoryboardSaved {
                    slug: ev_slug,
                    generation: 1,
                    validation,
                    error,
                } = ev
                    && ev_slug == slug
                {
                    assert!(error.is_none(), "save error: {error:?}");
                    assert!(
                        validation.as_ref().is_some_and(|v| v.ok),
                        "expected valid report on disk"
                    );
                    saved_ok = true;
                }
            }
            if saved_ok {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(saved_ok, "storyboard must save off-thread");

        queue.spawn_assemble_storyboard(vault_root.clone(), slug.clone(), sb.clone(), 1, 1);
        let asm_deadline = Instant::now() + Duration::from_secs(5);
        let mut assembled_ok = false;
        while Instant::now() < asm_deadline {
            for ev in queue.poll_events(None) {
                if let BackgroundJobEvent::StoryboardAssembled {
                    slug: ev_slug,
                    assembly_id: 1,
                    result,
                    ..
                } = ev
                    && ev_slug == slug
                {
                    let payload = result.expect("off-thread assembly must succeed");
                    assert_eq!(payload.summary.v1_clip_count, 2);
                    assert_eq!(payload.summary.caption_count, 2);
                    assert_eq!(payload.resolved_video_clips.len(), 2);
                    assert!(payload.first_preview_media.is_some());
                    let hist = payload
                        .timeline_history
                        .expect("assembled timeline history must load off-thread");
                    assert_eq!(hist.current.timeline.video_clips.len(), 2);
                    assembled_ok = true;
                }
            }
            if assembled_ok {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(assembled_ok, "storyboard must assemble off-thread");

        // Concurrent saves across two different projects must NEVER cancel Project A when Project B saves!
        let slug_b = ProjectSlug::parse("hybrid-job-test-b").expect("valid slug B");
        let proj_dir_b = vault_root.join("Projects/Active").join(slug_b.as_str());
        std::fs::create_dir_all(proj_dir_b.join("inputs")).expect("mkdir inputs B");
        let mut sb_a2 = sb.clone();
        sb_a2.title = "Project A Kept".to_owned();
        let mut sb_b = sb.clone();
        sb_b.title = "Project B Kept".to_owned();
        queue.spawn_save_storyboard(vault_root.clone(), slug.clone(), sb_a2, 5);
        queue.spawn_save_storyboard(vault_root.clone(), slug_b.clone(), sb_b, 7);
        let cross_deadline = Instant::now() + Duration::from_secs(3);
        let (mut saw_a, mut saw_b) = (false, false);
        while Instant::now() < cross_deadline && !(saw_a && saw_b) {
            for ev in queue.poll_events(None) {
                if let BackgroundJobEvent::StoryboardSaved {
                    slug: ev_slug,
                    error,
                    ..
                } = ev
                {
                    assert!(error.is_none(), "save failed: {error:?}");
                    if ev_slug == slug {
                        saw_a = true;
                    } else if ev_slug == slug_b {
                        saw_b = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(saw_a && saw_b, "both project A and project B saves must complete");
        assert_eq!(load_storyboard(&proj_dir).expect("load A").title, "Project A Kept");
        assert_eq!(load_storyboard(&proj_dir_b).expect("load B").title, "Project B Kept");

        // Deleted project must reject save without resurrecting any ghost directory.
        let ghost_slug = ProjectSlug::parse("deleted-ghost").expect("valid slug");
        let ghost_dir = vault_root.join("Projects/Active").join(ghost_slug.as_str());
        assert!(!ghost_dir.exists());
        queue.spawn_save_storyboard(vault_root.clone(), ghost_slug.clone(), sb, 9);
        let ghost_deadline = Instant::now() + Duration::from_secs(2);
        let mut got_err = false;
        while Instant::now() < ghost_deadline {
            for ev in queue.poll_events(None) {
                if let BackgroundJobEvent::StoryboardSaved {
                    slug: ev_slug,
                    error,
                    ..
                } = ev
                    && ev_slug == ghost_slug
                {
                    assert!(error.is_some());
                    got_err = true;
                }
            }
            if got_err {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(got_err, "deleted project save must report error");
        assert!(
            !ghost_dir.exists(),
            "off-thread save must never resurrect deleted project directories"
        );
    }
}

#[cfg(test)]
#[path = "../../vh-timeline/tests/support/large.rs"]
mod large_fixture;

#[test]
fn reads_large_timeline_after_fifty_edits() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    large_fixture::seed(root);
    let (h, _) = load_assembled_timeline_bounded(root);
    assert_eq!(h.expect("history").undo_count(), 50);
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn disk_regression_import_limit() {
    const CHILD: &str = "CLIPNIC_IMPORT_TEST_ROOT";
    let Some(root) = std::env::var_os(CHILD) else {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("source.mp4"), [0; 4096]).unwrap();
        let output = std::process::Command::new("bash")
            .args(["-c", r#"ulimit -f 1 && exec "$@""#, "limit"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "jobs::disk_regression_import_limit"])
            .env(CHILD, tmp.path())
            .output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    };
    vh_core::fs::ignore_file_size_signal();
    let root = PathBuf::from(root);
    let src = root.join("source.mp4");
    let project = root.join("project");
    let error = copy_recording_into_inputs(&project, &src).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::FileTooLarge);
    assert_eq!(std::fs::read_dir(project.join("inputs")).unwrap().count(), 0);
}

#[cfg(test)]
mod w5_tests {
    use super::*;

    fn dispatches(film: bool, limit: usize) {
        let mut queue = JobQueue::new();
        let (tx, rx) = std::sync::mpsc::channel();
        queue.worker_probe = Some(Arc::new(move || {
            let _ = tx.send(());
        }));
        let slug = ProjectSlug::parse("media-test").unwrap();
        for i in 0..30 {
            if film {
                let clips = (0..30).map(|j| {
                    (
                        j.to_string(),
                        format!("a{}", if limit == 1 { 0 } else { j }).into(),
                        0.,
                        1.,
                    )
                });
                queue.spawn_load_clip_filmstrip(slug.clone(), i, clips, &HashMap::new());
            } else {
                queue.spawn_stitched_waveform(slug.clone(), i, vec![("a".into(), 0., 1.)]);
            }
        }
        queue.worker_probe = None;
        let count = rx.iter().count();
        assert_eq!(count, limit);
    }

    #[test]
    fn w5_strip_worker_bound() {
        dispatches(true, 2);
    }
    #[test]
    fn w5_strip_duplicates() {
        dispatches(true, 1);
    }
    #[test]
    fn media_queue_waveform_overwrite_invalidates_same_cuts() {
        let mut queue = JobQueue::new();
        queue.worker_probe = Some(Arc::new(|| {}));
        let slug = ProjectSlug::parse("media-test").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let submit = || queue.spawn_stitched_waveform(slug.clone(), 1, vec![(path.clone(), 0., 1.)]);
        let current = || queue.waves.lock().unwrap().latest.as_ref().unwrap().cuts.clone();
        std::fs::write(&path, b"old").unwrap();
        submit();
        let first = current();
        submit();
        assert!(Arc::ptr_eq(&first, &current()));
        std::fs::write(&path, b"replacement").unwrap();
        submit();
        assert!(!Arc::ptr_eq(&first, &current()), "reused obsolete waveform request");
    }

    #[test]
    fn w5_audio_revisions() {
        dispatches(false, 1);
    }
    #[test]
    fn w5_replace_pending_and_reuse_finished() {
        let mut queue = JobQueue::new();
        queue.worker_probe = Some(Arc::new(|| {}));
        let slug = ProjectSlug::parse("media-test").unwrap();
        let clips = |prefix: &str| {
            (0..30)
                .map(|i| (i.to_string(), PathBuf::from(format!("{prefix}{i}")), 0., 1.))
                .collect::<Vec<_>>()
        };
        queue.spawn_load_clip_filmstrip(slug.clone(), 9, clips("old"), &HashMap::new());
        queue.spawn_load_clip_filmstrip(slug.clone(), 8, clips("new"), &HashMap::new());
        {
            let mut pool = queue.strips.lock().unwrap();
            assert_eq!(pool.waiting.len(), 30);
            assert_eq!(pool.waiting[0].0, PathBuf::from("new0"));
            assert!(
                pool.waiting
                    .iter()
                    .all(|key| key.0.to_string_lossy().starts_with("new"))
            );
            let done = pool.waiting.pop_front().unwrap();
            pool.ready.insert(done, Vec::new());
        }
        queue.spawn_load_clip_filmstrip(slug, 10, clips("new"), &HashMap::new());
        assert_eq!(queue.strips.lock().unwrap().waiting.len(), 29);
        assert!(matches!(
            queue.rx.try_recv(),
            Ok(BackgroundJobEvent::FilmstripReady { revision: 10, .. })
        ));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn w5_superseded_decode_is_reaped_before_next_launch() {
    use std::os::unix::fs::PermissionsExt as _;
    if std::env::var_os("W5_DECODER").is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("ffmpeg");
        std::fs::write(
            &exe,
            r#"#!/bin/sh
echo run >> calls
case "$*" in
  *old.wav*) echo $$ > pid; exec /usr/bin/sleep 5 ;;
  *) read -r old < pid; if kill -0 "$old" 2>/dev/null; then echo yes > overlap; fi ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "jobs::w5_superseded_decode_is_reaped_before_next_launch",
                "--nocapture",
            ])
            .current_dir(tmp.path())
            .env("PATH", tmp.path())
            .env("W5_DECODER", "1")
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("calls"))
                .unwrap()
                .lines()
                .count(),
            2
        );
        return;
    }
    for name in ["old.wav", "new.wav"] {
        std::fs::write(name, []).unwrap();
    }
    let queue = JobQueue::new();
    let slug = ProjectSlug::parse("cancel").unwrap();
    queue.spawn_stitched_waveform(slug.clone(), 1, vec![("old.wav".into(), 0., 1.); 96]);
    let start = Instant::now();
    while !Path::new("pid").exists() {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
    }
    queue.spawn_stitched_waveform(slug, 2, vec![("new.wav".into(), 0., 1.)]);
    assert!(matches!(
        queue.rx.recv_timeout(Duration::from_secs(6)),
        Ok(BackgroundJobEvent::StitchedWaveformReady { revision: 2, .. })
    ));
    assert!(!Path::new("overlap").exists(), "two live decoders");
}

#[cfg(test)]
pub(crate) mod fixtures;
#[cfg(test)]
mod gap_attack_cache_keys;
#[cfg(test)]
mod gap_attack_fixtures;
