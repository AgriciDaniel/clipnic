use crate::{ArtifactHash, CoreError, ProjectSlug};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ConversationId(String);

impl ConversationId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let s = raw.trim();
        if s.is_empty() || s.len() > 128 {
            return Err(CoreError::InvalidRequestId);
        }
        Ok(Self(s.to_owned()))
    }

    pub fn generate() -> Self {
        Self(format!("conv-{}", ulid::Ulid::new()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ConversationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MessageId(String);

impl MessageId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let s = raw.trim();
        if s.is_empty() || s.len() > 128 {
            return Err(CoreError::InvalidRequestId);
        }
        Ok(Self(s.to_owned()))
    }

    pub fn generate() -> Self {
        Self(format!("msg-{}", ulid::Ulid::new()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RenderJobId(String);

impl RenderJobId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let s = raw.trim();
        if s.is_empty() || s.len() > 128 {
            return Err(CoreError::InvalidRequestId);
        }
        Ok(Self(s.to_owned()))
    }

    pub fn generate() -> Self {
        Self(format!("job-{}", ulid::Ulid::new()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RenderJobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AgentId(String);

impl AgentId {
    pub fn new(raw: impl Into<String>) -> Self {
        let s = raw.into().trim().to_ascii_lowercase();
        if s.is_empty() {
            Self("nova".to_owned())
        } else {
            Self(s)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EngineKind {
    Claude,
    Codex,
    Agy,
}

impl EngineKind {
    pub const ALL: [Self; 3] = [Self::Agy, Self::Claude, Self::Codex];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "agy" | "antigravity" => Some(Self::Agy),
            _ => None,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Agy => "Antigravity",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionMode {
    ReadOnly,
    Edit,
    Auto,
    FullAccess,
}

impl ExecutionMode {
    pub const ALL: [Self; 4] = [Self::ReadOnly, Self::Edit, Self::Auto, Self::FullAccess];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Edit => "edit",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read-only" | "readonly" | "plan" => Some(Self::ReadOnly),
            "edit" | "accept-edits" => Some(Self::Edit),
            "auto" => Some(Self::Auto),
            "full-access" | "full" => Some(Self::FullAccess),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::Edit => "Edit",
            Self::Auto => "Auto",
            Self::FullAccess => "Full access",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
    XHigh,
}

impl ReasoningEffort {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::XHigh];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            "xhigh" | "extra-high" => Some(Self::XHigh),
            _ => None,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "Highest",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum VideoEngineKind {
    HuashuMotion,
    HuashuArtMotion,
    HuashuDesign,
    TalkingHead,
    FFrames,
    Remotion21st,
    Sculta,
    Hybrid,
}

impl VideoEngineKind {
    pub const ALL: [Self; 8] = [
        Self::HuashuMotion,
        Self::HuashuArtMotion,
        Self::HuashuDesign,
        Self::TalkingHead,
        Self::FFrames,
        Self::Remotion21st,
        Self::Sculta,
        Self::Hybrid,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::HuashuMotion => "huashu-motion",
            Self::HuashuArtMotion => "huashu-art-motion",
            Self::HuashuDesign => "huashu-design",
            Self::TalkingHead => "talking-head",
            Self::FFrames => "fframes",
            Self::Remotion21st => "remotion-21st",
            Self::Sculta => "sculta",
            Self::Hybrid => "hybrid",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "huashu-motion" | "huashu_motion" | "om" | "gsap" | "launch-film" | "launch_film" => {
                Some(Self::HuashuMotion)
            }
            "huashu-art-motion"
            | "huashu_art_motion"
            | "huashu_art"
            | "huashu-art"
            | "painterly"
            | "explainer" => Some(Self::HuashuArtMotion),
            "huashu-design" | "huashu_design" | "deck" | "pptx" | "infographic" => {
                Some(Self::HuashuDesign)
            }
            "talking-head" | "talking_head" | "recorded" | "polish" => Some(Self::TalkingHead),
            "fframes" | "rust-fframes" => Some(Self::FFrames),
            "remotion-21st" | "remotion_21st" | "remotion" | "21st" => Some(Self::Remotion21st),
            "sculta" | "sculta-3d" | "sculta_3d" | "cad" => Some(Self::Sculta),
            "hybrid" => Some(Self::Hybrid),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HuashuMotion => "Huashu Motion (GSAP Launch Films)",
            Self::HuashuArtMotion => "Huashu Art Motion (Painterly + Canvas)",
            Self::HuashuDesign => "Huashu Design (Decks + HTML Visuals)",
            Self::TalkingHead => "Talking-Head / FFmpeg",
            Self::FFrames => "FFrames (Rust)",
            Self::Remotion21st => "Remotion + 21st.dev",
            Self::Sculta => "Sculta (Pure-Rust 3D CAD)",
            Self::Hybrid => "Hybrid Compositing",
        }
    }
}

impl fmt::Display for VideoEngineKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MessageRole {
    User,
    Assistant,
    System,
}

impl MessageRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::System => "system",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "user" => Some(Self::User),
            "assistant" => Some(Self::Assistant),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolStepRecord {
    pub name: String,
    pub summary: String,
    pub ok: bool,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StudioArtifactKind {
    Plan,
    ContactSheet,
    RenderedClip,
    Scorecard,
    DeliveryBundle,
    ApprovalGate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioArtifactCard {
    pub id: String,
    pub kind: StudioArtifactKind,
    pub title: String,
    pub subtitle: String,
    pub project_slug: Option<ProjectSlug>,
    pub artifact_sha256: Option<ArtifactHash>,
    pub preview_path: Option<String>,
    pub score_summary: Option<String>,
    pub approval_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CriticStatus {
    Ship,
    Revise,
    Reject,
}

impl CriticStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ship => "ship",
            Self::Revise => "revise",
            Self::Reject => "reject",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ship" | "pass" => Some(Self::Ship),
            "revise" => Some(Self::Revise),
            "reject" | "fail" => Some(Self::Reject),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CriticVerdict {
    pub reviewer_role: String,
    pub status: CriticStatus,
    pub slop_flags: Vec<String>,
    pub findings: Vec<String>,
    pub contact_sheet_path: Option<String>,
    pub evaluated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum StudioEvent {
    PlanUpdated {
        project_slug: ProjectSlug,
        scene_count: usize,
    },
    PreviewReady {
        project_slug: ProjectSlug,
        preview_path: String,
        artifact_sha256: Option<ArtifactHash>,
        engine_kind: Option<VideoEngineKind>,
    },
    QuestionAsked {
        project_slug: ProjectSlug,
        question_id: String,
    },
    ApprovalDecided {
        project_slug: ProjectSlug,
        approval_id: String,
    },
    CriticVerdictRecorded {
        project_slug: ProjectSlug,
        artifact_sha256: Option<ArtifactHash>,
        status: CriticStatus,
    },
    RenderJobUpdated {
        project_slug: ProjectSlug,
        job_id: RenderJobId,
        status: String,
    },
    TimelineUpdated {
        project_slug: ProjectSlug,
        revision: u64,
        actor: String,
        summary: String,
    },
    FocusRequested,
    OpenProjectRequested {
        slug: ProjectSlug,
    },
    SeekTimelineRequested {
        slug: ProjectSlug,
        position_ms: u64,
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
        degraded: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::VideoEngineKind;

    #[test]
    fn video_engine_kind_parses_huashu_and_legacy_aliases() {
        for alias in [
            "huashu-motion",
            "huashu_motion",
            "om",
            "gsap",
            "launch-film",
        ] {
            assert_eq!(
                VideoEngineKind::parse(alias),
                Some(VideoEngineKind::HuashuMotion),
                "alias={alias}"
            );
        }
        for alias in [
            "huashu-art-motion",
            "huashu_art",
            "huashu-art",
            "painterly",
            "explainer",
        ] {
            assert_eq!(
                VideoEngineKind::parse(alias),
                Some(VideoEngineKind::HuashuArtMotion),
                "alias={alias}"
            );
        }
        for alias in [
            "huashu-design",
            "huashu_design",
            "deck",
            "pptx",
            "infographic",
        ] {
            assert_eq!(
                VideoEngineKind::parse(alias),
                Some(VideoEngineKind::HuashuDesign),
                "alias={alias}"
            );
        }
        assert_eq!(
            VideoEngineKind::parse("talking-head"),
            Some(VideoEngineKind::TalkingHead)
        );
        assert_eq!(
            VideoEngineKind::parse("fframes"),
            Some(VideoEngineKind::FFrames)
        );
        assert_eq!(
            VideoEngineKind::parse("remotion-21st"),
            Some(VideoEngineKind::Remotion21st)
        );
        for alias in ["sculta", "sculta-3d", "sculta_3d", "cad"] {
            assert_eq!(
                VideoEngineKind::parse(alias),
                Some(VideoEngineKind::Sculta),
                "alias={alias}"
            );
        }
        assert_eq!(
            VideoEngineKind::parse("hybrid"),
            Some(VideoEngineKind::Hybrid)
        );
    }

    #[test]
    fn video_engine_kind_serde_and_display_roundtrip() {
        assert_eq!(VideoEngineKind::ALL.len(), 8);
        for kind in VideoEngineKind::ALL {
            let json = serde_json::to_string(&kind).expect("serialize");
            let parsed: VideoEngineKind = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(parsed, kind);
            assert_eq!(format!("{kind}"), kind.as_str());
            assert_eq!(VideoEngineKind::parse(kind.as_str()), Some(kind));
            assert_ne!(kind.label(), "");
        }
    }
}
