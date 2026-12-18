//! Deterministic slash-command resolution, zero-latency capability pre-routing,
//! and per-run MCP 2.0 runtime attachment helpers for `vh-app` chat entrypoints.
//!
//! Ready to wire from `crates/vh-app/src/main.rs` (`mod chat_routing;` alongside
//! `mod prompt_context;`, or promote both to `pub mod` to avoid `private_interfaces`)
//! and `crates/vh-app/src/state.rs` (normal chat, docked studio chat `@mentions`,
//! Library "Run Skill" / "Launch Workflow" actions, and Settings MCP toggle).

use crate::prompt_context::{
    LiveStudioSnapshot, SpecialistPromptContext, StudioPromptParts,
    build_studio_prompt_parts_with_specialist,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use vh_core::EngineKind;
use vh_ledger::Ledger;
use vh_runtime::{
    BuiltPrompt, McpStdioAttachment, PromptExtras, PromptInput, ResolvedSkillPayload, RunRequest,
    binary_dir_for_prepend_path, build_mcp_attachment_for_run, build_prompt_with_extras,
    build_recommended_routes_hint, build_studio_env_for_run, resolve_explicit_slash_or_action,
    resolve_library_skill_action, resolve_library_workflow_action,
};
use vh_vault::AiRoleContract;

/// Default maximum recommended capability pointers injected into `<recommended_studio_tools>`.
pub const DEFAULT_MAX_RECOMMENDED_ROUTES: usize = 4;

/// Optional explicit Library button trigger passed alongside a chat turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryChatAction {
    RunSkill { slug: String },
    LaunchWorkflow { workflow_id: String },
}

/// Studio-level settings controlling per-run MCP attachment and pre-routing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRoutingSettings {
    pub attach_studio_mcp_per_run: bool,
    pub enable_capability_prerouting: bool,
    pub max_recommended_routes: usize,
}

impl Default for ChatRoutingSettings {
    fn default() -> Self {
        Self {
            attach_studio_mcp_per_run: true,
            enable_capability_prerouting: true,
            max_recommended_routes: DEFAULT_MAX_RECOMMENDED_ROUTES,
        }
    }
}

/// Resolved per-turn routing output ready to assemble a prompt and configure `RunRequest`.
#[derive(Debug, Clone)]
pub struct PreparedChatTurn {
    pub effective_user_turn: String,
    pub resolved_skill: Option<ResolvedSkillPayload>,
    pub recommended_routes_block: Option<String>,
    pub prompt_parts: StudioPromptParts,
    pub prompt_extras: PromptExtras,
    pub mcp_attachment: Option<McpStdioAttachment>,
    pub studio_env: BTreeMap<String, String>,
    pub prepend_path: Option<PathBuf>,
}

/// Parameters for preparing a single studio chat turn (normal chat, `@mention`, or Library button).
#[derive(Debug, Clone)]
pub struct PrepareChatTurnParams<'a> {
    pub vault_root: &'a Path,
    pub vh_bin: &'a Path,
    pub socket_path: Option<&'a Path>,
    pub project_slug: Option<&'a str>,
    pub engine: EngineKind,
    pub role: Option<&'a AiRoleContract>,
    pub raw_user_text: &'a str,
    pub library_action: Option<&'a LibraryChatAction>,
    pub settings: &'a ChatRoutingSettings,
}

/// Resolves explicit slash/Library invocations, runs the zero-latency `vh-ledger`
/// capability pre-router (skipping conversational turns), partitions prompt context,
/// and prepares per-run MCP 2.0 + studio environment config.
pub fn prepare_chat_turn(
    ledger: Option<&Ledger>,
    snapshot: &LiveStudioSnapshot,
    params: &PrepareChatTurnParams<'_>,
) -> PreparedChatTurn {
    // 1. Deterministic Partition A resolution from explicit Library button or leading slash/URI.
    let resolved_skill = match params.library_action {
        Some(LibraryChatAction::RunSkill { slug }) => {
            resolve_library_skill_action(params.vault_root, slug, params.raw_user_text)
        }
        Some(LibraryChatAction::LaunchWorkflow { workflow_id }) => {
            resolve_library_workflow_action(params.vault_root, workflow_id, params.raw_user_text)
        }
        None => resolve_explicit_slash_or_action(params.vault_root, params.raw_user_text),
    };

    let effective_user_turn = match &resolved_skill {
        Some(payload) if !payload.remaining_user_text.is_empty() => {
            payload.remaining_user_text.clone()
        }
        Some(payload) => format!("Execute {} for the active studio context.", payload.uri),
        None => params.raw_user_text.trim().to_owned(),
    };

    let active_skill_block = resolved_skill.as_ref().map(|payload| {
        format!(
            "Source: {} ({})\n\n{}",
            payload.uri, payload.source_rel_path, payload.markdown
        )
    });

    // 2. Zero-latency capability pre-routing (skipped when conversational or explicit skill loaded).
    let role_skills: Vec<String> = params.role.map_or_default(|r| r.skills.clone());
    let role_brains: Vec<String> = params.role.map_or_default(|r| r.brains.clone());
    let soul_markdown = params.role.and_then(|r| r.soul_markdown.clone());

    let recommended_routes_block = if params.settings.enable_capability_prerouting
        && active_skill_block.is_none()
    {
        ledger.and_then(|l| {
            build_recommended_routes_hint(
                l,
                &effective_user_turn,
                &role_skills,
                params.settings.max_recommended_routes,
            )
        })
    } else {
        None
    };

    // 3. Cache-stable + CaMeL-fenced prompt assembly.
    let specialist_ctx = SpecialistPromptContext {
        studio_vault_root: Some(params.vault_root.to_path_buf()),
        soul_markdown,
        skills: role_skills,
        brains: role_brains,
        active_skill_block,
        recommended_routes_block: recommended_routes_block.clone(),
    };
    let (prompt_parts, prompt_extras) =
        build_studio_prompt_parts_with_specialist(snapshot, &specialist_ctx);

    // 4. Scoped per-run MCP 2.0 attachment and non-secret studio env.
    let studio_env = build_studio_env_for_run(
        params.vault_root,
        params.project_slug,
        params.socket_path,
        params.engine,
    );
    let mcp_attachment = params.settings.attach_studio_mcp_per_run.then(|| {
        build_mcp_attachment_for_run(
            params.vh_bin,
            params.vault_root,
            params.project_slug,
            params.socket_path,
            params.engine,
        )
    });
    let prepend_path = binary_dir_for_prepend_path(params.vh_bin);

    PreparedChatTurn {
        effective_user_turn,
        resolved_skill,
        recommended_routes_block,
        prompt_parts,
        prompt_extras,
        mcp_attachment,
        studio_env,
        prepend_path,
    }
}

/// Assembles the final `BuiltPrompt` using the prepared turn's `PromptExtras`.
pub fn build_prompt_for_prepared_turn(
    input: &PromptInput,
    prepared: &PreparedChatTurn,
) -> BuiltPrompt {
    build_prompt_with_extras(input, &prepared.prompt_extras)
}

/// Applies the prepared turn's MCP attachment, non-secret studio env (merged without
/// clobbering existing keys), and `PATH` prepend onto a `RunRequest` cleanly.
pub fn attach_routing_to_run_request(
    mut req: RunRequest,
    prepared: &PreparedChatTurn,
) -> RunRequest {
    if let Some(att) = &prepared.mcp_attachment {
        req = req.with_mcp_server_cmd(att.clone());
    }
    for (k, v) in &prepared.studio_env {
        req = req.with_studio_env_var(k.clone(), v.clone());
    }
    if let Some(dir) = &prepared.prepend_path {
        req = req.with_prepend_path(dir.clone());
    }
    req
}
