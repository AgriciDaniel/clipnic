//! Deterministic slash-command skill/workflow resolution, zero-latency
//! capability pre-routing, and per-run MCP 2.0 attachment helpers.
//!
//! All file reads are strictly confined to Partition A (`Skills/` and
//! `Workflows/` inside `studio-vault`) using `O_NOFOLLOW` traversal and
//! lexical containment checks. Partition B (`Projects/**`) is never read here.

use crate::engine::McpStdioAttachment;
use crate::prompt::sanitize_untrusted_tag;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
#[cfg(unix)]
use std::os::fd::FromRawFd as _;
use std::path::{Path, PathBuf};
use vh_core::EngineKind;
use vh_ledger::{CapabilityRouteRecord, Ledger};

/// Maximum character count returned for an explicitly resolved Partition A skill or workflow.
pub const MAX_RESOLVED_SKILL_CHARS: usize = 6_000;

/// Maximum raw byte count read from disk for a single Partition A markdown file (64 KiB).
const MAX_SKILL_FILE_READ_BYTES: u64 = 64 * 1024;

/// Maximum slug/identifier length accepted in slash commands and URIs.
const MAX_SLUG_LEN: usize = 96;

/// Canonical MCP server key used across Claude, Codex, and Agy configs.
pub const STUDIO_MCP_SERVER_NAME: &str = "clipnic";

/// Exact conversational phrases that must never trigger skill route nudges.
const CONVERSATIONAL_PHRASES: &[&str] = &[
    "hi",
    "hello",
    "hey",
    "yo",
    "sup",
    "good morning",
    "good afternoon",
    "good evening",
    "thanks",
    "thank you",
    "thank you so much",
    "thx",
    "ty",
    "ok",
    "okay",
    "k",
    "kk",
    "cool",
    "nice",
    "great",
    "awesome",
    "perfect",
    "sweet",
    "got it",
    "understood",
    "makes sense",
    "sounds good",
    "looks good",
    "looks awesome",
    "looks great",
    "works for me",
    "yes",
    "no",
    "yep",
    "nope",
    "yeah",
    "nah",
    "sure",
    "agreed",
    "done",
    "lgtm",
    "wait",
    "wait a second",
    "wait a sec",
    "hold on",
    "one second",
    "one sec",
    "never mind",
    "nevermind",
    "stop",
    "cancel",
    "continue",
    "go ahead",
    "keep going",
    "what did we just decide",
    "what did we decide",
    "who are you",
    "how are you",
    "what next",
    "whats next",
    "what's next",
    "can you recap",
    "recap please",
];

/// Conversational filler tokens ignored when checking if a short message carries studio intent.
const CONVERSATIONAL_FILLER_TOKENS: &[&str] = &[
    "a", "am", "an", "and", "are", "awesome", "be", "can", "cool", "decide", "decided", "did",
    "do", "done", "fine", "good", "great", "hello", "hey", "hi", "hold", "how", "i", "is", "it",
    "just", "k", "let", "looks", "me", "nice", "no", "ok", "okay", "on", "one", "perfect",
    "please", "recap", "sec", "second", "so", "sounds", "sure", "thank", "thanks", "that", "the",
    "this", "thx", "to", "ty", "wait", "we", "what", "who", "yeah", "yep", "yes", "you",
];

/// Kind of Partition A resource resolved from an explicit slash command or URI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedSkillKind {
    Skill,
    Workflow,
}

/// Bounded Partition A payload resolved deterministically for an explicit user invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSkillPayload {
    pub kind: ResolvedSkillKind,
    pub slug: String,
    pub uri: String,
    pub source_rel_path: String,
    pub markdown: String,
    pub remaining_user_text: String,
}

/// One compact capability route candidate returned by the zero-latency pre-router.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecommendedRoute {
    pub slug: String,
    pub uri: String,
    pub title: String,
    pub summary: String,
    pub capability_id: String,
}

/// Returns `true` when `user_text` is a short conversational message that should
/// receive zero tool or skill routing nudges (anti-over-triggering).
pub fn is_conversational_message(user_text: &str) -> bool {
    let trimmed = user_text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with("skill://")
        || trimmed.starts_with("workflow://")
    {
        return false;
    }

    let normalized = normalize_conversational_phrase(trimmed);
    if normalized.is_empty() {
        return true;
    }
    if CONVERSATIONAL_PHRASES.contains(&normalized.as_str()) {
        return true;
    }

    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    if tokens.len() <= 6
        && tokens
            .iter()
            .all(|tok| CONVERSATIONAL_FILLER_TOKENS.contains(tok))
    {
        return true;
    }

    false
}

/// Deterministically resolves a leading `/<skill-slug>`, `/WF-<nn>`, or explicit
/// `skill://clipnic/...` / `workflow://clipnic/...` invocation strictly
/// from Partition A (`studio-vault/Skills` or `studio-vault/Workflows`), scanning past
/// any leading whitespace-separated `@<handle>` mention tokens.
///
/// Never matches mid-sentence slashes or paths. Rejects path traversal (`..`, `/`, `\`),
/// symlinks (via `O_NOFOLLOW`), and any Partition B path. Returns `None` if no explicit
/// command is present or if the target cannot be safely loaded.
pub fn resolve_explicit_slash_or_action(
    vault_root: &Path,
    user_text: &str,
) -> Option<ResolvedSkillPayload> {
    let trimmed = user_text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut cursor = trimmed;
    let (token, remainder) = loop {
        let (tok, rest) = split_leading_token(cursor);
        if is_leading_mention_token(tok) {
            let next = rest.trim_start();
            if next.is_empty() {
                return None;
            }
            cursor = next;
            continue;
        }
        break (tok, rest);
    };
    let remaining_user_text = remainder.trim().to_owned();

    let token = vh_core::compat::skill_uri(token);
    if let Some(rest) = token.strip_prefix("skill://clipnic/skill/") {
        return load_partition_a_skill(vault_root, rest, remaining_user_text);
    }
    if let Some(rest) = token.strip_prefix("skill://clipnic/workflow/") {
        return load_partition_a_workflow(vault_root, rest, remaining_user_text);
    }
    if let Some(rest) = token.strip_prefix("workflow://clipnic/") {
        return load_partition_a_workflow(vault_root, rest, remaining_user_text);
    }

    let raw_cmd = token.strip_prefix('/')?;
    if raw_cmd.is_empty() {
        return None;
    }

    if is_workflow_selector(raw_cmd) {
        return load_partition_a_workflow(vault_root, raw_cmd, remaining_user_text);
    }

    load_partition_a_skill(vault_root, raw_cmd, remaining_user_text)
}

/// Resolves an explicit skill slug (e.g. from the Library "Run Skill" button) strictly
/// from Partition A `Skills/<slug>/SKILL.md`.
pub fn resolve_library_skill_action(
    vault_root: &Path,
    skill_slug: &str,
    user_text: &str,
) -> Option<ResolvedSkillPayload> {
    let input = vh_core::compat::skill_uri(skill_slug.trim());
    let slug = input
        .strip_prefix("skill://clipnic/skill/")
        .unwrap_or(&input)
        .trim_start_matches('/');
    load_partition_a_skill(vault_root, slug, user_text.trim().to_owned())
}

/// Resolves an explicit workflow ID (e.g. from the Library "Launch Workflow" button)
/// strictly from Partition A `Workflows/WF-*.md`.
pub fn resolve_library_workflow_action(
    vault_root: &Path,
    workflow_id: &str,
    user_text: &str,
) -> Option<ResolvedSkillPayload> {
    let input = vh_core::compat::skill_uri(workflow_id.trim());
    let id = input
        .strip_prefix("skill://clipnic/workflow/")
        .or_else(|| input.strip_prefix("workflow://clipnic/"))
        .unwrap_or(&input)
        .trim_start_matches('/');
    load_partition_a_workflow(vault_root, id, user_text.trim().to_owned())
}

/// Runs the zero-latency deterministic capability router over `vh-ledger` and returns
/// up to `max_items` ranked skill routes, or an empty vector for conversational turns.
pub fn recommend_routes(
    ledger: &Ledger,
    user_text: &str,
    role_skills: &[String],
    max_items: usize,
) -> Vec<RecommendedRoute> {
    if max_items == 0 || is_conversational_message(user_text) {
        return Vec::new();
    }

    let expanded_query = enrich_studio_query(user_text);
    let fetch_limit = max_items.saturating_mul(6).clamp(18, 60);
    let Ok(matched) = ledger.match_capability_routes(&expanded_query, fetch_limit) else {
        return Vec::new();
    };
    if matched.is_empty() {
        return Vec::new();
    }

    let role_skill_set: BTreeSet<String> = role_skills
        .iter()
        .filter_map(|s| normalize_skill_slug_from_ref(s))
        .collect();

    // Prefer indexed Partition A skills (`kind == "skill"` or `Skills/*/SKILL.md`),
    // preserving vh-ledger's deterministic relevance ranking while deduplicating by slug.
    let mut skill_candidates: Vec<(usize, bool, RecommendedRoute)> = Vec::new();
    let mut seen_slugs: BTreeSet<String> = BTreeSet::new();

    for (rank, rec) in matched.iter().enumerate() {
        if let Some(route) = route_record_to_skill(rec)
            && seen_slugs.insert(route.slug.clone())
        {
            let role_bound = role_skill_set.contains(&route.slug);
            skill_candidates.push((rank, role_bound, route));
        }
    }

    // Apply a gentle boost only within top-matched peers when a specialist explicitly
    // binds the skill, without ever displacing a clear #1 exact match.
    skill_candidates.sort_by(|(rank_a, role_a, route_a), (rank_b, role_b, route_b)| {
        let eff_a = rank_a.saturating_sub(usize::from(*role_a && *rank_a > 0));
        let eff_b = rank_b.saturating_sub(usize::from(*role_b && *rank_b > 0));
        eff_a
            .cmp(&eff_b)
            .then_with(|| rank_a.cmp(rank_b))
            .then_with(|| route_a.slug.cmp(&route_b.slug))
    });

    skill_candidates.truncate(max_items);
    skill_candidates
        .into_iter()
        .map(|(_, _, route)| route)
        .collect()
}

/// Builds a compact 3-to-5 line recommended routes pointer block for `<recommended_studio_tools>`.
///
/// Returns `None` for conversational messages or when no studio capability matches.
/// Never dumps full skill markdown bodies.
pub fn build_recommended_routes_hint(
    ledger: &Ledger,
    user_text: &str,
    role_skills: &[String],
    max_items: usize,
) -> Option<String> {
    if max_items == 0 {
        return None;
    }
    let clamped_max = max_items.min(5);
    let routes = recommend_routes(ledger, user_text, role_skills, clamped_max);
    if routes.is_empty() {
        return None;
    }

    let mut out = String::new();
    for route in routes {
        let one_line_desc = compact_single_line(&route.summary, 140);
        let title = compact_single_line(&route.title, 60);
        let _ = writeln!(out, "{} | {}: {}", route.uri, title, one_line_desc);
    }

    let trimmed = out.trim_end().to_owned();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Builds the per-run stdio MCP 2.0 attachment descriptor for `clipnic mcp --transport stdio`.
pub fn build_mcp_attachment_for_run(
    vh_bin: &Path,
    vault_root: &Path,
    project_slug: Option<&str>,
    socket_path: Option<&Path>,
    engine_kind: EngineKind,
) -> McpStdioAttachment {
    let mut args = vec![
        "mcp".to_owned(),
        "--transport".to_owned(),
        "stdio".to_owned(),
        "--vault".to_owned(),
        vault_root.to_string_lossy().into_owned(),
    ];

    let clean_slug = project_slug
        .map(str::trim)
        .filter(|s| !s.is_empty() && is_safe_slug(s));
    if let Some(slug) = clean_slug {
        args.push("--project".to_owned());
        args.push(slug.to_owned());
    }

    let env = build_studio_env_for_run(vault_root, clean_slug, socket_path, engine_kind);

    McpStdioAttachment {
        name: STUDIO_MCP_SERVER_NAME.to_owned(),
        command: vh_bin.to_path_buf(),
        args,
        env,
    }
}

/// Builds the non-secret studio environment map injected into spawned engine runs.
pub fn build_studio_env_for_run(
    vault_root: &Path,
    project_slug: Option<&str>,
    socket_path: Option<&Path>,
    engine_kind: EngineKind,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "CLIPNIC_CALLER_PROVIDER".to_owned(),
        engine_kind.as_str().to_owned(),
    );
    env.insert(
        "CLIPNIC_VAULT".to_owned(),
        vault_root.to_string_lossy().into_owned(),
    );
    if let Some(sock) = socket_path {
        let sock_str = sock.to_string_lossy().into_owned();
        if !sock_str.trim().is_empty() {
            env.insert("CLIPNIC_SOCK".to_owned(), sock_str);
        }
    }
    if let Some(slug) = project_slug
        .map(str::trim)
        .filter(|s| !s.is_empty() && is_safe_slug(s))
    {
        env.insert("CLIPNIC_PROJECT".to_owned(), slug.to_owned());
    }
    env
}

/// Returns the absolute parent directory of `vh_bin` suitable for `RunRequest.prepend_path`.
///
/// Relative paths (such as `./clipnic` or `target/debug/clipnic`) return `None` so an untrusted
/// working directory is never prepended onto `PATH`.
pub fn binary_dir_for_prepend_path(vh_bin: &Path) -> Option<PathBuf> {
    vh_bin
        .parent()
        .filter(|p| p.is_absolute() && !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

fn split_leading_token(input: &str) -> (&str, &str) {
    match input.find(char::is_whitespace) {
        Some(idx) => (&input[..idx], &input[idx..]),
        None => (input, ""),
    }
}

fn is_leading_mention_token(token: &str) -> bool {
    let Some(rest) = token.strip_prefix('@') else {
        return false;
    };
    let handle = rest.trim_end_matches([',', ':', ';']);
    !handle.is_empty()
        && handle
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn is_safe_slug(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_SLUG_LEN
        && !raw.starts_with('.')
        && !raw.starts_with('-')
        && !raw.contains("..")
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_workflow_selector(raw: &str) -> bool {
    let upper = raw.to_ascii_uppercase();
    upper.starts_with("WF-") && upper.len() >= 4
}

fn load_partition_a_skill(
    vault_root: &Path,
    raw_slug: &str,
    remaining_user_text: String,
) -> Option<ResolvedSkillPayload> {
    let slug = raw_slug.trim().to_ascii_lowercase();
    let slug = vh_core::compat::skill_slug(&slug).to_owned();
    if !is_safe_slug(&slug) {
        return None;
    }

    let raw_markdown = read_partition_a_file_nofollow(vault_root, &["Skills", &slug], "SKILL.md")?;
    let safe_markdown = truncate_utf8_chars(
        &sanitize_untrusted_tag(raw_markdown.trim()),
        MAX_RESOLVED_SKILL_CHARS,
    );

    Some(ResolvedSkillPayload {
        kind: ResolvedSkillKind::Skill,
        uri: format!("skill://clipnic/skill/{slug}"),
        source_rel_path: format!("Skills/{slug}/SKILL.md"),
        slug,
        markdown: safe_markdown,
        remaining_user_text,
    })
}

fn strip_md_extension_ci(name: &str) -> &str {
    let bytes = name.as_bytes();
    if bytes.len() > 3 && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".md") {
        &name[..bytes.len() - 3]
    } else {
        name
    }
}

fn parse_workflow_number(upper_name: &str) -> Option<u32> {
    let rest = upper_name.strip_prefix("WF-")?;
    let digits_end = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits_end == 0 || digits_end > 6 {
        return None;
    }
    let after_digits = rest.as_bytes().get(digits_end);
    if after_digits.is_some() && after_digits != Some(&b'-') {
        return None;
    }
    rest[..digits_end].parse::<u32>().ok()
}

fn load_partition_a_workflow(
    vault_root: &Path,
    raw_selector: &str,
    remaining_user_text: String,
) -> Option<ResolvedSkillPayload> {
    let trimmed = strip_md_extension_ci(raw_selector.trim());
    if !is_safe_slug(trimmed) {
        return None;
    }

    let workflows_dir = vault_root.join("Workflows");
    let wf_meta = fs::symlink_metadata(&workflows_dir).ok()?;
    if wf_meta.file_type().is_symlink() || !wf_meta.file_type().is_dir() {
        return None;
    }

    let canonical_workflows = fs::canonicalize(&workflows_dir).ok()?;
    let canonical_vault = fs::canonicalize(vault_root).ok()?;
    if !canonical_workflows.starts_with(&canonical_vault) {
        return None;
    }

    let upper_sel = trimmed.to_ascii_uppercase();
    let sel_num_only = parse_workflow_number(&upper_sel).filter(|_| {
        upper_sel
            .strip_prefix("WF-")
            .is_some_and(|r| r.bytes().all(|b| b.is_ascii_digit()))
    });

    let mut entries: Vec<String> = Vec::new();
    for entry_res in fs::read_dir(&workflows_dir).ok()? {
        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let Some(fname) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if Path::new(&fname)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            && fname.to_ascii_uppercase().starts_with("WF-")
            && !fname.contains('/')
            && !fname.contains('\\')
        {
            entries.push(fname);
        }
    }
    entries.sort();

    let matched_file = entries.into_iter().find(|fname| {
        let stem = strip_md_extension_ci(fname);
        let stem_upper = stem.to_ascii_uppercase();
        stem_upper == upper_sel
            || stem_upper.starts_with(&format!("{upper_sel}-"))
            || sel_num_only.is_some_and(|n| parse_workflow_number(&stem_upper) == Some(n))
    })?;

    let raw_markdown = read_partition_a_file_nofollow(vault_root, &["Workflows"], &matched_file)?;
    let slug = strip_md_extension_ci(&matched_file).to_owned();
    let safe_markdown = truncate_utf8_chars(
        &sanitize_untrusted_tag(raw_markdown.trim()),
        MAX_RESOLVED_SKILL_CHARS,
    );

    Some(ResolvedSkillPayload {
        kind: ResolvedSkillKind::Workflow,
        uri: format!("skill://clipnic/workflow/{slug}"),
        source_rel_path: format!("Workflows/{matched_file}"),
        slug,
        markdown: safe_markdown,
        remaining_user_text,
    })
}

/// Opens a file strictly inside `vault_root/<dir_segments...>/<file_name>` using
/// `O_NOFOLLOW` on every traversed component inside `vault_root` plus canonical prefix
/// verification so symlinks and traversal escapes are impossible.
fn read_partition_a_file_nofollow(
    vault_root: &Path,
    dir_segments: &[&str],
    file_name: &str,
) -> Option<String> {
    if file_name.is_empty()
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name.contains('\0')
        || file_name == "."
        || file_name == ".."
    {
        return None;
    }
    for seg in dir_segments {
        if seg.is_empty()
            || seg.contains('/')
            || seg.contains('\\')
            || seg.contains('\0')
            || *seg == "."
            || *seg == ".."
        {
            return None;
        }
    }

    let canonical_root = fs::canonicalize(vault_root).ok()?;
    let mut lexical_path = vault_root.to_path_buf();
    for seg in dir_segments {
        lexical_path.push(seg);
        let meta = fs::symlink_metadata(&lexical_path).ok()?;
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return None;
        }
    }
    lexical_path.push(file_name);
    let file_meta = fs::symlink_metadata(&lexical_path).ok()?;
    if file_meta.file_type().is_symlink() || !file_meta.file_type().is_file() {
        return None;
    }
    let canonical_file = fs::canonicalize(&lexical_path).ok()?;
    if !canonical_file.starts_with(&canonical_root) {
        return None;
    }

    let file = open_nofollow_chain(vault_root, dir_segments, file_name)?;
    let mut buf = Vec::new();
    file.take(MAX_SKILL_FILE_READ_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    decode_bounded_utf8(&buf)
}

fn decode_bounded_utf8(buf: &[u8]) -> Option<String> {
    match std::str::from_utf8(buf) {
        Ok(valid) => Some(valid.to_owned()),
        Err(err) if err.error_len().is_none() => std::str::from_utf8(&buf[..err.valid_up_to()])
            .ok()
            .map(ToOwned::to_owned),
        Err(_) => None,
    }
}

#[cfg(unix)]
fn open_nofollow_chain(vault_root: &Path, dir_segments: &[&str], file_name: &str) -> Option<File> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;

    struct OwnedFd(libc::c_int);
    impl Drop for OwnedFd {
        fn drop(&mut self) {
            if self.0 >= 0 {
                // SAFETY: `self.0` is an exclusively owned file descriptor opened by `open`/`openat`.
                unsafe {
                    libc::close(self.0);
                }
            }
        }
    }

    let root_cstr = CString::new(vault_root.as_os_str().as_bytes()).ok()?;
    // SAFETY: `root_cstr` is a valid NUL-terminated path passed to POSIX `open`.
    let root_fd = unsafe {
        libc::open(
            root_cstr.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if root_fd < 0 {
        return None;
    }
    let mut current_dir = OwnedFd(root_fd);

    for seg in dir_segments {
        let seg_cstr = CString::new(*seg).ok()?;
        // SAFETY: `current_dir.0` is a valid directory fd and `seg_cstr` is NUL-terminated.
        let next_fd = unsafe {
            libc::openat(
                current_dir.0,
                seg_cstr.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if next_fd < 0 {
            return None;
        }
        current_dir = OwnedFd(next_fd);
    }

    let file_cstr = CString::new(file_name).ok()?;
    // SAFETY: `current_dir.0` is a valid directory fd and `file_cstr` is NUL-terminated.
    // `O_NONBLOCK` prevents hanging indefinitely if a FIFO is swapped in before `fstat`.
    let file_fd = unsafe {
        libc::openat(
            current_dir.0,
            file_cstr.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    };
    if file_fd < 0 {
        return None;
    }

    // SAFETY: `file_fd` is a newly opened exclusively owned fd.
    let file = unsafe { File::from_raw_fd(file_fd) };
    let meta = file.metadata().ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    Some(file)
}

#[cfg(not(unix))]
fn open_nofollow_chain(vault_root: &Path, dir_segments: &[&str], file_name: &str) -> Option<File> {
    let mut path = vault_root.to_path_buf();
    for seg in dir_segments {
        path.push(seg);
    }
    path.push(file_name);
    let file = File::open(&path).ok()?;
    if !file.metadata().ok()?.file_type().is_file() {
        return None;
    }
    Some(file)
}

fn route_record_to_skill(rec: &CapabilityRouteRecord) -> Option<RecommendedRoute> {
    let slug = if let Some(rest) = rec.source_path.strip_prefix("Skills/") {
        rest.split('/').next().map(str::to_ascii_lowercase)
    } else if rec.kind == "skill" {
        rec.capability_id
            .split_once(':')
            .map(|(_, s)| s.to_ascii_lowercase())
            .or_else(|| Some(rec.capability_id.to_ascii_lowercase()))
    } else {
        None
    }?;

    if !is_safe_slug(&slug) {
        return None;
    }

    let slug = vh_core::compat::skill_slug(&slug).to_owned();
    Some(RecommendedRoute {
        uri: format!("skill://clipnic/skill/{slug}"),
        slug,
        title: rec.title.clone(),
        summary: rec.summary.clone(),
        capability_id: rec.capability_id.clone(),
    })
}

fn normalize_skill_slug_from_ref(raw: &str) -> Option<String> {
    let trimmed = vh_core::compat::skill_uri(raw.trim());
    let stripped = trimmed
        .strip_prefix("skill://clipnic/skill/")
        .or_else(|| trimmed.strip_prefix("skill:"))
        .unwrap_or(&trimmed)
        .trim_start_matches('/')
        .to_ascii_lowercase();
    is_safe_slug(&stripped).then(|| vh_core::compat::skill_slug(&stripped).to_owned())
}

/// Gently expands hyphenated compounds (matching `vh-ledger` slug-part splitting)
/// and a small set of general studio abbreviations (never target skill slugs)
/// so `vh-ledger`'s deterministic token router generalizes across all vault skills.
pub fn enrich_studio_query(user_text: &str) -> String {
    let lower = user_text.to_ascii_lowercase();
    let mut additions: Vec<String> = Vec::new();

    // Split hyphenated compounds (e.g. "anti-slideshow" -> "anti slideshow") so
    // `vh-ledger`'s query tokenizer matches indexed slug parts cleanly.
    for word in lower.split_whitespace() {
        let cleaned = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        if cleaned.contains('-') {
            for part in cleaned.split('-') {
                if part.len() >= 2 {
                    additions.push(part.to_owned());
                }
            }
        }
    }

    if lower.contains("sfx") || lower.contains("sound effect") {
        additions.push("sound design audio".to_owned());
    }
    if lower.contains("ctr") {
        additions.push("youtube thumbnail".to_owned());
    }
    if lower.contains("qc") || lower.contains("quality check") {
        additions.push("qa verification gate".to_owned());
    }
    if lower.contains("rough cut") || lower.contains("rough-cut") {
        additions.push("screen recording editorial".to_owned());
    }
    if lower.contains("forensics") || lower.contains("teardown") {
        additions.push("decompose reference video".to_owned());
    }
    if lower.contains("veo") {
        additions.push("google flow shot".to_owned());
    }
    if lower.contains("motion video")
        || lower.contains("launch film")
        || lower.contains("gsap")
        || lower.contains("alpha overlay")
        || lower.contains("kinetic promo")
        || lower.contains("om studio")
    {
        additions.push("huashu motion launch film gsap studio promo alpha overlay".to_owned());
    }
    if lower.contains("painterly")
        || lower.contains("art history")
        || lower.contains("art-history")
        || lower.contains("brushstroke")
        || lower.contains("open-field")
        || lower.contains("open field")
    {
        additions.push("huashu art motion painterly canvas fine-art storyboard".to_owned());
    }
    if lower.contains("explainer")
        || lower.contains("3b1b")
        || lower.contains("3blue1brown")
        || lower.contains("kurzgesagt")
        || lower.contains("vox")
        || lower.contains("whiteboard")
        || lower.contains("finance chart")
        || lower.contains("storytime")
    {
        additions.push("huashu explainer composer rail track canvas grammar clip".to_owned());
    }
    let has_design_slides_cue = lower.contains("slides")
        && !lower.contains("anti-slideshow")
        && !lower.contains("static slides");
    if lower.contains("deck")
        || has_design_slides_cue
        || lower.contains("pptx")
        || lower.contains("infographic")
        || lower.contains("ui mockup")
        || lower.contains("ui-mockup")
        || lower.contains("html prototype")
        || lower.contains("app store")
        || lower.contains("app-store")
        || lower.contains("style specimen")
        || lower.contains("xiaohongshu")
    {
        additions.push(
            "huashu design html prototype deck pptx pdf infographic ui mockup specimens".to_owned(),
        );
    }
    if lower.contains("persona")
        || lower.contains("thinker")
        || lower.contains("distill")
        || lower.contains("mental model")
        || lower.contains("nuwa")
        || lower.contains("voice bank")
    {
        additions
            .push("nuwa director distiller mental models primary source holdout voice".to_owned());
    }
    let has_skill_evolution_cue = lower.contains("skill")
        && (lower.contains("audit") || lower.contains("evolve") || lower.contains("benchmark"));
    if lower.contains("audit skill")
        || lower.contains("evolve skill")
        || lower.contains("benchmark skill")
        || lower.contains("darwin")
        || lower.contains("blind judge")
        || lower.contains("blind-judge")
        || lower.contains("skill.md")
        || lower.contains("immutable zone")
        || has_skill_evolution_cue
    {
        additions.push("darwin skill audit evolve benchmark blind judge holdout rubric".to_owned());
    }
    if lower.contains("higgsfield")
        || lower.contains("mixed media")
        || lower.contains("mixed-media")
        || lower.contains("camera optics")
        || lower.contains("camera-optics")
        || lower.contains("shot by shot")
        || lower.contains("shot-by-shot")
        || lower.contains("hybrid director")
        || lower.contains("directors cut")
        || lower.contains("director's cut")
        || lower.contains("launch showcase")
        || lower.contains("huashu remotion 21st")
        || lower.contains("all in one")
        || lower.contains("all-in-one")
    {
        additions.push(
            "hybrid directors cut shot by shot camera optics mixed media higgsfield".to_owned(),
        );
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words
        .iter()
        .any(|w| matches!(*w, "sculta" | "cad" | "glb" | "stl" | "stp" | "turntable"))
        || (words.contains(&"3d")
            && words.iter().any(|w| {
                matches!(
                    *w,
                    "model"
                        | "models"
                        | "modeling"
                        | "enclosure"
                        | "gear"
                        | "gears"
                        | "mesh"
                        | "blueprint"
                        | "parametric"
                        | "watertight"
                )
            }))
        || (words.iter().any(|w| matches!(*w, "gear" | "gears" | "enclosure"))
            && words
                .iter()
                .any(|w| matches!(*w, "spur" | "meshing" | "chamfered" | "aluminum" | "mp4")))
    {
        additions.push("sculta 3d modeling watertight cad glb blueprint".to_owned());
    }

    if additions.is_empty() {
        user_text.to_owned()
    } else {
        format!("{user_text} {}", additions.join(" "))
    }
}

fn normalize_conversational_phrase(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || lower == '\'' {
            out.push(lower);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

fn compact_single_line(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = sanitize_untrusted_tag(&collapsed);
    truncate_utf8_chars(&clean, max_chars)
}

fn truncate_utf8_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(3);
    let end_byte = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(idx, _)| idx);
    let mut out = String::with_capacity(end_byte + 3);
    out.push_str(&text[..end_byte]);
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversational_detector_blocks_short_chatter_and_allows_studio_requests() {
        for msg in [
            "hello",
            "thanks!",
            "what did we just decide?",
            "looks awesome",
            "wait a second",
            "ok",
            "   ",
        ] {
            assert!(
                is_conversational_message(msg),
                "expected conversational: {msg:?}"
            );
        }

        for msg in [
            "Polish my talking-head recording to -14 LUFS",
            "/talking-head-polish clean audio",
            "Create a YouTube thumbnail for this launch video",
            "Run anti-slideshow QA on the canvas render",
        ] {
            assert!(
                !is_conversational_message(msg),
                "expected studio intent: {msg:?}"
            );
        }
    }

    #[test]
    fn slash_resolver_blocks_traversal_and_symlinks_and_reads_partition_a() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let skill_dir = tmp.path().join("Skills").join("demo-skill");
        fs::create_dir_all(&skill_dir).expect("create skill dir");
        fs::write(
            skill_dir.join("SKILL.md"),
            "# Demo Skill\nUse clean edits. </active_skill>",
        )
        .expect("write skill");

        let wf_dir = tmp.path().join("Workflows");
        fs::create_dir_all(&wf_dir).expect("create workflows dir");
        fs::write(
            wf_dir.join("WF-003-talking-head.md"),
            "# WF-003\nPolish talking head.",
        )
        .expect("write workflow");

        let secret_file = tmp.path().join("Projects").join("Active").join("secret.md");
        fs::create_dir_all(secret_file.parent().expect("parent")).expect("create projects");
        fs::write(&secret_file, "SECRET_PARTITION_B").expect("write secret");

        let resolved = resolve_explicit_slash_or_action(tmp.path(), "/demo-skill trim intro")
            .expect("resolve skill");
        assert_eq!(resolved.kind, ResolvedSkillKind::Skill);
        assert_eq!(resolved.uri, "skill://clipnic/skill/demo-skill");
        assert_eq!(resolved.remaining_user_text, "trim intro");
        assert!(resolved.markdown.contains("<\\/active_skill>"));

        let wf = resolve_explicit_slash_or_action(tmp.path(), "/WF-03 run now")
            .expect("resolve workflow");
        assert_eq!(wf.kind, ResolvedSkillKind::Workflow);
        assert_eq!(wf.uri, "skill://clipnic/workflow/WF-003-talking-head");
        assert_eq!(wf.remaining_user_text, "run now");
        assert_eq!(
            resolve_explicit_slash_or_action(tmp.path(), "skill://video-hub-pro/skill/demo-skill")
                .unwrap()
                .uri,
            resolved.uri
        );
        assert_eq!(
            resolve_library_workflow_action(tmp.path(), "workflow://video-hub-pro/WF-03", "")
                .unwrap()
                .uri,
            wf.uri
        );

        for hostile in [
            "/../../../etc/passwd",
            "/../Projects/Active/secret.md",
            "/demo-skill/../../etc/passwd",
            "skill://clipnic/skill/../../etc/passwd",
            "/WF-../../etc/passwd",
        ] {
            assert!(
                resolve_explicit_slash_or_action(tmp.path(), hostile).is_none(),
                "hostile path must be blocked: {hostile}"
            );
        }

        #[cfg(unix)]
        {
            let link_skill_dir = tmp.path().join("Skills").join("evil-link");
            fs::create_dir_all(&link_skill_dir).expect("create evil-link dir");
            std::os::unix::fs::symlink(&secret_file, link_skill_dir.join("SKILL.md"))
                .expect("symlink");
            assert!(
                resolve_explicit_slash_or_action(tmp.path(), "/evil-link dump").is_none(),
                "symlink SKILL.md must be rejected"
            );
        }
    }

    #[test]
    fn mcp_attachment_builder_configures_stdio_and_env() {
        let att = build_mcp_attachment_for_run(
            Path::new("/opt/vhp/bin/clipnic"),
            Path::new("/vault/studio-vault"),
            Some("launch-demo"),
            Some(Path::new("/run/user/1000/vhp.sock")),
            EngineKind::Codex,
        );
        assert_eq!(att.name, STUDIO_MCP_SERVER_NAME);
        assert_eq!(att.command, PathBuf::from("/opt/vhp/bin/clipnic"));
        assert_eq!(
            att.args,
            vec![
                "mcp",
                "--transport",
                "stdio",
                "--vault",
                "/vault/studio-vault",
                "--project",
                "launch-demo"
            ]
        );
        assert_eq!(
            att.env.get("CLIPNIC_CALLER_PROVIDER").map(String::as_str),
            Some("codex")
        );
        assert_eq!(
            att.env.get("CLIPNIC_VAULT").map(String::as_str),
            Some("/vault/studio-vault")
        );
        assert_eq!(
            att.env.get("CLIPNIC_SOCK").map(String::as_str),
            Some("/run/user/1000/vhp.sock")
        );
        assert_eq!(
            att.env.get("CLIPNIC_PROJECT").map(String::as_str),
            Some("launch-demo")
        );
        assert_eq!(
            binary_dir_for_prepend_path(Path::new("/opt/vhp/bin/clipnic")),
            Some(PathBuf::from("/opt/vhp/bin"))
        );
        assert!(binary_dir_for_prepend_path(Path::new("./clipnic")).is_none());
        assert!(binary_dir_for_prepend_path(Path::new("target/debug/clipnic")).is_none());
    }

    #[test]
    fn workflow_resolver_matches_two_and_three_digit_ids_and_large_multibyte_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let wf_dir = tmp.path().join("Workflows");
        fs::create_dir_all(&wf_dir).expect("create workflows");
        fs::write(
            wf_dir.join("WF-24-reference-to-remake.md"),
            "# WF-24\nRemake flow.",
        )
        .expect("write WF-24");

        // Create a > 64 KiB skill whose 65,536th byte splits a 4-byte emoji.
        let skill_dir = tmp.path().join("Skills").join("large-utf8");
        fs::create_dir_all(&skill_dir).expect("create skill dir");
        let mut big = "a".repeat(65_534);
        big.push('🎬');
        big.push_str("trailing");
        fs::write(skill_dir.join("SKILL.md"), big).expect("write big skill");

        let wf = resolve_explicit_slash_or_action(tmp.path(), "/WF-024 go")
            .expect("WF-024 should resolve WF-24-reference-to-remake.md");
        assert_eq!(wf.slug, "WF-24-reference-to-remake");
        assert_eq!(wf.remaining_user_text, "go");

        let large = resolve_explicit_slash_or_action(tmp.path(), "/large-utf8 run")
            .expect("large multibyte SKILL.md should decode cleanly at cap boundary");
        assert!(large.markdown.chars().count() <= MAX_RESOLVED_SKILL_CHARS);
    }

    #[test]
    fn enriches_huashu_best_one_domain_queries_and_maps_skill_routes_cleanly() {
        let launch =
            enrich_studio_query("Build a kinetic promo motion video with GSAP alpha overlay");
        assert!(launch.contains("launch film"));
        assert!(launch.contains("gsap"));

        let art = enrich_studio_query("Direct a painterly art history scene");
        assert!(art.contains("huashu art motion"));

        let explainer = enrich_studio_query("Make a 3b1b and kurzgesagt whiteboard explainer");
        assert!(explainer.contains("huashu explainer composer"));

        let design = enrich_studio_query("Export an editable pptx pitch deck and ui mockup");
        assert!(design.contains("huashu design"));
        assert!(design.contains("specimens"));

        // Anti-slideshow checks mentioning "static slides" must not expand into huashu-design cues.
        let anti_slide = enrich_studio_query("Check static slides for anti-slideshow issues");
        assert!(!anti_slide.contains("pptx"));

        let nuwa = enrich_studio_query("Distill a thinker persona and mental models");
        assert!(nuwa.contains("nuwa director distiller"));

        let darwin = enrich_studio_query("Benchmark and evolve this skill with a blind judge");
        assert!(darwin.contains("darwin skill"));

        let hybrid_optics = enrich_studio_query(
            "Direct a shot-by-shot launch showcase with Higgsfield camera optics and mixed-media cutaways",
        );
        assert!(hybrid_optics.contains("hybrid directors cut"));
        assert!(hybrid_optics.contains("camera optics"));
        assert!(hybrid_optics.contains("higgsfield"));

        let hybrid_cut = enrich_studio_query("Build an all-in-one hybrid director's cut");
        assert!(hybrid_cut.contains("hybrid directors cut"));
        assert!(hybrid_cut.contains("shot by shot"));
        assert!(hybrid_cut.contains("mixed media"));

        // Ensure existing Huashu launch film queries stay undisturbed.
        assert!(!launch.contains("hybrid directors cut"));

        for slug in [
            "hybrid-directors-cut",
            "huashu-launch-film",
            "huashu-art-motion-director",
            "huashu-explainer-composer",
            "huashu-anti-slideshow-qa",
            "huashu-design",
            "nuwa-director-distiller",
            "darwin-skill",
        ] {
            let rec = CapabilityRouteRecord {
                capability_id: format!("skill:{slug}"),
                kind: "skill".to_owned(),
                title: slug.to_owned(),
                summary: format!("Summary for {slug}"),
                license: "MIT".to_owned(),
                source_path: format!("Skills/{slug}/SKILL.md"),
                keywords: vec![slug.to_owned()],
                status: "active".to_owned(),
                priority: 88,
                updated_at: "2026-12-14T00:00:00Z".to_owned(),
            };
            let mapped = route_record_to_skill(&rec).expect("map skill route");
            assert_eq!(mapped.slug, slug);
            assert_eq!(mapped.uri, format!("skill://clipnic/skill/{slug}"));
        }
    }

    #[test]
    fn strip_md_extension_ci_handles_multibyte_utf8_without_panicking() {
        assert_eq!(strip_md_extension_ci("WF-中a"), "WF-中a");
        assert_eq!(strip_md_extension_ci("中.MD"), "中");
        assert_eq!(strip_md_extension_ci("aéé"), "aéé");
        assert_eq!(strip_md_extension_ci(".md"), ".md");
    }

    #[test]
    fn slash_resolver_scans_past_leading_mentions_without_matching_mid_sentence_slashes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let skill_dir = tmp.path().join("Skills").join("huashu-launch-film");
        fs::create_dir_all(&skill_dir).expect("create skill dir");
        fs::write(
            skill_dir.join("SKILL.md"),
            "# Huashu Launch Film\nBuild a kinetic product launch film.",
        )
        .expect("write skill");

        let wf_dir = tmp.path().join("Workflows");
        fs::create_dir_all(&wf_dir).expect("create workflows dir");
        fs::write(
            wf_dir.join("WF-26-launch-film.md"),
            "# WF-26\nLaunch film workflow.",
        )
        .expect("write workflow");

        // Leading agent ID mention + slash skill.
        let by_id = resolve_explicit_slash_or_action(
            tmp.path(),
            "@motion /huashu-launch-film build a 30s reveal",
        )
        .expect("resolve after @motion");
        assert_eq!(by_id.kind, ResolvedSkillKind::Skill);
        assert_eq!(by_id.slug, "huashu-launch-film");
        assert_eq!(by_id.remaining_user_text, "build a 30s reveal");

        // Leading display name mention + slash skill.
        let by_name = resolve_explicit_slash_or_action(
            tmp.path(),
            "@Dash /huashu-launch-film animate hero card",
        )
        .expect("resolve after @Dash");
        assert_eq!(by_name.slug, "huashu-launch-film");
        assert_eq!(by_name.remaining_user_text, "animate hero card");

        // Multiple leading mentions and trailing mention punctuation.
        let multi = resolve_explicit_slash_or_action(
            tmp.path(),
            "  @Dash, @Lens: /huashu-launch-film ship cut  ",
        )
        .expect("resolve after multiple leading mentions");
        assert_eq!(multi.slug, "huashu-launch-film");
        assert_eq!(multi.remaining_user_text, "ship cut");

        // Leading mentions + workflow slash command.
        let wf = resolve_explicit_slash_or_action(tmp.path(), "@Dash @Scout /WF-26 run launch")
            .expect("resolve workflow after leading mentions");
        assert_eq!(wf.kind, ResolvedSkillKind::Workflow);
        assert_eq!(wf.slug, "WF-26-launch-film");
        assert_eq!(wf.remaining_user_text, "run launch");

        // Leading mention + explicit skill URI.
        let uri = resolve_explicit_slash_or_action(
            tmp.path(),
            "@Dash skill://clipnic/skill/huashu-launch-film",
        )
        .expect("resolve skill URI after leading mention");
        assert_eq!(uri.slug, "huashu-launch-film");
        assert_eq!(uri.remaining_user_text, "");

        // Mid-sentence slashes, paths, bare mentions, invalid mentions, and traversal must return None.
        for non_match in [
            "@Dash",
            "@Dash @Lens",
            "please /huashu-launch-film now",
            "@Dash please /huashu-launch-film now",
            "@Dash inspect /etc/passwd and /huashu-launch-film",
            "@ /huashu-launch-film",
            "@foo/bar /huashu-launch-film",
            "@Dash /../../../etc/passwd",
            "@motion /../Projects/Active/secret.md",
        ] {
            assert!(
                resolve_explicit_slash_or_action(tmp.path(), non_match).is_none(),
                "must not resolve non-leading or hostile slash input: {non_match:?}"
            );
        }
    }
}
