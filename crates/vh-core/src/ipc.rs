use crate::{
    ArtifactHash, CriticVerdict, HerdrPaneId, LifecycleStage, ProjectKind, ProjectSlug,
    VideoEngineKind,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

fn socket_override() -> Option<String> {
    crate::compat::var("CLIPNIC_SOCK")
        .ok()
        .filter(|s| !s.trim().is_empty())
}

/// Identify socket references even inside source literals and path lists.
/// Return a diagnostic label without disclosing the host override.
pub fn socket_marker(text: &str) -> Option<&'static str> {
    socket_marker_with_override(text, socket_override().as_deref())
}

fn socket_marker_with_override(text: &str, explicit: Option<&str>) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("video-hub-pro.sock") {
        return Some("video-hub-pro.sock");
    }
    if lower.contains("clipnic.sock") {
        return Some("clipnic.sock");
    }
    for prefix in ["clipnic-", "vh-"] {
        if lower.match_indices(prefix).any(|(i, _)| {
            let tail = &lower.as_bytes()[i + prefix.len()..];
            tail.get(16..21) == Some(b".sock") && tail[..16].iter().all(u8::is_ascii_hexdigit)
        }) {
            return Some(if prefix == "vh-" {
                "vh-<16 hex>.sock"
            } else {
                "clipnic-<16 hex>.sock"
            });
        }
    }
    let path = explicit?.to_ascii_lowercase();
    if path.contains('/') && lower.contains(&path) {
        return Some("CLIPNIC_SOCK");
    }
    let name = Path::new(&path).file_name()?.to_str()?;
    let boundary = |c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-' | '.');
    let named = lower.match_indices(name).any(|(i, _)| {
        lower[..i].chars().next_back().is_none_or(boundary)
            && lower[i + name.len()..].chars().next().is_none_or(boundary)
    });
    named.then_some("CLIPNIC_SOCK")
}

#[test]
fn w2r_socket_marker_override_case_and_relative_tricks() {
    // Relative CLIPNIC_SOCK overrides work in exact case.
    assert!(socket_marker_with_override("sub/custom.sock", Some("sub/custom.sock")).is_some());
    assert!(socket_marker_with_override("/abs/sub/custom.sock", Some("sub/custom.sock")).is_some());
    assert!(socket_marker_with_override("./my-ipc", Some("./my-ipc")).is_some());

    // Legacy and per-vault patterns are case-insensitive.
    assert!(socket_marker_with_override("VIDEO-HUB-PRO.SOCK", None).is_some());
    assert!(socket_marker_with_override("VH-ABCDEF0123456789.SOCK", None).is_some());

    assert!(socket_marker_with_override("/custom/MY.SOCK", Some("/custom/my.sock")).is_some());
    assert!(socket_marker_with_override("MY.SOCK", Some("/custom/my.sock")).is_some());
    assert!(
        socket_marker_with_override("/CUSTOM/my.sock.extra", Some("/custom/My.sock")).is_some()
    );
}

#[test]
fn w1r2_socket_forms() {
    let resolved = default_socket_path();
    assert!(socket_marker(&resolved.to_string_lossy()).is_some());
    assert!(socket_marker(&vault_socket_name(Path::new("."))).is_some());
    let marker = |s: &str| socket_marker_with_override(s, Some("/custom/ipc"));
    for s in [
        "VIDEO-HUB-PRO.SOCK",
        "s='/tmp/vh-0123456789ABCDEF.sock'",
        "/custom/ipc",
        "ipc",
        "x='ipc'",
    ] {
        assert!(marker(s).is_some(), "{s}");
    }
    for s in [
        "vh-0123456789abcde.sock",
        "vh-0123456789abcdef0.sock",
        "vh-0123456789abcdeg.sock",
        "ipc.rs",
        "other.sock",
    ] {
        assert!(marker(s).is_none(), "{s}");
    }
}

pub fn vault_socket_name(root: &Path) -> String {
    let path = root
        .canonicalize()
        .or_else(|_| std::path::absolute(root))
        .unwrap_or_else(|_| root.to_owned());
    let hash = ArtifactHash::of_slice(path.as_os_str().as_encoded_bytes()).to_hex();
    format!("clipnic-{}.sock", &hash[..16])
}

/// CLI and MCP entry points accept both forms of the global vault option.
pub fn default_socket_path() -> PathBuf {
    let mut args = std::env::args_os().skip(1).take_while(|a| a != "--");
    while let Some(arg) = args.next() {
        if arg == "--vault" {
            if let Some(root) = args.next() {
                return socket_path_for_vault(Path::new(&root));
            }
        } else if let Some(root) = arg.to_str().and_then(|s| s.strip_prefix("--vault=")) {
            return socket_path_for_vault(Path::new(root));
        }
    }
    let root = crate::compat::var_os("CLIPNIC_VAULT").unwrap_or_else(|| "studio-vault".into());
    socket_path_for_vault(Path::new(&root))
}

pub fn socket_path_for_vault(root: &Path) -> PathBuf {
    if let Some(explicit) = socket_override() {
        return PathBuf::from(explicit);
    }
    let name = vault_socket_name(root);
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR")
        && !runtime.trim().is_empty()
    {
        return discover_socket(Path::new(&runtime), &name);
    }
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".config"), PathBuf::from);
    discover_socket(&crate::compat::root(&config), &name)
}

fn discover_socket(dir: &Path, name: &str) -> PathBuf {
    let current = dir.join(name);
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        let old = dir.join(name.replacen("clipnic-", "vh-", 1));
        if old
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket())
        {
            return crate::compat::preferred(current, old);
        }
    }
    current
}

pub const IPC_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum SceneStatus {
    Planned,
    InProgress,
    ReadyToWatch,
    Approved,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneCard {
    pub scene_id: String,
    pub project_slug: ProjectSlug,
    pub title: String,
    pub summary: String,
    pub acceptance_criteria: Vec<String>,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub status: SceneStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum AnnotationStatus {
    Open,
    Dispatched,
    Fixed,
    Verified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameAnnotation {
    pub annotation_id: String,
    pub project_slug: ProjectSlug,
    pub artifact_sha256: Option<ArtifactHash>,
    pub frame_ms: u64,
    pub x_norm: f32,
    pub y_norm: f32,
    pub note: String,
    pub status: AnnotationStatus,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum AgentSlotKind {
    Plan,
    Worker1,
    Worker2,
    Scout,
}

impl AgentSlotKind {
    pub fn pane_label(self) -> &'static str {
        match self {
            Self::Plan => "vh-plan",
            Self::Worker1 => "vh-worker-1",
            Self::Worker2 => "vh-worker-2",
            Self::Scout => "vh-scout",
        }
    }

    pub fn display_title(self) -> &'static str {
        match self {
            Self::Plan => "Nova / Atlas (Plan)",
            Self::Worker1 => "Worker 1 (Specialist)",
            Self::Worker2 => "Worker 2 (Specialist)",
            Self::Scout => "Scout (Verifier)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum HerdrAgentState {
    Working,
    Blocked,
    Idle,
    Done,
    Unknown,
    Detached,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlotSnapshot {
    pub slot: AgentSlotKind,
    pub pane_id: Option<HerdrPaneId>,
    pub assigned_role: String,
    pub state: HerdrAgentState,
    pub last_activity: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub slug: ProjectSlug,
    pub title: String,
    pub kind: ProjectKind,
    pub stage: LifecycleStage,
    pub latest_sha256: Option<ArtifactHash>,
    pub open_annotations: usize,
    pub pending_approvals: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
#[non_exhaustive]
pub enum IpcRequest {
    HubStatus,
    HubPlan {
        project_slug: ProjectSlug,
        scenes: Vec<SceneCard>,
    },
    HubLive {
        project_slug: ProjectSlug,
        preview_path: String,
        artifact_sha256: Option<ArtifactHash>,
    },
    HubAsk {
        project_slug: ProjectSlug,
        question: String,
        options: Vec<String>,
    },
    HubWait {
        project_slug: ProjectSlug,
        timeout_ms: u64,
    },
    SubmitCriticVerdict {
        project_slug: ProjectSlug,
        artifact_sha256: Option<ArtifactHash>,
        verdict: CriticVerdict,
    },
    RecordRenderPreview {
        project_slug: ProjectSlug,
        engine_kind: VideoEngineKind,
        contact_sheet_path: String,
        preview_path: Option<String>,
        artifact_sha256: Option<ArtifactHash>,
    },
    QueryVault {
        query: String,
        scope: Option<String>,
    },
    Focus,
    OpenProject {
        slug: ProjectSlug,
    },
    SeekTimeline {
        slug: ProjectSlug,
        position_ms: u64,
    },
    TimelineUpdated {
        slug: ProjectSlug,
        revision: u64,
    },
    SuggestionBatchPosted {
        slug: ProjectSlug,
        batch_id: String,
    },
    PackagingUpdated {
        slug: ProjectSlug,
    },
    TaskEvent {
        task_id: String,
        status: String,
        step: String,
        #[serde(default)]
        degraded: bool,
    },
}

/// Live GUI synchronization events mirrored from `IpcRequest` control frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
#[non_exhaustive]
pub enum StudioSyncEvent {
    Focus,
    OpenProject {
        slug: ProjectSlug,
    },
    SeekTimeline {
        slug: ProjectSlug,
        position_ms: u64,
    },
    TimelineUpdated {
        slug: ProjectSlug,
        revision: u64,
    },
    SuggestionBatchPosted {
        slug: ProjectSlug,
        batch_id: String,
    },
    PackagingUpdated {
        slug: ProjectSlug,
    },
    TaskEvent {
        task_id: String,
        status: String,
        step: String,
        #[serde(default)]
        degraded: bool,
    },
}

impl IpcRequest {
    /// Converts a GUI sync `IpcRequest` variant into its corresponding `StudioSyncEvent`,
    /// returning `None` for non-sync RPC requests.
    pub fn to_sync_event(&self) -> Option<StudioSyncEvent> {
        match self {
            Self::Focus => Some(StudioSyncEvent::Focus),
            Self::OpenProject { slug } => Some(StudioSyncEvent::OpenProject { slug: slug.clone() }),
            Self::SeekTimeline { slug, position_ms } => Some(StudioSyncEvent::SeekTimeline {
                slug: slug.clone(),
                position_ms: *position_ms,
            }),
            Self::TimelineUpdated { slug, revision } => Some(StudioSyncEvent::TimelineUpdated {
                slug: slug.clone(),
                revision: *revision,
            }),
            Self::SuggestionBatchPosted { slug, batch_id } => {
                Some(StudioSyncEvent::SuggestionBatchPosted {
                    slug: slug.clone(),
                    batch_id: batch_id.clone(),
                })
            }
            Self::PackagingUpdated { slug } => {
                Some(StudioSyncEvent::PackagingUpdated { slug: slug.clone() })
            }
            Self::TaskEvent {
                task_id,
                status,
                step,
                degraded,
            } => Some(StudioSyncEvent::TaskEvent {
                task_id: task_id.clone(),
                status: status.clone(),
                step: step.clone(),
                degraded: *degraded,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcEnvelope {
    pub schema_version: u32,
    pub request: IpcRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub schema_version: u32,
    pub ok: bool,
    pub payload: serde_json::Value,
    pub error: Option<String>,
}

impl IpcResponse {
    pub fn ok(payload: serde_json::Value) -> Self {
        Self {
            schema_version: IPC_SCHEMA_VERSION,
            ok: true,
            payload,
            error: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            schema_version: IPC_SCHEMA_VERSION,
            ok: false,
            payload: serde_json::Value::Null,
            error: Some(msg.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CriticStatus;

    #[test]
    fn ipc_request_and_sync_event_serde_roundtrip_all_variants() {
        let slug = ProjectSlug::parse("launch-film-01").expect("valid slug");
        let hash = ArtifactHash::of_slice(b"frame-bytes");

        let legacy_requests = vec![
            IpcRequest::HubStatus,
            IpcRequest::HubPlan {
                project_slug: slug.clone(),
                scenes: vec![SceneCard {
                    scene_id: "s1".to_owned(),
                    project_slug: slug.clone(),
                    title: "Hook".to_owned(),
                    summary: "Open strong".to_owned(),
                    acceptance_criteria: vec!["Sharp frame".to_owned()],
                    start_ms: 0,
                    duration_ms: 3_000,
                    status: SceneStatus::Planned,
                }],
            },
            IpcRequest::HubLive {
                project_slug: slug.clone(),
                preview_path: "work/preview.mp4".to_owned(),
                artifact_sha256: Some(hash),
            },
            IpcRequest::HubAsk {
                project_slug: slug.clone(),
                question: "Keep B-roll?".to_owned(),
                options: vec!["Yes".to_owned(), "No".to_owned()],
            },
            IpcRequest::HubWait {
                project_slug: slug.clone(),
                timeout_ms: 5_000,
            },
            IpcRequest::SubmitCriticVerdict {
                project_slug: slug.clone(),
                artifact_sha256: Some(hash),
                verdict: CriticVerdict {
                    reviewer_role: "Scout".to_owned(),
                    status: CriticStatus::Ship,
                    slop_flags: Vec::new(),
                    findings: vec!["Clean audio and framing".to_owned()],
                    contact_sheet_path: Some("work/sheet.png".to_owned()),
                    evaluated_at: "2026-12-14T15:00:00Z".to_owned(),
                },
            },
            IpcRequest::RecordRenderPreview {
                project_slug: slug.clone(),
                engine_kind: VideoEngineKind::TalkingHead,
                contact_sheet_path: "work/sheet.png".to_owned(),
                preview_path: Some("work/preview.mp4".to_owned()),
                artifact_sha256: Some(hash),
            },
            IpcRequest::QueryVault {
                query: "hook".to_owned(),
                scope: Some("projects".to_owned()),
            },
        ];

        for req in legacy_requests {
            assert_eq!(req.to_sync_event(), None);
            let env = IpcEnvelope {
                schema_version: IPC_SCHEMA_VERSION,
                request: req,
            };
            let json = serde_json::to_string(&env).expect("serialize legacy request");
            let parsed: IpcEnvelope =
                serde_json::from_str(&json).expect("deserialize legacy request");
            assert_eq!(parsed.schema_version, IPC_SCHEMA_VERSION);
            assert_eq!(parsed.request.to_sync_event(), None);
        }

        let sync_pairs = vec![
            (IpcRequest::Focus, StudioSyncEvent::Focus),
            (
                IpcRequest::OpenProject { slug: slug.clone() },
                StudioSyncEvent::OpenProject { slug: slug.clone() },
            ),
            (
                IpcRequest::SeekTimeline {
                    slug: slug.clone(),
                    position_ms: 12_500,
                },
                StudioSyncEvent::SeekTimeline {
                    slug: slug.clone(),
                    position_ms: 12_500,
                },
            ),
            (
                IpcRequest::TimelineUpdated {
                    slug: slug.clone(),
                    revision: 42,
                },
                StudioSyncEvent::TimelineUpdated {
                    slug: slug.clone(),
                    revision: 42,
                },
            ),
            (
                IpcRequest::SuggestionBatchPosted {
                    slug: slug.clone(),
                    batch_id: "batch-01".to_owned(),
                },
                StudioSyncEvent::SuggestionBatchPosted {
                    slug: slug.clone(),
                    batch_id: "batch-01".to_owned(),
                },
            ),
            (
                IpcRequest::PackagingUpdated { slug: slug.clone() },
                StudioSyncEvent::PackagingUpdated { slug },
            ),
            (
                IpcRequest::TaskEvent {
                    task_id: "task-9".to_owned(),
                    status: "running".to_owned(),
                    step: "render".to_owned(),
                    degraded: true,
                },
                StudioSyncEvent::TaskEvent {
                    task_id: "task-9".to_owned(),
                    status: "running".to_owned(),
                    step: "render".to_owned(),
                    degraded: true,
                },
            ),
        ];

        for (req, expected_ev) in sync_pairs {
            assert_eq!(req.to_sync_event(), Some(expected_ev.clone()));
            let req_json = serde_json::to_string(&req).expect("serialize sync request");
            let req_parsed: IpcRequest =
                serde_json::from_str(&req_json).expect("deserialize sync request");
            assert_eq!(req_parsed.to_sync_event(), Some(expected_ev.clone()));

            let ev_json = serde_json::to_string(&expected_ev).expect("serialize sync event");
            let ev_parsed: StudioSyncEvent =
                serde_json::from_str(&ev_json).expect("deserialize sync event");
            assert_eq!(ev_parsed, expected_ev);
        }
    }

    #[test]
    fn task_event_degraded_defaults_to_false_when_omitted() {
        let req_raw = r#"{
            "method": "task_event",
            "params": {
                "task_id": "job-1",
                "status": "queued",
                "step": "prepare"
            }
        }"#;
        let req: IpcRequest = serde_json::from_str(req_raw).expect("parse request");
        assert_eq!(
            req.to_sync_event(),
            Some(StudioSyncEvent::TaskEvent {
                task_id: "job-1".to_owned(),
                status: "queued".to_owned(),
                step: "prepare".to_owned(),
                degraded: false,
            })
        );

        let ev_raw = r#"{
            "event": "task_event",
            "data": {
                "task_id": "job-2",
                "status": "done",
                "step": "verify"
            }
        }"#;
        let ev: StudioSyncEvent = serde_json::from_str(ev_raw).expect("parse sync event");
        assert_eq!(
            ev,
            StudioSyncEvent::TaskEvent {
                task_id: "job-2".to_owned(),
                status: "done".to_owned(),
                step: "verify".to_owned(),
                degraded: false,
            }
        );
    }
}

#[cfg(all(test, unix))]
#[test]
fn legacy_roots_and_vault_socket_are_fallbacks() {
    use std::os::unix::net::UnixListener;
    let dir = std::env::temp_dir().join(format!("c{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let old = dir.join("video-hub-pro");
    std::fs::create_dir(&old).unwrap();
    assert_eq!(crate::compat::root(&dir), old);
    std::fs::create_dir(dir.join("clipnic")).unwrap();
    assert_eq!(crate::compat::root(&dir), dir.join("clipnic"));
    let name = vault_socket_name(&dir);
    let legacy = dir.join(name.replacen("clipnic-", "vh-", 1));
    let _old = UnixListener::bind(&legacy).unwrap();
    assert_eq!(discover_socket(&dir, &name), legacy);
    let _new = UnixListener::bind(dir.join(&name)).unwrap();
    assert_eq!(discover_socket(&dir, &name), dir.join(&name));
    std::fs::remove_dir_all(dir).unwrap();
}
