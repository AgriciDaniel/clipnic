pub mod mcp2;

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read as _, Write};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;
use thiserror::Error;
use vh_core::{
    ClientRequestId, CriticStatus, IPC_SCHEMA_VERSION, IpcEnvelope, IpcRequest, IpcResponse,
    ProjectSlug, StudioEvent,
};
use vh_ledger::Ledger;
use vh_timeline::{OverlayKind, TimelineHistory, TimelineOp};
use vh_vault::StudioVault;

const MAX_RECENT_BUS_EVENTS: usize = 256;
const MAX_IPC_LINE_BYTES: usize = 262_144;
const MAX_VAULT_SEARCH_FILES: usize = 500;
const MAX_VAULT_SEARCH_FILE_BYTES: u64 = 256 * 1024;
const MAX_VAULT_SEARCH_RESULTS: usize = 20;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("peer credential rejected: expected uid {expected}, got {actual}")]
    PeerUidMismatch { expected: u32, actual: u32 },

    #[error("ledger error: {0}")]
    Ledger(#[from] vh_ledger::LedgerError),
}

#[derive(Debug, Default)]
struct EventBusState {
    seq: u64,
    recent_events: VecDeque<(u64, StudioEvent)>,
    subscribers: Vec<mpsc::Sender<StudioEvent>>,
}

#[derive(Debug, Default)]
struct EventBusInner {
    state: Mutex<EventBusState>,
    cvar: Condvar,
}

/// Shared live event bus bridging `clipnic-mcp` IPC calls and the desktop UI.
///
/// Supports non-blocking `mpsc::Sender<StudioEvent>` pushes into the GPUI app
/// and `Condvar`-backed wakeups for blocking `HubWait` calls.
#[derive(Debug, Clone, Default)]
pub struct StudioEventBus {
    inner: Arc<EventBusInner>,
}

impl StudioEventBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attaches an external `mpsc::Sender<StudioEvent>` (such as a GPUI bridge channel).
    pub fn attach_sender(&self, sender: mpsc::Sender<StudioEvent>) {
        if let Ok(mut guard) = self.inner.state.lock() {
            guard.subscribers.push(sender);
        }
    }

    /// Creates a new subscriber channel receiving every published `StudioEvent`.
    pub fn subscribe(&self) -> mpsc::Receiver<StudioEvent> {
        let (sender, receiver) = mpsc::channel();
        self.attach_sender(sender);
        receiver
    }

    /// Publishes a `StudioEvent`, fans out to live subscribers, and wakes any `HubWait` waiters.
    pub fn publish(&self, event: StudioEvent) -> u64 {
        let seq = {
            let Ok(mut guard) = self.inner.state.lock() else {
                return 0;
            };
            guard.seq = guard.seq.saturating_add(1);
            let next_seq = guard.seq;
            if guard.recent_events.len() >= MAX_RECENT_BUS_EVENTS {
                guard.recent_events.pop_front();
            }
            guard
                .subscribers
                .retain(|sub| sub.send(event.clone()).is_ok());
            guard.recent_events.push_back((next_seq, event));
            next_seq
        };
        self.inner.cvar.notify_all();
        seq
    }

    /// Signals that human studio state changed (such as a new annotation, approval
    /// decision, or question answer) to wake any blocked `HubWait` caller immediately.
    pub fn notify_change(&self) -> u64 {
        let seq = {
            let Ok(mut guard) = self.inner.state.lock() else {
                return 0;
            };
            guard.seq = guard.seq.saturating_add(1);
            guard.seq
        };
        self.inner.cvar.notify_all();
        seq
    }

    pub fn current_seq(&self) -> u64 {
        self.inner
            .state
            .lock()
            .map_or(0, |guard| guard.seq)
    }

    /// Blocks on the bus `Condvar` until `seq > since_seq` or `timeout` expires.
    /// Returns `(latest_seq, woke_by_event)`.
    pub fn wait_for_change(&self, since_seq: u64, timeout: Duration) -> (u64, bool) {
        let Ok(guard) = self.inner.state.lock() else {
            return (since_seq, false);
        };
        let result = self
            .inner
            .cvar
            .wait_timeout_while(guard, timeout, |st| st.seq <= since_seq);
        match result {
            Ok((st, _)) => (st.seq, st.seq > since_seq),
            Err(poisoned) => {
                let st = poisoned.into_inner().0;
                (st.seq, st.seq > since_seq)
            }
        }
    }

    /// Returns all buffered `StudioEvent`s recorded strictly after `since_seq`.
    pub fn events_since(&self, since_seq: u64) -> Vec<StudioEvent> {
        self.inner.state.lock().map_or_else(
            |_| Vec::new(),
            |guard| {
                guard
                    .recent_events
                    .iter()
                    .filter(|(seq, _)| *seq > since_seq)
                    .map(|(_, ev)| ev.clone())
                    .collect()
            },
        )
    }
}

#[test]
#[cfg(unix)]
fn w1r_vault_sockets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let other = root.join("second");
    std::fs::create_dir(&other).unwrap();
    let first = vault_socket_name(root);
    assert_eq!(first, vault_socket_name(&other.join("..")));
    assert_ne!(first, vault_socket_name(&other));
    let a = dir.path().join(first);
    let b = dir.path().join(vault_socket_name(&other));
    let _first = bind_secure_socket(&a).unwrap();
    let _second = bind_secure_socket(&b).unwrap();
}

#[cfg(test)]
use vh_core::ipc::vault_socket_name;
pub use vh_core::ipc::{default_socket_path, socket_path_for_vault};

/// Verifies Linux `SO_PEERCRED` matches our current effective UID.
#[cfg(target_os = "linux")]
pub fn verify_peer_uid(stream: &UnixStream) -> Result<u32, IpcError> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `getsockopt` with `SO_PEERCRED` writes into a valid `libc::ucred` struct of size `len`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::from_mut(&mut cred).cast::<libc::c_void>(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(IpcError::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: `geteuid` has no preconditions and always succeeds.
    let expected = unsafe { libc::geteuid() };
    if cred.uid != expected {
        return Err(IpcError::PeerUidMismatch {
            expected,
            actual: cred.uid,
        });
    }
    Ok(cred.uid)
}

#[cfg(target_os = "macos")]
pub fn verify_peer_uid(stream: &UnixStream) -> Result<u32, IpcError> {
    let (mut actual, mut group) = (0, 0);
    // SAFETY: the stream owns the descriptor and both outputs are writable.
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &raw mut actual, &raw mut group) } != 0 {
        return Err(IpcError::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: geteuid has no preconditions.
    let expected = unsafe { libc::geteuid() };
    if actual != expected {
        return Err(IpcError::PeerUidMismatch { expected, actual });
    }
    Ok(actual)
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
pub fn verify_peer_uid(_: &UnixStream) -> Result<u32, IpcError> {
    Err(IpcError::Io(std::io::ErrorKind::Unsupported.into()))
}

/// Binds a `0600` Unix domain socket (zero TCP ports, zero browser CSRF or DNS rebinding).
#[cfg(unix)]
pub fn bind_secure_socket(path: &Path) -> Result<UnixListener, IpcError> {
    use std::io::ErrorKind;
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    // Different vaults can resolve to the same socket. Serialize stale checks
    // through bind so two starters cannot unlink each other's fresh listener.
    let directory = std::fs::File::open(parent)?;
    directory.lock()?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => match UnixStream::connect(path) {
            Ok(_) => return Err(std::io::Error::from(ErrorKind::AddrInUse).into()),
            Err(err) if err.kind() == ErrorKind::ConnectionRefused => {
                let current = std::fs::symlink_metadata(path)?;
                if (current.dev(), current.ino()) != (meta.dev(), meta.ino()) {
                    return Err(std::io::Error::from(ErrorKind::AddrInUse).into());
                }
                std::fs::remove_file(path)?;
            }
            Err(err) => return Err(err.into()),
        },
        Ok(_) => return Err(std::io::Error::from(ErrorKind::AddrInUse).into()),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

#[test]
#[cfg(unix)]
fn h8_live_socket_survives_second_bind() {
    use std::os::unix::fs::MetadataExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ipc");
    let _first = bind_secure_socket(&path).unwrap();
    let inode = path.metadata().unwrap().ino();
    assert!(bind_secure_socket(&path).is_err());
    assert_eq!(path.metadata().unwrap().ino(), inode);
    UnixStream::connect(path).unwrap();
}

#[test]
#[cfg(unix)]
fn h8_only_stale_sockets_are_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ipc");
    drop(UnixListener::bind(&path).unwrap());
    // A process started by another test holds a copy of the listener until it runs its program.
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while UnixStream::connect(&path).is_ok() {
        assert!(std::time::Instant::now() < limit, "the closed listener still answers");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let _replacement = bind_secure_socket(&path).unwrap();
    UnixStream::connect(&path).unwrap();

    let file = dir.path().join("file");
    std::fs::write(&file, "keep").unwrap();
    assert!(bind_secure_socket(&file).is_err());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "keep");
}

/// Backwards-compatible request handler without a live `StudioEventBus`.
pub fn handle_request(vault: &StudioVault, req: IpcRequest) -> IpcResponse {
    handle_request_with_bus(vault, req, None)
}

/// Result of opening the studio SQLite ledger for a read-only operation.
pub(crate) enum ReadOnlyLedgerOpen {
    /// Opened read-write (`Ledger::open`).
    ReadWrite(Ledger),
    /// Opened strictly read-only (`Ledger::open_read_only`) after read-write failed.
    ReadOnly(Ledger),
    /// DB file does not exist and parent directory is not writable (read-only sandbox).
    MissingOnReadOnlyVault,
    /// DB file exists (or cannot be inspected) and neither read-write nor read-only open succeeded.
    Unavailable,
}

pub(crate) fn open_ledger_for_read(path: &Path) -> ReadOnlyLedgerOpen {
    if let Ok(ledger) = Ledger::open(path) {
        return ReadOnlyLedgerOpen::ReadWrite(ledger);
    }
    match std::fs::symlink_metadata(path) {
        Ok(_) => match Ledger::open_read_only(path) {
            Ok(ledger) => ReadOnlyLedgerOpen::ReadOnly(ledger),
            Err(_) => ReadOnlyLedgerOpen::Unavailable,
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ReadOnlyLedgerOpen::MissingOnReadOnlyVault
        }
        Err(_) => ReadOnlyLedgerOpen::Unavailable,
    }
}

/// Handles a single verified IPC request against the studio vault `SQLite` `WAL` ledger
/// and optionally pushes live `StudioEvent`s onto `bus`.
pub fn handle_request_with_bus(
    vault: &StudioVault,
    req: IpcRequest,
    bus: Option<&StudioEventBus>,
) -> IpcResponse {
    match req {
        IpcRequest::HubStatus => match open_ledger_for_read(&vault.ledger_path()) {
            ReadOnlyLedgerOpen::ReadWrite(ledger) | ReadOnlyLedgerOpen::ReadOnly(ledger) => {
                match ledger.list_projects() {
                    Ok(projects) => IpcResponse::ok(serde_json::json!({
                        "projects": projects,
                        "vault": vault.root(),
                        "read_only": ledger.is_read_only(),
                    })),
                    Err(e) => IpcResponse::err(e.to_string()),
                }
            }
            ReadOnlyLedgerOpen::MissingOnReadOnlyVault => IpcResponse::ok(serde_json::json!({
                "projects": [],
                "vault": vault.root(),
                "read_only": true,
            })),
            ReadOnlyLedgerOpen::Unavailable => IpcResponse::err("ledger unavailable"),
        },
        IpcRequest::HubPlan {
            project_slug,
            scenes,
        } => match Ledger::open(&vault.ledger_path()) {
            Ok(mut ledger) => {
                match ledger.upsert_scene_cards(&project_slug, &scenes, &ClientRequestId::generate())
                {
                    Ok(seq) => {
                        let scene_count = scenes.len();
                        if let Some(event_bus) = bus {
                            event_bus.publish(StudioEvent::PlanUpdated {
                                project_slug,
                                scene_count,
                            });
                        }
                        IpcResponse::ok(serde_json::json!({
                            "ledger_seq": seq,
                            "scene_count": scene_count,
                        }))
                    }
                    Err(e) => IpcResponse::err(e.to_string()),
                }
            }
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::HubLive {
            project_slug,
            preview_path,
            artifact_sha256,
        } => {
            let proj_dir = vault.project_dir(&project_slug);
            if let Err(reason) = validate_confined_op_path(&proj_dir, Path::new(&preview_path)) {
                return IpcResponse::err(reason);
            }
            if let Some(event_bus) = bus {
                event_bus.publish(StudioEvent::PreviewReady {
                    project_slug: project_slug.clone(),
                    preview_path: preview_path.clone(),
                    artifact_sha256,
                    engine_kind: None,
                });
            }
            IpcResponse::ok(serde_json::json!({
                "project_slug": project_slug,
                "preview_path": preview_path,
                "artifact_sha256": artifact_sha256,
                "reloaded": true,
                "notified_gui": bus.is_some(),
            }))
        }
        IpcRequest::HubAsk {
            project_slug,
            question,
            options,
        } => match Ledger::open(&vault.ledger_path()) {
            Ok(mut ledger) => match ledger.ask_question(
                &project_slug,
                &question,
                &options,
                &ClientRequestId::generate(),
            ) {
                Ok(rec) => {
                    if let Some(event_bus) = bus {
                        event_bus.publish(StudioEvent::QuestionAsked {
                            project_slug,
                            question_id: rec.question_id.clone(),
                        });
                    }
                    IpcResponse::ok(serde_json::json!({
                        "question": rec,
                        "queued_for_human": true,
                    }))
                }
                Err(e) => IpcResponse::err(e.to_string()),
            },
            Err(e) => IpcResponse::err(e.to_string()),
        },
        IpcRequest::HubWait {
            project_slug,
            timeout_ms,
        } => {
            let clamped_ms = timeout_ms.min(100_000);
            let (woke_by_event, events) = if let Some(event_bus) = bus
                && clamped_ms > 0
            {
                let since_seq = event_bus.current_seq();
                let (_, woke) =
                    event_bus.wait_for_change(since_seq, Duration::from_millis(clamped_ms));
                let delta = event_bus.events_since(since_seq);
                (woke, delta)
            } else {
                (false, Vec::new())
            };

            match open_ledger_for_read(&vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(ledger) | ReadOnlyLedgerOpen::ReadOnly(ledger) => {
                    let open_notes = ledger.list_annotations(&project_slug).unwrap_or_default();
                    let approvals = ledger.list_approvals(&project_slug).unwrap_or_default();
                    let questions = ledger.list_questions(&project_slug).unwrap_or_default();
                    let latest_critic = ledger
                        .latest_critic_verdict(&project_slug)
                        .ok()
                        .flatten();
                    IpcResponse::ok(serde_json::json!({
                        "project_slug": project_slug,
                        "timeout_ms": clamped_ms,
                        "woke_by_event": woke_by_event,
                        "events": events,
                        "open_annotations": open_notes,
                        "approvals": approvals,
                        "questions": questions,
                        "latest_critic_verdict": latest_critic,
                    }))
                }
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault => IpcResponse::ok(serde_json::json!({
                    "project_slug": project_slug,
                    "timeout_ms": clamped_ms,
                    "woke_by_event": woke_by_event,
                    "events": events,
                    "open_annotations": [],
                    "approvals": [],
                    "questions": [],
                    "latest_critic_verdict": null,
                })),
                ReadOnlyLedgerOpen::Unavailable => IpcResponse::err("ledger unavailable"),
            }
        }
        IpcRequest::SubmitCriticVerdict {
            project_slug,
            artifact_sha256,
            verdict,
        } => {
            let proj_dir = vault.project_dir(&project_slug);
            if let Some(ref cs) = verdict.contact_sheet_path
                && let Err(reason) = validate_confined_op_path(&proj_dir, Path::new(cs))
            {
                return IpcResponse::err(reason);
            }
            match Ledger::open(&vault.ledger_path()) {
                Ok(mut ledger) => match ledger.record_critic_verdict(
                    &project_slug,
                    artifact_sha256,
                    &verdict,
                ) {
                    Ok(rec) => {
                        let status = rec.verdict.status;
                        if let Some(event_bus) = bus {
                            event_bus.publish(StudioEvent::CriticVerdictRecorded {
                                project_slug,
                                artifact_sha256,
                                status,
                            });
                        }
                        IpcResponse::ok(serde_json::json!({
                            "verdict": rec,
                            "shipping": status == CriticStatus::Ship,
                        }))
                    }
                    Err(e) => IpcResponse::err(e.to_string()),
                },
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::RecordRenderPreview {
            project_slug,
            engine_kind,
            contact_sheet_path,
            preview_path,
            artifact_sha256,
        } => {
            let proj_dir = vault.project_dir(&project_slug);
            if let Err(reason) =
                validate_confined_op_path(&proj_dir, Path::new(&contact_sheet_path))
            {
                return IpcResponse::err(reason);
            }
            if let Some(ref prev) = preview_path
                && let Err(reason) = validate_confined_op_path(&proj_dir, Path::new(prev))
            {
                return IpcResponse::err(reason);
            }
            match Ledger::open(&vault.ledger_path()) {
                Ok(mut ledger) => match ledger.record_render_job(
                    &project_slug,
                    engine_kind,
                    "done",
                    None,
                    artifact_sha256,
                    Some(&contact_sheet_path),
                ) {
                    Ok(job) => {
                        let effective_preview =
                            preview_path.unwrap_or_else(|| contact_sheet_path.clone());
                        if let Some(event_bus) = bus {
                            event_bus.publish(StudioEvent::RenderJobUpdated {
                                project_slug: project_slug.clone(),
                                job_id: job.id.clone(),
                                status: job.status.clone(),
                            });
                            event_bus.publish(StudioEvent::PreviewReady {
                                project_slug,
                                preview_path: effective_preview.clone(),
                                artifact_sha256,
                                engine_kind: Some(engine_kind),
                            });
                        }
                        IpcResponse::ok(serde_json::json!({
                            "render_job": job,
                            "contact_sheet_path": contact_sheet_path,
                            "preview_path": effective_preview,
                        }))
                    }
                    Err(e) => IpcResponse::err(e.to_string()),
                },
                Err(e) => IpcResponse::err(e.to_string()),
            }
        }
        IpcRequest::QueryVault { query, scope } => {
            match search_vault_safely(vault.root(), &query, scope.as_deref()) {
                Ok(matches) => IpcResponse::ok(serde_json::json!({
                    "query": query,
                    "scope": scope,
                    "count": matches.len(),
                    "matches": matches,
                })),
                Err(reason) => IpcResponse::err(reason),
            }
        }
        IpcRequest::Focus => {
            if let Some(event_bus) = bus {
                event_bus.publish(StudioEvent::FocusRequested);
            }
            IpcResponse::ok(serde_json::json!({
                "focused": true,
                "notified_gui": bus.is_some(),
            }))
        }
        IpcRequest::OpenProject { slug } => {
            if let Some(event_bus) = bus {
                event_bus.publish(StudioEvent::OpenProjectRequested { slug: slug.clone() });
            }
            IpcResponse::ok(serde_json::json!({
                "project_slug": slug,
                "opened": true,
                "notified_gui": bus.is_some(),
            }))
        }
        IpcRequest::SeekTimeline { slug, position_ms } => {
            if let Some(event_bus) = bus {
                event_bus.publish(StudioEvent::SeekTimelineRequested {
                    slug: slug.clone(),
                    position_ms,
                });
            }
            IpcResponse::ok(serde_json::json!({
                "project_slug": slug,
                "position_ms": position_ms,
                "seeked": true,
                "notified_gui": bus.is_some(),
            }))
        }
        IpcRequest::TimelineUpdated { slug, revision } => {
            if let Some(event_bus) = bus {
                event_bus.publish(StudioEvent::TimelineUpdated {
                    project_slug: slug.clone(),
                    revision,
                    actor: "MCP".to_owned(),
                    summary: format!("Timeline updated to revision {revision}"),
                });
            }
            IpcResponse::ok(serde_json::json!({
                "project_slug": slug,
                "revision": revision,
                "notified_gui": bus.is_some(),
            }))
        }
        IpcRequest::SuggestionBatchPosted { slug, batch_id } => {
            if let Some(event_bus) = bus {
                event_bus.publish(StudioEvent::SuggestionBatchPosted {
                    slug: slug.clone(),
                    batch_id: batch_id.clone(),
                });
            }
            IpcResponse::ok(serde_json::json!({
                "project_slug": slug,
                "batch_id": batch_id,
                "posted": true,
                "notified_gui": bus.is_some(),
            }))
        }
        IpcRequest::PackagingUpdated { slug } => {
            if let Some(event_bus) = bus {
                event_bus.publish(StudioEvent::PackagingUpdated { slug: slug.clone() });
            }
            IpcResponse::ok(serde_json::json!({
                "project_slug": slug,
                "updated": true,
                "notified_gui": bus.is_some(),
            }))
        }
        IpcRequest::TaskEvent {
            task_id,
            status,
            step,
            degraded,
        } => {
            if let Some(event_bus) = bus {
                event_bus.publish(StudioEvent::TaskEvent {
                    task_id: task_id.clone(),
                    status: status.clone(),
                    step: step.clone(),
                    degraded,
                });
            }
            IpcResponse::ok(serde_json::json!({
                "task_id": task_id,
                "status": status,
                "step": step,
                "degraded": degraded,
                "notified_gui": bus.is_some(),
            }))
        }
        _ => IpcResponse::err("unsupported ipc method"),
    }
}

/// Backwards-compatible single-connection Unix socket server without a live event bus.
#[cfg(unix)]
pub fn serve_one_connection(stream: UnixStream, vault: &StudioVault) -> Result<(), IpcError> {
    serve_one_connection_with_bus(stream, vault, None)
}

// A socket timeout alone restarts on each byte. Bound the entire incoming
// frame while leaving valid long-poll requests their own handler timeout.
#[cfg(unix)]
struct RequestReader<'a> {
    stream: &'a UnixStream,
    deadline: std::time::Instant,
}

#[cfg(unix)]
impl std::io::Read for RequestReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self.deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(remaining))?;
        self.stream.read(buf)
    }
}

// This notification only refreshes the window. It cannot change an approval.
#[cfg(unix)]
#[derive(serde::Serialize, serde::Deserialize)]
struct ApprovalNotification {
    schema_version: u32,
    approval_changed: String,
    project_slug: ProjectSlug,
}

fn notify_approval(state: &mcp2::McpServerState, slug: &ProjectSlug, approval_id: &str) {
    if let Some(bus) = &state.bus {
        bus.publish(StudioEvent::ApprovalDecided {
            project_slug: slug.clone(),
            approval_id: approval_id.to_owned(),
        });
        return;
    }
    #[cfg(unix)]
    if state.sock_path.exists() {
        let _ = send_notification(
            &state.sock_path,
            &ApprovalNotification {
                schema_version: IPC_SCHEMA_VERSION,
                approval_changed: approval_id.to_owned(),
                project_slug: slug.clone(),
            },
        );
    }
}

/// Serves one connection on the `0600` Unix socket after verifying `SO_PEERCRED`,
/// routing events through `bus` when provided.
#[cfg(unix)]
pub fn serve_one_connection_with_bus(
    stream: UnixStream,
    vault: &StudioVault,
    bus: Option<&StudioEventBus>,
) -> Result<(), IpcError> {
    verify_peer_uid(&stream)?;
    let mut writer = stream;
    let mut reader = BufReader::new(RequestReader {
        stream: &writer,
        deadline: std::time::Instant::now() + Duration::from_secs(5),
    });
    let mut line = String::new();
    let n = reader
        .by_ref()
        .take((MAX_IPC_LINE_BYTES + 1) as u64)
        .read_line(&mut line)?;
    if n == 0 {
        return Ok(());
    }
    let resp = if line.len() > MAX_IPC_LINE_BYTES {
        IpcResponse::err("ipc payload exceeds 256 KiB limit")
    } else {
        match serde_json::from_str::<IpcEnvelope>(&line) {
            Ok(env) => handle_request_with_bus(vault, env.request, bus),
            Err(e) => match serde_json::from_str::<ApprovalNotification>(&line) {
                Ok(change) if change.schema_version == IPC_SCHEMA_VERSION => {
                    if let Some(bus) = bus {
                        bus.publish(StudioEvent::ApprovalDecided {
                            project_slug: change.project_slug,
                            approval_id: change.approval_changed,
                        });
                    }
                    IpcResponse::ok(serde_json::json!({}))
                }
                _ => IpcResponse::err(format!("invalid ipc envelope: {e}")),
            },
        }
    };
    let mut out = serde_json::to_string(&resp)?;
    out.push('\n');
    writer.write_all(out.as_bytes())?;
    writer.flush()?;
    Ok(())
}

/// Client helper used by `clipnic-mcp` to call the running `clipnic-app` app over its `0600` socket,
/// with automatic local-ledger fallback when the GUI is closed.
pub fn call_or_fallback(
    sock_path: &Path,
    vault: &StudioVault,
    request: IpcRequest,
) -> IpcResponse {
    #[cfg(unix)]
    if sock_path.exists()
        && let Some(response) = send_ipc(sock_path, &IpcEnvelope {
            schema_version: IPC_SCHEMA_VERSION,
            request: request.clone(),
        })
    {
        return response;
    }
    handle_request(vault, request)
}

#[cfg(unix)]
fn send_ipc(sock_path: &Path, message: &impl serde::Serialize) -> Option<IpcResponse> {
    exchange(UnixStream::connect(sock_path).ok()?, message)
}

#[cfg(unix)]
fn send_notification(sock_path: &Path, message: &impl serde::Serialize) -> Option<IpcResponse> {
    let stream = UnixStream::connect(sock_path).ok()?;
    let timeout = Some(std::time::Duration::from_millis(500));
    stream.set_read_timeout(timeout).ok()?;
    stream.set_write_timeout(timeout).ok()?;
    exchange(stream, message)
}

#[cfg(unix)]
fn exchange(mut stream: UnixStream, message: &impl serde::Serialize) -> Option<IpcResponse> {
    let mut line = serde_json::to_string(message).ok()?;
    line.push('\n');
    stream.write_all(line.as_bytes()).ok()?;
    stream.flush().ok()?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).ok()?;
    serde_json::from_str(&reply).ok()
}

/// Queries the ported Design Craft catalog (`Design Craft/INDEX.md`) with optional
/// case-insensitive `category` and `query` filters for MCP 2.0 `studio_design_catalog`.
pub fn query_design_catalog(
    vault: &StudioVault,
    category: Option<&str>,
    query: Option<&str>,
) -> Result<serde_json::Value, String> {
    let picks = vault
        .load_design_catalog()
        .map_err(|e| format!("failed to load Design Craft catalog: {e}"))?;
    let cat_filter = category
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let q_filter = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let filtered: Vec<_> = picks
        .into_iter()
        .filter(|p| {
            let cat_ok = cat_filter
                .as_deref()
                .is_none_or(|c| p.category.to_ascii_lowercase().contains(c));
            let q_ok = q_filter.as_deref().is_none_or(|q| {
                p.name.to_ascii_lowercase().contains(q)
                    || p.repo_or_url.to_ascii_lowercase().contains(q)
                    || p.category.to_ascii_lowercase().contains(q)
                    || p.flags.to_ascii_lowercase().contains(q)
            });
            cat_ok && q_ok
        })
        .collect();

    Ok(serde_json::json!({
        "count": filtered.len(),
        "category": category,
        "query": query,
        "picks": filtered,
    }))
}

/// Returns one Design Craft advisory board (`D1` through `D9`) with seat names and dossier
/// paths for MCP 2.0 `studio_design_board`.
pub fn query_design_board(
    vault: &StudioVault,
    board_id: &str,
) -> Result<serde_json::Value, String> {
    let normalized = board_id.trim().to_ascii_uppercase();
    let boards = vault.load_design_boards();
    let Some(board) = boards.into_iter().find(|b| b.id == normalized) else {
        return Err(format!(
            "unknown design board '{board_id}' (expected D1 through D9)"
        ));
    };
    let minds_dir = vault.root().join("Design Craft").join("minds");
    let seat_dossiers: Vec<serde_json::Value> = board
        .seats
        .iter()
        .map(|seat| {
            let path = minds_dir.join(format!("{seat}.md"));
            serde_json::json!({
                "name": seat,
                "dossier_present": path.is_file(),
                "rel_path": format!("Design Craft/minds/{seat}.md"),
            })
        })
        .collect();
    Ok(serde_json::json!({
        "board": board,
        "seat_dossiers": seat_dossiers,
    }))
}

fn canonicalize_root_allowing_missing(root: &Path) -> Result<PathBuf, &'static str> {
    if root.exists() {
        if let Ok(meta) = std::fs::symlink_metadata(root)
            && meta.file_type().is_symlink()
        {
            return Err("symlink_refused");
        }
        return std::fs::canonicalize(root).map_err(|_| "project_dir_invalid");
    }
    let mut cur = root.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !cur.exists() {
        let Some(fname) = cur.file_name() else {
            return Err("project_dir_invalid");
        };
        tail.push(fname.to_os_string());
        let Some(parent) = cur.parent() else {
            return Err("project_dir_invalid");
        };
        cur = parent.to_path_buf();
    }
    let mut resolved = std::fs::canonicalize(&cur).map_err(|_| "project_dir_invalid")?;
    for seg in tail.into_iter().rev() {
        resolved.push(seg);
    }
    Ok(resolved)
}

fn validate_confined_op_path(project_dir: &Path, raw_path: &Path) -> Result<(), &'static str> {
    let raw_s = raw_path.to_string_lossy();
    validate_local_path_str(&raw_s)?;
    let canon_root = canonicalize_root_allowing_missing(project_dir)?;
    let project_exists = project_dir.exists();

    if raw_path.is_relative() {
        let mut cur = canon_root.clone();
        for comp in raw_path.components() {
            match comp {
                Component::Normal(seg) => {
                    cur.push(seg);
                    match std::fs::symlink_metadata(&cur) {
                        Ok(meta) => {
                            if meta.file_type().is_symlink() {
                                return Err("symlink_refused");
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                        Err(_) => return Err("asset_path_invalid"),
                    }
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err("path_traversal_refused");
                }
            }
        }
        if cur.exists() {
            let canon_cur = std::fs::canonicalize(&cur).map_err(|_| "asset_path_invalid")?;
            if !canon_cur.starts_with(&canon_root) {
                return Err("path_escapes_project");
            }
        }
        return Ok(());
    }

    if let Ok(meta) = std::fs::symlink_metadata(raw_path)
        && meta.file_type().is_symlink()
    {
        return Err("symlink_refused");
    }

    let mut existing = raw_path.to_path_buf();
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    while std::fs::symlink_metadata(&existing).is_err() {
        let Some(fname) = existing.file_name() else {
            return Err("path_escapes_project");
        };
        missing_tail.push(fname.to_os_string());
        let Some(parent) = existing.parent() else {
            return Err("path_escapes_project");
        };
        existing = parent.to_path_buf();
    }

    let existing_meta = std::fs::symlink_metadata(&existing).map_err(|_| "asset_path_invalid")?;
    if existing_meta.file_type().is_symlink() {
        return Err("symlink_refused");
    }

    let mut candidate = std::fs::canonicalize(&existing).map_err(|_| "asset_path_invalid")?;
    for seg in missing_tail.into_iter().rev() {
        candidate.push(seg);
    }
    if !candidate.starts_with(&canon_root) {
        return Err("path_escapes_project");
    }

    if project_exists {
        let mut cursor = existing.as_path();
        loop {
            if cursor == canon_root.as_path() || cursor == project_dir {
                break;
            }
            let meta = std::fs::symlink_metadata(cursor).map_err(|_| "asset_path_invalid")?;
            if meta.file_type().is_symlink() {
                return Err("symlink_refused");
            }
            let Some(parent) = cursor.parent() else {
                return Err("symlink_refused");
            };
            cursor = parent;
        }
    }

    Ok(())
}

fn resolve_project_title(vault: &StudioVault, slug: &ProjectSlug) -> String {
    match open_ledger_for_read(&vault.ledger_path()) {
        ReadOnlyLedgerOpen::ReadWrite(l) | ReadOnlyLedgerOpen::ReadOnly(l) => l
            .get_project(slug)
            .ok()
            .map_or_else(|| slug.as_str().to_owned(), |p| p.title),
        ReadOnlyLedgerOpen::MissingOnReadOnlyVault | ReadOnlyLedgerOpen::Unavailable => {
            slug.as_str().to_owned()
        }
    }
}

/// Loads (or initializes) `work/timeline.json` for MCP 2.0 `studio_timeline_get`.
pub fn studio_timeline_get(
    vault: &StudioVault,
    slug: &ProjectSlug,
) -> Result<serde_json::Value, String> {
    let proj_dir = vault
        .scaffold_project_dirs(slug)
        .map_err(|e| format!("failed to prepare project dir: {e}"))?;
    let title = resolve_project_title(vault, slug);
    let hist = TimelineHistory::load_or_init(&proj_dir, &title, &[])
        .map_err(|e| format!("failed to load timeline: {e}"))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": hist.current.revision,
        "generation": hist.generation,
        "can_undo": hist.can_undo(),
        "can_redo": hist.can_redo(),
        "total_duration_ms": hist.current.timeline.total_duration_ms(),
        "timeline": hist.current.timeline,
    }))
}

/// Validates confined asset paths, applies a batch of `TimelineOp`s atomically, persists
/// `work/timeline.json`, and pushes `StudioEvent::TimelineUpdated` onto `bus` when attached.
pub fn studio_timeline_apply_ops(
    vault: &StudioVault,
    slug: &ProjectSlug,
    actor: &str,
    summary: &str,
    ops: &[TimelineOp],
    bus: Option<&StudioEventBus>,
) -> Result<serde_json::Value, String> {
    studio_timeline_apply_ops_cas(vault, slug, actor, summary, ops, None, bus)
}

/// Validates that every local asset path referenced by `ops` is confined inside `proj_dir`,
/// rejects URL schemes/control characters, and refuses symlinks (including missing ancestors).
pub fn validate_timeline_ops_confined(proj_dir: &Path, ops: &[TimelineOp]) -> Result<(), String> {
    for op in ops {
        match op {
            TimelineOp::AddClip { asset_path, .. } => {
                validate_confined_op_path(proj_dir, asset_path).map_err(str::to_owned)?;
            }
            TimelineOp::SetColor { color, .. } => {
                if let Some(ref lut) = color.lut_path {
                    validate_confined_op_path(proj_dir, lut).map_err(str::to_owned)?;
                }
            }
            TimelineOp::AddOverlay { overlay } => {
                if matches!(overlay.kind, OverlayKind::Image | OverlayKind::VideoPip) {
                    validate_confined_op_path(proj_dir, Path::new(&overlay.source_or_text))
                        .map_err(str::to_owned)?;
                }
            }
            TimelineOp::AddAudioBed { track } => {
                validate_confined_op_path(proj_dir, &track.asset_path).map_err(str::to_owned)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Validates confined asset paths and applies a batch of `TimelineOp`s atomically with an
/// optional compare-and-swap `expected_revision` guard. When `expected_revision` mismatches
/// the persisted revision, returns `{ "ok": false, "error": "revision_conflict", "current_revision": ... }`
/// without modifying `work/timeline.json`.
pub fn studio_timeline_apply_ops_cas(
    vault: &StudioVault,
    slug: &ProjectSlug,
    actor: &str,
    summary: &str,
    ops: &[TimelineOp],
    expected_revision: Option<u64>,
    bus: Option<&StudioEventBus>,
) -> Result<serde_json::Value, String> {
    studio_timeline_apply_checked(
        vault,
        slug,
        actor,
        summary,
        ops,
        TimelineGuard {
            revision: expected_revision,
            generation: None,
        },
        bus,
    )
}

#[derive(Clone, Copy)]
struct TimelineGuard {
    revision: Option<u64>,
    generation: Option<u64>,
}
fn timeline_conflict(revision: u64, generation: u64) -> serde_json::Value {
    serde_json::json!({"ok":false,"error":"revision_conflict","current_revision":revision,"current_generation":generation})
}
impl TimelineGuard {
    fn conflict(&self, h: &TimelineHistory) -> Option<serde_json::Value> {
        (self.revision.is_some_and(|r| r != h.current.revision)
            || self.generation.is_some_and(|g| g != h.generation))
        .then(|| timeline_conflict(h.current.revision, h.generation))
    }
}

fn studio_timeline_apply_checked(
    vault: &StudioVault,
    slug: &ProjectSlug,
    actor: &str,
    summary: &str,
    ops: &[TimelineOp],
    guard: TimelineGuard,
    bus: Option<&StudioEventBus>,
) -> Result<serde_json::Value, String> {
    let proj_dir = vault
        .scaffold_project_dirs(slug)
        .map_err(|e| format!("failed to prepare project dir: {e}"))?;

    validate_timeline_ops_confined(&proj_dir, ops)?;

    if !TimelineHistory::timeline_file(&proj_dir).is_file()
        && (guard.revision.is_some_and(|r| r != 1) || guard.generation.is_some_and(|g| g != 1))
    {
        return Ok(timeline_conflict(1, 1));
    }
    let title = resolve_project_title(vault, slug);
    let mut hist = TimelineHistory::load_or_init(&proj_dir, &title, &[])
        .map_err(|e| format!("failed to load timeline: {e}"))?;
    if let Some(conflict) = guard.conflict(&hist) {
        return Ok(conflict);
    }
    let revision = hist
        .apply_ops(actor, summary, ops)
        .map_err(|e| format!("timeline op failed: {e}"))?;
    match hist.save_atomic(&proj_dir) {
        Ok(_) => {}
        Err(vh_timeline::TimelineError::Conflict {
            revision,
            generation,
        }) => return Ok(timeline_conflict(revision, generation)),
        Err(e) => return Err(format!("failed to save timeline: {e}")),
    }

    if let Some(event_bus) = bus {
        event_bus.publish(StudioEvent::TimelineUpdated {
            project_slug: slug.clone(),
            revision,
            actor: actor.to_owned(),
            summary: summary.to_owned(),
        });
    }

    Ok(serde_json::json!({
        "ok": true,
        "revision": revision,
        "generation": hist.generation,
        "total_duration_ms": hist.current.timeline.total_duration_ms(),
        "clip_count": hist.current.timeline.video_clips.len(),
    }))
}

/// Undoes the latest revision in `work/timeline.json` and notifies `bus` with
/// `StudioEvent::TimelineUpdated` when an undo step occurred.
pub fn studio_timeline_undo(
    vault: &StudioVault,
    slug: &ProjectSlug,
    bus: Option<&StudioEventBus>,
) -> Result<serde_json::Value, String> {
    studio_timeline_undo_checked(
        vault,
        slug,
        TimelineGuard {
            revision: None,
            generation: None,
        },
        bus,
    )
}

fn studio_timeline_undo_checked(
    vault: &StudioVault,
    slug: &ProjectSlug,
    guard: TimelineGuard,
    bus: Option<&StudioEventBus>,
) -> Result<serde_json::Value, String> {
    let proj_dir = vault
        .scaffold_project_dirs(slug)
        .map_err(|e| format!("failed to prepare project dir: {e}"))?;
    let title = resolve_project_title(vault, slug);
    let mut hist = TimelineHistory::load_or_init(&proj_dir, &title, &[])
        .map_err(|e| format!("failed to load timeline: {e}"))?;
    if let Some(conflict) = guard.conflict(&hist) {
        return Ok(conflict);
    }
    let undone = hist.undo().is_some();
    let revision = hist.current.revision;
    if undone {
        match hist.save_atomic(&proj_dir) {
            Ok(_) => {}
            Err(vh_timeline::TimelineError::Conflict {
                revision,
                generation,
            }) => return Ok(timeline_conflict(revision, generation)),
            Err(e) => return Err(format!("failed to save timeline: {e}")),
        }
        if let Some(event_bus) = bus {
            event_bus.publish(StudioEvent::TimelineUpdated {
                project_slug: slug.clone(),
                revision,
                actor: "Undo".to_owned(),
                summary: format!("Reverted timeline to revision {revision}"),
            });
        }
    }
    Ok(serde_json::json!({
        "ok": true,
        "revision": revision,
        "generation": hist.generation,
        "undone": undone,
    }))
}

fn validate_local_path_str(raw: &str) -> Result<(), &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("asset_path_invalid");
    }
    let lower = trimmed.to_ascii_lowercase();
    for bad in [
        "http://",
        "https://",
        "file://",
        "javascript:",
        "rtsp://",
        "rtmp://",
        "concat:",
        "pipe:",
    ] {
        if lower.starts_with(bad) {
            return Err("untrusted_url_refused");
        }
    }
    for comp in Path::new(trimmed).components() {
        if matches!(comp, Component::ParentDir) {
            return Err("path_traversal_refused");
        }
    }
    Ok(())
}

fn is_forbidden_vault_search_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "_system"
            | ".git"
            | ".obsidian"
            | ".trash"
            | ".raw"
            | "projects"
            | "target"
            | "node_modules"
    ) || lower.starts_with(".env")
}

fn search_vault_safely(
    vault_root: &Path,
    query: &str,
    scope: Option<&str>,
) -> Result<Vec<serde_json::Value>, &'static str> {
    let trimmed_query = query.trim();
    if trimmed_query.is_empty() {
        return Err("missing_query");
    }
    if !vault_root.is_dir() {
        return Ok(Vec::new());
    }

    let canon_root = std::fs::canonicalize(vault_root).map_err(|_| "vault_root_invalid")?;

    let search_root = if let Some(raw_scope) = scope.map(str::trim).filter(|s| !s.is_empty()) {
        let rel = Path::new(raw_scope);
        let mut cursor = canon_root.clone();
        for comp in rel.components() {
            match comp {
                Component::Normal(seg) => {
                    if seg.to_str().is_none_or(is_forbidden_vault_search_component) {
                        return Err("invalid_scope");
                    }
                    cursor.push(seg);
                    if let Ok(meta) = std::fs::symlink_metadata(&cursor)
                        && meta.file_type().is_symlink()
                    {
                        return Err("symlink_refused");
                    }
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err("invalid_scope");
                }
            }
        }
        let candidate = canon_root.join(rel);
        if let Ok(meta) = std::fs::symlink_metadata(&candidate)
            && meta.file_type().is_symlink()
        {
            return Err("symlink_refused");
        }
        if !candidate.exists() {
            return Ok(Vec::new());
        }
        let canon_cand = std::fs::canonicalize(&candidate).map_err(|_| "invalid_scope")?;
        if !canon_cand.starts_with(&canon_root) {
            return Err("invalid_scope");
        }
        canon_cand
    } else {
        canon_root.clone()
    };

    let needle = trimmed_query.to_ascii_lowercase();
    let mut stack = vec![search_root];
    let mut inspected_files = 0usize;
    let mut results = Vec::new();

    while let Some(dir_or_file) = stack.pop() {
        if results.len() >= MAX_VAULT_SEARCH_RESULTS || inspected_files >= MAX_VAULT_SEARCH_FILES {
            break;
        }
        if dir_or_file != canon_root
            && let Ok(rel_under_root) = dir_or_file.strip_prefix(&canon_root)
            && rel_under_root.components().any(|comp| {
                matches!(comp, Component::Normal(seg) if seg.to_str().is_none_or(is_forbidden_vault_search_component))
            })
        {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&dir_or_file) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if dir_or_file != canon_root
                && let Some(name) = dir_or_file.file_name().and_then(|n| n.to_str())
                && is_forbidden_vault_search_component(name)
            {
                continue;
            }
            if let Ok(rd) = std::fs::read_dir(&dir_or_file) {
                let mut entries = Vec::new();
                for entry in rd.flatten() {
                    entries.push(entry.path());
                }
                entries.sort();
                entries.reverse();
                stack.extend(entries);
            }
            continue;
        }
        if !meta.is_file() || meta.len() > MAX_VAULT_SEARCH_FILE_BYTES {
            continue;
        }
        let ext_ok = dir_or_file
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "md" | "json" | "toml" | "yaml" | "yml" | "txt"
                )
            });
        if !ext_ok {
            continue;
        }

        inspected_files += 1;
        let Ok(content) = std::fs::read_to_string(&dir_or_file) else {
            continue;
        };
        let rel_display = dir_or_file
            .strip_prefix(&canon_root)
            .map_or_else(|_| dir_or_file.display().to_string(), |p| p.display().to_string());

        for (idx, line) in content.lines().enumerate() {
            if line.to_ascii_lowercase().contains(&needle) {
                results.push(serde_json::json!({
                    "path": rel_display,
                    "line": idx + 1,
                    "snippet": truncate_snippet(line.trim(), 220),
                }));
                if results.len() >= MAX_VAULT_SEARCH_RESULTS {
                    break;
                }
            }
        }
    }

    Ok(results)
}

fn truncate_snippet(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    use std::time::Instant;
    use vh_core::{CriticVerdict, ProjectKind, ProjectSlug, VideoEngineKind};

    #[cfg(target_os = "macos")]
    #[test]
    fn peer_uid_comes_from_the_socket() {
        let (stream, _peer) = UnixStream::pair().unwrap();
        // SAFETY: geteuid has no preconditions.
        assert_eq!(verify_peer_uid(&stream).unwrap(), unsafe {
            libc::geteuid()
        });
    }

    #[test]
    #[cfg(unix)]
    fn socket_has_0600_mode_and_roundtrips_ipc() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let sock = tmp.path().join("clipnic.sock");
        let vault = StudioVault::new(tmp.path().join("vault"));
        let listener = bind_secure_socket(&sock).expect("bind");

        let mode = std::fs::metadata(&sock).expect("meta").mode() & 0o777;
        assert_eq!(mode, 0o600, "Unix socket MUST be mode 0600");

        let vault_clone = vault.clone();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            serve_one_connection(stream, &vault_clone).expect("serve");
        });

        let resp = call_or_fallback(&sock, &vault, IpcRequest::HubStatus);
        assert!(resp.ok);
        handle.join().expect("join");
    }

    #[test]
    fn hub_live_and_critic_verdict_emit_studio_events() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path().join("vault"));
        let slug = ProjectSlug::parse("reel-v6").expect("slug");

        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        ledger
            .create_project(
                &slug,
                "Reel v6",
                ProjectKind::Hybrid,
                "Projects/Active/reel-v6",
                &ClientRequestId::generate(),
            )
            .expect("project");
        drop(ledger);

        let bus = StudioEventBus::new();
        let rx = bus.subscribe();

        let live_resp = handle_request_with_bus(
            &vault,
            IpcRequest::HubLive {
                project_slug: slug.clone(),
                preview_path: "deliverables/v1.mp4".to_owned(),
                artifact_sha256: None,
            },
            Some(&bus),
        );
        assert!(live_resp.ok);
        assert_eq!(live_resp.payload["notified_gui"], serde_json::json!(true));

        let ev1 = rx.recv_timeout(Duration::from_secs(1)).expect("preview event");
        assert!(matches!(
            ev1,
            StudioEvent::PreviewReady { ref preview_path, .. } if preview_path == "deliverables/v1.mp4"
        ));

        let critic_resp = handle_request_with_bus(
            &vault,
            IpcRequest::SubmitCriticVerdict {
                project_slug: slug.clone(),
                artifact_sha256: None,
                verdict: CriticVerdict {
                    reviewer_role: "Lens (Visual Design Critic)".to_owned(),
                    status: CriticStatus::Ship,
                    slop_flags: Vec::new(),
                    findings: vec!["High contrast and clean safe zones.".to_owned()],
                    contact_sheet_path: Some("deliverables/checks/sheet.png".to_owned()),
                    evaluated_at: "2026-12-14T10:00:00Z".to_owned(),
                },
            },
            Some(&bus),
        );
        assert!(critic_resp.ok);
        assert_eq!(critic_resp.payload["shipping"], serde_json::json!(true));

        let ev2 = rx.recv_timeout(Duration::from_secs(1)).expect("critic event");
        assert!(matches!(
            ev2,
            StudioEvent::CriticVerdictRecorded {
                status: CriticStatus::Ship,
                ..
            }
        ));

        let ledger = Ledger::open(&vault.ledger_path()).expect("reopen ledger");
        assert!(ledger.has_shipping_critic_verdict(&slug).expect("shipping"));

        let render_resp = handle_request_with_bus(
            &vault,
            IpcRequest::RecordRenderPreview {
                project_slug: slug.clone(),
                engine_kind: VideoEngineKind::FFrames,
                contact_sheet_path: "deliverables/checks/fframes-sheet.png".to_owned(),
                preview_path: Some("deliverables/fframes-v1.mp4".to_owned()),
                artifact_sha256: None,
            },
            Some(&bus),
        );
        assert!(render_resp.ok);
        let jobs = ledger.list_render_jobs(&slug).expect("jobs");
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].engine_kind, VideoEngineKind::FFrames);
    }

    #[test]
    fn hub_wait_blocks_and_wakes_on_condvar_event() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path().join("vault"));
        let slug = ProjectSlug::parse("wait-demo").expect("slug");

        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        ledger
            .create_project(
                &slug,
                "Wait Demo",
                ProjectKind::Recorded,
                "Projects/Active/wait-demo",
                &ClientRequestId::generate(),
            )
            .expect("project");
        drop(ledger);

        let bus = StudioEventBus::new();
        let bus_clone = bus.clone();
        let vault_clone = vault.clone();
        let slug_clone = slug.clone();

        let started = Instant::now();
        let waiter = std::thread::spawn(move || {
            handle_request_with_bus(
                &vault_clone,
                IpcRequest::HubWait {
                    project_slug: slug_clone,
                    timeout_ms: 5_000,
                },
                Some(&bus_clone),
            )
        });

        std::thread::sleep(Duration::from_millis(40));
        bus.publish(StudioEvent::ApprovalDecided {
            project_slug: slug,
            approval_id: "apr-1".to_owned(),
        });

        let resp = waiter.join().expect("waiter join");
        let elapsed = started.elapsed();
        assert!(resp.ok);
        assert_eq!(resp.payload["woke_by_event"], serde_json::json!(true));
        assert!(
            elapsed < Duration::from_secs(2),
            "HubWait should wake immediately on Condvar signal, took {elapsed:?}"
        );
    }

    #[test]
    fn query_vault_searches_safely_and_blocks_traversal() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault_dir = tmp.path().join("studio-vault");
        let skill_dir = vault_dir.join("Skills").join("fframes");
        std::fs::create_dir_all(&skill_dir).expect("mkdir");
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "# FFrames Rust Video Engine\nDeterministic frame rendering in Rust.\n",
        )
        .expect("write");

        let vault = StudioVault::new(&vault_dir);
        let ok_resp = handle_request(
            &vault,
            IpcRequest::QueryVault {
                query: "Deterministic frame".to_owned(),
                scope: Some("Skills".to_owned()),
            },
        );
        assert!(ok_resp.ok);
        assert_eq!(ok_resp.payload["count"], serde_json::json!(1));

        let bad_resp = handle_request(
            &vault,
            IpcRequest::QueryVault {
                query: "secret".to_owned(),
                scope: Some("../outside".to_owned()),
            },
        );
        assert!(!bad_resp.ok);
    }

    #[test]
    fn design_catalog_and_board_mcp_helpers_work() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dc = tmp.path().join("Design Craft");
        std::fs::create_dir_all(dc.join("minds")).expect("mkdir");
        std::fs::write(
            dc.join("INDEX.md"),
            "# Design Brain agent index\n\n## Motion and Animation (cards/motion-and-animation.md)\n- Motion | motiondivision/motion | MIT | -\n",
        )
        .expect("write index");
        std::fs::write(dc.join("minds/Rauno Freiberg.md"), "# Rauno Freiberg\n")
            .expect("write mind");

        let vault = StudioVault::new(tmp.path());
        let cat = query_design_catalog(&vault, Some("motion"), Some("motion")).expect("catalog");
        assert_eq!(cat["count"], serde_json::json!(1));

        let d1 = query_design_board(&vault, "d1").expect("d1 board");
        assert_eq!(d1["board"]["id"], serde_json::json!("D1"));
        assert!(query_design_board(&vault, "D99").is_err());
    }

    #[test]
    fn timeline_mcp_ops_undo_and_event_bus_notification() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path().join("vault"));
        let slug = ProjectSlug::parse("tl-mcp").expect("slug");
        let proj_dir = vault.scaffold_project_dirs(&slug).expect("scaffold");
        let clip_file = proj_dir.join("deliverables/clip1.mp4");
        std::fs::write(&clip_file, b"mp4-bytes").expect("write clip");

        let bus = StudioEventBus::new();
        let rx = bus.subscribe();

        let initial = studio_timeline_get(&vault, &slug).expect("get");
        assert_eq!(initial["revision"], serde_json::json!(1));
        assert_eq!(initial["can_undo"], serde_json::json!(false));

        // Refuse URL or traversal paths.
        assert!(
            studio_timeline_apply_ops(
                &vault,
                &slug,
                "Editor",
                "Bad URL",
                &[TimelineOp::AddClip {
                    asset_path: PathBuf::from("https://evil.example/a.mp4"),
                    label: "Bad".into(),
                    duration_ms: 2_000,
                    insert_at: None,
                }],
                Some(&bus),
            )
            .is_err()
        );
        assert!(
            studio_timeline_apply_ops(
                &vault,
                &slug,
                "Editor",
                "Bad traversal",
                &[TimelineOp::AddClip {
                    asset_path: PathBuf::from("../outside.mp4"),
                    label: "Bad".into(),
                    duration_ms: 2_000,
                    insert_at: None,
                }],
                Some(&bus),
            )
            .is_err()
        );

        let applied = studio_timeline_apply_ops(
            &vault,
            &slug,
            "Atlas",
            "Add opening clip",
            &[TimelineOp::AddClip {
                asset_path: clip_file,
                label: "Opening".into(),
                duration_ms: 3_500,
                insert_at: None,
            }],
            Some(&bus),
        )
        .expect("apply ops");
        assert_eq!(applied["revision"], serde_json::json!(2));
        assert_eq!(applied["clip_count"], serde_json::json!(1));
        assert_eq!(applied["total_duration_ms"], serde_json::json!(3_500));

        let ev1 = rx.recv_timeout(Duration::from_secs(1)).expect("apply event");
        assert!(matches!(
            ev1,
            StudioEvent::TimelineUpdated {
                revision: 2,
                ..
            }
        ));

        let undone = studio_timeline_undo(&vault, &slug, Some(&bus)).expect("undo");
        assert_eq!(undone["undone"], serde_json::json!(true));
        assert_eq!(undone["revision"], serde_json::json!(1));

        let ev2 = rx.recv_timeout(Duration::from_secs(1)).expect("undo event");
        assert!(matches!(
            ev2,
            StudioEvent::TimelineUpdated {
                revision: 1,
                ..
            }
        ));

        // CAS guard rejects mismatched expected_revision without modifying timeline.json.
        let before_bytes = std::fs::read(TimelineHistory::timeline_file(&proj_dir)).expect("read");
        let conflict = studio_timeline_apply_ops_cas(
            &vault,
            &slug,
            "Atlas",
            "Stale edit",
            &[TimelineOp::SetMarker {
                marker: vh_timeline::TimelineMarker {
                    marker_id: "m-stale".into(),
                    timeline_ms: 500,
                    label: "Stale".into(),
                },
            }],
            Some(99),
            Some(&bus),
        )
        .expect("cas response");
        assert_eq!(conflict["ok"], serde_json::json!(false));
        assert_eq!(conflict["error"], serde_json::json!("revision_conflict"));
        assert_eq!(conflict["current_revision"], serde_json::json!(1));
        let after_bytes = std::fs::read(TimelineHistory::timeline_file(&proj_dir)).expect("read");
        assert_eq!(before_bytes, after_bytes);

        let matched = studio_timeline_apply_ops_cas(
            &vault,
            &slug,
            "Atlas",
            "Add marker at rev 1",
            &[TimelineOp::SetMarker {
                marker: vh_timeline::TimelineMarker {
                    marker_id: "m-ok".into(),
                    timeline_ms: 500,
                    label: "Good".into(),
                },
            }],
            Some(1),
            Some(&bus),
        )
        .expect("cas match");
        assert_eq!(matched["ok"], serde_json::json!(true));
        assert_eq!(matched["revision"], serde_json::json!(4));
        assert_eq!(matched["generation"], serde_json::json!(4));
    }

    #[test]
    fn search_vault_safely_blocks_system_partition_b_and_env() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault_dir = tmp.path().join("studio-vault");
        std::fs::create_dir_all(vault_dir.join("Skills/ok")).expect("mkdir ok");
        std::fs::create_dir_all(vault_dir.join("_system")).expect("mkdir _system");
        std::fs::create_dir_all(vault_dir.join("Projects/Active/demo")).expect("mkdir proj");
        std::fs::create_dir_all(vault_dir.join(".raw/src")).expect("mkdir raw");
        std::fs::create_dir_all(vault_dir.join(".obsidian")).expect("mkdir obs");

        std::fs::write(vault_dir.join("Skills/ok/SKILL.md"), "NEEDLE_SHARED_TOKEN\n")
            .expect("write skill");
        std::fs::write(
            vault_dir.join("_system/secret.txt"),
            "NEEDLE_SHARED_TOKEN SYSTEM_LEAK\n",
        )
        .expect("write sys");
        std::fs::write(
            vault_dir.join("Projects/Active/demo/notes.md"),
            "NEEDLE_SHARED_TOKEN PROJECT_LEAK\n",
        )
        .expect("write proj");
        std::fs::write(
            vault_dir.join(".raw/src/dump.md"),
            "NEEDLE_SHARED_TOKEN RAW_LEAK\n",
        )
        .expect("write raw");
        std::fs::write(
            vault_dir.join(".obsidian/config.json"),
            "NEEDLE_SHARED_TOKEN OBSIDIAN_LEAK\n",
        )
        .expect("write obs");
        std::fs::write(
            vault_dir.join(".env.local"),
            "NEEDLE_SHARED_TOKEN ENV_LEAK\n",
        )
        .expect("write env");

        let vault = StudioVault::new(&vault_dir);

        // Unscoped search must ONLY return Skills/ok/SKILL.md.
        let resp = handle_request(
            &vault,
            IpcRequest::QueryVault {
                query: "NEEDLE_SHARED_TOKEN".to_owned(),
                scope: None,
            },
        );
        assert!(resp.ok);
        let blob = serde_json::to_string(&resp.payload).expect("json");
        assert!(!blob.contains("SYSTEM_LEAK"));
        assert!(!blob.contains("PROJECT_LEAK"));
        assert!(!blob.contains("RAW_LEAK"));
        assert!(!blob.contains("OBSIDIAN_LEAK"));
        assert!(!blob.contains("ENV_LEAK"));
        assert_eq!(resp.payload["count"], serde_json::json!(1));

        // Direct scopes targeting forbidden directories or .env must be refused.
        for bad_scope in ["_system", "Projects", "Projects/Active/demo", ".raw", ".obsidian", ".git", ".trash", ".env"] {
            let r = handle_request(
                &vault,
                IpcRequest::QueryVault {
                    query: "NEEDLE_SHARED_TOKEN".to_owned(),
                    scope: Some(bad_scope.to_owned()),
                },
            );
            assert!(!r.ok, "scope {bad_scope:?} must be refused");
        }
    }

    #[test]
    fn ipc_media_paths_and_timeline_ops_confine_absolute_and_symlink_ancestors() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).expect("mkdir outside");
        let vault = StudioVault::new(tmp.path().join("vault"));
        let slug = ProjectSlug::parse("confine-demo").expect("slug");
        let proj_dir = vault.scaffold_project_dirs(&slug).expect("scaffold");

        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        ledger
            .create_project(
                &slug,
                "Confine Demo",
                ProjectKind::Hybrid,
                "Projects/Active/confine-demo",
                &ClientRequestId::generate(),
            )
            .expect("project");
        drop(ledger);

        // HubLive, SubmitCriticVerdict, RecordRenderPreview MUST reject external absolute paths.
        let live_bad = handle_request(
            &vault,
            IpcRequest::HubLive {
                project_slug: slug.clone(),
                preview_path: "/etc/passwd".to_owned(),
                artifact_sha256: None,
            },
        );
        assert!(!live_bad.ok);

        let critic_bad = handle_request(
            &vault,
            IpcRequest::SubmitCriticVerdict {
                project_slug: slug.clone(),
                artifact_sha256: None,
                verdict: CriticVerdict {
                    reviewer_role: "Lens".to_owned(),
                    status: CriticStatus::Ship,
                    slop_flags: Vec::new(),
                    findings: Vec::new(),
                    contact_sheet_path: Some("/etc/passwd".to_owned()),
                    evaluated_at: "2026-12-14T10:00:00Z".to_owned(),
                },
            },
        );
        assert!(!critic_bad.ok);

        let render_bad_cs = handle_request(
            &vault,
            IpcRequest::RecordRenderPreview {
                project_slug: slug.clone(),
                engine_kind: VideoEngineKind::FFrames,
                contact_sheet_path: "/etc/passwd".to_owned(),
                preview_path: Some("deliverables/v1.mp4".to_owned()),
                artifact_sha256: None,
            },
        );
        assert!(!render_bad_cs.ok);

        let render_bad_prev = handle_request(
            &vault,
            IpcRequest::RecordRenderPreview {
                project_slug: slug.clone(),
                engine_kind: VideoEngineKind::FFrames,
                contact_sheet_path: "deliverables/checks/sheet.png".to_owned(),
                preview_path: Some("/etc/shadow".to_owned()),
                artifact_sha256: None,
            },
        );
        assert!(!render_bad_prev.ok);

        // Non-existent path through a symlink ancestor MUST be refused for both timeline ops and IPC!
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, proj_dir.join("sym_dir")).expect("symlink");
            let abs_through_symlink = proj_dir.join("sym_dir/missing_dir/clip.mp4");
            let rel_through_symlink = PathBuf::from("sym_dir/missing_dir/clip.mp4");

            assert!(
                studio_timeline_apply_ops(
                    &vault,
                    &slug,
                    "Editor",
                    "Symlink ancestor abs",
                    &[TimelineOp::AddClip {
                        asset_path: abs_through_symlink.clone(),
                        label: "Bad".into(),
                        duration_ms: 1_000,
                        insert_at: None,
                    }],
                    None,
                )
                .is_err()
            );

            assert!(
                studio_timeline_apply_ops(
                    &vault,
                    &slug,
                    "Editor",
                    "Symlink ancestor rel",
                    &[TimelineOp::AddClip {
                        asset_path: rel_through_symlink,
                        label: "Bad".into(),
                        duration_ms: 1_000,
                        insert_at: None,
                    }],
                    None,
                )
                .is_err()
            );

            let live_sym = handle_request(
                &vault,
                IpcRequest::HubLive {
                    project_slug: slug,
                    preview_path: abs_through_symlink.to_string_lossy().into_owned(),
                    artifact_sha256: None,
                },
            );
            assert!(!live_sym.ok);
        }
    }

    #[test]
    fn live_ipc_sync_requests_publish_all_studio_events_on_bus() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(dir.path().to_path_buf());
        let bus = StudioEventBus::new();
        let rx = bus.subscribe();
        let slug = ProjectSlug::parse("sync-demo").expect("slug");

        let requests = vec![
            IpcRequest::Focus,
            IpcRequest::OpenProject { slug: slug.clone() },
            IpcRequest::SeekTimeline {
                slug: slug.clone(),
                position_ms: 4_200,
            },
            IpcRequest::TimelineUpdated {
                slug: slug.clone(),
                revision: 7,
            },
            IpcRequest::SuggestionBatchPosted {
                slug: slug.clone(),
                batch_id: "batch-42".to_owned(),
            },
            IpcRequest::PackagingUpdated { slug: slug.clone() },
            IpcRequest::TaskEvent {
                task_id: "task-99".to_owned(),
                status: "working".to_owned(),
                step: "render-preview".to_owned(),
                degraded: false,
            },
        ];

        for req in requests {
            let resp = handle_request_with_bus(&vault, req, Some(&bus));
            assert!(resp.ok, "expected ok response, got: {:?}", resp.error);
        }

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert_eq!(events.len(), 7);
        assert!(matches!(events[0], StudioEvent::FocusRequested));
        assert!(matches!(
            events[1],
            StudioEvent::OpenProjectRequested { ref slug } if slug.as_str() == "sync-demo"
        ));
        assert!(matches!(
            events[2],
            StudioEvent::SeekTimelineRequested { ref slug, position_ms: 4_200 } if slug.as_str() == "sync-demo"
        ));
        assert!(matches!(
            events[3],
            StudioEvent::TimelineUpdated { ref project_slug, revision: 7, .. } if project_slug.as_str() == "sync-demo"
        ));
        assert!(matches!(
            events[4],
            StudioEvent::SuggestionBatchPosted { ref slug, ref batch_id }
                if slug.as_str() == "sync-demo" && batch_id == "batch-42"
        ));
        assert!(matches!(
            events[5],
            StudioEvent::PackagingUpdated { ref slug } if slug.as_str() == "sync-demo"
        ));
        assert!(matches!(
            events[6],
            StudioEvent::TaskEvent { ref task_id, ref status, ref step, degraded: false }
                if task_id == "task-99" && status == "working" && step == "render-preview"
        ));
    }

    #[test]
    fn ipc_path_and_scope_errors_are_static_with_zero_reflection() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path().join("vault"));
        let slug = ProjectSlug::parse("static-err-demo").expect("slug");
        vault.scaffold_project_dirs(&slug).expect("scaffold");

        let canary = "../../CANARY_TRAVERSAL_999/secret.mp4";
        let live_err = handle_request(
            &vault,
            IpcRequest::HubLive {
                project_slug: slug.clone(),
                preview_path: canary.to_owned(),
                artifact_sha256: None,
            },
        );
        assert!(!live_err.ok);
        assert_eq!(live_err.error.as_deref(), Some("path_traversal_refused"));
        assert!(!live_err.error.as_deref().unwrap_or("").contains("CANARY_TRAVERSAL_999"));

        let critic_err = handle_request(
            &vault,
            IpcRequest::SubmitCriticVerdict {
                project_slug: slug.clone(),
                artifact_sha256: None,
                verdict: CriticVerdict {
                    reviewer_role: "Lens".to_owned(),
                    status: CriticStatus::Ship,
                    slop_flags: Vec::new(),
                    findings: Vec::new(),
                    contact_sheet_path: Some("/etc/CANARY_ABS_777".to_owned()),
                    evaluated_at: "2026-12-14T10:00:00Z".to_owned(),
                },
            },
        );
        assert!(!critic_err.ok);
        assert_eq!(critic_err.error.as_deref(), Some("path_escapes_project"));
        assert!(!critic_err.error.as_deref().unwrap_or("").contains("CANARY_ABS_777"));

        let render_err = handle_request(
            &vault,
            IpcRequest::RecordRenderPreview {
                project_slug: slug,
                engine_kind: VideoEngineKind::FFrames,
                contact_sheet_path: canary.to_owned(),
                preview_path: None,
                artifact_sha256: None,
            },
        );
        assert!(!render_err.ok);
        assert_eq!(render_err.error.as_deref(), Some("path_traversal_refused"));

        let scope_err = handle_request(
            &vault,
            IpcRequest::QueryVault {
                query: "hello".to_owned(),
                scope: Some("../CANARY_SCOPE_888".to_owned()),
            },
        );
        assert!(!scope_err.ok);
        assert_eq!(scope_err.error.as_deref(), Some("invalid_scope"));
        assert!(!scope_err.error.as_deref().unwrap_or("").contains("CANARY_SCOPE_888"));
    }
}

#[cfg(test)]
#[path = "../../vh-timeline/tests/support/large.rs"]
mod large_fixture;

#[test]
fn reads_large_timeline_after_fifty_edits() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let vault = vh_vault::StudioVault::new(tmp.path().to_path_buf());
    let slug = ProjectSlug::parse("large").expect("slug");
    let root = &vault.scaffold_project_dirs(&slug).expect("project");
    large_fixture::seed(root);
    let data = studio_timeline_get(&vault, &slug).expect("get");
    assert_eq!(data["timeline"]["video_clips"].as_array().expect("clips").len(), 300);
    let state = mcp2::McpServerState::new_for_vault(vault);
    mcp2::catalog::read_resource(&state, "project://large/timeline").expect("resource");
}
