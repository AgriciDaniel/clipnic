//! Deep-module MCP 2.0 tool schemas, runtime JSON Schema 2020-12 validator,
//! 12 primary studio tools, and transparent compatibility dispatch aliases.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Map, Value, json};
use vh_codefilm::sculta::{
    SCULTA_ALLOWED_CAMERA_MOTIONS, ScultaAdapter, ScultaEvalOptions, ScultaVideoOptions,
};
use vh_codefilm::{
    CodeFilmError, DarwinAdapter, DesignTokenSet, FFramesAdapter, FFramesPreset, HuashuAdapter,
    HuashuCommandOutput, HuashuDesignAdapter, HuashuMotionAdapter, HuashuMotionRenderOptions,
    HuashuMotionSoundOptions, HuashuRenderSpecOptions, HuashuRenderStillsOptions, NuwaAdapter,
    PreviewRequest, Remotion21stAdapter, RemotionTemplateKind, RenderAdapter, RenderRequest,
    STORYBOARD_REL_PATH, ScaffoldRequest, StoryboardAssemblyOptions,
    assemble_storyboard_to_timeline, compile_storyboard_directions, generate_contact_sheet,
    load_storyboard, looks_like_url_or_scheme, project_has_real_media_or_ui,
    save_storyboard_atomic, validate_darwin_key_outside_out, validate_motion_target,
    validate_offline_origin_allowlist, validate_ref_board_url, validate_storyboard_in_project,
};
use vh_core::{
    ActionClass, AgentId, ApprovalDecision, ArtifactHash, CameraOpticsSpec, ClientRequestId,
    ConfinedPath, ConversationId, CriticStatus, CriticVerdict, DecisionChannel, EngineKind,
    ExecutionMode, HybridStoryboard, IpcRequest, MessageRole, ProjectKind, ProjectSlug,
    ReasoningEffort, StudioEvent, VideoEngineKind,
};
use vh_edl::{
    EditDecisionList, ExportPresetKind, TimelineClip, export_fcpxml_1_10, export_kdenlive_mlt,
    export_otio_json,
};
use vh_ledger::{
    CreateTaskParams, Ledger, LedgerError, MessageStatus, NewConversationParams,
    NewMessageParams, TaskStatus, match_capability_routes_from_vault_read_only,
};
use vh_media::anti_slideshow::{AntiSlideshowConfig, run_anti_slideshow_gate};
use vh_media::{
    EarshotAdapter, GuardConfig, OpenArchiveProvider, doctor as media_doctor,
    extract_preview_frame_png, probe_json, search_open_archive, sha256_file,
};
use vh_runtime::{DecisionAuthority, LayaDecisionEngine, ProposedAction, verify_authority_allowed};
use vh_score::{evaluate_project, run_visual_qc_summary};
use vh_timeline::{
    CaptionClip, OverlayKind, SourceCutOptions, TimelineHistory, TimelineOp,
    TimelineSuggestionBatch, VideoTrackClip,
};
use vh_transcript::{
    CaptionCue, CaptionQcConfig, RoughCutConfig, RoughCutReason, TranscriptWord, WordStamp,
    apply_mishear_dictionary, build_short_candidates, captions_through_cut,
    detect_rough_cut_candidates, lint_caption_cues, parse_parakeet_words,
    transcribe_with_parakeet, write_transcript_files,
};
use vh_vault::{
    LinkGraph, NeighborDirection, RagIndex, RagQueryOptions, StudioVault, TrustTier,
    classify_trust_tier, wrap_untrusted_data,
};

use super::catalog::{
    ResourceError, normalize_safe_rel_path, parse_claim_ledger, parse_source_ledger,
    read_regular_file_bounded,
};
use super::{
    JSON_SCHEMA_2020_12, MAX_CONCURRENT_MEDIA_TASKS, MAX_RESOURCE_BYTES, McpServerState,
    MediaHandleRecord,
};
use crate::{
    ReadOnlyLedgerOpen, StudioEventBus, call_or_fallback, handle_request_with_bus,
    open_ledger_for_read, query_design_board, query_design_catalog, studio_timeline_apply_checked,
    studio_timeline_get, studio_timeline_undo_checked,
};

/// JSON-RPC protocol error returned by tool validation before execution.
#[derive(Debug, Clone)]
pub struct ToolRpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl ToolRpcError {
    fn invalid_params(data: Value) -> Self {
        Self {
            code: -32602,
            message: "Invalid params".to_owned(),
            data: Some(data),
        }
    }
}

/// Denylist for MCP2-SEC-009: MRTR Form Mode must NEVER ask for secrets or credentials.
const SECRET_FIELD_PATTERNS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "apikey",
    "clientsecret",
    "accesstoken",
    "refreshtoken",
    "authtoken",
    "oauthtoken",
    "idtoken",
    "bearertoken",
    "privatekey",
    "secretkey",
    "signingkey",
    "creditcard",
    "cardnumber",
    "credential",
    "ssn",
    "socialsecurity",
    "cvv",
    "cvc",
    "pincode",
    "secret",
    "bearer",
];

const SECRET_FIELD_BOUNDED_WORDS: &[&str] = &["pin", "token"];
const MAX_SECRET_WALK_DEPTH: usize = 8;
const MAX_SECRET_WALK_NODES: usize = 512;

fn extract_identifier_words(raw: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_is_lower_or_digit = false;

    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_is_lower_or_digit && !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            cur.push(ch.to_ascii_lowercase());
            prev_is_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
            prev_is_lower_or_digit = false;
        } else {
            prev_is_lower_or_digit = false;
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn is_forbidden_secret_field(name: &str) -> bool {
    let normalized: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if normalized.is_empty() {
        return false;
    }
    if SECRET_FIELD_PATTERNS
        .iter()
        .any(|pat| normalized.contains(pat))
    {
        return true;
    }
    extract_identifier_words(name)
        .iter()
        .any(|word| SECRET_FIELD_BOUNDED_WORDS.contains(&word.as_str()))
}

fn value_contains_forbidden_secret_field(
    val: &Value,
    depth: usize,
    nodes_visited: &mut usize,
) -> bool {
    if depth > MAX_SECRET_WALK_DEPTH {
        return true;
    }
    *nodes_visited += 1;
    if *nodes_visited > MAX_SECRET_WALK_NODES {
        return true;
    }
    match val {
        Value::String(s) => is_forbidden_secret_field(s),
        Value::Array(arr) => arr
            .iter()
            .any(|item| value_contains_forbidden_secret_field(item, depth + 1, nodes_visited)),
        Value::Object(map) => map.iter().any(|(k, v)| {
            is_forbidden_secret_field(k)
                || value_contains_forbidden_secret_field(v, depth + 1, nodes_visited)
        }),
        _ => false,
    }
}

/// Returns the caller-provider wait timeout ceiling in seconds based on `CLIPNIC_CALLER_PROVIDER`.
///
/// - `codex` => 55s
/// - `claude` => 110s
/// - `agy` => 150s
/// - default / unknown => 55s
pub fn caller_provider_wait_cap_s() -> u64 {
    match vh_core::compat::var("CLIPNIC_CALLER_PROVIDER")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("claude") => 110,
        Some("agy" | "antigravity") => 150,
        _ => 55,
    }
}

/// Clamps a requested foreground wait timeout in seconds to the active caller provider ceiling.
pub fn clamp_wait_timeout_s(requested_s: u64) -> (u64, u64) {
    let cap = caller_provider_wait_cap_s();
    (requested_s.min(cap), cap)
}

fn tool_ok(structured: Value) -> Value {
    let compact = serde_json::to_string(&structured).unwrap_or_else(|_| "{}".to_owned());
    let mut obj = Map::new();
    obj.insert(
        "content".to_owned(),
        json!([{ "type": "text", "text": compact }]),
    );
    obj.insert("structuredContent".to_owned(), structured);
    obj.insert("isError".to_owned(), Value::Bool(false));
    Value::Object(obj)
}

/// SEP-1624: error tool results MUST omit `structuredContent`.
fn tool_err(error_obj: &Value) -> Value {
    let compact = serde_json::to_string(error_obj)
        .unwrap_or_else(|_| "{\"error\":\"tool_failed\"}".to_owned());
    json!({
        "content": [{ "type": "text", "text": compact }],
        "isError": true,
    })
}

fn push_home_alias_variants(variants: &mut Vec<String>, raw: &str) {
    if raw.is_empty() {
        return;
    }
    if !variants.iter().any(|v| v == raw) {
        variants.push(raw.to_owned());
    }
    if let Some(rest) = raw.strip_prefix("/var/home/") {
        let sibling = format!("/home/{rest}");
        if !variants.iter().any(|v| v == &sibling) {
            variants.push(sibling);
        }
    } else if let Some(rest) = raw.strip_prefix("/home/") {
        let sibling = format!("/var/home/{rest}");
        if !variants.iter().any(|v| v == &sibling) {
            variants.push(sibling);
        }
    }
}

pub(crate) fn sanitize_string_no_host_paths(raw: &str, vault_root: &Path) -> String {
    let mut out = raw.to_owned();
    let mut vault_variants: Vec<String> = Vec::new();
    if let Ok(canon) = std::fs::canonicalize(vault_root) {
        let s = canon.to_string_lossy().into_owned();
        push_home_alias_variants(&mut vault_variants, &s);
    }
    let root_s = vault_root.to_string_lossy().into_owned();
    push_home_alias_variants(&mut vault_variants, &root_s);
    vault_variants.sort_by_key(|a| std::cmp::Reverse(a.len()));
    for variant in &vault_variants {
        if matches!(variant.as_str(), "" | "." | "./" | "/") {
            continue;
        }
        out = out.replace(variant.as_str(), "studio-vault");
    }

    for env_key in ["CLIPNIC_DATA_DIR", "XDG_DATA_HOME"] {
        if let Some(val) = vh_core::compat::var_os(env_key) {
            let mut variants: Vec<String> = Vec::new();
            if let Ok(canon) = std::fs::canonicalize(Path::new(&val)) {
                let s = canon.to_string_lossy().into_owned();
                push_home_alias_variants(&mut variants, &s);
            }
            let raw_s = val.to_string_lossy().into_owned();
            push_home_alias_variants(&mut variants, &raw_s);
            variants.sort_by_key(|a| std::cmp::Reverse(a.len()));
            for variant in &variants {
                out = out.replace(variant.as_str(), "$CLIPNIC_DATA");
            }
        }
    }

    if let Some(home) = std::env::var_os("HOME") {
        let mut home_variants: Vec<String> = Vec::new();
        if let Ok(canon_home) = std::fs::canonicalize(Path::new(&home)) {
            let s = canon_home.to_string_lossy().into_owned();
            push_home_alias_variants(&mut home_variants, &s);
        }
        let home_s = home.to_string_lossy().into_owned();
        push_home_alias_variants(&mut home_variants, &home_s);
        home_variants.sort_by_key(|a| std::cmp::Reverse(a.len()));
        for variant in &home_variants {
            out = out.replace(variant.as_str(), "~");
        }
    }

    // Always run generic home-prefix scrubbing unconditionally so paths referencing
    // other host users or /var/home <-> /home aliases never leak even when HOME is set.
    for prefix in ["/var/home/", "/home/", "/Users/"] {
        let mut search_from = 0usize;
        while let Some(rel_idx) = out[search_from..].find(prefix) {
            let idx = search_from + rel_idx;
            let after_prefix = idx + prefix.len();
            let user_len = out[after_prefix..]
                .find(['/', '\\', ' ', '"', '\'', ':', ',', ')', ']', '}', '\n', '\r', '\t'])
                .unwrap_or(out.len() - after_prefix);
            if user_len == 0 {
                search_from = after_prefix;
                continue;
            }
            out.replace_range(idx..after_prefix + user_len, "~");
            search_from = idx + 1;
        }
    }
    out
}

pub(crate) fn sanitize_value_no_host_paths(val: &mut Value, vault_root: &Path) {
    match val {
        Value::String(s) => {
            *s = sanitize_string_no_host_paths(s, vault_root);
        }
        Value::Array(arr) => {
            for item in arr {
                sanitize_value_no_host_paths(item, vault_root);
            }
        }
        Value::Object(map) => {
            let original = std::mem::take(map);
            for (k, mut v) in original {
                let clean_k = sanitize_string_no_host_paths(&k, vault_root);
                sanitize_value_no_host_paths(&mut v, vault_root);
                map.insert(clean_k, v);
            }
        }
        _ => {}
    }
}

/// Item schema for one word of a transcript (`vh_transcript::WordStamp`).
fn word_stamp_item_schema() -> Value {
    json!({
        "type": "object",
        "required": ["word", "start_sec", "end_sec"],
        "properties": {
            "word": { "type": "string" },
            "start_sec": { "type": "number", "minimum": 0 },
            "end_sec": { "type": "number", "minimum": 0 },
            "flagged_mishear": { "type": "string" },
            "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
        }
    })
}

/// Item schema for one caption cue (`vh_transcript::CaptionCue`).
fn caption_cue_item_schema() -> Value {
    json!({
        "type": "object",
        "required": ["index", "start_sec", "end_sec", "lines"],
        "properties": {
            "index": { "type": "integer", "minimum": 0 },
            "start_sec": { "type": "number", "minimum": 0 },
            "end_sec": { "type": "number", "minimum": 0 },
            "lines": { "type": "array", "maxItems": 4, "items": { "type": "string" } }
        }
    })
}

/// Item schema for one scene of a plan (`vh_core::SceneCard`).
fn scene_card_item_schema() -> Value {
    json!({
        "type": "object",
        "required": [
            "scene_id", "project_slug", "title", "summary", "acceptance_criteria",
            "start_ms", "duration_ms", "status"
        ],
        "properties": {
            "scene_id": { "type": "string", "minLength": 1, "maxLength": 128 },
            "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
            "title": { "type": "string", "maxLength": 200 },
            "summary": { "type": "string", "maxLength": 4000 },
            "acceptance_criteria": { "type": "array", "maxItems": 32, "items": { "type": "string" } },
            "start_ms": { "type": "integer", "minimum": 0 },
            "duration_ms": { "type": "integer", "minimum": 0 },
            "status": {
                "type": "string",
                "enum": ["planned", "in-progress", "ready-to-watch", "approved"]
            }
        }
    })
}

/// Item schema for one MRTR approval form field: a field name, or a field object.
fn approval_field_item_schema() -> Value {
    json!({
        "anyOf": [
            { "type": "string", "minLength": 1, "maxLength": 128 },
            {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "type": { "type": "string", "maxLength": 32 },
                    "label": { "type": "string", "maxLength": 200 },
                    "description": { "type": "string", "maxLength": 500 }
                }
            }
        ]
    })
}

/// Item schema for one `vh_timeline::TimelineOp`: `op` names the operation and the other
/// fields are the union of every operation's fields (each operation uses its own subset).
fn timeline_op_item_schema() -> Value {
    let transition = json!({
        "type": "string",
        "enum": [
            "cut", "fade", "dissolve", "wipe-left", "wipe-right", "slide-left", "smooth-left",
            "circle-open", "fade-white", "radial", "diag-tl", "zoom-in"
        ]
    });
    let motion = json!({
        "type": "string",
        "enum": [
            "none", "slow-push-in", "slow-pull-out", "proof-punch-in", "detail-glide-left",
            "detail-glide-right", "stakes-push", "comprehension-hold"
        ]
    });
    let ms = json!({ "type": "integer", "minimum": 0 });
    let color_schema = json!({
        "type": "object",
        "required": ["exposure", "contrast", "saturation", "temperature"],
        "properties": {
            "exposure": { "type": "number" },
            "contrast": { "type": "number" },
            "saturation": { "type": "number" },
            "temperature": { "type": "number" },
            "lut_path": { "type": "string", "maxLength": 300 }
        }
    });
    let transform_schema = json!({
        "type": "object",
        "required": ["scale", "x_offset", "y_offset"],
        "properties": {
            "scale": { "type": "number" },
            "x_offset": { "type": "number" },
            "y_offset": { "type": "number" },
            "ken_burns_end_scale": { "type": "number" },
            "flip_x": { "type": "boolean" },
            "flip_y": { "type": "boolean" },
            "rotation_deg": { "type": "number" },
            "opacity": { "type": "number", "minimum": 0, "maximum": 1 },
            "crop": {
                "type": "object",
                "properties": {
                    "top": { "type": "number" },
                    "right": { "type": "number" },
                    "bottom": { "type": "number" },
                    "left": { "type": "number" }
                }
            },
            "motion_preset": motion
        }
    });
    let overlay_schema = json!({
        "type": "object",
        "required": [
            "overlay_id", "kind", "source_or_text", "start_ms", "duration_ms",
            "x_norm", "y_norm", "scale", "opacity"
        ],
        "properties": {
            "overlay_id": { "type": "string", "maxLength": 128 },
            "kind": {
                "type": "string",
                "enum": ["video-pip", "image", "text-title", "lower-third"]
            },
            "source_or_text": { "type": "string", "maxLength": 2000 },
            "start_ms": ms,
            "duration_ms": ms,
            "x_norm": { "type": "number" },
            "y_norm": { "type": "number" },
            "scale": { "type": "number" },
            "opacity": { "type": "number", "minimum": 0, "maximum": 1 }
        }
    });
    let track_schema = json!({
        "type": "object",
        "required": [
            "track_id", "asset_path", "label", "start_ms", "duration_ms", "gain_db",
            "duck_under_voice", "muted"
        ],
        "properties": {
            "track_id": { "type": "string", "maxLength": 128 },
            "asset_path": { "type": "string", "maxLength": 300 },
            "label": { "type": "string", "maxLength": 200 },
            "start_ms": ms,
            "duration_ms": ms,
            "gain_db": { "type": "number" },
            "duck_under_voice": { "type": "boolean" },
            "muted": { "type": "boolean" }
        }
    });
    let marker_schema = json!({
        "type": "object",
        "required": ["marker_id", "timeline_ms", "label"],
        "properties": {
            "marker_id": { "type": "string", "maxLength": 128 },
            "timeline_ms": ms,
            "label": { "type": "string", "maxLength": 200 }
        }
    });
    let keyframes_schema = json!({
        "type": "array",
        "maxItems": 500,
        "items": {
            "type": "object",
            "required": ["time_ms", "property", "value", "easing"],
            "properties": {
                "time_ms": ms,
                "property": { "type": "string", "maxLength": 64 },
                "value": { "type": "number" },
                "easing": {
                    "type": "string",
                    "enum": ["linear", "ease-in", "ease-out", "ease-in-out", "spring", "hold"]
                }
            }
        }
    });
    let mut props = Map::new();
    for part in [
        json!({
        "op": {
            "type": "string",
            "enum": [
                "add_clip", "split_at", "trim_clip", "reorder_clip", "delete_clip",
                "set_transition", "set_color", "set_transform", "set_audio", "add_overlay",
                "remove_overlay", "add_audio_bed", "update_caption", "slip_clip",
                "set_track_lock", "set_marker", "set_motion_preset", "set_keyframes",
                "set_canvas_spec", "set_track_state", "set_clip_sync_link"
            ]
        },
        "clip_id": { "type": "string", "maxLength": 128 },
        "asset_path": { "type": "string", "maxLength": 300 },
        "label": { "type": "string", "maxLength": 200 },
        "duration_ms": ms,
        "insert_at": { "type": "integer", "minimum": 0 },
        "timeline_ms": ms,
        "source_in_ms": ms,
        "source_out_ms": ms,
        "from_idx": { "type": "integer", "minimum": 0 },
        "to_idx": { "type": "integer", "minimum": 0 },
        "ripple": { "type": "boolean" },
        "kind": transition,
        "color": color_schema,
        "transform": transform_schema
        }),
        json!({
        "speed": { "type": "number" },
        "gain_db": { "type": "number" },
        "fade_in_ms": ms,
        "fade_out_ms": ms,
        "muted": { "type": "boolean" },
        "overlay": overlay_schema,
        "overlay_id": { "type": "string", "maxLength": 128 },
        "track": track_schema,
        "cue_id": { "type": "string", "maxLength": 128 },
        "start_ms": ms,
        "end_ms": ms,
        "text": { "type": "string", "maxLength": 2000 },
        "delta_source_ms": { "type": "integer" },
        "source_total_ms": ms,
        "track_id": { "type": "string", "maxLength": 128 },
        "locked": { "type": "boolean" },
        "marker": marker_schema,
        "preset": motion,
        "keyframes": keyframes_schema,
        "width": { "type": "integer", "minimum": 16, "maximum": 8192 },
        "height": { "type": "integer", "minimum": 16, "maximum": 8192 },
        "fps": { "type": "integer", "minimum": 1, "maximum": 240 },
        "visible": { "type": "boolean" },
        "solo": { "type": "boolean" },
        "sync_link": { "type": "string", "maxLength": 128 }
        }),
    ] {
        if let Value::Object(map) = part {
            props.extend(map);
        }
    }
    json!({
        "type": "object",
        "description": "One timeline edit. Fields per op: add_clip(asset_path, label, duration_ms, insert_at), split_at(timeline_ms), trim_clip(clip_id, source_in_ms, source_out_ms), reorder_clip(from_idx, to_idx), delete_clip(clip_id, ripple), set_transition(clip_id, kind, duration_ms), set_color(clip_id, color), set_transform(clip_id, transform), set_audio(clip_id, speed, gain_db, fade_in_ms, fade_out_ms, muted), add_overlay(overlay), remove_overlay(overlay_id), add_audio_bed(track), update_caption(cue_id, start_ms, end_ms, text), slip_clip(clip_id, delta_source_ms, source_total_ms), set_track_lock(track_id, locked), set_marker(marker), set_motion_preset(clip_id, preset), set_keyframes(clip_id, keyframes), set_canvas_spec(width, height, fps), set_track_state(track_id, visible, locked, muted, solo), set_clip_sync_link(clip_id, sync_link).",
        "required": ["op"],
        "properties": props
    })
}

fn studio_media_tool_input_schema() -> Value {
    let mut props = Map::new();
    let base = json!({
        "action": {
            "type": "string",
            "enum": [
                "probe",
                "sculta",
                "earshot",
                "open_archive_search",
                "transcript_mine",
                "transcribe",
                "rough_cut",
                "caption_qc",
                "huashu",
                "huashu_motion",
                "huashu_art",
                "huashu_design",
                "nuwa",
                "darwin",
                "fframes",
                "remotion",
                "polish",
                "render",
                "hybrid_director"
            ]
        },
        "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
        "rel_path": { "type": "string", "minLength": 1, "maxLength": 300 },
        "timeout_ms": { "type": "integer", "minimum": 1, "maximum": 1800000, "description": "Parakeet deadline for transcribe, default 30 minutes." },
        "query": { "type": "string", "minLength": 1, "maxLength": 500 },
        "url": { "type": "string", "minLength": 1, "maxLength": 1000 },
        "provider": { "type": "string", "minLength": 1, "maxLength": 64 },
        "idempotency_key": { "type": "string", "minLength": 1, "maxLength": 128 },
        "approval_id": { "type": "string", "minLength": 1, "maxLength": 128, "description": "A run-code approval granted by a person in the Clipnic window. Required for remotion preview/render and fframes render." },
        "words": { "type": "array", "maxItems": 20000, "items": word_stamp_item_schema() },
        "cues": { "type": "array", "maxItems": 5000, "items": caption_cue_item_schema() },
        "filter": { "type": "string", "minLength": 1, "maxLength": 128 },
        "subcommand": { "type": "string", "minLength": 1, "maxLength": 64 },
        "template": { "type": "string", "minLength": 1, "maxLength": 64 },
        "format": { "type": "string", "enum": ["mp4", "mov", "webm", "gif", "pdf", "pptx"] },
        "out_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "holdout_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "key_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "arm_a_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "arm_b_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "votes_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "sources": { "type": "array", "minItems": 1, "maxItems": 32, "items": { "type": "string", "maxLength": 1000 } },
        "allowed_origins": { "type": "array", "maxItems": 32, "items": { "type": "string", "maxLength": 500 } },
        "allow_remote_origins": { "type": "boolean" },
        "allow_network": { "type": "boolean" },
        "strict": { "type": "boolean" },
        "route": { "type": "string", "enum": ["a", "b"] },
        "judges": { "type": "integer", "minimum": 1, "maximum": 25 }
    });
    if let Value::Object(map) = base {
        props.extend(map);
    }

    let sculta = json!({
        "sculta_action": {"type":"string", "enum":["doctor","eval","render_video","lint","inspect","spec"]},
        "script": {"type":"string", "minLength":1, "maxLength":131072},
        "asset_slug": {"type":"string", "minLength":1, "maxLength":64},
        "unit": {"type":"string", "enum":["m","cm","mm","um","in","ft"]},
        "export_ext": {"type":"string", "enum":vh_codefilm::sculta::SCULTA_ALLOWED_EXPORT_EXTS},
        "render_preview": {"type":"boolean"},
        "render_view": {"type":"string", "enum":["quad","front","back","right","left","top","iso"]},
        "render_size": {"type":"integer", "minimum":1, "maximum":4096},
        "draw_blueprint": {"type":"boolean"},
        "scene": {"type":"boolean"},
        "allow_project_imports": {"type":"boolean", "description":"Default false (--no-fs). When true, Sculta allows mesh load() only inside the canonical project root."},
        "profile": {"type":"string", "enum":["general","mechanical","print"]},
        "topic": {"type":"string", "enum":["deform","curves","uv","remesh","scene"]},
        "gbnf": {"type":"boolean"},
        "camera_motion": {"type":"string", "enum":SCULTA_ALLOWED_CAMERA_MOTIONS, "description":"Camera motion preset for render_video: orbit, hero_arc, dolly_in, elevate, or static."},
        "duration_secs": {"type":"number", "minimum":0.5, "maximum":20.0, "description":"Render duration in seconds (0.5..=20.0). Note: duration_secs * fps must be <= 600 frames; fps must be 12..=60 and dimensions 256..=1920 x 256..=1080."},
        "fov_y_degrees": {"type":"number", "minimum":15.0, "maximum":90.0},
        "elevation_deg": {"type":"number", "minimum":-60.0, "maximum":80.0},
        "export_glb": {"type":"boolean"}
    });
    if let Value::Object(map) = sculta {
        props.extend(map);
    }

    let parity = json!({
        "enable_signature": { "type": "boolean" },
        "at_csv": { "type": "string", "minLength": 1, "maxLength": 200 },
        "track_id": { "type": "string", "minLength": 1, "maxLength": 128 },
        "bpm": { "type": "integer", "minimum": 20, "maximum": 300 },
        "list": { "type": "boolean" },
        "off": { "type": "boolean" },
        "audio_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "video_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "start_sec": { "type": "number", "minimum": 0, "maximum": 86400 },
        "from_sec": { "type": "number", "minimum": 0, "maximum": 86400 },
        "to_sec": { "type": "number", "minimum": 0, "maximum": 86400 },
        "inputs_rel": {
            "type": "array",
            "minItems": 1,
            "maxItems": 64,
            "items": { "type": "string", "minLength": 1, "maxLength": 300 }
        },
        "fps": { "type": "number", "minimum": 0.1, "maximum": 240 },
        "crf": { "type": "integer", "minimum": 0, "maximum": 51 },
        "dry_run": { "type": "boolean" },
        "spec_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "project_dir_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "qa_dir_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "verify_notes_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "band": { "type": "integer", "minimum": 1, "maximum": 2000 },
        "thresh": { "type": "integer", "minimum": 0, "maximum": 255 },
        "width": { "type": "integer", "minimum": 64, "maximum": 7680 },
        "height": { "type": "integer", "minimum": 64, "maximum": 4320 },
        "solo": { "type": "string", "minLength": 1, "maxLength": 128 },
        "film": { "type": "string", "minLength": 1, "maxLength": 128 },
        "no_counter": { "type": "boolean" },
        "log_dir_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
        "viewport": { "type": "string", "minLength": 1, "maxLength": 32 },
        "mobile": { "type": "boolean" },
        "size": { "type": "string", "minLength": 1, "maxLength": 32 },
        "min_headline": { "type": "number", "minimum": 1, "maximum": 400 },
        "min_body": { "type": "number", "minimum": 1, "maximum": 200 },
        "min_label": { "type": "number", "minimum": 1, "maximum": 200 },
        "jpg": { "type": "boolean" },
        "limit": { "type": "integer", "minimum": 1, "maximum": 50 },
        "variations": { "type": "integer", "minimum": 1, "maximum": 8 }
    });
    if let Value::Object(map) = parity {
        props.extend(map);
    }

    let hybrid_director = json!({
        "title": { "type": "string", "minLength": 1, "maxLength": 200 },
        "preset": {
            "type": "string",
            "enum": [
                "1080p",
                "4k",
                "9x16",
                "youtube-1080p-fast",
                "youtube-4k-master",
                "vertical-short-9x16"
            ]
        },
        "render_out": { "type": "string", "minLength": 1, "maxLength": 300 },
        "use_nvenc": { "type": "boolean" },
        "director_action": {
            "type": "string",
            "enum": [
                "optics_presets",
                "init",
                "validate",
                "plan_shots",
                "assemble"
            ]
        }
    });
    if let Value::Object(map) = hybrid_director {
        props.extend(map);
    }

    json!({
        "$schema": JSON_SCHEMA_2020_12,
        "type": "object",
        "additionalProperties": false,
        "required": ["action"],
        "properties": Value::Object(props),
    })
}

/// Returns the 12 deep-module MCP 2.0 tool definitions advertised by `tools/list`.
pub fn public_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "studio_status",
            "description": "Return live IPC connectivity, cached studio-vault health, RAG cache freshness, project count, and degraded flags.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "include_projects": { "type": "boolean" },
                    "include_health": { "type": "boolean" }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["ok", "ipc_live", "project_count", "vault_health", "rag_cache", "degraded"],
                "properties": {
                    "ok": { "type": "boolean" },
                    "ipc_live": { "type": "boolean" },
                    "sculta": { "type": "object" },
                    "project_count": { "type": "integer", "minimum": 0 },
                    "projects": { "type": "array", "items": { "type": "object" } },
                    "vault_health": { "type": "object" },
                    "rag_cache": { "type": "object" },
                    "degraded": { "type": "boolean" },
                    "degraded_reasons": { "type": "array", "items": { "type": "string" } }
                }
            },
            "annotations": {
                "title": "Studio Status",
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_route_capability",
            "description": "Route a production request to the best Clipnic engine, skill, or workflow using SQLite capability routing and LinkGraph neighbors.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "minLength": 1, "maxLength": 1000 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20 },
                    "sync_vault": { "type": "boolean" }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["query", "recommended", "routes", "related_nodes"],
                "properties": {
                    "query": { "type": "string" },
                    "recommended": { "type": ["object", "null"] },
                    "routes": { "type": "array", "items": { "type": "object" } },
                    "related_nodes": { "type": "array", "items": { "type": "object" } }
                }
            },
            "annotations": {
                "title": "Route Studio Capability",
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_brain_query",
            "description": "Query the Two-Partition Brainstein RAG index, read vault notes with untrusted_data fences, inspect graph neighbors, claims, sources, Design Craft catalog/boards, or vault health.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["mode"],
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["search", "read_note", "graph_neighbors", "claims", "sources", "design_catalog", "design_board", "health"]
                    },
                    "query": { "type": "string", "minLength": 1, "maxLength": 1000 },
                    "scope": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "include_untrusted": { "type": "boolean" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 },
                    "max_chars": { "type": "integer", "minimum": 200, "maximum": 40000 },
                    "rel_path": { "type": "string", "minLength": 1, "maxLength": 300 },
                    "identifier": { "type": "string", "minLength": 1, "maxLength": 300 },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 2 },
                    "direction": { "type": "string", "enum": ["in", "out", "both"] },
                    "category": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "board_id": { "type": "string", "enum": ["D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "D9"] },
                    "claim_id": { "type": "string", "minLength": 1, "maxLength": 64 },
                    "source_id": { "type": "string", "minLength": 1, "maxLength": 64 }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["mode", "ok"],
                "properties": {
                    "mode": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Query Studio Brain",
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_project",
            "description": "Manage studio projects: list, show, create, upsert scene plans, open in desktop app, read/write confined PACKAGING.md, or list project files.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "show", "create", "plan_upsert", "open_in_app", "packaging_get", "packaging_set", "files_list"]
                    },
                    "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "kind": { "type": "string", "enum": ["recorded", "code-film", "hybrid"] },
                    "scenes": { "type": "array", "maxItems": 200, "items": scene_card_item_schema() },
                    "content": { "type": "string", "maxLength": 200000 }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["action", "ok"],
                "properties": {
                    "action": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Manage Studio Project",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_timeline",
            "description": "Inspect or edit a project multi-track timeline with CAS expected_revision guards, undo/redo, live app seek, and FCPXML/OTIO/Kdenlive export. apply_cuts cuts the transcript's rough-cut candidates (reasons, optional punch_in like \"1.1\" or \"1.0-1.2\", dry_run) out of the recording on V1 (rel_path, or the only file on V1) as one undo step; captions and markers follow the cut.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["action", "project_slug"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["get", "apply_ops", "apply_cuts", "undo", "redo", "seek_in_app", "export"]
                    },
                    "rel_path": { "type": "string", "minLength": 1, "maxLength": 300 },
                    "reasons": {
                        "type": "array",
                        "maxItems": 3,
                        "items": { "type": "string", "enum": ["long-silence", "filler-word", "repeated-take"] }
                    },
                    "punch_in": { "type": "string", "minLength": 1, "maxLength": 16 },
                    "dry_run": { "type": "boolean" },
                    "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "actor": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "summary": { "type": "string", "minLength": 1, "maxLength": 500 },
                    "expected_generation": {"type":"integer","minimum":0},
                    "expected_revision": { "type": "integer", "minimum": 0, "maximum": 10000000 },
                    "ops": { "type": "array", "maxItems": 200, "items": timeline_op_item_schema() },
                    "position_ms": { "type": "integer", "minimum": 0, "maximum": 86400000 },
                    "format": { "type": "string", "enum": ["fcpxml", "otio", "kdenlive-mlt"] },
                    "filename": { "type": "string", "minLength": 1, "maxLength": 128 }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["action", "ok"],
                "properties": {
                    "action": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Edit Studio Timeline",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_timeline_suggest",
            "description": "Stage, list, or apply TimelineSuggestionBatch proposals in confined project work/suggestions/ with live IPC notification.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["action", "project_slug"],
                "properties": {
                    "action": { "type": "string", "enum": ["stage", "list", "apply"] },
                    "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "batch_id": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "author": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "summary": { "type": "string", "minLength": 1, "maxLength": 500 },
                    "ops": { "type": "array", "maxItems": 200, "items": timeline_op_item_schema() },
                    "accepted_indices": { "type": "array", "maxItems": 200, "items": { "type": "integer", "minimum": 0 } },
                    "expected_generation": {"type":"integer","minimum":0},
                    "expected_revision": { "type": "integer", "minimum": 0, "maximum": 10000000 }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["action", "ok"],
                "properties": {
                    "action": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Stage or Apply Timeline Suggestions",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_look_at_shot",
            "description": "Inspect a confined project media file, optionally extract a frame or 3x2 contact sheet into work/look/, and register a compact media://<id>/probe handle with zero base64 stuffing.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["project_slug", "rel_path"],
                "properties": {
                    "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "rel_path": { "type": "string", "minLength": 1, "maxLength": 300 },
                    "mode": { "type": "string", "enum": ["probe", "frame", "contact_sheet"] },
                    "timestamp_ms": { "type": "integer", "minimum": 0, "maximum": 86400000 },
                    "cols": { "type": "integer", "minimum": 1, "maximum": 6 },
                    "rows": { "type": "integer", "minimum": 1, "maximum": 6 }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["ok", "media_id", "probe_uri", "rel_path"],
                "properties": {
                    "ok": { "type": "boolean" },
                    "media_id": { "type": "string" },
                    "probe_uri": { "type": "string" },
                    "rel_path": { "type": "string" }
                }
            },
            "annotations": {
                "title": "Look At Shot",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_media_tool",
            "description": "Run local media inspection, Sculta 3D modeling and video (action sculta, sculta_action doctor, eval, render_video, lint, inspect or spec), transcript mining, rough-cut detection, caption QC, Huashu Best One tools (huashu_motion, huashu_art, huashu_design, nuwa, darwin), hybrid_director multi-engine storyboarding and assembly, or enqueue durable MCP tasks for heavy engine operations. Transcribe returns a taskId. Use studio_task to check or cancel it.",
            "inputSchema": studio_media_tool_input_schema(),
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["action", "ok"],
                "properties": {
                    "action": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Studio Media Tool",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_quality_gate",
            "description": "Evaluate project scorecards, visual QC, anti-slideshow checks, Huashu/Nuwa/Darwin QA gates, critic verdicts, or LocalReversibleOnly calibrated Laya decisions.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": [
                            "scorecard",
                            "verify",
                            "anti_slideshow",
                            "submit_critic_verdict",
                            "laya_decide",
                            "huashu_motion_qa",
                            "huashu_art_gate",
                            "huashu_design_lint",
                            "nuwa_quality_check",
                            "darwin_check"
                        ]
                    },
                    "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "rel_path": { "type": "string", "minLength": 1, "maxLength": 300 },
                    "subcommand": { "type": "string", "minLength": 1, "maxLength": 64 },
                    "holdout_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
                    "strict": { "type": "boolean" },
                    "artifact_sha256": { "type": "string", "minLength": 64, "maxLength": 64 },
                    "reviewer_role": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "status": { "type": "string", "enum": ["ship", "revise", "reject"] },
                    "slop_flags": { "type": "array", "maxItems": 50, "items": { "type": "string" } },
                    "findings": { "type": "array", "maxItems": 50, "items": { "type": "string" } },
                    "contact_sheet_path": { "type": "string", "minLength": 1, "maxLength": 300 },
                    "proposed_action": {
                        "type": "string",
                        "enum": [
                            "route-capability",
                            "rank-candidates",
                            "suggest-rough-cut",
                            "score-quality",
                            "classify-prompt",
                            "human-accepted",
                            "publish",
                            "spend",
                            "cloud-upload",
                            "external-message",
                            "destructive-delete",
                            "git-push"
                        ]
                    },
                    "text": { "type": "string", "minLength": 1, "maxLength": 4000 },
                    "choices": { "type": "array", "minItems": 1, "maxItems": 20, "items": { "type": "string" } },
                    "question": { "type": "string", "minLength": 1, "maxLength": 1000 }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["action", "ok"],
                "properties": {
                    "action": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Studio Quality Gate",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_approval",
            "description": "Request, deny, or list approvals for paid, public, destructive or code-running actions. Only a person in the Clipnic window can approve: a request returns status pending_human and no token, and action decide accepts only decision=denied. MCP2-SEC-009 secret-field rejection applies.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["action", "project_slug"],
                "properties": {
                    "action": { "type": "string", "enum": ["request", "submit", "decide", "list"] },
                    "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "action_class": {
                        "type": "string",
                        "enum": ["spend", "cloud-upload", "publish", "external-message", "destructive-delete", "git-push", "run-code"]
                    },
                    "target": { "type": "string", "minLength": 1, "maxLength": 300 },
                    "cost_ceiling": { "type": "string", "minLength": 1, "maxLength": 128, "description": "Highest cost, as the person should read it. Required for action_class spend." },
                    "blast_radius": { "type": "string", "minLength": 1, "maxLength": 500 },
                    "rollback_plan": { "type": "string", "minLength": 1, "maxLength": 500 },
                    "ttl_seconds": { "type": "integer", "minimum": 60, "maximum": 86400 },
                    "fields": { "type": "array", "maxItems": 16, "items": approval_field_item_schema() },
                    "request_state": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Ignored. Kept so older clients are not rejected." },
                    "approval_id": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "decision": { "type": "string", "enum": ["approved", "denied"] }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["action", "ok"],
                "properties": {
                    "action": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Studio Approval Gate (MRTR)",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_task",
            "description": "Inspect, list, cancel, resume, or foreground-wait on durable MCP tasks with caller-provider timeout clamping and append-only step_troubles.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["get", "list", "cancel", "resume", "wait"] },
                    "task_id": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "workspace_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "status": {
                        "type": "string",
                        "enum": ["working", "input_required", "completed", "failed", "cancelled"]
                    },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 },
                    "reason": { "type": "string", "minLength": 1, "maxLength": 500 },
                    "next_step": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "until": { "type": "string", "enum": ["step", "milestone", "done"] },
                    "timeout_s": { "type": "integer", "minimum": 0, "maximum": 600 },
                    "timeout_ms": { "type": "integer", "minimum": 0, "maximum": 600000 }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["action", "ok"],
                "properties": {
                    "action": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Studio Durable Tasks",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
        json!({
            "name": "studio_chat",
            "description": "List conversations, read message history, post messages, ask human decision questions, or wait for human answers in the SQLite ledger.",
            "inputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "additionalProperties": false,
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list_conversations", "read_history", "ask_user", "wait_answer", "post_message"]
                    },
                    "conversation_id": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "question": { "type": "string", "minLength": 1, "maxLength": 1000 },
                    "question_id": { "type": "string", "minLength": 1, "maxLength": 128 },
                    "options": { "type": "array", "maxItems": 20, "items": { "type": "string" } },
                    "role": { "type": "string", "enum": ["user", "assistant", "system"] },
                    "agent_id": { "type": "string", "minLength": 1, "maxLength": 64 },
                    "body": { "type": "string", "minLength": 1, "maxLength": 20000 },
                    "title": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "timeout_ms": { "type": "integer", "minimum": 0, "maximum": 150000 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                }
            },
            "outputSchema": {
                "$schema": JSON_SCHEMA_2020_12,
                "type": "object",
                "required": ["action", "ok"],
                "properties": {
                    "action": { "type": "string" },
                    "ok": { "type": "boolean" }
                }
            },
            "annotations": {
                "title": "Studio Chat and Questions",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        }),
    ]
}

/// Validates runtime tool arguments against a JSON Schema 2020-12 object schema
/// without ever reflecting attacker-controlled values.
pub fn validate_tool_args(schema: &Value, arguments: &Value) -> Result<(), ToolRpcError> {
    let Some(args_obj) = arguments.as_object() else {
        return Err(ToolRpcError::invalid_params(json!({ "field": "arguments" })));
    };
    let props = schema
        .get("properties")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if schema.get("additionalProperties").and_then(Value::as_bool) == Some(false) {
        for key in args_obj.keys() {
            if !props.contains_key(key) {
                return Err(ToolRpcError::invalid_params(
                    json!({ "reason": "unexpected_fields" }),
                ));
            }
        }
    }

    if let Some(req_arr) = schema.get("required").and_then(Value::as_array) {
        for req_val in req_arr {
            if let Some(req_key) = req_val.as_str()
                && !args_obj.contains_key(req_key)
            {
                return Err(ToolRpcError::invalid_params(
                    json!({ "missingField": req_key }),
                ));
            }
        }
    }

    for (key, val) in args_obj {
        let Some(spec) = props.get(key) else {
            continue;
        };
        let Some(expected_type) = spec.get("type").and_then(Value::as_str) else {
            continue;
        };

        match expected_type {
            "string" => {
                let Some(s) = val.as_str() else {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                };
                let char_len = s.chars().count();
                if let Some(min_l) = spec.get("minLength").and_then(Value::as_u64)
                    && (char_len as u64) < min_l
                {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
                if let Some(max_l) = spec.get("maxLength").and_then(Value::as_u64)
                    && (char_len as u64) > max_l
                {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
                if let Some(enum_vals) = spec.get("enum").and_then(Value::as_array) {
                    let allowed: Vec<&str> =
                        enum_vals.iter().filter_map(Value::as_str).collect();
                    if !allowed.contains(&s) {
                        return Err(ToolRpcError::invalid_params(json!({
                            "field": key,
                            "allowedValues": allowed,
                        })));
                    }
                }
            }
            "integer" => {
                let Some(n) = val.as_i64() else {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                };
                if let Some(min_v) = spec.get("minimum").and_then(Value::as_i64)
                    && n < min_v
                {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
                if let Some(max_v) = spec.get("maximum").and_then(Value::as_i64)
                    && n > max_v
                {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
            }
            "number" => {
                let Some(n) = val.as_f64() else {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                };
                if !n.is_finite() {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
                if let Some(min_v) = spec.get("minimum").and_then(Value::as_f64)
                    && n < min_v
                {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
                if let Some(max_v) = spec.get("maximum").and_then(Value::as_f64)
                    && n > max_v
                {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
            }
            "boolean" => {
                if !val.is_boolean() {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
            }
            "array" => {
                let Some(arr) = val.as_array() else {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                };
                if let Some(min_i) = spec.get("minItems").and_then(Value::as_u64)
                    && (arr.len() as u64) < min_i
                {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
                if let Some(max_i) = spec.get("maxItems").and_then(Value::as_u64)
                    && (arr.len() as u64) > max_i
                {
                    return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                }
                if let Some(items_spec) = spec.get("items") {
                    if let Some(item_enum) = items_spec.get("enum").and_then(Value::as_array) {
                        let allowed: Vec<&str> =
                            item_enum.iter().filter_map(Value::as_str).collect();
                        if !arr
                            .iter()
                            .all(|v| v.as_str().is_some_and(|s| allowed.contains(&s)))
                        {
                            return Err(ToolRpcError::invalid_params(json!({
                                "field": key,
                                "allowedValues": allowed,
                            })));
                        }
                    } else if let Some(item_type) = items_spec.get("type").and_then(Value::as_str) {
                        let min_l = items_spec.get("minLength").and_then(Value::as_u64);
                        let max_l = items_spec.get("maxLength").and_then(Value::as_u64);
                        let items_ok = match item_type {
                            "string" => arr.iter().all(|v| {
                                v.as_str().is_some_and(|s| {
                                    let len = s.chars().count() as u64;
                                    min_l.is_none_or(|m| len >= m)
                                        && max_l.is_none_or(|m| len <= m)
                                })
                            }),
                            "integer" => {
                                let min = items_spec.get("minimum").and_then(Value::as_i64);
                                arr.iter().all(|v| v.as_i64().is_some_and(|n| min.is_none_or(|m| n >= m)))
                            }
                            "boolean" => arr.iter().all(Value::is_boolean),
                            "object" => arr.iter().all(Value::is_object),
                            _ => true,
                        };
                        if !items_ok {
                            return Err(ToolRpcError::invalid_params(json!({ "field": key })));
                        }
                    }
                }
            }
            "object" if !val.is_object() => {
                return Err(ToolRpcError::invalid_params(json!({ "field": key })));
            }
            _ => {}
        }
    }

    Ok(())
}

/// Dispatches `tools/call` across the 12 primary deep-module tools and 14 compatibility aliases.
pub fn call_tool(
    name: &str,
    arguments: &Value,
    state: &McpServerState,
) -> Result<Value, ToolRpcError> {
    let result = dispatch_tool(name, arguments, state);
    if !result.as_ref().is_ok_and(|value| value["isError"] != true) {
        let operation = match name {
            "studio_status" => "studio_status",
            "studio_route_capability" => "studio_route_capability",
            "studio_brain_query" => "studio_brain_query",
            "studio_project" => "studio_project",
            "studio_timeline" => "studio_timeline",
            "studio_timeline_suggest" => "studio_timeline_suggest",
            "studio_look_at_shot" => "studio_look_at_shot",
            "studio_media_tool" => "studio_media_tool",
            "studio_quality_gate" => "studio_quality_gate",
            "studio_approval" => "studio_approval",
            "studio_task" => "studio_task",
            "studio_chat" => "studio_chat",
            _ => "tool",
        };
        vh_core::failure::record(state.vault.root(), "mcp", operation, None);
    }
    result
}

fn dispatch_tool(
    name: &str,
    arguments: &Value,
    state: &McpServerState,
) -> Result<Value, ToolRpcError> {
    let defs = public_tool_definitions();
    if let Some(def) = defs
        .iter()
        .find(|d| d.get("name").and_then(Value::as_str) == Some(name))
    {
        if let Some(schema) = def.get("inputSchema") {
            validate_tool_args(schema, arguments)?;
        }
        let args = arguments
            .as_object()
            .ok_or_else(|| ToolRpcError::invalid_params(json!({ "field": "arguments" })))?;

        let mut res = match name {
            "studio_status" => tool_studio_status(args, state),
            "studio_route_capability" => tool_studio_route_capability(args, state),
            "studio_brain_query" => tool_studio_brain_query(args, state),
            "studio_project" => tool_studio_project(args, state),
            "studio_timeline" => tool_studio_timeline(args, state),
            "studio_timeline_suggest" => tool_studio_timeline_suggest(args, state),
            "studio_look_at_shot" => tool_studio_look_at_shot(args, state),
            "studio_media_tool" => tool_studio_media_tool(args, state),
            "studio_quality_gate" => tool_studio_quality_gate(args, state),
            "studio_approval" => tool_studio_approval(args, state),
            "studio_task" => tool_studio_task(args, state),
            "studio_chat" => tool_studio_chat(args, state),
            _ => unreachable!("matched tool definition must exist"),
        };
        sanitize_value_no_host_paths(&mut res, state.vault.root());
        return Ok(res);
    }

    // Compatibility dispatch aliases (transparent for existing callers, not advertised in tools/list).
    if let Some(alias_result) = dispatch_compat_alias(name, arguments, state)? {
        let mut res = alias_result;
        sanitize_value_no_host_paths(&mut res, state.vault.root());
        return Ok(res);
    }

    let available: Vec<&str> = defs
        .iter()
        .filter_map(|d| d.get("name").and_then(Value::as_str))
        .collect();
    Err(ToolRpcError::invalid_params(json!({
        "reason": "unknown_tool",
        "availableTools": available,
    })))
}

pub(super) fn notify_task(state: &McpServerState, task: &vh_ledger::McpTaskRecord) {
    let _ = push_ipc_best_effort(
        state,
        IpcRequest::TaskEvent {
            task_id: task.task_id.clone(),
            status: task.status.as_str().to_owned(),
            step: task.current_step.clone(),
            degraded: false,
        },
    );
}

fn call_studio(state: &McpServerState, req: IpcRequest) -> vh_core::IpcResponse {
    if state.bus.is_some() || !state.sock_path.exists() {
        handle_request_with_bus(&state.vault, req, state.bus.as_ref())
    } else {
        call_or_fallback(&state.sock_path, &state.vault, req)
    }
}

fn push_ipc_best_effort(state: &McpServerState, req: IpcRequest) -> bool {
    push_ipc_best_effort_parts(&state.sock_path, &state.vault, state.bus.as_ref(), req)
}

fn tool_studio_status(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let include_projects = args
        .get("include_projects")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let include_health = args
        .get("include_health")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    #[cfg(not(unix))]
    let ipc_live = false;
    #[cfg(unix)]
    let ipc_live = state.sock_path.exists()
        && std::os::unix::net::UnixStream::connect(&state.sock_path).is_ok();

    let (projects, ledger_ok, ledger_read_only) = match open_ledger_for_read(&state.vault.ledger_path())
    {
        ReadOnlyLedgerOpen::ReadWrite(ledger) => match ledger.list_projects() {
            Ok(list) => (list, true, false),
            Err(_) => (Vec::new(), false, false),
        },
        ReadOnlyLedgerOpen::ReadOnly(ledger) => match ledger.list_projects() {
            Ok(list) => (list, true, true),
            Err(_) => (Vec::new(), false, true),
        },
        ReadOnlyLedgerOpen::MissingOnReadOnlyVault => (Vec::new(), true, true),
        ReadOnlyLedgerOpen::Unavailable => (Vec::new(), false, false),
    };

    let vault_health = if include_health {
        state.get_cached_health()
    } else {
        json!({ "skipped": true })
    };

    let rag_cache_dir = state.effective_rag_cache_dir();
    let rag_cache_files = std::fs::read_dir(&rag_cache_dir).ok().map_or(0usize, |rd| {
        rd.flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.ends_with(".sqlite3") && !n.starts_with('.'))
            })
            .count()
    });

    let mut degraded_reasons = Vec::new();
    if !ipc_live {
        degraded_reasons.push("gui_ipc_socket_offline_using_ledger_fallback".to_owned());
    }
    if !ledger_ok {
        degraded_reasons.push("ledger_unavailable".to_owned());
    }
    if !state.vault.root().is_dir() {
        degraded_reasons.push("vault_root_missing".to_owned());
    }
    let degraded = !degraded_reasons.is_empty();

    let mut out = json!({
        "ok": true,
        "ipc_live": ipc_live,
        "sculta": sculta_status(),
        "ledger_read_only": ledger_read_only,
        "project_count": projects.len(),
        "vault_health": vault_health,
        "rag_cache": {
            "cached_index_count": rag_cache_files,
            "fresh": rag_cache_files > 0,
        },
        "degraded": degraded,
        "degraded_reasons": degraded_reasons,
    });
    if include_projects
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("projects".to_owned(), json!(projects));
    }
    tool_ok(out)
}

fn tool_studio_route_capability(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(5);
    let force_sync = args
        .get("sync_vault")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let ledger_path = state.vault.ledger_path();
    let routes = if let Ok(mut ledger) = Ledger::open(&ledger_path) {
        let should_sync = force_sync
            || state.vault.root().is_dir()
            || ledger
                .list_capability_routes()
                .map_or(true, |r| r.is_empty());
        if should_sync {
            let _ = ledger.sync_capability_routes_from_vault(state.vault.root());
        }
        let has_indexed_routes = ledger
            .list_capability_routes()
            .is_ok_and(|r| !r.is_empty());
        if has_indexed_routes {
            ledger
                .match_capability_routes(query, limit)
                .unwrap_or_else(|_| {
                    match_capability_routes_from_vault_read_only(state.vault.root(), query, limit)
                })
        } else {
            match_capability_routes_from_vault_read_only(state.vault.root(), query, limit)
        }
    } else {
        // Read-only fallback: always prefer live vault scan so newly added skills are
        // routed immediately instead of serving potentially stale read-only SQLite rows.
        // Fall back to read-only SQLite only if the live vault scan returns empty.
        let live_routes =
            match_capability_routes_from_vault_read_only(state.vault.root(), query, limit);
        if !live_routes.is_empty() {
            live_routes
        } else if !force_sync
            && ledger_path.exists()
            && let Ok(ledger) = Ledger::open_read_only(&ledger_path)
            && ledger
                .list_capability_routes()
                .is_ok_and(|r| !r.is_empty())
        {
            ledger
                .match_capability_routes(query, limit)
                .unwrap_or_default()
        } else {
            live_routes
        }
    };

    let recommended = routes.iter().find(|r| r.is_available()).cloned();
    let mut related_nodes = Vec::new();
    if let Some(ref top) = recommended
        && let Ok(graph) = LinkGraph::build(state.vault.root())
    {
        let lookup_key = top
            .capability_id
            .split_once(':')
            .map_or(top.capability_id.as_str(), |(_, tail)| tail);
        if let Some(node_id) = graph
            .symbols
            .resolve(&top.source_path)
            .or_else(|| graph.symbols.resolve(lookup_key))
            .or_else(|| graph.symbols.resolve(&top.title))
        {
            for rel_node in graph.related_nodes(node_id, 6) {
                related_nodes.push(json!({
                    "id": rel_node.id,
                    "title": rel_node.title,
                    "kind": rel_node.kind,
                    "rel_path": rel_node.rel_path,
                }));
            }
        }
    }

    tool_ok(json!({
        "query": query,
        "recommended": recommended,
        "routes": routes,
        "related_nodes": related_nodes,
    }))
}

fn tool_studio_brain_query(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let mode = args.get("mode").and_then(Value::as_str).unwrap_or("search");
    match mode {
        "search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if query.is_empty() {
                return tool_err(&json!({ "error": "missing_query" }));
            }
            let scope = match args.get("scope").and_then(Value::as_str) {
                Some(raw_scope) => {
                    let trimmed = raw_scope.trim();
                    if trimmed.is_empty() {
                        None
                    } else if is_invalid_search_scope(trimmed) {
                        return tool_err(&json!({ "error": "invalid_scope" }));
                    } else {
                        Some(trimmed.to_owned())
                    }
                }
                None => None,
            };
            let include_untrusted = args
                .get("include_untrusted")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(8);
            let max_chars = args
                .get("max_chars")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(12_000);

            let cache_dir = state.effective_rag_cache_dir();
            let Ok(index) = RagIndex::open_or_build_in(state.vault.root(), &cache_dir) else {
                return tool_err(&json!({ "error": "rag_index_unavailable" }));
            };
            let graph = LinkGraph::build(state.vault.root()).ok();
            let opts = RagQueryOptions {
                scope,
                trust_filter: None,
                include_untrusted,
                limit,
                max_chars,
            };
            match index.query(query, &opts, graph.as_ref()) {
                Ok(mut packed) => {
                    for hit in &mut packed.hits {
                        if hit.trust_tier == TrustTier::UntrustedProjectData {
                            hit.snippet = hit.wrapped_snippet.clone();
                        }
                    }
                    tool_ok(json!({
                        "mode": "search",
                        "ok": true,
                        "query": query,
                        "cache_hit": index.cache_hit(),
                        "truncated": packed.truncated,
                        "total_chars": packed.total_chars,
                        "returned_sections": packed.returned_sections,
                        "recommended_uris": packed.recommended_uris,
                        "hits": packed.hits,
                    }))
                }
                Err(_) => tool_err(&json!({ "error": "rag_query_failed" })),
            }
        }
        "read_note" => {
            let raw_path = args
                .get("rel_path")
                .or_else(|| args.get("identifier"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let Ok(rel) = normalize_safe_rel_path(raw_path) else {
                return tool_err(&json!({ "error": "invalid_note_path" }));
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if is_blocked_note_rel_path(&rel_str) || !is_allowed_note_extension(&rel_str) {
                return tool_err(&json!({ "error": "note_path_refused" }));
            }
            let max_chars = args
                .get("max_chars")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(12_000)
                .min(40_000);

            let text = match read_regular_file_bounded(state.vault.root(), &rel, MAX_RESOURCE_BYTES)
            {
                Ok(t) => t,
                Err(ResourceError::NotFound) => {
                    return tool_err(&json!({ "error": "note_not_found" }));
                }
                Err(_) => return tool_err(&json!({ "error": "note_not_readable" })),
            };

            let total_chars = text.chars().count();
            let truncated = total_chars > max_chars;
            let body: String = text.chars().take(max_chars).collect();
            let tier = classify_trust_tier(&rel_str);
            let citation_uri = format!("vault://{rel_str}");
            let content = if tier == TrustTier::UntrustedProjectData {
                wrap_untrusted_data(&citation_uri, &body)
            } else {
                body
            };

            tool_ok(json!({
                "mode": "read_note",
                "ok": true,
                "rel_path": rel_str,
                "citation_uri": citation_uri,
                "trust_tier": tier,
                "total_chars": total_chars,
                "truncated": truncated,
                "content": content,
            }))
        }
        "graph_neighbors" => {
            let target = args
                .get("identifier")
                .or_else(|| args.get("rel_path"))
                .or_else(|| args.get("query"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if target.is_empty() {
                return tool_err(&json!({ "error": "missing_identifier" }));
            }
            let depth = args
                .get("depth")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(1);
            let direction = match args.get("direction").and_then(Value::as_str) {
                Some("in") => NeighborDirection::In,
                Some("out") => NeighborDirection::Out,
                _ => NeighborDirection::Both,
            };
            let Ok(graph) = LinkGraph::build(state.vault.root()) else {
                return tool_err(&json!({ "error": "graph_build_failed" }));
            };
            let Some(neighbors) = graph.graph_neighbors(target, depth, direction) else {
                return tool_err(&json!({ "error": "node_not_found" }));
            };
            tool_ok(json!({
                "mode": "graph_neighbors",
                "ok": true,
                "neighbors": neighbors,
            }))
        }
        "claims" => {
            let claim_id = args.get("claim_id").and_then(Value::as_str);
            let q = args
                .get("query")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            let mut claims = parse_claim_ledger(&state.vault);
            if let Some(cid) = claim_id {
                claims.retain(|c| c.id.eq_ignore_ascii_case(cid));
            }
            if let Some(ref needle) = q {
                claims.retain(|c| {
                    c.id.to_ascii_lowercase().contains(needle)
                        || c.claim.to_ascii_lowercase().contains(needle)
                        || c.verdict.to_ascii_lowercase().contains(needle)
                });
            }
            tool_ok(json!({
                "mode": "claims",
                "ok": true,
                "count": claims.len(),
                "claims": claims,
            }))
        }
        "sources" => {
            let source_id = args.get("source_id").and_then(Value::as_str);
            let q = args
                .get("query")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            let mut sources = parse_source_ledger(&state.vault);
            if let Some(sid) = source_id {
                sources.retain(|s| {
                    s.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.eq_ignore_ascii_case(sid))
                });
            }
            if let Some(ref needle) = q {
                sources.retain(|s| {
                    serde_json::to_string(s)
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .contains(needle)
                });
            }
            tool_ok(json!({
                "mode": "sources",
                "ok": true,
                "count": sources.len(),
                "sources": sources,
            }))
        }
        "design_catalog" => {
            let category = args.get("category").and_then(Value::as_str);
            let query = args.get("query").and_then(Value::as_str);
            match query_design_catalog(&state.vault, category, query) {
                Ok(mut val) => {
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("mode".to_owned(), json!("design_catalog"));
                        obj.insert("ok".to_owned(), json!(true));
                    }
                    tool_ok(val)
                }
                Err(_) => tool_err(&json!({ "error": "design_catalog_unavailable" })),
            }
        }
        "design_board" => {
            let Some(board_id) = args.get("board_id").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_board_id" }));
            };
            match query_design_board(&state.vault, board_id) {
                Ok(mut val) => {
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("mode".to_owned(), json!("design_board"));
                        obj.insert("ok".to_owned(), json!(true));
                    }
                    tool_ok(val)
                }
                Err(_) => tool_err(&json!({ "error": "unknown_design_board" })),
            }
        }
        "health" => {
            let health = state.get_cached_health();
            tool_ok(json!({
                "mode": "health",
                "ok": true,
                "health": health,
            }))
        }
        _ => tool_err(&json!({ "error": "unsupported_mode" })),
    }
}

fn parse_slug_field(args: &Map<String, Value>, state: &McpServerState) -> Result<ProjectSlug, Value> {
    if let Some(raw) = args.get("project_slug").and_then(Value::as_str) {
        return ProjectSlug::parse(raw)
            .map_err(|_| tool_err(&json!({ "error": "invalid_project_slug" })));
    }
    if let Some(ref default_slug) = state.default_project {
        return Ok(default_slug.clone());
    }
    Err(tool_err(&json!({ "error": "missing_project_slug" })))
}

fn tool_studio_project(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("list");
    match action {
        "list" => match open_ledger_for_read(&state.vault.ledger_path()) {
            ReadOnlyLedgerOpen::ReadWrite(ledger) | ReadOnlyLedgerOpen::ReadOnly(ledger) => {
                match ledger.list_projects() {
                    Ok(projects) => tool_ok(json!({
                        "action": "list",
                        "ok": true,
                        "read_only": ledger.is_read_only(),
                        "count": projects.len(),
                        "projects": projects,
                    })),
                    Err(_) => tool_err(&json!({ "error": "list_projects_failed" })),
                }
            }
            ReadOnlyLedgerOpen::MissingOnReadOnlyVault => tool_ok(json!({
                "action": "list",
                "ok": true,
                "read_only": true,
                "count": 0,
                "projects": [],
            })),
            ReadOnlyLedgerOpen::Unavailable => tool_err(&json!({ "error": "ledger_unavailable" })),
        },
        "show" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let ledger = match open_ledger_for_read(&state.vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(l) | ReadOnlyLedgerOpen::ReadOnly(l) => l,
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault => {
                    return tool_err(&json!({ "error": "project_not_found" }));
                }
                ReadOnlyLedgerOpen::Unavailable => {
                    return tool_err(&json!({ "error": "ledger_unavailable" }));
                }
            };
            let Ok(project) = ledger.get_project(&slug) else {
                return tool_err(&json!({ "error": "project_not_found" }));
            };
            let artifacts = ledger.list_artifacts(&slug).unwrap_or_default();
            let reviews = ledger.list_reviews(&slug).unwrap_or_default();
            let scenes = ledger.list_scene_cards(&slug).unwrap_or_default();
            let approvals = ledger.list_approvals(&slug).unwrap_or_default();
            tool_ok(json!({
                "action": "show",
                "ok": true,
                "project": {
                    "slug": project.slug,
                    "title": project.title,
                    "kind": project.kind,
                    "stage": project.stage,
                    "vault_rel_path": format!("Projects/Active/{}", project.slug),
                    "created_at": project.created_at,
                    "updated_at": project.updated_at,
                },
                "artifact_count": artifacts.len(),
                "review_count": reviews.len(),
                "scene_count": scenes.len(),
                "approval_count": approvals.len(),
            }))
        }
        "create" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map_or_else(|| slug.as_str().to_owned(), ToOwned::to_owned);
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .and_then(ProjectKind::parse)
                .unwrap_or(ProjectKind::Hybrid);
            let Ok(mut ledger) = Ledger::open(&state.vault.ledger_path()) else {
                return tool_err(&json!({ "error": "ledger_unavailable" }));
            };
            let rel_vault_path = format!("Projects/Active/{}", slug.as_str());
            let Ok(rec) = ledger.create_project(
                &slug,
                &title,
                kind,
                &rel_vault_path,
                &ClientRequestId::generate(),
            ) else {
                return tool_err(&json!({ "error": "project_create_failed" }));
            };
            let _ = state.vault.scaffold_project_dirs(&slug);
            tool_ok(json!({
                "action": "create",
                "ok": true,
                "project": {
                    "slug": rec.slug,
                    "title": rec.title,
                    "kind": rec.kind,
                    "stage": rec.stage,
                    "vault_rel_path": rel_vault_path,
                },
            }))
        }
        "plan_upsert" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let Some(scenes_val) = args.get("scenes").cloned() else {
                return tool_err(&json!({ "error": "missing_scenes" }));
            };
            let Ok(scenes) = serde_json::from_value::<Vec<vh_core::SceneCard>>(scenes_val) else {
                return tool_err(&json!({ "error": "invalid_scenes" }));
            };
            let resp = call_studio(
                state,
                IpcRequest::HubPlan {
                    project_slug: slug,
                    scenes,
                },
            );
            if resp.ok {
                let mut payload = resp.payload;
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("action".to_owned(), json!("plan_upsert"));
                    obj.insert("ok".to_owned(), json!(true));
                }
                tool_ok(payload)
            } else {
                tool_err(&json!({ "error": "plan_upsert_failed" }))
            }
        }
        "open_in_app" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let pushed = push_ipc_best_effort(
                state,
                IpcRequest::OpenProject { slug: slug.clone() },
            );
            tool_ok(json!({
                "action": "open_in_app",
                "ok": true,
                "project_slug": slug,
                "notified_gui": pushed,
            }))
        }
        "packaging_get" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let rel = format!("Projects/Active/{}/PACKAGING.md", slug.as_str());
            let citation_uri = format!("vault://{rel}");
            match read_regular_file_bounded(state.vault.root(), Path::new(&rel), MAX_RESOURCE_BYTES)
            {
                Ok(content) => tool_ok(json!({
                    "action": "packaging_get",
                    "ok": true,
                    "project_slug": slug,
                    "exists": true,
                    "rel_path": rel,
                    "trust_tier": "untrusted_project_data",
                    "content": wrap_untrusted_data(&citation_uri, &content),
                })),
                Err(ResourceError::NotFound) => tool_ok(json!({
                    "action": "packaging_get",
                    "ok": true,
                    "project_slug": slug,
                    "exists": false,
                    "rel_path": rel,
                    "trust_tier": "untrusted_project_data",
                    "content": "",
                })),
                Err(_) => tool_err(&json!({ "error": "packaging_not_readable" })),
            }
        }
        "packaging_set" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let Some(content) = args.get("content").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_content" }));
            };
            let Ok(proj_dir) = state.vault.scaffold_project_dirs(&slug) else {
                return tool_err(&json!({ "error": "project_dir_failed" }));
            };
            let Ok(confined) = ConfinedPath::new(&proj_dir, Path::new("PACKAGING.md")) else {
                return tool_err(&json!({ "error": "path_confined" }));
            };
            if let Ok(meta) = std::fs::symlink_metadata(confined.as_path())
                && meta.file_type().is_symlink()
            {
                return tool_err(&json!({ "error": "symlink_refused" }));
            }
            if vh_core::fs::write_atomic(confined.as_path(), content.as_bytes()).is_err() {
                return tool_err(&json!({ "error": "packaging_write_failed" }));
            }
            let pushed = push_ipc_best_effort(
                state,
                IpcRequest::PackagingUpdated { slug: slug.clone() },
            );
            tool_ok(json!({
                "action": "packaging_set",
                "ok": true,
                "project_slug": slug,
                "rel_path": format!("Projects/Active/{}/PACKAGING.md", slug.as_str()),
                "bytes_written": content.len(),
                "notified_gui": pushed,
            }))
        }
        "files_list" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            match state.vault.scan_project_files(&slug) {
                Ok(files) => tool_ok(json!({
                    "action": "files_list",
                    "ok": true,
                    "project_slug": slug,
                    "count": files.len(),
                    "files": files,
                })),
                Err(_) => tool_err(&json!({ "error": "files_scan_failed" })),
            }
        }
        _ => tool_err(&json!({ "error": "unsupported_action" })),
    }
}

fn is_invalid_search_scope(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
        || trimmed.starts_with('~')
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("..") || lower.contains("%2e") {
        return true;
    }
    for seg in trimmed.split('/') {
        let seg_lower = seg.to_ascii_lowercase();
        if matches!(
            seg_lower.as_str(),
            "_system"
                | ".git"
                | ".trash"
                | ".obsidian"
                | ".raw"
                | "projects"
                | "node_modules"
                | "target"
        ) || seg_lower.starts_with(".env")
        {
            return true;
        }
    }
    false
}

fn is_blocked_note_rel_path(rel_str: &str) -> bool {
    if vh_vault::is_ignored_vault_rel_path(rel_str) {
        return true;
    }
    for seg in rel_str.split('/') {
        let lower = seg.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "_system" | ".git" | ".trash" | ".obsidian" | "node_modules" | "target"
        ) || lower.starts_with(".env")
        {
            return true;
        }
    }
    false
}

fn is_allowed_note_extension(rel_str: &str) -> bool {
    if rel_str == "references/source-ledger.json" {
        return true;
    }
    Path::new(rel_str)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            (rel_str.starts_with("Templates/") && ext.eq_ignore_ascii_case("json"))
                || matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "md" | "txt" | "srt" | "vtt"
                )
        })
}

fn validate_ops_confined(proj_dir: &Path, ops: &[TimelineOp]) -> Result<(), &'static str> {
    let canon_root = std::fs::canonicalize(proj_dir).map_err(|_| "project_dir_invalid")?;
    for op in ops {
        let candidate: Option<&Path> = match op {
            TimelineOp::AddClip { asset_path, .. } => Some(asset_path.as_path()),
            TimelineOp::SetColor { color, .. } => color.lut_path.as_deref(),
            TimelineOp::AddOverlay { overlay } => {
                if matches!(overlay.kind, OverlayKind::Image | OverlayKind::VideoPip) {
                    Some(Path::new(&overlay.source_or_text))
                } else {
                    None
                }
            }
            TimelineOp::AddAudioBed { track } => Some(track.asset_path.as_path()),
            _ => None,
        };
        if let Some(p) = candidate {
            let raw = p.to_string_lossy();
            if raw.trim().is_empty() || raw.contains('\0') {
                return Err("asset_path_invalid");
            }
            let lower = raw.to_ascii_lowercase();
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
            if raw.contains("..") {
                return Err("path_traversal_refused");
            }
            if let Ok(meta) = std::fs::symlink_metadata(p)
                && meta.file_type().is_symlink()
            {
                return Err("symlink_refused");
            }
            if p.is_relative() {
                let mut cur = canon_root.clone();
                for comp in p.components() {
                    match comp {
                        std::path::Component::Normal(seg) => {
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
                        std::path::Component::CurDir => {}
                        std::path::Component::ParentDir
                        | std::path::Component::RootDir
                        | std::path::Component::Prefix(_) => {
                            return Err("path_traversal_refused");
                        }
                    }
                }
                if cur.exists() {
                    let canon_cur =
                        std::fs::canonicalize(&cur).map_err(|_| "asset_path_invalid")?;
                    if !canon_cur.starts_with(&canon_root) {
                        return Err("path_escapes_project");
                    }
                }
            } else {
                let mut existing = p.to_path_buf();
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

                let existing_meta =
                    std::fs::symlink_metadata(&existing).map_err(|_| "asset_path_invalid")?;
                if existing_meta.file_type().is_symlink() {
                    return Err("symlink_refused");
                }

                let mut canon_p =
                    std::fs::canonicalize(&existing).map_err(|_| "asset_path_invalid")?;
                for seg in missing_tail.into_iter().rev() {
                    canon_p.push(seg);
                }
                if !canon_p.starts_with(&canon_root) {
                    return Err("path_escapes_project");
                }

                let mut cursor = existing.as_path();
                loop {
                    if cursor == canon_root.as_path() || cursor == proj_dir {
                        break;
                    }
                    let meta =
                        std::fs::symlink_metadata(cursor).map_err(|_| "asset_path_invalid")?;
                    if meta.file_type().is_symlink() {
                        return Err("symlink_refused");
                    }
                    let Some(parent) = cursor.parent() else {
                        return Err("symlink_refused");
                    };
                    cursor = parent;
                }
            }
        }
    }
    Ok(())
}

fn timeline_guard(args: &Map<String, Value>) -> crate::TimelineGuard {
    crate::TimelineGuard {
        revision: args.get("expected_revision").and_then(Value::as_u64),
        generation: args.get("expected_generation").and_then(Value::as_u64),
    }
}
fn timeline_conflict_result(action: &str, mut conflict: Value) -> Value {
    conflict["action"] = json!(action);
    tool_ok(conflict)
}

fn timeline_save_error(action: &str, error: &vh_timeline::TimelineError) -> Value {
    if let vh_timeline::TimelineError::Conflict {
        revision,
        generation,
    } = error
    {
        timeline_conflict_result(action, crate::timeline_conflict(*revision, *generation))
    } else {
        tool_err(&json!({"error":"timeline_save_failed"}))
    }
}

fn tool_studio_timeline(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("get");
    let slug = match parse_slug_field(args, state) {
        Ok(s) => s,
        Err(e) => return e,
    };

    match action {
        "get" => match studio_timeline_get(&state.vault, &slug) {
            Ok(mut val) => {
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("action".to_owned(), json!("get"));
                }
                tool_ok(val)
            }
            Err(_) => tool_err(&json!({ "error": "timeline_load_failed" })),
        },
        "apply_ops" => {
            let actor = args
                .get("actor")
                .and_then(Value::as_str)
                .unwrap_or("AI Editor");
            let summary = args
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("Apply timeline operations");
            let guard = timeline_guard(args);
            let Some(ops_val) = args.get("ops").cloned() else {
                return tool_err(&json!({ "error": "missing_ops" }));
            };
            let Ok(ops) = serde_json::from_value::<Vec<TimelineOp>>(ops_val) else {
                return tool_err(&json!({ "error": "invalid_ops" }));
            };

            match studio_timeline_apply_checked(
                &state.vault,
                &slug,
                actor,
                summary,
                &ops,
                guard,
                state.bus.as_ref(),
            ) {
                Ok(mut val) => {
                    let applied_ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                    let mut ipc_pushed = false;
                    if applied_ok
                        && let Some(rev) = val.get("revision").and_then(Value::as_u64)
                        && state.sock_path.exists()
                    {
                        ipc_pushed = call_or_fallback(
                            &state.sock_path,
                            &state.vault,
                            IpcRequest::TimelineUpdated {
                                slug: slug.clone(),
                                revision: rev,
                            },
                        )
                        .ok;
                    }
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("action".to_owned(), json!("apply_ops"));
                        obj.insert("ipc_pushed".to_owned(), json!(ipc_pushed));
                    }
                    tool_ok(val)
                }
                Err(msg) => tool_err(&json!({
                    "error": "timeline_apply_failed",
                    "detail": sanitize_string_no_host_paths(&msg, state.vault.root()),
                })),
            }
        }
        "apply_cuts" => tool_studio_timeline_apply_cuts(args, state, &slug),
        "undo" => match studio_timeline_undo_checked(
            &state.vault,
            &slug,
            timeline_guard(args),
            state.bus.as_ref(),
        ) {
            Ok(mut val) => {
                if val.get("undone").and_then(Value::as_bool) == Some(true)
                    && let Some(rev) = val.get("revision").and_then(Value::as_u64)
                    && state.sock_path.exists()
                {
                    let _ = call_or_fallback(
                        &state.sock_path,
                        &state.vault,
                        IpcRequest::TimelineUpdated {
                            slug: slug.clone(),
                            revision: rev,
                        },
                    );
                }
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("action".to_owned(), json!("undo"));
                }
                tool_ok(val)
            }
            Err(_) => tool_err(&json!({ "error": "timeline_undo_failed" })),
        },
        "redo" => {
            let Ok(proj_dir) = state.vault.scaffold_project_dirs(&slug) else {
                return tool_err(&json!({ "error": "project_dir_failed" }));
            };
            let title = slug.as_str().to_owned();
            let Ok(mut hist) = TimelineHistory::load_or_init(&proj_dir, &title, &[]) else {
                return tool_err(&json!({ "error": "timeline_load_failed" }));
            };
            if let Some(conflict) = timeline_guard(args).conflict(&hist) {
                return timeline_conflict_result("redo", conflict);
            }
            let redone = hist.redo().is_some();
            let revision = hist.current.revision;
            if redone {
                if let Err(error) = hist.save_atomic(&proj_dir) {
                    return timeline_save_error("redo", &error);
                }
                if let Some(ref bus) = state.bus {
                    bus.publish(StudioEvent::TimelineUpdated {
                        project_slug: slug.clone(),
                        revision,
                        actor: "Redo".to_owned(),
                        summary: format!("Redid timeline to revision {revision}"),
                    });
                }
                if state.sock_path.exists() {
                    let _ = call_or_fallback(
                        &state.sock_path,
                        &state.vault,
                        IpcRequest::TimelineUpdated {
                            slug: slug.clone(),
                            revision,
                        },
                    );
                }
            }
            tool_ok(json!({
                "action": "redo",
                "ok": true,
                "redone": redone,
                "revision": revision,
                "generation": hist.generation,
            }))
        }
        "seek_in_app" => {
            let position_ms = args.get("position_ms").and_then(Value::as_u64).unwrap_or(0);
            let pushed = push_ipc_best_effort(
                state,
                IpcRequest::SeekTimeline {
                    slug: slug.clone(),
                    position_ms,
                },
            );
            tool_ok(json!({
                "action": "seek_in_app",
                "ok": true,
                "project_slug": slug,
                "position_ms": position_ms,
                "notified_gui": pushed,
            }))
        }
        "export" => {
            let fmt = args
                .get("format")
                .and_then(Value::as_str)
                .unwrap_or("otio");
            let raw_name = args
                .get("filename")
                .and_then(Value::as_str)
                .unwrap_or("timeline-export");
            let safe_stem: String = raw_name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .collect();
            let stem = if safe_stem.is_empty() {
                "timeline-export"
            } else {
                safe_stem.as_str()
            };
            let ext = match fmt {
                "fcpxml" => "fcpxml",
                "kdenlive-mlt" => "kdenlive",
                _ => "otio",
            };
            let Ok(proj_dir) = state.vault.scaffold_project_dirs(&slug) else {
                return tool_err(&json!({ "error": "project_dir_failed" }));
            };
            let Ok(hist) = TimelineHistory::load_or_init(&proj_dir, slug.as_str(), &[]) else {
                return tool_err(&json!({ "error": "timeline_load_failed" }));
            };
            let rel_dest = format!("deliverables/{stem}.{ext}");
            let Ok(dest) = ConfinedPath::new(&proj_dir, Path::new(&rel_dest)) else {
                return tool_err(&json!({ "error": "path_confined" }));
            };
            let (scenes, annotations) = match open_ledger_for_read(&state.vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(l) | ReadOnlyLedgerOpen::ReadOnly(l) => (
                    l.list_scene_cards(&slug).unwrap_or_default(),
                    l.list_annotations(&slug).unwrap_or_default(),
                ),
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault | ReadOnlyLedgerOpen::Unavailable => {
                    (Vec::new(), Vec::new())
                }
            };

            let edl = EditDecisionList {
                clips: hist
                    .current
                    .timeline
                    .video_clips
                    .iter()
                    .map(|c| TimelineClip {
                        clip_id: c.clip_id.clone(),
                        source_path: c.asset_path.clone(),
                        video_in_sec: (c.source_in_ms as f64) / 1000.0,
                        video_out_sec: (c.source_out_ms as f64) / 1000.0,
                        audio_in_sec: (c.source_in_ms as f64) / 1000.0,
                        audio_out_sec: (c.source_out_ms as f64) / 1000.0,
                        label: c.label.clone(),
                    })
                    .collect(),
                ..EditDecisionList::default()
            };

            let mut warning = None;
            let export_res = match fmt {
                "fcpxml" => export_fcpxml_1_10(
                    &hist.current.timeline.title,
                    &edl,
                    &scenes,
                    &annotations,
                    &dest,
                ),
                "kdenlive-mlt" => export_kdenlive_mlt(
                    &hist.current.timeline.title,
                    &hist.current.timeline,
                    &scenes,
                    &dest,
                ).map(|result| {
                    warning = result.warning;
                    result.path
                }),
                _ => export_otio_json(&hist.current.timeline.title, &edl, &scenes, &dest),
            };

            match export_res {
                Ok(_) => tool_ok(json!({
                    "action": "export",
                    "ok": true,
                    "format": fmt,
                    "project_slug": slug,
                    "rel_path": rel_dest,
                    "warning": warning,
                })),
                Err(_) => tool_err(&json!({ "error": "timeline_export_failed" })),
            }
        }
        _ => tool_err(&json!({ "error": "unsupported_action" })),
    }
}

fn tool_studio_timeline_apply_cuts(
    args: &Map<String, Value>,
    state: &McpServerState,
    slug: &ProjectSlug,
) -> Value {
    let fail = |msg: &str| {
        tool_err(&json!({
            "error": "apply_cuts_failed",
            "detail": sanitize_string_no_host_paths(msg, state.vault.root()),
        }))
    };
    let Ok(proj_dir) = state.vault.scaffold_project_dirs(slug) else {
        return tool_err(&json!({ "error": "project_dir_failed" }));
    };
    let input = match args.get("rel_path").and_then(Value::as_str) {
        Some(raw) => match inspect_confined_media_file(&proj_dir, raw) {
            Ok((_, rel)) => Some(PathBuf::from(rel)),
            Err(reason) => return tool_err(&json!({ "error": reason })),
        },
        None => None,
    };
    let reason_strs: Vec<&str> = args
        .get("reasons")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let reasons = match parse_cut_reasons(&reason_strs) {
        Ok(r) => r,
        Err(msg) => return fail(&msg),
    };
    let punch_in = match args.get("punch_in").and_then(Value::as_str) {
        Some(raw) => match parse_punch_in(raw) {
            Ok(p) => Some(p),
            Err(msg) => return fail(&msg),
        },
        None => None,
    };
    let Some(words_path) = find_transcript_words(&proj_dir) else {
        return fail("no transcript in this project: run studio_media_tool action transcribe first");
    };
    let words = match load_transcript_words(&words_path) {
        Ok(w) => w,
        Err(msg) => return fail(&msg),
    };
    let title = slug.as_str().to_owned();
    let Ok(mut hist) = TimelineHistory::load_or_init(&proj_dir, &title, &[]) else {
        return tool_err(&json!({ "error": "timeline_load_failed" }));
    };
    if let Some(conflict) = timeline_guard(args).conflict(&hist) {
        return timeline_conflict_result("apply_cuts", conflict);
    }
    let actor = args
        .get("actor")
        .and_then(Value::as_str)
        .unwrap_or("AI Editor");
    let req = ApplyCutsRequest {
        input: input.as_deref(),
        reasons: &reasons,
        punch_in,
        dry_run: args.get("dry_run").and_then(Value::as_bool).unwrap_or(false),
        actor,
    };
    let (mut val, changed) =
        match apply_transcript_cuts(&proj_dir, &mut hist, &words, &words_path, &req) {
            Ok(pair) => pair,
            Err(msg) => return fail(&msg),
        };
    val["generation"] = json!(hist.generation);
    let mut ipc_pushed = false;
    if changed {
        if let Err(error) = hist.save_atomic(&proj_dir) {
            return timeline_save_error("apply_cuts", &error);
        }
        let revision = hist.current.revision;
        if let Some(ref bus) = state.bus {
            bus.publish(StudioEvent::TimelineUpdated {
                project_slug: slug.clone(),
                revision,
                actor: actor.to_owned(),
                summary: hist.current.summary.clone(),
            });
        }
        if state.sock_path.exists() {
            ipc_pushed = call_or_fallback(
                &state.sock_path,
                &state.vault,
                IpcRequest::TimelineUpdated {
                    slug: slug.clone(),
                    revision,
                },
            )
            .ok;
        }
    }
    if let Some(obj) = val.as_object_mut() {
        obj.insert("action".to_owned(), json!("apply_cuts"));
        obj.insert("ipc_pushed".to_owned(), json!(ipc_pushed));
    }
    tool_ok(val)
}

fn tool_studio_timeline_suggest(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("stage");
    let slug = match parse_slug_field(args, state) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let Ok(proj_dir) = state.vault.scaffold_project_dirs(&slug) else {
        return tool_err(&json!({ "error": "project_dir_failed" }));
    };
    let sugg_dir = proj_dir.join("work").join("suggestions");
    if std::fs::create_dir_all(&sugg_dir).is_err() {
        return tool_err(&json!({ "error": "suggestions_dir_failed" }));
    }

    match action {
        "stage" => {
            let Some(ops_val) = args.get("ops").cloned() else {
                return tool_err(&json!({ "error": "missing_ops" }));
            };
            let Ok(ops) = serde_json::from_value::<Vec<TimelineOp>>(ops_val) else {
                return tool_err(&json!({ "error": "invalid_ops" }));
            };
            if ops.is_empty() {
                return tool_err(&json!({ "error": "empty_ops" }));
            }
            if let Err(reason) = validate_ops_confined(&proj_dir, &ops) {
                return tool_err(&json!({ "error": reason }));
            }
            let batch_id = args
                .get("batch_id")
                .and_then(Value::as_str)
                .filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
                .map_or_else(|| format!("batch-{}", ulid::Ulid::new()), ToOwned::to_owned);
            let author = args
                .get("author")
                .and_then(Value::as_str)
                .unwrap_or("AI Editor")
                .to_owned();
            let summary = args
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("Suggested timeline edits")
                .to_owned();

            let batch = TimelineSuggestionBatch {
                id: batch_id.clone(),
                author,
                summary,
                ops,
                created_ms: Timestamp::now().as_millisecond(),
            };
            let rel_path = format!("work/suggestions/{batch_id}.json");
            let Ok(confined) = ConfinedPath::new(&proj_dir, Path::new(&rel_path)) else {
                return tool_err(&json!({ "error": "path_confined" }));
            };
            let Ok(serialized) = serde_json::to_string_pretty(&batch) else {
                return tool_err(&json!({ "error": "serialize_failed" }));
            };
            if std::fs::write(confined.as_path(), serialized).is_err() {
                return tool_err(&json!({ "error": "stage_write_failed" }));
            }
            let pushed = push_ipc_best_effort(
                state,
                IpcRequest::SuggestionBatchPosted {
                    slug: slug.clone(),
                    batch_id: batch_id.clone(),
                },
            );
            tool_ok(json!({
                "action": "stage",
                "ok": true,
                "project_slug": slug,
                "batch_id": batch_id,
                "rel_path": rel_path,
                "op_count": batch.ops.len(),
                "notified_gui": pushed,
            }))
        }
        "list" => {
            let mut batches = Vec::new();
            if let Ok(rd) = std::fs::read_dir(&sugg_dir) {
                let mut files: Vec<PathBuf> = rd
                    .filter_map(Result::ok)
                    .filter(|e| e.file_type().is_ok_and(|ft| !ft.is_symlink() && ft.is_file()))
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
                    .collect();
                files.sort();
                for path in files {
                    if let Some(id) = path.file_stem().and_then(|stem| stem.to_str())
                        && let Ok(batch) = vh_timeline::load_suggestion_batch(&proj_dir, id)
                    {
                        batches.push(json!({
                            "batch_id": batch.id,
                            "author": batch.author,
                            "summary": batch.summary,
                            "op_count": batch.ops.len(),
                            "created_ms": batch.created_ms,
                        }));
                    }
                }
            }
            tool_ok(json!({
                "action": "list",
                "ok": true,
                "project_slug": slug,
                "count": batches.len(),
                "batches": batches,
            }))
        }
        "apply" => {
            let Some(batch_id) = args
                .get("batch_id")
                .and_then(Value::as_str)
                .filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
            else {
                return tool_err(&json!({ "error": "invalid_batch_id" }));
            };
            let Ok(batch) = vh_timeline::load_suggestion_batch(&proj_dir, batch_id) else {
                return tool_err(&json!({ "error": "invalid_suggestion_batch" }));
            };
            if let Err(reason) = validate_ops_confined(&proj_dir, &batch.ops) {
                return tool_err(&json!({ "error": reason }));
            }
            let Ok(mut hist) = TimelineHistory::load_or_init(&proj_dir, slug.as_str(), &[]) else {
                return tool_err(&json!({ "error": "timeline_load_failed" }));
            };
            if let Some(conflict) = timeline_guard(args).conflict(&hist) {
                return timeline_conflict_result("apply", conflict);
            }
            let accepted_indices = match args.get("accepted_indices") {
                Some(indices) => {
                    let Ok(parsed) = serde_json::from_value::<Vec<usize>>(indices.clone()) else {
                        return tool_err(&json!({ "error": "invalid_accepted_indices" }));
                    };
                    Some(parsed)
                }
                None => None,
            };
            let Ok(revision) = hist.apply_suggestion_batch(&batch, accepted_indices.as_deref())
            else {
                return tool_err(&json!({ "error": "apply_suggestion_failed" }));
            };
            if let Err(error) = hist.save_atomic(&proj_dir) {
                return timeline_save_error("apply", &error);
            }
            if let Some(ref bus) = state.bus {
                bus.publish(StudioEvent::TimelineUpdated {
                    project_slug: slug.clone(),
                    revision,
                    actor: batch.author.clone(),
                    summary: batch.summary.clone(),
                });
            }
            let ipc_pushed = if state.sock_path.exists() {
                call_or_fallback(
                    &state.sock_path,
                    &state.vault,
                    IpcRequest::TimelineUpdated {
                        slug: slug.clone(),
                        revision,
                    },
                )
                .ok
            } else {
                false
            };
            tool_ok(json!({
                "action": "apply",
                "ok": true,
                "project_slug": slug,
                "batch_id": batch_id,
                "revision": revision,
                "generation": hist.generation,
                "ipc_pushed": ipc_pushed,
            }))
        }
        _ => tool_err(&json!({ "error": "unsupported_action" })),
    }
}

fn inspect_confined_media_file(
    proj_dir: &Path,
    rel_path_raw: &str,
) -> Result<(ConfinedPath, String), &'static str> {
    let rel = normalize_safe_rel_path(rel_path_raw).map_err(|_| "invalid_rel_path")?;
    let confined = ConfinedPath::new(proj_dir, &rel).map_err(|_| "path_escapes_project")?;
    // Walk components under proj_dir checking for symlinks.
    let mut cur = proj_dir.to_path_buf();
    for comp in rel.components() {
        if let std::path::Component::Normal(seg) = comp {
            cur.push(seg);
            let meta = std::fs::symlink_metadata(&cur).map_err(|_| "media_not_found")?;
            if meta.file_type().is_symlink() {
                return Err("symlink_refused");
            }
        }
    }
    let meta = std::fs::symlink_metadata(confined.as_path()).map_err(|_| "media_not_found")?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("not_regular_file");
    }
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    Ok((confined, rel_str))
}

fn parse_probe_summary(raw_probe: &str) -> (Option<u64>, Option<u32>, Option<u32>, Value) {
    let Ok(val) = serde_json::from_str::<Value>(raw_probe) else {
        return (None, None, None, json!({}));
    };
    let duration_ms = val
        .pointer("/format/duration")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .map(|secs| (secs.max(0.0) * 1000.0).round() as u64);
    let mut width = None;
    let mut height = None;
    let mut streams_summary = Vec::new();
    if let Some(streams) = val.get("streams").and_then(Value::as_array) {
        for s in streams {
            let ctype = s
                .get("codec_type")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let cname = s
                .get("codec_name")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let w = s
                .get("width")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());
            let h = s
                .get("height")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());
            if ctype == "video" && width.is_none() {
                width = w;
                height = h;
            }
            streams_summary.push(json!({
                "codec_type": ctype,
                "codec_name": cname,
                "width": w,
                "height": h,
                "r_frame_rate": s.get("r_frame_rate"),
            }));
        }
    }
    let clean_probe = json!({
        "format_name": val.pointer("/format/format_name"),
        "duration_ms": duration_ms,
        "size_bytes": val.pointer("/format/size"),
        "streams": streams_summary,
    });
    (duration_ms, width, height, clean_probe)
}

fn missing_media_program(program: &str) -> Value {
    tool_err(&json!({
        "error": "media_program_missing",
        "detail": format!("{program} not found. Install FFmpeg or add {program} to PATH."),
    }))
}

fn tool_studio_look_at_shot(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let slug = match parse_slug_field(args, state) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
    let mode = args.get("mode").and_then(Value::as_str).unwrap_or("probe");

    let proj_dir = state.vault.project_dir(&slug);
    if !proj_dir.is_dir() {
        return tool_err(&json!({ "error": "project_not_found" }));
    }
    let (confined, rel_str) = match inspect_confined_media_file(&proj_dir, rel_raw) {
        Ok(pair) => pair,
        Err(reason) => return tool_err(&json!({ "error": reason })),
    };

    let sha256 = sha256_file(confined.as_path()).ok().map(ArtifactHash::to_hex);
    let (duration_ms, width, height, probe_summary) =
        match probe_json(confined.as_path()) {
            Ok(raw) => parse_probe_summary(&raw),
            Err(vh_media::MediaError::Io(e))
                if mode == "probe" && e.kind() == std::io::ErrorKind::NotFound =>
            {
                return missing_media_program("ffprobe");
            }
            Err(_) => {
                let size = std::fs::metadata(confined.as_path()).map_or(0, |m| m.len());
                (None, None, None, json!({ "size_bytes": size }))
            }
        };

    let media_id = format!("med-{}", ulid::Ulid::new());
    let mut output_rel_path: Option<String> = None;

    if mode == "frame" || mode == "contact_sheet" {
        let look_dir = proj_dir.join("work").join("look");
        if std::fs::create_dir_all(&look_dir).is_err() {
            return tool_err(&json!({ "error": "look_dir_failed" }));
        }
        if mode == "frame" {
            let ts = args.get("timestamp_ms").and_then(Value::as_u64).unwrap_or(0);
            let out_rel = format!("work/look/{media_id}-frame.png");
            let Ok(out_confined) = ConfinedPath::new(&proj_dir, Path::new(&out_rel)) else {
                return tool_err(&json!({ "error": "path_confined" }));
            };
            match extract_preview_frame_png(confined.as_path(), ts, 960) {
                Ok(png_bytes) => {
                    if std::fs::write(out_confined.as_path(), png_bytes).is_err() {
                        return tool_err(&json!({ "error": "frame_write_failed" }));
                    }
                    output_rel_path = Some(out_rel);
                }
                Err(vh_media::MediaError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    return missing_media_program("ffmpeg");
                }
                Err(_) => return tool_err(&json!({ "error": "frame_extract_failed" })),
            }
        } else {
            let cols = args
                .get("cols")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(3);
            let rows = args
                .get("rows")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(2);
            let out_rel = format!("work/look/{media_id}-sheet.png");
            let Ok(out_confined) = ConfinedPath::new(&proj_dir, Path::new(&out_rel)) else {
                return tool_err(&json!({ "error": "path_confined" }));
            };
            if let Err(err) = generate_contact_sheet(confined.as_path(), &out_confined, cols, rows) {
                if matches!(err, CodeFilmError::Io(e) if e.kind() == std::io::ErrorKind::NotFound) {
                    return missing_media_program("ffmpeg");
                }
                return tool_err(&json!({ "error": "contact_sheet_failed" }));
            }
            output_rel_path = Some(out_rel);
        }
    }

    let record = MediaHandleRecord {
        media_id: media_id.clone(),
        project_slug: Some(slug.as_str().to_owned()),
        rel_path: rel_str.clone(),
        output_rel_path: output_rel_path.clone(),
        kind: mode.to_owned(),
        duration_ms,
        width,
        height,
        sha256: sha256.clone(),
        probe: probe_summary.clone(),
        created_at: Timestamp::now().to_string(),
    };
    state.register_media_handle(record);

    let probe_uri = format!("media://{media_id}/probe");
    tool_ok(json!({
        "ok": true,
        "mode": mode,
        "media_id": media_id,
        "probe_uri": probe_uri,
        "project_slug": slug,
        "rel_path": rel_str,
        "output_rel_path": output_rel_path,
        "duration_ms": duration_ms,
        "width": width,
        "height": height,
        "sha256": sha256,
        "probe": probe_summary,
    }))
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    if raw.chars().count() <= max_chars {
        return raw.to_owned();
    }
    let mut out: String = raw.chars().take(max_chars).collect();
    out.push_str("...[truncated]");
    out
}

fn command_output_json(out: &HuashuCommandOutput) -> Value {
    json!({
        "command_ok": out.ok,
        "exit_code": out.exit_code,
        "command_label": out.command_label,
        "parsed_json": out.parsed_json,
        "stdout": truncate_chars(&out.stdout, 16_000),
        "stderr": truncate_chars(&out.stderr, 8_000),
    })
}

fn code_film_error_code(err: &CodeFilmError) -> (&'static str, &'static str) {
    match err {
        CodeFilmError::BrowserMissing => (
            "browser_missing",
            "Local Chrome or Chromium binary is not available.",
        ),
        CodeFilmError::CaptureFailed(_) => ("capture_failed", "Sandboxed capture failed."),
        CodeFilmError::RenderFailed(_) => ("render_failed", "Code-film render failed."),
        CodeFilmError::UrlBlocked(_) => (
            "url_blocked",
            "URL rejected by SSRF and scheme safety policy.",
        ),
        CodeFilmError::SandboxRejected(msg) => {
            let lower = msg.to_ascii_lowercase();
            if lower.starts_with("anti-slop validation rejected") {
                (
                    "storyboard_validation_failed",
                    "Storyboard failed Design Brain anti-slop or confinement validation.",
                )
            } else if lower.contains("timeline track v1 is locked") {
                ("track_locked", "Timeline track V1 is locked.")
            } else if lower.contains("traversal")
                || lower.contains("escapes")
                || lower.contains("symlink")
            {
                (
                    "path_confined",
                    "Path must stay strictly confined inside the project directory without symlinks.",
                )
            } else if lower.contains("anti-slop") || lower.contains("storyboard") {
                (
                    "storyboard_validation_failed",
                    "Storyboard failed Design Brain anti-slop or confinement validation.",
                )
            } else if lower.contains("darwin blind --key") || lower.contains("--key") {
                (
                    "blind_key_inside_out",
                    "Blind evaluation key path must be strictly outside the output directory.",
                )
            } else if lower.contains("holdout") {
                (
                    "holdout_inside_target",
                    "Holdout path must be strictly outside the target skill directory.",
                )
            } else if lower.contains("cloud") {
                (
                    "cloud_script_blocked",
                    "Cloud scripts are disabled unless explicitly opted in.",
                )
            } else if lower.contains("allow-network") || lower.contains("allow-remote") {
                (
                    "network_blocked",
                    "Network access is disabled by default.",
                )
            } else if lower.contains("origin") || lower.contains("remote") {
                (
                    "remote_origin_blocked",
                    "Remote origin rejected by offline-first allowlist policy.",
                )
            } else if lower.contains("non-mit")
                || lower.contains("stickers")
                || lower.contains("polyform")
                || lower.contains("allowlist")
                || lower.contains("license")
            {
                (
                    "license_asset_blocked",
                    "Asset blocked by MIT/OFL license allowlist policy.",
                )
            } else {
                (
                    "sandbox_rejected",
                    "Operation rejected by sandbox security policy.",
                )
            }
        }
        CodeFilmError::Core(_) => ("path_confined", "Path failed project confinement check."),
        CodeFilmError::Media(_) => ("media_failed", "Media inspection failed."),
        CodeFilmError::Json(_) => ("json_error", "Failed to parse structured tool output."),
        CodeFilmError::Io(_) => ("io_error", "Local filesystem operation failed."),
    }
}

fn code_film_error_response(err: &CodeFilmError) -> Value {
    let (code, reason) = code_film_error_code(err);
    tool_err(&json!({ "error": code, "reason": reason }))
}

fn resolve_safe_rel_path(raw: &str, allow_curdir: bool) -> Result<PathBuf, &'static str> {
    let trimmed = raw.trim();
    if allow_curdir && trimmed == "." {
        return Ok(PathBuf::from("."));
    }
    normalize_safe_rel_path(trimmed).map_err(|_| "invalid_rel_path")
}

fn resolve_existing_project_dir(
    args: &Map<String, Value>,
    state: &McpServerState,
) -> Result<(ProjectSlug, PathBuf), Value> {
    let slug = parse_slug_field(args, state)?;
    let proj_dir = state.vault.project_dir(&slug);
    if !proj_dir.is_dir() {
        return Err(tool_err(&json!({ "error": "project_not_found" })));
    }
    Ok((slug, proj_dir))
}

fn confine_existing_project_entry(
    proj_dir: &Path,
    rel_raw: &str,
    allow_curdir: bool,
) -> Result<(ConfinedPath, String), &'static str> {
    let rel = resolve_safe_rel_path(rel_raw, allow_curdir)?;
    let confined = ConfinedPath::new(proj_dir, &rel).map_err(|_| "path_escapes_project")?;
    let mut cur = proj_dir.to_path_buf();
    for comp in rel.components() {
        if let std::path::Component::Normal(seg) = comp {
            cur.push(seg);
            let meta = std::fs::symlink_metadata(&cur).map_err(|_| "target_not_found")?;
            if meta.file_type().is_symlink() {
                return Err("symlink_refused");
            }
        }
    }
    let meta = std::fs::symlink_metadata(confined.as_path()).map_err(|_| "target_not_found")?;
    if meta.file_type().is_symlink() || (!meta.file_type().is_file() && !meta.file_type().is_dir())
    {
        return Err("invalid_target_type");
    }
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    Ok((confined, rel_str))
}

fn is_blocked_cloud_subcommand(sub: &str) -> bool {
    let lower = sub.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "koubo"
            | "koubo.py"
            | "tts-doubao"
            | "tts-doubao.mjs"
            | "ai-review-video"
            | "ai-review-video.py"
    )
}

struct MediaTaskSlotGuard {
    counter: Arc<AtomicUsize>,
}

impl MediaTaskSlotGuard {
    fn try_acquire(counter: &Arc<AtomicUsize>, max: usize) -> Option<Self> {
        counter
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                if cur < max { Some(cur + 1) } else { None }
            })
            .ok()
            .map(|_| Self {
                counter: Arc::clone(counter),
            })
    }
}

impl Drop for MediaTaskSlotGuard {
    fn drop(&mut self) {
        let _ = self
            .counter
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                Some(cur.saturating_sub(1))
            });
    }
}

fn push_ipc_best_effort_parts(
    sock_path: &Path,
    vault: &StudioVault,
    bus: Option<&StudioEventBus>,
    req: IpcRequest,
) -> bool {
    if sock_path.exists() {
        #[cfg(unix)]
        return crate::send_notification(
            sock_path,
            &crate::IpcEnvelope {
                schema_version: crate::IPC_SCHEMA_VERSION,
                request: req,
            },
        )
        .is_some_and(|response| response.ok);
        #[cfg(not(unix))]
        return call_or_fallback(sock_path, vault, req).ok;
    }
    if let Some(event_bus) = bus {
        return handle_request_with_bus(vault, req, Some(event_bus)).ok;
    }
    false
}

fn parse_slug_from_parts(
    args: &Map<String, Value>,
    default_project: Option<&ProjectSlug>,
) -> Result<ProjectSlug, &'static str> {
    if let Some(raw) = args.get("project_slug").and_then(Value::as_str) {
        return ProjectSlug::parse(raw).map_err(|_| "invalid_project_slug");
    }
    if let Some(default_slug) = default_project {
        return Ok(default_slug.clone());
    }
    Err("missing_project_slug")
}

fn resolve_existing_project_dir_parts(
    args: &Map<String, Value>,
    vault: &StudioVault,
    default_project: Option<&ProjectSlug>,
) -> Result<(ProjectSlug, PathBuf), &'static str> {
    let slug = parse_slug_from_parts(args, default_project)?;
    let proj_dir = vault.project_dir(&slug);
    if !proj_dir.is_dir() {
        return Err("project_not_found");
    }
    Ok((slug, proj_dir))
}

fn parse_optional_u32(args: &Map<String, Value>, key: &str) -> Option<u32> {
    args.get(key)
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_f64().filter(|f| f.is_finite() && *f >= 0.0).map(|f| f.round() as u64))
        })
        .and_then(|v| u32::try_from(v).ok())
}

fn parse_optional_f64(args: &Map<String, Value>, key: &str) -> Option<f64> {
    args.get(key)
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite())
}

fn parse_optional_f32(args: &Map<String, Value>, key: &str) -> Option<f32> {
    parse_optional_f64(args, key).map(|f| f as f32)
}

fn parse_optional_safe_rel(
    args: &Map<String, Value>,
    key: &str,
    allow_curdir: bool,
) -> Result<Option<PathBuf>, &'static str> {
    match args.get(key).and_then(Value::as_str) {
        Some(raw) => resolve_safe_rel_path(raw, allow_curdir).map(Some),
        None => Ok(None),
    }
}

fn parse_safe_composition_id(args: &Map<String, Value>, default_id: &str) -> String {
    let raw = args
        .get("template")
        .or_else(|| args.get("query"))
        .and_then(Value::as_str)
        .unwrap_or(default_id);
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(48)
        .collect();
    if cleaned.is_empty() {
        default_id.to_owned()
    } else {
        cleaned.to_ascii_lowercase()
    }
}

type BackgroundTaskOutcome = Result<Value, (&'static str, Option<Value>)>;

fn execute_transcription(
    args: &Map<String, Value>,
    vault: &StudioVault,
    cancelled: &dyn Fn() -> bool,
) -> BackgroundTaskOutcome {
    use vh_transcript::TranscriptError;
    let (_, dir) = resolve_existing_project_dir_parts(args, vault, None).map_err(|e| (e, None))?;
    let rel = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
    let (media, rel) = inspect_confined_media_file(&dir, rel).map_err(|e| (e, None))?;
    let timeout = Duration::from_millis(
        args.get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(1_800_000)
            .min(1_800_000),
    );
    let doc =
        vh_transcript::transcribe_with_parakeet_cancelable(media.as_path(), timeout, cancelled)
            .map_err(|err| {
                let code = match &err {
                    TranscriptError::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                        "transcribe_timeout"
                    }
                    _ => "transcribe_failed",
                };
                (
                    code,
                    Some(json!({"detail":format!("Parakeet polish.sh: {err}")})),
                )
            })?;
    if cancelled() {
        return Err(("transcribe_cancelled", None));
    }
    let mut result = save_transcription(&dir, media.as_path(), &doc)
        .map_err(|msg| ("transcribe_failed", Some(json!({"detail":msg}))))?;
    result["action"] = json!("transcribe");
    result["rel_path"] = json!(rel);
    Ok(result)
}

fn execute_background_media_task(
    action: &str,
    subcommand: Option<&str>,
    args: &Map<String, Value>,
    vault: &StudioVault,
    default_project: Option<&ProjectSlug>,
) -> BackgroundTaskOutcome {
    match (action, subcommand) {
        ("huashu_motion", Some("render")) => {
            let (slug, proj_dir) = resolve_existing_project_dir_parts(args, vault, default_project)
                .map_err(|e| (e, None))?;
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
            let rel = resolve_safe_rel_path(rel_raw, true).map_err(|e| (e, None))?;
            let out_rel = parse_optional_safe_rel(args, "out_rel", false).map_err(|e| (e, None))?;
            let format = args
                .get("format")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let opts = HuashuMotionRenderOptions {
                format,
                fps: parse_optional_u32(args, "fps"),
                out_rel,
                ..HuashuMotionRenderOptions::default()
            };
            let adapter = HuashuMotionAdapter::default();
            match adapter.render(&proj_dir, &rel, &opts) {
                Ok(out) => {
                    let payload = json!({
                        "action": "huashu_motion",
                        "subcommand": "render",
                        "ok": out.ok,
                        "project_slug": slug,
                        "rel_path": rel.to_string_lossy().replace('\\', "/"),
                        "command": command_output_json(&out),
                    });
                    if out.ok {
                        Ok(payload)
                    } else {
                        Err(("huashu_motion_render_failed", Some(payload)))
                    }
                }
                Err(err) => Err((code_film_error_code(&err).0, None)),
            }
        }
        ("huashu" | "huashu_art", Some("render")) => {
            let (slug, proj_dir) = resolve_existing_project_dir_parts(args, vault, default_project)
                .map_err(|e| (e, None))?;
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = resolve_safe_rel_path(rel_raw, false).map_err(|e| (e, None))?;
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("deliverables/huashu-art-render.mp4");
            let out_rel = resolve_safe_rel_path(out_raw, false).map_err(|e| (e, None))?;
            let audio_rel =
                parse_optional_safe_rel(args, "audio_rel", false).map_err(|e| (e, None))?;
            let opts = HuashuRenderSpecOptions {
                alpha: false,
                fps: parse_optional_u32(args, "fps"),
                width: parse_optional_u32(args, "width"),
                height: parse_optional_u32(args, "height"),
                audio_rel,
                crf: parse_optional_u32(args, "crf"),
                from_sec: parse_optional_f64(args, "from_sec"),
                to_sec: parse_optional_f64(args, "to_sec"),
                film: args.get("film").and_then(Value::as_str).map(ToOwned::to_owned),
                solo: args.get("solo").and_then(Value::as_str).map(ToOwned::to_owned),
            };
            let adapter = HuashuAdapter::default();
            match adapter.render_spec_with_options(
                &proj_dir,
                &proj_dir,
                Some(&rel),
                &out_rel,
                &opts,
            ) {
                Ok(out) => {
                    let payload = json!({
                        "action": action,
                        "subcommand": "render",
                        "ok": out.ok,
                        "project_slug": slug,
                        "rel_path": rel.to_string_lossy().replace('\\', "/"),
                        "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                        "command": command_output_json(&out),
                    });
                    if out.ok {
                        Ok(payload)
                    } else {
                        Err(("huashu_art_render_failed", Some(payload)))
                    }
                }
                Err(err) => Err((code_film_error_code(&err).0, None)),
            }
        }
        ("earshot", _) => execute_bg_earshot(subcommand, args, vault, default_project),
        ("open_archive_search", _) => execute_bg_open_archive_search(args),
        ("fframes", _) => execute_bg_fframes(subcommand, args, vault, default_project),
        ("remotion", _) => execute_bg_remotion(subcommand, args, vault, default_project),
        ("polish", _) => execute_bg_polish(args, vault, default_project),
        ("render", _) => execute_bg_render(args, vault, default_project),
        _ => Err(("unsupported_media_task", None)),
    }
}

fn execute_bg_earshot(
    subcommand: Option<&str>,
    args: &Map<String, Value>,
    vault: &StudioVault,
    default_project: Option<&ProjectSlug>,
) -> BackgroundTaskOutcome {
    let adapter = EarshotAdapter::default();
    let sub = subcommand
        .or_else(|| args.get("subcommand").and_then(Value::as_str))
        .unwrap_or("doctor");
    match sub {
        "doctor" => {
            let report = adapter.doctor();
            Ok(json!({
                "action": "earshot",
                "subcommand": "doctor",
                "ok": true,
                "installed": report.installed,
                "version": report.version,
                "threads": report.threads,
                "listen_ready": report.listen_ready,
                "notes": report.notes,
            }))
        }
        "describe" => {
            let (slug, proj_dir) = resolve_existing_project_dir_parts(args, vault, default_project)
                .map_err(|e| (e, None))?;
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let (confined, rel_str) =
                inspect_confined_media_file(&proj_dir, rel_raw).map_err(|e| (e, None))?;
            match adapter.describe_audio(confined.as_path()) {
                Ok(desc) => Ok(json!({
                    "action": "earshot",
                    "subcommand": "describe",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel_str,
                    "description": desc,
                })),
                Err(_) => Err(("earshot_describe_failed", None)),
            }
        }
        "make" | "build" => {
            let (slug, proj_dir) = resolve_existing_project_dir_parts(args, vault, default_project)
                .map_err(|e| (e, None))?;
            let prompt = args
                .get("query")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or(("missing_query", None))?;
            let default_out = if sub == "make" {
                "work/earshot-make.wav"
            } else {
                "work/earshot-build.wav"
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or(default_out);
            let out_rel = resolve_safe_rel_path(out_raw, false).map_err(|e| (e, None))?;
            let confined_out =
                ConfinedPath::new(&proj_dir, &out_rel).map_err(|_| ("path_escapes_project", None))?;
            let res = if sub == "make" {
                let variations = args
                    .get("variations")
                    .and_then(Value::as_u64)
                    .and_then(|v| u8::try_from(v).ok())
                    .unwrap_or(1)
                    .clamp(1, 8);
                adapter.make_sfx(prompt, &confined_out, variations)
            } else {
                adapter.build_sfx(prompt, &confined_out)
            };
            match res {
                Ok(artifact) => Ok(json!({
                    "action": "earshot",
                    "subcommand": sub,
                    "ok": true,
                    "project_slug": slug,
                    "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                    "artifact": artifact,
                })),
                Err(_) => Err(("earshot_sfx_failed", None)),
            }
        }
        _ => Err(("unsupported_subcommand", None)),
    }
}

fn execute_bg_open_archive_search(args: &Map<String, Value>) -> BackgroundTaskOutcome {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(("missing_query", None))?;
    let provider = match args
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("" | "wikimedia" | "wikimedia_commons" | "commons") => {
            OpenArchiveProvider::WikimediaCommons
        }
        Some("internet_archive" | "archive" | "ia") => OpenArchiveProvider::InternetArchive,
        Some("nasa") => OpenArchiveProvider::Nasa,
        Some(_) => return Err(("invalid_provider", None)),
    };
    let limit = parse_optional_u32(args, "limit").unwrap_or(10).clamp(1, 50);
    match search_open_archive(provider, query, limit) {
        Ok(items) => Ok(json!({
            "action": "open_archive_search",
            "ok": true,
            "provider": provider.as_str(),
            "query": query,
            "count": items.len(),
            "items": items,
        })),
        Err(_) => Err(("open_archive_search_failed", None)),
    }
}

fn execute_bg_fframes(
    subcommand: Option<&str>,
    args: &Map<String, Value>,
    vault: &StudioVault,
    default_project: Option<&ProjectSlug>,
) -> BackgroundTaskOutcome {
    let adapter = FFramesAdapter::default();
    let sub = subcommand
        .or_else(|| args.get("subcommand").and_then(Value::as_str))
        .unwrap_or("doctor");
    match sub {
        "doctor" | "preflight" => match adapter.preflight() {
            Ok(report) => Ok(json!({
                "action": "fframes",
                "subcommand": "doctor",
                "ok": true,
                "report": report,
            })),
            Err(err) => Err((code_film_error_code(&err).0, None)),
        },
        "scaffold" => {
            let (slug, proj_dir) = resolve_existing_project_dir_parts(args, vault, default_project)
                .map_err(|e| (e, None))?;
            let comp_id = parse_safe_composition_id(args, "main");
            let preset = match args.get("filter").and_then(Value::as_str) {
                Some("metric-card") => FFramesPreset::MetricCard,
                Some("lower-third") => FFramesPreset::LowerThird,
                Some("split-compare") => FFramesPreset::SplitCompare,
                _ => FFramesPreset::TitleCard,
            };
            let req = ScaffoldRequest {
                project_root: proj_dir,
                composition_id: comp_id.clone(),
                title: slug.as_str().to_owned(),
                subtitle: "Clipnic FFrames composition".to_owned(),
                width: parse_optional_u32(args, "width").unwrap_or(1920),
                height: parse_optional_u32(args, "height").unwrap_or(1080),
                fps: parse_optional_u32(args, "fps").unwrap_or(30),
                duration_secs: 5.0,
                tokens: DesignTokenSet::default(),
            };
            match adapter.scaffold_with_preset(&req, preset) {
                Ok(_) => Ok(json!({
                    "action": "fframes",
                    "subcommand": "scaffold",
                    "ok": true,
                    "project_slug": slug,
                    "preset": preset.as_str(),
                    "sandbox_rel": format!("sandboxes/fframes-{comp_id}"),
                })),
                Err(err) => Err((code_film_error_code(&err).0, None)),
            }
        }
        "preview" | "render" => {
            let (slug, proj_dir) = resolve_existing_project_dir_parts(args, vault, default_project)
                .map_err(|e| (e, None))?;
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let (sandbox_confined, rel_str) =
                confine_existing_project_entry(&proj_dir, rel_raw, false).map_err(|e| (e, None))?;
            let default_out = if sub == "preview" {
                "work/fframes-contact-sheet.png"
            } else {
                "deliverables/fframes-master.mp4"
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or(default_out);
            let out_rel = resolve_safe_rel_path(out_raw, false).map_err(|e| (e, None))?;
            let dest =
                ConfinedPath::new(&proj_dir, &out_rel).map_err(|_| ("path_escapes_project", None))?;
            if sub == "preview" {
                let req = PreviewRequest {
                    sandbox_dir: sandbox_confined.as_path().to_path_buf(),
                    contact_sheet_dest: dest,
                };
                match adapter.render_preview_stills(&req) {
                    Ok(sheet) => Ok(json!({
                        "action": "fframes",
                        "subcommand": "preview",
                        "ok": true,
                        "project_slug": slug,
                        "rel_path": rel_str,
                        "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                        "contact_sheet": sheet,
                    })),
                    Err(err) => Err((code_film_error_code(&err).0, None)),
                }
            } else {
                let req = RenderRequest {
                    sandbox_dir: sandbox_confined.as_path().to_path_buf(),
                    dest,
                };
                match adapter.render_master(&req) {
                    Ok(output) => Ok(json!({
                        "action": "fframes",
                        "subcommand": "render",
                        "ok": true,
                        "project_slug": slug,
                        "rel_path": rel_str,
                        "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                        "sha256": output.sha256.to_hex(),
                    })),
                    Err(err) => Err((code_film_error_code(&err).0, None)),
                }
            }
        }
        _ => Err(("unsupported_subcommand", None)),
    }
}

fn execute_bg_remotion(
    subcommand: Option<&str>,
    args: &Map<String, Value>,
    vault: &StudioVault,
    default_project: Option<&ProjectSlug>,
) -> BackgroundTaskOutcome {
    let adapter = Remotion21stAdapter;
    let sub = subcommand
        .or_else(|| args.get("subcommand").and_then(Value::as_str))
        .unwrap_or("doctor");
    match sub {
        "doctor" | "preflight" => match adapter.preflight() {
            Ok(report) => Ok(json!({
                "action": "remotion",
                "subcommand": "doctor",
                "ok": true,
                "report": report,
            })),
            Err(err) => Err((code_film_error_code(&err).0, None)),
        },
        "list_categories" | "categories" => {
            let categories = Remotion21stAdapter::catalog_categories();
            Ok(json!({
                "action": "remotion",
                "subcommand": "list_categories",
                "ok": true,
                "count": categories.len(),
                "categories": categories,
            }))
        }
        "scaffold" => {
            let (slug, proj_dir) = resolve_existing_project_dir_parts(args, vault, default_project)
                .map_err(|e| (e, None))?;
            let comp_id = parse_safe_composition_id(args, "main");
            let tpl = match args.get("template").and_then(Value::as_str) {
                Some("saas-motion-system" | "saas_motion_system") => {
                    RemotionTemplateKind::SaasMotionSystem
                }
                _ => RemotionTemplateKind::Minimal21st,
            };
            let req = ScaffoldRequest {
                project_root: proj_dir,
                composition_id: comp_id.clone(),
                title: slug.as_str().to_owned(),
                subtitle: "Clipnic Remotion composition".to_owned(),
                width: parse_optional_u32(args, "width").unwrap_or(1920),
                height: parse_optional_u32(args, "height").unwrap_or(1080),
                fps: parse_optional_u32(args, "fps").unwrap_or(30),
                duration_secs: 5.0,
                tokens: DesignTokenSet::default(),
            };
            match adapter.scaffold_with_template(&req, tpl) {
                Ok(_) => Ok(json!({
                    "action": "remotion",
                    "subcommand": "scaffold",
                    "ok": true,
                    "project_slug": slug,
                    "sandbox_rel": format!("sandboxes/remotion-{comp_id}"),
                })),
                Err(err) => Err((code_film_error_code(&err).0, None)),
            }
        }
        "preview" | "render" => {
            let (slug, proj_dir) = resolve_existing_project_dir_parts(args, vault, default_project)
                .map_err(|e| (e, None))?;
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let (sandbox_confined, rel_str) =
                confine_existing_project_entry(&proj_dir, rel_raw, false).map_err(|e| (e, None))?;
            let default_out = if sub == "preview" {
                "work/remotion-contact-sheet.png"
            } else {
                "deliverables/remotion-master.mp4"
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or(default_out);
            let out_rel = resolve_safe_rel_path(out_raw, false).map_err(|e| (e, None))?;
            let dest =
                ConfinedPath::new(&proj_dir, &out_rel).map_err(|_| ("path_escapes_project", None))?;
            if sub == "preview" {
                let req = PreviewRequest {
                    sandbox_dir: sandbox_confined.as_path().to_path_buf(),
                    contact_sheet_dest: dest,
                };
                match adapter.render_preview_stills(&req) {
                    Ok(sheet) => Ok(json!({
                        "action": "remotion",
                        "subcommand": "preview",
                        "ok": true,
                        "project_slug": slug,
                        "rel_path": rel_str,
                        "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                        "contact_sheet": sheet,
                    })),
                    Err(err) => Err((code_film_error_code(&err).0, None)),
                }
            } else {
                let req = RenderRequest {
                    sandbox_dir: sandbox_confined.as_path().to_path_buf(),
                    dest,
                };
                match adapter.render_master(&req) {
                    Ok(output) => Ok(json!({
                        "action": "remotion",
                        "subcommand": "render",
                        "ok": true,
                        "project_slug": slug,
                        "rel_path": rel_str,
                        "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                        "sha256": output.sha256.to_hex(),
                    })),
                    Err(err) => Err((code_film_error_code(&err).0, None)),
                }
            }
        }
        _ => Err(("unsupported_subcommand", None)),
    }
}

fn execute_bg_polish(
    args: &Map<String, Value>,
    vault: &StudioVault,
    default_project: Option<&ProjectSlug>,
) -> BackgroundTaskOutcome {
    let (slug, proj_dir) =
        resolve_existing_project_dir_parts(args, vault, default_project).map_err(|e| (e, None))?;
    let rel_raw = args
        .get("rel_path")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or(("missing_rel_path", None))?;
    let (confined, rel_str) =
        inspect_confined_media_file(&proj_dir, rel_raw).map_err(|e| (e, None))?;
    let sha256 = sha256_file(confined.as_path()).ok().map(ArtifactHash::to_hex);
    let (duration_ms, width, height, probe_summary) =
        if let Ok(raw) = probe_json(confined.as_path()) {
            parse_probe_summary(&raw)
        } else {
            let size = std::fs::metadata(confined.as_path()).map_or(0, |m| m.len());
            (None, None, None, json!({ "size_bytes": size }))
        };
    let doctor = media_doctor(&GuardConfig::default());
    Ok(json!({
        "action": "polish",
        "ok": true,
        "project_slug": slug,
        "rel_path": rel_str,
        "sha256": sha256,
        "duration_ms": duration_ms,
        "width": width,
        "height": height,
        "probe": probe_summary,
        "preflight": {
            "ffmpeg_ok": doctor.ffmpeg_ok,
            "ffprobe_ok": doctor.ffprobe_ok,
            "guard_status": doctor.telemetry.status,
        },
    }))
}

fn execute_bg_render(
    args: &Map<String, Value>,
    vault: &StudioVault,
    default_project: Option<&ProjectSlug>,
) -> BackgroundTaskOutcome {
    let (slug, proj_dir) =
        resolve_existing_project_dir_parts(args, vault, default_project).map_err(|e| (e, None))?;
    let hist = match TimelineHistory::load_if_exists(&proj_dir) {
        Ok(Some(h)) => h,
        Ok(None) => return Err(("timeline_not_found", None)),
        Err(_) => return Err(("timeline_load_failed", None)),
    };
    let doctor = media_doctor(&GuardConfig::default());
    let clip_count = hist.current.timeline.video_clips.len();
    let audio_track_count = hist.current.timeline.audio_tracks.len();
    let overlay_count = hist.current.timeline.overlays.len();
    let total_duration_ms = hist.current.timeline.total_duration_ms();
    let missing_clips = hist
        .current
        .timeline
        .video_clips
        .iter()
        .filter(|clip| {
            let resolved = if clip.asset_path.is_relative() {
                proj_dir.join(&clip.asset_path)
            } else {
                clip.asset_path.clone()
            };
            !resolved.is_file()
        })
        .count();

    Ok(json!({
        "action": "render",
        "ok": true,
        "project_slug": slug,
        "revision": hist.current.revision,
        "clip_count": clip_count,
        "audio_track_count": audio_track_count,
        "overlay_count": overlay_count,
        "total_duration_ms": total_duration_ms,
        "missing_clip_count": missing_clips,
        "ffmpeg_ok": doctor.ffmpeg_ok,
        "guard_status": doctor.telemetry.status,
        "ready_to_render": doctor.ffmpeg_ok && clip_count > 0 && missing_clips == 0,
    }))
}

/// H2: Remotion preview/render and `FFrames` render execute code from the project. Over MCP
/// they need a `run-code` approval for the exact target that a person granted in the Clipnic
/// window. The approval is checked and consumed before the task is queued.
fn require_run_code_approval(
    action: &str,
    subcommand: Option<&str>,
    args: &Map<String, Value>,
    state: &McpServerState,
    ledger: &mut Ledger,
) -> Result<(), Value> {
    let runs_code = matches!(
        (action, subcommand),
        ("remotion", Some("preview" | "render")) | ("fframes", Some("render"))
    );
    if !runs_code {
        return Ok(());
    }
    let slug = parse_slug_field(args, state)?;
    let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
    let (_, rel) = confine_existing_project_entry(&state.vault.project_dir(&slug), rel_raw, false)
        .map_err(|e| tool_err(&json!({ "error": e })))?;
    let target = format!("{action}:{}:{rel}", subcommand.unwrap_or_default());
    let refused = tool_err(&json!({
        "error": "human_approval_required",
        "action_class": ActionClass::RunCode.as_str(),
        "target": target,
        "reason": "This runs code from the project. Request a run-code approval for this \
            target with studio_approval, ask the person to approve it in the Clipnic window, \
            then pass its approval_id.",
    }));
    let Some(approval_id) = args.get("approval_id").and_then(Value::as_str) else {
        return Err(refused);
    };
    ledger
        .authorize_and_consume(
            ActionClass::RunCode,
            vh_core::action_hash_for(ActionClass::RunCode, &slug, &target),
            &target,
            Some(approval_id),
        )
        .map(|_| ())
        .map_err(|_| refused)
}

fn enqueue_media_task(
    action: &str,
    subcommand: Option<&str>,
    args: &Map<String, Value>,
    state: &McpServerState,
) -> Value {
    let workspace_slug = args
        .get("project_slug")
        .and_then(Value::as_str)
        .or_else(|| state.default_project.as_ref().map(ProjectSlug::as_str))
        .unwrap_or("studio");
    let explicit_key = args
        .get("idempotency_key")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let Ok(mut ledger) = Ledger::open(&state.vault.ledger_path()) else {
        return tool_err(&json!({ "error": "ledger_unavailable" }));
    };

    // Idempotent re-queries of an existing idempotency_key return the existing task
    // without reserving a new concurrency slot or spawning a duplicate worker.
    if let Some(ref key) = explicit_key
        && let Some(existing) = match ledger.get_task_by_idempotency_key(key) {
            Ok(task) => task,
            Err(_) => return tool_err(&json!({"error":"ledger_unavailable"})),
        }
    {
        if existing.workspace_slug != workspace_slug || existing.kind != format!("media.{action}") {
            return tool_err(&json!({"error":"idempotency_key_conflict"}));
        }
        let mut payload = json!({
            "action": action,
            "ok": true,
            "taskId": existing.task_id,
            "task_id": existing.task_id,
            "created": false,
            "status": existing.status.as_str(),
            "current_step": existing.current_step,
        });
        if let Some(sub) = subcommand
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert("subcommand".to_owned(), json!(sub));
        }
        return tool_ok(payload);
    }

    // Reserve a bounded background slot BEFORE creating a new task row.
    let Some(slot_guard) =
        MediaTaskSlotGuard::try_acquire(&state.active_media_tasks, MAX_CONCURRENT_MEDIA_TASKS)
    else {
        return tool_err(&json!({ "error": "media_task_queue_saturated" }));
    };

    let idempotency_key =
        explicit_key.unwrap_or_else(|| format!("{action}-{}", ulid::Ulid::new()));
    let current_step = match subcommand {
        Some(sub) => format!("queued:{action}:{sub}"),
        None => format!("queued:{action}"),
    };
    let params = CreateTaskParams {
        idempotency_key,
        workspace_slug: workspace_slug.to_owned(),
        kind: format!("media.{action}"),
        current_step,
        ttl_ms: 3_600_000,
    };
    if params.idempotency_key.trim().is_empty() || workspace_slug.trim().is_empty() {
        return tool_err(&json!({ "error": "task_create_failed" }));
    }
    if let Err(refused) = require_run_code_approval(action, subcommand, args, state, &mut ledger) {
        return refused;
    }
    let Ok((task, created)) = ledger.create_or_get_task(&params) else {
        return tool_err(&json!({ "error": "task_create_failed" }));
    };
    // Another caller may have claimed the key after the initial lookup.
    if task.workspace_slug != params.workspace_slug || task.kind != params.kind {
        return tool_err(&json!({"error":"idempotency_key_conflict"}));
    }
    notify_task(state, &task);

    if created {
        let task_id_bg = task.task_id.clone();
        let action_bg = action.to_owned();
        let sub_bg = subcommand.map(ToOwned::to_owned);
        let args_bg = args.clone();
        let vault_bg = state.vault.clone();
        let default_project_bg = state.default_project.clone();
        let sock_path_bg = state.sock_path.clone();
        let bus_bg = state.bus.clone();
        let shutting_down_bg = Arc::clone(&state.shutting_down);
        let thread_name = format!("vh-media-{action}");

        let spawned = std::thread::Builder::new().name(thread_name).spawn(move || {
            let _slot_guard = slot_guard;
            if shutting_down_bg.load(Ordering::Acquire) {
                return;
            }
            let running_step = format!("running:{action_bg}");
            if let Ok(mut bg_ledger) = Ledger::open(&vault_bg.ledger_path())
                && matches!(
                    bg_ledger.update_task_progress(
                        &task_id_bg,
                        TaskStatus::Working,
                        15,
                        &running_step,
                        None,
                        None,
                        None,
                    ),
                    Err(LedgerError::PolicyDenied { .. })
                )
            {
                // Task was cancelled or finalized before worker started.
                return;
            }

            if shutting_down_bg.load(Ordering::Acquire) {
                return;
            }

            let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if action_bg == "transcribe" {
                    let ledger = Ledger::open(&vault_bg.ledger_path())
                        .map_err(|_| ("ledger_unavailable", None))?;
                    return execute_transcription(&args_bg, &vault_bg, &|| {
                        shutting_down_bg.load(Ordering::Acquire)
                            || !matches!(ledger.get_task(&task_id_bg),
                                Ok(Some(task)) if task.status == TaskStatus::Working)
                    });
                }
                execute_background_media_task(
                    &action_bg,
                    sub_bg.as_deref(),
                    &args_bg,
                    &vault_bg,
                    default_project_bg.as_ref(),
                )
            })) {
                Ok(res) => res,
                Err(_) => Err(("worker_panicked", None)),
            };

            if shutting_down_bg.load(Ordering::Acquire) {
                return;
            }

            match outcome {
                Ok(mut val) => {
                    sanitize_value_no_host_paths(&mut val, vault_bg.root());
                    let serialized = serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_owned());
                    let updated = if let Ok(mut bg_ledger) = Ledger::open(&vault_bg.ledger_path()) {
                        bg_ledger
                            .update_task_progress(
                                &task_id_bg,
                                TaskStatus::Completed,
                                100,
                                "completed",
                                None,
                                Some(&serialized),
                                None,
                            )
                            .is_ok()
                    } else {
                        false
                    };
                    if updated {
                        let _ = push_ipc_best_effort_parts(
                            &sock_path_bg,
                            &vault_bg,
                            bus_bg.as_ref(),
                            IpcRequest::TaskEvent {
                                task_id: task_id_bg,
                                status: "completed".to_owned(),
                                step: "completed".to_owned(),
                                degraded: false,
                            },
                        );
                    }
                }
                Err((err_code, opt_val)) => {
                    let serialized = opt_val.map(|mut val| {
                        sanitize_value_no_host_paths(&mut val, vault_bg.root());
                        serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_owned())
                    });
                    let updated = if let Ok(mut bg_ledger) = Ledger::open(&vault_bg.ledger_path()) {
                        bg_ledger
                            .update_task_progress(
                                &task_id_bg,
                                TaskStatus::Failed,
                                100,
                                "failed",
                                None,
                                serialized.as_deref(),
                                Some(err_code),
                            )
                            .is_ok()
                    } else {
                        false
                    };
                    if updated {
                        let _ = push_ipc_best_effort_parts(
                            &sock_path_bg,
                            &vault_bg,
                            bus_bg.as_ref(),
                            IpcRequest::TaskEvent {
                                task_id: task_id_bg,
                                status: "failed".to_owned(),
                                step: "failed".to_owned(),
                                degraded: true,
                            },
                        );
                    }
                }
            }
        });

        if spawned.is_err() {
            let _ = ledger.update_task_progress(
                &task.task_id,
                TaskStatus::Failed,
                100,
                "failed",
                None,
                None,
                Some("worker_spawn_failed"),
            );
            return tool_err(&json!({ "error": "worker_spawn_failed" }));
        }
    }

    let mut payload = json!({
        "action": action,
        "ok": true,
        "taskId": task.task_id,
        "task_id": task.task_id,
        "created": created,
        "status": task.status.as_str(),
        "current_step": task.current_step,
    });
    if let Some(sub) = subcommand
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("subcommand".to_owned(), json!(sub));
    }
    tool_ok(payload)
}

fn handle_huashu_motion_media(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let adapter = HuashuMotionAdapter::default();
    let sub = args
        .get("subcommand")
        .and_then(Value::as_str)
        .unwrap_or("doctor");

    if is_blocked_cloud_subcommand(sub) {
        if let Err(err) = adapter.guard_cloud_script(sub, false) {
            return code_film_error_response(&err);
        }
        return tool_err(&json!({ "error": "cloud_script_blocked" }));
    }

    match sub {
        "doctor" => {
            let report = adapter.doctor();
            tool_ok(json!({
                "action": "huashu_motion",
                "subcommand": "doctor",
                "ok": true,
                "ready": report.ready,
                "engine_present": report.engine_present,
                "node_available": report.node_available,
                "chromium_cache_present": report.chromium_cache_present,
                "om_doctor_ok": report.om_doctor_output.as_ref().map(|o| o.ok),
                "notes": report.notes,
            }))
        }
        "templates" => {
            let doctor = adapter.doctor();
            if !doctor.engine_present || !doctor.node_available {
                return tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "templates",
                    "ok": true,
                    "ready": false,
                    "templates": [],
                    "notes": doctor.notes,
                }));
            }
            match adapter.templates() {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "templates",
                    "ok": true,
                    "ready": out.ok,
                    "templates": out.parsed_json.clone().unwrap_or_else(|| json!([])),
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "check" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
            let rel = match resolve_safe_rel_path(rel_raw, true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match adapter.check(&proj_dir, &rel, None, false) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "check",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "qa" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
            let rel = match resolve_safe_rel_path(rel_raw, true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
            match adapter.qa(&proj_dir, &rel, strict, None) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "qa",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "new" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let template = args.get("template").and_then(Value::as_str);
            let enable_signature = args
                .get("enable_signature")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match adapter.new_project(&proj_dir, &rel, template, enable_signature) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "new",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "still" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
            let rel = match resolve_safe_rel_path(rel_raw, true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let at_csv = args.get("at_csv").and_then(Value::as_str);
            let out_rel = match parse_optional_safe_rel(args, "out_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match adapter.still(&proj_dir, &rel, at_csv, out_rel.as_deref()) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "still",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "swatch" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let dir_rel = match parse_optional_safe_rel(args, "rel_path", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_rel = match parse_optional_safe_rel(args, "out_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            if let Some(ref rel) = dir_rel {
                let target = proj_dir.join(rel);
                if target.exists()
                    && let Err(err) = validate_motion_target(&target)
                {
                    return code_film_error_response(&err);
                }
            }
            match adapter.swatch(&proj_dir, dir_rel.as_deref(), out_rel.as_deref()) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "swatch",
                    "ok": true,
                    "project_slug": slug,
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "music" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            if let Some(track_id) = args.get("track_id").and_then(Value::as_str) {
                let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
                let rel = match resolve_safe_rel_path(rel_raw, true) {
                    Ok(p) => p,
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                };
                let target = proj_dir.join(&rel);
                if target.exists()
                    && let Err(err) = validate_motion_target(&target)
                {
                    return code_film_error_response(&err);
                }
                match adapter.music_use(&proj_dir, track_id, &rel) {
                    Ok(out) => tool_ok(json!({
                        "action": "huashu_motion",
                        "subcommand": "music",
                        "mode": "use",
                        "ok": true,
                        "project_slug": slug,
                        "track_id": track_id,
                        "rel_path": rel.to_string_lossy().replace('\\', "/"),
                        "passed": out.ok,
                        "command": command_output_json(&out),
                    })),
                    Err(err) => code_film_error_response(&err),
                }
            } else {
                match adapter.music_list(&proj_dir) {
                    Ok(out) => tool_ok(json!({
                        "action": "huashu_motion",
                        "subcommand": "music",
                        "mode": "list",
                        "ok": true,
                        "project_slug": slug,
                        "passed": out.ok,
                        "tracks": out.parsed_json.clone().unwrap_or_else(|| json!([])),
                        "command": command_output_json(&out),
                    })),
                    Err(err) => code_film_error_response(&err),
                }
            }
        }
        "beats" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let plot_rel = match parse_optional_safe_rel(args, "out_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let target = proj_dir.join(&rel);
            if target.exists()
                && let Err(err) = validate_motion_target(&target)
            {
                return code_film_error_response(&err);
            }
            let bpm = parse_optional_u32(args, "bpm");
            match adapter.beats(&proj_dir, &rel, plot_rel.as_deref(), bpm) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "beats",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "sound" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
            let rel = match resolve_safe_rel_path(rel_raw, true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let music_rel = match parse_optional_safe_rel(args, "audio_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let list = args.get("list").and_then(Value::as_bool).unwrap_or(false);
            let off = args.get("off").and_then(Value::as_bool).unwrap_or(false);
            if !list {
                let target = proj_dir.join(&rel);
                if target.exists()
                    && let Err(err) = validate_motion_target(&target)
                {
                    return code_film_error_response(&err);
                }
            }
            let opts = HuashuMotionSoundOptions {
                list,
                off,
                music_rel,
                start_sec: parse_optional_f64(args, "start_sec"),
                bpm: parse_optional_u32(args, "bpm"),
            };
            match adapter.sound(&proj_dir, &rel, &opts) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "sound",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "share" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
            let rel = match resolve_safe_rel_path(rel_raw, true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let video_rel = match parse_optional_safe_rel(args, "video_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let target = proj_dir.join(&rel);
            if target.exists()
                && let Err(err) = validate_motion_target(&target)
            {
                return code_film_error_response(&err);
            }
            let from_sec = parse_optional_f64(args, "from_sec");
            let to_sec = parse_optional_f64(args, "to_sec");
            match adapter.share(&proj_dir, &rel, from_sec, to_sec, video_rel.as_deref()) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_motion",
                    "subcommand": "share",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "render" => {
            let (_slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
            let rel = match resolve_safe_rel_path(rel_raw, true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_rel = match args.get("out_rel").and_then(Value::as_str) {
                Some(raw) => match resolve_safe_rel_path(raw, false) {
                    Ok(p) => Some(p),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                },
                None => None,
            };
            let format = args
                .get("format")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let opts = HuashuMotionRenderOptions {
                format,
                fps: parse_optional_u32(args, "fps"),
                out_rel,
                ..HuashuMotionRenderOptions::default()
            };
            if let Err(err) = adapter.build_render_args(&proj_dir, &rel, &opts) {
                return code_film_error_response(&err);
            }
            let target = proj_dir.join(&rel);
            if target.exists()
                && let Err(err) = validate_motion_target(&target)
            {
                return code_film_error_response(&err);
            }
            enqueue_media_task("huashu_motion", Some("render"), args, state)
        }
        _ => tool_err(&json!({ "error": "unsupported_subcommand" })),
    }
}

fn handle_huashu_art_media(
    action: &str,
    args: &Map<String, Value>,
    state: &McpServerState,
) -> Value {
    let adapter = HuashuAdapter::default();
    let filter = args.get("filter").and_then(Value::as_str);
    let sub_opt = args.get("subcommand").and_then(Value::as_str);

    let Some(sub) = sub_opt else {
        let styles = adapter.list_styles(filter);
        let canvas_grammars = adapter.list_canvas_grammars(filter);
        let recipes = adapter.list_recipes(filter);
        let grammars = adapter.list_grammars(filter);
        let doctor = adapter.doctor();
        return tool_ok(json!({
            "action": action,
            "ok": true,
            "ready": doctor.ready,
            "style_count": styles.len(),
            "canvas_grammar_count": canvas_grammars.len(),
            "recipe_count": recipes.len(),
            "grammar_count": grammars.len(),
            "styles": styles.iter().map(|s| json!({
                "id": s.id,
                "name": s.name,
                "layer": s.layer,
                "family": s.family,
                "has_scene_impl": s.has_scene_impl,
                "mit_safe": s.mit_safe,
            })).collect::<Vec<_>>(),
            "canvas_grammars": canvas_grammars,
            "recipes": recipes.iter().take(20).map(|r| json!({
                "id": r.id,
                "name": r.name,
                "family": r.family,
            })).collect::<Vec<_>>(),
            "grammars": grammars.iter().map(|g| json!({
                "id": g.id,
                "name": g.name,
            })).collect::<Vec<_>>(),
        }));
    };

    if is_blocked_cloud_subcommand(sub) {
        if let Err(err) = adapter.guard_cloud_script(sub, false) {
            return code_film_error_response(&err);
        }
        return tool_err(&json!({ "error": "cloud_script_blocked" }));
    }

    match sub {
        "doctor" => {
            let report = adapter.doctor();
            let style_count = adapter.list_styles(None).len();
            let canvas_grammar_count = adapter.list_canvas_grammars(None).len();
            tool_ok(json!({
                "action": action,
                "subcommand": "doctor",
                "ok": true,
                "ready": report.ready,
                "engine_present": report.engine_present,
                "venv_present": report.venv_present,
                "chromium_cache_present": report.chromium_cache_present,
                "sandbox_runtime_available": report.sandbox_runtime_available,
                "style_count": style_count,
                "canvas_grammar_count": canvas_grammar_count,
                "notes": report.notes,
            }))
        }
        "styles" => {
            let styles = adapter.list_styles(filter);
            tool_ok(json!({
                "action": action,
                "subcommand": "styles",
                "ok": true,
                "count": styles.len(),
                "styles": styles.iter().map(|s| json!({
                    "id": s.id,
                    "name": s.name,
                    "layer": s.layer,
                    "family": s.family,
                    "has_scene_impl": s.has_scene_impl,
                    "mit_safe": s.mit_safe,
                })).collect::<Vec<_>>(),
            }))
        }
        "grammars" => {
            let canvas_grammars = adapter.list_canvas_grammars(filter);
            let legacy_grammars = adapter.list_grammars(filter);
            tool_ok(json!({
                "action": action,
                "subcommand": "grammars",
                "ok": true,
                "canvas_grammar_count": canvas_grammars.len(),
                "legacy_grammar_count": legacy_grammars.len(),
                "canvas_grammars": canvas_grammars,
                "legacy_grammars": legacy_grammars,
            }))
        }
        "recipes" => {
            let recipes = adapter.list_recipes(filter);
            tool_ok(json!({
                "action": action,
                "subcommand": "recipes",
                "ok": true,
                "count": recipes.len(),
                "recipes": recipes,
            }))
        }
        "lint" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
            let is_markdown = rel
                .extension()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|e| e.eq_ignore_ascii_case("md"));
            let res = if is_markdown {
                adapter.storyboard_lint(&proj_dir, &proj_dir, &rel, None)
            } else {
                adapter.clip_lint(&proj_dir, &proj_dir, &rel, strict)
            };
            match res {
                Ok(out) => tool_ok(json!({
                    "action": action,
                    "subcommand": "lint",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "qa" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
            let rel = match resolve_safe_rel_path(rel_raw, true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_rel = match args.get("out_rel").and_then(Value::as_str) {
                Some(raw) => match resolve_safe_rel_path(raw, false) {
                    Ok(p) => Some(p),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                },
                None => None,
            };
            let target = proj_dir.join(&rel);
            let (spec_arg, dir_arg) = if target.is_dir() {
                (None, Some(rel.as_path()))
            } else {
                (Some(rel.as_path()), None)
            };
            match adapter.qa(&proj_dir, &proj_dir, spec_arg, dir_arg, out_rel.as_deref(), None) {
                Ok(out) => tool_ok(json!({
                    "action": action,
                    "subcommand": "qa",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "concat" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let mut inputs_rel: Vec<PathBuf> = Vec::new();
            if let Some(arr) = args
                .get("inputs_rel")
                .or_else(|| args.get("sources"))
                .and_then(Value::as_array)
            {
                for item in arr {
                    let Some(raw) = item.as_str() else {
                        return tool_err(&json!({ "error": "invalid_rel_path" }));
                    };
                    match resolve_safe_rel_path(raw, true) {
                        Ok(p) => inputs_rel.push(p),
                        Err(reason) => return tool_err(&json!({ "error": reason })),
                    }
                }
            } else if let Some(rel_raw) = args.get("rel_path").and_then(Value::as_str) {
                match resolve_safe_rel_path(rel_raw, true) {
                    Ok(p) => inputs_rel.push(p),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                }
            }
            if inputs_rel.is_empty() {
                return tool_err(&json!({ "error": "missing_inputs" }));
            }
            for input in &inputs_rel {
                if let Err(err) = adapter.validate_asset_allowlist(&proj_dir.join(input)) {
                    return code_film_error_response(&err);
                }
            }
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("deliverables/concat-film.mp4");
            let out_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let audio_rel = match parse_optional_safe_rel(args, "audio_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let fps = parse_optional_u32(args, "fps");
            let crf = parse_optional_u32(args, "crf");
            let dry_run = args.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
            match adapter.concat_shots(
                &proj_dir,
                &proj_dir,
                &inputs_rel,
                &out_rel,
                audio_rel.as_deref(),
                fps,
                crf,
                dry_run,
            ) {
                Ok(out) => tool_ok(json!({
                    "action": action,
                    "subcommand": "concat",
                    "ok": true,
                    "project_slug": slug,
                    "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "deliver" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let mp4_rel = match parse_optional_safe_rel(args, "rel_path", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_dir_rel = match parse_optional_safe_rel(args, "out_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let spec_rel = match parse_optional_safe_rel(args, "spec_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let project_dir_rel = match parse_optional_safe_rel(args, "project_dir_rel", true) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let qa_dir_rel = match parse_optional_safe_rel(args, "qa_dir_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let verify_notes_rel = match parse_optional_safe_rel(args, "verify_notes_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            for candidate in [
                mp4_rel.as_deref(),
                spec_rel.as_deref(),
                verify_notes_rel.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                if let Err(err) = adapter.validate_asset_allowlist(&proj_dir.join(candidate)) {
                    return code_film_error_response(&err);
                }
            }
            match adapter.deliver(
                &proj_dir,
                &proj_dir,
                mp4_rel.as_deref(),
                out_dir_rel.as_deref(),
                spec_rel.as_deref(),
                project_dir_rel.as_deref(),
                qa_dir_rel.as_deref(),
                verify_notes_rel.as_deref(),
            ) {
                Ok(out) => tool_ok(json!({
                    "action": action,
                    "subcommand": "deliver",
                    "ok": true,
                    "project_slug": slug,
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "subzone_gate" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            if let Err(err) = adapter.validate_asset_allowlist(&proj_dir.join(&rel)) {
                return code_film_error_response(&err);
            }
            let band = parse_optional_u32(args, "band");
            let fps = parse_optional_f64(args, "fps");
            let thresh = parse_optional_u32(args, "thresh");
            match adapter.subzone_gate(&proj_dir, &proj_dir, &rel, band, fps, thresh) {
                Ok(out) => tool_ok(json!({
                    "action": action,
                    "subcommand": "subzone_gate",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "audit_spec" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            if let Err(err) = adapter.validate_asset_allowlist(&proj_dir.join(&rel)) {
                return code_film_error_response(&err);
            }
            let audit_json_rel = match parse_optional_safe_rel(args, "out_rel", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match adapter.audit_spec(&proj_dir, &proj_dir, &rel, audit_json_rel.as_deref()) {
                Ok(out) => tool_ok(json!({
                    "action": action,
                    "subcommand": "audit_spec",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "render_stills" | "render-stills" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let spec_rel = match parse_optional_safe_rel(args, "rel_path", false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            if let Some(ref rel) = spec_rel
                && let Err(err) = adapter.validate_asset_allowlist(&proj_dir.join(rel))
            {
                return code_film_error_response(&err);
            }
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("work/huashu-stills");
            let out_dir_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let mut opts = HuashuRenderStillsOptions::default();
            if let Some(at_csv) = args.get("at_csv").and_then(Value::as_str) {
                at_csv.clone_into(&mut opts.stills_csv);
            }
            opts.fps = parse_optional_u32(args, "fps");
            opts.width = parse_optional_u32(args, "width");
            opts.height = parse_optional_u32(args, "height");
            opts.solo = args.get("solo").and_then(Value::as_str).map(ToOwned::to_owned);
            opts.film = args.get("film").and_then(Value::as_str).map(ToOwned::to_owned);
            opts.no_counter = args
                .get("no_counter")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match adapter.render_stills_at(
                &proj_dir,
                &proj_dir,
                spec_rel.as_deref(),
                &out_dir_rel,
                &opts,
            ) {
                Ok(out) => tool_ok(json!({
                    "action": action,
                    "subcommand": "render_stills",
                    "ok": true,
                    "project_slug": slug,
                    "out_rel": out_dir_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "render" => {
            let (_slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("deliverables/huashu-art-render.mp4");
            let out_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let opts = HuashuRenderSpecOptions::default();
            if let Err(err) =
                adapter.build_render_spec_options_args(&proj_dir, Some(&rel), &out_rel, &opts)
            {
                return code_film_error_response(&err);
            }
            if let Err(err) = adapter.validate_asset_allowlist(&proj_dir.join(&rel)) {
                return code_film_error_response(&err);
            }
            enqueue_media_task(action, Some("render"), args, state)
        }
        _ => tool_err(&json!({ "error": "unsupported_subcommand" })),
    }
}

fn handle_huashu_design_media(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let adapter = HuashuDesignAdapter::default();
    let sub = args
        .get("subcommand")
        .and_then(Value::as_str)
        .unwrap_or("doctor");

    if is_blocked_cloud_subcommand(sub) {
        if let Err(err) = adapter.guard_cloud_script(sub, false) {
            return code_film_error_response(&err);
        }
        return tool_err(&json!({ "error": "cloud_script_blocked" }));
    }

    match sub {
        "doctor" => {
            let report = adapter.doctor();
            tool_ok(json!({
                "action": "huashu_design",
                "subcommand": "doctor",
                "ok": true,
                "ready": report.ready,
                "engine_present": report.engine_present,
                "python_present": report.python_present,
                "node_available": report.node_available,
                "node_modules_present": report.node_modules_present,
                "chromium_cache_present": report.chromium_cache_present,
                "specimen_count": report.specimen_count,
                "capabilities": report.capabilities_json,
                "notes": report.notes,
            }))
        }
        "specimens" => {
            let filter = args.get("filter").and_then(Value::as_str);
            let specimens = adapter.list_specimens(filter);
            tool_ok(json!({
                "action": "huashu_design",
                "subcommand": "specimens",
                "ok": true,
                "count": specimens.len(),
                "specimens": specimens.iter().map(|s| json!({
                    "id": s.id,
                    "category": s.category,
                    "name": s.name,
                    "has_preview": s.preview_jpg_path.is_some(),
                })).collect::<Vec<_>>(),
            }))
        }
        "lint" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match adapter.design_lint(&proj_dir, std::slice::from_ref(&rel), None, None, None) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_design",
                    "subcommand": "lint",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "polish" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            if let Some(log_raw) = args.get("log_dir_rel").and_then(Value::as_str) {
                let log_dir = match resolve_safe_rel_path(log_raw, true) {
                    Ok(p) => p,
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                };
                match adapter.polish_log(&proj_dir, &log_dir) {
                    Ok(out) => tool_ok(json!({
                        "action": "huashu_design",
                        "subcommand": "polish",
                        "mode": "log",
                        "ok": true,
                        "project_slug": slug,
                        "log_dir_rel": log_dir.to_string_lossy().replace('\\', "/"),
                        "passed": out.ok,
                        "command": command_output_json(&out),
                    })),
                    Err(err) => code_film_error_response(&err),
                }
            } else {
                let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
                let rel = match resolve_safe_rel_path(rel_raw, false) {
                    Ok(p) => p,
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                };
                let viewport = args.get("viewport").and_then(Value::as_str);
                let mobile = args.get("mobile").and_then(Value::as_bool).unwrap_or(false);
                match adapter.polish_shot(&proj_dir, &rel, viewport, mobile) {
                    Ok(out) => tool_ok(json!({
                        "action": "huashu_design",
                        "subcommand": "polish",
                        "mode": "shot",
                        "ok": true,
                        "project_slug": slug,
                        "rel_path": rel.to_string_lossy().replace('\\', "/"),
                        "passed": out.ok,
                        "command": command_output_json(&out),
                    })),
                    Err(err) => code_film_error_response(&err),
                }
            }
        }
        "appstore" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("deliverables/appstore");
            let out_dir_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let size = args.get("size").and_then(Value::as_str);
            let min_headline = parse_optional_f32(args, "min_headline");
            match adapter.render_appstore(&proj_dir, &rel, &out_dir_rel, size, min_headline) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_design",
                    "subcommand": "appstore",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "out_rel": out_dir_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "xhs" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let mut files_rel: Vec<PathBuf> = Vec::new();
            if let Some(arr) = args
                .get("inputs_rel")
                .or_else(|| args.get("sources"))
                .and_then(Value::as_array)
            {
                for item in arr {
                    let Some(raw) = item.as_str() else {
                        return tool_err(&json!({ "error": "invalid_rel_path" }));
                    };
                    match resolve_safe_rel_path(raw, false) {
                        Ok(p) => files_rel.push(p),
                        Err(reason) => return tool_err(&json!({ "error": reason })),
                    }
                }
            } else if let Some(rel_raw) = args.get("rel_path").and_then(Value::as_str) {
                match resolve_safe_rel_path(rel_raw, false) {
                    Ok(p) => files_rel.push(p),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                }
            }
            if files_rel.is_empty() {
                return tool_err(&json!({ "error": "missing_inputs" }));
            }
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("deliverables/xhs");
            let out_dir_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let jpg = args.get("jpg").and_then(Value::as_bool).unwrap_or(false);
            let min_body = parse_optional_f32(args, "min_body");
            let min_label = parse_optional_f32(args, "min_label");
            match adapter.render_xhs(
                &proj_dir,
                &files_rel,
                &out_dir_rel,
                jpg,
                min_body,
                min_label,
            ) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_design",
                    "subcommand": "xhs",
                    "ok": true,
                    "project_slug": slug,
                    "out_rel": out_dir_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "export_pdf" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("deliverables/deck.pdf");
            let out_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match adapter.export_deck_pdf(&proj_dir, &rel, &out_rel, None, None) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_design",
                    "subcommand": "export_pdf",
                    "ok": true,
                    "project_slug": slug,
                    "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "export_pptx" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("deliverables/deck.pptx");
            let out_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let route = args.get("route").and_then(Value::as_str).unwrap_or("a");
            let res = if route == "b" {
                adapter.export_deck_pptx_route_b(&proj_dir, &rel, &out_rel, None, None)
            } else {
                adapter.export_deck_pptx_route_a(&proj_dir, &rel, &out_rel)
            };
            match res {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_design",
                    "subcommand": "export_pptx",
                    "ok": true,
                    "project_slug": slug,
                    "route": route,
                    "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "offline" => {
            let allow_remote_origins = args
                .get("allow_remote_origins")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let allowed_origins: Vec<String> = args
                .get("allowed_origins")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                });
            if let Err(err) =
                validate_offline_origin_allowlist(&allowed_origins, allow_remote_origins)
            {
                return code_film_error_response(&err);
            }
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_rel = match args.get("out_rel").and_then(Value::as_str) {
                Some(raw) => match resolve_safe_rel_path(raw, false) {
                    Ok(p) => Some(p),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                },
                None => None,
            };
            match adapter.offline_bundle(
                &proj_dir,
                &rel,
                out_rel.as_deref(),
                !allow_remote_origins,
                &allowed_origins,
                allow_remote_origins,
            ) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_design",
                    "subcommand": "offline",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "ref_board" => {
            let mut sources: Vec<String> = args
                .get("sources")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect()
                });
            if sources.is_empty() {
                for fallback_key in ["url", "query", "rel_path"] {
                    if let Some(val) = args.get(fallback_key).and_then(Value::as_str) {
                        let trimmed = val.trim();
                        if !trimmed.is_empty() {
                            sources.push(trimmed.to_owned());
                            break;
                        }
                    }
                }
            }
            if sources.is_empty() {
                return tool_err(&json!({ "error": "missing_sources" }));
            }
            // Enforce SSRF and scheme guard before touching any project directory.
            for src in &sources {
                if looks_like_url_or_scheme(src) {
                    if let Err(err) = validate_ref_board_url(src) {
                        return code_film_error_response(&err);
                    }
                } else if resolve_safe_rel_path(src, false).is_err() {
                    return tool_err(&json!({ "error": "invalid_rel_path" }));
                }
            }
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("work/ref-board.png");
            let out_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match adapter.ref_board(&proj_dir, &sources, &out_rel, false) {
                Ok(out) => tool_ok(json!({
                    "action": "huashu_design",
                    "subcommand": "ref_board",
                    "ok": true,
                    "project_slug": slug,
                    "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        _ => tool_err(&json!({ "error": "unsupported_subcommand" })),
    }
}

fn handle_nuwa_media(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let adapter = NuwaAdapter::default();
    let sub = args
        .get("subcommand")
        .and_then(Value::as_str)
        .unwrap_or("doctor");

    match sub {
        "doctor" => {
            let report = adapter.doctor();
            tool_ok(json!({
                "action": "nuwa",
                "subcommand": "doctor",
                "ok": true,
                "ready": report.ready,
                "engine_present": report.engine_present,
                "scripts_present": report.scripts_present,
                "python_present": report.python_present,
                "notes": report.notes,
            }))
        }
        "merge_research" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let holdout = match args.get("holdout_rel").and_then(Value::as_str) {
                Some(raw) => match resolve_safe_rel_path(raw, false) {
                    Ok(p) => Some(p),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                },
                None => None,
            };
            match adapter.merge_research(&proj_dir, &rel, holdout.as_deref()) {
                Ok(out) => tool_ok(json!({
                    "action": "nuwa",
                    "subcommand": "merge_research",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "quality_check" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let holdout = match args.get("holdout_rel").and_then(Value::as_str) {
                Some(raw) => match resolve_safe_rel_path(raw, false) {
                    Ok(p) => Some(p),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                },
                None => None,
            };
            match adapter.quality_check(&proj_dir, &rel, holdout.as_deref()) {
                Ok(out) => tool_ok(json!({
                    "action": "nuwa",
                    "subcommand": "quality_check",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "srt_to_transcript" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_rel = match args.get("out_rel").and_then(Value::as_str) {
                Some(raw) => match resolve_safe_rel_path(raw, false) {
                    Ok(p) => Some(p),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                },
                None => None,
            };
            match adapter.srt_to_transcript(&proj_dir, &rel, out_rel.as_deref()) {
                Ok(out) => tool_ok(json!({
                    "action": "nuwa",
                    "subcommand": "srt_to_transcript",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        _ => tool_err(&json!({ "error": "unsupported_subcommand" })),
    }
}

fn handle_darwin_media(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let adapter = DarwinAdapter::default();
    let sub = args
        .get("subcommand")
        .and_then(Value::as_str)
        .unwrap_or("doctor");

    match sub {
        "doctor" => {
            let report = adapter.doctor();
            tool_ok(json!({
                "action": "darwin",
                "subcommand": "doctor",
                "ok": true,
                "ready": report.ready,
                "engine_present": report.engine_present,
                "darwin_py_present": report.darwin_py_present,
                "screenshot_mjs_present": report.screenshot_mjs_present,
                "python_present": report.python_present,
                "node_available": report.node_available,
                "node_modules_present": report.node_modules_present,
                "chromium_cache_present": report.chromium_cache_present,
                "notes": report.notes,
            }))
        }
        "check" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let (confined, rel_str) = match confine_existing_project_entry(&proj_dir, rel_raw, false)
            {
                Ok(pair) => pair,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match adapter.check_skill(&[confined.as_path().to_path_buf()], true) {
                Ok(out) => tool_ok(json!({
                    "action": "darwin",
                    "subcommand": "check",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel_str,
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "pair" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let first_arm_raw = args.get("arm_a_rel").and_then(Value::as_str).unwrap_or("");
            let second_arm_raw = args.get("arm_b_rel").and_then(Value::as_str).unwrap_or("");
            let out_raw = args.get("out_rel").and_then(Value::as_str).unwrap_or("");
            let key_raw = args.get("key_rel").and_then(Value::as_str).unwrap_or("");

            let Ok(first_arm) = resolve_safe_rel_path(first_arm_raw, false) else {
                return tool_err(&json!({ "error": "invalid_arm_a_rel" }));
            };
            let Ok(second_arm) = resolve_safe_rel_path(second_arm_raw, false) else {
                return tool_err(&json!({ "error": "invalid_arm_b_rel" }));
            };
            let Ok(out_rel) = resolve_safe_rel_path(out_raw, false) else {
                return tool_err(&json!({ "error": "invalid_out_rel" }));
            };
            let Ok(key_rel) = resolve_safe_rel_path(key_raw, false) else {
                return tool_err(&json!({ "error": "invalid_key_rel" }));
            };
            // Enforce blind isolation strictly before invoking darwin.py.
            if let Err(err) =
                validate_darwin_key_outside_out(&proj_dir.join(&out_rel), &proj_dir.join(&key_rel))
            {
                return code_film_error_response(&err);
            }
            let judges = args
                .get("judges")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(3);
            match adapter.pair_blind(
                &proj_dir,
                &first_arm,
                &second_arm,
                &out_rel,
                &key_rel,
                judges,
                None,
                None,
            ) {
                Ok(out) => tool_ok(json!({
                    "action": "darwin",
                    "subcommand": "pair",
                    "ok": true,
                    "project_slug": slug,
                    "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                    "key_rel": key_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "tally" => {
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let key_raw = args.get("key_rel").and_then(Value::as_str).unwrap_or("");
            let votes_raw = args.get("votes_rel").and_then(Value::as_str).unwrap_or("");
            let Ok(key_rel) = resolve_safe_rel_path(key_raw, false) else {
                return tool_err(&json!({ "error": "invalid_key_rel" }));
            };
            let Ok(votes_rel) = resolve_safe_rel_path(votes_raw, false) else {
                return tool_err(&json!({ "error": "invalid_votes_rel" }));
            };
            let old_skill = match args.get("arm_a_rel").and_then(Value::as_str) {
                Some(raw) => match resolve_safe_rel_path(raw, false) {
                    Ok(p) => Some(p),
                    Err(_) => return tool_err(&json!({ "error": "invalid_arm_a_rel" })),
                },
                None => None,
            };
            let new_skill = match args.get("arm_b_rel").and_then(Value::as_str) {
                Some(raw) => match resolve_safe_rel_path(raw, false) {
                    Ok(p) => Some(p),
                    Err(_) => return tool_err(&json!({ "error": "invalid_arm_b_rel" })),
                },
                None => None,
            };
            match adapter.tally(
                &proj_dir,
                &key_rel,
                &votes_rel,
                old_skill.as_deref(),
                new_skill.as_deref(),
            ) {
                Ok(out) => tool_ok(json!({
                    "action": "darwin",
                    "subcommand": "tally",
                    "ok": true,
                    "project_slug": slug,
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        "screenshot" => {
            let allow_network = args
                .get("allow_network")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let network_env_allowed = vh_core::compat::var("CLIPNIC_DARWIN_ALLOW_NETWORK")
                .ok()
                .as_deref()
                == Some("1");
            if allow_network && !network_env_allowed {
                return tool_err(&json!({
                    "error": "network_blocked",
                    "reason": "Darwin screenshot runs offline by default; remote network access is disabled.",
                }));
            }
            let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let rel = match resolve_safe_rel_path(rel_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let out_raw = args
                .get("out_rel")
                .and_then(Value::as_str)
                .unwrap_or("work/darwin-card.png");
            let out_rel = match resolve_safe_rel_path(out_raw, false) {
                Ok(p) => p,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match adapter.screenshot_card(&proj_dir, &rel, &out_rel, allow_network) {
                Ok(out) => tool_ok(json!({
                    "action": "darwin",
                    "subcommand": "screenshot",
                    "ok": true,
                    "project_slug": slug,
                    "out_rel": out_rel.to_string_lossy().replace('\\', "/"),
                    "passed": out.ok,
                    "command": command_output_json(&out),
                })),
                Err(err) => code_film_error_response(&err),
            }
        }
        _ => tool_err(&json!({ "error": "unsupported_subcommand" })),
    }
}

fn resolve_regular_hybrid_project_dir(
    args: &Map<String, Value>,
    state: &McpServerState,
) -> Result<(ProjectSlug, PathBuf), Value> {
    let slug = parse_slug_field(args, state)?;
    let vault_root = state.vault.root();
    let root_meta = std::fs::symlink_metadata(vault_root)
        .map_err(|_| tool_err(&json!({ "error": "vault_root_invalid" })))?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(tool_err(&json!({ "error": "vault_root_invalid" })));
    }
    let canon_vault = std::fs::canonicalize(vault_root)
        .map_err(|_| tool_err(&json!({ "error": "vault_root_invalid" })))?;

    // Walk every ancestor from vault_root (`Projects`, `Active`, `<slug>`) checking
    // `!is_symlink() && is_dir()` so intra-vault symlinks (e.g. `Projects/Active -> ../Skills`)
    // are strictly blocked.
    let mut cur = vault_root.to_path_buf();
    for seg in ["Projects", "Active", slug.as_str()] {
        cur.push(seg);
        let meta = match std::fs::symlink_metadata(&cur) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(tool_err(&json!({ "error": "project_not_found" })));
            }
            Err(_) => {
                return Err(tool_err(&json!({ "error": "project_dir_invalid" })));
            }
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(tool_err(&json!({
                "error": "path_confined",
                "reason": "Project directory and ancestors must be regular non-symlink directories.",
            })));
        }
    }

    let canon_proj = std::fs::canonicalize(&cur)
        .map_err(|_| tool_err(&json!({ "error": "project_not_found" })))?;
    if !canon_proj.starts_with(&canon_vault) {
        return Err(tool_err(&json!({
            "error": "path_confined",
            "reason": "Project directory escapes studio vault root.",
        })));
    }
    Ok((slug, cur))
}

fn load_storyboard_for_mcp(proj_dir: &Path) -> Result<HybridStoryboard, Value> {
    load_storyboard(proj_dir).map_err(|err| match &err {
        CodeFilmError::Io(io_err) if io_err.kind() == std::io::ErrorKind::NotFound => {
            tool_err(&json!({ "error": "storyboard_not_found" }))
        }
        _ => code_film_error_response(&err),
    })
}

fn validate_hybrid_render_out_rel(proj_dir: &Path, raw: &str) -> Result<PathBuf, Value> {
    if vh_core::validate_storyboard_rel_path(raw).is_err() {
        return Err(tool_err(&json!({ "error": "invalid_rel_path" })));
    }
    let trimmed = raw.trim();
    if looks_like_url_or_scheme(trimmed) {
        return Err(tool_err(&json!({ "error": "invalid_rel_path" })));
    }
    let rel = resolve_safe_rel_path(trimmed, false)
        .map_err(|reason| tool_err(&json!({ "error": reason })))?;
    let comps: Vec<std::path::Component<'_>> = rel.components().collect();
    let mut cur = proj_dir.to_path_buf();
    for (idx, comp) in comps.iter().enumerate() {
        if let std::path::Component::Normal(seg) = comp {
            cur.push(seg);
            let is_leaf = idx + 1 == comps.len();
            match std::fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(tool_err(&json!({
                            "error": "path_confined",
                            "reason": "Path must stay strictly confined inside the project directory without symlinks.",
                        })));
                    }
                    if is_leaf {
                        if !meta.file_type().is_file() {
                            return Err(tool_err(&json!({ "error": "invalid_rel_path" })));
                        }
                    } else if !meta.is_dir() {
                        return Err(tool_err(&json!({ "error": "invalid_rel_path" })));
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => return Err(tool_err(&json!({ "error": "io_error" }))),
            }
        }
    }
    Ok(rel)
}

fn hybrid_director_compat_input_schema() -> Value {
    json!({
        "$schema": JSON_SCHEMA_2020_12,
        "type": "object",
        "additionalProperties": false,
        "required": ["action"],
        "properties": {
            "action": {
                "type": "string",
                "enum": [
                    "optics_presets",
                    "optics-presets",
                    "init",
                    "validate",
                    "plan_shots",
                    "plan-shots",
                    "assemble"
                ]
            },
            "project_slug": { "type": "string", "minLength": 1, "maxLength": 128 },
            "title": { "type": "string", "minLength": 1, "maxLength": 200 },
            "preset": {
                "type": "string",
                "enum": [
                    "1080p",
                    "4k",
                    "9x16",
                    "youtube-1080p-fast",
                    "youtube-4k-master",
                    "vertical-short-9x16"
                ]
            },
            "render_out": { "type": "string", "minLength": 1, "maxLength": 300 },
            "out_rel": { "type": "string", "minLength": 1, "maxLength": 300 },
            "use_nvenc": { "type": "boolean" }
        }
    })
}

fn handle_hybrid_director_media(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let raw_sub = args
        .get("director_action")
        .or_else(|| args.get("subcommand"))
        .and_then(Value::as_str)
        .unwrap_or("optics_presets");
    let sub = raw_sub.trim().to_ascii_lowercase().replace('-', "_");

    match sub.as_str() {
        "optics_presets" => tool_ok(json!({
            "action": "hybrid_director",
            "subcommand": "optics_presets",
            "ok": true,
            "catalog": CameraOpticsSpec::catalog(),
        })),
        "init" => {
            let (slug, proj_dir) = match resolve_regular_hybrid_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| slug.as_str());
            let sb = HybridStoryboard::starter_hybrid_template(title);
            if let Err(err) = save_storyboard_atomic(&proj_dir, &sb) {
                return code_film_error_response(&err);
            }
            tool_ok(json!({
                "action": "hybrid_director",
                "subcommand": "init",
                "ok": true,
                "project_slug": slug.as_str(),
                "storyboard_rel": STORYBOARD_REL_PATH,
                "shot_count": sb.shots.len(),
                "total_duration_ms": sb.total_duration_ms(),
                "storyboard": sb,
            }))
        }
        "validate" => {
            let (slug, proj_dir) = match resolve_regular_hybrid_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let sb = match load_storyboard_for_mcp(&proj_dir) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let report = validate_storyboard_in_project(&proj_dir, &sb);
            tool_ok(json!({
                "action": "hybrid_director",
                "subcommand": "validate",
                "ok": true,
                "valid": report.ok,
                "project_slug": slug.as_str(),
                "storyboard_rel": STORYBOARD_REL_PATH,
                "project_has_real_media_or_ui": project_has_real_media_or_ui(&proj_dir),
                "report": report,
            }))
        }
        "plan_shots" => {
            let (slug, proj_dir) = match resolve_regular_hybrid_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let sb = match load_storyboard_for_mcp(&proj_dir) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let report = validate_storyboard_in_project(&proj_dir, &sb);
            let plans = compile_storyboard_directions(&sb);
            tool_ok(json!({
                "action": "hybrid_director",
                "subcommand": "plan_shots",
                "ok": true,
                "project_slug": slug.as_str(),
                "storyboard_rel": STORYBOARD_REL_PATH,
                "valid": report.ok,
                "validation": report,
                "shot_count": plans.len(),
                "total_duration_ms": sb.total_duration_ms(),
                "plans": plans,
            }))
        }
        "assemble" => {
            let (slug, proj_dir) = match resolve_regular_hybrid_project_dir(args, state) {
                Ok(pair) => pair,
                Err(e) => return e,
            };
            let render_out_rel = match args
                .get("render_out")
                .or_else(|| args.get("out_rel"))
                .and_then(Value::as_str)
            {
                Some(raw) => match validate_hybrid_render_out_rel(&proj_dir, raw) {
                    Ok(rel) => Some(rel),
                    Err(e) => return e,
                },
                None => None,
            };
            let preset = match args.get("preset") {
                Some(Value::String(raw)) => match ExportPresetKind::parse(raw) {
                    Some(
                        p @ (ExportPresetKind::Youtube1080pFast
                        | ExportPresetKind::Youtube4kMaster
                        | ExportPresetKind::VerticalShort9x16),
                    ) => p,
                    _ => return tool_err(&json!({ "error": "invalid_preset" })),
                },
                Some(_) => return tool_err(&json!({ "error": "invalid_preset" })),
                None => ExportPresetKind::Youtube1080pFast,
            };
            let use_nvenc = args
                .get("use_nvenc")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let sb = match load_storyboard_for_mcp(&proj_dir) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let _render_slot = if render_out_rel.is_some() {
                let Some(guard) = MediaTaskSlotGuard::try_acquire(
                    &state.active_media_tasks,
                    MAX_CONCURRENT_MEDIA_TASKS,
                ) else {
                    return tool_err(&json!({
                        "error": "max_concurrent_media_tasks_reached",
                        "reason": "Concurrent media render slots are saturated; retry shortly.",
                    }));
                };
                Some(guard)
            } else {
                None
            };
            let opts = StoryboardAssemblyOptions {
                render_out_rel: render_out_rel.clone(),
                preset,
                use_nvenc,
                actor: "HybridDirectorMCP".to_owned(),
            };
            match assemble_storyboard_to_timeline(&proj_dir, &sb, &opts) {
                Ok(res) => {
                    if let Some(ref bus) = state.bus {
                        bus.publish(StudioEvent::TimelineUpdated {
                            project_slug: slug.clone(),
                            revision: res.timeline_revision,
                            actor: "HybridDirectorMCP".to_owned(),
                            summary: format!(
                                "Assembled Hybrid Storyboard ({} beats)",
                                res.v1_clip_count
                            ),
                        });
                    }
                    if state.sock_path.exists() {
                        let _ = call_or_fallback(
                            &state.sock_path,
                            &state.vault,
                            IpcRequest::TimelineUpdated {
                                slug: slug.clone(),
                                revision: res.timeline_revision,
                            },
                        );
                    }
                    let canon_proj =
                        std::fs::canonicalize(&proj_dir).unwrap_or_else(|_| proj_dir.clone());
                    let rendered_output_rel = res.rendered_output_path.as_deref().map(|abs| {
                        abs.strip_prefix(&canon_proj)
                            .or_else(|_| abs.strip_prefix(&proj_dir))
                            .map_or_else(
                                |_| {
                                    render_out_rel.as_ref().map_or_else(String::new, |p| {
                                        p.to_string_lossy().replace('\\', "/")
                                    })
                                },
                                |p| p.to_string_lossy().replace('\\', "/"),
                            )
                    });
                    tool_ok(json!({
                        "action": "hybrid_director",
                        "subcommand": "assemble",
                        "ok": true,
                        "project_slug": slug.as_str(),
                        "storyboard_rel": STORYBOARD_REL_PATH,
                        "timeline_rel": "work/timeline.json",
                        "timeline_revision": res.timeline_revision,
                        "v1_clip_count": res.v1_clip_count,
                        "v2_overlay_count": res.v2_overlay_count,
                        "sounds_clip_count": res.sounds_clip_count,
                        "caption_count": res.caption_count,
                        "total_duration_ms": res.total_duration_ms,
                        "rendered_output_rel": rendered_output_rel,
                        "rendered_sha256": res.rendered_sha256.map(ArtifactHash::to_hex),
                    }))
                }
                Err(err) => code_film_error_response(&err),
            }
        }
        _ => tool_err(&json!({ "error": "unsupported_subcommand" })),
    }
}

fn sculta_status() -> Value {
    let report = ScultaAdapter::default().doctor();
    json!({
        "ready": report.ready,
        "version": report.version,
        "pinned_version": report.pinned_version,
        "license_notice": report.licence_notice,
    })
}

fn sanitize_sculta_warnings(warnings: &[String], vault_root: &Path, project_dir: &Path) -> Vec<String> {
    let mut extras = vec![project_dir.to_string_lossy().into_owned()];
    if let Ok(canon) = project_dir.canonicalize() {
        let s = canon.to_string_lossy().into_owned();
        if !extras.contains(&s) {
            extras.push(s);
        }
    }
    extras.sort_by_key(|s| std::cmp::Reverse(s.len()));
    warnings
        .iter()
        .map(|w| {
            let mut cleaned = sanitize_string_no_host_paths(w, vault_root);
            for prefix in &extras {
                if !prefix.is_empty() && prefix != "/" && cleaned.contains(prefix.as_str()) {
                    cleaned = cleaned.replace(prefix.as_str(), "<project>");
                }
            }
            cleaned
        })
        .collect()
}

fn sculta_media(args: &Map<String, Value>, state: &McpServerState) -> Result<Value, Value> {
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    let flag = |key: &str, default| args.get(key).and_then(Value::as_bool).unwrap_or(default);
    let required = |key: &str| {
        text(key).ok_or_else(|| tool_err(&json!({"error":"missing_field","field":key})))
    };
    let action = required("sculta_action")?;
    let adapter = ScultaAdapter::default();
    let failure = |err: CodeFilmError| code_film_error_response(&err);
    let unit = text("unit");
    let project = || resolve_existing_project_dir(args, state).map(|(_, dir)| dir);
    let mut out = match action {
        "doctor" => sculta_status(),
        "spec" => json!({"spec":adapter.spec(text("topic"),flag("gbnf",false)).map_err(failure)?}),
        "lint" => {
            let dir = project()?;
            let r = adapter
                .lint_script(&dir, required("script")?, unit, text("profile"))
                .map_err(failure)?;
            let warnings = sanitize_sculta_warnings(&r.warnings, state.vault.root(), &dir);
            let findings = sanitize_sculta_warnings(&r.findings, state.vault.root(), &dir);
            if !r.ok {
                return Err(tool_err(
                    &json!({"error":"sculta_lint_failed","findings":findings,"warnings":warnings}),
                ));
            }
            json!({"clean":r.clean,"boolean_approximate":r.boolean_approximate,"findings":findings,"warnings":warnings})
        }
        "inspect" => {
            let dir = project()?;
            let (_, rel) = confine_existing_project_entry(&dir, required("rel_path")?, false)
                .map_err(|reason| tool_err(&json!({"error":reason})))?;
            let r = adapter
                .inspect_mesh(&dir, Path::new(&rel), unit)
                .map_err(failure)?;
            let warnings = sanitize_sculta_warnings(&r.warnings, state.vault.root(), &dir);
            if !r.ok {
                return Err(tool_err(
                    &json!({"error":"sculta_inspect_failed","warnings":warnings}),
                ));
            }
            json!({"watertight":r.watertight,"non_manifold_edges":r.non_manifold_edges,"warnings":warnings})
        }
        "eval" => {
            let dir = project()?;
            let opts = ScultaEvalOptions {
                asset_slug: required("asset_slug")?.to_owned(),
                unit: unit.map(str::to_owned),
                strict: flag("strict", true),
                scene: flag("scene", true),
                allow_project_imports: flag("allow_project_imports", false),
                export_ext: Some(text("export_ext").unwrap_or("glb").to_owned()),
                render_preview: flag("render_preview", true),
                render_view: Some(text("render_view").unwrap_or("quad").to_owned()),
                render_size: Some(parse_optional_u32(args, "render_size").unwrap_or(512)),
                draw_blueprint: flag("draw_blueprint", false),
                ..Default::default()
            };
            let r = adapter
                .eval_script(&dir, required("script")?, &opts)
                .map_err(failure)?;
            let warnings = sanitize_sculta_warnings(&r.warnings, state.vault.root(), &dir);
            if !r.ok {
                return Err(tool_err(
                    &json!({"error":"sculta_eval_failed","strict_failed":r.strict_failed,"exit_code":r.exit_code,"warnings":warnings}),
                ));
            }
            let root = dir
                .canonicalize()
                .map_err(|_| tool_err(&json!({"error":"project_not_found"})))?;
            let relative = |path: Option<PathBuf>| {
                path.and_then(|p| {
                    p.strip_prefix(&root)
                        .ok()
                        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                })
            };
            json!({
                "mesh_rel":relative(r.mesh_path),
                "preview_png_rel":relative(r.preview_png_path),
                "blueprint_svg_rel":relative(r.blueprint_svg_path),
                "boolean_approximate":r.boolean_approximate,
                "warnings":warnings,
            })
        }
        "render_video" => {
            let dir = project()?;
            let defaults = ScultaVideoOptions::default();
            let opts = ScultaVideoOptions {
                asset_slug: required("asset_slug")?.to_owned(),
                unit: unit.map(str::to_owned),
                strict: flag("strict", defaults.strict),
                scene: flag("scene", defaults.scene),
                camera_motion: text("camera_motion")
                    .unwrap_or(&defaults.camera_motion)
                    .to_owned(),
                duration_secs: parse_optional_f32(args, "duration_secs")
                    .unwrap_or(defaults.duration_secs),
                fps: parse_optional_u32(args, "fps").unwrap_or(defaults.fps),
                width: parse_optional_u32(args, "width").unwrap_or(defaults.width),
                height: parse_optional_u32(args, "height").unwrap_or(defaults.height),
                fov_y_degrees: parse_optional_f64(args, "fov_y_degrees")
                    .unwrap_or(defaults.fov_y_degrees),
                elevation_deg: parse_optional_f64(args, "elevation_deg")
                    .unwrap_or(defaults.elevation_deg),
                export_glb: flag("export_glb", defaults.export_glb),
                allow_project_imports: flag(
                    "allow_project_imports",
                    defaults.allow_project_imports,
                ),
                timeout_secs: defaults.timeout_secs,
            };
            let r = adapter
                .render_video(&dir, required("script")?, &opts)
                .map_err(failure)?;
            let warnings = sanitize_sculta_warnings(&r.warnings, state.vault.root(), &dir);
            if !r.ok {
                return Err(tool_err(&json!({
                    "error": "sculta_render_video_failed",
                    "strict_failed": r.strict_failed,
                    "exit_code": r.exit_code,
                    "warnings": warnings,
                })));
            }
            let root = dir
                .canonicalize()
                .map_err(|_| tool_err(&json!({"error":"project_not_found"})))?;
            let relative = |path: Option<PathBuf>| {
                path.and_then(|p| {
                    p.strip_prefix(&root)
                        .ok()
                        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                })
            };
            json!({
                "video_rel": relative(r.video_path),
                "mesh_rel": relative(r.mesh_path),
                "preview_png_rel": relative(r.preview_png_path),
                "frame_count": r.frame_count,
                "fps": r.fps,
                "duration_ms": r.duration_ms,
                "width": r.width,
                "height": r.height,
                "camera_motion": r.camera_motion,
                "boolean_approximate": r.boolean_approximate,
                "warnings": warnings,
            })
        }
        _ => return Err(tool_err(&json!({"error":"invalid_sculta_action"}))),
    };
    out["action"] = json!("sculta");
    out["sculta_action"] = json!(action);
    out["ok"] = json!(true);
    Ok(tool_ok(out))
}

fn tool_studio_media_tool(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("probe");
    match action {
        "sculta" => sculta_media(args, state).unwrap_or_else(std::convert::identity),
        "probe" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let proj_dir = state.vault.project_dir(&slug);
            let (confined, rel_str) = match inspect_confined_media_file(&proj_dir, rel_raw) {
                Ok(pair) => pair,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            let sha256 = sha256_file(confined.as_path())
                .ok()
                .map(ArtifactHash::to_hex);
            let raw = match probe_json(confined.as_path()) {
                Ok(raw) => raw,
                Err(vh_media::MediaError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    return missing_media_program("ffprobe");
                }
                Err(_) => return tool_err(&json!({
                    "error": "probe_failed",
                    "detail": "ffprobe failed to inspect the media file.",
                })),
            };
            let (duration_ms, width, height, probe_summary) = parse_probe_summary(&raw);
            let media_id = format!("med-{}", ulid::Ulid::new());
            state.register_media_handle(MediaHandleRecord {
                media_id: media_id.clone(),
                project_slug: Some(slug.as_str().to_owned()),
                rel_path: rel_str.clone(),
                output_rel_path: None,
                kind: "probe".to_owned(),
                duration_ms,
                width,
                height,
                sha256: sha256.clone(),
                probe: probe_summary.clone(),
                created_at: Timestamp::now().to_string(),
            });
            tool_ok(json!({
                "action": "probe",
                "ok": true,
                "media_id": media_id,
                "probe_uri": format!("media://{media_id}/probe"),
                "rel_path": rel_str,
                "duration_ms": duration_ms,
                "width": width,
                "height": height,
                "sha256": sha256,
                "probe": probe_summary,
            }))
        }
        "huashu" | "huashu_art" => handle_huashu_art_media(action, args, state),
        "huashu_motion" => handle_huashu_motion_media(args, state),
        "huashu_design" => handle_huashu_design_media(args, state),
        "nuwa" => handle_nuwa_media(args, state),
        "darwin" => handle_darwin_media(args, state),
        "hybrid_director" => handle_hybrid_director_media(args, state),
        "transcript_mine" => {
            let Some(words_val) = args.get("words").cloned() else {
                return tool_err(&json!({ "error": "missing_words" }));
            };
            let Ok(words) = serde_json::from_value::<Vec<WordStamp>>(words_val) else {
                return tool_err(&json!({ "error": "invalid_words" }));
            };
            let candidates = build_short_candidates(&words, 15.0, 60.0, 5);
            tool_ok(json!({
                "action": "transcript_mine",
                "ok": true,
                "count": candidates.len(),
                "candidates": candidates,
            }))
        }
        "transcribe" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let proj_dir = state.vault.project_dir(&slug);
            if let Err(reason) = inspect_confined_media_file(&proj_dir, rel_raw) {
                return tool_err(&json!({ "error": reason }));
            }
            let mut task_args = args.clone();
            task_args.insert("project_slug".into(), json!(slug));
            enqueue_media_task(action, None, &task_args, state)
        }
        "rough_cut" => {
            let Some(words_val) = args.get("words").cloned() else {
                return tool_err(&json!({ "error": "missing_words" }));
            };
            let Ok(words) = serde_json::from_value::<Vec<TranscriptWord>>(words_val) else {
                return tool_err(&json!({ "error": "invalid_words" }));
            };
            let candidates = detect_rough_cut_candidates(&words, &RoughCutConfig::default());
            tool_ok(json!({
                "action": "rough_cut",
                "ok": true,
                "count": candidates.len(),
                "candidates": candidates,
            }))
        }
        "caption_qc" => {
            let Some(cues_val) = args.get("cues").cloned() else {
                return tool_err(&json!({ "error": "missing_cues" }));
            };
            let Ok(cues) = serde_json::from_value::<Vec<CaptionCue>>(cues_val) else {
                return tool_err(&json!({ "error": "invalid_cues" }));
            };
            let report = lint_caption_cues(&cues, &CaptionQcConfig::default());
            tool_ok(json!({
                "action": "caption_qc",
                "ok": true,
                "report": report,
            }))
        }
        "earshot" | "open_archive_search" | "fframes" | "remotion" | "polish" | "render" => {
            let sub = args.get("subcommand").and_then(Value::as_str);
            enqueue_media_task(action, sub, args, state)
        }
        _ => tool_err(&json!({ "error": "unsupported_action" })),
    }
}

fn infer_huashu_art_gate_subcommand(rel: &Path) -> &'static str {
    match rel
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp4" | "mov") => "film_gate",
        Some("md") => "storyboard_lint",
        _ => "clip_lint",
    }
}

fn handle_huashu_motion_gate(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
        Ok(pair) => pair,
        Err(e) => return e,
    };
    let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or(".");
    let rel = match resolve_safe_rel_path(rel_raw, true) {
        Ok(p) => p,
        Err(reason) => return tool_err(&json!({ "error": reason })),
    };
    let sub = args
        .get("subcommand")
        .and_then(Value::as_str)
        .unwrap_or("check");
    let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
    let adapter = HuashuMotionAdapter::default();
    let res = match sub {
        "check" => adapter.check(&proj_dir, &rel, None, false),
        "qa" => adapter.qa(&proj_dir, &rel, strict, None),
        _ => return tool_err(&json!({ "error": "unsupported_subcommand" })),
    };
    match res {
        Ok(out) => tool_ok(json!({
            "action": "huashu_motion_qa",
            "subcommand": sub,
            "ok": true,
            "project_slug": slug,
            "rel_path": rel.to_string_lossy().replace('\\', "/"),
            "passed": out.ok,
            "command": command_output_json(&out),
        })),
        Err(err) => code_film_error_response(&err),
    }
}

fn handle_huashu_art_gate(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
        Ok(pair) => pair,
        Err(e) => return e,
    };
    let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
    let rel = match resolve_safe_rel_path(rel_raw, false) {
        Ok(p) => p,
        Err(reason) => return tool_err(&json!({ "error": reason })),
    };
    let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
    let sub = args
        .get("subcommand")
        .and_then(Value::as_str)
        .unwrap_or_else(|| infer_huashu_art_gate_subcommand(&rel));
    let adapter = HuashuAdapter::default();
    let res = match sub {
        "clip_lint" => adapter.clip_lint(&proj_dir, &proj_dir, &rel, strict),
        "film_gate" => adapter.film_gate(&proj_dir, &proj_dir, &rel, None, None, false),
        "storyboard_lint" => adapter.storyboard_lint(&proj_dir, &proj_dir, &rel, None),
        _ => return tool_err(&json!({ "error": "unsupported_subcommand" })),
    };
    match res {
        Ok(out) => tool_ok(json!({
            "action": "huashu_art_gate",
            "subcommand": sub,
            "ok": true,
            "project_slug": slug,
            "rel_path": rel.to_string_lossy().replace('\\', "/"),
            "passed": out.ok,
            "command": command_output_json(&out),
        })),
        Err(err) => code_film_error_response(&err),
    }
}

fn handle_huashu_design_gate(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
        Ok(pair) => pair,
        Err(e) => return e,
    };
    let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
    let rel = match resolve_safe_rel_path(rel_raw, false) {
        Ok(p) => p,
        Err(reason) => return tool_err(&json!({ "error": reason })),
    };
    let adapter = HuashuDesignAdapter::default();
    match adapter.design_lint(&proj_dir, std::slice::from_ref(&rel), None, None, None) {
        Ok(out) => tool_ok(json!({
            "action": "huashu_design_lint",
            "ok": true,
            "project_slug": slug,
            "rel_path": rel.to_string_lossy().replace('\\', "/"),
            "passed": out.ok,
            "command": command_output_json(&out),
        })),
        Err(err) => code_film_error_response(&err),
    }
}

fn handle_nuwa_gate(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
        Ok(pair) => pair,
        Err(e) => return e,
    };
    let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
    let rel = match resolve_safe_rel_path(rel_raw, false) {
        Ok(p) => p,
        Err(reason) => return tool_err(&json!({ "error": reason })),
    };
    let holdout = match args.get("holdout_rel").and_then(Value::as_str) {
        Some(raw) => match resolve_safe_rel_path(raw, false) {
            Ok(p) => Some(p),
            Err(reason) => return tool_err(&json!({ "error": reason })),
        },
        None => None,
    };
    let adapter = NuwaAdapter::default();
    match adapter.quality_check(&proj_dir, &rel, holdout.as_deref()) {
        Ok(out) => tool_ok(json!({
            "action": "nuwa_quality_check",
            "ok": true,
            "project_slug": slug,
            "rel_path": rel.to_string_lossy().replace('\\', "/"),
            "passed": out.ok,
            "command": command_output_json(&out),
        })),
        Err(err) => code_film_error_response(&err),
    }
}

fn handle_darwin_gate(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let (slug, proj_dir) = match resolve_existing_project_dir(args, state) {
        Ok(pair) => pair,
        Err(e) => return e,
    };
    let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
    let (confined, rel_str) = match confine_existing_project_entry(&proj_dir, rel_raw, false) {
        Ok(pair) => pair,
        Err(reason) => return tool_err(&json!({ "error": reason })),
    };
    let adapter = DarwinAdapter::default();
    match adapter.check_skill(&[confined.as_path().to_path_buf()], true) {
        Ok(out) => tool_ok(json!({
            "action": "darwin_check",
            "ok": true,
            "project_slug": slug,
            "rel_path": rel_str,
            "passed": out.ok,
            "command": command_output_json(&out),
        })),
        Err(err) => code_film_error_response(&err),
    }
}

fn tool_studio_quality_gate(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("scorecard");

    match action {
        "scorecard" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let ledger = match open_ledger_for_read(&state.vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(l) | ReadOnlyLedgerOpen::ReadOnly(l) => l,
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault => {
                    return tool_err(&json!({ "error": "project_not_found" }));
                }
                ReadOnlyLedgerOpen::Unavailable => {
                    return tool_err(&json!({ "error": "ledger_unavailable" }));
                }
            };
            match evaluate_project(&state.vault, &ledger, &slug) {
                Ok(scorecard) => tool_ok(json!({
                    "action": "scorecard",
                    "ok": true,
                    "scorecard": scorecard,
                })),
                Err(_) => tool_err(&json!({ "error": "scorecard_failed" })),
            }
        }
        "verify" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let proj_dir = state.vault.project_dir(&slug);
            let media_path = if let Some(rel_raw) = args.get("rel_path").and_then(Value::as_str) {
                match inspect_confined_media_file(&proj_dir, rel_raw) {
                    Ok((confined, _)) => Some(confined.as_path().to_path_buf()),
                    Err(reason) => return tool_err(&json!({ "error": reason })),
                }
            } else {
                None
            };
            let timeline = TimelineHistory::load_if_exists(&proj_dir)
                .ok()
                .flatten()
                .map(|h| h.current.timeline);
            let summary = run_visual_qc_summary(
                &state.vault,
                &slug,
                media_path.as_deref(),
                timeline.as_ref(),
            );
            tool_ok(json!({
                "action": "verify",
                "ok": true,
                "project_slug": slug,
                "visual_qc": summary,
            }))
        }
        "anti_slideshow" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let rel_raw = args.get("rel_path").and_then(Value::as_str).unwrap_or("");
            let proj_dir = state.vault.project_dir(&slug);
            let (confined, rel_str) = match inspect_confined_media_file(&proj_dir, rel_raw) {
                Ok(pair) => pair,
                Err(reason) => return tool_err(&json!({ "error": reason })),
            };
            match run_anti_slideshow_gate(confined.as_path(), &AntiSlideshowConfig::default()) {
                Ok(report) => tool_ok(json!({
                    "action": "anti_slideshow",
                    "ok": true,
                    "project_slug": slug,
                    "rel_path": rel_str,
                    "report": report,
                })),
                Err(vh_media::MediaError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    // The gate probes duration before it runs freezedetect.
                    let path = std::env::var_os("PATH").unwrap_or_else(|| "/bin:/usr/bin".into());
                    for program in ["ffprobe", "ffmpeg"] {
                        if !std::env::split_paths(&path).any(|dir| dir.join(program).is_file()) {
                            return missing_media_program(program);
                        }
                    }
                    tool_err(&json!({ "error": "anti_slideshow_check_failed" }))
                }
                Err(_) => tool_err(&json!({ "error": "anti_slideshow_check_failed" })),
            }
        }
        "submit_critic_verdict" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let Some(status_raw) = args.get("status").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_status" }));
            };
            let Some(status) = CriticStatus::parse(status_raw) else {
                return tool_err(&json!({ "error": "invalid_status" }));
            };
            let sha = args
                .get("artifact_sha256")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<ArtifactHash>().ok());
            let verdict = CriticVerdict {
                reviewer_role: args
                    .get("reviewer_role")
                    .and_then(Value::as_str)
                    .unwrap_or("Lens (Visual Design Critic)")
                    .to_owned(),
                status,
                slop_flags: args
                    .get("slop_flags")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToOwned::to_owned)
                            .collect()
                    }),
                findings: args
                    .get("findings")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToOwned::to_owned)
                            .collect()
                    }),
                contact_sheet_path: args
                    .get("contact_sheet_path")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                evaluated_at: Timestamp::now().to_string(),
            };
            let resp = call_studio(
                state,
                IpcRequest::SubmitCriticVerdict {
                    project_slug: slug,
                    artifact_sha256: sha,
                    verdict,
                },
            );
            if resp.ok {
                let mut payload = resp.payload;
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("action".to_owned(), json!("submit_critic_verdict"));
                    obj.insert("ok".to_owned(), json!(true));
                }
                tool_ok(payload)
            } else {
                let mapped = map_compat_ipc_error(resp.error.as_deref());
                let code = if mapped == "ipc_call_failed" {
                    "submit_critic_verdict_failed"
                } else {
                    mapped
                };
                tool_err(&json!({ "error": code }))
            }
        }
        "laya_decide" => {
            let proposed_raw = args
                .get("proposed_action")
                .and_then(Value::as_str)
                .unwrap_or("route-capability");

            let proposed = match proposed_raw {
                "route-capability" => ProposedAction::RouteCapability,
                "rank-candidates" => ProposedAction::RankCandidates,
                "suggest-rough-cut" => ProposedAction::SuggestRoughCut,
                "score-quality" => ProposedAction::ScoreQuality,
                "classify-prompt" => ProposedAction::ClassifyPrompt,
                "human-accepted" => ProposedAction::HumanAccepted,
                "publish" => ProposedAction::Publish,
                "spend" | "cloud-upload" | "external-message" => ProposedAction::Spend,
                "git-push" => ProposedAction::GitCommitPush,
                "destructive-delete" => ProposedAction::IrreversibleDelete,
                _ => return tool_err(&json!({ "error": "unknown_proposed_action" })),
            };

            // Enforce compile-time & runtime LocalReversibleOnly authority boundary!
            if verify_authority_allowed(DecisionAuthority::LocalReversibleOnly, proposed).is_err() {
                return tool_err(&json!({
                    "error": "authority_refused",
                    "authority": "local-reversible-only",
                    "proposed_action": proposed_raw,
                    "reason": "Zero Standing Authority: explicit human approval via studio_approval is required.",
                }));
            }

            let text = args.get("text").and_then(Value::as_str).unwrap_or("");
            let engine = LayaDecisionEngine::offline_fallback_only();
            let decision = if let Some(choices_arr) = args.get("choices").and_then(Value::as_array) {
                let choices: Vec<&str> = choices_arr.iter().filter_map(Value::as_str).collect();
                if choices.is_empty() {
                    return tool_err(&json!({ "error": "empty_choices" }));
                }
                engine.decide_choice(text, &choices)
            } else {
                let question = args
                    .get("question")
                    .and_then(Value::as_str)
                    .unwrap_or("Does this candidate pass quality standards?");
                engine.decide_yes_no(text, question)
            };

            tool_ok(json!({
                "action": "laya_decide",
                "ok": true,
                "authority": "local-reversible-only",
                "proposed_action": proposed_raw,
                "decision": decision,
            }))
        }
        "huashu_motion_qa" => handle_huashu_motion_gate(args, state),
        "huashu_art_gate" => handle_huashu_art_gate(args, state),
        "huashu_design_lint" => handle_huashu_design_gate(args, state),
        "nuwa_quality_check" => handle_nuwa_gate(args, state),
        "darwin_check" => handle_darwin_gate(args, state),
        _ => tool_err(&json!({ "error": "unsupported_action" })),
    }
}

fn tool_studio_approval(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("list");
    let slug = match parse_slug_field(args, state) {
        Ok(s) => s,
        Err(e) => return e,
    };

    match action {
        "request" => {
            let Some(class_raw) = args.get("action_class").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_action_class" }));
            };
            let Some(action_class) = ActionClass::parse(class_raw) else {
                return tool_err(&json!({ "error": "invalid_action_class" }));
            };
            let Some(target) = args.get("target").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_target" }));
            };

            // MCP2-SEC-009: strictly reject any secret/credential field anywhere in fields or target!
            if let Some(fields_val) = args.get("fields") {
                let mut nodes_visited = 0usize;
                if value_contains_forbidden_secret_field(fields_val, 0, &mut nodes_visited) {
                    return tool_err(&json!({
                        "error": "secret_field_refused",
                        "rule": "MCP2-SEC-009",
                        "reason": "MRTR form mode must never request secrets or credentials.",
                    }));
                }
            }
            if is_forbidden_secret_field(target) {
                return tool_err(&json!({
                    "error": "secret_field_refused",
                    "rule": "MCP2-SEC-009",
                    "reason": "MRTR form mode must never request secrets or credentials.",
                }));
            }

            let project_dir = state.vault.project_dir(&slug);
            if let Some(reason) =
                vh_codefilm::flow_spend_is_off(&project_dir, action_class, &slug, target)
            {
                return tool_err(&json!({ "error": "paid_video_switched_off", "reason": reason }));
            }
            let stated_cost = args.get("cost_ceiling").and_then(Value::as_str);
            if action_class == ActionClass::Spend && stated_cost.is_none() {
                return tool_err(&json!({
                    "error": "missing_cost_ceiling",
                    "reason": vh_ledger::COST_REQUIRED,
                }));
            }
            let cost_ceiling = stated_cost.unwrap_or("$0");
            let blast_radius = args
                .get("blast_radius")
                .and_then(Value::as_str)
                .unwrap_or("project-scoped");
            let rollback_plan = args
                .get("rollback_plan")
                .and_then(Value::as_str)
                .unwrap_or("revert or set private");
            let ttl_seconds = args
                .get("ttl_seconds")
                .and_then(Value::as_i64)
                .unwrap_or(600)
                .clamp(60, 86_400);

            let Ok(mut ledger) = Ledger::open(&state.vault.ledger_path()) else {
                return tool_err(&json!({ "error": "ledger_unavailable" }));
            };
            let action_hash =
                vh_codefilm::approval_action_hash(&project_dir, action_class, &slug, target);
            let apr = match ledger.request_approval(
                &slug,
                action_class,
                action_hash,
                target,
                cost_ceiling,
                blast_radius,
                rollback_plan,
                ttl_seconds,
                &ClientRequestId::generate(),
            ) {
                Ok(apr) => apr,
                Err(LedgerError::PolicyDenied { reason, .. }) => {
                    return tool_err(
                        &json!({ "error": "approval_request_failed", "reason": reason }),
                    );
                }
                Err(_) => return tool_err(&json!({ "error": "approval_request_failed" })),
            };

            // Refresh an open Clipnic window so the person sees the new request.
            crate::notify_approval(state, &slug, &apr.approval_id);

            // H1: never hand the caller a token it could submit itself. A person approves or
            // denies in the Clipnic window; the caller polls with action=list.
            tool_ok(json!({
                "action": "request",
                "ok": true,
                "status": "pending_human",
                "approval_id": apr.approval_id,
                "next_step": "Ask the person to approve or deny this in the Clipnic window \
                    (Final check or Approvals), then check it with action=list.",
                "approval": apr,
            }))
        }
        "submit" | "decide" => {
            let Some(dec_raw) = args.get("decision").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_decision" }));
            };
            let Some(decision) = ApprovalDecision::parse(dec_raw) else {
                return tool_err(&json!({ "error": "invalid_decision" }));
            };
            if decision != ApprovalDecision::Denied {
                return tool_err(&json!({
                    "error": "approval_requires_human_in_clipnic_ui",
                    "reason": vh_ledger::HUMAN_ONLY_APPROVAL,
                }));
            }
            let Some(approval_id) = args.get("approval_id").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_approval_id" }));
            };
            let Ok(mut ledger) = Ledger::open(&state.vault.ledger_path()) else {
                return tool_err(&json!({ "error": "ledger_unavailable" }));
            };
            match ledger.get_approval(approval_id) {
                Ok(Some(apr)) if apr.project_slug == slug => {}
                _ => return tool_err(&json!({ "error": "approval_not_found" })),
            }
            if ledger
                .decide_approval(
                    approval_id,
                    ApprovalDecision::Denied,
                    DecisionChannel::Agent,
                    &ClientRequestId::generate(),
                )
                .is_err()
            {
                return tool_err(&json!({ "error": "decide_approval_failed" }));
            }
            crate::notify_approval(state, &slug, approval_id);
            tool_ok(json!({
                "action": action,
                "ok": true,
                "project_slug": slug,
                "approval_id": approval_id,
                "decision": "denied",
            }))
        }
        "list" => match open_ledger_for_read(&state.vault.ledger_path()) {
            ReadOnlyLedgerOpen::ReadWrite(ledger) | ReadOnlyLedgerOpen::ReadOnly(ledger) => {
                match ledger.list_approvals(&slug) {
                    Ok(approvals) => tool_ok(json!({
                        "action": "list",
                        "ok": true,
                        "project_slug": slug,
                        "count": approvals.len(),
                        "approvals": approvals,
                    })),
                    Err(_) => tool_err(&json!({ "error": "list_approvals_failed" })),
                }
            }
            ReadOnlyLedgerOpen::MissingOnReadOnlyVault => tool_ok(json!({
                "action": "list",
                "ok": true,
                "project_slug": slug,
                "count": 0,
                "approvals": [],
            })),
            ReadOnlyLedgerOpen::Unavailable => tool_err(&json!({ "error": "ledger_unavailable" })),
        },
        _ => tool_err(&json!({ "error": "unsupported_action" })),
    }
}

fn tool_studio_task(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("list");

    match action {
        "get" => {
            let Some(task_id) = args.get("task_id").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_task_id" }));
            };
            let ledger = match open_ledger_for_read(&state.vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(l) | ReadOnlyLedgerOpen::ReadOnly(l) => l,
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault => {
                    return tool_err(&json!({ "error": "task_not_found" }));
                }
                ReadOnlyLedgerOpen::Unavailable => {
                    return tool_err(&json!({ "error": "ledger_unavailable" }));
                }
            };
            match ledger.get_task(task_id) {
                Ok(Some(task)) => tool_ok(json!({
                    "action": "get",
                    "ok": true,
                    "task": task,
                })),
                Ok(None) => tool_err(&json!({ "error": "task_not_found" })),
                Err(_) => tool_err(&json!({ "error": "task_get_failed" })),
            }
        }
        "list" => {
            let workspace = args.get("workspace_slug").and_then(Value::as_str);
            let status = args
                .get("status")
                .and_then(Value::as_str)
                .and_then(TaskStatus::parse);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(50);
            match open_ledger_for_read(&state.vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(ledger) | ReadOnlyLedgerOpen::ReadOnly(ledger) => {
                    match ledger.list_tasks(workspace, status, limit) {
                        Ok(tasks) => tool_ok(json!({
                            "action": "list",
                            "ok": true,
                            "count": tasks.len(),
                            "tasks": tasks,
                        })),
                        Err(_) => tool_err(&json!({ "error": "task_list_failed" })),
                    }
                }
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault => tool_ok(json!({
                    "action": "list",
                    "ok": true,
                    "count": 0,
                    "tasks": [],
                })),
                ReadOnlyLedgerOpen::Unavailable => {
                    tool_err(&json!({ "error": "ledger_unavailable" }))
                }
            }
        }
        "cancel" => {
            let Some(task_id) = args.get("task_id").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_task_id" }));
            };
            let reason = args.get("reason").and_then(Value::as_str);
            let Ok(mut ledger) = Ledger::open(&state.vault.ledger_path()) else {
                return tool_err(&json!({ "error": "ledger_unavailable" }));
            };
            match ledger.cancel_task(task_id, reason) {
                Ok(task) => {
                    notify_task(state, &task);
                    tool_ok(json!({
                        "action": action,
                        "ok": true,
                        "task": task,
                    }))
                }
                Err(vh_ledger::LedgerError::TaskNotFound(_)) => {
                    tool_err(&json!({ "error": "task_not_found" }))
                }
                Err(_) => tool_err(&json!({ "error": "task_cancel_failed" })),
            }
        }
        "resume" => {
            let Some(task_id) = args.get("task_id").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_task_id" }));
            };
            let next_step = args
                .get("next_step")
                .and_then(Value::as_str)
                .unwrap_or("resumed");
            let Ok(mut ledger) = Ledger::open(&state.vault.ledger_path()) else {
                return tool_err(&json!({ "error": "ledger_unavailable" }));
            };
            match ledger.resume_task(task_id, next_step) {
                Ok(task) => {
                    notify_task(state, &task);
                    tool_ok(json!({
                        "action": action,
                        "ok": true,
                        "task": task,
                    }))
                }
                Err(vh_ledger::LedgerError::TaskNotFound(_)) => {
                    tool_err(&json!({ "error": "task_not_found" }))
                }
                Err(_) => tool_err(&json!({ "error": "task_resume_failed" })),
            }
        }
        "wait" => {
            let Some(task_id) = args.get("task_id").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_task_id" }));
            };
            let ledger = match open_ledger_for_read(&state.vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(l) | ReadOnlyLedgerOpen::ReadOnly(l) => l,
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault => {
                    return tool_err(&json!({ "error": "task_not_found" }));
                }
                ReadOnlyLedgerOpen::Unavailable => {
                    return tool_err(&json!({ "error": "ledger_unavailable" }));
                }
            };
            let until = args.get("until").and_then(Value::as_str).unwrap_or("done");
            let requested_s = args.get("timeout_s").and_then(Value::as_u64).unwrap_or(5);
            let (clamped_s, provider_cap_s) = clamp_wait_timeout_s(requested_s);
            let max_wait_ms = args.get("timeout_ms").and_then(Value::as_u64).map_or_else(
                || clamped_s.saturating_mul(1_000),
                |ms| ms.min(provider_cap_s.saturating_mul(1_000)),
            );

            let effective_timeout_s = if max_wait_ms.is_multiple_of(1_000) {
                json!(max_wait_ms / 1_000)
            } else {
                json!(Duration::from_millis(max_wait_ms).as_secs_f64())
            };
            let mut last_seq = state.bus.as_ref().map(StudioEventBus::current_seq);
            let Ok(Some(initial)) = ledger.get_task(task_id) else {
                return tool_err(&json!({ "error": "task_not_found" }));
            };

            let start_step = initial.current_step.clone();
            let start_updated = initial.updated_ms;
            let mut latest = initial;
            let mut woke_early = latest.status.is_terminal();

            if !woke_early && max_wait_ms > 0 {
                let deadline = Instant::now() + Duration::from_millis(max_wait_ms);
                while Instant::now() < deadline {
                    let rem = deadline.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        break;
                    }
                    let slice = rem.min(Duration::from_millis(25));
                    if let Some(ref bus) = state.bus {
                        let since = last_seq.unwrap_or_else(|| bus.current_seq());
                        let (next_seq, _) = bus.wait_for_change(since, slice);
                        last_seq = Some(next_seq);
                    } else {
                        std::thread::sleep(slice);
                    }
                    if let Ok(Some(cur)) = ledger.get_task(task_id) {
                        latest = cur;
                        let done = match until {
                            "step" | "milestone" => {
                                latest.status.is_terminal()
                                    || latest.current_step != start_step
                                    || latest.updated_ms != start_updated
                            }
                            _ => latest.status.is_terminal(),
                        };
                        if done {
                            woke_early = true;
                            break;
                        }
                    }
                }
            }

            tool_ok(json!({
                "action": "wait",
                "ok": true,
                "until": until,
                "woke_early": woke_early,
                "effective_timeout_s": effective_timeout_s,
                "provider_cap_s": provider_cap_s,
                "step_troubles": latest.step_troubles,
                "task": latest,
            }))
        }
        _ => tool_err(&json!({ "error": "unsupported_action" })),
    }
}

fn tool_studio_chat(args: &Map<String, Value>, state: &McpServerState) -> Value {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("list_conversations");

    match action {
        "list_conversations" => match open_ledger_for_read(&state.vault.ledger_path()) {
            ReadOnlyLedgerOpen::ReadWrite(ledger) | ReadOnlyLedgerOpen::ReadOnly(ledger) => {
                match ledger.list_conversations() {
                    Ok(convs) => tool_ok(json!({
                        "action": "list_conversations",
                        "ok": true,
                        "count": convs.len(),
                        "conversations": convs,
                    })),
                    Err(_) => tool_err(&json!({ "error": "list_conversations_failed" })),
                }
            }
            ReadOnlyLedgerOpen::MissingOnReadOnlyVault => tool_ok(json!({
                "action": "list_conversations",
                "ok": true,
                "count": 0,
                "conversations": [],
            })),
            ReadOnlyLedgerOpen::Unavailable => tool_err(&json!({ "error": "ledger_unavailable" })),
        },
        "read_history" => {
            let Some(cid_raw) = args.get("conversation_id").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_conversation_id" }));
            };
            let Ok(cid) = ConversationId::parse(cid_raw) else {
                return tool_err(&json!({ "error": "invalid_conversation_id" }));
            };
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(50);
            match open_ledger_for_read(&state.vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(ledger) | ReadOnlyLedgerOpen::ReadOnly(ledger) => {
                    match ledger.list_messages(&cid) {
                        Ok(mut msgs) => {
                            if msgs.len() > limit {
                                let start = msgs.len() - limit;
                                msgs = msgs.split_off(start);
                            }
                            tool_ok(json!({
                                "action": "read_history",
                                "ok": true,
                                "conversation_id": cid,
                                "count": msgs.len(),
                                "messages": msgs,
                            }))
                        }
                        Err(_) => tool_err(&json!({ "error": "read_history_failed" })),
                    }
                }
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault => tool_ok(json!({
                    "action": "read_history",
                    "ok": true,
                    "conversation_id": cid,
                    "count": 0,
                    "messages": [],
                })),
                ReadOnlyLedgerOpen::Unavailable => {
                    tool_err(&json!({ "error": "ledger_unavailable" }))
                }
            }
        }
        "ask_user" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let Some(question) = args.get("question").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_question" }));
            };
            let options: Vec<String> = args
                .get("options")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                });
            let resp = call_studio(
                state,
                IpcRequest::HubAsk {
                    project_slug: slug,
                    question: question.to_owned(),
                    options,
                },
            );
            if resp.ok {
                tool_ok(json!({
                    "action": "ask_user",
                    "ok": true,
                    "question": resp.payload["question"],
                }))
            } else {
                tool_err(&json!({ "error": "ask_user_failed" }))
            }
        }
        "wait_answer" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let ledger = match open_ledger_for_read(&state.vault.ledger_path()) {
                ReadOnlyLedgerOpen::ReadWrite(l) | ReadOnlyLedgerOpen::ReadOnly(l) => Some(l),
                ReadOnlyLedgerOpen::MissingOnReadOnlyVault => None,
                ReadOnlyLedgerOpen::Unavailable => {
                    return tool_err(&json!({ "error": "ledger_unavailable" }));
                }
            };
            let qid_filter = args.get("question_id").and_then(Value::as_str);
            let cap_ms = caller_provider_wait_cap_s().saturating_mul(1_000);
            let wait_ms = args
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(500)
                .min(cap_ms);

            let deadline = Instant::now() + Duration::from_millis(wait_ms);
            let mut matched_answered = None;
            loop {
                if let Some(ref l) = ledger
                    && let Ok(qs) = l.list_questions(&slug)
                {
                    let found = qs.into_iter().find(|q| {
                        let id_match = qid_filter.is_none_or(|id| q.question_id == id);
                        id_match && q.status == "answered"
                    });
                    if found.is_some() {
                        matched_answered = found;
                        break;
                    }
                }
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let slice = deadline
                    .saturating_duration_since(now)
                    .min(Duration::from_millis(25));
                if let Some(ref bus) = state.bus {
                    let seq = bus.current_seq();
                    let _ = bus.wait_for_change(seq, slice);
                } else {
                    std::thread::sleep(slice);
                }
            }
            let questions = ledger
                .as_ref()
                .and_then(|l| l.list_questions(&slug).ok())
                .unwrap_or_default();
            tool_ok(json!({
                "action": "wait_answer",
                "ok": true,
                "project_slug": slug,
                "answered": matched_answered.is_some(),
                "question": matched_answered,
                "questions": questions,
            }))
        }
        "post_message" => {
            let Some(body) = args.get("body").and_then(Value::as_str) else {
                return tool_err(&json!({ "error": "missing_body" }));
            };
            let project_slug = match args.get("project_slug") {
                Some(raw) => match raw.as_str().and_then(|s| ProjectSlug::parse(s).ok()) {
                    Some(slug) => Some(slug),
                    None => return tool_err(&json!({ "error": "invalid_project_slug" })),
                },
                None => None,
            };
            let Ok(mut ledger) = Ledger::open(&state.vault.ledger_path()) else {
                return tool_err(&json!({ "error": "ledger_unavailable" }));
            };
            let role = args
                .get("role")
                .and_then(Value::as_str)
                .and_then(MessageRole::parse)
                .unwrap_or(MessageRole::Assistant);
            let agent_id = args.get("agent_id").and_then(Value::as_str).map(AgentId::new);

            let conv_id = if let Some(cid_raw) = args.get("conversation_id").and_then(Value::as_str)
            {
                let Ok(cid) = ConversationId::parse(cid_raw) else {
                    return tool_err(&json!({ "error": "invalid_conversation_id" }));
                };
                cid
            } else {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Studio Chat")
                    .to_owned();
                let Ok(conv) = ledger.create_conversation(NewConversationParams {
                    title,
                    project_slug,
                    lead_agent_id: agent_id.clone().unwrap_or_else(|| AgentId::new("nova")),
                    participants: Vec::new(),
                    engine: EngineKind::Agy,
                    model: None,
                    reasoning_effort: ReasoningEffort::High,
                    execution_mode: ExecutionMode::Auto,
                    parent_conversation_id: None,
                }) else {
                    return tool_err(&json!({ "error": "create_conversation_failed" }));
                };
                conv.id
            };

            match ledger.append_message(NewMessageParams {
                conversation_id: conv_id.clone(),
                role,
                agent_id,
                body: body.to_owned(),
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
            }) {
                Ok(msg) => tool_ok(json!({
                    "action": "post_message",
                    "ok": true,
                    "conversation_id": conv_id,
                    "message": msg,
                })),
                Err(_) => tool_err(&json!({ "error": "post_message_failed" })),
            }
        }
        _ => tool_err(&json!({ "error": "unsupported_action" })),
    }
}

fn dispatch_compat_alias(
    name: &str,
    arguments: &Value,
    state: &McpServerState,
) -> Result<Option<Value>, ToolRpcError> {
    let Some(args) = arguments.as_object() else {
        return Err(ToolRpcError::invalid_params(json!({ "field": "arguments" })));
    };

    let ipc_req = match name {
        "hub_status" => Some(IpcRequest::HubStatus),
        "hub_plan" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return Ok(Some(e)),
            };
            let Some(scenes_val) = args.get("scenes").cloned() else {
                return Err(ToolRpcError::invalid_params(json!({ "missingField": "scenes" })));
            };
            let Ok(scenes) = serde_json::from_value(scenes_val) else {
                return Err(ToolRpcError::invalid_params(json!({ "field": "scenes" })));
            };
            Some(IpcRequest::HubPlan {
                project_slug: slug,
                scenes,
            })
        }
        "hub_live" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return Ok(Some(e)),
            };
            let Some(preview_path) = args.get("preview_path").and_then(Value::as_str) else {
                return Err(ToolRpcError::invalid_params(
                    json!({ "missingField": "preview_path" }),
                ));
            };
            let sha = args
                .get("artifact_sha256")
                .and_then(Value::as_str)
                .and_then(|s| s.parse().ok());
            Some(IpcRequest::HubLive {
                project_slug: slug,
                preview_path: preview_path.to_owned(),
                artifact_sha256: sha,
            })
        }
        "hub_ask" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return Ok(Some(e)),
            };
            let Some(question) = args.get("question").and_then(Value::as_str) else {
                return Err(ToolRpcError::invalid_params(
                    json!({ "missingField": "question" }),
                ));
            };
            let options = args
                .get("options")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                });
            Some(IpcRequest::HubAsk {
                project_slug: slug,
                question: question.to_owned(),
                options,
            })
        }
        "hub_wait" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return Ok(Some(e)),
            };
            let cap_ms = caller_provider_wait_cap_s().saturating_mul(1_000);
            let timeout_ms = args
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(5_000)
                .min(cap_ms);
            Some(IpcRequest::HubWait {
                project_slug: slug,
                timeout_ms,
            })
        }
        "studio_submit_critic_verdict" => {
            let mut mapped = args.clone();
            mapped.insert("action".to_owned(), json!("submit_critic_verdict"));
            return Ok(Some(tool_studio_quality_gate(&mapped, state)));
        }
        "studio_record_render_preview" => {
            let slug = match parse_slug_field(args, state) {
                Ok(s) => s,
                Err(e) => return Ok(Some(e)),
            };
            let Some(engine_raw) = args.get("engine_kind").and_then(Value::as_str) else {
                return Err(ToolRpcError::invalid_params(
                    json!({ "missingField": "engine_kind" }),
                ));
            };
            let Some(engine_kind) = VideoEngineKind::parse(engine_raw) else {
                return Err(ToolRpcError::invalid_params(json!({ "field": "engine_kind" })));
            };
            let Some(cs_path) = args.get("contact_sheet_path").and_then(Value::as_str) else {
                return Err(ToolRpcError::invalid_params(
                    json!({ "missingField": "contact_sheet_path" }),
                ));
            };
            let preview_path = args
                .get("preview_path")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let sha = args
                .get("artifact_sha256")
                .and_then(Value::as_str)
                .and_then(|s| s.parse().ok());
            Some(IpcRequest::RecordRenderPreview {
                project_slug: slug,
                engine_kind,
                contact_sheet_path: cs_path.to_owned(),
                preview_path,
                artifact_sha256: sha,
            })
        }
        "studio_query_vault" => {
            let Some(query) = args.get("query").and_then(Value::as_str) else {
                return Err(ToolRpcError::invalid_params(json!({ "missingField": "query" })));
            };
            let mut mapped = Map::new();
            mapped.insert("mode".to_owned(), json!("search"));
            mapped.insert("query".to_owned(), json!(query));
            if let Some(scope) = args.get("scope").and_then(Value::as_str) {
                mapped.insert("scope".to_owned(), json!(scope));
            }
            mapped.insert("include_untrusted".to_owned(), json!(false));
            return Ok(Some(tool_studio_brain_query(&mapped, state)));
        }
        "studio_design_catalog" => {
            let mut mapped = args.clone();
            mapped.insert("mode".to_owned(), json!("design_catalog"));
            return Ok(Some(tool_studio_brain_query(&mapped, state)));
        }
        "studio_design_board" => {
            let mut mapped = args.clone();
            mapped.insert("mode".to_owned(), json!("design_board"));
            return Ok(Some(tool_studio_brain_query(&mapped, state)));
        }
        "studio_timeline_get" => {
            let mut mapped = args.clone();
            mapped.insert("action".to_owned(), json!("get"));
            return Ok(Some(tool_studio_timeline(&mapped, state)));
        }
        "studio_timeline_apply_ops" => {
            let mut mapped = args.clone();
            mapped.insert("action".to_owned(), json!("apply_ops"));
            return Ok(Some(tool_studio_timeline(&mapped, state)));
        }
        "studio_timeline_undo" => {
            let mut mapped = args.clone();
            mapped.insert("action".to_owned(), json!("undo"));
            return Ok(Some(tool_studio_timeline(&mapped, state)));
        }
        "hybrid_director" => {
            let compat_schema = hybrid_director_compat_input_schema();
            validate_tool_args(&compat_schema, arguments)?;
            let sub = args
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("optics_presets");
            let mut mapped = args.clone();
            mapped.insert("subcommand".to_owned(), json!(sub));
            mapped.insert("action".to_owned(), json!("hybrid_director"));
            return Ok(Some(handle_hybrid_director_media(&mapped, state)));
        }
        _ => return Ok(None),
    };

    if let Some(req) = ipc_req {
        let resp = if state.sock_path.exists() {
            call_or_fallback(&state.sock_path, &state.vault, req)
        } else {
            handle_request_with_bus(&state.vault, req, state.bus.as_ref())
        };
        if resp.ok {
            let mut payload = resp.payload;
            if name == "hub_status"
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert("vault".to_owned(), json!("studio-vault"));
            }
            return Ok(Some(tool_ok(payload)));
        }
        return Ok(Some(tool_err(&json!({
            "error": map_compat_ipc_error(resp.error.as_deref()),
        }))));
    }

    Ok(None)
}

fn map_compat_ipc_error(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim) {
        Some("path_escapes_project") => "path_escapes_project",
        Some("path_traversal_refused") => "path_traversal_refused",
        Some("symlink_refused") => "symlink_refused",
        Some("untrusted_url_refused") => "untrusted_url_refused",
        Some("asset_path_invalid") => "asset_path_invalid",
        Some("project_dir_invalid") => "project_dir_invalid",
        Some("invalid_scope") => "invalid_scope",
        Some("missing_query") => "missing_query",
        Some("vault_root_invalid") => "vault_root_invalid",
        Some("ledger unavailable" | "ledger_unavailable") => "ledger_unavailable",
        Some("unsupported ipc method") => "unsupported_ipc_method",
        _ => "ipc_call_failed",
    }
}

// Recorded footage: transcribe a recording and apply its rough cuts to V1. Shared by the
// `clipnic transcript transcribe` / `clipnic timeline apply-cuts` commands and the MCP actions
// `studio_media_tool.transcribe` / `studio_timeline.apply_cuts`, so both behave the same.

/// Rough-cut reasons `apply_cuts` uses when none are named.
pub const DEFAULT_CUT_REASONS: [RoughCutReason; 3] = [
    RoughCutReason::LongSilence,
    RoughCutReason::FillerWord,
    RoughCutReason::RepeatedTake,
];

/// Parses reason names such as `long-silence,filler-word`. An empty list means the defaults.
pub fn parse_cut_reasons(raw: &[&str]) -> Result<Vec<RoughCutReason>, String> {
    let mut out = Vec::new();
    for part in raw.iter().flat_map(|r| r.split(',')) {
        if part.trim().is_empty() {
            continue;
        }
        let reason = RoughCutReason::parse(part).ok_or_else(|| {
            format!("unknown cut reason '{}' (use long-silence, filler-word, repeated-take)", part.trim())
        })?;
        if !out.contains(&reason) {
            out.push(reason);
        }
    }
    if out.is_empty() {
        out.extend(DEFAULT_CUT_REASONS);
    }
    Ok(out)
}

/// Parses `--punch-in`: one scale `S` (kept spans alternate 1.0 and S) or a pair `A-B`
/// (alternate A and B). Each value must be within 1.0..=1.5.
pub fn parse_punch_in(raw: &str) -> Result<(f32, f32), String> {
    let parse_one = |v: &str| -> Result<f32, String> {
        let val: f32 = v
            .trim()
            .parse()
            .map_err(|_| format!("punch-in '{raw}' is not a number or A-B pair"))?;
        if !(1.0..=1.5).contains(&val) {
            return Err(format!("punch-in scale {val} is outside 1.0..=1.5"));
        }
        Ok(val)
    };
    match raw.trim().split_once('-') {
        Some((a, b)) => Ok((parse_one(a)?, parse_one(b)?)),
        None => Ok((1.0, parse_one(raw)?)),
    }
}

/// The transcript the other transcript commands read: `work/transcript.words.json` first, then
/// `work/words.json`, then the first `*.words.json` in `work/`, `deliverables/` or `inputs/`.
pub fn find_transcript_words(proj_dir: &Path) -> Option<PathBuf> {
    for cand in [
        proj_dir.join("work").join("transcript.words.json"),
        proj_dir.join("work").join("words.json"),
    ] {
        if cand.is_file() {
            return Some(cand);
        }
    }
    for sub in ["work", "deliverables", "inputs"] {
        let Ok(rd) = std::fs::read_dir(proj_dir.join(sub)) else {
            continue;
        };
        let mut found: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with(".words.json"))
            })
            .collect();
        found.sort();
        if let Some(first) = found.into_iter().next() {
            return Some(first);
        }
    }
    None
}

/// Reads a words file (`WordStamp` array or the Parakeet script format), applies the known
/// mishear fixes, and fails on an empty transcript.
pub fn load_transcript_words(path: &Path) -> Result<Vec<WordStamp>, String> {
    let raw = vh_transcript::read_transcript_text(path)
        .map_err(|e| format!("cannot read transcript {}: {e}", path.display()))?;
    let mut words =
        parse_parakeet_words(&raw).map_err(|e| format!("transcript {}: {e}", path.display()))?;
    apply_mishear_dictionary(&mut words);
    Ok(words)
}

fn rel_to(proj_dir: &Path, path: &Path) -> String {
    path.strip_prefix(proj_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn media_duration_ms(path: &Path) -> Option<u64> {
    vh_media::probe_duration_ms(path).ok().filter(|ms| *ms > 0)
}

/// Transcribes `media` with Parakeet and writes `work/transcript.words.json` plus captions
/// (`.srt`, `.ass`, `.vtt`, `.remotion.json`) into the project. Fails on an empty transcript.
pub fn transcribe_into_project(proj_dir: &Path, media: &Path) -> Result<Value, String> {
    if !media.is_file() {
        return Err(format!("recording not found: {}", media.display()));
    }
    let doc = transcribe_with_parakeet(media).map_err(|e| e.to_string())?;
    save_transcription(proj_dir, media, &doc)
}

fn save_transcription(
    proj_dir: &Path,
    media: &Path,
    doc: &vh_transcript::TranscriptDoc,
) -> Result<Value, String> {
    let written = write_transcript_files(&proj_dir.join("work"), doc).map_err(|e| e.to_string())?;
    let last_end_ms = doc
        .words
        .iter()
        .map(|w| (w.end_sec.max(0.0) * 1000.0).round() as u64)
        .max()
        .unwrap_or(0);
    let media_ms = media_duration_ms(media);
    let mut warnings = Vec::new();
    if let Some(dur) = media_ms
        && last_end_ms > dur + 250
    {
        warnings.push(format!(
            "last word ends at {last_end_ms} ms, after the media ends at {dur} ms"
        ));
    }
    Ok(json!({
        "ok": true,
        "words_json": rel_to(proj_dir, &written[0]),
        "files": written.iter().map(|p| rel_to(proj_dir, p)).collect::<Vec<_>>(),
        "word_count": doc.words.len(),
        "cue_count": doc.cues.len(),
        "applied_fixes": doc.applied_fixes,
        "first_word_ms": doc.words.first().map(|w| (w.start_sec.max(0.0) * 1000.0).round() as u64),
        "last_word_end_ms": last_end_ms,
        "media_duration_ms": media_ms,
        "warnings": warnings,
    }))
}

/// What `apply_transcript_cuts` should do.
#[derive(Debug, Clone)]
pub struct ApplyCutsRequest<'a> {
    /// The recording. `None` means the single file V1 uses. When V1 does not use it yet, it is
    /// added as a clip in the same undo step.
    pub input: Option<&'a Path>,
    pub reasons: &'a [RoughCutReason],
    pub punch_in: Option<(f32, f32)>,
    pub dry_run: bool,
    pub actor: &'a str,
}

fn transcript_captions(
    words: &[WordStamp],
    plan: &vh_timeline::SourceCutReport,
) -> Vec<CaptionClip> {
    captions_through_cut(words, |s, e| plan.map_source_range(s, e))
        .into_iter()
        .map(|cue| CaptionClip {
            cue_id: format!("cue-{:04}", cue.index),
            start_ms: (cue.start_sec * 1000.0).round() as u64,
            end_ms: (cue.end_sec * 1000.0).round() as u64,
            text: cue.lines.join("\n"),
        })
        .collect()
}

/// A custom cue may contain corrections or translations. Only delete tokens we can
/// place exactly, and refuse the entire edit before committing if a match is unsafe.
fn cut_edited_captions(
    words: &[WordStamp],
    before: &vh_timeline::SourceCutReport,
    after: &vh_timeline::SourceCutReport,
    old: &[CaptionClip],
    moved: &mut Vec<CaptionClip>,
) -> Result<(), String> {
    let timed: Vec<_> = words
        .iter()
        .filter_map(|word| {
            let start = (word.start_sec * 1000.0).round() as u64;
            let end = (word.end_sec * 1000.0).round() as u64;
            let (s, e) = before.map_source_range(start, end)?;
            Some((
                s.midpoint(e),
                word.word.trim(),
                after.map_source_range(start, end).is_none(),
            ))
        })
        .collect();
    for cue in old {
        let current = moved.iter_mut().find(|c| c.cue_id == cue.cue_id);
        let in_cue: Vec<_> = timed
            .iter()
            .filter(|(mid, _, _)| (cue.start_ms..cue.end_ms).contains(mid))
            .collect();
        let mut tokens: Vec<_> = cue.text.split_whitespace().collect();
        let mut changed = false;
        for (i, &&(_, word, cut)) in in_cue.iter().enumerate() {
            if !cut {
                continue;
            }
            if tokens.len() != in_cue.len() || tokens[i] != word {
                return Err(format!(
                    "Caption {}: could not match cut word '{word}' in '{}'. Review the cue before cutting. No changes saved.",
                    cue.cue_id, cue.text
                ));
            }
            tokens[i] = "";
            changed = true;
        }
        if changed && let Some(current) = current {
            // Keep intentional line breaks when removing matched words.
            let mut remaining = tokens.into_iter();
            current.text = cue
                .text
                .lines()
                .map(|line| {
                    remaining
                        .by_ref()
                        .take(line.split_whitespace().count())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            continue;
        }
        if current.is_none() && tokens.iter().any(|s| !s.is_empty()) {
            return Err(format!(
                "Cut would discard unmatched caption {}: '{}'. No changes saved.",
                cue.cue_id, cue.text
            ));
        }
    }
    moved.retain(|c| !c.text.is_empty());
    Ok(())
}

/// Detects rough-cut candidates in `words` and cuts them out of the recording's V1 clips as one
/// undo step in `hist` (unless `dry_run` or nothing changes). The recording file is untouched.
/// Rebuild generated captions from surviving words. Preserve corrections in edited cues.
/// Returns the report and whether `hist` changed (the caller saves and notifies).
pub fn apply_transcript_cuts(
    proj_dir: &Path,
    hist: &mut TimelineHistory,
    words: &[WordStamp],
    words_source: &Path,
    req: &ApplyCutsRequest<'_>,
) -> Result<(Value, bool), String> {
    if words.is_empty() {
        return Err("transcript has no words: run transcribe first".to_owned());
    }
    let mut timeline = hist.current.timeline.clone();
    let mut added_clip = false;
    let found = timeline
        .find_v1_asset(proj_dir, req.input)
        .map_err(|e| e.to_string())?;
    let asset = if let Some(found) = found {
        found
    } else {
        let input = req.input.ok_or("no recording to cut")?;
        let abs = if input.is_absolute() {
            input.to_path_buf()
        } else {
            proj_dir.join(input)
        };
        let dur = media_duration_ms(&abs)
            .ok_or_else(|| format!("cannot read the duration of {}", input.display()))?;
        let label = input
            .file_stem()
            .map_or_else(|| "recording".to_owned(), |s| s.to_string_lossy().into_owned());
        timeline
            .video_clips
            .push(VideoTrackClip::new(input.to_path_buf(), label, dur));
        added_clip = true;
        input.to_path_buf()
    };
    let asset_abs = if asset.is_absolute() {
        asset.clone()
    } else {
        proj_dir.join(&asset)
    };

    let candidates = detect_rough_cut_candidates(words, &RoughCutConfig::default());
    let used: Vec<_> = candidates
        .iter()
        .filter(|c| req.reasons.contains(&c.reason))
        .collect();
    let mut by_reason = Map::new();
    for cand in &used {
        let key = serde_json::to_value(cand.reason)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let count = by_reason.get(&key).and_then(Value::as_u64).unwrap_or(0);
        by_reason.insert(key, json!(count + 1));
    }
    let cuts: Vec<(u64, u64)> = used.iter().map(|c| (c.start_ms, c.end_ms)).collect();

    let mut warnings = Vec::new();
    let words_end_ms = words
        .iter()
        .map(|w| (w.end_sec.max(0.0) * 1000.0).round() as u64)
        .max()
        .unwrap_or(0);
    let media_ms = media_duration_ms(&asset_abs);
    if let Some(dur) = media_ms
        && words_end_ms > dur + 250
    {
        warnings.push(format!(
            "transcript runs to {words_end_ms} ms but the media ends at {dur} ms; cuts past the end were ignored"
        ));
    }

    let opts = SourceCutOptions {
        punch_in: req.punch_in,
        ..SourceCutOptions::default()
    };
    let (mut next, report) = timeline
        .plan_source_cuts(&asset, &cuts, &opts)
        .map_err(|e| e.to_string())?;
    let mut captions_dropped = report.captions_dropped;
    let captions_source = if report.removed_recording_ms == 0 {
        if timeline.captions.is_empty() {
            "none"
        } else {
            "moved-with-cut"
        }
    } else {
        let before = timeline
            .plan_source_cuts(&asset, &[], &SourceCutOptions::default())
            .map_err(|e| e.to_string())?
            .1;
        if timeline.captions.is_empty() || timeline.captions == transcript_captions(words, &before)
        {
            next.captions = transcript_captions(words, &report);
            "rebuilt-from-transcript"
        } else {
            cut_edited_captions(
                words,
                &before,
                &report,
                &timeline.captions,
                &mut next.captions,
            )?;
            captions_dropped = timeline.captions.len() - next.captions.len();
            "moved-with-cut"
        }
    };
    if timeline.is_track_locked("C1") && next.captions != timeline.captions {
        return Err("track C1 (captions) is locked: unlock C1 and run again".to_owned());
    }

    let changed = report.changes_timeline() || added_clip;
    let mut revision = hist.current.revision;
    if changed && !req.dry_run {
        let summary = format!(
            "Apply {} rough cuts ({:.1}s of recording removed)",
            report.cuts,
            report.removed_recording_ms as f64 / 1000.0
        );
        revision = hist.commit_timeline(req.actor, &summary, next.clone());
    }
    let value = json!({
        "ok": true,
        "dry_run": req.dry_run,
        "changed": changed && !req.dry_run,
        "revision": revision,
        "asset_path": asset,
        "added_clip": added_clip,
        "words_source": rel_to(proj_dir, words_source),
        "reasons": req.reasons,
        "candidates_found": candidates.len(),
        "candidates_used": used.len(),
        "by_reason": by_reason,
        "cuts": report.cuts,
        "joins": report.joins,
        "removed_recording_ms": report.removed_recording_ms,
        "removed_timeline_ms": report.removed_timeline_ms,
        "removed_recording_sec": (report.removed_recording_ms as f64 / 10.0).round() / 100.0,
        "removed_timeline_sec": (report.removed_timeline_ms as f64 / 10.0).round() / 100.0,
        "rescaled_clips": report.rescaled_clips,
        "before_ms": report.before_ms,
        "after_ms": report.after_ms,
        "short_spans_removed": report.short_spans_removed,
        "punch_in": req.punch_in.map(|(a, b)| {
            let round2 = |v: f32| (f64::from(v) * 100.0).round() / 100.0;
            json!([round2(a), round2(b)])
        }),
        "join_audio": "20 ms crossfade at each hard cut (applied by the renderer)",
        "captions": {
            "count": next.captions.len(),
            "source": captions_source,
            "dropped": captions_dropped,
        },
        "markers": next.markers.len(),
        "overlays_dropped": report.overlays_dropped,
        "media_duration_ms": media_ms,
        "removed_ranges_ms": report.removed_ranges_ms,
        "kept_spans": report.kept.len(),
        "warnings": warnings,
    });
    Ok((value, changed && !req.dry_run))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_string_scrubs_other_users_and_home_aliases_even_when_home_is_set() {
        let home_env = std::env::var("HOME").unwrap_or_default();
        assert!(
            !home_env.is_empty(),
            "test expects HOME to be set to verify unconditional generic home scrubbing"
        );
        let vault_root = Path::new("/tmp/clipnic-mcp-unit-vault");
        let raw = format!(
            "Paths: /home/alice/x and /var/home/alice/x and /Users/alice/x and {home_env}/mine and /home/ /Users/bob/proj"
        );
        let scrubbed = sanitize_string_no_host_paths(&raw, vault_root);
        assert!(
            !scrubbed.contains("/home/alice"),
            "failed to scrub /home/alice: {scrubbed}"
        );
        assert!(
            !scrubbed.contains("/var/home/alice"),
            "failed to scrub /var/home/alice: {scrubbed}"
        );
        assert!(
            !scrubbed.contains("/Users/alice"),
            "failed to scrub /Users/alice: {scrubbed}"
        );
        assert!(
            !scrubbed.contains("/Users/bob"),
            "failed to scrub /Users/bob: {scrubbed}"
        );
        assert!(
            !scrubbed.contains(&home_env),
            "failed to scrub active HOME: {scrubbed}"
        );
        assert!(scrubbed.contains("~/x"), "expected tilde-normalized path: {scrubbed}");
        assert!(scrubbed.contains("~/mine"), "expected active HOME normalized: {scrubbed}");
        assert!(scrubbed.contains("~/proj"), "expected bob path normalized: {scrubbed}");
    }

    #[test]
    fn push_home_alias_variants_derives_bidirectional_siblings() {
        let mut a = Vec::new();
        push_home_alias_variants(&mut a, "/var/home/editor/vault");
        assert!(a.contains(&"/var/home/editor/vault".to_owned()));
        assert!(a.contains(&"/home/editor/vault".to_owned()));

        let mut b = Vec::new();
        push_home_alias_variants(&mut b, "/home/editor/vault");
        assert!(b.contains(&"/home/editor/vault".to_owned()));
        assert!(b.contains(&"/var/home/editor/vault".to_owned()));
    }

    #[test]
    fn repeated_take_after_silence_removes_only_first_take() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut tl = vh_timeline::ProjectTimeline::default();
        tl.video_clips
            .push(VideoTrackClip::new("rec.mp4".into(), "rec".into(), 6000));
        let words = parse_parakeet_words(
            r#"{"words":[{"w":"Intro.","s":0.0,"e":0.4},{"w":"Today","s":0.6,"e":0.85},
            {"w":"we","s":0.88,"e":1.0},{"w":"are","s":1.02,"e":1.18},
            {"w":"Today","s":1.7,"e":1.95},{"w":"we","s":1.98,"e":2.1},
            {"w":"are","s":2.12,"e":2.28},{"w":"shipping","s":2.3,"e":2.65},
            {"w":"it.","s":2.68,"e":2.9},{"w":"Bye.","s":5.0,"e":5.4}]}"#,
        )
        .expect("words");
        let mut hist = TimelineHistory::new(tl);
        for reason in [RoughCutReason::LongSilence, RoughCutReason::RepeatedTake] {
            let (_, changed) = apply_transcript_cuts(
                tmp.path(),
                &mut hist,
                &words,
                Path::new("words.json"),
                &ApplyCutsRequest {
                    input: None,
                    reasons: &[reason],
                    punch_in: None,
                    dry_run: false,
                    actor: "test",
                },
            )
            .expect("cut");
            assert!(changed);
        }
        let text: Vec<_> = hist
            .current
            .timeline
            .captions
            .iter()
            .map(|c| c.text.as_str())
            .collect();
        assert_eq!(text.join(" "), "Intro. Today we are shipping it. Bye.");
    }

    #[test]
    fn successive_cuts_preserve_corrections_and_remove_only_matching_words() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut tl = vh_timeline::ProjectTimeline::default();
        tl.video_clips
            .push(VideoTrackClip::new("rec.mp4".into(), "rec".into(), 5000));
        let words = vh_transcript::parse_parakeet_words(
            r#"{"words":[{"w":"Hello.","s":0.2,"e":0.7},{"w":"So","s":2.3,"e":2.6},
            {"w":"um","s":2.8,"e":3.2},{"w":"here","s":3.4,"e":3.8}]}"#,
        )
        .expect("words");
        let apply = |hist: &mut TimelineHistory, reason| {
            apply_transcript_cuts(
                tmp.path(),
                hist,
                &words,
                Path::new("words.json"),
                &ApplyCutsRequest {
                    input: None,
                    reasons: &[reason],
                    punch_in: None,
                    dry_run: false,
                    actor: "test",
                },
            )
        };
        let mut hist = TimelineHistory::new(tl);
        apply(&mut hist, RoughCutReason::LongSilence).expect("first");
        let original = hist.current.timeline.clone();
        for (from, to) in [("So", "So"), ("So", "Actually")] {
            hist.current.timeline = original.clone();
            let cue = hist.current.timeline.captions.last_mut().expect("caption");
            cue.text = cue.text.replace(from, to);
            apply(&mut hist, RoughCutReason::FillerWord).expect("second");
            let cue = hist.current.timeline.captions.last().expect("caption");
            assert_eq!(cue.text, format!("{to} here"));
        }
        hist.current.timeline = original;
        let cue = hist.current.timeline.captions.last_mut().expect("caption");
        cue.text = "my own wording".into();
        let id = cue.cue_id.clone();
        let err = apply(&mut hist, RoughCutReason::FillerWord).expect_err("unmatched edit");
        assert!(err.contains(&id) && err.contains("um"), "{err}");
        assert_eq!(
            hist.current.timeline.captions.last().expect("cue").text,
            "my own wording"
        );
    }

    #[test]
    fn council_task_key() {
        let tmp = tempfile::tempdir().unwrap();
        let state = McpServerState::new_for_vault(StudioVault::new(tmp.path()));
        let mut ledger = Ledger::open(&state.vault.ledger_path()).unwrap();
        for i in 0..201 {
            ledger
                .create_or_get_task(&CreateTaskParams {
                    idempotency_key: i.to_string(),
                    workspace_slug: "demo".into(),
                    kind: "media.export".into(),
                    current_step: "queued".into(),
                    ttl_ms: 3600000,
                })
                .unwrap();
        }
        let recent = ledger.list_tasks(Some("demo"), None, 200).unwrap();
        let missing = (0..201)
            .map(|i| i.to_string())
            .find(|key| !recent.iter().any(|task| &task.idempotency_key == key))
            .unwrap();
        state.active_media_tasks.store(
            MAX_CONCURRENT_MEDIA_TASKS,
            std::sync::atomic::Ordering::SeqCst,
        );
        for (slug, action, key) in [
            ("demo", "export", missing.as_str()),
            ("other", "export", "200"),
            ("demo", "render", "200"),
        ] {
            let args = json!({"project_slug":slug,"idempotency_key":key});
            let out = enqueue_media_task(action, None, args.as_object().unwrap(), &state);
            if action == "export" && slug == "demo" {
                assert_eq!(out["structuredContent"]["created"], false, "{out}");
            } else {
                assert!(
                    out.to_string().contains("idempotency_key_conflict"),
                    "{out}"
                );
            }
        }
    }
    #[cfg(unix)]
    #[test]
    fn council_silent_peer() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let peer = std::thread::spawn(move || {
            let _connection = listener.accept().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
        });
        let start = std::time::Instant::now();
        push_ipc_best_effort_parts(
            &path,
            &StudioVault::new(tmp.path()),
            None,
            IpcRequest::TaskEvent {
                task_id: "id".into(),
                status: "queued".into(),
                step: "step".into(),
                degraded: false,
            },
        );
        let elapsed = start.elapsed();
        peer.join().unwrap();
        eprintln!("Silent peer returned after {elapsed:?}");
        assert!(elapsed.as_secs_f64() < 1.5, "{elapsed:?}");
    }
    #[test]
    fn disk_regression_request_log() {
        let tmp = tempfile::tempdir().unwrap();
        let state = McpServerState::new_for_vault(StudioVault::new(tmp.path()));
        assert!(call_tool("private", &json!({}), &state).is_err());
        let bad = call_tool("studio_timeline", &json!({
            "action": "apply_cuts", "project_slug": "private", "punch_in": "3"
        }), &state).unwrap();
        assert_eq!(bad["isError"], true);
        let log = std::fs::read_to_string(tmp.path().join("_system/logs/failures.jsonl")).unwrap();
        assert!(!log.contains("private"));
        assert_eq!(log.lines().count(), 2);
        for (line, operation) in log.lines().zip(["tool", "studio_timeline"]) {
            let entry: Value = serde_json::from_str(line).unwrap();
            assert_eq!(entry["source"], "mcp");
            assert_eq!(entry["operation"], operation);
            assert_eq!(entry.as_object().unwrap().len(), 4);
        }
    }

    #[test]
    fn studio_timeline_apply_cuts_cuts_fillers_as_one_undo_step_and_rebuilds_captions() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path().to_path_buf());
        let slug = ProjectSlug::parse("cut-demo").expect("slug");
        let proj_dir = vault.scaffold_project_dirs(&slug).expect("project dir");
        let mut tl = vh_timeline::ProjectTimeline::default();
        tl.video_clips.push(VideoTrackClip::new(
            PathBuf::from("inputs/rec.mp4"),
            "rec".to_owned(),
            6_000,
        ));
        TimelineHistory::new(tl).save_atomic(&proj_dir).expect("seed timeline");
        let words = json!([
            { "word": "Hello", "start_sec": 0.2, "end_sec": 0.6, "flagged_mishear": null },
            { "word": "um", "start_sec": 0.8, "end_sec": 1.2, "flagged_mishear": null },
            { "word": "world.", "start_sec": 1.4, "end_sec": 1.9, "flagged_mishear": null },
            { "word": "Done", "start_sec": 4.0, "end_sec": 4.4, "flagged_mishear": null },
            { "word": "here.", "start_sec": 4.5, "end_sec": 9.0, "flagged_mishear": null }
        ]);
        std::fs::write(proj_dir.join("work/transcript.words.json"), words.to_string())
            .expect("words");
        let state = McpServerState::new_for_vault(vault);

        let bad = call_tool(
            "studio_timeline",
            &json!({ "action": "apply_cuts", "project_slug": "cut-demo", "punch_in": "3" }),
            &state,
        )
        .expect("tool result");
        assert_eq!(bad.get("isError"), Some(&json!(true)), "{bad}");

        let dry = call_tool(
            "studio_timeline",
            &json!({ "action": "apply_cuts", "project_slug": "cut-demo", "dry_run": true }),
            &state,
        )
        .expect("dry run");
        let dry = &dry["structuredContent"];
        assert_eq!(dry["changed"], json!(false), "{dry}");
        assert_eq!(dry["revision"], json!(1));
        assert!(dry["cuts"].as_u64().unwrap_or(0) >= 2, "{dry}");

        let applied = call_tool(
            "studio_timeline",
            &json!({
                "action": "apply_cuts",
                "project_slug": "cut-demo",
                "reasons": ["filler-word", "long-silence"],
                "punch_in": "1.0-1.1",
                "expected_revision": 1
            }),
            &state,
        )
        .expect("apply");
        let applied = &applied["structuredContent"];
        assert_eq!(applied["ok"], json!(true), "{applied}");
        assert_eq!(applied["changed"], json!(true));
        assert_eq!(applied["revision"], json!(2));
        assert_eq!(applied["punch_in"], json!([1.0, 1.1]));
        assert_eq!(applied["captions"]["source"], json!("rebuilt-from-transcript"));
        assert!(applied["warnings"].as_array().is_some_and(Vec::is_empty));

        let hist = TimelineHistory::load_if_exists(&proj_dir)
            .expect("load")
            .expect("timeline");
        let tl = &hist.current.timeline;
        assert!(tl.video_clips.len() >= 3, "{:?}", tl.video_clips);
        assert!(tl.total_duration_ms() < 6_000);
        let text: Vec<&str> = tl.captions.iter().map(|c| c.text.as_str()).collect();
        assert!(text.iter().all(|t| !t.contains("um")), "{text:?}");
        assert!(tl.captions.iter().all(|c| c.end_ms <= tl.total_duration_ms()));
        assert!(hist.can_undo());

        let repunch = call_tool(
            "studio_timeline",
            &json!({ "action": "apply_cuts", "project_slug": "cut-demo", "punch_in": "1.2-1.3" }),
            &state,
        )
        .expect("re-punch");
        let repunch = &repunch["structuredContent"];
        assert_eq!(repunch["removed_recording_ms"], json!(0), "{repunch}");
        assert_eq!(repunch["changed"], json!(true), "{repunch}");
        assert_eq!(repunch["revision"], json!(3));
        let hist = TimelineHistory::load_if_exists(&proj_dir)
            .expect("load")
            .expect("timeline");
        let scales: Vec<f32> = hist
            .current
            .timeline
            .video_clips
            .iter()
            .map(|c| c.transform.scale)
            .collect();
        assert!(
            scales
                .iter()
                .all(|s| (s - 1.2).abs() < 1e-6 || (s - 1.3).abs() < 1e-6),
            "{scales:?}"
        );

        let conflict = call_tool(
            "studio_timeline",
            &json!({ "action": "apply_cuts", "project_slug": "cut-demo", "expected_revision": 1 }),
            &state,
        )
        .expect("stale");
        assert_eq!(conflict["structuredContent"]["error"], json!("revision_conflict"));
        assert_eq!(conflict["structuredContent"]["action"], "apply_cuts");

        let no_media = call_tool(
            "studio_media_tool",
            &json!({ "action": "transcribe", "project_slug": "cut-demo", "rel_path": "inputs/missing.mp4" }),
            &state,
        )
        .expect("transcribe result");
        assert_eq!(no_media.get("isError"), Some(&json!(true)), "{no_media}");
    }


    /// Walks a JSON schema and lists everything Gemini's function declarations are known to
    /// refuse: an array without an `items` schema, a missing or list-valued `type`, an `enum`
    /// that is empty or not all strings on a string field, an object whose `properties` is
    /// empty, `required` naming a property that does not exist, and the keywords Gemini's
    /// schema subset does not support (`$ref`, `$defs`, `oneOf`, `allOf`, `not`, `const`,
    /// `patternProperties`, `prefixItems`, `if`).
    fn gemini_schema_problems(schema: &Value, path: &str, out: &mut Vec<String>) {
        schema_problems(schema, path, true, out);
    }

    /// Output schemas are not sent to Gemini (function declarations carry parameters only),
    /// and they must allow `null` where a tool returns it, so only the array rule applies.
    fn output_schema_problems(schema: &Value, path: &str, out: &mut Vec<String>) {
        schema_problems(schema, path, false, out);
    }

    fn schema_problems(schema: &Value, path: &str, strict: bool, out: &mut Vec<String>) {
        let Some(obj) = schema.as_object() else {
            out.push(format!("{path}: schema is not an object"));
            return;
        };
        for bad in [
            "$ref", "$defs", "definitions", "oneOf", "allOf", "not", "const",
            "patternProperties", "prefixItems", "if",
        ] {
            if strict && obj.contains_key(bad) {
                out.push(format!("{path}: unsupported keyword {bad}"));
            }
        }
        if let Some(branches) = obj.get("anyOf") {
            match branches.as_array() {
                Some(list) if !list.is_empty() && !obj.contains_key("type") => {
                    for (k, branch) in list.iter().enumerate() {
                        schema_problems(branch, &format!("{path}.anyOf[{k}]"), strict, out);
                    }
                }
                _ => out.push(format!("{path}: anyOf must be a non-empty list without a sibling type")),
            }
            return;
        }
        let ty = match obj.get("type") {
            Some(Value::String(t)) => t.as_str(),
            Some(Value::Array(types)) if !strict => types
                .iter()
                .filter_map(Value::as_str)
                .find(|t| *t != "null")
                .unwrap_or("null"),
            Some(_) => {
                out.push(format!("{path}: type must be one string"));
                return;
            }
            None if !strict => return,
            None => {
                out.push(format!("{path}: missing type"));
                return;
            }
        };
        if strict && !matches!(ty, "object" | "array" | "string" | "integer" | "number" | "boolean") {
            out.push(format!("{path}: unknown type {ty}"));
        }
        if let Some(en) = obj.get("enum").filter(|_| strict) {
            let ok = ty == "string"
                && en
                    .as_array()
                    .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string));
            if !ok {
                out.push(format!("{path}: enum must be a non-empty list of strings on a string"));
            }
        }
        match ty {
            "array" => match obj.get("items") {
                Some(items) => schema_problems(items, &format!("{path}.items"), strict, out),
                None => out.push(format!("{path}: array without items")),
            },
            "object" => {
                let props = obj.get("properties").and_then(Value::as_object);
                if let Some(props) = props {
                    if strict && props.is_empty() {
                        out.push(format!("{path}: object with empty properties"));
                    }
                    for (name, sub) in props {
                        schema_problems(sub, &format!("{path}.{name}"), strict, out);
                    }
                }
                if let Some(req) = obj.get("required").and_then(Value::as_array).filter(|_| strict) {
                    for name in req.iter().filter_map(Value::as_str) {
                        if !props.is_some_and(|p| p.contains_key(name)) {
                            out.push(format!("{path}: required {name} is not a property"));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    #[test]
    fn every_tool_schema_is_accepted_by_gemini_function_declarations() {
        let mut schemas: Vec<(String, Value)> = Vec::new();
        let mut outputs: Vec<(String, Value)> = Vec::new();
        for def in public_tool_definitions() {
            let name = def["name"].as_str().unwrap_or("?").to_owned();
            schemas.push((format!("{name}.inputSchema"), def["inputSchema"].clone()));
            outputs.push((format!("{name}.outputSchema"), def["outputSchema"].clone()));
        }
        // The legacy alias with its own schema.
        schemas.push((
            "hybrid_director(alias).inputSchema".to_owned(),
            hybrid_director_compat_input_schema(),
        ));
        // What a client actually receives from tools/list, also after a legacy initialize.
        let tmp = tempfile::tempdir().expect("tempdir");
        let state = McpServerState::new_for_vault(StudioVault::new(tmp.path().to_path_buf()));
        let _ = super::super::protocol::handle_request(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2024-11-05" } }),
            None,
            &state,
        );
        let listed = super::super::protocol::handle_request(
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
            None,
            &state,
        )
        .expect("tools/list");
        let tools = listed["result"]["tools"].as_array().expect("tools");
        assert_eq!(tools.len(), 12);
        for tool in tools {
            let name = tool["name"].as_str().unwrap_or("?");
            schemas.push((format!("tools/list {name}"), tool["inputSchema"].clone()));
        }

        let mut problems = Vec::new();
        for (path, schema) in &schemas {
            gemini_schema_problems(schema, path, &mut problems);
        }
        for (path, schema) in &outputs {
            output_schema_problems(schema, path, &mut problems);
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));

        // The walker itself catches the fault Gemini reported.
        let mut caught = Vec::new();
        gemini_schema_problems(
            &json!({ "type": "object", "properties": { "scenes": { "type": "array" } } }),
            "probe",
            &mut caught,
        );
        assert_eq!(caught, vec!["probe.scenes: array without items".to_owned()]);
    }

    /// Lists keys and enum values in `value` that `schema` does not name.
    fn schema_mismatches(value: &Value, schema: &Value, path: &str, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                let props = schema.get("properties").and_then(Value::as_object);
                for (k, v) in map {
                    match props.and_then(|p| p.get(k)) {
                        Some(sub) => schema_mismatches(v, sub, &format!("{path}.{k}"), out),
                        None => out.push(format!("{path}.{k} is not in the schema")),
                    }
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    schema_mismatches(v, &schema["items"], &format!("{path}[]"), out);
                }
            }
            Value::String(s) => {
                if let Some(en) = schema.get("enum").and_then(Value::as_array)
                    && !en.iter().any(|e| e == s)
                {
                    out.push(format!("{path} = {s} is not in the enum"));
                }
            }
            _ => {}
        }
    }

    /// Every `TimelineOp` variant serializes to fields the `ops` item schema names, so the
    /// schema cannot fall behind the enum. Adding a variant fails to compile here until it is
    /// added to `samples` (the `match` has no wildcard).
    #[test]
    fn timeline_op_item_schema_covers_every_variant_and_field() {
        use vh_timeline::{
            AudioTrackClip, ClipColorGrade, ClipKeyframe, ClipTransform, KeyframeEasing,
            MotionPreset, OverlayClip, TimelineMarker, TransitionKind,
        };
        let samples = vec![
            TimelineOp::AddClip { asset_path: "a.mp4".into(), label: "a".into(), duration_ms: 1, insert_at: Some(0) },
            TimelineOp::SplitAt { timeline_ms: 1 },
            TimelineOp::TrimClip { clip_id: "c".into(), source_in_ms: 0, source_out_ms: 1 },
            TimelineOp::ReorderClip { from_idx: 0, to_idx: 1 },
            TimelineOp::DeleteClip { clip_id: "c".into(), ripple: true },
            TimelineOp::SetTransition { clip_id: "c".into(), kind: TransitionKind::ZoomIn, duration_ms: 1 },
            TimelineOp::SetColor { clip_id: "c".into(), color: ClipColorGrade { lut_path: Some("l.cube".into()), ..ClipColorGrade::default() } },
            TimelineOp::SetTransform { clip_id: "c".into(), transform: ClipTransform { ken_burns_end_scale: Some(1.1), ..ClipTransform::default() } },
            TimelineOp::SetAudio { clip_id: "c".into(), speed: 1.0, gain_db: 0.0, fade_in_ms: 0, fade_out_ms: 0, muted: false },
            TimelineOp::AddOverlay { overlay: OverlayClip { overlay_id: "o".into(), kind: OverlayKind::LowerThird, source_or_text: "t".into(), start_ms: 0, duration_ms: 1, x_norm: 0.0, y_norm: 0.0, scale: 1.0, opacity: 1.0 } },
            TimelineOp::RemoveOverlay { overlay_id: "o".into() },
            TimelineOp::AddAudioBed { track: AudioTrackClip { track_id: "A2".into(), asset_path: "m.wav".into(), label: "m".into(), start_ms: 0, duration_ms: 1, gain_db: 0.0, duck_under_voice: true, muted: false } },
            TimelineOp::UpdateCaption { cue_id: "q".into(), start_ms: 0, end_ms: 1, text: "t".into() },
            TimelineOp::SlipClip { clip_id: "c".into(), delta_source_ms: -1, source_total_ms: Some(1) },
            TimelineOp::SetTrackLock { track_id: "V1".into(), locked: true },
            TimelineOp::SetMarker { marker: TimelineMarker { marker_id: "m".into(), timeline_ms: 0, label: "m".into() } },
            TimelineOp::SetMotionPreset { clip_id: "c".into(), preset: MotionPreset::ComprehensionHold },
            TimelineOp::SetKeyframes { clip_id: "c".into(), keyframes: vec![ClipKeyframe { time_ms: 0, property: "scale".into(), value: 1.0, easing: KeyframeEasing::Spring }] },
            TimelineOp::SetCanvasSpec { width: 1920, height: 1080, fps: 30 },
            TimelineOp::SetTrackState { track_id: "V1".into(), visible: Some(true), locked: Some(false), muted: Some(false), solo: Some(false) },
            TimelineOp::SetClipSyncLink { clip_id: "c".into(), sync_link: Some("s".into()) },
        ];
        let mut seen = std::collections::BTreeSet::new();
        for op in &samples {
            let tag = match op {
                TimelineOp::AddClip { .. } => "add_clip",
                TimelineOp::SplitAt { .. } => "split_at",
                TimelineOp::TrimClip { .. } => "trim_clip",
                TimelineOp::ReorderClip { .. } => "reorder_clip",
                TimelineOp::DeleteClip { .. } => "delete_clip",
                TimelineOp::SetTransition { .. } => "set_transition",
                TimelineOp::SetColor { .. } => "set_color",
                TimelineOp::SetTransform { .. } => "set_transform",
                TimelineOp::SetAudio { .. } => "set_audio",
                TimelineOp::AddOverlay { .. } => "add_overlay",
                TimelineOp::RemoveOverlay { .. } => "remove_overlay",
                TimelineOp::AddAudioBed { .. } => "add_audio_bed",
                TimelineOp::UpdateCaption { .. } => "update_caption",
                TimelineOp::SlipClip { .. } => "slip_clip",
                TimelineOp::SetTrackLock { .. } => "set_track_lock",
                TimelineOp::SetMarker { .. } => "set_marker",
                TimelineOp::SetMotionPreset { .. } => "set_motion_preset",
                TimelineOp::SetKeyframes { .. } => "set_keyframes",
                TimelineOp::SetCanvasSpec { .. } => "set_canvas_spec",
                TimelineOp::SetTrackState { .. } => "set_track_state",
                TimelineOp::SetClipSyncLink { .. } => "set_clip_sync_link",
            };
            seen.insert(tag);
        }
        assert_eq!(seen.len(), samples.len(), "one sample per variant");

        let item = timeline_op_item_schema();
        let mut problems = Vec::new();
        for op in &samples {
            let value = serde_json::to_value(op).expect("serialize");
            schema_mismatches(&value, &item, "op", &mut problems);
            // The schema shape must still deserialize back into the op.
            assert_eq!(serde_json::from_value::<TimelineOp>(value).ok().as_ref(), Some(op));
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        let tags: Vec<&str> = item["properties"]["op"]["enum"]
            .as_array()
            .expect("op enum")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(tags.len(), seen.len());
        assert!(seen.iter().all(|t| tags.contains(t)));

        let scene = serde_json::to_value(vh_core::SceneCard {
            scene_id: "s1".into(),
            project_slug: ProjectSlug::parse("demo").expect("slug"),
            title: "t".into(),
            summary: "s".into(),
            acceptance_criteria: vec!["a".into()],
            start_ms: 0,
            duration_ms: 1,
            status: vh_core::SceneStatus::ReadyToWatch,
        })
        .expect("scene");
        let mut problems = Vec::new();
        schema_mismatches(&scene, &scene_card_item_schema(), "scene", &mut problems);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

}

#[cfg(test)]
mod store_tests {
    use super::*;
    #[test]
    fn concurrent_markers() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = vh_vault::StudioVault::new(tmp.path().to_path_buf());
        let slug = ProjectSlug::parse("test-store").expect("slug");
        let root = vault.scaffold_project_dirs(&slug).expect("project");
        TimelineHistory::load_or_init(&root, "test", &[]).expect("init");
        let state = McpServerState::new_for_vault(vault);
        let gate = std::sync::Barrier::new(8);
        let successes = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for i in 0..8u64 {
                let gate = &gate;
                let client = &state;
                handles.push(scope.spawn(move || {
                    gate.wait();
                    let op = TimelineOp::SetMarker {
                        marker: vh_timeline::TimelineMarker {
                            marker_id: i.to_string(),
                            timeline_ms: i,
                            label: i.to_string(),
                        },
                    };
                    let response = call_tool(
                        "studio_timeline",
                        &json!({"action":"apply_ops","project_slug":"test-store","ops":[op]}),
                        client,
                    ).expect("response");
                    let data = &response["structuredContent"];
                    assert!(data["ok"] == true || data["error"] == "revision_conflict", "{response}");
                    data["ok"] == true
                }));
            }
            handles
                .into_iter()
                .map(|h| usize::from(h.join().expect("worker")))
                .sum::<usize>()
        });
        assert!(successes > 0);
        let h = TimelineHistory::load_or_init(&root, "", &[]).expect("reload");
        assert_eq!(h.current.timeline.markers.len(), successes);
    }

    #[test]
    fn stale_generation_after_undo_is_rejected() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = vh_vault::StudioVault::new(tmp.path().to_path_buf());
        let state = McpServerState::new_for_vault(vault);
        let op = TimelineOp::SetMarker {
            marker: vh_timeline::TimelineMarker {
                marker_id: "one".into(),
                timeline_ms: 1,
                label: "one".into(),
            },
        };
        let apply = json!({"action":"apply_ops","project_slug":"test-store",
            "expected_generation":1,"expected_revision":1,"ops":[op]});
        let call = |args| call_tool("studio_timeline", args, &state).expect("result");
        assert_eq!(call(&apply)["structuredContent"]["generation"], 2);
        let undo = json!({"action":"undo","project_slug":"test-store"});
        assert_eq!(call(&undo)["structuredContent"]["generation"], 3);
        assert_eq!(call(&apply)["structuredContent"]["error"], "revision_conflict");
    }

    #[test]
    fn mismatched_suggestion() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = vh_vault::StudioVault::new(tmp.path().to_path_buf());
        let slug = ProjectSlug::parse("test-store").expect("slug");
        let root = vault.scaffold_project_dirs(&slug).expect("project");
        TimelineHistory::load_or_init(&root, "test", &[]).expect("init");
        let state = McpServerState::new_for_vault(vault);
        let dir = root.join("work/suggestions");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let i = 1u64;
        let batch = TimelineSuggestionBatch {
            id: "different-id".into(),
            author: "test".into(),
            summary: "test".into(),
            created_ms: 0,
            ops: vec![TimelineOp::SetMarker {
                marker: vh_timeline::TimelineMarker {
                    marker_id: i.to_string(),
                    timeline_ms: i,
                    label: i.to_string(),
                },
            }],
        };
        std::fs::write(
            dir.join("batch-mismatch.json"),
            serde_json::to_vec(&batch).expect("json"),
        )
        .expect("write");
        let response = call_tool(
            "studio_timeline_suggest",
            &json!({"action":"apply","project_slug":"test-store","batch_id":"batch-mismatch"}),
            &state,
        )
        .expect("response");
        assert_eq!(response["isError"], true, "{response}");
        assert_eq!(
            TimelineHistory::load_or_init(&root, "", &[])
                .expect("reload")
                .current
                .revision,
            1
        );
    }
}

#[cfg(test)]
mod w3_media {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    fn isolated_media_test(name: &str, test: impl FnOnce(&McpServerState, &Path, &Path)) {
        let tmp = tempfile::tempdir().unwrap();
        if std::env::var_os("CLIPNIC_W3_HOME").is_none() {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .arg(name)
                    .env("HOME", tmp.path())
                    .env("CLIPNIC_W3_HOME", tmp.path())
                    .env("PATH", tmp.path())
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        }
        let home = PathBuf::from(std::env::var_os("CLIPNIC_W3_HOME").unwrap());
        assert_eq!(home, PathBuf::from(std::env::var_os("HOME").unwrap()));
        let vault = StudioVault::new(tmp.path().to_owned());
        let project = vault
            .scaffold_project_dirs(&ProjectSlug::parse("demo").unwrap())
            .unwrap();
        std::fs::write(project.join("sample.mp4"), "fixture").unwrap();
        let state = McpServerState::new_for_vault(vault);
        test(&state, &project, &home);
    }

    #[test]
    fn w3_missing_media_programs() {
        isolated_media_test("w3_missing_media_programs", |state, _, _| {
            let probe = call_tool(
                "studio_media_tool",
                &json!({"action":"probe","project_slug":"demo","rel_path":"sample.mp4"}),
                state,
            )
            .unwrap();
            assert_eq!(probe["isError"], true, "{probe}");
            assert!(
                probe["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("ffprobe")
            );

            let look = |mode: &str| {
                call_tool(
                    "studio_look_at_shot",
                    &json!({"mode":mode,"project_slug":"demo","rel_path":"sample.mp4"}),
                    state,
                )
                .unwrap()
            };
            let views = [look("probe"), look("frame"), look("contact_sheet")];
            for (view, tool) in views.iter().zip(["ffprobe", "ffmpeg", "ffmpeg"]) {
                assert_eq!(view["isError"], true, "{views:?}");
                assert!(
                    view["content"][0]["text"].as_str().unwrap().contains(tool),
                    "{views:?}"
                );
            }
        });
    }

    #[test]
    #[cfg(unix)]
    fn w3_bounded_transcription() {
        isolated_media_test("w3_bounded_transcription", |state, project, home| {
            let call = |action: &str| {
                call_tool(
                    "studio_media_tool",
                    &json!({"action":action,"project_slug":"demo","rel_path":"sample.mp4"}),
                    state,
                )
                .unwrap()
            };

            let script = home.join(".claude/skills/video-polish/scripts/polish.sh");
            std::fs::create_dir_all(script.parent().unwrap()).unwrap();
            std::fs::write(
                &script,
                "#!/bin/sh\necho $$ > \"$HOME/pid\"\nexec /bin/sleep 4\n",
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
            let reply = call("transcribe");
            assert!(reply["structuredContent"]["task_id"].is_string(), "{reply}");
            let id = reply["structuredContent"]["task_id"].as_str().unwrap();
            let wait = |ready: &dyn Fn() -> bool| {
                let start = Instant::now();
                while !ready() {
                    assert!(start.elapsed() < Duration::from_secs(2));
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            let pid_path = home.join("pid");
            wait(&|| std::fs::read_to_string(&pid_path).is_ok_and(|s| !s.trim().is_empty()));
            let pid = std::fs::read_to_string(&pid_path).unwrap();
            let ledger = Ledger::open(&state.vault.ledger_path()).unwrap();
            let cancel = call_tool(
                "studio_task",
                &json!({"action":"cancel","task_id":id}),
                state,
            )
            .unwrap();
            assert_eq!(cancel["structuredContent"]["ok"], true, "{cancel}");
            let idle = || state.active_media_tasks.load(Ordering::Acquire) == 0;
            wait(&idle);
            assert!(!PathBuf::from(format!("/proc/{}", pid.trim())).exists());
            assert_eq!(
                ledger.get_task(id).unwrap().unwrap().status,
                TaskStatus::Cancelled
            );
            std::fs::write(&pid_path, "").unwrap();
            let timed = call_tool(
                "studio_media_tool",
                &json!({
                    "action":"transcribe", "project_slug":"demo",
                    "rel_path":"sample.mp4", "timeout_ms":500
                }),
                state,
            )
            .unwrap();
            let id = timed["structuredContent"]["task_id"].as_str().unwrap();
            wait(&idle);
            let failed = ledger.get_task(id).unwrap().unwrap();
            assert_eq!(failed.error_text.as_deref(), Some("transcribe_timeout"));
            let pid = std::fs::read_to_string(&pid_path).unwrap();
            assert_ne!(pid.trim(), "");
            assert!(!PathBuf::from(format!("/proc/{}", pid.trim())).exists());
            std::fs::write(
                &script,
                r#"#!/bin/sh
echo '{"words":[{"w":"hello","s":0,"e":1}]}' > "$HOME/words.json"
echo "words json: $HOME/words.json"
"#,
            )
            .unwrap();
            let success = call("transcribe");
            let id = success["structuredContent"]["task_id"].as_str().unwrap();
            wait(&idle);
            let done = ledger.get_task(id).unwrap().unwrap();
            assert_eq!(done.status, TaskStatus::Completed, "{done:?}");
            assert!(project.join("work/transcript.words.json").is_file());
        });
    }
}
