use crate::{SoundLibraryItem, StudioVault};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use vh_core::ConfinedPath;

const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SHORT_DESCRIPTION_CHARS: usize = 220;
const MAX_SPECIALTY_CHARS: usize = 200;
const UNVERIFIED_LICENSE: &str = "Unverified license";
const HUASHU_MUSIC_LICENSE_URL: &str =
    "https://github.com/alchaincyf/huashu-motion/blob/main/music/LICENSE.md";

/// Cross-referenced vault links for a single AI Team specialist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLinks {
    pub agent_id: String,
    pub agent_name: String,
    pub role_folder: String,
    pub linked_skills: Vec<String>,
    pub linked_brains: Vec<String>,
    pub linked_workflows: Vec<String>,
    pub peer_reviewers: Vec<String>,
}

/// Unified curated repository entry merged from `Design Craft` and governance catalogs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignCraftRepoEntry {
    pub id: String,
    pub name: String,
    pub short_description: String,
    pub repo_url: String,
    pub category: String,
    pub license: String,
    pub source_file: String,
}

/// Summary and full dossier markdown for a `Design Craft` advisory mind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignMindSummary {
    pub name: String,
    pub slug: String,
    pub specialty: String,
    pub dossier_markdown: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct AgentLinksFrontmatter {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    brains: Vec<String>,
    #[serde(default)]
    workflows: Vec<String>,
    #[serde(default)]
    reviewers: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct MindFrontmatter {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    current_role: Option<String>,
    #[serde(default)]
    specialty: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Default)]
struct AgentLinksBuilder {
    agent_id: String,
    agent_name: String,
    role_folder: String,
    skills: BTreeSet<String>,
    brains: BTreeSet<String>,
    workflows: BTreeSet<String>,
    reviewers: BTreeSet<String>,
}

impl StudioVault {
    /// Loads cross-referenced AI Team specialist links from `AI Team/Agents/`.
    pub fn load_all_agent_links(&self) -> Vec<AgentLinks> {
        load_all_agent_links(self.root())
    }

    /// Loads the unified repository catalog merged from `Design Craft` and governance tables.
    pub fn load_unified_repo_catalog(&self) -> Vec<DesignCraftRepoEntry> {
        load_unified_repo_catalog(self.root())
    }

    /// Loads all `Design Craft` advisory mind summaries and dossiers from `Design Craft/minds/`.
    pub fn load_design_minds(&self) -> Vec<DesignMindSummary> {
        load_design_minds(self.root())
    }
}

/// Safely walks `vault_root/AI Team/Agents`, merging `agent-index.md` and every `*/AGENT.md`
/// into one sorted, deduplicated `AgentLinks` entry per specialist.
pub fn load_all_agent_links(vault_root: &Path) -> Vec<AgentLinks> {
    if !is_safe_dir(vault_root) {
        return Vec::new();
    }
    let ai_team_dir = vault_root.join("AI Team");
    let agents_root = ai_team_dir.join("Agents");
    if !is_safe_dir(&ai_team_dir) || !is_safe_dir(&agents_root) {
        return Vec::new();
    }

    let mut by_id: BTreeMap<String, AgentLinksBuilder> = BTreeMap::new();

    let index_path = agents_root.join("agent-index.md");
    if let Some(raw_index) = read_regular_file_bounded(&index_path, MAX_READ_BYTES) {
        parse_agent_index_markdown(&raw_index, &mut by_id);
    }

    let Ok(rd) = std::fs::read_dir(&agents_root) else {
        return finalize_agent_links(by_id);
    };

    let mut role_dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_safe_dir(path))
        .collect();
    role_dirs.sort();

    for role_dir_path in role_dirs {
        let Some(role_folder) = role_dir_path
            .file_name()
            .and_then(|name| name.to_str())
            .map(ToOwned::to_owned)
        else {
            continue;
        };
        let manifest_path = role_dir_path.join("AGENT.md");
        let Some(content) = read_regular_file_bounded(&manifest_path, MAX_READ_BYTES) else {
            continue;
        };

        let (fm_opt, body) = split_frontmatter(&content);
        let fm: AgentLinksFrontmatter = fm_opt
            .and_then(|yaml| serde_saphyr::from_str(yaml).ok())
            .unwrap_or_default();

        let agent_id = fm
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| slugify(&role_folder), ToOwned::to_owned);
        if agent_id.is_empty() {
            continue;
        }

        let agent_name = fm
            .name
            .as_deref()
            .or(fm.role.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| role_folder.clone(), ToOwned::to_owned);

        let builder = by_id
            .entry(agent_id.clone())
            .or_insert_with(|| AgentLinksBuilder {
                agent_id: agent_id.clone(),
                ..AgentLinksBuilder::default()
            });

        if builder.agent_name.is_empty() || fm.name.is_some() {
            builder.agent_name = sanitize_dashes(&agent_name);
        }
        builder.role_folder = role_folder;

        for skill in fm.skills {
            if let Some(clean) = normalize_link_token(&skill) {
                builder.skills.insert(clean);
            }
        }
        for brain in fm.brains {
            if let Some(clean) = normalize_link_token(&brain) {
                builder.brains.insert(clean);
            }
        }
        for wf in fm.workflows {
            if let Some(clean) = normalize_link_token(&wf) {
                builder.workflows.insert(clean);
            }
        }
        for reviewer in fm.reviewers {
            if let Some(clean) = normalize_reviewer_token(&reviewer) {
                builder.reviewers.insert(clean);
            }
        }

        extract_agent_body_links(body, builder);
    }

    finalize_agent_links(by_id)
}

/// Merges `Design Craft/INDEX.md`, `Design Craft/cards/*.md`, and
/// `wiki/governance/video-repo-catalog.md` into a deduplicated, normalized catalog.
pub fn load_unified_repo_catalog(vault_root: &Path) -> Vec<DesignCraftRepoEntry> {
    if !is_safe_dir(vault_root) {
        return Vec::new();
    }
    let mut by_key: BTreeMap<String, DesignCraftRepoEntry> = BTreeMap::new();

    // 1. Governance video production repository matrix (richest studio-specific metadata).
    let wiki_dir = vault_root.join("wiki");
    let gov_dir = wiki_dir.join("governance");
    let gov_catalog = gov_dir.join("video-repo-catalog.md");
    if is_safe_dir(&wiki_dir)
        && is_safe_dir(&gov_dir)
        && let Some(raw_gov) = read_regular_file_bounded(&gov_catalog, MAX_READ_BYTES)
    {
        for entry in parse_video_repo_catalog(&raw_gov) {
            let key = repo_dedup_key(&entry.repo_url, &entry.name);
            by_key.entry(key).or_insert(entry);
        }
    }

    // 2. Detailed Design Craft cards/*.md entries (rich 1-2 sentence descriptions).
    let dc_dir = vault_root.join("Design Craft");
    if is_safe_dir(&dc_dir) {
        let cards_dir = dc_dir.join("cards");
        if is_safe_dir(&cards_dir)
            && let Ok(rd) = std::fs::read_dir(&cards_dir)
        {
            let mut card_paths: Vec<PathBuf> = rd
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    is_safe_file(path)
                        && path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                })
                .collect();
            card_paths.sort();

            for card_path in card_paths {
                let Some(fname) = card_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(ToOwned::to_owned)
                else {
                    continue;
                };
                if fname.starts_with('_') {
                    continue;
                }
                let Some(raw_card) = read_regular_file_bounded(&card_path, MAX_READ_BYTES) else {
                    continue;
                };
                let source_file = format!("Design Craft/cards/{fname}");
                for entry in parse_design_card_markdown(&raw_card, &fname, &source_file) {
                    let key = repo_dedup_key(&entry.repo_url, &entry.name);
                    if let Some(existing) = by_key.get_mut(&key) {
                        enrich_repo_entry(existing, &entry);
                    } else {
                        by_key.insert(key, entry);
                    }
                }
            }
        }

        // 3. Design Craft/INDEX.md core picks (merged and enriched by cards/*.md).
        let index_path = dc_dir.join("INDEX.md");
        if let Some(raw_index) = read_regular_file_bounded(&index_path, MAX_READ_BYTES) {
            for entry in parse_design_index_markdown(&raw_index) {
                let key = repo_dedup_key(&entry.repo_url, &entry.name);
                if let Some(existing) = by_key.get_mut(&key) {
                    if is_unverified_license(&existing.license)
                        && !is_unverified_license(&entry.license)
                    {
                        existing.license = entry.license;
                    }
                } else {
                    by_key.insert(key, entry);
                }
            }
        }
    }

    let mut entries: Vec<DesignCraftRepoEntry> = by_key.into_values().collect();
    entries.sort_by(|left, right| {
        left.category
            .cmp(&right.category)
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.repo_url.cmp(&right.repo_url))
    });

    // Guarantee unique deterministic IDs even if two distinct URLs share a display name.
    let mut used_ids: BTreeSet<String> = BTreeSet::new();
    for entry in &mut entries {
        if !used_ids.insert(entry.id.clone()) {
            let suffix = slugify(
                entry
                    .repo_url
                    .trim_start_matches("https://github.com/")
                    .trim_start_matches("https://"),
            );
            let candidate = if suffix.is_empty() {
                format!("{}-alt", entry.id)
            } else {
                format!("{}-{suffix}", entry.id)
            };
            let mut final_id = candidate.clone();
            let mut counter = 2usize;
            while !used_ids.insert(final_id.clone()) {
                final_id = format!("{candidate}-{counter}");
                counter += 1;
            }
            entry.id = final_id;
        }
    }

    entries
}

/// Safely loads all non-symlink `*.md` dossiers in `vault_root/Design Craft/minds/`, sorted by `name`.
pub fn load_design_minds(vault_root: &Path) -> Vec<DesignMindSummary> {
    if !is_safe_dir(vault_root) {
        return Vec::new();
    }
    let dc_dir = vault_root.join("Design Craft");
    let minds_dir = dc_dir.join("minds");
    if !is_safe_dir(&dc_dir) || !is_safe_dir(&minds_dir) {
        return Vec::new();
    }

    let Ok(rd) = std::fs::read_dir(&minds_dir) else {
        return Vec::new();
    };

    let mut paths: Vec<PathBuf> = rd
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            is_safe_file(path)
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        })
        .collect();
    paths.sort();

    let mut minds = Vec::new();
    for path in paths {
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.starts_with('_') {
            continue;
        }
        let Some(raw) = read_regular_file_bounded(&path, MAX_READ_BYTES) else {
            continue;
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("design-mind");
        let (fm_opt, body) = split_frontmatter(&raw);
        let fm: MindFrontmatter = fm_opt
            .and_then(|yaml| serde_saphyr::from_str(yaml).ok())
            .unwrap_or_default();

        let raw_name = fm
            .title
            .as_deref()
            .or(fm.name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| extract_h1(body))
            .unwrap_or_else(|| stem.to_owned());
        let name = clean_prose(&raw_name, 120);
        let slug = {
            let s = slugify(&name);
            if s.is_empty() { slugify(stem) } else { s }
        };

        let raw_specialty = fm
            .specialty
            .as_deref()
            .or(fm.current_role.as_deref())
            .or(fm.subtitle.as_deref())
            .or(fm.role.as_deref())
            .or(fm.description.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| first_clean_summary_line(body))
            .unwrap_or_else(|| "Design Craft Advisor".to_owned());
        let specialty = {
            let cleaned = clean_prose(&raw_specialty, MAX_SPECIALTY_CHARS);
            if cleaned.is_empty() {
                "Design Craft Advisor".to_owned()
            } else {
                cleaned
            }
        };

        minds.push(DesignMindSummary {
            name,
            slug,
            specialty,
            dossier_markdown: raw,
        });
    }

    minds.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.slug.cmp(&right.slug))
    });
    minds
}

/// Scans an optional `huashu-motion` engine directory for royalty-free music tracks listed in
/// `engine_root/music/catalog.json`, refusing symlinks and emitting only confined local audio files.
pub fn scan_huashu_motion_music_tracks(engine_root: &Path) -> Vec<SoundLibraryItem> {
    if !is_safe_dir(engine_root) {
        return Vec::new();
    }
    let music_dir = engine_root.join("music");
    if !is_safe_dir(&music_dir) {
        return Vec::new();
    }
    let catalog_path = music_dir.join("catalog.json");
    let Some(raw) = read_regular_file_bounded(&catalog_path, MAX_READ_BYTES) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };

    let catalog_license_url = resolve_huashu_license_url(
        val.get("license").and_then(serde_json::Value::as_str),
        HUASHU_MUSIC_LICENSE_URL,
    );

    let mut items = Vec::new();
    let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut used_ids: BTreeSet<String> = BTreeSet::new();

    if let Some(tracks) = val.get("tracks").and_then(serde_json::Value::as_array) {
        for track in tracks {
            let Some(rel_file) = track
                .get("file")
                .or_else(|| track.get("path"))
                .or_else(|| track.get("filename"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };

            let Some(confined_path) = resolve_confined_audio_file(&music_dir, rel_file) else {
                continue;
            };
            if !seen_paths.insert(confined_path.clone()) {
                continue;
            }

            let raw_id = track
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    confined_path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("track")
                });
            let id_slug = slugify(raw_id);
            let base_id = format!(
                "huashu-motion:{}",
                if id_slug.is_empty() {
                    "track"
                } else {
                    &id_slug
                }
            );
            let mut id = base_id.clone();
            let mut counter = 2usize;
            while !used_ids.insert(id.clone()) {
                id = format!("{base_id}-{counter}");
                counter += 1;
            }

            let raw_title = track
                .get("name")
                .or_else(|| track.get("title"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or_else(
                    || sanitize_dashes(&humanize_stem(&confined_path)),
                    |s| clean_prose(s, 120),
                );

            let moods = extract_string_list(track.get("mood"));
            let extra_tags = extract_string_list(track.get("tags"));
            let bpm = track
                .get("bpm")
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite() && (1.0..=500.0).contains(v));
            let duration = track
                .get("duration")
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite() && (0.1..=86_400.0).contains(v));

            let mut tag_set: BTreeSet<String> = BTreeSet::new();
            tag_set.insert("huashu-motion".to_owned());
            tag_set.insert("music".to_owned());
            for m in &moods {
                tag_set.insert(m.to_ascii_lowercase());
            }
            for t in extra_tags {
                tag_set.insert(t.to_ascii_lowercase());
            }
            if let Some(bpm_val) = bpm {
                let rounded = bpm_val.round() as u32;
                tag_set.insert(format!("{rounded}bpm"));
            }

            let description = build_huashu_track_description(&moods, bpm, duration);
            let license_url = resolve_huashu_license_url(
                track.get("license").and_then(serde_json::Value::as_str),
                &catalog_license_url,
            );

            items.push(SoundLibraryItem {
                id,
                title: raw_title,
                description,
                group: "music".to_owned(),
                source_kind: "huashu-motion".to_owned(),
                abs_path: confined_path,
                license_url,
                tags: tag_set.into_iter().collect(),
            });
        }
    }

    items.sort_by(|left, right| {
        left.title
            .cmp(&right.title)
            .then_with(|| left.id.cmp(&right.id))
    });
    items
}

fn finalize_agent_links(by_id: BTreeMap<String, AgentLinksBuilder>) -> Vec<AgentLinks> {
    by_id
        .into_values()
        .map(|builder| AgentLinks {
            agent_id: builder.agent_id,
            agent_name: builder.agent_name,
            role_folder: builder.role_folder,
            linked_skills: builder.skills.into_iter().collect(),
            linked_brains: builder.brains.into_iter().collect(),
            linked_workflows: builder.workflows.into_iter().collect(),
            peer_reviewers: builder.reviewers.into_iter().collect(),
        })
        .collect()
}

fn parse_agent_index_markdown(raw: &str, by_id: &mut BTreeMap<String, AgentLinksBuilder>) {
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') {
            continue;
        }
        let cols = split_markdown_table_row(trimmed);
        if cols.len() < 5 {
            continue;
        }
        let first_cell = strip_inline_code_and_bold(&cols[0]);
        if first_cell.is_empty()
            || first_cell.eq_ignore_ascii_case("id")
            || first_cell.chars().all(|c| c == '-' || c == ':')
        {
            continue;
        }

        let agent_id = first_cell.trim().to_owned();
        let agent_name = sanitize_dashes(&strip_inline_code_and_bold(&cols[1]));
        let role_folder = extract_role_folder_from_cell(&cols[2]);

        let builder = by_id
            .entry(agent_id.clone())
            .or_insert_with(|| AgentLinksBuilder {
                agent_id: agent_id.clone(),
                ..AgentLinksBuilder::default()
            });

        if !agent_name.is_empty() && builder.agent_name.is_empty() {
            builder.agent_name = agent_name;
        }
        if !role_folder.is_empty() && builder.role_folder.is_empty() {
            builder.role_folder = role_folder;
        }

        for reviewer_part in cols[4].split(',') {
            if let Some(clean) = normalize_reviewer_token(reviewer_part) {
                builder.reviewers.insert(clean);
            }
        }

        for cell in &cols {
            extract_agent_body_links(cell, builder);
        }
    }
}

fn extract_role_folder_from_cell(cell: &str) -> String {
    if let Some((target, alias)) = parse_first_wikilink(cell) {
        if let Some(after_agents) = target.split("Agents/").nth(1)
            && let Some(folder) = after_agents.split('/').next()
            && !folder.is_empty()
        {
            return folder.trim().to_owned();
        }
        if let Some(display) = alias
            && !display.is_empty()
        {
            return display;
        }
    }
    strip_inline_code_and_bold(cell)
}

fn extract_agent_body_links(body: &str, builder: &mut AgentLinksBuilder) {
    // 1. Extract [[...]] wikilinks.
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("]]") else {
            break;
        };
        let inner = &after_open[..end];
        let (target, alias) = split_wikilink_inner(inner);
        classify_vault_reference(&target, alias.as_deref(), builder);
        rest = &after_open[end + 2..];
    }

    // 2. Extract backticked path references (preserves spaces such as `Design Craft/...`).
    let mut bt_rest = body;
    while let Some(start) = bt_rest.find('`') {
        let after_open = &bt_rest[start + 1..];
        let Some(end) = after_open.find('`') else {
            break;
        };
        let span = after_open[..end].trim();
        classify_vault_reference(span, None, builder);
        bt_rest = &after_open[end + 1..];
    }

    // 3. Scan bare references to `Design Craft/...`, `Skills/...`, `wiki/...`, `Workflows/...`, `WF-...`.
    let mut dc_rest = body;
    while let Some(pos) = dc_rest.find("Design Craft/") {
        let slice = &dc_rest[pos..];
        let end = slice
            .find(['\n', '\r', '`', ']', ')', ',', ';', '"', '\''])
            .unwrap_or(slice.len());
        let candidate = slice[..end].trim().trim_end_matches('.');
        if candidate.len() > "Design Craft/".len() {
            builder.brains.insert(candidate.to_owned());
        }
        dc_rest = &slice["Design Craft/".len()..];
    }

    for raw_token in body.split_whitespace() {
        let token = raw_token.trim_matches(|c: char| {
            matches!(
                c,
                '`' | '*'
                    | '_'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | ','
                    | '.'
                    | ';'
                    | ':'
                    | '"'
                    | '\''
            )
        });
        if token.is_empty() {
            continue;
        }
        if token.starts_with("Skills/") && token.len() > "Skills/".len() {
            builder.skills.insert(token.to_owned());
        } else if token.starts_with("wiki/") && token.len() > "wiki/".len() {
            builder.brains.insert(token.to_owned());
        } else if token.starts_with("Workflows/") && token.len() > "Workflows/".len() {
            builder.workflows.insert(token.to_owned());
        } else if is_workflow_code(token) {
            builder
                .workflows
                .insert(token.trim_end_matches(".md").to_owned());
        }
    }

    // 4. Scan explicit reviewer lines in the body.
    for line in body.lines() {
        let stripped = line
            .trim()
            .trim_start_matches(['-', '*', ' '])
            .trim_start_matches("**");
        let lower = stripped.to_ascii_lowercase();
        let is_reviewer_line = lower.starts_with("reviewers for your output:")
            || lower.starts_with("peer reviewers:")
            || lower.starts_with("reviewers:");
        if is_reviewer_line && let Some((_, rhs)) = stripped.split_once(':') {
            for part in rhs.split(',') {
                if let Some(clean) = normalize_reviewer_token(part) {
                    builder.reviewers.insert(clean);
                }
            }
        }
    }
}

fn classify_vault_reference(target: &str, alias: Option<&str>, builder: &mut AgentLinksBuilder) {
    let trimmed = target.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return;
    }
    if trimmed.starts_with("Skills/") && trimmed.len() > "Skills/".len() {
        builder.skills.insert(trimmed.to_owned());
    } else if (trimmed.starts_with("wiki/") && trimmed.len() > "wiki/".len())
        || (trimmed.starts_with("Design Craft/") && trimmed.len() > "Design Craft/".len())
    {
        builder.brains.insert(trimmed.to_owned());
    } else if (trimmed.starts_with("Workflows/") && trimmed.len() > "Workflows/".len())
        || is_workflow_code(trimmed)
    {
        builder
            .workflows
            .insert(trimmed.trim_end_matches(".md").to_owned());
    } else if trimmed.starts_with("AI Team/Agents/") {
        let reviewer = alias.map(str::trim).filter(|s| !s.is_empty()).or_else(|| {
            trimmed
                .split("Agents/")
                .nth(1)
                .and_then(|after| after.split('/').next())
        });
        if let Some(rev) = reviewer
            && !rev.eq_ignore_ascii_case(&builder.role_folder)
            && !rev.eq_ignore_ascii_case(&builder.agent_id)
            && !rev.eq_ignore_ascii_case(&builder.agent_name)
            && let Some(clean) = normalize_reviewer_token(rev)
        {
            builder.reviewers.insert(clean);
        }
    }
}

fn is_workflow_code(token: &str) -> bool {
    let trimmed = token.trim_end_matches(".md");
    let Some(rest) = trimmed.strip_prefix("WF-") else {
        return false;
    };
    let mut chars = rest.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_digit() && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn normalize_link_token(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim_start_matches("[[")
        .trim_end_matches("]]");
    let (target, _) = split_wikilink_inner(trimmed);
    let clean = target.trim();
    if clean.is_empty() {
        None
    } else {
        Some(sanitize_dashes(clean))
    }
}

fn normalize_reviewer_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let extracted = if let Some((target, alias)) = parse_first_wikilink(trimmed) {
        alias
            .filter(|a| !a.is_empty())
            .or_else(|| {
                target
                    .split("Agents/")
                    .nth(1)
                    .and_then(|after| after.split('/').next())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or(target)
    } else {
        trimmed.to_owned()
    };

    let clean = extracted
        .replace(['`', '*'], "")
        .trim()
        .trim_matches(|c: char| matches!(c, '.' | ';' | ':' | ',' | '(' | ')'))
        .trim()
        .to_owned();
    if clean.is_empty() || clean.eq_ignore_ascii_case("none") || clean == "-" {
        None
    } else {
        Some(sanitize_dashes(&clean))
    }
}

fn parse_video_repo_catalog(raw: &str) -> Vec<DesignCraftRepoEntry> {
    let mut entries = Vec::new();
    let mut in_matrix = false;
    let mut header_cols: Vec<String> = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## ") {
            let lower = trimmed.to_ascii_lowercase();
            in_matrix = lower.contains("repository")
                || lower.contains("catalog")
                || lower.contains("matrix");
            header_cols.clear();
            continue;
        }
        if !trimmed.starts_with('|') {
            continue;
        }
        let cols = split_markdown_table_row(trimmed);
        if cols.len() < 3 {
            continue;
        }
        let first_clean = strip_inline_code_and_bold(&cols[0]);
        if first_clean.chars().all(|c| c == '-' || c == ':') {
            continue;
        }
        if header_cols.is_empty()
            && (first_clean.eq_ignore_ascii_case("repository")
                || first_clean.eq_ignore_ascii_case("repo")
                || first_clean.eq_ignore_ascii_case("name"))
        {
            in_matrix = true;
            header_cols = cols
                .iter()
                .map(|c| strip_inline_code_and_bold(c).to_ascii_lowercase())
                .collect();
            continue;
        }
        if !in_matrix {
            continue;
        }

        let Some((name, repo_url)) = parse_governance_repo_cell(&cols[0]) else {
            continue;
        };

        let lic_idx = find_header_col(&header_cols, &["license", "licence"]).unwrap_or(1);
        let mode_idx = find_header_col(&header_cols, &["integration"]).unwrap_or(2);
        let use_idx =
            find_header_col(&header_cols, &["when to use", "description", "summary"]).unwrap_or(5);
        let cat_idx = find_header_col(&header_cols, &["category"]);

        let raw_license = cols.get(lic_idx).map_or("", String::as_str);
        let raw_mode = cols.get(mode_idx).map_or("", String::as_str);
        let raw_use = cols.get(use_idx).map_or("", String::as_str);
        let raw_cat = cat_idx
            .and_then(|idx| cols.get(idx))
            .map_or("", String::as_str);

        let category = if raw_cat.is_empty() {
            infer_video_catalog_category(&name, raw_mode, raw_use)
        } else {
            normalize_showcase_category(raw_cat)
        };
        let license = normalize_license_badge(raw_license, &name, raw_mode);

        let clean_mode = strip_local_path_parens(raw_mode);
        let clean_use = strip_raw_license_tokens(raw_use);
        let combined_desc = match (clean_mode.trim(), clean_use.trim()) {
            ("", "") => curated_fallback_description(&name, &repo_url, category),
            (mode, "") => mode.to_owned(),
            ("", use_case) => use_case.to_owned(),
            (mode, use_case) => format!("{mode}. {use_case}"),
        };
        let short_description = clean_prose(&combined_desc, MAX_SHORT_DESCRIPTION_CHARS);
        let id = slugify(&name);

        entries.push(DesignCraftRepoEntry {
            id,
            name: clean_prose(&name, 100),
            short_description,
            repo_url,
            category: category.to_owned(),
            license,
            source_file: "wiki/governance/video-repo-catalog.md".to_owned(),
        });
    }

    entries
}

fn find_header_col(headers: &[String], needles: &[&str]) -> Option<usize> {
    headers
        .iter()
        .position(|h| needles.iter().any(|n| h.contains(n)))
}

fn parse_governance_repo_cell(cell: &str) -> Option<(String, String)> {
    let trimmed = cell.trim();
    let is_bold_entry = trimmed.starts_with("**");
    let name = if let Some(after_bold) = trimmed.strip_prefix("**")
        && let Some(end_bold) = after_bold.find("**")
    {
        after_bold[..end_bold].trim().to_owned()
    } else {
        trimmed
            .split('(')
            .next()
            .unwrap_or(trimmed)
            .replace(['*', '`'], "")
            .trim()
            .to_owned()
    };
    if name.is_empty() {
        return None;
    }

    // Search backticked spans first (e.g. `dmtrKovalenko/fframes`, `21st.dev/community/video`).
    let mut rest = trimmed;
    while let Some(start) = rest.find('`') {
        let after_open = &rest[start + 1..];
        let Some(end) = after_open.find('`') else {
            break;
        };
        let span = after_open[..end].trim();
        if !span.starts_with("src-")
            && let Some(url) = canonicalize_repo_url(span)
        {
            return Some((name, url));
        }
        rest = &after_open[end + 1..];
    }

    // Fallback: search parenthesized segments (e.g. (owner/repo)).
    if let Some(open) = trimmed.find('(')
        && let Some(close_rel) = trimmed[open + 1..].find(')')
    {
        let inside = &trimmed[open + 1..open + 1 + close_rel];
        for part in inside.split(',') {
            let candidate = part.trim().trim_matches('`');
            if !candidate.starts_with("src-")
                && let Some(url) = canonicalize_repo_url(candidate)
            {
                return Some((name, url));
            }
        }
    }

    // Fallback: check if the name itself is `owner/repo` or a URL.
    if let Some(url) = canonicalize_repo_url(&name) {
        return Some((name, url));
    }

    // Bold governance matrix rows without an upstream URL yet (e.g. evaluation-only entries
    // such as HyperFrames) get a valid public GitHub repository search link instead of being dropped.
    if is_bold_entry {
        let query_slug = slugify(&name);
        if !query_slug.is_empty() {
            return Some((
                name,
                format!("https://github.com/search?q={query_slug}&type=repositories"),
            ));
        }
    }

    None
}

fn parse_design_card_markdown(
    raw: &str,
    filename: &str,
    source_file: &str,
) -> Vec<DesignCraftRepoEntry> {
    let category = normalize_showcase_category(
        extract_h1(raw)
            .as_deref()
            .unwrap_or(filename.trim_end_matches(".md")),
    );

    let mut entries = Vec::new();
    let mut skip_section = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("## ") {
            let lower = heading.trim().to_ascii_lowercase();
            skip_section = lower.starts_with("watch")
                || lower.starts_with("drop")
                || lower.starts_with("also relevant");
            continue;
        }
        if skip_section || !trimmed.starts_with("- **") || trimmed.contains("primary card:") {
            continue;
        }
        let Some(after_open) = trimmed.strip_prefix("- **") else {
            continue;
        };
        let Some(end_bold) = after_open.find("**") else {
            continue;
        };
        let raw_name = after_open[..end_bold].trim();
        let after_name = after_open[end_bold + 2..].trim_start();
        let Some(after_paren) = after_name.strip_prefix('(') else {
            continue;
        };
        let Some(close_idx) = after_paren.find("):") else {
            continue;
        };
        let raw_target = after_paren[..close_idx].trim();
        let Some(repo_url) = canonicalize_repo_url(raw_target) else {
            continue;
        };

        let body_and_meta = after_paren[close_idx + 2..].trim();
        let (desc_section, raw_license, raw_meta) =
            split_card_description_and_license(body_and_meta);

        let lead_desc = desc_section
            .split(" Why:")
            .next()
            .unwrap_or(desc_section)
            .split(" Caveat:")
            .next()
            .unwrap_or(desc_section);
        let cleaned_desc = clean_prose(
            &strip_raw_license_tokens(lead_desc),
            MAX_SHORT_DESCRIPTION_CHARS,
        );
        let license = normalize_license_badge(raw_license, raw_name, raw_meta);
        let name = clean_prose(raw_name, 100);
        let short_description = if cleaned_desc.is_empty() {
            curated_fallback_description(&name, &repo_url, category)
        } else {
            cleaned_desc
        };

        let id = slugify(&name);

        entries.push(DesignCraftRepoEntry {
            id,
            name,
            short_description,
            repo_url,
            category: category.to_owned(),
            license,
            source_file: source_file.to_owned(),
        });
    }

    entries
}

fn split_card_description_and_license(body: &str) -> (&str, &str, &str) {
    let trimmed = body.trim_end();
    if trimmed.ends_with(']')
        && let Some(open_idx) = trimmed.rfind('[')
    {
        let desc = trimmed[..open_idx].trim();
        let meta = &trimmed[open_idx + 1..trimmed.len() - 1];
        let license = first_comma_outside_parens(meta).trim();
        return (desc, license, meta);
    }
    (trimmed, "", "")
}

fn first_comma_outside_parens(input: &str) -> &str {
    let mut depth = 0usize;
    for (idx, ch) in input.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return &input[..idx],
            _ => {}
        }
    }
    input
}

fn parse_design_index_markdown(raw: &str) -> Vec<DesignCraftRepoEntry> {
    let mut entries = Vec::new();
    let mut category = "Components";

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("## ") {
            let clean_heading = heading.split(" (cards/").next().unwrap_or(heading).trim();
            category = normalize_showcase_category(clean_heading);
            continue;
        }
        let Some(item) = trimmed.strip_prefix("- ") else {
            continue;
        };
        let parts: Vec<&str> = item.split(" | ").map(str::trim).collect();
        if parts.len() < 3 {
            continue;
        }
        let Some(repo_url) = canonicalize_repo_url(parts[1]) else {
            continue;
        };
        let name = clean_prose(parts[0], 100);
        if name.is_empty() {
            continue;
        }
        let flags = parts.get(3).copied().unwrap_or("");
        let license = normalize_license_badge(parts[2], &name, flags);
        let short_description = curated_fallback_description(&name, &repo_url, category);
        let id = slugify(&name);

        entries.push(DesignCraftRepoEntry {
            id,
            name,
            short_description,
            repo_url,
            category: category.to_owned(),
            license,
            source_file: "Design Craft/INDEX.md".to_owned(),
        });
    }

    entries
}

fn enrich_repo_entry(existing: &mut DesignCraftRepoEntry, incoming: &DesignCraftRepoEntry) {
    if existing.short_description.is_empty()
        || (is_fallback_description(&existing.short_description)
            && !is_fallback_description(&incoming.short_description))
    {
        existing
            .short_description
            .clone_from(&incoming.short_description);
    }
    if is_unverified_license(&existing.license) && !is_unverified_license(&incoming.license) {
        existing.license.clone_from(&incoming.license);
    }
}

fn is_unverified_license(license: &str) -> bool {
    let lower = license.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower == "unverified license"
        || lower == "unconfirmed"
        || lower == "unverified"
        || lower == "noassertion"
        || lower.contains("license-unconfirmed")
}

fn is_fallback_description(desc: &str) -> bool {
    let lower = desc.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.starts_with("curated ")
        || lower.ends_with("toolkit for studio workflows.")
}

fn strip_raw_license_tokens(input: &str) -> String {
    input
        .replace("(license-unconfirmed)", "")
        .replace("license-unconfirmed", "")
        .trim()
        .to_owned()
}

fn strip_local_path_parens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open) = rest.find('(') {
        let Some(close_rel) = rest[open + 1..].find(')') else {
            out.push_str(rest);
            return strip_raw_license_tokens(&out);
        };
        let inside = rest[open + 1..open + 1 + close_rel]
            .trim()
            .trim_matches('`');
        let is_local_fs_path = inside.starts_with("~/")
            || inside.starts_with("/var/")
            || inside.starts_with("/home/")
            || inside.starts_with("/Users/");
        out.push_str(&rest[..open]);
        if !is_local_fs_path {
            out.push('(');
            out.push_str(&rest[open + 1..open + 1 + close_rel]);
            out.push(')');
        }
        rest = &rest[open + 1 + close_rel + 1..];
    }
    out.push_str(rest);
    strip_raw_license_tokens(&out)
}

fn curated_fallback_description(name: &str, repo_url: &str, category: &str) -> String {
    let key = slugify(name);
    let curated: Option<&str> = match key.as_str() {
        "three-js" => Some(
            "Foundational JavaScript 3D library with WebGPU, WebGL2 fallback, and TSL node shaders.",
        ),
        "react-three-fiber" => Some(
            "Declarative React reconciler for building interactive Three.js 3D scenes and render loops.",
        ),
        "babylon-js" => Some(
            "Full-featured TypeScript 3D engine with native WebGPU, Node Material editor, physics, and WebXR.",
        ),
        "p5-js" => Some(
            "Creative coding JavaScript library for generative graphics, interactive typography, and audio-visual sketches.",
        ),
        "playcanvas-supersplat" => Some(
            "Browser-based 3D Gaussian Splatting editor, optimizer, and compact web publisher built on PlayCanvas.",
        ),
        "drei" => Some(
            "Collection of reusable cameras, controls, loaders, staging presets, and shaders for React Three Fiber.",
        ),
        "paper-shaders" => Some(
            "Zero-dependency WebGL canvas shaders for mesh gradients, dithering, halftones, and animated hero textures.",
        ),
        "spark-sparkjs" | "spark" => Some(
            "High-performance 3D Gaussian Splatting renderer that integrates directly into the Three.js scene graph.",
        ),
        "tresjs" => Some(
            "Declarative Vue 3 renderer for Three.js with Vite and Nuxt integration plus reactive scene loaders.",
        ),
        "threlte" => Some(
            "Declarative Three.js component framework for Svelte 5 with physics, extras, and scene animation tooling.",
        ),
        "gltf-transform" => Some(
            "TypeScript SDK and CLI for inspecting, pruning, and compressing glTF 2.0 and GLB 3D assets.",
        ),
        "motion" => Some(
            "Declarative spring and timeline animation library for React and JavaScript user interfaces.",
        ),
        "gsap" => Some(
            "Precision JavaScript animation timeline platform with ScrollTrigger, Flip, SplitText, and SVG morphing.",
        ),
        "lenis" => Some(
            "Lightweight smooth-scrolling library that pairs editorial scroll feel with native browser scrollbars.",
        ),
        "fframes" => Some(
            "Native Rust programmatic video rendering engine for kinetic typography, shaders, and fast alpha overlays.",
        ),
        "remotion" => Some(
            "React-based programmatic video framework for SaaS product demos, UI mockups, and component scenes.",
        ),
        "earshot" => Some(
            "Local CPU procedural sound effects synthesizer and audio critic for transitions, foley, and UI stings.",
        ),
        "subtitle-edit" => Some(
            "Subtitle authoring and caption QC companion for reading speed, line breaks, and cue timing alignment.",
        ),
        "shadcn-ui" => Some(
            "Copy-and-paste React component collection built on accessible headless primitives and Tailwind CSS.",
        ),
        "tailwind-css" => Some(
            "Utility-first CSS framework for building consistent design tokens, responsive layouts, and UI systems.",
        ),
        "d3" => Some(
            "Modular JavaScript library for binding data to bespoke SVG, Canvas, and HTML visualizations.",
        ),
        "apache-echarts" => Some(
            "Enterprise Canvas and SVG charting engine supporting rich interactive dashboards and large datasets.",
        ),
        "lucide" => Some(
            "Crisp, consistent open-source SVG icon set with framework bindings for React, Vue, and Svelte.",
        ),
        "inter" => Some(
            "Variable sans-serif typeface engineered for crisp legibility across dense UI screens and metrics.",
        ),
        "huashu-design" => Some(
            "HTML-native visual design engine for UI prototypes, editable PPTX and vector PDF decks, infographics, and App Store promo shots with 100 style specimens.",
        ),
        "darwin-skill" => Some(
            "Autonomous SKILL.md auditing, blind-judged benchmarking, and holdout-validated skill evolution harness with deterministic keep or revert ratchets.",
        ),
        "huashu-motion" => Some(
            "Local GSAP and Three.js commercial launch-film studio with single-file HTML timelines, beat-synced audio, and point-at-the-frame review.",
        ),
        "huashu-art-motion" => Some(
            "Painterly HTML5 Canvas art-history motion and 9-grammar explainer engine with deterministic Playwright rendering and anti-slideshow QA gates.",
        ),
        "nuwa-skill" => Some(
            "Six-dimensional primary-source mental-model distiller for building holdout-validated director and domain thinker persona skills.",
        ),
        _ => None,
    };

    if let Some(text) = curated {
        return clean_prose(text, MAX_SHORT_DESCRIPTION_CHARS);
    }

    let slug_label = repo_url
        .trim_start_matches("https://github.com/")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let cat_lower = category.to_ascii_lowercase();
    let generated = if slug_label.is_empty() {
        format!("{name} open-source {cat_lower} toolkit for studio workflows.")
    } else {
        format!("{name} ({slug_label}) open-source {cat_lower} toolkit for studio workflows.")
    };
    clean_prose(&generated, MAX_SHORT_DESCRIPTION_CHARS)
}

fn infer_video_catalog_category(name: &str, mode: &str, when_to_use: &str) -> &'static str {
    let name_lower = name.to_ascii_lowercase();
    let combined = format!("{name} {mode} {when_to_use}").to_ascii_lowercase();

    // Explicit Huashu design and skill-evolution tools checked before broad keyword heuristics.
    if name_lower.contains("huashu-design") || name_lower.contains("huashu design") {
        return "Components";
    }
    if name_lower == "iwe"
        || name_lower.contains("laya")
        || name_lower.contains("nuwa")
        || name_lower.contains("darwin")
        || combined.contains("mcp companion")
        || combined.contains("mental-model")
        || combined.contains("agent-gate")
        || combined.contains("skill audit")
        || combined.contains("skill evolution")
        || combined.contains("skill benchmarking")
        || combined.contains("blind judge")
    {
        return "Agentic";
    }

    // Explicit audio, voice, SFX, and caption/subtitle tooling.
    if name_lower.contains("earshot")
        || name_lower.contains("subtitle")
        || name_lower.contains("parakeet")
        || name_lower.contains("mixkit")
        || combined.contains("sfx")
        || combined.contains("sound")
        || combined.contains("audio critic")
        || combined.contains("voice")
        || combined.contains("subtitle editing")
    {
        return "Audio & Voice";
    }
    if name_lower.contains("21st.dev")
        || name_lower.contains("gpui")
        || combined.contains("component registry")
        || combined.contains("component libraries")
    {
        return "Components";
    }
    if name_lower == "motion" {
        return "Motion";
    }
    "Video Engines"
}

fn normalize_showcase_category(raw: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("audio")
        || lower.contains("voice")
        || lower.contains("sound")
        || lower.contains("sfx")
        || lower.contains("music")
        || lower.contains("subtitle")
    {
        "Audio & Voice"
    } else if lower.contains("video") || lower.contains("film") || lower.contains("montage") {
        "Video Engines"
    } else if lower.contains("3d")
        || lower.contains("webgl")
        || lower.contains("webgpu")
        || lower.contains("shader")
    {
        "3D & Shaders"
    } else if lower.contains("motion")
        || lower.contains("animat")
        || lower.contains("scroll")
        || lower.contains("interaction")
    {
        "Motion"
    } else if lower.contains("data")
        || lower.contains("chart")
        || lower.contains("table")
        || lower.contains("viz")
        || lower.contains("visualiz")
    {
        "Data Viz"
    } else if lower.contains("type")
        || lower.contains("typo")
        || lower.contains("font")
        || lower.contains("color")
        || lower.contains("css")
        || lower.contains("accessib")
    {
        "Typography"
    } else if lower.contains("agent")
        || lower.contains("prompt")
        || lower.contains("mcp")
        || lower.contains("skill")
    {
        "Agentic"
    } else {
        "Components"
    }
}

fn normalize_license_badge(raw: &str, name: &str, context: &str) -> String {
    let clean = clean_prose(&strip_raw_license_tokens(raw), 120);
    let ctx_lower = context.to_ascii_lowercase();
    if clean.is_empty() {
        return if ctx_lower.contains("license-restricted") {
            "Restricted License".to_owned()
        } else {
            UNVERIFIED_LICENSE.to_owned()
        };
    }
    let lower = clean.to_ascii_lowercase();

    if lower.contains("agpl-3.0") {
        return if ctx_lower.contains("byo") || ctx_lower.contains("external") {
            "AGPL-3.0 (BYO External)".to_owned()
        } else {
            "AGPL-3.0".to_owned()
        };
    }
    if lower.contains("company licen") {
        return if name.to_ascii_lowercase().contains("remotion") {
            "Remotion Company License".to_owned()
        } else {
            "Company License".to_owned()
        };
    }
    if lower.starts_with("apache-2.0") || lower == "apache 2.0" {
        return "Apache-2.0".to_owned();
    }
    if lower.starts_with("bsd-3-clause") {
        return "BSD-3-Clause".to_owned();
    }
    if lower.starts_with("bsd-2-clause") {
        return "BSD-2-Clause".to_owned();
    }
    if lower.starts_with("mit") && !lower.starts_with("mixed") {
        return if lower.contains("polyform")
            || (name.to_ascii_lowercase().contains("huashu-design")
                && ctx_lower.contains("polyform"))
        {
            "MIT + PolyForm Shield (stickers excluded)".to_owned()
        } else if lower.contains("commercial") {
            "MIT / Commercial".to_owned()
        } else {
            "MIT".to_owned()
        };
    }
    if lower.starts_with("isc") {
        return "ISC".to_owned();
    }
    if lower.starts_with("mpl-2.0") {
        return "MPL-2.0".to_owned();
    }
    if lower.starts_with("lgpl-2.1") {
        return "LGPL-2.1".to_owned();
    }
    if lower.starts_with("ofl-1.1") {
        return "OFL-1.1".to_owned();
    }
    if lower.starts_with("cc0-1.0") {
        return if lower.contains("gpl-3.0") {
            "CC0-1.0 / GPL-3.0".to_owned()
        } else {
            "CC0-1.0".to_owned()
        };
    }
    if lower.starts_with("zlib") {
        return "Zlib".to_owned();
    }
    if lower.starts_with("unlicense") {
        return "Unlicense".to_owned();
    }
    if lower.starts_with("w3c") {
        return "W3C Standard".to_owned();
    }
    if lower == "noassertion"
        || lower == "unverified"
        || lower == "unconfirmed"
        || lower == "-"
        || lower.starts_with("unspecified")
        || lower.starts_with("external evaluation")
        || lower.contains("license-unconfirmed")
    {
        return if ctx_lower.contains("license-restricted") {
            "Restricted License".to_owned()
        } else {
            UNVERIFIED_LICENSE.to_owned()
        };
    }
    if lower.contains("gsap.com/standard-license") || lower.starts_with("standard 'no charge'") {
        return "GSAP Standard License".to_owned();
    }
    if lower.starts_with("proprietary") {
        return "Proprietary".to_owned();
    }
    if lower.starts_with("commercial") {
        return "Commercial".to_owned();
    }
    if lower.starts_with("mixed") {
        return if lower.contains("mit") && lower.contains("polyform") {
            "MIT + PolyForm Shield (stickers excluded)".to_owned()
        } else if lower.contains("gpl-3.0") {
            "Mixed (MIT / GPL-3.0)".to_owned()
        } else if lower.contains("ofl-1.1") {
            "Mixed (Freeware / OFL-1.1)".to_owned()
        } else if lower.contains("mit") && lower.contains("paid") {
            "Mixed (MIT / Commercial)".to_owned()
        } else {
            "Mixed".to_owned()
        };
    }
    if lower.contains("per-author") {
        return "Per-Author Community".to_owned();
    }
    if lower.contains("open-source") {
        return "Open-Source (Verify SPDX)".to_owned();
    }
    if lower.contains("curated ecosystem") || lower.contains("reference index") {
        return "Reference Index".to_owned();
    }

    let shortened = clean.split(['(', ';']).next().unwrap_or(&clean).trim();
    if shortened.is_empty() || is_unverified_license(shortened) {
        UNVERIFIED_LICENSE.to_owned()
    } else {
        clean_prose(shortened, 48)
    }
}

fn contains_forbidden_url_chars(input: &str) -> bool {
    input
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '"' | '\'' | '<' | '>'))
}

fn is_valid_public_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || !host.is_ascii() {
        return false;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.rsplit('.').next() == Some("local")
    {
        return false;
    }

    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for label in &labels {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return false;
        }
    }

    labels
        .last()
        .is_some_and(|tld| tld.len() >= 2 && tld.chars().any(|c| c.is_ascii_alphabetic()))
}

/// Strictly validates that `raw` is a safe public `https://` URL without control/quote/whitespace
/// characters, userinfo (`@`), non-443 ports, `localhost`/`.local`, or IP literals.
pub(crate) fn is_valid_https_url(raw: &str) -> bool {
    if raw.is_empty() || contains_forbidden_url_chars(raw) {
        return false;
    }
    let Some(after_scheme) = raw.strip_prefix("https://") else {
        return false;
    };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = if let Some((host_part, port_part)) = authority.split_once(':') {
        if host_part.is_empty() || port_part != "443" {
            return false;
        }
        host_part
    } else {
        authority
    };
    is_valid_public_hostname(host)
}

fn canonicalize_repo_url(raw: &str) -> Option<String> {
    if raw.is_empty() || contains_forbidden_url_chars(raw) {
        return None;
    }
    let trimmed = raw.trim_matches('`');
    if trimmed.is_empty() || trimmed.contains('`') {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("file:")
        || lower.starts_with("http://")
        || lower.starts_with("vbscript:")
    {
        return None;
    }

    if trimmed.starts_with("https://") {
        if !is_valid_https_url(trimmed) {
            return None;
        }
        return Some(normalize_url_trailing_slash(trimmed));
    }

    if trimmed.contains(':') {
        return None;
    }

    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.first().is_some_and(|first| first.contains('.')) {
        let host = segments[0];
        if !is_valid_public_hostname(host) {
            return None;
        }
        let valid_path = segments[1..].iter().all(|seg| {
            !matches!(*seg, "" | "." | "..")
                && seg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '@'))
        });
        if !valid_path {
            return None;
        }
        let candidate = format!("https://{trimmed}");
        if !is_valid_https_url(&candidate) {
            return None;
        }
        return Some(normalize_url_trailing_slash(&candidate));
    }

    if segments.len() == 2 {
        let owner = segments[0];
        let repo = segments[1].trim_end_matches(".git");
        let valid_owner = !owner.is_empty()
            && owner
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        let valid_repo = !matches!(repo, "" | "." | "..")
            && repo
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if valid_owner && valid_repo {
            return Some(format!("https://github.com/{owner}/{repo}"));
        }
    }

    None
}

fn normalize_url_trailing_slash(url: &str) -> String {
    if url.starts_with("https://github.com/") {
        url.trim_end_matches('/').to_owned()
    } else {
        url.to_owned()
    }
}

fn repo_dedup_key(repo_url: &str, name: &str) -> String {
    let normalized = repo_url.trim().trim_end_matches('/').to_ascii_lowercase();
    if normalized.is_empty() {
        slugify(name)
    } else {
        normalized
    }
}

pub(crate) fn resolve_confined_audio_file(music_dir: &Path, rel_file: &str) -> Option<PathBuf> {
    if !is_safe_dir(music_dir)
        || rel_file.is_empty()
        || rel_file.contains('\0')
        || rel_file.contains('\\')
    {
        return None;
    }
    let lower = rel_file.to_ascii_lowercase();
    for bad_prefix in ["http://", "https://", "file://", "rtsp://", "rtmp://"] {
        if lower.starts_with(bad_prefix) {
            return None;
        }
    }
    let rel_path = Path::new(rel_file);
    if rel_path.is_absolute()
        || rel_path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return None;
    }

    let ext = rel_path.extension().and_then(|e| e.to_str())?;
    if !matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp3" | "wav" | "ogg" | "flac" | "m4a"
    ) {
        return None;
    }

    // Refuse symlinks on every intermediate component from music_dir down to the file.
    let mut cursor = music_dir.to_path_buf();
    for comp in rel_path.components() {
        if matches!(comp, Component::CurDir) {
            continue;
        }
        cursor.push(comp);
        let meta = std::fs::symlink_metadata(&cursor).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
    }

    let final_meta = std::fs::symlink_metadata(&cursor).ok()?;
    if final_meta.file_type().is_symlink() || !final_meta.is_file() {
        return None;
    }

    let confined = ConfinedPath::new(music_dir, rel_path).ok()?;
    Some(confined.as_path().to_path_buf())
}

fn resolve_huashu_license_url(raw: Option<&str>, fallback: &str) -> String {
    if let Some(candidate) = raw
        && is_valid_https_url(candidate)
    {
        return candidate.to_owned();
    }
    if is_valid_https_url(fallback) {
        fallback.to_owned()
    } else {
        HUASHU_MUSIC_LICENSE_URL.to_owned()
    }
}

fn extract_string_list(val: Option<&serde_json::Value>) -> Vec<String> {
    let Some(v) = val else {
        return Vec::new();
    };
    if let Some(arr) = v.as_array() {
        arr.iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(sanitize_dashes)
            .collect()
    } else if let Some(single) = v.as_str() {
        single
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(sanitize_dashes)
            .collect()
    } else {
        Vec::new()
    }
}

fn build_huashu_track_description(
    moods: &[String],
    bpm: Option<f64>,
    duration: Option<f64>,
) -> String {
    let mut details: Vec<String> = Vec::new();
    if let Some(bpm_val) = bpm
        && bpm_val.is_finite()
        && (1.0..=500.0).contains(&bpm_val)
    {
        details.push(format!("{} BPM", bpm_val.round() as u32));
    }
    if let Some(dur) = duration
        && dur.is_finite()
        && (0.1..=86_400.0).contains(&dur)
    {
        let total_secs = dur.round() as u32;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        details.push(format!("{mins}:{secs:02}"));
    }
    if !moods.is_empty() {
        details.push(moods.join(", "));
    }

    if details.is_empty() {
        "Royalty-free huashu-motion instrumental track. Do not register with Content ID.".to_owned()
    } else {
        format!(
            "Royalty-free huashu-motion track ({}). Do not register with Content ID.",
            details.join(", ")
        )
    }
}

fn humanize_stem(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Track");
    sanitize_dashes(stem)
        .replace(['-', '_'], " ")
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                format!("{}{}", first.to_uppercase(), chars.as_str())
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn is_safe_dir(path: &Path) -> bool {
    let clean: PathBuf = path.components().collect();
    std::fs::symlink_metadata(&clean)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_dir())
}

pub(crate) fn safe_join_dirs(base: &Path, segments: &[&str]) -> Option<PathBuf> {
    let mut cursor = base.to_path_buf();
    for seg in segments {
        cursor.push(seg);
        if !is_safe_dir(&cursor) {
            return None;
        }
    }
    Some(cursor)
}

fn is_safe_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_file())
}

pub(crate) fn read_regular_file_bounded(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn split_frontmatter(content: &str) -> (Option<&str>, &str) {
    let trimmed = content.trim_start_matches('\u{feff}');
    let Some(rest) = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))
    else {
        return (None, trimmed);
    };

    if let Some(end) = rest.find("\n---") {
        let yaml = &rest[..end];
        let after = &rest[end + 4..];
        let body = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'))
            .unwrap_or(after);
        return (Some(yaml), body);
    }
    if let Some(end) = rest.find("\r\n---") {
        let yaml = &rest[..end];
        let after = &rest[end + 5..];
        let body = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'))
            .unwrap_or(after);
        return (Some(yaml), body);
    }
    (None, trimmed)
}

fn extract_h1(markdown: &str) -> Option<String> {
    markdown
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("# ").map(|s| s.trim().to_owned()))
}

fn first_clean_summary_line(body: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("---")
            || trimmed.starts_with('>')
            || trimmed.starts_with('|')
        {
            continue;
        }
        let cleaned = clean_prose(trimmed, MAX_SPECIALTY_CHARS);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    None
}

fn split_markdown_table_row(line: &str) -> Vec<String> {
    let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut prev_backslash = false;

    for ch in inner.chars() {
        if ch == '|' && !prev_backslash {
            cells.push(current.trim().to_owned());
            current.clear();
        } else {
            if prev_backslash && ch != '|' {
                current.push('\\');
            }
            if ch == '\\' {
                prev_backslash = true;
                continue;
            }
            current.push(ch);
            prev_backslash = false;
        }
    }
    if prev_backslash {
        current.push('\\');
    }
    cells.push(current.trim().to_owned());
    cells
}

fn strip_inline_code_and_bold(cell: &str) -> String {
    cell.replace(['`', '*'], "").trim().to_owned()
}

fn parse_first_wikilink(input: &str) -> Option<(String, Option<String>)> {
    let start = input.find("[[")?;
    let after = &input[start + 2..];
    let end = after.find("]]")?;
    Some(split_wikilink_inner(&after[..end]))
}

fn split_wikilink_inner(inner: &str) -> (String, Option<String>) {
    if let Some((target, alias)) = inner.split_once("\\|") {
        (target.trim().to_owned(), Some(alias.trim().to_owned()))
    } else if let Some((target, alias)) = inner.split_once('|') {
        (target.trim().to_owned(), Some(alias.trim().to_owned()))
    } else {
        (inner.trim().to_owned(), None)
    }
}

fn sanitize_dashes(input: &str) -> String {
    input
        .replace(" \u{2014} ", ": ")
        .replace('\u{2014}', " - ")
        .replace('\u{2013}', "-")
}

fn clean_prose(input: &str, max_chars: usize) -> String {
    let no_dashes = sanitize_dashes(input);
    let no_wikilinks = strip_wikilinks(&no_dashes);
    let no_md_links = strip_markdown_links(&no_wikilinks);

    let mut stripped = String::with_capacity(no_md_links.len());
    for line in no_md_links.lines() {
        let trimmed = line.trim().trim_start_matches('#').trim();
        if trimmed.is_empty() {
            continue;
        }
        if !stripped.is_empty() {
            stripped.push(' ');
        }
        for ch in trimmed.chars() {
            if !matches!(ch, '`' | '*' | '~') {
                stripped.push(ch);
            }
        }
    }

    let collapsed = stripped
        .replace("__", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    truncate_prose(&collapsed, max_chars)
}

fn strip_wikilinks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("[[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let (target, alias) = split_wikilink_inner(&after[..end]);
        out.push_str(alias.as_deref().unwrap_or(&target));
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_bracket) = rest.find('[') {
        let after_bracket = &rest[open_bracket + 1..];
        if let Some(mid) = after_bracket.find("](") {
            let after_mid = &after_bracket[mid + 2..];
            if let Some(close_paren) = after_mid.find(')') {
                out.push_str(&rest[..open_bracket]);
                out.push_str(&after_bracket[..mid]);
                rest = &after_mid[close_paren + 1..];
                continue;
            }
        }
        out.push_str(&rest[..=open_bracket]);
        rest = after_bracket;
    }
    out.push_str(rest);
    out
}

fn truncate_prose(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_owned();
    }
    let limit = max_chars.saturating_sub(3);
    let mut last_space_byte = 0usize;
    let mut cut_byte = input.len();
    for (count, (byte_idx, ch)) in input.char_indices().enumerate() {
        if count >= limit {
            cut_byte = byte_idx;
            break;
        }
        if ch.is_whitespace() {
            last_space_byte = byte_idx;
        }
    }
    let slice_end = if last_space_byte > 0 {
        last_space_byte
    } else {
        cut_byte
    };
    let head = input[..slice_end]
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-'));
    format!("{head}...")
}

fn slugify(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALLOWED_CATEGORIES: [&str; 8] = [
        "Video Engines",
        "Audio & Voice",
        "3D & Shaders",
        "Motion",
        "Components",
        "Agentic",
        "Typography",
        "Data Viz",
    ];

    #[test]
    fn loads_real_studio_vault_agents_minds_and_unified_catalog() {
        let real_vault = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault");
        if !real_vault.is_dir() {
            return;
        }

        let vault = StudioVault::new(&real_vault);

        // 1. All 23 AI Team specialists load with non-empty cross-referenced links.
        let agents = vault.load_all_agent_links();
        assert_eq!(agents.len(), 23);
        for agent in &agents {
            assert_ne!(agent.agent_id, "");
            assert_ne!(agent.agent_name, "");
            assert_ne!(agent.role_folder, "");
            let total_links = agent.linked_skills.len()
                + agent.linked_brains.len()
                + agent.linked_workflows.len()
                + agent.peer_reviewers.len();
            assert_ne!(
                total_links, 0,
                "agent {} must have at least one link",
                agent.agent_id
            );
        }

        // 2. All 38 Design Craft minds load cleanly with dash-free specialties.
        let minds = vault.load_design_minds();
        assert_eq!(minds.len(), 38);
        for mind in &minds {
            assert_ne!(mind.name, "");
            assert_ne!(mind.slug, "");
            assert_ne!(mind.specialty, "");
            assert_ne!(mind.dossier_markdown, "");
            assert!(!mind.specialty.contains('\u{2013}'));
            assert!(!mind.specialty.contains('\u{2014}'));
        }

        // 3. Unified repo catalog merges Design Craft + governance entries cleanly.
        let catalog = vault.load_unified_repo_catalog();
        assert_ne!(catalog.len(), 0);
        assert!(catalog.iter().any(|e| e.name == "FFrames"));
        assert!(catalog.iter().any(|e| e.name == "Motion"));
        assert!(catalog.iter().any(|e| e.name == "Three.js"));
        for entry in &catalog {
            assert_ne!(entry.id, "");
            assert_ne!(entry.name, "");
            assert_ne!(
                entry.short_description, "",
                "empty description for {}",
                entry.name
            );
            assert!(!entry.short_description.contains('\u{2013}'));
            assert!(!entry.short_description.contains('\u{2014}'));
            assert!(
                entry.repo_url.starts_with("https://"),
                "invalid repo_url {} for {}",
                entry.repo_url,
                entry.name
            );
            assert!(
                ALLOWED_CATEGORIES.contains(&entry.category.as_str()),
                "unexpected category {} for {}",
                entry.category,
                entry.name
            );
            assert_ne!(entry.license, "", "empty license for {}", entry.name);
        }
    }

    #[test]
    fn merges_synthetic_catalog_deduplicates_and_canonicalizes_urls() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dc = tmp.path().join("Design Craft");
        let cards = dc.join("cards");
        let gov = tmp.path().join("wiki/governance");
        std::fs::create_dir_all(&cards).expect("mkdir cards");
        std::fs::create_dir_all(&gov).expect("mkdir gov");

        std::fs::write(
            dc.join("INDEX.md"),
            concat!(
                "# Design Brain agent index\n\n",
                "## Motion and Animation (cards/motion-and-animation.md)\n",
                "- Motion | motiondivision/motion | MIT | -\n",
                "- Lenis | darkroomengineering/lenis | MIT | -\n",
                "- Standalone Lib | acme/standalone | Apache-2.0 | -\n",
            ),
        )
        .expect("write index");

        std::fs::write(
            cards.join("motion-and-animation.md"),
            concat!(
                "# Motion and Animation\n\n",
                "## core\n",
                "- **Motion** (motiondivision/motion): Declarative React and JS spring animation engine \u{2014} built for crisp UI motion. Why: Great ergonomics. [MIT, active, 36000 stars]\n",
                "- **Lenis** (darkroomengineering/lenis): Lightweight smooth-scrolling library \u{2014} keeps native scrollbars intact. Why: Editorial feel. [MIT, active, 17000 stars]\n",
                "\n## watch\n",
                "- **OldLib** (old/lib): Dormant library. [MIT, dormant]\n",
            ),
        )
        .expect("write card");

        std::fs::write(
            gov.join("video-repo-catalog.md"),
            concat!(
                "# Unified Video Production Repo Catalog\n\n",
                "## Master Repository Matrix\n\n",
                "| Repository | License | Integration Mode | Zero-Key Local Support | Approved Paid Providers Policy | When to Use | Guardrails |\n",
                "|---|---|---|---|---|---|---|\n",
                "| **FFrames** (`dmtrKovalenko/fframes`, `src-04`) | MIT | Native Rust workspace engine (`vh-codefilm`) | Yes | None | Kinetic typography and alpha overlays | Sandbox |\n",
                "| **OpenMontage** (`OpenMontageInc/OpenMontage`, `src-20`) | AGPL-3.0 | **External BYO Only** | Yes | External | Reference inspiration | Never copy |\n",
                "| **Motion** (`motiondivision/motion`, `src-99`) | MIT | Motion lane | Yes | None | Duplicated URL test | Sandbox |\n",
            ),
        )
        .expect("write gov");

        let catalog = load_unified_repo_catalog(tmp.path());
        // Motion is deduplicated across INDEX.md, cards/*.md, and video-repo-catalog.md.
        let motion_entries: Vec<&DesignCraftRepoEntry> = catalog
            .iter()
            .filter(|e| e.repo_url == "https://github.com/motiondivision/motion")
            .collect();
        assert_eq!(motion_entries.len(), 1);

        let fframes = catalog
            .iter()
            .find(|e| e.name == "FFrames")
            .expect("FFrames entry");
        assert_eq!(fframes.repo_url, "https://github.com/dmtrKovalenko/fframes");
        assert_eq!(fframes.category, "Video Engines");
        assert_eq!(fframes.license, "MIT");
        assert!(!fframes.short_description.contains('`'));

        let open_montage = catalog
            .iter()
            .find(|e| e.name == "OpenMontage")
            .expect("OpenMontage entry");
        assert_eq!(open_montage.license, "AGPL-3.0 (BYO External)");

        let lenis = catalog
            .iter()
            .find(|e| e.name == "Lenis")
            .expect("Lenis entry");
        assert_eq!(
            lenis.repo_url,
            "https://github.com/darkroomengineering/lenis"
        );
        assert!(
            lenis
                .short_description
                .contains("Lightweight smooth-scrolling library")
        );
        assert!(!lenis.short_description.contains('\u{2014}'));

        let standalone = catalog
            .iter()
            .find(|e| e.name == "Standalone Lib")
            .expect("Standalone entry");
        assert_eq!(standalone.repo_url, "https://github.com/acme/standalone");
        assert_eq!(standalone.category, "Motion");
        assert_ne!(standalone.short_description, "");

        // Watch tier items are excluded.
        assert!(!catalog.iter().any(|e| e.name == "OldLib"));
    }

    #[test]
    fn parses_synthetic_agent_links_and_merges_body_references() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let agents_dir = tmp.path().join("AI Team/Agents");
        let motion_dir = agents_dir.join("Motion Designer");
        std::fs::create_dir_all(&motion_dir).expect("mkdir motion");

        std::fs::write(
            agents_dir.join("agent-index.md"),
            concat!(
                "| ID | Specialist | Role | Area | Reviewers |\n",
                "|---|---|---|---|---|\n",
                "| `motion` | **Dash** | [[AI Team/Agents/Motion Designer/AGENT\\|Motion Designer]] | `motion` | lens, verifier |\n",
            ),
        )
        .expect("write index");

        std::fs::write(
            motion_dir.join("AGENT.md"),
            concat!(
                "---\n",
                "id: \"motion\"\n",
                "name: \"Dash\"\n",
                "skills:\n",
                "  - \"Skills/paper-collage/SKILL.md\"\n",
                "brains:\n",
                "  - \"wiki/craft/style-teardown.md\"\n",
                "workflows:\n",
                "  - \"WF-25-huashu-art-motion-film\"\n",
                "reviewers:\n",
                "  - \"lens\"\n",
                "---\n\n",
                "Use [[Skills/reanimate-motion-clone/SKILL.md]] with [[wiki/hot.md]] and `Design Craft/INDEX.md`.\n",
                "Run WF-21-fframes-motion-promo before handoff.\n",
                "- Reviewers for your output: lens, rights.\n",
            ),
        )
        .expect("write agent");

        let links = load_all_agent_links(tmp.path());
        assert_eq!(links.len(), 1);
        let dash = &links[0];
        assert_eq!(dash.agent_id, "motion");
        assert_eq!(dash.agent_name, "Dash");
        assert_eq!(dash.role_folder, "Motion Designer");
        assert_eq!(
            dash.linked_skills,
            vec![
                "Skills/paper-collage/SKILL.md",
                "Skills/reanimate-motion-clone/SKILL.md",
            ]
        );
        assert_eq!(
            dash.linked_brains,
            vec![
                "Design Craft/INDEX.md",
                "wiki/craft/style-teardown.md",
                "wiki/hot.md",
            ]
        );
        assert_eq!(
            dash.linked_workflows,
            vec!["WF-21-fframes-motion-promo", "WF-25-huashu-art-motion-film",]
        );
        assert_eq!(dash.peer_reviewers, vec!["lens", "rights", "verifier"]);
    }

    #[test]
    fn scans_huashu_motion_music_catalog_and_refuses_symlinks() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let engine = tmp.path().join("huashu-motion");
        let music = engine.join("music");
        std::fs::create_dir_all(&music).expect("mkdir music");

        std::fs::write(music.join("warm-luminance.mp3"), b"ID3fakemp3").expect("mp3");
        std::fs::write(music.join("calm-tech.wav"), b"RIFFfakewav").expect("wav");

        let outside = tmp.path().join("outside.mp3");
        std::fs::write(&outside, b"ID3outside").expect("outside");

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, music.join("linked.mp3")).expect("symlink track");
        }

        std::fs::write(
            music.join("catalog.json"),
            r#"{
                "version": 1,
                "license": "LICENSE.md",
                "tracks": [
                    {
                        "id": "warm-luminance",
                        "name": "Warm Luminance",
                        "mood": ["warm", "lyrical"],
                        "bpm": 121,
                        "duration": 219.5,
                        "file": "warm-luminance.mp3",
                        "license": "LICENSE.md"
                    },
                    {
                        "id": "calm-tech",
                        "title": "Calm Tech",
                        "mood": "calm, precise",
                        "bpm": 100,
                        "tags": ["explainer"],
                        "path": "calm-tech.wav"
                    },
                    {
                        "id": "symlink-escape",
                        "name": "Symlink Escape",
                        "file": "linked.mp3"
                    },
                    {
                        "id": "traversal-escape",
                        "name": "Traversal Escape",
                        "file": "../../outside.mp3"
                    },
                    {
                        "id": "missing-remote",
                        "name": "Not Downloaded Yet",
                        "file": "not-on-disk.mp3"
                    }
                ]
            }"#,
        )
        .expect("write catalog");

        let tracks = scan_huashu_motion_music_tracks(&engine);
        assert_eq!(tracks.len(), 2);

        let calm = tracks
            .iter()
            .find(|t| t.id == "huashu-motion:calm-tech")
            .expect("calm track");
        assert_eq!(calm.source_kind, "huashu-motion");
        assert_eq!(calm.group, "music");
        assert_eq!(calm.title, "Calm Tech");
        assert!(calm.abs_path.ends_with("music/calm-tech.wav"));
        assert!(calm.tags.contains(&"explainer".to_owned()));
        assert!(calm.tags.contains(&"100bpm".to_owned()));
        assert!(calm.license_url.starts_with("https://"));

        let warm = tracks
            .iter()
            .find(|t| t.id == "huashu-motion:warm-luminance")
            .expect("warm track");
        assert_eq!(warm.title, "Warm Luminance");
        assert!(warm.tags.contains(&"lyrical".to_owned()));
        assert!(!warm.description.contains('\u{2013}'));
        assert!(!warm.description.contains('\u{2014}'));

        // Symlinked catalog.json must be refused entirely.
        #[cfg(unix)]
        {
            let sym_engine = tmp.path().join("sym-engine");
            let sym_music = sym_engine.join("music");
            std::fs::create_dir_all(&sym_music).expect("mkdir sym music");
            std::os::unix::fs::symlink(music.join("catalog.json"), sym_music.join("catalog.json"))
                .expect("symlink catalog");
            assert_eq!(scan_huashu_motion_music_tracks(&sym_engine).len(), 0);
        }
    }

    #[test]
    fn canonicalize_repo_url_enforces_strict_https_validation() {
        let rejected = [
            "https://github.com@evil.com/repo",
            "https://localhost?x=a.b",
            "https://..",
            "https://.a",
            "https://...",
            "https://github.com/a/b\0",
            "https://github.com/a/b\n",
            "https://github.com/a b",
            "https://github.com/a\\b",
            "https://github.com/\"quoted\"",
            "https://github.com/'single'",
            "https://github.com/<tag>",
            "https://127.0.0.1/repo",
            "https://[::1]/repo",
            "https://internal.local/repo",
            "https://github.com:8443/org/repo",
            "javascript:alert(1)",
            "http://github.com/a/b",
            "21st.dev/../etc/passwd",
        ];
        for bad in rejected {
            assert_eq!(
                canonicalize_repo_url(bad),
                None,
                "expected rejection for {bad:?}"
            );
        }

        assert_eq!(
            canonicalize_repo_url("motiondivision/motion"),
            Some("https://github.com/motiondivision/motion".to_owned())
        );
        assert_eq!(
            canonicalize_repo_url("https://github.com/dmtrKovalenko/fframes"),
            Some("https://github.com/dmtrKovalenko/fframes".to_owned())
        );
        assert_eq!(
            canonicalize_repo_url("21st.dev/community/video"),
            Some("https://21st.dev/community/video".to_owned())
        );

        assert!(is_valid_https_url("https://mixkit.co/license/"));
        assert!(!is_valid_https_url("https://github.com@evil.com/license"));
        assert!(!is_valid_https_url("javascript:alert(1)"));
        assert_eq!(
            resolve_huashu_license_url(Some("https://localhost?x=a.b"), HUASHU_MUSIC_LICENSE_URL),
            HUASHU_MUSIC_LICENSE_URL
        );
    }

    #[test]
    fn refuses_symlinked_vault_root_across_loaders() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_root = tmp.path().join("real-vault");
        let agent_dir = real_root.join("AI Team/Agents/Motion Designer");
        let dc_dir = real_root.join("Design Craft");
        let minds_dir = dc_dir.join("minds");
        std::fs::create_dir_all(&agent_dir).expect("mkdir agent");
        std::fs::create_dir_all(&minds_dir).expect("mkdir minds");

        std::fs::write(
            agent_dir.join("AGENT.md"),
            "---\nid: \"motion\"\nname: \"Dash\"\nskills:\n  - \"Skills/demo/SKILL.md\"\n---\n# Dash\n",
        )
        .expect("write agent");
        std::fs::write(
            dc_dir.join("INDEX.md"),
            "# Index\n\n## Motion\n- Motion | motiondivision/motion | MIT | -\n",
        )
        .expect("write index");
        std::fs::write(
            minds_dir.join("dieter-rams.md"),
            "---\ntitle: \"Dieter Rams\"\nspecialty: \"Industrial minimalism\"\n---\n# Dieter Rams\n",
        )
        .expect("write mind");

        assert_eq!(load_all_agent_links(&real_root).len(), 1);
        assert_eq!(load_unified_repo_catalog(&real_root).len(), 1);
        assert_eq!(load_design_minds(&real_root).len(), 1);

        #[cfg(unix)]
        {
            let link_root = tmp.path().join("symlink-vault");
            std::os::unix::fs::symlink(&real_root, &link_root).expect("symlink vault root");
            assert_eq!(load_all_agent_links(&link_root).len(), 0);
            assert_eq!(load_unified_repo_catalog(&link_root).len(), 0);
            assert_eq!(load_design_minds(&link_root).len(), 0);
            assert_eq!(StudioVault::new(&link_root).scan_sound_library().len(), 0);
        }
    }

    #[test]
    fn huashu_music_deduplicates_ids_bounds_metrics_and_sanitizes_stems() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let engine = tmp.path().join("huashu-motion");
        let music = engine.join("music");
        let sub_a = music.join("pack-a");
        let sub_b = music.join("pack-b");
        std::fs::create_dir_all(&sub_a).expect("mkdir sub-a");
        std::fs::create_dir_all(&sub_b).expect("mkdir sub-b");

        std::fs::write(sub_a.join("night\u{2014}drive.mp3"), b"ID3a").expect("mp3 a");
        std::fs::write(sub_b.join("night\u{2014}drive.mp3"), b"ID3b").expect("mp3 b");

        std::fs::write(
            music.join("catalog.json"),
            r#"{
                "license": "https://github.com@evil.com/license",
                "tracks": [
                    {
                        "file": "pack-a/night\u2014drive.mp3",
                        "bpm": 999999.0,
                        "duration": 999999.0
                    },
                    {
                        "file": "pack-b/night\u2014drive.mp3",
                        "bpm": -5.0,
                        "duration": 0.0
                    }
                ]
            }"#,
        )
        .expect("write catalog");

        let tracks = scan_huashu_motion_music_tracks(&engine);
        assert_eq!(tracks.len(), 2);

        let ids: BTreeSet<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert!(ids.contains("huashu-motion:night-drive"));
        assert!(ids.contains("huashu-motion:night-drive-2"));

        for track in &tracks {
            assert_ne!(track.title, "");
            assert!(!track.title.contains('\u{2014}'));
            assert!(!track.title.contains('\u{2013}'));
            assert_eq!(track.license_url, HUASHU_MUSIC_LICENSE_URL);
            assert!(!track.tags.iter().any(|tag| tag.ends_with("bpm")));
            assert!(!track.description.contains("BPM"));
        }
    }

    #[test]
    fn scan_sound_library_blocks_mixkit_traversal_symlinks_and_bad_license() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault_root = tmp.path().join("vault");
        let sounds_dir = vault_root.join("Audio Library/mixkit/sounds");
        std::fs::create_dir_all(&sounds_dir).expect("mkdir sounds");

        std::fs::write(sounds_dir.join("safe-click.wav"), b"RIFFsafewav").expect("safe wav");
        std::fs::write(sounds_dir.join("not-audio.txt"), b"plain text").expect("txt");

        let outside = tmp.path().join("outside-secret.wav");
        std::fs::write(&outside, b"RIFFoutside").expect("outside wav");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, sounds_dir.join("linked.wav"))
                .expect("symlink sound");
        }

        std::fs::write(
            vault_root.join("Audio Library/mixkit/library-manifest.json"),
            r#"{
                "version": 1,
                "licenseUrl": "javascript:alert(1)",
                "items": [
                    {
                        "id": "mixkit:safe",
                        "title": "Safe Click",
                        "description": "Valid local sound.",
                        "filename": "safe-click.wav",
                        "tags": ["ui"]
                    },
                    {
                        "id": "mixkit:traversal",
                        "title": "Traversal",
                        "filename": "../../../../etc/passwd",
                        "tags": ["ui"]
                    },
                    {
                        "id": "mixkit:absolute",
                        "title": "Absolute",
                        "filename": "/etc/passwd",
                        "tags": ["ui"]
                    },
                    {
                        "id": "mixkit:symlink",
                        "title": "Symlink",
                        "filename": "linked.wav",
                        "tags": ["ui"]
                    },
                    {
                        "id": "mixkit:non-audio",
                        "title": "Non Audio",
                        "filename": "not-audio.txt",
                        "tags": ["ui"]
                    }
                ]
            }"#,
        )
        .expect("write manifest");

        let vault = StudioVault::new(&vault_root);
        let items = vault.scan_sound_library();
        let mixkit_items: Vec<&SoundLibraryItem> = items
            .iter()
            .filter(|item| item.source_kind == "mixkit")
            .collect();

        assert_eq!(mixkit_items.len(), 1);
        assert_eq!(mixkit_items[0].id, "mixkit:safe");
        assert_eq!(mixkit_items[0].license_url, "https://mixkit.co/license/");
        assert!(mixkit_items[0].abs_path.ends_with("sounds/safe-click.wav"));
    }

    #[test]
    fn real_studio_vault_catalog_hydrates_all_18_video_repos_categories_and_descriptions() {
        let real_vault = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault");
        if !real_vault.is_dir() {
            return;
        }

        let catalog = StudioVault::new(&real_vault).load_unified_repo_catalog();
        assert_ne!(catalog.len(), 0);

        let mut category_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for cat in ALLOWED_CATEGORIES {
            category_counts.insert(cat, 0);
        }
        for entry in &catalog {
            *category_counts.entry(entry.category.as_str()).or_insert(0) += 1;
        }

        let video_count = category_counts.get("Video Engines").copied().unwrap_or(0);
        let audio_count = category_counts.get("Audio & Voice").copied().unwrap_or(0);
        assert!(
            video_count >= 11,
            "expected Video Engines >= 11, got {video_count} (counts: {category_counts:?})"
        );
        assert!(
            audio_count >= 2,
            "expected Audio & Voice >= 2, got {audio_count} (counts: {category_counts:?})"
        );
        for cat in ALLOWED_CATEGORIES {
            let count = category_counts.get(cat).copied().unwrap_or(0);
            assert!(
                count > 0,
                "category {cat} should be non-empty (counts: {category_counts:?})"
            );
        }

        // All 18 entries from wiki/governance/video-repo-catalog.md must be present.
        let expected_video_catalog_names = [
            "FFrames",
            "Remotion",
            "21st.dev",
            "Huashu Art Motion",
            "rea-video",
            "NiazMorshed2007/reanimate",
            "reanimate/reanimate",
            "Sous Chef",
            "OpenMontage",
            "HyperFrames",
            "Earshot",
            "IWE",
            "awesome-gpui",
            "Subtitle Edit",
            "YouTube Pro",
            "Laya",
            "huashu-motion",
            "nuwa-skill",
        ];
        for expected_name in expected_video_catalog_names {
            assert!(
                catalog.iter().any(|entry| entry.name == expected_name),
                "missing video-repo-catalog entry: {expected_name}"
            );
        }

        // Verify distinct descriptions across all 11 core 3D repos.
        let core_3d_names = [
            "Three.js",
            "React Three Fiber",
            "Babylon.js",
            "p5.js",
            "PlayCanvas SuperSplat",
            "drei",
            "Paper Shaders",
            "Spark (SparkJS)",
            "TresJS",
            "Threlte",
            "glTF-Transform",
        ];
        let mut core_3d_descs: BTreeSet<&str> = BTreeSet::new();
        for name in core_3d_names {
            let entry = catalog
                .iter()
                .find(|e| e.name == name)
                .unwrap_or_else(|| panic!("missing core 3D repo {name}"));
            assert_eq!(entry.category, "3D & Shaders");
            assert!(
                !entry
                    .short_description
                    .contains("Curated 3D WebGL and Shaders repository"),
                "boilerplate description leaked for {name}: {}",
                entry.short_description
            );
            assert!(
                core_3d_descs.insert(entry.short_description.as_str()),
                "duplicate 3D description for {name}: {}",
                entry.short_description
            );
        }

        // No identical description may repeat across more than 2 cards in the entire catalog.
        let mut desc_freq: BTreeMap<&str, usize> = BTreeMap::new();
        let mut seen_ids: BTreeSet<&str> = BTreeSet::new();
        let mut seen_urls: BTreeSet<String> = BTreeSet::new();
        for entry in &catalog {
            assert!(
                seen_ids.insert(entry.id.as_str()),
                "duplicate entry id {}",
                entry.id
            );
            let norm_url = entry.repo_url.trim_end_matches('/').to_ascii_lowercase();
            assert!(
                seen_urls.insert(norm_url.clone()),
                "duplicate repo_url {} for {}",
                norm_url,
                entry.name
            );
            *desc_freq
                .entry(entry.short_description.as_str())
                .or_insert(0) += 1;

            for field in [
                entry.name.as_str(),
                entry.short_description.as_str(),
                entry.category.as_str(),
                entry.license.as_str(),
            ] {
                let lower = field.to_ascii_lowercase();
                assert!(
                    !lower.contains("license-unconfirmed"),
                    "raw license-unconfirmed token in {} ({field})",
                    entry.name
                );
                assert!(
                    !field.contains("NOASSERTION"),
                    "raw NOASSERTION token in {} ({field})",
                    entry.name
                );
                assert!(
                    !field.contains('\u{2013}') && !field.contains('\u{2014}'),
                    "em/en dash found in {} ({field})",
                    entry.name
                );
            }
            assert!(
                !entry.short_description.contains("/var/home/")
                    && !entry.short_description.contains("~/.local/"),
                "local filesystem path leaked in description for {}: {}",
                entry.name,
                entry.short_description
            );
        }

        for (desc, count) in &desc_freq {
            assert!(
                *count <= 2,
                "description repeated {count} times across catalog: {desc}"
            );
        }

        // Verify specific license preservation and unverified normalization on real vault items.
        let three = catalog
            .iter()
            .find(|e| e.name == "Three.js")
            .expect("Three.js");
        assert_eq!(three.license, "MIT");
        let babylon = catalog
            .iter()
            .find(|e| e.name == "Babylon.js")
            .expect("Babylon.js");
        assert_eq!(babylon.license, "Apache-2.0");
        let uikit = catalog
            .iter()
            .find(|e| e.name == "pmndrs/uikit")
            .expect("pmndrs/uikit");
        assert_eq!(uikit.license, UNVERIFIED_LICENSE);
        let earshot = catalog
            .iter()
            .find(|e| e.name == "Earshot")
            .expect("Earshot");
        assert_eq!(earshot.category, "Audio & Voice");
        assert_eq!(earshot.license, "MIT");
        let subtitle_edit = catalog
            .iter()
            .find(|e| e.name == "Subtitle Edit")
            .expect("Subtitle Edit");
        assert_eq!(subtitle_edit.category, "Audio & Voice");
        let remotion = catalog
            .iter()
            .find(|e| e.name == "Remotion")
            .expect("Remotion");
        assert_eq!(remotion.category, "Video Engines");
        assert_eq!(remotion.license, "Remotion Company License");
        let huashu_art = catalog
            .iter()
            .find(|e| e.name == "Huashu Art Motion")
            .expect("Huashu Art Motion");
        assert_eq!(huashu_art.category, "Video Engines");
        let hyperframes = catalog
            .iter()
            .find(|e| e.name == "HyperFrames")
            .expect("HyperFrames");
        assert_eq!(hyperframes.category, "Video Engines");
        assert_eq!(hyperframes.license, UNVERIFIED_LICENSE);
        assert!(hyperframes.repo_url.starts_with("https://"));

        if let Some(huashu_design) = catalog.iter().find(|e| e.name == "huashu-design") {
            assert_eq!(huashu_design.category, "Components");
            assert_eq!(
                huashu_design.license,
                "MIT + PolyForm Shield (stickers excluded)"
            );
            assert_eq!(
                huashu_design.repo_url,
                "https://github.com/alchaincyf/huashu-design"
            );
        }
        if let Some(darwin_skill) = catalog.iter().find(|e| e.name == "darwin-skill") {
            assert_eq!(darwin_skill.category, "Agentic");
            assert_eq!(darwin_skill.license, "MIT");
            assert_eq!(
                darwin_skill.repo_url,
                "https://github.com/alchaincyf/darwin-skill"
            );
        }

        eprintln!(
            "studio-vault unified catalog total={} counts={:?}",
            catalog.len(),
            category_counts
        );
    }

    #[test]
    fn index_only_fallback_descriptions_and_license_normalization_never_repeat_boilerplate() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dc = tmp.path().join("Design Craft");
        std::fs::create_dir_all(&dc).expect("mkdir Design Craft");

        std::fs::write(
            dc.join("INDEX.md"),
            concat!(
                "# Design Brain agent index\n\n",
                "## 3D WebGL and Shaders (cards/3d-webgl-and-shaders.md)\n",
                "- Three.js | mrdoob/three.js | MIT | -\n",
                "- React Three Fiber | pmndrs/react-three-fiber | MIT | -\n",
                "- Babylon.js | BabylonJS/Babylon.js | Apache-2.0 | -\n",
                "- p5.js | processing/p5.js | LGPL-2.1 | -\n",
                "- PlayCanvas SuperSplat | playcanvas/supersplat | MIT | -\n",
                "- drei | pmndrs/drei | MIT | -\n",
                "- Paper Shaders | paper-design/shaders | Apache-2.0 | -\n",
                "- Spark (SparkJS) | sparkjsdev/spark | MIT | -\n",
                "- TresJS | Tresjs/tres | MIT | -\n",
                "- Threlte | threlte/threlte | MIT | -\n",
                "- glTF-Transform | donmccurdy/glTF-Transform | MIT | -\n",
                "- Mystery Shader Kit | acme/mystery-shader | NOASSERTION | license-unconfirmed\n",
                "- Custom WebGPU Lab | acme/webgpu-lab | (license-unconfirmed) | -\n",
                "- Unverified Demo | https://example.org/demo | unverified | -\n",
            ),
        )
        .expect("write INDEX.md");

        let catalog = load_unified_repo_catalog(tmp.path());
        assert_eq!(catalog.len(), 14);

        let mut seen_descs: BTreeSet<&str> = BTreeSet::new();
        for entry in &catalog {
            assert!(
                seen_descs.insert(entry.short_description.as_str()),
                "duplicate fallback description for {}: {}",
                entry.name,
                entry.short_description
            );
            assert!(
                !entry
                    .license
                    .to_ascii_lowercase()
                    .contains("license-unconfirmed")
            );
            assert!(!entry.short_description.contains('\u{2013}'));
            assert!(!entry.short_description.contains('\u{2014}'));
        }

        let mystery = catalog
            .iter()
            .find(|e| e.name == "Mystery Shader Kit")
            .expect("Mystery Shader Kit");
        assert_eq!(mystery.license, UNVERIFIED_LICENSE);
        let custom = catalog
            .iter()
            .find(|e| e.name == "Custom WebGPU Lab")
            .expect("Custom WebGPU Lab");
        assert_eq!(custom.license, UNVERIFIED_LICENSE);
        let unverified = catalog
            .iter()
            .find(|e| e.name == "Unverified Demo")
            .expect("Unverified Demo");
        assert_eq!(unverified.license, UNVERIFIED_LICENSE);
        let babylon = catalog
            .iter()
            .find(|e| e.name == "Babylon.js")
            .expect("Babylon.js");
        assert_eq!(babylon.license, "Apache-2.0");
    }

    #[test]
    fn video_repo_catalog_handles_url_less_evaluation_rows_and_sanitizes_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let gov = tmp.path().join("wiki/governance");
        std::fs::create_dir_all(&gov).expect("mkdir gov");

        std::fs::write(
            gov.join("video-repo-catalog.md"),
            concat!(
                "# Unified Video Production Repo Catalog\n\n",
                "## Master Repository Matrix\n\n",
                "| Repository | License | Integration Mode | Zero-Key Local Support | Approved Paid Providers Policy | When to Use | Guardrails |\n",
                "|---|---|---|---|---|---|---|\n",
                "| **HyperFrames** (Experimental programmatic frame renderer) | External evaluation entry (verify upstream licence file prior to any bundling) | External / evaluation-only sandbox candidate | Yes | None | Evaluating deterministic frame rendering \u{2014} local sandbox | Verify SPDX |\n",
                "| **Earshot** (`Leonxlnx/earshot`, `src-22`) | MIT (`1.0.0`) | Local CPU procedural SFX engine (`~/.local/share/clipnic/venvs/earshot`) | Yes | None | Procedural foley stings \u{2013} zero attribution | Pin commit |\n",
                "| **Subtitle Edit** (`SubtitleEdit/subtitleedit`, `src-25`) | Mixed: MIT core / GPL-3.0 plugins | Optional external Flatpak companion | Yes | None | Heavy external subtitle editing and native CPS QC | Never bundle |\n",
            ),
        )
        .expect("write video-repo-catalog.md");

        let catalog = load_unified_repo_catalog(tmp.path());
        assert_eq!(catalog.len(), 3);

        let hyper = catalog
            .iter()
            .find(|e| e.name == "HyperFrames")
            .expect("HyperFrames");
        assert_eq!(hyper.category, "Video Engines");
        assert_eq!(hyper.license, UNVERIFIED_LICENSE);
        assert!(hyper.repo_url.starts_with("https://"));
        assert!(!hyper.short_description.contains('\u{2014}'));

        let earshot = catalog
            .iter()
            .find(|e| e.name == "Earshot")
            .expect("Earshot");
        assert_eq!(earshot.category, "Audio & Voice");
        assert_eq!(earshot.license, "MIT");
        assert!(!earshot.short_description.contains("~/.local/"));
        assert!(!earshot.short_description.contains('\u{2013}'));

        let sub = catalog
            .iter()
            .find(|e| e.name == "Subtitle Edit")
            .expect("Subtitle Edit");
        assert_eq!(sub.category, "Audio & Voice");
        assert_eq!(sub.license, "Mixed (MIT / GPL-3.0)");
    }

    #[test]
    fn merges_and_deduplicates_huashu_design_and_darwin_skill_from_synthetic_vault() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dc = tmp.path().join("Design Craft");
        let cards = dc.join("cards");
        let gov = tmp.path().join("wiki/governance");
        std::fs::create_dir_all(&cards).expect("mkdir cards");
        std::fs::create_dir_all(&gov).expect("mkdir gov");

        std::fs::write(
            gov.join("video-repo-catalog.md"),
            concat!(
                "# Unified Video Production Repo Catalog\n\n",
                "## Master Repository Matrix\n\n",
                "| Repository | License | Integration Mode | Zero-Key Local Support | Approved Paid Providers Policy | When to Use | Guardrails |\n",
                "|---|---|---|---|---|---|---|\n",
                "| **huashu-design** (`alchaincyf/huashu-design`, `src-30`) | MIT + PolyForm Shield 1.0.0 (XHS stickers excluded) | Local HTML visual design engine (`~/.local/share/clipnic/engines/huashu-design`) | Yes | None | HTML prototypes, UI mockups, editable PPTX/PDF decks, infographics, and App Store shots | Exclude PolyForm stickers |\n",
                "| **darwin-skill** (`alchaincyf/darwin-skill`, `src-31`) | MIT (`v3.0.3`) | Local skill audit and evolution harness (`~/.local/share/clipnic/engines/darwin-skill`) | Yes | None | SKILL.md static audit, blind judge benchmarking, and holdout skill evolution | Enforce 5 approval gates |\n",
            ),
        )
        .expect("write video-repo-catalog.md");

        std::fs::write(
            cards.join("ui-prototypes.md"),
            concat!(
                "# UI Components and Prototypes\n\n",
                "## core\n",
                "- **huashu-design** (alchaincyf/huashu-design): HTML-native prototypes, UI mockups, and editable PPTX decks with 100 style specimens. [MIT + PolyForm Shield (stickers excluded), active]\n",
            ),
        )
        .expect("write card");

        std::fs::write(
            dc.join("INDEX.md"),
            concat!(
                "# Design Brain agent index\n\n",
                "## Components (cards/ui-prototypes.md)\n",
                "- huashu-design | alchaincyf/huashu-design | MIT | -\n\n",
                "## Agentic Skills (cards/agentic.md)\n",
                "- darwin-skill | alchaincyf/darwin-skill | MIT | -\n",
            ),
        )
        .expect("write INDEX.md");

        let catalog = load_unified_repo_catalog(tmp.path());
        assert_eq!(catalog.len(), 2);

        let hd: Vec<&DesignCraftRepoEntry> = catalog
            .iter()
            .filter(|e| e.repo_url == "https://github.com/alchaincyf/huashu-design")
            .collect();
        assert_eq!(
            hd.len(),
            1,
            "huashu-design must be deduplicated across all 3 sources"
        );
        assert_eq!(hd[0].id, "huashu-design");
        assert_eq!(hd[0].category, "Components");
        assert_eq!(hd[0].license, "MIT + PolyForm Shield (stickers excluded)");
        assert!(ALLOWED_CATEGORIES.contains(&hd[0].category.as_str()));
        assert_ne!(hd[0].short_description, "");
        assert!(!hd[0].short_description.contains("~/.local/"));
        assert!(!hd[0].short_description.contains('\u{2013}'));
        assert!(!hd[0].short_description.contains('\u{2014}'));

        let ds: Vec<&DesignCraftRepoEntry> = catalog
            .iter()
            .filter(|e| e.repo_url == "https://github.com/alchaincyf/darwin-skill")
            .collect();
        assert_eq!(
            ds.len(),
            1,
            "darwin-skill must be deduplicated across catalog and INDEX"
        );
        assert_eq!(ds[0].id, "darwin-skill");
        assert_eq!(ds[0].category, "Agentic");
        assert_eq!(ds[0].license, "MIT");
        assert!(ALLOWED_CATEGORIES.contains(&ds[0].category.as_str()));
        assert_ne!(ds[0].short_description, "");
        assert!(!ds[0].short_description.contains("~/.local/"));

        // Verify INDEX-only hydration uses distinct curated descriptions.
        let index_only = tempfile::tempdir().expect("tempdir index only");
        let dc_only = index_only.path().join("Design Craft");
        std::fs::create_dir_all(&dc_only).expect("mkdir dc_only");
        std::fs::write(
            dc_only.join("INDEX.md"),
            concat!(
                "# Design Brain agent index\n\n",
                "## Components\n",
                "- huashu-design | alchaincyf/huashu-design | MIT + PolyForm Shield | -\n\n",
                "## Agentic\n",
                "- darwin-skill | alchaincyf/darwin-skill | MIT | -\n",
            ),
        )
        .expect("write index only");

        let hydrated = load_unified_repo_catalog(index_only.path());
        assert_eq!(hydrated.len(), 2);
        let hd_only = hydrated
            .iter()
            .find(|e| e.id == "huashu-design")
            .expect("hydrated huashu-design");
        assert_eq!(hd_only.category, "Components");
        assert_eq!(hd_only.license, "MIT + PolyForm Shield (stickers excluded)");
        assert!(hd_only.short_description.contains("100 style specimens"));

        let darwin_hydrated = hydrated
            .iter()
            .find(|e| e.id == "darwin-skill")
            .expect("hydrated darwin-skill");
        assert_eq!(darwin_hydrated.category, "Agentic");
        assert_eq!(darwin_hydrated.license, "MIT");
        assert!(darwin_hydrated.short_description.contains("SKILL.md"));
    }
}
