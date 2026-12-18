use crate::ArtifactHash;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LifecycleStage {
    Draft,
    TechnicalCheck,
    EditorialReview,
    HumanAccepted,
    Submitted,
    Live,
}

impl LifecycleStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::TechnicalCheck => "technical-check",
            Self::EditorialReview => "editorial-review",
            Self::HumanAccepted => "human-accepted",
            Self::Submitted => "submitted",
            Self::Live => "live",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "draft" => Some(Self::Draft),
            "technical-check" => Some(Self::TechnicalCheck),
            "editorial-review" => Some(Self::EditorialReview),
            "human-accepted" => Some(Self::HumanAccepted),
            "submitted" => Some(Self::Submitted),
            "live" => Some(Self::Live),
            _ => None,
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Self::Draft => 0,
            Self::TechnicalCheck => 1,
            Self::EditorialReview => 2,
            Self::HumanAccepted => 3,
            Self::Submitted => 4,
            Self::Live => 5,
        }
    }
}

impl fmt::Display for LifecycleStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ProjectKind {
    CodeFilm,
    Recorded,
    Hybrid,
}

impl ProjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CodeFilm => "code-film",
            Self::Recorded => "recorded",
            Self::Hybrid => "hybrid",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "code-film" => Some(Self::CodeFilm),
            "recorded" => Some(Self::Recorded),
            "hybrid" => Some(Self::Hybrid),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ReviewVerdict {
    Pass,
    Fail,
    Dissent,
}

impl ReviewVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Dissent => "dissent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            "dissent" => Some(Self::Dissent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ActionClass {
    Spend,
    CloudUpload,
    Publish,
    ExternalMessage,
    DestructiveDelete,
    GitPush,
    /// Running project-controlled code (Remotion, `FFrames`) at an agent's request.
    RunCode,
}

impl ActionClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spend => "spend",
            Self::CloudUpload => "cloud-upload",
            Self::Publish => "publish",
            Self::ExternalMessage => "external-message",
            Self::DestructiveDelete => "destructive-delete",
            Self::GitPush => "git-push",
            Self::RunCode => "run-code",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "spend" => Some(Self::Spend),
            "cloud-upload" => Some(Self::CloudUpload),
            "publish" => Some(Self::Publish),
            "external-message" => Some(Self::ExternalMessage),
            "destructive-delete" => Some(Self::DestructiveDelete),
            "git-push" => Some(Self::GitPush),
            "run-code" => Some(Self::RunCode),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ApprovalDecision {
    Pending,
    Approved,
    Denied,
}

impl ApprovalDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Denied => "denied",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "approved" => Some(Self::Approved),
            "denied" => Some(Self::Denied),
            _ => None,
        }
    }
}

/// Who recorded an approval decision. Only `StudioUi` (a person clicking in the Clipnic
/// window) can grant an approval; any other channel (MCP, CLI, scripts, agents) may only
/// deny. The ledger refuses to authorize an approval that was not granted in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum DecisionChannel {
    StudioUi,
    Agent,
}

impl DecisionChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StudioUi => "studio-ui",
            Self::Agent => "agent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "studio-ui" => Some(Self::StudioUi),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }
}

/// Typestate proof that a staged media file has passed full ffmpeg decode and SHA-256 hashing.
/// Only `vh-media::verify_full_decode` constructs this value; atomic promotion consumes it.
#[derive(Debug)]
pub struct DecodedArtifact {
    staging_path: PathBuf,
    sha256: ArtifactHash,
    ffprobe_json: String,
}

impl DecodedArtifact {
    /// Constructor intended strictly for verified full-decode pipelines.
    pub fn from_verified_decode(
        staging_path: PathBuf,
        sha256: ArtifactHash,
        ffprobe_json: String,
    ) -> Self {
        Self {
            staging_path,
            sha256,
            ffprobe_json,
        }
    }

    pub fn staging_path(&self) -> &Path {
        &self.staging_path
    }

    pub fn sha256(&self) -> ArtifactHash {
        self.sha256
    }

    pub fn ffprobe_json(&self) -> &str {
        &self.ffprobe_json
    }
}
