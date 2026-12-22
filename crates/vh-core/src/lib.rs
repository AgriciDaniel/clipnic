pub mod api_keys;
pub mod chat;
pub mod compat;
pub mod error;
pub mod failure;
pub mod fs;
pub mod ids;
pub mod ipc;
pub mod paid_video;
pub mod proc;
pub mod stage;
pub mod storyboard;

pub use chat::{
    AgentId, ConversationId, CriticStatus, CriticVerdict, EngineKind, ExecutionMode, MessageId,
    MessageRole, ReasoningEffort, RenderJobId, StudioArtifactCard, StudioArtifactKind,
    StudioEvent, ToolStepRecord, VideoEngineKind,
};
pub use error::CoreError;
pub use ids::{ArtifactHash, ClientRequestId, ConfinedPath, HerdrPaneId, ProjectSlug};
pub use ipc::{
    AgentSlotKind, AnnotationStatus, FrameAnnotation, HerdrAgentState, IPC_SCHEMA_VERSION,
    IpcEnvelope, IpcRequest, IpcResponse, ProjectSummary, SceneCard, SceneStatus, SlotSnapshot,
};
pub use stage::{
    ActionClass, ApprovalDecision, DecisionChannel, DecodedArtifact, LifecycleStage, ProjectKind,
    ReviewVerdict,
};
pub use storyboard::{
    Aperture, CameraBody, CameraMotionPreset, CameraOpticsCatalog, CameraOpticsSpec,
    DEFAULT_CINEMA_COST_MODE, HYBRID_STORYBOARD_SCHEMA_VERSION, HybridStoryboard, LensMm,
    LightingWorld, MixedMediaPass, OpticsPresetEntry, SLOP_BANLIST_PHRASES, StoryboardShot,
    StoryboardValidationIssue, StoryboardValidationReport, ValidationSeverity, VisualCarrierKind,
    validate_storyboard_anti_slop, validate_storyboard_rel_path,
};

/// Computes the canonical SHA-256 `ArtifactHash` binding an approval gate to its
/// `(action_class, project_slug, target)` tuple across MCP, CLI, and ledger consumers.
pub fn action_hash_for(
    action_class: ActionClass,
    slug: &ProjectSlug,
    target: &str,
) -> ArtifactHash {
    ArtifactHash::of_slice(
        format!("{}:{}:{target}", action_class.as_str(), slug.as_str()).as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_validation_rejects_traversal_and_uppercase() {
        assert!(ProjectSlug::parse("my-film-01").is_ok());
        assert!(ProjectSlug::parse("../escape").is_err());
        assert!(ProjectSlug::parse("BadUpper").is_err());
        assert!(ProjectSlug::parse("").is_err());
    }

    #[test]
    fn pane_id_rejects_shell_metacharacters() {
        assert!(HerdrPaneId::parse("w1:p2").is_ok());
        assert!(HerdrPaneId::parse("w1;rm -rf /").is_err());
        assert!(HerdrPaneId::parse("$(whoami)").is_err());
    }

    #[test]
    fn hash_round_trip() {
        let h = ArtifactHash::of_slice(b"clipnic");
        let parsed: ArtifactHash = h.to_hex().parse().expect("valid hex");
        assert_eq!(h, parsed);
    }

    #[test]
    fn action_hash_for_is_canonical_and_order_sensitive() {
        let slug = ProjectSlug::parse("demo-cut").expect("valid slug");
        let expected = ArtifactHash::of_slice(b"spend:demo-cut:flow:demo-cut:shot-01");
        assert_eq!(
            action_hash_for(ActionClass::Spend, &slug, "flow:demo-cut:shot-01"),
            expected
        );
        assert_ne!(
            action_hash_for(ActionClass::Publish, &slug, "flow:demo-cut:shot-01"),
            expected
        );
    }
}
