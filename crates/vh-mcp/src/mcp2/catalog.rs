//! Partition A skill catalog (SEP-2640), resource catalog, and safe bounded file I/O.
//!
//! Enforces Two-Partition trust boundaries (`TrustedStudio` only for `skills/*`),
//! pre-stat lexical containment, symlink refusal, `O_NOFOLLOW | O_NONBLOCK` +
//! `S_ISREG` non-blocking reads, 512 KiB size caps, and zero host path leaks.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::Read as _;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vh_core::ProjectSlug;
use crate::{ReadOnlyLedgerOpen, open_ledger_for_read};
use vh_timeline::TimelineHistory;
use vh_vault::{StudioVault, TrustTier, classify_trust_tier};

use super::{MAX_RESOURCE_BYTES, McpServerState, SERVER_VERSION};

/// Error returned when reading a vault file or resolving an MCP resource URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceError {
    InvalidUri(&'static str),
    NotFound,
    Unreadable(&'static str),
}

/// Partition A skill entry advertised via `skills/list` and fetched via `skills/get`.
#[derive(Debug, Clone)]
pub struct SkillEntry {
    pub uri: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub category: String,
    pub rel_path: Option<String>,
    pub synthesized_content: Option<String>,
}

/// Metadata entry advertised via `resources/list`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceDescriptor {
    pub uri: String,
    pub name: String,
    pub description: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
}

/// Resolved resource payload returned by `resources/read`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceContent {
    pub uri: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub text: String,
}

/// Parsed claim entry from `references/claim-ledger.md`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimEntry {
    pub id: String,
    pub rq: String,
    pub claim: String,
    pub confidence: String,
    pub verdict: String,
    pub second_source: String,
}

/// Converts a display name or filename stem into a clean URL-safe lowercase slug.
pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_hyphen = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_hyphen = false;
        } else if !out.is_empty() && !prev_hyphen {
            out.push('-');
            prev_hyphen = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "item".to_owned()
    } else {
        out
    }
}

/// Strips em/en dashes and clamps a terse description to `max_chars` (single line).
pub fn sanitize_description(raw: &str, max_chars: usize) -> String {
    let collapsed: String = raw
        .replace(['\u{2013}', '\u{2014}'], "-")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

/// Validates a relative path lexically (no traversal, no root, no NUL, no backslash).
pub fn normalize_safe_rel_path(raw: &str) -> Result<PathBuf, ResourceError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 300
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
        || trimmed.starts_with('~')
    {
        return Err(ResourceError::InvalidUri("invalid_path"));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("..") || lower.contains("%2e") {
        return Err(ResourceError::InvalidUri("invalid_path"));
    }

    let mut clean = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => {
                if seg.is_empty() {
                    return Err(ResourceError::InvalidUri("invalid_path"));
                }
                clean.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(ResourceError::InvalidUri("invalid_path"));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(ResourceError::InvalidUri("invalid_path"));
    }
    Ok(clean)
}

/// Checks lexical containment and ensures zero symlink components exist from
/// `root` down through `rel`, then opens with `O_NOFOLLOW | O_NONBLOCK` and
/// verifies `S_ISREG` before reading at most `max_bytes` UTF-8 bytes.
pub fn read_regular_file_bounded(
    root: &Path,
    rel: &Path,
    max_bytes: usize,
) -> Result<String, ResourceError> {
    // Lexical check before any stat call (prevents existence oracles).
    for comp in rel.components() {
        if !matches!(comp, Component::Normal(_) | Component::CurDir) {
            return Err(ResourceError::InvalidUri("path_escapes_root"));
        }
    }
    if rel.as_os_str().is_empty() {
        return Err(ResourceError::InvalidUri("empty_path"));
    }

    let root_meta = std::fs::symlink_metadata(root).map_err(|_| ResourceError::NotFound)?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(ResourceError::Unreadable("invalid_root"));
    }

    let mut cursor = root.to_path_buf();
    for comp in rel.components() {
        if let Component::Normal(seg) = comp {
            cursor.push(seg);
            let meta = std::fs::symlink_metadata(&cursor).map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    ResourceError::NotFound
                } else {
                    ResourceError::Unreadable("stat_failed")
                }
            })?;
            if meta.file_type().is_symlink() {
                return Err(ResourceError::Unreadable("symlink_refused"));
            }
        }
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }

    let file: File = opts.open(&cursor).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ResourceError::NotFound
        } else {
            ResourceError::Unreadable("open_refused")
        }
    })?;

    // Check fstat on the opened descriptor so FIFOs, sockets, and dirs never block or slip through.
    let fd_meta = file
        .metadata()
        .map_err(|_| ResourceError::Unreadable("fstat_failed"))?;
    if !fd_meta.file_type().is_file() {
        return Err(ResourceError::Unreadable("not_regular_file"));
    }

    let cap = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if fd_meta.len() > cap {
        return Err(ResourceError::Unreadable("file_too_large"));
    }

    let mut buf = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|_| ResourceError::Unreadable("read_failed"))?;
    if buf.len() > max_bytes {
        return Err(ResourceError::Unreadable("file_too_large"));
    }

    let text = String::from_utf8(buf).map_err(|_| ResourceError::Unreadable("invalid_utf8"))?;
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

fn is_regular_non_symlink_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.file_type().is_file())
}

fn is_regular_non_symlink_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.file_type().is_dir())
}

fn extract_description_from_markdown(text: &str, fallback: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut start_body = 0usize;
    if lines.first().is_some_and(|l| l.trim() == "---") {
        let mut idx = 1usize;
        while idx < lines.len() {
            let line = lines[idx];
            if line.trim() == "---" {
                start_body = idx + 1;
                break;
            }
            if let Some(rest) = line.strip_prefix("description:") {
                let val = rest.trim().trim_matches('"').trim_matches('\'');
                if !val.is_empty() && val != ">" && val != "|" {
                    return sanitize_description(val, 220);
                }
                if val == ">" || val == "|" {
                    let mut folded = Vec::new();
                    let mut j = idx + 1;
                    while j < lines.len() && (lines[j].starts_with(' ') || lines[j].starts_with('\t'))
                    {
                        let part = lines[j].trim();
                        if !part.is_empty() {
                            folded.push(part);
                        }
                        j += 1;
                    }
                    if !folded.is_empty() {
                        return sanitize_description(&folded.join(" "), 220);
                    }
                }
            }
            idx += 1;
        }
    }

    for line in &lines[start_body..] {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("<!--")
            || trimmed.starts_with("---")
        {
            continue;
        }
        return sanitize_description(trimmed, 220);
    }

    sanitize_description(fallback, 220)
}

fn synthesize_harness_guide(harness: &str) -> String {
    match harness {
        "claude-code" => concat!(
            "# Clipnic Harness Guide: Claude Code\n\n",
            "Connect over stateless MCP 2.0 (2026-07-28) via `clipnic-mcp --transport stdio` ",
            "or loopback HTTP `http://127.0.0.1:8765/mcp`.\n\n",
            "- Call `server/discover` and `studio_route_capability` before editing.\n",
            "- Use `studio_brain_query` for Partition A rules and `studio_timeline` with CAS `expected_revision`.\n",
            "- Never bypass `studio_approval` gates for publish, spend, destructive or code-running actions. Only a person in the Clipnic window can approve them.\n",
        )
        .to_owned(),
        "codex" => concat!(
            "# Clipnic Harness Guide: Codex\n\n",
            "Operate Clipnic through the 12 deep-module MCP 2.0 tools.\n\n",
            "- Foreground `studio_task` waits clamp to 55s when `CLIPNIC_CALLER_PROVIDER=codex`.\n",
            "- Stage multi-op edits via `studio_timeline_suggest` or apply atomically with `studio_timeline`.\n",
            "- Keep all media paths confined to the active project directory.\n",
        )
        .to_owned(),
        _ => concat!(
            "# Clipnic Harness Guide: Antigravity (AGY)\n\n",
            "Use stateless MCP 2.0 discovery (`server/discover`), Partition A `skills/*`, ",
            "and Hybrid Brainstein RAG (`studio_brain_query`) before production edits.\n\n",
            "- Foreground `studio_task` waits clamp to 150s when `CLIPNIC_CALLER_PROVIDER=agy`.\n",
            "- Inspect footage with `studio_look_at_shot` and read compact `media://<id>/probe` handles.\n",
            "- Enforce `LocalReversibleOnly` authority on autonomous decisions.\n",
        )
        .to_owned(),
    }
}

/// Builds the complete Partition A (`TrustedStudio`) skill catalog for `skills/list` and `skills/get`.
///
/// Strictly refuses symlinks and never exposes anything from `Projects/` or `.raw/`.
pub fn build_skill_catalog(vault: &StudioVault) -> Vec<SkillEntry> {
    let root = vault.root();
    let mut skills = Vec::new();
    let mut used_names = BTreeSet::new();

    // 1. Canonical root SKILL.md
    let root_rel = "SKILL.md";
    if classify_trust_tier(root_rel) == TrustTier::TrustedStudio
        && is_regular_non_symlink_file(&root.join(root_rel))
    {
        let desc = read_regular_file_bounded(root, Path::new(root_rel), 16_384).map_or_else(
            |_| "Canonical Clipnic studio brain skill and routing contract.".to_owned(),
            |text| {
                extract_description_from_markdown(
                    &text,
                    "Canonical Clipnic studio brain skill and routing contract.",
                )
            },
        );
        used_names.insert("clipnic".to_owned());
        skills.push(SkillEntry {
            uri: "skill://clipnic/SKILL.md".to_owned(),
            name: "clipnic".to_owned(),
            version: SERVER_VERSION.to_owned(),
            description: desc,
            category: "root".to_owned(),
            rel_path: Some(root_rel.to_owned()),
            synthesized_content: None,
        });
    }

    // 2. Harness guides: claude-code, codex, agy
    let harnesses: [(&str, &[&str], &str); 3] = [
        (
            "claude-code",
            &["CLAUDE.md"],
            "Claude Code harness instructions for Clipnic MCP 2.0.",
        ),
        (
            "codex",
            &["CODEX.md", "AGENTS.md"],
            "Codex harness instructions for Clipnic MCP 2.0.",
        ),
        (
            "agy",
            &["GEMINI.md"],
            "Antigravity (AGY) harness instructions for Clipnic MCP 2.0.",
        ),
    ];

    for (harness_id, candidates, fallback_desc) in harnesses {
        let matched_rel = candidates.iter().copied().find(|rel| {
            classify_trust_tier(rel) == TrustTier::TrustedStudio
                && is_regular_non_symlink_file(&root.join(rel))
        });

        let (rel_path, synthesized, desc) = if let Some(rel) = matched_rel {
            let desc = read_regular_file_bounded(root, Path::new(rel), 16_384).map_or_else(
                |_| sanitize_description(fallback_desc, 220),
                |text| extract_description_from_markdown(&text, fallback_desc),
            );
            (Some(rel.to_owned()), None, desc)
        } else {
            (
                None,
                Some(synthesize_harness_guide(harness_id)),
                sanitize_description(fallback_desc, 220),
            )
        };

        used_names.insert(harness_id.to_owned());
        skills.push(SkillEntry {
            uri: format!("skill://clipnic/harnesses/{harness_id}.md"),
            name: harness_id.to_owned(),
            version: SERVER_VERSION.to_owned(),
            description: desc,
            category: "harness".to_owned(),
            rel_path,
            synthesized_content: synthesized,
        });
    }

    // 3. ALL Skills/*/SKILL.md (Partition A)
    let skills_dir = root.join("Skills");
    if is_regular_non_symlink_dir(&skills_dir)
        && let Ok(entries) = std::fs::read_dir(&skills_dir)
    {
        let mut dir_names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|ft| !ft.is_symlink() && ft.is_dir()))
            .filter_map(|e| e.file_name().to_str().map(ToOwned::to_owned))
            .collect();
        dir_names.sort();

        for dir_name in dir_names {
            let rel_path = format!("Skills/{dir_name}/SKILL.md");
            if classify_trust_tier(&rel_path) != TrustTier::TrustedStudio {
                continue;
            }
            if !is_regular_non_symlink_file(&root.join(&rel_path)) {
                continue;
            }
            let fallback = format!("Studio production skill: {dir_name}.");
            let desc = read_regular_file_bounded(root, Path::new(&rel_path), 16_384)
                .map_or_else(|_| sanitize_description(&fallback, 220), |t| {
                    extract_description_from_markdown(&t, &fallback)
                });
            let base_name = slugify(&dir_name);
            let name = if used_names.insert(base_name.clone()) {
                base_name
            } else {
                let disambig = format!("skills/{dir_name}");
                used_names.insert(disambig.clone());
                disambig
            };
            skills.push(SkillEntry {
                uri: format!("skill://clipnic/skills/{dir_name}"),
                name,
                version: SERVER_VERSION.to_owned(),
                description: desc,
                category: "skill".to_owned(),
                rel_path: Some(rel_path),
                synthesized_content: None,
            });
        }
    }

    // 4. ALL Workflows/WF-*.md (Partition A)
    let wf_dir = root.join("Workflows");
    if is_regular_non_symlink_dir(&wf_dir)
        && let Ok(entries) = std::fs::read_dir(&wf_dir)
    {
        let mut stems: Vec<(String, String)> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|ft| !ft.is_symlink() && ft.is_file()))
            .filter_map(|e| {
                let fname = e.file_name().to_str()?.to_owned();
                if fname.starts_with("WF-")
                    && Path::new(&fname)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                {
                    let stem = Path::new(&fname)
                        .file_stem()
                        .and_then(|s| s.to_str())?
                        .to_owned();
                    Some((stem, fname))
                } else {
                    None
                }
            })
            .collect();
        stems.sort_by(|a, b| a.0.cmp(&b.0));

        for (stem, fname) in stems {
            let rel_path = format!("Workflows/{fname}");
            if classify_trust_tier(&rel_path) != TrustTier::TrustedStudio {
                continue;
            }
            let fallback = format!("Studio workflow: {stem}.");
            let desc = read_regular_file_bounded(root, Path::new(&rel_path), 16_384)
                .map_or_else(|_| sanitize_description(&fallback, 220), |t| {
                    extract_description_from_markdown(&t, &fallback)
                });
            let base_name = slugify(&stem);
            let name = if used_names.insert(base_name.clone()) {
                base_name
            } else {
                let disambig = format!("workflows/{stem}");
                used_names.insert(disambig.clone());
                disambig
            };
            skills.push(SkillEntry {
                uri: format!("skill://clipnic/workflows/{stem}"),
                name,
                version: SERVER_VERSION.to_owned(),
                description: desc,
                category: "workflow".to_owned(),
                rel_path: Some(rel_path),
                synthesized_content: None,
            });
        }
    }

    // 5. ALL AI Team/Agents/*/AGENT.md (Partition A)
    let agents_dir = root.join("AI Team").join("Agents");
    if is_regular_non_symlink_dir(&root.join("AI Team"))
        && is_regular_non_symlink_dir(&agents_dir)
        && let Ok(entries) = std::fs::read_dir(&agents_dir)
    {
        let mut dir_names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|ft| !ft.is_symlink() && ft.is_dir()))
            .filter_map(|e| e.file_name().to_str().map(ToOwned::to_owned))
            .collect();
        dir_names.sort();

        for dir_name in dir_names {
            let rel_path = format!("AI Team/Agents/{dir_name}/AGENT.md");
            if classify_trust_tier(&rel_path) != TrustTier::TrustedStudio {
                continue;
            }
            if !is_regular_non_symlink_file(&root.join(&rel_path)) {
                continue;
            }
            let slug = slugify(&dir_name);
            let fallback = format!("AI Team specialist role: {dir_name}.");
            let desc = read_regular_file_bounded(root, Path::new(&rel_path), 16_384)
                .map_or_else(|_| sanitize_description(&fallback, 220), |t| {
                    extract_description_from_markdown(&t, &fallback)
                });
            let name = if used_names.insert(slug.clone()) {
                slug.clone()
            } else {
                let disambig = format!("agent-{slug}");
                used_names.insert(disambig.clone());
                disambig
            };
            skills.push(SkillEntry {
                uri: format!("skill://clipnic/agents/{slug}"),
                name,
                version: SERVER_VERSION.to_owned(),
                description: desc,
                category: "agent".to_owned(),
                rel_path: Some(rel_path),
                synthesized_content: None,
            });
        }
    }

    skills
}

/// Reads the markdown content for a Partition A `SkillEntry`.
pub fn read_skill_content(vault: &StudioVault, entry: &SkillEntry) -> Result<String, ResourceError> {
    if let Some(ref rel) = entry.rel_path {
        if classify_trust_tier(rel) != TrustTier::TrustedStudio {
            return Err(ResourceError::Unreadable("untrusted_partition"));
        }
        return read_regular_file_bounded(vault.root(), Path::new(rel), MAX_RESOURCE_BYTES);
    }
    entry
        .synthesized_content
        .clone()
        .ok_or(ResourceError::NotFound)
}

/// Parses rows from `references/claim-ledger.md` safely.
pub fn parse_claim_ledger(vault: &StudioVault) -> Vec<ClaimEntry> {
    let Ok(text) = read_regular_file_bounded(
        vault.root(),
        Path::new("references/claim-ledger.md"),
        MAX_RESOURCE_BYTES,
    ) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') {
            continue;
        }
        let inner = trimmed.trim_start_matches('|').trim_end_matches('|');
        let cells: Vec<&str> = inner.split('|').map(str::trim).collect();
        if cells.len() < 6 {
            continue;
        }
        let id = cells[0];
        if id.is_empty() || id == "#" || id.chars().all(|c| c == '-' || c == ':') {
            continue;
        }
        out.push(ClaimEntry {
            id: id.to_owned(),
            rq: cells[1].to_owned(),
            claim: sanitize_description(cells[2], 1_000),
            confidence: cells[3].to_owned(),
            verdict: cells[4].to_owned(),
            second_source: cells[5].to_owned(),
        });
    }
    out
}

/// Parses source records from `references/source-ledger.json` (or falls back to
/// `references/source-ledger.md` when JSON is absent).
pub fn parse_source_ledger(vault: &StudioVault) -> Vec<Value> {
    if let Ok(raw) = read_regular_file_bounded(
        vault.root(),
        Path::new("references/source-ledger.json"),
        MAX_RESOURCE_BYTES,
    ) && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
        && let Some(arr) = parsed.get("sources").and_then(Value::as_array)
    {
        return arr.clone();
    }

    if let Ok(raw) = read_regular_file_bounded(
        vault.root(),
        Path::new("references/source-ledger.md"),
        MAX_RESOURCE_BYTES,
    ) {
        let mut out = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with('|') {
                continue;
            }
            let inner = trimmed.trim_start_matches('|').trim_end_matches('|');
            let cells: Vec<&str> = inner.split('|').map(str::trim).collect();
            if cells.len() >= 3
                && !cells[0].is_empty()
                && !cells[0].eq_ignore_ascii_case("id")
                && !cells[0].chars().all(|c| c == '-' || c == ':')
            {
                out.push(json!({
                    "id": cells[0],
                    "title": cells[1],
                    "url": cells[2],
                }));
            }
        }
        return out;
    }

    Vec::new()
}

fn note_mime_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?;
    if ext.eq_ignore_ascii_case("md") {
        Some("text/markdown")
    } else if path.starts_with("Templates") && ext.eq_ignore_ascii_case("json") {
        Some("application/json")
    } else {
        None
    }
}

fn collect_note_rel_paths(
    vault_root: &Path,
    rel_prefix: &str,
    max_entries: usize,
    out: &mut Vec<String>,
) {
    let start_dir = vault_root.join(rel_prefix);
    if !is_regular_non_symlink_dir(&start_dir) {
        return;
    }
    let mut stack = vec![(start_dir, rel_prefix.to_owned())];
    while let Some((dir, prefix)) = stack.pop() {
        if out.len() >= max_entries {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<(String, PathBuf, bool)> = rd
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let ft = entry.file_type().ok()?;
                if !ft.is_dir() && !ft.is_file() {
                    return None;
                }
                let name = entry.file_name().to_str()?.to_owned();
                if name.starts_with('.') {
                    return None;
                }
                Some((name, entry.path(), ft.is_dir()))
            })
            .collect();
        children.sort_by(|a, b| a.0.cmp(&b.0));

        let mut subdirs = Vec::new();
        for (name, path, is_dir) in children {
            let rel = format!("{prefix}/{name}");
            if is_dir {
                subdirs.push((path, rel));
            } else if note_mime_type(Path::new(&rel)).is_some() {
                out.push(rel);
                if out.len() >= max_entries {
                    break;
                }
            }
        }
        subdirs.reverse();
        stack.extend(subdirs);
    }
}

/// Builds the complete resource descriptor catalog advertised via `resources/list`.
pub fn build_resource_catalog(state: &McpServerState) -> Vec<ResourceDescriptor> {
    let vault = &state.vault;
    let root = vault.root();
    let mut resources = Vec::new();

    if is_regular_non_symlink_file(&root.join("wiki/hot.md")) {
        resources.push(ResourceDescriptor {
            uri: "vault://hot".to_owned(),
            name: "hot".to_owned(),
            description: "Hot cache entry point for Clipnic studio vault.".to_owned(),
            mime_type: "text/markdown".to_owned(),
        });
    }
    if is_regular_non_symlink_file(&root.join("wiki/index.md")) {
        resources.push(ResourceDescriptor {
            uri: "vault://index".to_owned(),
            name: "index".to_owned(),
            description: "Master index of Clipnic studio vault wiki notes.".to_owned(),
            mime_type: "text/markdown".to_owned(),
        });
    }

    // Vault notes inside trusted directories
    let mut note_paths = Vec::new();
    for dir in ["Templates", "wiki"] {
        collect_note_rel_paths(root, dir, 200, &mut note_paths);
    }
    for rel in note_paths {
        let name = Path::new(&rel)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("note")
            .to_owned();
        resources.push(ResourceDescriptor {
            uri: format!("vault://notes/{rel}"),
            name,
            description: format!("Studio vault note: {rel}"),
            mime_type: note_mime_type(Path::new(&rel))
                .unwrap_or("text/markdown")
                .to_owned(),
        });
    }

    // Design Craft notes
    let mut design_paths = Vec::new();
    collect_note_rel_paths(root, "Design Craft", 100, &mut design_paths);
    for rel in design_paths {
        let stripped = rel.strip_prefix("Design Craft/").unwrap_or(&rel);
        let name = Path::new(stripped)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("design")
            .to_owned();
        resources.push(ResourceDescriptor {
            uri: format!("vault://design/{stripped}"),
            name,
            description: format!("Design Craft reference: {stripped}"),
            mime_type: "text/markdown".to_owned(),
        });
    }

    // Skills (Partition A)
    for skill in build_skill_catalog(vault) {
        resources.push(ResourceDescriptor {
            uri: skill.uri,
            name: skill.name,
            description: skill.description,
            mime_type: "text/markdown".to_owned(),
        });
    }

    // Claims
    for claim in parse_claim_ledger(vault) {
        resources.push(ResourceDescriptor {
            uri: format!("claim://{}", claim.id),
            name: claim.id.clone(),
            description: sanitize_description(&claim.claim, 180),
            mime_type: "application/json".to_owned(),
        });
    }

    // Sources
    for src in parse_source_ledger(vault) {
        if let Some(id) = src.get("id").and_then(Value::as_str) {
            let title = src
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Cited source");
            resources.push(ResourceDescriptor {
                uri: format!("source://{id}"),
                name: id.to_owned(),
                description: sanitize_description(title, 180),
                mime_type: "application/json".to_owned(),
            });
        }
    }

    // Projects from ledger
    if let ReadOnlyLedgerOpen::ReadWrite(ledger) | ReadOnlyLedgerOpen::ReadOnly(ledger) =
        open_ledger_for_read(&vault.ledger_path())
        && let Ok(projects) = ledger.list_projects()
    {
        for proj in projects {
            let slug = proj.slug.as_str();
            resources.push(ResourceDescriptor {
                uri: format!("project://{slug}/summary"),
                name: format!("{slug}-summary"),
                description: format!("Ledger summary for project {slug}."),
                mime_type: "application/json".to_owned(),
            });
            resources.push(ResourceDescriptor {
                uri: format!("project://{slug}/timeline"),
                name: format!("{slug}-timeline"),
                description: format!("Timeline summary for project {slug}."),
                mime_type: "application/json".to_owned(),
            });
        }
    }

    // Media handles
    for handle in state.list_media_handles() {
        resources.push(ResourceDescriptor {
            uri: format!("media://{}/probe", handle.media_id),
            name: handle.media_id.clone(),
            description: format!("Media probe handle for {}.", handle.rel_path),
            mime_type: "application/json".to_owned(),
        });
    }

    resources
}

/// Validates a resource URI syntactically before any disk lookup.
pub fn validate_resource_uri(uri: &str) -> Result<(), ResourceError> {
    if uri.is_empty() || uri.len() > 300 {
        return Err(ResourceError::InvalidUri("invalid_uri"));
    }
    let lower = uri.to_ascii_lowercase();
    if uri.contains("..")
        || lower.contains("%2e")
        || uri.contains('\\')
        || uri.contains('\0')
        || uri.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(ResourceError::InvalidUri("invalid_uri"));
    }
    Ok(())
}

/// Reads a single MCP resource URI safely with zero host-path leakage.
pub fn read_resource(state: &McpServerState, uri: &str) -> Result<ResourceContent, ResourceError> {
    validate_resource_uri(uri)?;
    let vault = &state.vault;
    let root = vault.root();

    if uri == "vault://hot" {
        let text = read_regular_file_bounded(root, Path::new("wiki/hot.md"), MAX_RESOURCE_BYTES)?;
        return Ok(ResourceContent {
            uri: uri.to_owned(),
            mime_type: "text/markdown".to_owned(),
            text,
        });
    }

    if uri == "vault://index" {
        let text =
            read_regular_file_bounded(root, Path::new("wiki/index.md"), MAX_RESOURCE_BYTES)?;
        return Ok(ResourceContent {
            uri: uri.to_owned(),
            mime_type: "text/markdown".to_owned(),
            text,
        });
    }

    // Keep the original citation URI in the response, including the heading.
    let base = uri.split_once('#').map_or(uri, |(path, _)| path);
    let target_rel = if let Some(rest) = base.strip_prefix("vault://notes/") {
        let rel = normalize_safe_rel_path(rest)?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let allowed_top = ["wiki/", "Skills/", "Workflows/", "AI Team/", "Templates/"];
        Some(if allowed_top.iter().any(|p| rel_str.starts_with(p)) {
            rel
        } else {
            PathBuf::from("wiki").join(&rel)
        })
    } else {
        base.strip_prefix("vault://")
            .filter(|path| vh_vault::classify_trust_tier(path) == vh_vault::TrustTier::TrustedStudio)
            .map(normalize_safe_rel_path)
            .transpose()?
    };
    if let Some(target_rel) = target_rel {
        let mime_type =
            note_mime_type(&target_rel).ok_or(ResourceError::InvalidUri("invalid_uri"))?;
        let text = read_regular_file_bounded(root, &target_rel, MAX_RESOURCE_BYTES)?;
        return Ok(ResourceContent {
            uri: uri.to_owned(),
            mime_type: mime_type.to_owned(),
            text,
        });
    }

    if let Some(rest) = uri.strip_prefix("vault://design/") {
        let rel = normalize_safe_rel_path(rest)?;
        let target_rel = PathBuf::from("Design Craft").join(rel);
        let text = read_regular_file_bounded(root, &target_rel, MAX_RESOURCE_BYTES)?;
        return Ok(ResourceContent {
            uri: uri.to_owned(),
            mime_type: "text/markdown".to_owned(),
            text,
        });
    }

    if uri.starts_with("skill://") {
        let catalog = build_skill_catalog(vault);
        let matched = catalog
            .into_iter()
            .find(|s| s.uri == vh_core::compat::skill_uri(uri))
            .ok_or(ResourceError::NotFound)?;
        let text = read_skill_content(vault, &matched)?;
        return Ok(ResourceContent {
            uri: matched.uri,
            mime_type: "text/markdown".to_owned(),
            text,
        });
    }

    if let Some(claim_id) = uri.strip_prefix("claim://") {
        if claim_id.is_empty() || claim_id.contains('/') {
            return Err(ResourceError::InvalidUri("invalid_uri"));
        }
        let claim = parse_claim_ledger(vault)
            .into_iter()
            .find(|c| c.id.eq_ignore_ascii_case(claim_id))
            .ok_or(ResourceError::NotFound)?;
        let text = serde_json::to_string(&claim).map_err(|_| ResourceError::Unreadable("json"))?;
        return Ok(ResourceContent {
            uri: format!("claim://{}", claim.id),
            mime_type: "application/json".to_owned(),
            text,
        });
    }

    if let Some(source_id) = uri.strip_prefix("source://") {
        if source_id.is_empty() || source_id.contains('/') {
            return Err(ResourceError::InvalidUri("invalid_uri"));
        }
        let source = parse_source_ledger(vault)
            .into_iter()
            .find(|s| {
                s.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.eq_ignore_ascii_case(source_id))
            })
            .ok_or(ResourceError::NotFound)?;
        let text =
            serde_json::to_string(&source).map_err(|_| ResourceError::Unreadable("json"))?;
        return Ok(ResourceContent {
            uri: uri.to_owned(),
            mime_type: "application/json".to_owned(),
            text,
        });
    }

    if let Some(rest) = uri.strip_prefix("project://") {
        let Some((slug_raw, leaf)) = rest.split_once('/') else {
            return Err(ResourceError::InvalidUri("invalid_uri"));
        };
        let slug =
            ProjectSlug::parse(slug_raw).map_err(|_| ResourceError::InvalidUri("invalid_uri"))?;
        match leaf {
            "summary" => {
                let ledger = match open_ledger_for_read(&vault.ledger_path()) {
                    ReadOnlyLedgerOpen::ReadWrite(l) | ReadOnlyLedgerOpen::ReadOnly(l) => l,
                    ReadOnlyLedgerOpen::MissingOnReadOnlyVault
                    | ReadOnlyLedgerOpen::Unavailable => return Err(ResourceError::NotFound),
                };
                let project = ledger
                    .get_project(&slug)
                    .map_err(|_| ResourceError::NotFound)?;
                let artifacts = ledger.list_artifacts(&slug).unwrap_or_default();
                let reviews = ledger.list_reviews(&slug).unwrap_or_default();
                let scenes = ledger.list_scene_cards(&slug).unwrap_or_default();
                let approvals = ledger.list_approvals(&slug).unwrap_or_default();
                let payload = json!({
                    "slug": project.slug,
                    "title": project.title,
                    "kind": project.kind,
                    "stage": project.stage,
                    "vault_rel_path": format!("Projects/Active/{}", project.slug),
                    "artifact_count": artifacts.len(),
                    "review_count": reviews.len(),
                    "scene_count": scenes.len(),
                    "approval_count": approvals.len(),
                    "created_at": project.created_at,
                    "updated_at": project.updated_at,
                });
                let text = serde_json::to_string(&payload)
                    .map_err(|_| ResourceError::Unreadable("json"))?;
                return Ok(ResourceContent {
                    uri: uri.to_owned(),
                    mime_type: "application/json".to_owned(),
                    text,
                });
            }
            "timeline" => {
                let proj_dir = vault.project_dir(&slug);
                let hist = TimelineHistory::load_if_exists(&proj_dir)
                    .map_err(|_| ResourceError::Unreadable("invalid_timeline"))?
                    .ok_or(ResourceError::NotFound)?;
                let clips: Vec<Value> = hist
                    .current
                    .timeline
                    .video_clips
                    .iter()
                    .map(|c| {
                        let rel_asset = c
                            .asset_path
                            .strip_prefix(&proj_dir)
                            .map_or_else(
                                |_| {
                                    c.asset_path
                                        .file_name()
                                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                                },
                                |p| p.to_string_lossy().replace('\\', "/"),
                            );
                        json!({
                            "clip_id": c.clip_id,
                            "label": c.label,
                            "asset_rel_path": rel_asset,
                            "source_in_ms": c.source_in_ms,
                            "source_out_ms": c.source_out_ms,
                            "effective_duration_ms": c.effective_duration_ms(),
                        })
                    })
                    .collect();
                let payload = json!({
                    "project_slug": slug,
                    "revision": hist.current.revision,
                    "actor": hist.current.actor,
                    "summary": hist.current.summary,
                    "can_undo": hist.can_undo(),
                    "can_redo": hist.can_redo(),
                    "total_duration_ms": hist.current.timeline.total_duration_ms(),
                    "clip_count": hist.current.timeline.video_clips.len(),
                    "overlay_count": hist.current.timeline.overlays.len(),
                    "audio_track_count": hist.current.timeline.audio_tracks.len(),
                    "caption_count": hist.current.timeline.captions.len(),
                    "marker_count": hist.current.timeline.markers.len(),
                    "clips": clips,
                });
                let text = serde_json::to_string(&payload)
                    .map_err(|_| ResourceError::Unreadable("json"))?;
                return Ok(ResourceContent {
                    uri: uri.to_owned(),
                    mime_type: "application/json".to_owned(),
                    text,
                });
            }
            _ => return Err(ResourceError::NotFound),
        }
    }

    if let Some(rest) = uri.strip_prefix("media://") {
        let Some(media_id) = rest.strip_suffix("/probe") else {
            return Err(ResourceError::NotFound);
        };
        if media_id.is_empty() || media_id.contains('/') {
            return Err(ResourceError::InvalidUri("invalid_uri"));
        }
        let rec = state
            .get_media_handle(media_id)
            .ok_or(ResourceError::NotFound)?;
        let text = serde_json::to_string(&rec).map_err(|_| ResourceError::Unreadable("json"))?;
        return Ok(ResourceContent {
            uri: uri.to_owned(),
            mime_type: "application/json".to_owned(),
            text,
        });
    }

    Err(ResourceError::NotFound)
}
