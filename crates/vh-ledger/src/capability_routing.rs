//! Additive `SQLite` capability routing index and deterministic query router.
//!
//! Indexes vault governance catalogs (`wiki/governance/video-repo-catalog.md`)
//! and `Skills/*/SKILL.md` frontmatter alongside deterministic fallback seeds so
//! Clipnic agents can route requests to the right engine or skill without
//! extra LLM calls or nondeterminism.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use jiff::Timestamp;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{Ledger, LedgerError};

const CATALOG_REL_PATH: &str = "wiki/governance/video-repo-catalog.md";
/// The entry of the paid video call.
const PAID_VIDEO_ID: &str = "engine:google-flow";
/// The status of an entry that cannot be used now. Its summary says why.
const UNAVAILABLE: &str = "unavailable";
const FALLBACK_SOURCE_PATH: &str = "builtin:capability-routing-seed";
const MAX_VAULT_MARKDOWN_BYTES: u64 = 2 * 1024 * 1024;

const CREATE_CAPABILITY_ROUTING_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS capability_routing (
    capability_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    license TEXT NOT NULL,
    source_path TEXT NOT NULL,
    keywords_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'active',
    priority INTEGER NOT NULL DEFAULT 50,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_capability_routing_kind
    ON capability_routing(kind, status);
";

const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "any", "are", "as", "at", "be", "by", "can", "for", "from", "has", "have",
    "in", "into", "is", "it", "its", "of", "on", "or", "our", "out", "over", "per", "that", "the",
    "their", "this", "to", "use", "using", "via", "when", "will", "with", "without", "your",
];

/// A single routable capability (video engine, skill, workflow, or catalog repo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityRouteRecord {
    pub capability_id: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub license: String,
    pub source_path: String,
    pub keywords: Vec<String>,
    pub status: String,
    pub priority: i32,
    pub updated_at: String,
}

impl CapabilityRouteRecord {
    /// `false` for an entry that is listed only to say why it cannot be used.
    pub fn is_available(&self) -> bool {
        self.status != UNAVAILABLE
    }
}

/// Counts returned after syncing capability routes from a vault into `SQLite`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySyncSummary {
    pub catalog_entries: usize,
    pub skill_entries: usize,
    pub fallback_entries: usize,
    pub total_routes: usize,
}

/// Pure in-memory read-only capability router scanning `wiki/governance/video-repo-catalog.md`
/// and `Skills/*/SKILL.md` under `vault_root` alongside deterministic fallback seeds without
/// touching or creating any SQLite database or writing to the filesystem.
pub fn match_capability_routes_from_vault_read_only(
    vault_root: &Path,
    query: &str,
    limit: usize,
) -> Vec<CapabilityRouteRecord> {
    if limit == 0 {
        return Vec::new();
    }
    let now = Timestamp::now().to_string();
    let (routes_map, _, _, _) = collect_routes_from_vault_best_effort(vault_root, &now);
    let mut routes: Vec<CapabilityRouteRecord> = routes_map.into_values().collect();
    routes.iter_mut().for_each(mark_paid_video_off);
    routes.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.capability_id.cmp(&b.capability_id))
    });
    rank_capability_routes(routes, query, limit)
}

/// While the model of the paid video call is shut down, its entry is `unavailable` and says
/// why, whatever the vault or an index written by an older version says.
fn mark_paid_video_off(route: &mut CapabilityRouteRecord) {
    if route.capability_id != PAID_VIDEO_ID {
        return;
    }
    if let Some(why) = vh_core::paid_video::why_off() {
        UNAVAILABLE.clone_into(&mut route.status);
        route.priority = default_priority(&route.kind, &route.status);
        "Paid Veo Video (Switched Off)".clone_into(&mut route.title);
        "Proprietary (Switched Off)".clone_into(&mut route.license);
        route.summary = format!(
            "{why} Use skill:video-google-flow to plan shots offline for Google Flow, or import a \
             clip made elsewhere."
        );
    }
}

fn collect_routes_from_vault_checked(
    vault_root: &Path,
    now: &str,
) -> Result<(BTreeMap<String, CapabilityRouteRecord>, usize, usize, usize), LedgerError> {
    let mut routes: BTreeMap<String, CapabilityRouteRecord> = BTreeMap::new();
    let mut catalog_entries = 0_usize;
    let mut skill_entries = 0_usize;
    let mut fallback_entries = 0_usize;

    if is_regular_non_symlink_dir(vault_root) {
        let wiki_dir = vault_root.join("wiki");
        let governance_dir = vault_root.join("wiki/governance");
        let catalog_path = vault_root.join(CATALOG_REL_PATH);
        if is_regular_non_symlink_dir(&wiki_dir)
            && is_regular_non_symlink_dir(&governance_dir)
            && let Some(content) = read_bounded_vault_markdown(&catalog_path)?
        {
            for record in parse_catalog_markdown(&content, now) {
                if routes.insert(record.capability_id.clone(), record).is_none() {
                    catalog_entries += 1;
                }
            }
        }

        let skills_dir = vault_root.join("Skills");
        if is_regular_non_symlink_dir(&skills_dir) {
            let mut entries: Vec<(String, std::path::PathBuf)> = Vec::new();
            for entry_res in fs::read_dir(&skills_dir).map_err(vh_core::CoreError::Io)? {
                let entry = entry_res.map_err(vh_core::CoreError::Io)?;
                let file_type = entry.file_type().map_err(vh_core::CoreError::Io)?;
                if file_type.is_symlink() || !file_type.is_dir() {
                    continue;
                }
                let Some(dir_name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                entries.push((dir_name, entry.path()));
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));

            let mut seen_skill_ids: BTreeSet<String> = BTreeSet::new();
            for (dir_name, dir_path) in entries {
                let skill_file = dir_path.join("SKILL.md");
                let Some(content) = read_bounded_vault_markdown(&skill_file)? else {
                    continue;
                };
                let record = parse_skill_markdown(&dir_name, &content, now);
                if seen_skill_ids.insert(record.capability_id.clone()) {
                    skill_entries += 1;
                }
                routes.insert(record.capability_id.clone(), record);
            }
        }
    }

    for seed in fallback_seed_records(now) {
        if let Entry::Vacant(slot) = routes.entry(seed.capability_id.clone()) {
            slot.insert(seed);
            fallback_entries += 1;
        }
    }

    Ok((routes, catalog_entries, skill_entries, fallback_entries))
}

fn collect_routes_from_vault_best_effort(
    vault_root: &Path,
    now: &str,
) -> (BTreeMap<String, CapabilityRouteRecord>, usize, usize, usize) {
    let mut routes: BTreeMap<String, CapabilityRouteRecord> = BTreeMap::new();
    let mut catalog_entries = 0_usize;
    let mut skill_entries = 0_usize;
    let mut fallback_entries = 0_usize;

    if is_regular_non_symlink_dir(vault_root) {
        let wiki_dir = vault_root.join("wiki");
        let governance_dir = vault_root.join("wiki/governance");
        let catalog_path = vault_root.join(CATALOG_REL_PATH);
        if is_regular_non_symlink_dir(&wiki_dir)
            && is_regular_non_symlink_dir(&governance_dir)
            && let Ok(Some(content)) = read_bounded_vault_markdown(&catalog_path)
        {
            for record in parse_catalog_markdown(&content, now) {
                if routes.insert(record.capability_id.clone(), record).is_none() {
                    catalog_entries += 1;
                }
            }
        }

        let skills_dir = vault_root.join("Skills");
        if is_regular_non_symlink_dir(&skills_dir)
            && let Ok(rd) = fs::read_dir(&skills_dir)
        {
            let mut entries: Vec<(String, std::path::PathBuf)> = Vec::new();
            for entry in rd.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_symlink() || !file_type.is_dir() {
                    continue;
                }
                let Some(dir_name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                entries.push((dir_name, entry.path()));
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));

            let mut seen_skill_ids: BTreeSet<String> = BTreeSet::new();
            for (dir_name, dir_path) in entries {
                let skill_file = dir_path.join("SKILL.md");
                let Ok(Some(content)) = read_bounded_vault_markdown(&skill_file) else {
                    continue;
                };
                let record = parse_skill_markdown(&dir_name, &content, now);
                if seen_skill_ids.insert(record.capability_id.clone()) {
                    skill_entries += 1;
                }
                routes.insert(record.capability_id.clone(), record);
            }
        }
    }

    for seed in fallback_seed_records(now) {
        if let Entry::Vacant(slot) = routes.entry(seed.capability_id.clone()) {
            slot.insert(seed);
            fallback_entries += 1;
        }
    }

    (routes, catalog_entries, skill_entries, fallback_entries)
}

fn rank_capability_routes(
    routes: Vec<CapabilityRouteRecord>,
    query: &str,
    limit: usize,
) -> Vec<CapabilityRouteRecord> {
    if limit == 0 {
        return Vec::new();
    }

    let normalized_query = normalize_phrase(query);
    let query_tokens = extract_query_tokens(query);

    if query_tokens.is_empty() {
        return routes
            .into_iter()
            .filter(|route| route.status == "active")
            .take(limit)
            .collect();
    }

    let query_token_set: BTreeSet<String> = query_tokens.iter().cloned().collect();
    let mut scored: Vec<(i64, CapabilityRouteRecord)> = routes
        .into_iter()
        .filter_map(|route| {
            let score = score_route(&route, &normalized_query, &query_tokens, &query_token_set);
            (score > 0).then_some((score, route))
        })
        .collect();

    scored.sort_by(|(score_a, route_a), (score_b, route_b)| {
        score_b
            .cmp(score_a)
            .then_with(|| route_b.priority.cmp(&route_a.priority))
            .then_with(|| route_a.capability_id.cmp(&route_b.capability_id))
    });

    // An entry that cannot be used never competes with the others. A query that names it still
    // gets its reason, in the last place.
    let unavailable = scored
        .iter()
        .position(|(_, route)| !route.is_available())
        .map(|at| scored.remove(at).1)
        .filter(|route| {
            route
                .keywords
                .iter()
                .any(|keyword| contains_phrase(&normalized_query, &normalize_phrase(keyword)))
        });
    scored.truncate(limit - usize::from(unavailable.is_some()));
    scored
        .into_iter()
        .map(|(_, route)| route)
        .chain(unavailable)
        .collect()
}

impl Ledger {
    /// Ensures the additive `capability_routing` table and index exist.
    pub fn ensure_capability_routing_schema(&self) -> Result<(), LedgerError> {
        self.conn
            .execute_batch(CREATE_CAPABILITY_ROUTING_SCHEMA_SQL)?;
        Ok(())
    }

    /// Indexes vault catalog entries and skill files, merges deterministic fallback
    /// seeds for any missing canonical capability IDs, and atomically replaces all
    /// rows in `capability_routing` in a single `SQLite` transaction.
    pub fn sync_capability_routes_from_vault(
        &mut self,
        vault_root: &Path,
    ) -> Result<CapabilitySyncSummary, LedgerError> {
        self.ensure_capability_routing_schema()?;
        let now = Timestamp::now().to_string();
        let (routes, catalog_entries, skill_entries, fallback_entries) =
            collect_routes_from_vault_checked(vault_root, &now)?;

        let tx = self.write_transaction()?;
        tx.execute("DELETE FROM capability_routing", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO capability_routing (
                    capability_id, kind, title, summary, license, source_path,
                    keywords_json, status, priority, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(capability_id) DO UPDATE SET
                    kind = excluded.kind,
                    title = excluded.title,
                    summary = excluded.summary,
                    license = excluded.license,
                    source_path = excluded.source_path,
                    keywords_json = excluded.keywords_json,
                    status = excluded.status,
                    priority = excluded.priority,
                    updated_at = excluded.updated_at",
            )?;

            for record in routes.values() {
                let keywords_json = serde_json::to_string(&record.keywords)?;
                stmt.execute(params![
                    record.capability_id,
                    record.kind,
                    record.title,
                    record.summary,
                    record.license,
                    record.source_path,
                    keywords_json,
                    record.status,
                    record.priority,
                    record.updated_at,
                ])?;
            }
        }

        let count_i64: i64 =
            tx.query_row("SELECT COUNT(*) FROM capability_routing", [], |row| {
                row.get(0)
            })?;
        tx.commit()?;

        let total_routes = usize::try_from(count_i64).unwrap_or(routes.len());
        Ok(CapabilitySyncSummary {
            catalog_entries,
            skill_entries,
            fallback_entries,
            total_routes,
        })
    }

    /// Lists all indexed capability routes ordered by `priority DESC, capability_id ASC`.
    pub fn list_capability_routes(&self) -> Result<Vec<CapabilityRouteRecord>, LedgerError> {
        if self.read_only {
            if !self.table_exists("capability_routing")? {
                return Ok(Vec::new());
            }
        } else {
            self.ensure_capability_routing_schema()?;
        }
        let mut stmt = self.conn.prepare(
            "SELECT capability_id, kind, title, summary, license, source_path,
                    keywords_json, status, priority, updated_at
             FROM capability_routing
             ORDER BY priority DESC, capability_id ASC",
        )?;

        let rows = stmt.query_map([], |row| {
            Ok(RawRouteRow {
                capability_id: row.get(0)?,
                kind: row.get(1)?,
                title: row.get(2)?,
                summary: row.get(3)?,
                license: row.get(4)?,
                source_path: row.get(5)?,
                keywords_json: row.get(6)?,
                status: row.get(7)?,
                priority: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?;

        let mut records = Vec::new();
        for row in rows {
            let raw = row?;
            let keywords: Vec<String> = serde_json::from_str(&raw.keywords_json)?;
            records.push(CapabilityRouteRecord {
                capability_id: raw.capability_id,
                kind: raw.kind,
                title: raw.title,
                summary: raw.summary,
                license: raw.license,
                source_path: raw.source_path,
                keywords,
                status: raw.status,
                priority: raw.priority,
                updated_at: raw.updated_at,
            });
        }
        records.iter_mut().for_each(mark_paid_video_off);
        Ok(records)
    }

    /// Deterministically scores and ranks indexed capability routes for `query`.
    ///
    /// Returns at most `limit` routes. When `query` is blank, returns up to
    /// `limit` active routes ordered by `priority DESC, capability_id ASC`.
    pub fn match_capability_routes(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CapabilityRouteRecord>, LedgerError> {
        if !self.read_only {
            self.ensure_capability_routing_schema()?;
        }
        if limit == 0 {
            return Ok(Vec::new());
        }

        let routes = self.list_capability_routes()?;
        Ok(rank_capability_routes(routes, query, limit))
    }
}

struct RawRouteRow {
    capability_id: String,
    kind: String,
    title: String,
    summary: String,
    license: String,
    source_path: String,
    keywords_json: String,
    status: String,
    priority: i32,
    updated_at: String,
}

fn read_bounded_vault_markdown(path: &Path) -> Result<Option<String>, LedgerError> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(None);
    };
    let ft = meta.file_type();
    if ft.is_symlink() || !ft.is_file() || meta.len() > MAX_VAULT_MARKDOWN_BYTES {
        return Ok(None);
    }

    let file = fs::File::open(path).map_err(vh_core::CoreError::Io)?;
    let mut buf = Vec::new();
    file.take(MAX_VAULT_MARKDOWN_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(vh_core::CoreError::Io)?;
    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > MAX_VAULT_MARKDOWN_BYTES {
        return Ok(None);
    }

    let content = String::from_utf8(buf).map_err(|err| {
        vh_core::CoreError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err))
    })?;
    Ok(Some(content))
}

fn is_regular_non_symlink_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        let ft = meta.file_type();
        !ft.is_symlink() && ft.is_dir()
    })
}

fn score_route(
    route: &CapabilityRouteRecord,
    normalized_query: &str,
    query_tokens: &[String],
    query_token_set: &BTreeSet<String>,
) -> i64 {
    let mut score = 0_i64;

    let id_lower = route.capability_id.to_ascii_lowercase();
    let slug_raw = id_lower
        .split_once(':')
        .map_or(id_lower.as_str(), |(_, slug)| slug);
    let title_phrase = normalize_phrase(&route.title);

    if !normalized_query.is_empty()
        && (normalized_query == id_lower
            || normalized_query == slug_raw
            || contains_phrase(normalized_query, &id_lower)
            || (!title_phrase.is_empty()
                && (normalized_query == title_phrase
                    || contains_phrase(normalized_query, &title_phrase))))
    {
        score += 40;
    }

    let slug_parts = collect_slug_parts(&route.capability_id);
    for token in query_tokens {
        if slug_parts.contains(token) {
            score += 24;
        }
    }

    let mut single_keywords: BTreeSet<String> = BTreeSet::new();
    let mut seen_phrases: BTreeSet<String> = BTreeSet::new();
    for keyword in &route.keywords {
        let kw_phrase = normalize_phrase(keyword);
        if kw_phrase.is_empty() {
            continue;
        }
        if kw_phrase.contains(' ') {
            if seen_phrases.insert(kw_phrase.clone())
                && contains_phrase(normalized_query, &kw_phrase)
            {
                score += 26;
            }
        } else if single_keywords.insert(kw_phrase.clone()) && query_token_set.contains(&kw_phrase)
        {
            score += 18;
        }
    }

    let title_tokens = expand_tokens(&route.title);
    for token in query_tokens {
        if title_tokens.contains(token) {
            score += 14;
        }
    }

    let summary_tokens = expand_tokens(&route.summary);
    for token in query_tokens {
        if summary_tokens.contains(token) {
            score += 6;
        }
    }

    let mut all_route_tokens: BTreeSet<String> = BTreeSet::new();
    all_route_tokens.extend(slug_parts.iter().cloned());
    all_route_tokens.extend(single_keywords.iter().cloned());
    all_route_tokens.extend(title_tokens.iter().cloned());
    all_route_tokens.extend(summary_tokens.iter().cloned());

    for token in query_tokens {
        if token.len() < 4 {
            continue;
        }
        if slug_parts.contains(token)
            || single_keywords.contains(token)
            || title_tokens.contains(token)
            || summary_tokens.contains(token)
        {
            continue;
        }
        let has_partial = all_route_tokens.iter().any(|candidate| {
            candidate.len() >= 4
                && (candidate.contains(token.as_str()) || token.starts_with(candidate.as_str()))
        });
        if has_partial {
            score += 4;
        }
    }

    if score > 0 && route.status == "active" {
        score += 2;
    }

    score
}

fn collect_slug_parts(capability_id: &str) -> BTreeSet<String> {
    let lower = capability_id.to_ascii_lowercase();
    let slug = lower.split_once(':').map_or(lower.as_str(), |(_, s)| s);
    let mut parts = BTreeSet::new();
    let cleaned = trim_token_edges(slug);
    if !cleaned.is_empty() {
        parts.insert(cleaned.to_owned());
    }
    for piece in cleaned.split(['-', '_', '.']) {
        let trimmed = trim_token_edges(piece);
        if trimmed.len() >= 2 {
            parts.insert(trimmed.to_owned());
        }
    }
    parts
}

fn extract_query_tokens(input: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut tokens = Vec::new();
    for raw in split_raw_tokens(input) {
        if seen.insert(raw.clone()) {
            tokens.push(raw);
        }
    }
    tokens
}

fn expand_tokens(input: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    for compound in split_raw_tokens(input) {
        for sub in compound.split(['-', '_']) {
            let trimmed = trim_token_edges(sub);
            if trimmed.len() >= 2 {
                tokens.insert(trimmed.to_owned());
            }
        }
        tokens.insert(compound);
    }
    tokens
}

fn split_raw_tokens(input: &str) -> Vec<String> {
    let lower = input.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut current = String::new();

    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            current.push(ch);
        } else if !current.is_empty() {
            let trimmed = trim_token_edges(&current);
            if !trimmed.is_empty() {
                out.push(trimmed.to_owned());
            }
            current.clear();
        }
    }

    if !current.is_empty() {
        let trimmed = trim_token_edges(&current);
        if !trimmed.is_empty() {
            out.push(trimmed.to_owned());
        }
    }

    out
}

fn trim_token_edges(token: &str) -> &str {
    token.trim_matches(|ch: char| matches!(ch, '-' | '_' | '.'))
}

fn normalize_phrase(input: &str) -> String {
    split_raw_tokens(input).join(" ")
}

fn contains_phrase(haystack: &str, needle: &str) -> bool {
    if haystack.is_empty() || needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }

    let bytes = haystack.as_bytes();
    let mut start = 0_usize;
    while let Some(rel_idx) = haystack[start..].find(needle) {
        let idx = start + rel_idx;
        let end = idx + needle.len();
        let left_ok = idx == 0 || bytes[idx - 1] == b' ';
        let right_ok = end == bytes.len() || bytes[end] == b' ';
        if left_ok && right_ok {
            return true;
        }
        start = idx + haystack[idx..].chars().next().map_or(1, char::len_utf8);
    }

    false
}

fn slugify(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::new();
    let mut prev_dash = false;

    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }

    while out.ends_with('-') {
        out.pop();
    }

    out
}

fn strip_markdown_inline(input: &str) -> String {
    let trimmed = input.trim();
    let mut out = String::with_capacity(trimmed.len());
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0_usize;

    while i < chars.len() {
        if chars[i] == '['
            && let Some(close_bracket) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let bracket_end = i + 1 + close_bracket;
            if bracket_end + 1 < chars.len()
                && chars[bracket_end + 1] == '('
                && let Some(close_paren) =
                    chars[bracket_end + 2..].iter().position(|&c| c == ')')
            {
                let label: String = chars[i + 1..bracket_end].iter().collect();
                out.push_str(&label);
                i = bracket_end + 2 + close_paren + 1;
                continue;
            }
        }
        if !matches!(chars[i], '`' | '*') {
            out.push(chars[i]);
        }
        i += 1;
    }

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn infer_status(raw_status: &str, license: &str) -> String {
    let combined = format!(
        "{} {}",
        raw_status.to_ascii_lowercase(),
        license.to_ascii_lowercase()
    );
    if combined.contains("external-byo")
        || combined.contains("external byo")
        || combined.contains("byo only")
        || combined.contains("agpl")
    {
        return "external-byo".to_owned();
    }
    if combined.contains("opt-in")
        || combined.contains("optional")
        || combined.contains("approval-gated")
        || combined.contains("experimental")
        || combined.contains("planned")
    {
        return "opt-in".to_owned();
    }
    if combined.contains("archived")
        || combined.contains("deprecated")
        || combined.contains("disabled")
    {
        return "archived".to_owned();
    }
    "active".to_owned()
}

fn default_priority(kind: &str, status: &str) -> i32 {
    match status {
        "external-byo" => 40,
        "archived" | UNAVAILABLE => 20,
        "opt-in" => 65,
        _ => match kind {
            "engine" => 80,
            "skill" => 70,
            _ => 75,
        },
    }
}

fn default_priority_for_id(capability_id: &str, kind: &str, status: &str) -> i32 {
    if status == "active" {
        match capability_id {
            "skill:hybrid-directors-cut" => return 96,
            "engine:huashu-motion" => return 95,
            "engine:huashu-art-motion" | "engine:huashu-design" => return 92,
            "skill:nuwa-director-distiller" | "skill:darwin-skill" => return 88,
            "engine:fframes" => return 85,
            _ => {}
        }
    }
    default_priority(kind, status)
}

fn strip_src_suffix(slug: &str) -> String {
    let mut current = slug;
    while let Some((prefix, tail)) = current.rsplit_once("-src-") {
        if !prefix.is_empty() && !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
            current = prefix;
        } else {
            break;
        }
    }
    current.to_owned()
}

fn canonical_capability_id(slug: &str) -> Option<(&'static str, &'static str)> {
    match slug {
        "sculta" | "sculta-3d" | "sculta-3d-modeling" => Some(("engine:sculta", "engine")),
        "huashu-motion" | "huashu-launch-film" | "om" => Some(("engine:huashu-motion", "engine")),
        "huashu-art-motion" | "huashu" | "huashu-art" => {
            Some(("engine:huashu-art-motion", "engine"))
        }
        "huashu-design" => Some(("engine:huashu-design", "engine")),
        "rea-video" | "rea-video-shot-forensics" => Some(("engine:rea-video", "engine")),
        "reanimate"
        | "reanimate-motion-clone"
        | "niazmorshed2007-reanimate"
        | "reanimate-reanimate" => Some(("engine:reanimate", "engine")),
        "sous-chef" | "sous-chef-rough-cut-engine" => Some(("engine:sous-chef", "engine")),
        "dinoctor" | "dinoctor-director-studio" => Some(("engine:dinoctor", "engine")),
        "fframes" | "fframes-native-rust-video" | "fframes-rust" => {
            Some(("engine:fframes", "engine"))
        }
        "remotion-21st" | "remotion" | "remotion-21st-dev" | "remotion-21st-dev-react-video" => {
            Some(("engine:remotion-21st", "engine"))
        }
        "open-archive" | "open-archive-media-search" => Some(("engine:open-archive", "engine")),
        "openmontage" | "open-montage" => Some(("engine:openmontage", "engine")),
        "google-flow" | "google-flow-veo" | "google-flow-veo-video-generation" => {
            Some(("engine:google-flow", "engine"))
        }
        "nuwa-skill" | "nuwa" | "nuwa-director-distiller" => {
            Some(("skill:nuwa-director-distiller", "skill"))
        }
        "darwin-skill" | "darwin" => Some(("skill:darwin-skill", "skill")),
        "hybrid-directors-cut" | "hybrid-director" | "directors-cut" => {
            Some(("skill:hybrid-directors-cut", "skill"))
        }
        _ => None,
    }
}

fn is_src_ref_token(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("src-") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b's' | b'r' | b'c'))
}

fn extract_paren_repo_tail_slug(cleaned: &str) -> String {
    if let Some(open) = cleaned.find('(')
        && let Some(close_rel) = cleaned[open + 1..].find(')')
    {
        let inside = &cleaned[open + 1..open + 1 + close_rel];
        for part in inside.split(',') {
            let candidate = part.trim();
            if candidate.is_empty() || is_src_ref_token(candidate) {
                continue;
            }
            if let Some((_, tail)) = candidate.rsplit_once('/') {
                let tail_slug = strip_src_suffix(&slugify(tail));
                if !tail_slug.is_empty() {
                    return tail_slug;
                }
            }
        }
    }

    let before_comma = cleaned.split(',').next().unwrap_or(cleaned).trim();
    before_comma
        .rsplit_once('/')
        .map_or_else(String::new, |(_, tail)| strip_src_suffix(&slugify(tail)))
}

fn strip_catalog_src_refs(raw: &str) -> String {
    let Some(open) = raw.find('(') else {
        return raw.trim().to_owned();
    };
    let Some(close_rel) = raw[open + 1..].find(')') else {
        return raw.trim().to_owned();
    };
    let before = raw[..open].trim();
    let inside = &raw[open + 1..open + 1 + close_rel];
    let after = raw[open + 1 + close_rel + 1..].trim();
    let kept: Vec<&str> = inside
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty() && !is_src_ref_token(part))
        .collect();

    let mut out = String::from(before);
    if !kept.is_empty() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push('(');
        out.push_str(&kept.join(", "));
        out.push(')');
    }
    if !after.is_empty() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(after);
    }
    out
}

fn resolve_catalog_identity(raw_name: &str, explicit_kind: Option<&str>) -> Option<(String, String)> {
    let cleaned = strip_markdown_inline(raw_name);
    if cleaned.is_empty() {
        return None;
    }

    let lower = cleaned.to_ascii_lowercase();
    if let Some((prefix, rest)) = lower.split_once(':') {
        let prefix_slug = slugify(prefix);
        let rest_slug = strip_src_suffix(&slugify(rest));
        if matches!(
            prefix_slug.as_str(),
            "engine" | "skill" | "workflow" | "repo"
        ) && !rest_slug.is_empty()
        {
            let kind = explicit_kind
                .map(slugify)
                .filter(|k| !k.is_empty())
                .unwrap_or_else(|| prefix_slug.clone());
            return Some((format!("{prefix_slug}:{rest_slug}"), kind));
        }
    }

    let display_part = cleaned.split('(').next().unwrap_or(&cleaned).trim();
    let display_before_comma = display_part
        .split(',')
        .next()
        .unwrap_or(display_part)
        .trim();
    let display_slug = strip_src_suffix(&slugify(display_before_comma));
    let display_tail_slug = display_before_comma
        .rsplit_once('/')
        .map_or_else(String::new, |(_, tail)| strip_src_suffix(&slugify(tail)));
    let repo_tail_slug = extract_paren_repo_tail_slug(&cleaned);
    let full_slug = strip_src_suffix(&slugify(&cleaned));

    if full_slug.is_empty() && display_slug.is_empty() {
        return None;
    }

    if let Some((canonical, default_kind)) = canonical_capability_id(&display_slug)
        .or_else(|| canonical_capability_id(&display_tail_slug))
        .or_else(|| canonical_capability_id(&repo_tail_slug))
        .or_else(|| canonical_capability_id(&full_slug))
    {
        let kind = explicit_kind
            .map(slugify)
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| default_kind.to_owned());
        return Some((canonical.to_owned(), kind));
    }

    let final_slug = if !display_slug.is_empty() {
        display_slug
    } else if !repo_tail_slug.is_empty() {
        repo_tail_slug
    } else {
        full_slug
    };
    if final_slug.is_empty() {
        return None;
    }

    let kind = explicit_kind
        .map(slugify)
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "repo".to_owned());
    Some((format!("{kind}:{final_slug}"), kind))
}

fn collect_keywords(explicit: &[String], text_sources: &[&str]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();

    for kw in explicit {
        let phrase = normalize_phrase(kw);
        if !phrase.is_empty() && seen.insert(phrase.clone()) {
            out.push(phrase.clone());
        }
        if phrase.contains('-') || phrase.contains('_') {
            let spaced = phrase
                .replace(['-', '_'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !spaced.is_empty() && seen.insert(spaced.clone()) {
                out.push(spaced);
            }
        }
    }

    for source in text_sources {
        for token in split_raw_tokens(source) {
            if token.len() < 2 || STOP_WORDS.contains(&token.as_str()) {
                continue;
            }
            if seen.insert(token.clone()) {
                out.push(token);
            }
        }
    }

    out
}

#[allow(clippy::struct_field_names)]
#[derive(Default)]
struct TableColumns {
    id_col: Option<usize>,
    name_col: usize,
    license_col: Option<usize>,
    status_col: Option<usize>,
    summary_col: Option<usize>,
    keywords_col: Option<usize>,
    kind_col: Option<usize>,
    priority_col: Option<usize>,
}

fn split_table_cells(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('|') {
        return None;
    }
    let pipe_count = trimmed.bytes().filter(|&b| b == b'|').count();
    if pipe_count < 2 {
        return None;
    }
    let inner = trimmed
        .strip_prefix('|')
        .unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let cells: Vec<String> = inner.split('|').map(|c| c.trim().to_owned()).collect();
    (!cells.is_empty()).then_some(cells)
}

fn is_separator_row(cells: &[String]) -> bool {
    if cells.is_empty() {
        return false;
    }
    let mut has_dash = false;
    for cell in cells {
        let trimmed = cell.trim();
        if trimmed.is_empty() {
            return false;
        }
        if !trimmed
            .chars()
            .all(|ch| matches!(ch, '-' | ':' | ' ' | '\t'))
        {
            return false;
        }
        if trimmed.contains('-') {
            has_dash = true;
        }
    }
    has_dash
}

fn detect_table_columns(headers: &[String]) -> TableColumns {
    let mut cols = TableColumns::default();
    let mut name_found = false;

    for (idx, raw) in headers.iter().enumerate() {
        let h = strip_markdown_inline(raw).to_ascii_lowercase();
        if h == "id" || h.contains("capability_id") || h.contains("capability id") {
            cols.id_col = Some(idx);
        } else if !name_found
            && (h.contains("repo")
                || h.contains("tool")
                || h.contains("name")
                || h.contains("engine")
                || h.contains("title")
                || h.contains("capability"))
        {
            cols.name_col = idx;
            name_found = true;
        } else if cols.license_col.is_none() && (h.contains("license") || h.contains("licence")) {
            cols.license_col = Some(idx);
        } else if cols.kind_col.is_none()
            && (h.contains("kind") || h.contains("type") || h.contains("category"))
        {
            cols.kind_col = Some(idx);
        } else if cols.keywords_col.is_none() && (h.contains("keyword") || h.contains("tag")) {
            cols.keywords_col = Some(idx);
        } else if cols.priority_col.is_none() && h.contains("priority") {
            cols.priority_col = Some(idx);
        } else if cols.status_col.is_none()
            && (h.contains("status")
                || h.contains("role")
                || h.contains("mode")
                || h.contains("integration"))
        {
            cols.status_col = Some(idx);
        } else if cols.summary_col.is_none()
            && (h.contains("summary")
                || h.contains("description")
                || h.contains("purpose")
                || h.contains("notes")
                || h.contains("use"))
        {
            cols.summary_col = Some(idx);
        }
    }

    if !name_found && cols.id_col == Some(0) && headers.len() > 1 {
        cols.name_col = 1;
    }

    cols
}

fn parse_csv_keywords(raw: &str) -> Vec<String> {
    let cleaned = strip_markdown_inline(raw);
    let trimmed_outer = cleaned.trim();
    let inner = if let Some(after_open) = trimmed_outer.strip_prefix('[') {
        after_open
            .rfind(']')
            .map_or(after_open, |close_idx| &after_open[..close_idx])
    } else {
        trimmed_outer
    };
    inner
        .split([',', ';'])
        .map(unquote_yaml_scalar)
        .filter(|item| !item.is_empty())
        .collect()
}

#[derive(Default)]
struct SectionDraft {
    heading: String,
    capability_id: Option<String>,
    kind: Option<String>,
    license: Option<String>,
    status: Option<String>,
    summary: Option<String>,
    keywords: Vec<String>,
    priority: Option<i32>,
    has_metadata: bool,
}

impl SectionDraft {
    fn into_record(self, now: &str) -> Option<CapabilityRouteRecord> {
        if !self.has_metadata || self.heading.is_empty() {
            return None;
        }
        let id_input = self.capability_id.as_deref().unwrap_or(&self.heading);
        let (capability_id, kind) = resolve_catalog_identity(id_input, self.kind.as_deref())?;
        let title = strip_markdown_inline(&self.heading);
        let license = self
            .license
            .as_deref()
            .map(strip_markdown_inline)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "Unknown".to_owned());
        let raw_status = self.status.as_deref().unwrap_or("active");
        let status = infer_status(raw_status, &license);
        let summary = self
            .summary
            .as_deref()
            .map(strip_markdown_inline)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| title.clone());
        let priority = self
            .priority
            .unwrap_or_else(|| default_priority_for_id(&capability_id, &kind, &status));
        let keywords = collect_keywords(&self.keywords, &[&capability_id, &title, &summary]);

        Some(CapabilityRouteRecord {
            capability_id,
            kind,
            title,
            summary,
            license,
            source_path: CATALOG_REL_PATH.to_owned(),
            keywords,
            status,
            priority,
            updated_at: now.to_owned(),
        })
    }
}

fn parse_catalog_markdown(content: &str, now: &str) -> Vec<CapabilityRouteRecord> {
    let lines: Vec<&str> = content.lines().collect();
    let mut records = Vec::new();
    let mut idx = 0_usize;
    let mut current_section: Option<SectionDraft> = None;

    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim();

        if let Some(header_cells) = split_table_cells(trimmed)
            && idx + 1 < lines.len()
            && let Some(sep_cells) = split_table_cells(lines[idx + 1].trim())
            && is_separator_row(&sep_cells)
        {
            if let Some(section) = current_section.take()
                && let Some(rec) = section.into_record(now)
            {
                records.push(rec);
            }

            let cols = detect_table_columns(&header_cells);
            idx += 2;

            while idx < lines.len() {
                let Some(row_cells) = split_table_cells(lines[idx].trim()) else {
                    break;
                };
                idx += 1;
                if is_separator_row(&row_cells) {
                    continue;
                }
                if let Some(rec) = build_table_row_record(&row_cells, &cols, now) {
                    records.push(rec);
                }
            }
            continue;
        }

        if let Some(heading_text) = parse_section_heading(trimmed) {
            if let Some(section) = current_section.take()
                && let Some(rec) = section.into_record(now)
            {
                records.push(rec);
            }
            current_section = Some(SectionDraft {
                heading: heading_text,
                ..SectionDraft::default()
            });
            idx += 1;
            continue;
        }

        if let Some(section) = current_section.as_mut()
            && let Some((key, value)) = parse_bullet_metadata(trimmed)
        {
            match key.as_str() {
                "capability_id" | "capability id" | "id" => {
                    section.capability_id = Some(value);
                    section.has_metadata = true;
                }
                "kind" | "type" => {
                    section.kind = Some(value);
                    section.has_metadata = true;
                }
                "license" | "licence" => {
                    section.license = Some(value);
                    section.has_metadata = true;
                }
                "status" | "role" => {
                    section.status = Some(value);
                    section.has_metadata = true;
                }
                "summary" | "description" => {
                    section.summary = Some(value);
                    section.has_metadata = true;
                }
                "keywords" | "tags" => {
                    section.keywords.extend(parse_csv_keywords(&value));
                    section.has_metadata = true;
                }
                "priority" => {
                    if let Ok(parsed) = value.trim().parse::<i32>() {
                        section.priority = Some(parsed);
                        section.has_metadata = true;
                    }
                }
                _ => {}
            }
        }

        idx += 1;
    }

    if let Some(section) = current_section.take()
        && let Some(rec) = section.into_record(now)
    {
        records.push(rec);
    }

    records
}

fn build_table_row_record(
    cells: &[String],
    cols: &TableColumns,
    now: &str,
) -> Option<CapabilityRouteRecord> {
    let raw_id = cols
        .id_col
        .and_then(|c| cells.get(c).map(String::as_str))
        .map(strip_markdown_inline)
        .filter(|s| !s.is_empty());
    let raw_name = cells
        .get(cols.name_col)
        .map(String::as_str)
        .map_or_else(String::new, strip_markdown_inline);

    let id_input = raw_id.as_deref().unwrap_or(&raw_name);
    let explicit_kind = cols
        .kind_col
        .and_then(|c| cells.get(c).map(String::as_str))
        .map(strip_markdown_inline)
        .filter(|s| !s.is_empty());

    let (capability_id, kind) = resolve_catalog_identity(id_input, explicit_kind.as_deref())?;
    let clean_title = strip_catalog_src_refs(&raw_name);
    let title = if clean_title.is_empty() {
        capability_id.clone()
    } else {
        clean_title
    };

    let license = cols
        .license_col
        .and_then(|c| cells.get(c).map(String::as_str))
        .map(strip_markdown_inline)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown".to_owned());

    let raw_status = cols
        .status_col
        .and_then(|c| cells.get(c).map(String::as_str))
        .map_or_else(String::new, strip_markdown_inline);
    let status = infer_status(&raw_status, &license);

    let explicit_summary = cols
        .summary_col
        .and_then(|c| cells.get(c).map(String::as_str))
        .map(strip_markdown_inline)
        .filter(|s| !s.is_empty());
    let summary = explicit_summary.unwrap_or_else(|| {
        if raw_status.is_empty()
            || matches!(
                raw_status.to_ascii_lowercase().as_str(),
                "active" | "opt-in" | "external-byo" | "archived"
            )
        {
            title.clone()
        } else {
            raw_status.clone()
        }
    });

    let explicit_keywords = cols
        .keywords_col
        .and_then(|c| cells.get(c).map(String::as_str))
        .map_or_else(Vec::new, parse_csv_keywords);
    let keywords = collect_keywords(
        &explicit_keywords,
        &[&capability_id, &title, &summary, &raw_status],
    );

    let priority = cols
        .priority_col
        .and_then(|c| cells.get(c))
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or_else(|| default_priority_for_id(&capability_id, &kind, &status));

    Some(CapabilityRouteRecord {
        capability_id,
        kind,
        title,
        summary,
        license,
        source_path: CATALOG_REL_PATH.to_owned(),
        keywords,
        status,
        priority,
        updated_at: now.to_owned(),
    })
}

fn parse_section_heading(trimmed: &str) -> Option<String> {
    let rest = trimmed
        .strip_prefix("### ")
        .or_else(|| trimmed.strip_prefix("## "))?;
    let cleaned = strip_markdown_inline(rest);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn parse_bullet_metadata(trimmed: &str) -> Option<(String, String)> {
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))?
        .trim();
    let (raw_key, raw_val) = rest.split_once(':')?;
    let key = raw_key
        .trim()
        .trim_matches('*')
        .trim_matches('`')
        .trim()
        .to_ascii_lowercase();
    let value = raw_val.trim().trim_start_matches('*').trim().to_owned();
    if key.is_empty() || value.is_empty() {
        return None;
    }
    Some((key, value))
}

#[derive(Default)]
struct SkillFrontmatter {
    capability_id: Option<String>,
    name: Option<String>,
    category: Option<String>,
    engine: Option<String>,
    status: Option<String>,
    description: Option<String>,
    license: Option<String>,
    keywords: Vec<String>,
    priority: Option<i32>,
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
    {
        return inner.trim().to_owned();
    }
    trimmed.to_owned()
}

fn parse_skill_frontmatter(content: &str) -> (SkillFrontmatter, &str) {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines = content.split_inclusive('\n');
    let Some(first_line) = lines.next() else {
        return (SkillFrontmatter::default(), content);
    };
    if first_line.trim() != "---" {
        return (SkillFrontmatter::default(), content);
    }

    let mut fm_lines: Vec<&str> = Vec::new();
    let mut consumed = first_line.len();
    let mut found_closing = false;

    for line in lines {
        consumed += line.len();
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            found_closing = true;
            break;
        }
        fm_lines.push(line);
    }

    if !found_closing {
        return (SkillFrontmatter::default(), content);
    }

    let body = &content[consumed..];
    let mut fm = SkillFrontmatter::default();
    let mut in_list_field = false;

    for raw_line in fm_lines {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        if in_list_field
            && let Some(after_dash) = trimmed.strip_prefix('-')
            && after_dash.starts_with(char::is_whitespace)
        {
            let raw_item = after_dash.trim();
            let item_no_comment = if raw_item.starts_with('"') || raw_item.starts_with('\'') {
                raw_item
            } else {
                raw_item.split(" #").next().unwrap_or(raw_item).trim()
            };
            let clean = unquote_yaml_scalar(item_no_comment);
            if !clean.is_empty() {
                fm.keywords.push(clean);
            }
            continue;
        }
        in_list_field = false;

        let Some((raw_key, raw_val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let val_trimmed = raw_val.trim();

        match key.as_str() {
            "capability_id" => {
                let v = unquote_yaml_scalar(val_trimmed);
                if !v.is_empty() {
                    fm.capability_id = Some(v);
                }
            }
            "name" => {
                let v = unquote_yaml_scalar(val_trimmed);
                if !v.is_empty() {
                    fm.name = Some(v);
                }
            }
            "category" => {
                let v = unquote_yaml_scalar(val_trimmed);
                if !v.is_empty() {
                    fm.category = Some(v);
                }
            }
            "engine" => {
                let v = unquote_yaml_scalar(val_trimmed);
                if !v.is_empty() {
                    fm.engine = Some(v);
                }
            }
            "status" => {
                let v = unquote_yaml_scalar(val_trimmed);
                if !v.is_empty() {
                    fm.status = Some(v);
                }
            }
            "description" => {
                let v = unquote_yaml_scalar(val_trimmed);
                if !v.is_empty() {
                    fm.description = Some(v);
                }
            }
            "license" | "licence" => {
                let v = unquote_yaml_scalar(val_trimmed);
                if !v.is_empty() {
                    fm.license = Some(v);
                }
            }
            "keywords" | "tags" => {
                if val_trimmed.is_empty() {
                    in_list_field = true;
                } else {
                    fm.keywords.extend(parse_csv_keywords(val_trimmed));
                }
            }
            "priority" => {
                if let Ok(parsed) = unquote_yaml_scalar(val_trimmed).parse::<i32>() {
                    fm.priority = Some(parsed);
                }
            }
            _ => {}
        }
    }

    (fm, body)
}

fn resolve_skill_identity(
    explicit_id: Option<&str>,
    name: &str,
    dir_name: &str,
) -> (String, String) {
    if let Some(raw_id) = explicit_id {
        let lower = raw_id.to_ascii_lowercase();
        if let Some((prefix, rest)) = lower.split_once(':') {
            let prefix_slug = slugify(prefix);
            let rest_slug = slugify(rest);
            if !prefix_slug.is_empty() && !rest_slug.is_empty() {
                return (format!("{prefix_slug}:{rest_slug}"), prefix_slug);
            }
        } else {
            let slug = slugify(&lower);
            if !slug.is_empty() {
                return (format!("skill:{slug}"), "skill".to_owned());
            }
        }
        let dir_slug = slugify(dir_name);
        let fallback_slug = if dir_slug.is_empty() {
            dir_name.to_owned()
        } else {
            dir_slug
        };
        return (format!("skill:{fallback_slug}"), "skill".to_owned());
    }

    let name_slug = slugify(name);
    let slug = if name_slug.is_empty() {
        let dir_slug = slugify(dir_name);
        if dir_slug.is_empty() {
            dir_name.to_owned()
        } else {
            dir_slug
        }
    } else {
        name_slug
    };
    (format!("skill:{slug}"), "skill".to_owned())
}

fn parse_skill_markdown(dir_name: &str, content: &str, now: &str) -> CapabilityRouteRecord {
    let (fm, body) = parse_skill_frontmatter(content);
    let name = fm.name.unwrap_or_else(|| dir_name.to_owned());
    let (capability_id, kind) =
        resolve_skill_identity(fm.capability_id.as_deref(), &name, dir_name);

    let mut headings: Vec<String> = Vec::new();
    let mut first_paragraph: Option<String> = None;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim();
            let cleaned = strip_markdown_inline(heading);
            if !cleaned.is_empty() {
                headings.push(cleaned);
            }
        } else if first_paragraph.is_none() {
            let cleaned = strip_markdown_inline(trimmed);
            if !cleaned.is_empty() {
                first_paragraph = Some(cleaned);
            }
        }
    }

    let title = name.clone();
    let summary = fm
        .description
        .or(first_paragraph)
        .unwrap_or_else(|| title.clone());
    let license = fm.license.unwrap_or_else(|| "Workspace Skill".to_owned());
    let status = infer_status(fm.status.as_deref().unwrap_or("active"), &license);
    let priority = fm
        .priority
        .unwrap_or_else(|| default_priority_for_id(&capability_id, &kind, &status));

    let mut explicit_kws = fm.keywords;
    explicit_kws.push(name.clone());
    if let Some(cat) = &fm.category {
        explicit_kws.push(cat.clone());
    }
    if let Some(eng) = &fm.engine {
        explicit_kws.push(eng.clone());
    }

    let mut text_sources: Vec<&str> = Vec::new();
    text_sources.push(&capability_id);
    text_sources.push(&name);
    text_sources.push(&summary);
    if let Some(cat) = fm.category.as_deref() {
        text_sources.push(cat);
    }
    if let Some(eng) = fm.engine.as_deref() {
        text_sources.push(eng);
    }
    for heading in &headings {
        text_sources.push(heading.as_str());
    }
    let keywords = collect_keywords(&explicit_kws, &text_sources);

    CapabilityRouteRecord {
        capability_id,
        kind,
        title,
        summary,
        license,
        source_path: format!("Skills/{dir_name}/SKILL.md"),
        keywords,
        status,
        priority,
        updated_at: now.to_owned(),
    }
}

struct SeedSpec {
    capability_id: &'static str,
    kind: &'static str,
    title: &'static str,
    summary: &'static str,
    license: &'static str,
    status: &'static str,
    priority: i32,
    keywords: &'static [&'static str],
}

impl SeedSpec {
    fn into_record(self, now: &str) -> CapabilityRouteRecord {
        CapabilityRouteRecord {
            capability_id: self.capability_id.to_owned(),
            kind: self.kind.to_owned(),
            title: self.title.to_owned(),
            summary: self.summary.to_owned(),
            license: self.license.to_owned(),
            source_path: FALLBACK_SOURCE_PATH.to_owned(),
            keywords: self.keywords.iter().map(|s| (*s).to_owned()).collect(),
            status: self.status.to_owned(),
            priority: self.priority,
            updated_at: now.to_owned(),
        }
    }
}

fn fallback_seed_records(now: &str) -> Vec<CapabilityRouteRecord> {
    let specs = [
        SeedSpec {
            capability_id: "engine:sculta",
            kind: "engine",
            title: "Sculta",
            summary: "Build, inspect, and render watertight parametric 3D CAD models, animated 3D turntable videos, and PBR GLB assets with the external Sculta CLI.",
            license: "GPL-3.0-or-later (External Subprocess Only)",
            status: "active",
            priority: 84,
            keywords: &[
                "sculta", "3d", "3d model", "3d video", "3d animation", "cad", "glb", "step",
                "3mf", "stl", "obj", "mesh", "blueprint", "sculta-pipe", "parametric",
                "parametric 3d", "headless 3d", "three.js asset", "hardware", "mechanical",
                "gear", "gears", "enclosure", "product model", "turntable", "render_video",
                "watertight", "manifold",
            ],
        },
        SeedSpec {
            capability_id: "skill:hybrid-directors-cut",
            kind: "skill",
            title: "Hybrid Director's Cut",
            summary: "All-in-one shot-by-shot hybrid director combining real footage, real product UI captures, Remotion + 21st.dev, Huashu Motion alpha overlays, Huashu Art mixed-media cutaways, Higgsfield camera optics grammar, and Design Brain anti-slop validation on one timeline.",
            license: "MIT",
            status: "active",
            priority: 96,
            keywords: &[
                "hybrid-directors-cut",
                "hybrid director",
                "directors cut",
                "shot by shot",
                "shot-by-shot",
                "mixed media",
                "mixed-media",
                "camera optics",
                "camera-optics",
                "higgsfield",
                "all in one",
                "all-in-one",
                "launch showcase",
                "promo video",
                "huashu remotion 21st",
                "anti-slop",
                "storyboard",
            ],
        },
        SeedSpec {
            capability_id: "engine:huashu-motion",
            kind: "engine",
            title: "Huashu Motion Launch Film Studio",
            summary: "Primary GSAP 3.14 and Three.js commercial launch-film studio with single-file HTML timelines, 12 starter templates, transparent alpha overlays, beat-synced audio, and point-at-the-frame studio review.",
            license: "MIT",
            status: "active",
            priority: 95,
            keywords: &[
                "huashu-motion",
                "huashu motion",
                "huashu-launch-film",
                "launch film",
                "motion video",
                "gsap",
                "three.js",
                "alpha overlay",
                "kinetic promo",
                "om studio",
                "point at the frame",
                "commercial launch",
            ],
        },
        SeedSpec {
            capability_id: "engine:huashu-art-motion",
            kind: "engine",
            title: "Huashu Art Motion",
            summary: "Painterly, art-history, and retro HTML5 Canvas motion across 53 style recipes including 09_postimp, 9 explainer grammars (Kurzgesagt, Vox, 3Blue1Brown, Whiteboard, Kinetic Type), and anti-slideshow QA.",
            license: "MIT",
            status: "active",
            priority: 92,
            keywords: &[
                "huashu",
                "huashu-art-motion",
                "art-motion",
                "art history",
                "painterly",
                "graphic",
                "retro",
                "09_postimp",
                "postimp",
                "explainer",
                "explainer grammar",
                "kurzgesagt",
                "vox",
                "3blue1brown",
                "3b1b",
                "whiteboard",
                "kinetic type",
                "anti-slideshow",
                "art recipe",
                "motion graphics",
            ],
        },
        SeedSpec {
            capability_id: "engine:huashu-design",
            kind: "engine",
            title: "Huashu Design HTML Visuals",
            summary: "HTML-native prototypes, UI mockups, editable PPTX and vector PDF decks, infographics, and App Store promo shots with 100 style specimens, 7 Narrow Bridges, and design_lint.py.",
            license: "MIT + PolyForm Shield (stickers excluded)",
            status: "active",
            priority: 92,
            keywords: &[
                "huashu-design",
                "huashu design",
                "deck",
                "slides",
                "pptx",
                "pdf",
                "infographic",
                "ui mockup",
                "html prototype",
                "app store",
                "style specimens",
                "design_lint",
            ],
        },
        SeedSpec {
            capability_id: "skill:nuwa-director-distiller",
            kind: "skill",
            title: "Nuwa Director Distiller",
            summary: "Six-dimensional primary-source mental-model distiller for turning master filmmakers and thinkers into holdout-validated persona skills with voice banks and human diff approval.",
            license: "MIT",
            status: "active",
            priority: 88,
            keywords: &[
                "nuwa",
                "nuwa-skill",
                "nuwa-director-distiller",
                "persona",
                "thinker",
                "distill",
                "mental models",
                "voice bank",
                "holdout",
                "primary source",
            ],
        },
        SeedSpec {
            capability_id: "skill:darwin-skill",
            kind: "skill",
            title: "Darwin Skill Evolution Harness",
            summary: "Autonomous SKILL.md static auditing, blind-judged benchmarking against a bare baseline, and holdout-validated skill evolution with 5 approval gates and deterministic keep/revert ratchets.",
            license: "MIT",
            status: "active",
            priority: 88,
            keywords: &[
                "darwin",
                "darwin-skill",
                "audit skill",
                "evolve skill",
                "benchmark skill",
                "blind judge",
                "holdout",
                "skill.md",
                "rubric",
                "immutable zone",
            ],
        },
        SeedSpec {
            capability_id: "engine:rea-video",
            kind: "engine",
            title: "rea-video Shot Forensics",
            summary: "Reference video decomposition into scene cuts, keyframes, audio cadence, and a structured VIDEO.md remake blueprint.",
            license: "MIT",
            status: "active",
            priority: 80,
            keywords: &[
                "rea-video",
                "rea",
                "shot forensics",
                "forensics",
                "reference video",
                "decompose",
                "decomposition",
                "scene cuts",
                "video.md",
                "remake blueprint",
                "blueprint",
                "keyframes",
                "audio cadence",
                "style teardown",
            ],
        },
        SeedSpec {
            capability_id: "engine:reanimate",
            kind: "engine",
            title: "reanimate Motion Clone",
            summary: "SSIM diff strip comparison and visual parity loop for motion cloning, with opt-in Haskell SVG animation and FFrames fallback.",
            license: "BSD-3-Clause",
            status: "opt-in",
            priority: 65,
            keywords: &[
                "reanimate",
                "motion clone",
                "ssim",
                "diff strip",
                "visual parity",
                "parity loop",
                "haskell",
                "svg animation",
                "fframes fallback",
            ],
        },
        SeedSpec {
            capability_id: "engine:sous-chef",
            kind: "engine",
            title: "Sous Chef Rough-Cut Engine",
            summary: "Transcript-driven rough-cut engine for silence removal, filler words (um, uh), repeated takes, word-padded ripple cuts, and smart zoom keyframes.",
            license: "MIT",
            status: "active",
            priority: 80,
            keywords: &[
                "sous-chef",
                "sous chef",
                "rough-cut",
                "rough cut",
                "transcript",
                "transcript-driven",
                "silence removal",
                "filler words",
                "um",
                "uh",
                "repeated takes",
                "ripple cuts",
                "word-padded",
                "smart zoom",
                "zoom keyframes",
            ],
        },
        SeedSpec {
            capability_id: "engine:dinoctor",
            kind: "engine",
            title: "Dinoctor Director Studio",
            summary: "Multi-scene timeline director studio with PipeWire voiceover recording, live-tap sound effects, keyframe motion, canvas move on screen, and look at shot directing.",
            license: "MIT",
            status: "active",
            priority: 80,
            keywords: &[
                "dinoctor",
                "director studio",
                "multi-scene",
                "multi-scene timeline",
                "pipewire",
                "voiceover",
                "voiceover recording",
                "live-tap",
                "sound effects",
                "sfx",
                "keyframe motion",
                "canvas move",
                "move on screen",
                "look at shot",
            ],
        },
        SeedSpec {
            capability_id: "engine:fframes",
            kind: "engine",
            title: "FFrames Rust Programmatic Video",
            summary: "High-speed native Rust programmatic video rendering with SVG, Skia Vulkan or CPU backends, AudioMap, and beat-synced kinetic typography.",
            license: "MIT",
            status: "active",
            priority: 85,
            keywords: &[
                "fframes",
                "rust",
                "native rust",
                "programmatic video",
                "skia",
                "vulkan",
                "tiny-skia",
                "svg",
                "svgr",
                "audiomap",
                "beat-synced",
                "kinetic typography",
            ],
        },
        SeedSpec {
            capability_id: "engine:remotion-21st",
            kind: "engine",
            title: "Remotion + 21st.dev React Video",
            summary: "React and Tailwind programmatic video with 21st.dev UI components, SaaS UI mockups, browser and code windows, cursor spotlights, and kinetic captions.",
            license: "Remotion Company License",
            status: "active",
            priority: 80,
            keywords: &[
                "remotion",
                "remotion-21st",
                "21st.dev",
                "21st",
                "react",
                "tailwind",
                "saas",
                "ui mockups",
                "browser mockup",
                "browser window",
                "code window",
                "cursor spotlights",
                "kinetic captions",
                "react components",
            ],
        },
        SeedSpec {
            capability_id: "engine:open-archive",
            kind: "engine",
            title: "Open Archive Media Search",
            summary: "Zero-key public-domain media search across Wikimedia Commons, Internet Archive (archive.org), and NASA footage and stills with attributions.",
            license: "Apache-2.0",
            status: "active",
            priority: 75,
            keywords: &[
                "open-archive",
                "open archive",
                "zero-key",
                "public-domain",
                "public domain",
                "wikimedia commons",
                "wikimedia",
                "internet archive",
                "archive.org",
                "nasa",
                "archival footage",
                "stills",
                "attributions",
            ],
        },
        SeedSpec {
            capability_id: "engine:openmontage",
            kind: "engine",
            title: "OpenMontage (External BYO Reference)",
            summary: "External BYO AGPL-3.0 reference only, never vendored; documentary stage gates and archival workflow inspiration.",
            license: "AGPL-3.0 (External BYO Only)",
            status: "external-byo",
            priority: 40,
            keywords: &[
                "openmontage",
                "open-montage",
                "agpl-3.0",
                "agpl",
                "external-byo",
                "external byo",
                "documentary",
                "stage gates",
                "archival workflow",
            ],
        },
        SeedSpec {
            capability_id: "engine:google-flow",
            kind: "engine",
            title: "Google Flow Veo Cinematic Video",
            summary: "Cinematic AI video generation with Google Flow and Veo shot packets, boundary frame bundles, bridge continuity, and approval-gated paid API execution.",
            license: "Proprietary (Approval-Gated Paid API)",
            status: "opt-in",
            priority: 65,
            keywords: &[
                "google-flow",
                "google flow",
                "veo",
                "cinematic",
                "ai video",
                "shot packets",
                "boundary frame",
                "bridge continuity",
                "approval-gated",
                "paid api",
                "paid video",
            ],
        },
    ];
    specs.into_iter().map(|spec| spec.into_record(now)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_temp_ledger() -> (tempfile::TempDir, Ledger) {
        let tmp = tempfile::tempdir().expect("create tempdir");
        let ledger = Ledger::open(&tmp.path().join("ledger.sqlite3")).expect("open ledger");
        (tmp, ledger)
    }

    #[test]
    fn schema_and_sync_are_idempotent_with_zero_duplicates() {
        let (tmp, mut ledger) = open_temp_ledger();
        let empty_vault = tmp.path().join("empty-vault");
        fs::create_dir_all(&empty_vault).expect("create empty vault");

        ledger
            .ensure_capability_routing_schema()
            .expect("first schema init");
        ledger
            .ensure_capability_routing_schema()
            .expect("second schema init");

        let first = ledger
            .sync_capability_routes_from_vault(&empty_vault)
            .expect("first sync");
        let second = ledger
            .sync_capability_routes_from_vault(&empty_vault)
            .expect("second sync");

        assert_eq!(first.catalog_entries, 0);
        assert_eq!(first.skill_entries, 0);
        assert_eq!(first.fallback_entries, 16);
        assert_eq!(first.total_routes, 16);
        assert_eq!(second, first);

        let routes = ledger.list_capability_routes().expect("list routes");
        assert_eq!(routes.len(), 16);
        let unique_ids: BTreeSet<&str> = routes.iter().map(|r| r.capability_id.as_str()).collect();
        assert_eq!(unique_ids.len(), 16);
    }

    #[test]
    fn vault_sync_indexes_catalog_and_skills_and_overrides_fallbacks() {
        let (tmp, mut ledger) = open_temp_ledger();
        let vault_root = tmp.path().join("vault");
        let gov_dir = vault_root.join("wiki/governance");
        let skill_dir = vault_root.join("Skills/custom-skill");
        fs::create_dir_all(&gov_dir).expect("create governance dir");
        fs::create_dir_all(&skill_dir).expect("create skill dir");

        let catalog_md = "\
# Video Repo Catalog

| Repo / Tool | License | Role / Status | Summary |
| --- | --- | --- | --- |
| FFrames | MIT | active | Vault-owned Rust Skia Vulkan programmatic video renderer override |
| WhisperX | BSD-2-Clause | active | Word-level forced alignment for talking-head captions |

### Custom Section Engine
- **Capability ID:** `workflow:studio-qc`
- **License:** Apache-2.0
- **Status:** active
- **Keywords:** contact sheet, blind lens, qc gate
- **Summary:** Automated contact sheet and blind visual quality gate.
";
        fs::write(gov_dir.join("video-repo-catalog.md"), catalog_md).expect("write catalog");

        let skill_md = "\
---
name: \"custom-skill\"
category: \"motion\"
engine: \"fframes\"
status: \"active\"
license: \"Apache-2.0\"
keywords: [\"custom-kinetic\", \"neon-grid\"]
description: \"Builds neon grid kinetic title cards inside FFrames.\"
---

# Custom Skill

## Beat Alignment
Align every card transition to the AudioMap downbeat.
";
        fs::write(skill_dir.join("SKILL.md"), skill_md).expect("write skill");

        let summary = ledger
            .sync_capability_routes_from_vault(&vault_root)
            .expect("sync vault");

        assert_eq!(summary.catalog_entries, 3);
        assert_eq!(summary.skill_entries, 1);
        assert_eq!(summary.fallback_entries, 15);
        assert_eq!(summary.total_routes, 19);

        let routes = ledger.list_capability_routes().expect("list routes");
        let fframes = routes
            .iter()
            .find(|r| r.capability_id == "engine:fframes")
            .expect("fframes route present");
        assert_eq!(fframes.source_path, CATALOG_REL_PATH);
        assert!(
            fframes
                .summary
                .contains("Vault-owned Rust Skia Vulkan programmatic video renderer override")
        );

        let whisperx = routes
            .iter()
            .find(|r| r.capability_id == "repo:whisperx")
            .expect("whisperx catalog entry present");
        assert_eq!(whisperx.kind, "repo");
        assert_eq!(whisperx.license, "BSD-2-Clause");

        let qc = routes
            .iter()
            .find(|r| r.capability_id == "workflow:studio-qc")
            .expect("section workflow entry present");
        assert_eq!(qc.kind, "workflow");

        let custom_skill = routes
            .iter()
            .find(|r| r.capability_id == "skill:custom-skill")
            .expect("custom skill present");
        assert_eq!(custom_skill.kind, "skill");
        assert_eq!(custom_skill.source_path, "Skills/custom-skill/SKILL.md");
        assert!(custom_skill.keywords.iter().any(|k| k == "neon-grid"));
        assert!(custom_skill.keywords.iter().any(|k| k == "alignment"));

        let matched = ledger
            .match_capability_routes("neon-grid custom-kinetic", 3)
            .expect("match custom skill");
        assert_eq!(
            matched.first().map(|r| r.capability_id.as_str()),
            Some("skill:custom-skill")
        );
    }

    #[test]
    fn sculta_catalog_aliases_preserve_the_separate_vault_skill() {
        for alias in ["sculta", "sculta-3d", "sculta-3d-modeling"] {
            assert_eq!(canonical_capability_id(alias), Some(("engine:sculta", "engine")));
        }
        let vault = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault");
        let (routes, _, _, _) = collect_routes_from_vault_best_effort(&vault, "test");
        assert_eq!(routes["skill:sculta-3d-modeling"].kind, "skill");
        assert_eq!(routes["engine:sculta"].kind, "engine");
        let ranked = rank_capability_routes(
            routes.into_values().collect(),
            "create a watertight 3d glb CAD enclosure in sculta",
            1,
        );
        assert!(matches!(
            ranked[0].capability_id.as_str(),
            "engine:sculta" | "skill:sculta-3d-modeling"
        ));
        let gear_ranked = rank_capability_routes(
            collect_routes_from_vault_best_effort(&vault, "test")
                .0
                .into_values()
                .collect(),
            "parametric 3d meshing spur gears hardware video",
            1,
        );
        assert_eq!(gear_ranked[0].capability_id, "engine:sculta");
    }

    #[test]
    fn ranking_accuracy_routes_core_engines_to_top_slot() {
        let (tmp, mut ledger) = open_temp_ledger();
        let empty_vault = tmp.path().join("vault");
        fs::create_dir_all(&empty_vault).expect("create vault");
        ledger
            .sync_capability_routes_from_vault(&empty_vault)
            .expect("sync seeds");

        let cases = [
            (
                "create a watertight 3d glb CAD enclosure in sculta",
                "engine:sculta",
            ),
            (
                "huashu painterly 09_postimp kurzgesagt explainer",
                "engine:huashu-art-motion",
            ),
            (
                "decompose reference video into VIDEO.md shot forensics with rea-video",
                "engine:rea-video",
            ),
            (
                "sous chef remove filler words um uh repeated takes rough cut",
                "engine:sous-chef",
            ),
            (
                "dinoctor pipewire voiceover recording multi-scene live sound effects",
                "engine:dinoctor",
            ),
            (
                "fframes native rust skia svg programmatic video",
                "engine:fframes",
            ),
            (
                "remotion react tailwind 21st.dev saas browser mockup",
                "engine:remotion-21st",
            ),
        ];

        for (query, expected_id) in cases {
            let results = ledger
                .match_capability_routes(query, 3)
                .expect("match query");
            assert!(
                !results.is_empty(),
                "expected at least one match for query: {query}"
            );
            let top_id = &results[0].capability_id;
            assert_eq!(
                top_id, expected_id,
                "query `{query}` ranked `{top_id}` first instead of `{expected_id}`",
            );
        }

        let empty_limit = ledger
            .match_capability_routes("fframes", 0)
            .expect("zero limit");
        assert_eq!(empty_limit.len(), 0);

        let blank_query = ledger
            .match_capability_routes("   ", 4)
            .expect("blank query");
        assert_eq!(blank_query.len(), 4);
        assert!(blank_query.iter().all(|r| r.status == "active"));

        let no_match = ledger
            .match_capability_routes("xyzzy_nonexistent_capability_token", 5)
            .expect("no match");
        assert_eq!(no_match.len(), 0);
    }

    #[test]
    fn the_catalog_never_offers_a_paid_video_model_that_is_shut_down() {
        let Some(date) = vh_core::paid_video::VEO_SHUT_DOWN else {
            return;
        };
        let (tmp, mut ledger) = open_temp_ledger();
        let vault = tmp.path().join("vault");
        // A vault that still offers the call, as an older or edited one may.
        fs::create_dir_all(vault.join("wiki/governance")).expect("create governance");
        fs::write(
            vault.join(CATALOG_REL_PATH),
            "| Repository | License | When to Use | Status |\n|---|---|---|---|\n\
             | **Google Flow** | Proprietary | Veo cinematic ai video, paid video | active |\n",
        )
        .expect("write catalog");

        for root in [tmp.path().join("no-vault"), vault] {
            ledger.sync_capability_routes_from_vault(&root).expect("sync");
            for query in [
                "veo",
                "google-flow",
                "engine:google-flow",
                "generate video with veo",
                "generate a cinematic ai video",
                "paid video api",
            ] {
                for limit in [1, 3, 20] {
                    let indexed = ledger.match_capability_routes(query, limit).expect("match");
                    let read_only = match_capability_routes_from_vault_read_only(&root, query, limit);
                    for routes in [indexed, read_only] {
                        assert!(routes.len() <= limit);
                        let (last, others) = routes.split_last().expect("an answer");
                        assert!(others.iter().all(|r| r.capability_id != PAID_VIDEO_ID));
                        assert_eq!(last.capability_id, PAID_VIDEO_ID, "{query}: no reason given");
                        assert!(!last.is_available(), "{query}: offered as {}", last.status);
                        assert!(last.summary.contains(date) && !last.summary.contains('\n'));
                    }
                }
            }
            let blank = ledger.match_capability_routes("", 50).expect("blank");
            assert!(blank.iter().all(|r| r.capability_id != PAID_VIDEO_ID));
            let other = ledger.match_capability_routes("import a clip", 50).expect("other");
            assert!(other.iter().all(|r| r.capability_id != PAID_VIDEO_ID));
        }
    }

    #[test]
    fn deleting_skill_directory_prunes_stale_route_on_resync() {
        let (tmp, mut ledger) = open_temp_ledger();
        let vault_root = tmp.path().join("vault");
        let skill_dir = vault_root.join("Skills/custom-skill");
        fs::create_dir_all(&skill_dir).expect("create skill dir");

        let skill_md = "\
---
name: \"custom-skill\"
description: \"Temporary custom skill to verify stale route pruning.\"
keywords: [\"ephemeral-skill\"]
---

# Custom Skill
";
        fs::write(skill_dir.join("SKILL.md"), skill_md).expect("write skill");

        let first = ledger
            .sync_capability_routes_from_vault(&vault_root)
            .expect("initial sync");
        assert_eq!(first.skill_entries, 1);
        assert_eq!(first.total_routes, 17);

        let before = ledger.list_capability_routes().expect("list before delete");
        assert!(
            before
                .iter()
                .any(|r| r.capability_id == "skill:custom-skill")
        );

        fs::remove_dir_all(&skill_dir).expect("remove skill dir");

        let second = ledger
            .sync_capability_routes_from_vault(&vault_root)
            .expect("resync after delete");
        assert_eq!(second.skill_entries, 0);
        assert_eq!(second.fallback_entries, 16);
        assert_eq!(second.total_routes, 16);

        let after = ledger.list_capability_routes().expect("list after delete");
        assert!(
            after
                .iter()
                .all(|r| r.capability_id != "skill:custom-skill")
        );
        let matched = ledger
            .match_capability_routes("ephemeral-skill", 5)
            .expect("match deleted skill");
        assert_eq!(matched.len(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_governance_dir_skips_external_catalog_safely() {
        let (tmp, mut ledger) = open_temp_ledger();
        let external_gov = tmp.path().join("external-governance");
        fs::create_dir_all(&external_gov).expect("create external governance dir");
        let external_catalog = "\
# External Catalog

| Repo / Tool | License | Role / Status | Summary |
| --- | --- | --- | --- |
| SecretExternalRepo | MIT | active | External secret route that must never be indexed |
";
        fs::write(
            external_gov.join("video-repo-catalog.md"),
            external_catalog,
        )
        .expect("write external catalog");

        let vault_root = tmp.path().join("vault");
        let wiki_dir = vault_root.join("wiki");
        fs::create_dir_all(&wiki_dir).expect("create wiki dir");
        std::os::unix::fs::symlink(&external_gov, wiki_dir.join("governance"))
            .expect("create governance symlink");

        let summary = ledger
            .sync_capability_routes_from_vault(&vault_root)
            .expect("sync vault with symlinked governance");

        assert_eq!(summary.catalog_entries, 0);
        assert_eq!(summary.skill_entries, 0);
        assert_eq!(summary.fallback_entries, 16);
        assert_eq!(summary.total_routes, 16);

        let routes = ledger.list_capability_routes().expect("list routes");
        assert!(
            routes
                .iter()
                .all(|r| r.capability_id != "repo:secretexternalrepo")
        );
        let matched = ledger
            .match_capability_routes("secretexternalrepo", 5)
            .expect("match external route");
        assert_eq!(matched.len(), 0);
    }

    #[test]
    fn handles_utf8_phrases_malformed_skill_ids_duplicate_catalog_rows_and_oversized_files() {
        assert!(!contains_phrase("caf\u{00e9}bar", "bar"));
        assert!(!contains_phrase("\u{65e5}\u{672c}\u{8a9e}foo", "foo"));
        assert!(contains_phrase("\u{65e5}\u{672c}\u{8a9e} foo bar", "foo"));
        assert!(contains_phrase(
            "alpha \u{65e5}\u{672c}\u{8a9e} beta",
            "\u{65e5}\u{672c}\u{8a9e}"
        ));
        assert!(!contains_phrase(
            "x\u{65e5}\u{672c}\u{8a9e}y",
            "\u{65e5}\u{672c}\u{8a9e}"
        ));

        for malformed in [":", "engine:", ":only-suffix", "---"] {
            let skill_md = format!(
                "---\ncapability_id: \"{malformed}\"\nname: \"Ignored Name\"\n---\n\n# Body\n"
            );
            let rec = parse_skill_markdown("fallback-dir", &skill_md, "2026-12-14T00:00:00Z");
            assert_eq!(rec.capability_id, "skill:fallback-dir");
            assert_eq!(rec.kind, "skill");
        }

        let valid_prefixed = "---\ncapability_id: \"workflow:custom-flow\"\n---\n\n# Body\n";
        let rec_prefixed =
            parse_skill_markdown("ignored-dir", valid_prefixed, "2026-12-14T00:00:00Z");
        assert_eq!(rec_prefixed.capability_id, "workflow:custom-flow");
        assert_eq!(rec_prefixed.kind, "workflow");

        let valid_slug = "---\ncapability_id: \"solo-slug\"\n---\n\n# Body\n";
        let rec_slug = parse_skill_markdown("ignored-dir", valid_slug, "2026-12-14T00:00:00Z");
        assert_eq!(rec_slug.capability_id, "skill:solo-slug");
        assert_eq!(rec_slug.kind, "skill");

        let (tmp, mut ledger) = open_temp_ledger();
        let vault_root = tmp.path().join("vault");
        let gov_dir = vault_root.join("wiki/governance");
        let huge_skill_dir = vault_root.join("Skills/huge-skill");
        fs::create_dir_all(&gov_dir).expect("create governance dir");
        fs::create_dir_all(&huge_skill_dir).expect("create huge skill dir");

        let dup_catalog = "\
# Video Repo Catalog

| Repo / Tool | License | Role / Status | Summary |
| --- | --- | --- | --- |
| FFrames | MIT | active | First table mention |
| FFrames | MIT | active | Duplicate table mention |
| WhisperX | BSD-2-Clause | active | Word-level alignment |

### FFrames
- **License:** MIT
- **Status:** active
- **Summary:** Section mention for same canonical engine ID
";
        fs::write(gov_dir.join("video-repo-catalog.md"), dup_catalog).expect("write dup catalog");

        let oversized_len = usize::try_from(MAX_VAULT_MARKDOWN_BYTES).expect("u64 fits usize") + 64;
        let oversized_content = "a".repeat(oversized_len);
        fs::write(huge_skill_dir.join("SKILL.md"), oversized_content)
            .expect("write oversized skill");

        let summary = ledger
            .sync_capability_routes_from_vault(&vault_root)
            .expect("sync vault");
        assert_eq!(summary.catalog_entries, 2);
        assert_eq!(summary.skill_entries, 0);
        assert_eq!(summary.fallback_entries, 15);
        assert_eq!(summary.total_routes, 17);
    }

    #[cfg(unix)]
    #[test]
    fn match_capability_routes_from_vault_read_only_works_without_db_in_readonly_dir() {
        use std::os::unix::fs::PermissionsExt;

        struct RestoreDirTree {
            dirs: Vec<std::path::PathBuf>,
        }

        impl Drop for RestoreDirTree {
            fn drop(&mut self) {
                for dir in &self.dirs {
                    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
                }
            }
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let vault_root = tmp.path().join("ro-vault");
        let gov_dir = vault_root.join("wiki/governance");
        let skill_dir = vault_root.join("Skills/kinetic-captions");
        fs::create_dir_all(&gov_dir).expect("mkdir gov");
        fs::create_dir_all(&skill_dir).expect("mkdir skill");

        fs::write(
            gov_dir.join("video-repo-catalog.md"),
            "# Video Repo Catalog\n\n| Repo / Tool | License | Role / Status | Summary |\n| --- | --- | --- | --- |\n| WhisperX | BSD-2-Clause | active | Word-level forced alignment for talking-head captions |\n",
        )
        .expect("write catalog");
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: Kinetic Captions\ndescription: Word-level animated captions and karaoke timing.\nkeywords: [captions, karaoke, subtitles]\n---\n# Kinetic Captions\n",
        )
        .expect("write skill");

        let _guard = RestoreDirTree {
            dirs: vec![
                vault_root.clone(),
                vault_root.join("wiki"),
                gov_dir.clone(),
                vault_root.join("Skills"),
                skill_dir.clone(),
            ],
        };
        for dir in &[
            &skill_dir,
            &vault_root.join("Skills"),
            &gov_dir,
            &vault_root.join("wiki"),
            &vault_root,
        ] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).expect("chmod 555");
        }

        // Zero SQLite DB exists under vault_root.
        assert!(!vault_root.join("_system").exists());

        let skill_matches =
            match_capability_routes_from_vault_read_only(&vault_root, "karaoke captions", 5);
        assert_eq!(
            skill_matches.first().map(|r| r.capability_id.as_str()),
            Some("skill:kinetic-captions")
        );

        let catalog_matches =
            match_capability_routes_from_vault_read_only(&vault_root, "whisperx forced alignment", 5);
        assert_eq!(
            catalog_matches.first().map(|r| r.capability_id.as_str()),
            Some("repo:whisperx")
        );

        let seed_matches =
            match_capability_routes_from_vault_read_only(&vault_root, "fframes skia vulkan", 5);
        assert_eq!(
            seed_matches.first().map(|r| r.capability_id.as_str()),
            Some("engine:fframes")
        );

        // Confirm zero filesystem writes occurred.
        assert!(!vault_root.join("_system").exists());
    }

    fn has_src_number_suffix(capability_id: &str) -> bool {
        let Some((_, tail)) = capability_id.rsplit_once("-src-") else {
            return false;
        };
        !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit())
    }

    #[test]
    fn strips_src_suffixes_and_merges_canonical_catalog_rows_without_duplicates() {
        let (tmp, mut ledger) = open_temp_ledger();
        let vault_root = tmp.path().join("vault");
        let gov_dir = vault_root.join("wiki/governance");
        fs::create_dir_all(&gov_dir).expect("mkdir governance");

        let catalog_md = concat!(
            "# Unified Video Production Repo Catalog\n\n",
            "| Repository | License | Integration Mode | When to Use |\n",
            "| --- | --- | --- | --- |\n",
            "| **FFrames** (`dmtrKovalenko/fframes`, `src-04`) | MIT | Native Rust engine | Kinetic typography |\n",
            "| **Remotion** (`remotion-dev/remotion`, `src-01`..`src-03`) | Company License | Node sandbox | React video |\n",
            "| **Huashu Art Motion** (`alchaincyf/huashu-art-motion`, `src-18`) | MIT | Painterly Canvas lane | Editorial art motion |\n",
            "| **huashu-motion** (`alchaincyf/huashu-motion`, `src-28`) | MIT | Commercial launch-film studio | GSAP launch films |\n",
            "| **nuwa-skill** (`alchaincyf/nuwa-skill`, `src-29`) | MIT | Mental-model distiller | Distill director personas |\n",
            "| **huashu-design** (`alchaincyf/huashu-design`, `src-30`) | MIT + PolyForm Shield | HTML visual design engine | Decks, mockups, infographics |\n",
            "| **darwin-skill** (`alchaincyf/darwin-skill`, `src-31`) | MIT | Skill audit and evolution harness | Benchmark and evolve SKILL.md |\n",
            "| **Earshot** (`Leonxlnx/earshot`, `src-22`) | MIT | Local CPU procedural SFX | Procedural foley stings |\n",
        );
        fs::write(gov_dir.join("video-repo-catalog.md"), catalog_md).expect("write catalog");

        let summary = ledger
            .sync_capability_routes_from_vault(&vault_root)
            .expect("sync catalog");
        assert_eq!(summary.catalog_entries, 8);
        assert_eq!(summary.fallback_entries, 9);
        assert_eq!(summary.total_routes, 17);

        let routes = ledger.list_capability_routes().expect("list routes");
        for route in &routes {
            assert!(
                !has_src_number_suffix(&route.capability_id),
                "capability_id must never end with -src-XX: {}",
                route.capability_id
            );
        }

        let ids: BTreeSet<&str> = routes.iter().map(|r| r.capability_id.as_str()).collect();
        for canonical in [
            "engine:fframes",
            "engine:remotion-21st",
            "engine:huashu-art-motion",
            "engine:huashu-motion",
            "engine:huashu-design",
            "skill:nuwa-director-distiller",
            "skill:darwin-skill",
            "repo:earshot",
        ] {
            assert!(ids.contains(canonical), "missing canonical route {canonical}");
        }

        // Verify zero duplicate repo:* rows were created for canonical tools.
        for route in &routes {
            if route.kind == "repo" {
                assert!(
                    !route.capability_id.contains("huashu")
                        && !route.capability_id.contains("darwin")
                        && !route.capability_id.contains("nuwa")
                        && !route.capability_id.contains("fframes")
                        && !route.capability_id.contains("remotion"),
                    "unexpected duplicate repo route: {}",
                    route.capability_id
                );
            }
        }

        // Direct identity resolver checks on raw -src-XX suffixes.
        assert_eq!(
            resolve_catalog_identity("huashu-art-motion-src-18", None),
            Some(("engine:huashu-art-motion".to_owned(), "engine".to_owned()))
        );
        assert_eq!(
            resolve_catalog_identity("huashu-motion-src-28", None),
            Some(("engine:huashu-motion".to_owned(), "engine".to_owned()))
        );
        assert_eq!(
            resolve_catalog_identity("huashu-design-src-30", None),
            Some(("engine:huashu-design".to_owned(), "engine".to_owned()))
        );
        assert_eq!(
            resolve_catalog_identity("darwin-skill-src-31", None),
            Some(("skill:darwin-skill".to_owned(), "skill".to_owned()))
        );

        // Also verify real studio-vault has zero -src-XX suffixes when synced.
        let real_vault = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault");
        if real_vault.join(CATALOG_REL_PATH).is_file() {
            let (_tmp2, mut real_ledger) = open_temp_ledger();
            real_ledger
                .sync_capability_routes_from_vault(&real_vault)
                .expect("sync real studio-vault");
            let real_routes = real_ledger.list_capability_routes().expect("list real routes");
            for route in &real_routes {
                assert!(
                    !has_src_number_suffix(&route.capability_id),
                    "real studio-vault emitted -src-XX capability_id: {}",
                    route.capability_id
                );
            }
        }
    }

    #[test]
    fn best_one_seeds_rank_at_top_by_priority_order() {
        let (tmp, mut ledger) = open_temp_ledger();
        let empty_vault = tmp.path().join("empty-vault");
        fs::create_dir_all(&empty_vault).expect("mkdir empty vault");

        ledger
            .sync_capability_routes_from_vault(&empty_vault)
            .expect("sync seeds");
        let routes = ledger.list_capability_routes().expect("list routes");
        assert!(routes.len() >= 7);

        let top_seven: Vec<(&str, i32)> = routes
            .iter()
            .take(7)
            .map(|r| (r.capability_id.as_str(), r.priority))
            .collect();
        assert_eq!(
            top_seven,
            vec![
                ("skill:hybrid-directors-cut", 96),
                ("engine:huashu-motion", 95),
                ("engine:huashu-art-motion", 92),
                ("engine:huashu-design", 92),
                ("skill:darwin-skill", 88),
                ("skill:nuwa-director-distiller", 88),
                ("engine:fframes", 85),
            ]
        );
    }

    #[test]
    fn hybrid_directors_cut_seed_ranks_first_with_priority_96() {
        let (tmp, mut ledger) = open_temp_ledger();
        let empty_vault = tmp.path().join("empty-vault");
        fs::create_dir_all(&empty_vault).expect("mkdir empty vault");

        ledger
            .sync_capability_routes_from_vault(&empty_vault)
            .expect("sync seeds");

        let matched = ledger
            .match_capability_routes(
                "higgsfield camera optics mixed media shot by shot hybrid director",
                3,
            )
            .expect("match hybrid director query");
        assert!(
            !matched.is_empty(),
            "expected hybrid director seed to match"
        );
        assert_eq!(matched[0].capability_id, "skill:hybrid-directors-cut");
        assert_eq!(matched[0].priority, 96);

        assert_eq!(
            resolve_catalog_identity("hybrid-directors-cut", None),
            Some(("skill:hybrid-directors-cut".to_owned(), "skill".to_owned()))
        );
        assert_eq!(
            resolve_catalog_identity("hybrid-director", None),
            Some(("skill:hybrid-directors-cut".to_owned(), "skill".to_owned()))
        );
        assert_eq!(
            resolve_catalog_identity("directors-cut", None),
            Some(("skill:hybrid-directors-cut".to_owned(), "skill".to_owned()))
        );
    }

    #[test]
    fn parses_inline_and_block_yaml_keywords_frontmatter() {
        let inline_quoted = concat!(
            "---\n",
            "name: \"huashu-design\"\n",
            "keywords: [\"huashu-design\", \"pptx\", \"ui-mockup\", 'app-store']\n",
            "description: \"HTML prototypes and editable PPTX decks.\"\n",
            "---\n\n# huashu-design\n",
        );
        let rec_inline =
            parse_skill_markdown("huashu-design", inline_quoted, "2026-12-14T00:00:00Z");
        assert!(rec_inline.keywords.iter().any(|k| k == "huashu-design"));
        assert!(rec_inline.keywords.iter().any(|k| k == "pptx"));
        assert!(rec_inline.keywords.iter().any(|k| k == "ui-mockup"));
        assert!(rec_inline.keywords.iter().any(|k| k == "ui mockup"));
        assert!(rec_inline.keywords.iter().any(|k| k == "app-store"));
        assert!(rec_inline.keywords.iter().any(|k| k == "app store"));

        let inline_unquoted = concat!(
            "---\n",
            "name: darwin-skill\n",
            "keywords: [darwin, blind-judge, holdout] # inline comment\n",
            "description: Skill evolution harness.\n",
            "---\n\n# darwin-skill\n",
        );
        let rec_unquoted =
            parse_skill_markdown("darwin-skill", inline_unquoted, "2026-12-14T00:00:00Z");
        assert!(rec_unquoted.keywords.iter().any(|k| k == "darwin"));
        assert!(rec_unquoted.keywords.iter().any(|k| k == "blind-judge"));
        assert!(rec_unquoted.keywords.iter().any(|k| k == "blind judge"));
        assert!(rec_unquoted.keywords.iter().any(|k| k == "holdout"));

        let block_list = concat!(
            "---\n",
            "name: \"block-design\"\n",
            "keywords:\n",
            "  - huashu-design\n",
            "  - \"pptx\"\n",
            "  - 'deck'\n",
            "  - style-specimens # comment\n",
            "description: \"Block YAML keyword list test.\"\n",
            "---\n\n# Block Design\n",
        );
        let rec_block = parse_skill_markdown("block-design", block_list, "2026-12-14T00:00:00Z");
        assert!(rec_block.keywords.iter().any(|k| k == "huashu-design"));
        assert!(rec_block.keywords.iter().any(|k| k == "pptx"));
        assert!(rec_block.keywords.iter().any(|k| k == "deck"));
        assert!(rec_block.keywords.iter().any(|k| k == "style-specimens"));
        assert!(rec_block.keywords.iter().any(|k| k == "style specimens"));
    }
}
