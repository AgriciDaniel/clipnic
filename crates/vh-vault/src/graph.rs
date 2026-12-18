//! Deterministic bidirectional knowledge graph, wikilink rewriter, and
//! force-directed canvas layout for Clipnic's `studio-vault/`.
//!
//! Ported from Home v1.0's `content::{graph, links, graph_layout}` architecture
//! and adapted for `studio-vault/` agents, skills, workflows, wiki notes,
//! projects, and conversation mirrors.

use crate::VaultError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{PI, TAU};
use std::fmt::Write as _;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Cell width and height in world pixels for `SpatialGrid` hit-testing.
pub const SPATIAL_GRID_CELL_PX: f32 = 48.0;

const MAX_MARKDOWN_BYTES: u64 = 2 * 1024 * 1024;
const MAX_WALK_DEPTH: usize = 16;
const MAX_PROJECT_WALK_DEPTH: usize = 6;

const FR_ITERATIONS: usize = 200;
const MAX_FR_TOTAL_NODES: usize = 350;
const MAX_FR_HUBS: usize = 250;
const WORLD_HALF_X: f32 = 620.0;
const WORLD_HALF_Y: f32 = 355.0;
const NORM_HALF_X: f32 = 600.0;
const NORM_HALF_Y: f32 = 345.0;
const LEAF_CLAMP_X: f32 = 615.0;
const LEAF_CLAMP_Y: f32 = 355.0;
const GOLDEN_ANGLE: f32 = 2.399_963_1;
const MIN_DIST_EPS: f32 = 1e-3;

/// Category of a node inside `studio-vault/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HubNodeKind {
    Agent,
    Skill,
    Workflow,
    Wiki,
    Project,
    Conversation,
}

impl HubNodeKind {
    /// Returns the canonical kebab-case string identifier for this node kind.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Skill => "skill",
            Self::Workflow => "workflow",
            Self::Wiki => "wiki",
            Self::Project => "project",
            Self::Conversation => "conversation",
        }
    }

    /// Returns the deterministic layout sector index (`0..6`) for this node kind.
    pub fn sector_index(&self) -> usize {
        match self {
            Self::Agent => 0,
            Self::Skill => 1,
            Self::Workflow => 2,
            Self::Wiki => 3,
            Self::Project => 4,
            Self::Conversation => 5,
        }
    }

    fn is_hub(self) -> bool {
        matches!(self, Self::Agent | Self::Workflow | Self::Project)
    }

    fn base_radius(self) -> f32 {
        match self {
            Self::Agent => 16.0,
            Self::Project => 15.0,
            Self::Workflow => 13.0,
            Self::Skill => 11.0,
            Self::Wiki | Self::Conversation => 10.0,
        }
    }
}

/// Source and precedence of a directed edge in `LinkGraph`.
///
/// Lower numeric precedence wins when deduplicating `(source, target)`:
/// `Declared (0) < Routing (1) < Parent (2) < InText (3)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdgeKind {
    /// Frontmatter `skills`, `brains`, `workflows`, `reviewers`, or `peer_reviewers`.
    Declared,
    /// Owner or specialist routing references (`owner`, `owner_agent`, `lead_agent`, `agents`).
    Routing,
    /// Folder or mini-brain hierarchy (`parent_id`).
    Parent,
    /// Body Markdown `[[wikilinks]]` outside fenced and inline code.
    InText,
}

impl EdgeKind {
    /// Lower numeric priority wins during edge deduplication.
    pub fn precedence(self) -> u8 {
        match self {
            Self::Declared => 0,
            Self::Routing => 1,
            Self::Parent => 2,
            Self::InText => 3,
        }
    }

    fn is_operational(self) -> bool {
        matches!(self, Self::Declared | Self::Routing)
    }
}

/// Indexed vault document node inside `LinkGraph`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub kind: HubNodeKind,
    pub title: String,
    pub rel_path: String,
    pub tags: Vec<String>,
    pub parent_id: Option<String>,
    pub description: Option<String>,
}

/// Deduplicated directed edge between two canonical `GraphNode` IDs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub kind: EdgeKind,
}

/// Symbol table resolving canonical node IDs, relative paths, unique file
/// stems, lowercase titles, and explicit aliases to canonical `GraphNode` IDs.
#[derive(Debug, Clone, Default)]
pub struct LinkSymbolTable {
    by_id: BTreeMap<String, String>,
    by_rel_path: BTreeMap<String, String>,
    by_alias: BTreeMap<String, Option<String>>,
    by_stem: BTreeMap<String, Option<String>>,
    by_title: BTreeMap<String, Option<String>>,
    by_skill_slug: BTreeMap<String, String>,
    labels: BTreeMap<String, String>,
}

impl LinkSymbolTable {
    /// Registers a canonical node ID, display title, and vault-relative path.
    pub fn register(&mut self, node_id: &str, title: &str, rel_path: &str) {
        let canonical = node_id.to_owned();
        self.labels.insert(canonical.clone(), title.to_owned());
        self.by_id
            .insert(canonical.to_ascii_lowercase(), canonical.clone());

        let norm_rel = normalize_target_key(rel_path);
        if !norm_rel.is_empty() {
            self.by_rel_path.insert(norm_rel.clone(), canonical.clone());

            // Also register folder form for `.../AGENT.md`, `.../SKILL.md`, `.../PROJECT.md`.
            if let Some((parent, tail)) = norm_rel.rsplit_once('/')
                && matches!(tail, "agent" | "skill" | "project")
                && !parent.is_empty()
            {
                self.by_rel_path
                    .entry(parent.to_owned())
                    .or_insert_with(|| canonical.clone());
                if let Some(folder_stem) = parent.rsplit('/').next() {
                    insert_unique_slot(&mut self.by_stem, folder_stem, &canonical);
                }
            } else if let Some(stem) = norm_rel.rsplit('/').next()
                && !matches!(stem, "index" | "readme" | "overview")
            {
                insert_unique_slot(&mut self.by_stem, stem, &canonical);
            }
        }

        if let Some((_, suffix)) = canonical.split_once(':') {
            let norm_suffix = normalize_target_key(suffix);
            if !norm_suffix.is_empty() {
                insert_unique_slot(&mut self.by_alias, &norm_suffix, &canonical);
            }
        }

        if let Some(skill_slug) = canonical.strip_prefix("skill:") {
            self.by_skill_slug
                .insert(skill_slug.to_ascii_lowercase(), canonical.clone());
        }

        let norm_title = normalize_target_key(title);
        if !norm_title.is_empty() {
            insert_unique_slot(&mut self.by_title, &norm_title, &canonical);
        }
    }

    /// Registers an additional path or short-name alias pointing to `node_id`.
    pub fn register_alias(&mut self, alias: &str, node_id: &str) {
        let norm = normalize_target_key(alias);
        if norm.is_empty() {
            return;
        }
        if norm.contains('/') {
            self.by_rel_path
                .entry(norm)
                .or_insert_with(|| node_id.to_owned());
        } else {
            insert_unique_slot(&mut self.by_alias, &norm, node_id);
        }
    }

    /// Resolves a raw wikilink target, relative path, alias, or canonical ID.
    pub fn resolve(&self, raw_target: &str) -> Option<&str> {
        let stripped = unwrap_target_token(raw_target);
        if stripped.is_empty() {
            return None;
        }

        if let Some(skill_id) = self.resolve_relative_skill_path(stripped) {
            return Some(skill_id);
        }

        let cleaned = normalize_target_key(stripped);
        if cleaned.is_empty() {
            return None;
        }

        if let Some(id) = self.by_id.get(&cleaned) {
            return Some(id.as_str());
        }
        if let Some(id) = self.by_rel_path.get(&cleaned) {
            return Some(id.as_str());
        }
        if let Some(Some(id)) = self.by_alias.get(&cleaned) {
            return Some(id.as_str());
        }
        if let Some(Some(id)) = self.by_stem.get(&cleaned) {
            return Some(id.as_str());
        }
        if let Some(Some(id)) = self.by_title.get(&cleaned) {
            return Some(id.as_str());
        }

        // Basename fallback when target contains directory segments.
        if let Some((parent, tail)) = cleaned.rsplit_once('/') {
            let candidate = if matches!(tail, "agent" | "skill" | "project") {
                parent.rsplit('/').next().unwrap_or(tail)
            } else {
                tail
            };
            if let Some(Some(id)) = self.by_alias.get(candidate) {
                return Some(id.as_str());
            }
            if let Some(Some(id)) = self.by_stem.get(candidate) {
                return Some(id.as_str());
            }
            if let Some(Some(id)) = self.by_title.get(candidate) {
                return Some(id.as_str());
            }
        }

        None
    }

    /// Returns the human-readable display label registered for `node_id`.
    pub fn display_label(&self, node_id: &str) -> Option<&str> {
        if let Some(label) = self.labels.get(node_id) {
            return Some(label.as_str());
        }
        let canonical = self.by_id.get(&node_id.trim().to_ascii_lowercase())?;
        self.labels.get(canonical).map(String::as_str)
    }

    fn resolve_relative_skill_path(&self, raw: &str) -> Option<&str> {
        let normalized = raw.trim().replace('\\', "/");
        if !normalized.starts_with("../") {
            return None;
        }
        let lower = normalized.to_ascii_lowercase();
        let prefix = lower.strip_suffix("/skill.md")?;
        let slug = prefix.rsplit('/').next()?;
        self.by_skill_slug.get(slug).map(String::as_str)
    }
}

fn insert_unique_slot(map: &mut BTreeMap<String, Option<String>>, key: &str, canonical_id: &str) {
    map.entry(key.to_owned())
        .and_modify(|slot| {
            if slot.as_deref() != Some(canonical_id) {
                *slot = None;
            }
        })
        .or_insert_with(|| Some(canonical_id.to_owned()));
}

/// Converts a Markdown heading fragment into a clean lowercase ASCII slug.
pub fn slugify_heading(heading: &str) -> String {
    let mut out = String::with_capacity(heading.len());
    let mut prev_hyphen = false;
    for ch in heading.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_hyphen = false;
        } else if (ch.is_whitespace() || matches!(ch, '-' | '_' | '/' | ':'))
            && !out.is_empty()
            && !prev_hyphen
        {
            out.push('-');
            prev_hyphen = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Direction filter for `LinkGraph::graph_neighbors`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NeighborDirection {
    In,
    Out,
    Both,
}

/// Single 1-hop or 2-hop neighbor returned by `LinkGraph::graph_neighbors`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNeighborItem {
    pub id: String,
    pub title: String,
    pub kind: HubNodeKind,
    pub rel_path: String,
    pub edge_kind: EdgeKind,
    pub hop: usize,
    pub via: Option<String>,
    pub pagerank: f64,
}

/// Deterministic 1-hop and 2-hop neighborhood summary for a vault node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNeighborsResult {
    pub node_id: String,
    pub title: String,
    pub rel_path: String,
    pub depth: usize,
    pub direction: NeighborDirection,
    pub backlinks: Vec<GraphNeighborItem>,
    pub outlinks: Vec<GraphNeighborItem>,
    pub two_hop_bridges: Vec<GraphNeighborItem>,
}

/// Masks protected Markdown regions in `text` while preserving exact byte
/// offsets and all `\r`/`\n` line breaks.
///
/// Replaces non-newline bytes inside fenced code blocks (`` ``` `` and `~~~`),
/// 4-space indented code blocks (outside open paragraphs), inline backtick
/// code spans, `$` and `$$` math spans, HTML `<!-- -->` comments, Obsidian
/// `%% %%` comments, and escaped `\[` / `\!` characters with ASCII space `' '`.
pub fn mask_protected_regions(text: &str) -> String {
    mask_protected_regions_from(text, 0)
}

pub(crate) fn mask_protected_regions_from(text: &str, frontmatter_end: usize) -> String {
    let len = text.len();
    if len == 0 {
        return String::new();
    }

    let mut out = text.as_bytes().to_vec();
    let bytes = text.as_bytes();

    let fm_end = clamp_char_boundary(text, frontmatter_end);
    blank_range(&mut out, 0, fm_end);

    let destinations = collect_wikilink_spans(text);
    let runs_by_length = collect_backtick_runs(text);

    let mut index = fm_end;
    let mut lists: Vec<(usize, usize)> = Vec::new();
    let mut baseline: usize = 0;
    let mut quote_depth: usize = 0;
    let mut in_paragraph = false;
    let mut code_limit: usize = 0;

    while index < len {
        let at_line_start = index == 0 || bytes[index - 1] == b'\n';
        if at_line_start {
            let first = bytes[index];
            let starts_block_candidate = is_block_start_byte(first)
                || text[index..]
                    .chars()
                    .next()
                    .is_some_and(char::is_whitespace);

            if starts_block_candidate {
                let end = find_line_end_inclusive(text, index);
                let line = trim_line_ending(&text[index..end]);
                let expanded = expand_tabs_4(line);
                let (depth, column) = quote_prefix(&expanded, None);
                let prev_quote_depth = quote_depth;
                let prev_lists = lists.clone();
                let prev_in_paragraph = in_paragraph;

                if depth != quote_depth {
                    lists.clear();
                    in_paragraph = in_paragraph && depth < quote_depth;
                    quote_depth = depth;
                }

                let body = &expanded[column..];
                let trimmed_left = body.trim_start_matches(' ');
                let indent = body.len() - trimmed_left.len();

                if body.trim().is_empty() {
                    in_paragraph = false;
                } else {
                    while let Some(&(_, marker_end)) = lists.last() {
                        if indent < marker_end {
                            lists.pop();
                        } else {
                            break;
                        }
                    }
                    baseline = lists.last().map_or(0, |&(_, marker_end)| marker_end);

                    let marker_end = if indent < baseline + 4 {
                        match_list_marker(body, indent)
                    } else {
                        None
                    };
                    if let Some(m_end) = marker_end {
                        lists.push((indent, m_end));
                        baseline = m_end;
                    }

                    let fence_start = marker_end.unwrap_or(indent);
                    let content = &body[fence_start..];

                    if indent < baseline + 4
                        && let Some((marker_ch, minimum)) = parse_fence_opener(content)
                    {
                        let mut fence_end = end;
                        while fence_end < len {
                            let next_end = find_line_end_inclusive(text, fence_end);
                            let closing_raw = trim_line_ending(&text[fence_end..next_end]);
                            let closing_expanded = expand_tabs_4(closing_raw);
                            let (closing_depth, closing_col) =
                                quote_prefix(&closing_expanded, Some(quote_depth));
                            if closing_depth < quote_depth {
                                break;
                            }
                            let closing_body = &closing_expanded[closing_col..];
                            let closing_trimmed = closing_body.trim_start_matches(' ');
                            let closing_indent = closing_body.len() - closing_trimmed.len();
                            if !closing_body.trim().is_empty() && closing_indent < baseline {
                                break;
                            }
                            fence_end = next_end;
                            if is_fence_closer(closing_body, baseline, marker_ch, minimum) {
                                break;
                            }
                        }
                        blank_range(&mut out, index, fence_end);
                        in_paragraph = false;
                        index = fence_end;
                        continue;
                    }

                    if marker_end.is_none() && indent >= baseline + 4 && !in_paragraph {
                        blank_range(&mut out, index, end);
                        index = end;
                        continue;
                    }

                    let stripped = content.trim_start_matches(' ');
                    in_paragraph = !((marker_end.is_some() && stripped.is_empty())
                        || is_atx_start(stripped)
                        || is_thematic_or_underline(stripped));
                    if in_paragraph
                        && marker_end.is_none()
                        && prev_in_paragraph
                        && depth < prev_quote_depth
                    {
                        quote_depth = prev_quote_depth;
                        lists = prev_lists;
                    }
                }
            } else {
                if !(quote_depth > 0 && in_paragraph) {
                    lists.clear();
                    baseline = 0;
                    quote_depth = 0;
                }
                in_paragraph = true;
            }
        }

        if let Some(&dest_end) = destinations.get(&index) {
            index = dest_end;
            continue;
        }

        if bytes[index] == b'\\' && index + 1 < len {
            if matches!(bytes[index + 1], b'[' | b'!') {
                blank_range(&mut out, index + 1, index + 2);
                index += 2;
            } else {
                let next_len = text[index + 1..].chars().next().map_or(1, char::len_utf8);
                index += 1 + next_len;
            }
            continue;
        }

        if text[index..].starts_with("<!--") {
            let end = text[index + 4..]
                .find("-->")
                .map_or(len, |rel| index + 4 + rel + 3);
            blank_range(&mut out, index, end);
            index = end;
            continue;
        }

        if text[index..].starts_with("%%") {
            let end = text[index + 2..]
                .find("%%")
                .map_or(len, |rel| index + 2 + rel + 2);
            blank_range(&mut out, index, end);
            index = end;
            continue;
        }

        if bytes[index] == b'`' {
            let mut run_end = index + 1;
            while run_end < len && bytes[run_end] == b'`' {
                run_end += 1;
            }
            let tick_len = run_end - index;
            if index >= code_limit {
                code_limit = inline_code_limit(text, index, baseline);
            }
            if let Some(starts) = runs_by_length.get(&tick_len) {
                let pos = starts.partition_point(|&start| start < run_end);
                if pos < starts.len() && starts[pos] < code_limit {
                    let close_end = starts[pos] + tick_len;
                    blank_range(&mut out, index, close_end);
                    index = close_end;
                    continue;
                }
            }
            index = run_end;
            continue;
        }

        if bytes[index] == b'$' {
            let is_display = text[index..].starts_with("$$");
            let delim = if is_display { "$$" } else { "$" };
            let search = index + delim.len();
            let limit = if is_display {
                len
            } else {
                text[search..].find('\n').map_or(len, |rel| search + rel)
            };

            let valid_open = is_display
                || (search < limit
                    && !text[search..]
                        .chars()
                        .next()
                        .is_some_and(char::is_whitespace));

            if valid_open && let Some(closing) = find_math_closer(text, search, limit, is_display) {
                let end = closing + delim.len();
                blank_range(&mut out, index, end);
                index = end;
                continue;
            }
            index += 1;
            continue;
        }

        let ch_len = text[index..].chars().next().map_or(1, char::len_utf8);
        index += ch_len;
    }

    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// Rewrites Obsidian `[[wikilinks]]` inside `markdown` into clickable
/// `[label](clipnic://<node_id>)` or `[label](clipnic://<node_id>#<slug>)` links.
///
/// Skips fenced code blocks (`` ``` `` and `~~~`), 4-space indented code
/// blocks, inline backtick code spans, `$` and `$$` math spans, HTML
/// `<!-- -->` comments, Obsidian `%% %%` comments, and escaped `\[[`,
/// supports GFM table escaped `\|` aliases, and renders unresolved wikilinks
/// as clean plain text without injecting raw HTML or broken links.
pub fn rewrite_wikilinks(markdown: &str, symbol_table: &LinkSymbolTable) -> String {
    let masked = mask_protected_regions(markdown);
    let bytes = masked.as_bytes();
    let mut out = String::with_capacity(markdown.len());
    let mut last_emit = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let is_embed =
            i + 2 < bytes.len() && bytes[i] == b'!' && bytes[i + 1] == b'[' && bytes[i + 2] == b'[';
        let is_wiki = i + 1 < bytes.len() && bytes[i] == b'[' && bytes[i + 1] == b'[';

        if is_embed || is_wiki {
            let prefix_len = if is_embed { 3 } else { 2 };
            if let Some(close_rel) = masked[i + prefix_len..].find("]]") {
                let inner_start = i + prefix_len;
                let inner_end = inner_start + close_rel;
                let masked_inner = &masked[inner_start..inner_end];
                if !masked_inner.contains("[[")
                    && !masked_inner.contains('\n')
                    && !masked_inner.contains('\r')
                {
                    out.push_str(&markdown[last_emit..i]);
                    let orig_inner = &markdown[inner_start..inner_end];
                    emit_rewritten_wikilink(orig_inner, is_embed, symbol_table, &mut out);
                    i = inner_end + 2;
                    last_emit = i;
                    continue;
                }
            }
        }

        let ch_len = masked[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }

    out.push_str(&markdown[last_emit..]);
    out
}

/// Extracts all raw `[[wikilink]]` target paths from `markdown`, skipping
/// fenced code blocks (`` ``` `` and `~~~`), 4-space indented code blocks,
/// inline backtick code spans, `$` and `$$` math spans, HTML `<!-- -->`
/// comments, Obsidian `%% %%` comments, and escaped `\[[`.
pub fn extract_wikilink_targets(markdown: &str) -> Vec<String> {
    let masked = mask_protected_regions(markdown);
    let bytes = masked.as_bytes();
    let mut targets = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let is_embed =
            i + 2 < bytes.len() && bytes[i] == b'!' && bytes[i + 1] == b'[' && bytes[i + 2] == b'[';
        let is_wiki = i + 1 < bytes.len() && bytes[i] == b'[' && bytes[i + 1] == b'[';

        if is_embed || is_wiki {
            let prefix_len = if is_embed { 3 } else { 2 };
            if let Some(close_rel) = masked[i + prefix_len..].find("]]") {
                let inner_start = i + prefix_len;
                let inner_end = inner_start + close_rel;
                let masked_inner = &masked[inner_start..inner_end];
                if !masked_inner.contains("[[")
                    && !masked_inner.contains('\n')
                    && !masked_inner.contains('\r')
                {
                    let (path_part, _, _) = split_wikilink_inner(&markdown[inner_start..inner_end]);
                    if !path_part.is_empty() {
                        targets.push(path_part.to_owned());
                    }
                    i = inner_end + 2;
                    continue;
                }
            }
        }

        let ch_len = masked[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }

    targets
}

/// Strips leading YAML frontmatter, a leading duplicate `# <title>` heading
/// matching `title` (case-insensitive, trimmed), and an optional duplicate
/// opening paragraph matching `description`, preserving the rest of the body.
pub fn strip_duplicate_h1_and_description(
    markdown: &str,
    title: &str,
    description: Option<&str>,
) -> String {
    let (_, body) = split_frontmatter(markdown);
    let mut rest = skip_leading_blank_lines(body);
    let mut can_strip_desc = true;

    let norm_title = collapse_spaces(title);
    if !norm_title.is_empty()
        && let Some((first_line, after_first)) = split_first_line(rest)
        && let Some(h1_raw) = first_line.trim().strip_prefix("# ")
    {
        let h1_clean = strip_trailing_atx_hashes(h1_raw);
        if collapse_spaces(h1_clean).eq_ignore_ascii_case(&norm_title) {
            rest = skip_leading_blank_lines(after_first);
        } else {
            can_strip_desc = false;
        }
    }

    let norm_desc = description.map_or_else(String::new, collapse_spaces);
    if can_strip_desc
        && !norm_desc.is_empty()
        && let Some((para_text, after_para)) = take_opening_paragraph(rest)
        && collapse_spaces(&para_text).eq_ignore_ascii_case(&norm_desc)
    {
        rest = skip_leading_blank_lines(after_para);
    }

    rest.to_owned()
}

/// Prebuilt bidirectional link graph and secondary lookup indices for
/// `studio-vault/`.
#[derive(Debug, Clone, Default)]
pub struct LinkGraph {
    pub nodes: BTreeMap<String, GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub forward: BTreeMap<String, Vec<GraphEdge>>,
    pub reverse: BTreeMap<String, Vec<GraphEdge>>,
    pub by_kind: BTreeMap<HubNodeKind, Vec<String>>,
    pub by_tag: BTreeMap<String, Vec<String>>,
    pub symbols: LinkSymbolTable,
}

struct PendingNode {
    node: GraphNode,
    aliases: Vec<String>,
    declared_raw: Vec<String>,
    routing_raw: Vec<String>,
    explicit_parent: Option<String>,
    project_parent_hint: Option<String>,
    in_text_raw: Vec<String>,
}

impl LinkGraph {
    /// Safely indexes `vault_root` into a deterministic `LinkGraph`.
    ///
    /// Never follows symlinked directories or files (including a symlinked
    /// `vault_root`), caps individual Markdown reads at 2 MiB, deduplicates
    /// edges by `(source, target)` keeping the lowest `EdgeKind::precedence()`,
    /// and drops self-edges and unknown targets.
    pub fn build(vault_root: &Path) -> Result<Self, VaultError> {
        let meta = std::fs::symlink_metadata(vault_root)?;
        if meta.file_type().is_symlink() {
            return Err(VaultError::Core(vh_core::CoreError::PathConfined(
                vault_root.to_path_buf(),
            )));
        }
        if !meta.file_type().is_dir() {
            return Ok(Self::default());
        }

        let mut pending: Vec<PendingNode> = Vec::new();

        collect_agents(vault_root, &mut pending)?;
        collect_skills(vault_root, &mut pending)?;
        collect_workflows(vault_root, &mut pending)?;
        collect_wiki_tree(vault_root, "wiki", "wiki:", &mut pending)?;
        collect_wiki_tree(
            vault_root,
            "Design Craft",
            "wiki:design-craft/",
            &mut pending,
        )?;
        // These standalone studio notes sit outside the wiki tree and are
        // neither executable workflows nor agent profiles.
        for (dirs, file) in [
            (&[][..], "shipping-rules.md"),
            (&["AI Team", "Agents"][..], "agent-index.md"),
            (&["Workflows"][..], "Catalog.md"),
            (&["references"][..], "claim-ledger.md"),
        ] {
            if let Some(dir) = safe_subdir(vault_root, dirs) {
                collect_wiki_note(
                    &dir.join(file),
                    vault_root,
                    vault_root,
                    "wiki:studio/",
                    &mut pending,
                );
            }
        }
        collect_projects(vault_root, &mut pending)?;
        collect_conversations(vault_root, &mut pending)?;

        Ok(finalize_graph(pending))
    }

    /// Returns incoming backlinks ("Used by") targeting `node_id`.
    pub fn backlinks(&self, node_id: &str) -> &[GraphEdge] {
        self.reverse.get(node_id).map_or(&[], Vec::as_slice)
    }

    /// Returns outgoing edges originating from `node_id`.
    pub fn outgoing(&self, node_id: &str) -> &[GraphEdge] {
        self.forward.get(node_id).map_or(&[], Vec::as_slice)
    }

    /// Returns up to `limit` related nodes ranked deterministically by edge
    /// precedence and shared neighbor overlap.
    pub fn related_nodes(&self, node_id: &str, limit: usize) -> Vec<&GraphNode> {
        if limit == 0 || !self.nodes.contains_key(node_id) {
            return Vec::new();
        }

        let mut one_hop: BTreeSet<&str> = BTreeSet::new();
        let mut best_prec: BTreeMap<&str, u8> = BTreeMap::new();
        let mut scores: BTreeMap<&str, i32> = BTreeMap::new();

        let fwd_targets: BTreeSet<&str> = self
            .outgoing(node_id)
            .iter()
            .map(|e| e.target.as_str())
            .collect();
        let rev_sources: BTreeSet<&str> = self
            .backlinks(node_id)
            .iter()
            .map(|e| e.source.as_str())
            .collect();

        for edge in self.outgoing(node_id) {
            let target = edge.target.as_str();
            if target == node_id {
                continue;
            }
            one_hop.insert(target);
            best_prec
                .entry(target)
                .and_modify(|p| *p = (*p).min(edge.kind.precedence()))
                .or_insert_with(|| edge.kind.precedence());
        }
        for edge in self.backlinks(node_id) {
            let source = edge.source.as_str();
            if source == node_id {
                continue;
            }
            one_hop.insert(source);
            best_prec
                .entry(source)
                .and_modify(|p| *p = (*p).min(edge.kind.precedence()))
                .or_insert_with(|| edge.kind.precedence());
        }

        for (&neighbor, &prec) in &best_prec {
            let base = match prec {
                0 => 40,
                1 => 30,
                2 => 20,
                _ => 10,
            };
            let mutual_bonus =
                i32::from(fwd_targets.contains(neighbor) && rev_sources.contains(neighbor)) * 4;
            scores.insert(neighbor, base + mutual_bonus);
        }

        // Accumulate shared-neighbor overlap for both 1-hop and 2-hop candidates.
        for &mid in &one_hop {
            let mut mid_neighbors: BTreeSet<&str> = BTreeSet::new();
            for edge in self.outgoing(mid) {
                mid_neighbors.insert(edge.target.as_str());
            }
            for edge in self.backlinks(mid) {
                mid_neighbors.insert(edge.source.as_str());
            }
            for cand in mid_neighbors {
                if cand == node_id || cand == mid {
                    continue;
                }
                *scores.entry(cand).or_insert(0) += 5;
            }
        }

        let mut ranked: Vec<(&str, i32, u8)> = scores
            .into_iter()
            .map(|(id, score)| (id, score, best_prec.get(id).copied().unwrap_or(u8::MAX)))
            .collect();

        ranked.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.0.cmp(b.0))
        });

        ranked
            .into_iter()
            .take(limit)
            .filter_map(|(id, _, _)| self.nodes.get(id))
            .collect()
    }

    /// Returns canonical node IDs for `kind` in deterministic sorted order.
    pub fn nodes_of_kind(&self, kind: HubNodeKind) -> &[String] {
        self.by_kind.get(&kind).map_or(&[], Vec::as_slice)
    }

    /// Returns canonical node IDs matching `tag` (trimmed, ASCII-lowercased).
    pub fn nodes_with_tag(&self, tag: &str) -> &[String] {
        let norm = normalize_tag(tag);
        if norm.is_empty() {
            return &[];
        }
        self.by_tag.get(&norm).map_or(&[], Vec::as_slice)
    }

    /// Looks up a single `GraphNode` by canonical ID.
    pub fn node(&self, node_id: &str) -> Option<&GraphNode> {
        self.nodes.get(node_id)
    }

    /// Computes deterministic directed `PageRank` scores over all nodes in
    /// `BTreeMap` order, redistributing dangling-node mass uniformly so scores
    /// sum to approximately `1.0` for any non-empty graph.
    pub fn pagerank(&self, damping: f64, iterations: usize) -> BTreeMap<String, f64> {
        let n = self.nodes.len();
        if n == 0 {
            return BTreeMap::new();
        }

        let d = if damping.is_finite() {
            damping.clamp(0.0, 1.0)
        } else {
            0.85
        };

        let ids: Vec<&str> = self.nodes.keys().map(String::as_str).collect();
        let id_to_idx: BTreeMap<&str, usize> =
            ids.iter().enumerate().map(|(idx, &id)| (id, idx)).collect();

        let mut out_adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (u, &src_id) in ids.iter().enumerate() {
            for edge in self.outgoing(src_id) {
                if let Some(&v) = id_to_idx.get(edge.target.as_str())
                    && v != u
                {
                    out_adj[u].push(v);
                }
            }
        }

        let inv_n = 1.0 / (n as f64);
        let mut rank = vec![inv_n; n];

        for _ in 0..iterations {
            let dangling_sum: f64 = (0..n)
                .filter(|&u| out_adj[u].is_empty())
                .map(|u| rank[u])
                .sum();
            let base = (1.0 - d) * inv_n + d * dangling_sum * inv_n;
            let mut next = vec![base; n];
            for u in 0..n {
                let deg = out_adj[u].len();
                if deg > 0 {
                    let share = d * rank[u] / (deg as f64);
                    for &v in &out_adj[u] {
                        next[v] += share;
                    }
                }
            }
            rank = next;
        }

        ids.into_iter()
            .zip(rank)
            .map(|(id, score)| (id.to_owned(), score))
            .collect()
    }

    /// Computes directed `PageRank` using the standard defaults (`damping = 0.85`,
    /// `iterations = 30`).
    pub fn pagerank_default(&self) -> BTreeMap<String, f64> {
        self.pagerank(0.85, 30)
    }

    /// Resolves `uri_or_id` (`vault://...`, canonical ID, relative path, or
    /// symbol) and returns deterministic 1-hop backlinks, 1-hop outlinks, and
    /// optional 2-hop bridge neighbors (with `depth` clamped to `1..=2`).
    pub fn graph_neighbors(
        &self,
        uri_or_id: &str,
        depth: usize,
        direction: NeighborDirection,
    ) -> Option<GraphNeighborsResult> {
        let resolved_id = if self.nodes.contains_key(uri_or_id) {
            uri_or_id
        } else {
            self.symbols.resolve(uri_or_id)?
        };
        let center = self.nodes.get(resolved_id)?;
        let clamped_depth = depth.clamp(1, 2);
        let pr = self.pagerank_default();

        let make_item = |target_id: &str, edge_kind: EdgeKind, hop: usize, via: Option<String>| {
            let node = self.nodes.get(target_id)?;
            Some(GraphNeighborItem {
                id: node.id.clone(),
                title: node.title.clone(),
                kind: node.kind,
                rel_path: node.rel_path.clone(),
                edge_kind,
                hop,
                via,
                pagerank: pr.get(target_id).copied().unwrap_or(0.0),
            })
        };

        let mut backlinks = Vec::new();
        if matches!(direction, NeighborDirection::In | NeighborDirection::Both) {
            for edge in self.backlinks(resolved_id) {
                if let Some(item) = make_item(&edge.source, edge.kind, 1, None) {
                    backlinks.push(item);
                }
            }
            sort_neighbor_items(&mut backlinks);
        }

        let mut outlinks = Vec::new();
        if matches!(direction, NeighborDirection::Out | NeighborDirection::Both) {
            for edge in self.outgoing(resolved_id) {
                if let Some(item) = make_item(&edge.target, edge.kind, 1, None) {
                    outlinks.push(item);
                }
            }
            sort_neighbor_items(&mut outlinks);
        }

        let mut two_hop_bridges = Vec::new();
        if clamped_depth >= 2 {
            let mut one_hop_ids: BTreeSet<&str> = BTreeSet::new();
            for item in &backlinks {
                one_hop_ids.insert(item.id.as_str());
            }
            for item in &outlinks {
                one_hop_ids.insert(item.id.as_str());
            }

            let mut best_two_hop: BTreeMap<String, (EdgeKind, String)> = BTreeMap::new();
            let mut consider_two_hop = |cand_id: &str, edge_kind: EdgeKind, via_id: &str| {
                if cand_id == resolved_id || one_hop_ids.contains(cand_id) {
                    return;
                }
                if !self.nodes.contains_key(cand_id) {
                    return;
                }
                best_two_hop
                    .entry(cand_id.to_owned())
                    .and_modify(|(existing_kind, existing_via)| {
                        let cmp = edge_kind
                            .precedence()
                            .cmp(&existing_kind.precedence())
                            .then_with(|| via_id.cmp(existing_via.as_str()));
                        if cmp.is_lt() {
                            *existing_kind = edge_kind;
                            via_id.clone_into(existing_via);
                        }
                    })
                    .or_insert_with(|| (edge_kind, via_id.to_owned()));
            };

            for &mid in &one_hop_ids {
                if matches!(direction, NeighborDirection::In | NeighborDirection::Both) {
                    for edge in self.backlinks(mid) {
                        consider_two_hop(&edge.source, edge.kind, mid);
                    }
                }
                if matches!(direction, NeighborDirection::Out | NeighborDirection::Both) {
                    for edge in self.outgoing(mid) {
                        consider_two_hop(&edge.target, edge.kind, mid);
                    }
                }
            }

            for (cand_id, (edge_kind, via_id)) in best_two_hop {
                if let Some(item) = make_item(&cand_id, edge_kind, 2, Some(via_id)) {
                    two_hop_bridges.push(item);
                }
            }
            sort_neighbor_items(&mut two_hop_bridges);
        }

        Some(GraphNeighborsResult {
            node_id: center.id.clone(),
            title: center.title.clone(),
            rel_path: center.rel_path.clone(),
            depth: clamped_depth,
            direction,
            backlinks,
            outlinks,
            two_hop_bridges,
        })
    }
}

fn sort_neighbor_items(items: &mut [GraphNeighborItem]) {
    items.sort_by(|a, b| {
        a.edge_kind
            .precedence()
            .cmp(&b.edge_kind.precedence())
            .then_with(|| b.pagerank.total_cmp(&a.pagerank))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// 2D point in `GraphLayout` world coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct GraphPoint {
    pub x: f32,
    pub y: f32,
}

/// Axis-aligned bounding box in `GraphLayout` world coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct GraphBounds {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl GraphBounds {
    /// Returns a zeroed empty bounding box at the origin.
    pub fn empty() -> Self {
        Self {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 0.0,
            max_y: 0.0,
        }
    }

    /// Computes tight axis-aligned bounds enclosing all finite node positions.
    pub fn from_nodes<'a>(nodes: impl IntoIterator<Item = &'a LayoutNode>) -> Self {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut any = false;

        for node in nodes {
            if !node.x.is_finite() || !node.y.is_finite() {
                continue;
            }
            any = true;
            min_x = min_x.min(node.x);
            min_y = min_y.min(node.y);
            max_x = max_x.max(node.x);
            max_y = max_y.max(node.y);
        }

        if any {
            Self {
                min_x,
                min_y,
                max_x,
                max_y,
            }
        } else {
            Self::empty()
        }
    }

    /// Horizontal span of the bounding box.
    pub fn width(&self) -> f32 {
        (self.max_x - self.min_x).max(0.0)
    }

    /// Vertical span of the bounding box.
    pub fn height(&self) -> f32 {
        (self.max_y - self.min_y).max(0.0)
    }

    /// Geometric midpoint of the bounding box.
    pub fn center(&self) -> GraphPoint {
        GraphPoint {
            x: f32::midpoint(self.min_x, self.max_x),
            y: f32::midpoint(self.min_y, self.max_y),
        }
    }

    /// Returns `true` when all four corners are finite and ordered.
    pub fn is_valid(&self) -> bool {
        self.min_x.is_finite()
            && self.min_y.is_finite()
            && self.max_x.is_finite()
            && self.max_y.is_finite()
            && self.min_x <= self.max_x
            && self.min_y <= self.max_y
    }
}

/// Positioned node inside a deterministic `GraphLayout`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutNode {
    pub id: String,
    pub kind: HubNodeKind,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub degree: usize,
}

/// Uniform 48px spatial hash grid for fast pointer hit-testing over `LayoutNode`s.
#[derive(Debug, Clone, Default)]
pub struct SpatialGrid {
    cell_size: f32,
    max_node_radius: f32,
    min_col: i32,
    max_col: i32,
    min_row: i32,
    max_row: i32,
    cells: BTreeMap<(i32, i32), Vec<usize>>,
}

impl SpatialGrid {
    /// Builds a uniform spatial hash grid over `nodes` with the given cell size.
    pub fn build(nodes: &[LayoutNode], cell_size: f32) -> Self {
        let cs = if cell_size.is_finite() && cell_size > 1.0 {
            cell_size
        } else {
            SPATIAL_GRID_CELL_PX
        };
        let mut cells: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        let mut max_node_radius = 0.0_f32;
        let mut min_col = i32::MAX;
        let mut max_col = i32::MIN;
        let mut min_row = i32::MAX;
        let mut max_row = i32::MIN;

        for (idx, node) in nodes.iter().enumerate() {
            if !node.x.is_finite() || !node.y.is_finite() {
                continue;
            }
            if node.radius.is_finite() && node.radius > max_node_radius {
                max_node_radius = node.radius;
            }
            let col = cell_coord(node.x, cs);
            let row = cell_coord(node.y, cs);
            min_col = min_col.min(col);
            max_col = max_col.max(col);
            min_row = min_row.min(row);
            max_row = max_row.max(row);
            cells.entry((col, row)).or_default().push(idx);
        }

        if cells.is_empty() {
            min_col = 0;
            max_col = 0;
            min_row = 0;
            max_row = 0;
        }

        Self {
            cell_size: cs,
            max_node_radius,
            min_col,
            max_col,
            min_row,
            max_row,
            cells,
        }
    }

    /// Returns the configured cell width/height in world pixels.
    pub fn cell_size(&self) -> f32 {
        self.cell_size
    }

    /// Returns the index of the closest node whose circle (`node.radius + extra_hit_pad`)
    /// contains `(world_x, world_y)`, or `None` when no node is hit.
    pub fn hit_test(
        &self,
        world_x: f32,
        world_y: f32,
        nodes: &[LayoutNode],
        extra_hit_pad: f32,
    ) -> Option<usize> {
        if self.cells.is_empty()
            || nodes.is_empty()
            || !world_x.is_finite()
            || !world_y.is_finite()
            || !extra_hit_pad.is_finite()
        {
            return None;
        }
        let pad = extra_hit_pad.max(0.0);
        let search_r = self.max_node_radius + pad;
        if !search_r.is_finite() || search_r <= 0.0 {
            return None;
        }

        let cs = if self.cell_size.is_finite() && self.cell_size > 1.0 {
            self.cell_size
        } else {
            SPATIAL_GRID_CELL_PX
        };
        let col_start = cell_coord(world_x - search_r, cs).max(self.min_col);
        let col_end = cell_coord(world_x + search_r, cs).min(self.max_col);
        let row_start = cell_coord(world_y - search_r, cs).max(self.min_row);
        let row_end = cell_coord(world_y + search_r, cs).min(self.max_row);
        if col_start > col_end || row_start > row_end {
            return None;
        }

        let col_span = i64::from(col_end) - i64::from(col_start) + 1;
        let row_span = i64::from(row_end) - i64::from(row_start) + 1;
        let max_grid_cells = i64::try_from(nodes.len()).unwrap_or(i64::MAX).min(256);

        let mut best: Option<(usize, f32)> = None;
        if col_span.saturating_mul(row_span) > max_grid_cells {
            for (idx, node) in nodes.iter().enumerate() {
                consider_hit_candidate(idx, node, world_x, world_y, pad, &mut best);
            }
        } else {
            for cx in col_start..=col_end {
                for cy in row_start..=row_end {
                    let Some(bucket) = self.cells.get(&(cx, cy)) else {
                        continue;
                    };
                    for &idx in bucket {
                        let Some(node) = nodes.get(idx) else {
                            continue;
                        };
                        consider_hit_candidate(idx, node, world_x, world_y, pad, &mut best);
                    }
                }
            }
        }

        best.map(|(idx, _)| idx)
    }
}

fn consider_hit_candidate(
    idx: usize,
    node: &LayoutNode,
    world_x: f32,
    world_y: f32,
    pad: f32,
    best: &mut Option<(usize, f32)>,
) {
    if !node.x.is_finite() || !node.y.is_finite() {
        return;
    }
    let hit_r = node.radius + pad;
    if !hit_r.is_finite() || hit_r <= 0.0 {
        return;
    }
    let dx = node.x - world_x;
    let dy = node.y - world_y;
    let dist = dx.hypot(dy);
    if dist.is_finite()
        && dist <= hit_r
        && best.is_none_or(|(best_idx, best_d)| {
            dist < best_d || (dist.to_bits() == best_d.to_bits() && idx < best_idx)
        })
    {
        *best = Some((idx, dist));
    }
}

fn cell_coord(v: f32, cell_size: f32) -> i32 {
    (v / cell_size).floor().clamp(-1_000_000.0, 1_000_000.0) as i32
}

/// Deterministic 200-iteration Fruchterman-Reingold layout and 48px spatial
/// hit-test index for `LinkGraph`.
#[derive(Debug, Clone, Default)]
pub struct GraphLayout {
    pub nodes: Vec<LayoutNode>,
    pub node_index: BTreeMap<String, usize>,
    pub grid: SpatialGrid,
    pub world_bounds: GraphBounds,
    pub backbone_bounds: GraphBounds,
}

impl GraphLayout {
    /// Builds a deterministic force-directed layout and 48px `SpatialGrid`
    /// from a prebuilt `LinkGraph`.
    pub fn build_from_index(graph: &LinkGraph) -> Self {
        let mut ordered: Vec<&GraphNode> = graph.nodes.values().collect();
        ordered.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.id.cmp(&b.id)));

        let n = ordered.len();
        if n == 0 {
            return Self {
                nodes: Vec::new(),
                node_index: BTreeMap::new(),
                grid: SpatialGrid::build(&[], SPATIAL_GRID_CELL_PX),
                world_bounds: GraphBounds::empty(),
                backbone_bounds: GraphBounds::empty(),
            };
        }

        let mut node_index: BTreeMap<String, usize> = BTreeMap::new();
        for (idx, gnode) in ordered.iter().enumerate() {
            node_index.insert(gnode.id.clone(), idx);
        }

        // Deduplicated undirected edge map keeping highest-precedence EdgeKind.
        let mut undirected: BTreeMap<(usize, usize), EdgeKind> = BTreeMap::new();
        for edge in &graph.edges {
            let (Some(&u), Some(&v)) = (node_index.get(&edge.source), node_index.get(&edge.target))
            else {
                continue;
            };
            if u == v {
                continue;
            }
            let key = if u < v { (u, v) } else { (v, u) };
            undirected
                .entry(key)
                .and_modify(|existing| {
                    if edge.kind.precedence() < existing.precedence() {
                        *existing = edge.kind;
                    }
                })
                .or_insert(edge.kind);
        }

        let mut adj: Vec<Vec<(usize, EdgeKind)>> = vec![Vec::new(); n];
        for (&(u, v), &kind) in &undirected {
            adj[u].push((v, kind));
            adj[v].push((u, kind));
        }

        let mut nodes: Vec<LayoutNode> = ordered
            .iter()
            .enumerate()
            .map(|(idx, gnode)| {
                let degree = adj[idx].len();
                let radius =
                    (gnode.kind.base_radius() + (degree as f32).sqrt().min(8.0)).clamp(10.0, 24.0);
                LayoutNode {
                    id: gnode.id.clone(),
                    kind: gnode.kind,
                    x: 0.0,
                    y: 0.0,
                    radius,
                    degree,
                }
            })
            .collect();

        if n == 1 {
            nodes[0].x = 0.0;
            nodes[0].y = 0.0;
        } else if n <= 3 {
            for (i, node) in nodes.iter_mut().enumerate() {
                let angle = TAU * (i as f32) / (n as f32) - PI * 0.5;
                node.x = 120.0 * angle.cos();
                node.y = 120.0 * angle.sin();
            }
        } else {
            run_deterministic_layout(&mut nodes, &adj, &undirected);
        }

        // Final finite coordinate guard.
        for node in &mut nodes {
            if !node.x.is_finite() {
                node.x = 0.0;
            }
            if !node.y.is_finite() {
                node.y = 0.0;
            }
        }

        let world_bounds = GraphBounds::from_nodes(nodes.iter());
        let connected: Vec<&LayoutNode> = nodes.iter().filter(|nd| nd.degree > 0).collect();
        let backbone_bounds = if connected.is_empty() {
            world_bounds
        } else {
            GraphBounds::from_nodes(connected)
        };
        let grid = SpatialGrid::build(&nodes, SPATIAL_GRID_CELL_PX);

        Self {
            nodes,
            node_index,
            grid,
            world_bounds,
            backbone_bounds,
        }
    }

    /// Hit-tests `(world_x, world_y)` via the 48px `SpatialGrid` and returns
    /// the closest hit `LayoutNode`, if any.
    pub fn hit_test(&self, world_x: f32, world_y: f32, extra_hit_pad: f32) -> Option<&LayoutNode> {
        let idx = self
            .grid
            .hit_test(world_x, world_y, &self.nodes, extra_hit_pad)?;
        self.nodes.get(idx)
    }
}

fn run_deterministic_layout(
    nodes: &mut [LayoutNode],
    adj: &[Vec<(usize, EdgeKind)>],
    undirected: &BTreeMap<(usize, usize), EdgeKind>,
) {
    let n = nodes.len();
    seed_by_kind_sectors(nodes);

    if n <= MAX_FR_TOTAL_NODES {
        let all_indices: Vec<usize> = (0..n).collect();
        let is_hub: Vec<bool> = nodes.iter().map(|nd| nd.kind.is_hub()).collect();
        run_fruchterman_reingold(nodes, undirected, &all_indices, &is_hub);
        normalize_wide_canvas(nodes, &all_indices);
        separate_overlapping_nodes(nodes, &all_indices);
        return;
    }

    // Large-vault O(N) fallback: run 200-iter FR on top hubs, then fan leaves.
    let mut ranked: Vec<usize> = (0..n).collect();
    ranked.sort_by(|&a, &b| {
        nodes[b]
            .kind
            .is_hub()
            .cmp(&nodes[a].kind.is_hub())
            .then_with(|| nodes[b].degree.cmp(&nodes[a].degree))
            .then_with(|| a.cmp(&b))
    });
    let hub_count = MAX_FR_HUBS.min(n);
    let mut hubs: Vec<usize> = ranked[..hub_count].to_vec();
    hubs.sort_unstable();
    let mut is_hub = vec![false; n];
    for &h in &hubs {
        is_hub[h] = true;
    }
    let leaves: Vec<usize> = (0..n).filter(|&i| !is_hub[i]).collect();

    run_fruchterman_reingold(nodes, undirected, &hubs, &is_hub);
    normalize_wide_canvas(nodes, &hubs);
    place_leaves_around_hubs(nodes, adj, &leaves, &is_hub);
}

fn seed_by_kind_sectors(nodes: &mut [LayoutNode]) {
    let mut buckets: [Vec<usize>; 6] = Default::default();
    for (idx, node) in nodes.iter().enumerate() {
        buckets[node.kind.sector_index().min(5)].push(idx);
    }

    // Six landscape-ellipse sectors keyed by HubNodeKind::sector_index().
    let sectors: [(f32, f32, f32, f32); 6] = [
        (340.0, 175.0, -PI * 0.72, -PI * 0.28), // Agent (top-center)
        (460.0, 230.0, -PI * 0.22, PI * 0.28),  // Skill (right)
        (420.0, 210.0, PI * 0.85, PI * 1.24),   // Workflow (top-left)
        (480.0, 250.0, PI * 0.34, PI * 0.80),   // Wiki (bottom)
        (260.0, 150.0, PI * 0.55, PI * 0.95),   // Project (inner-left)
        (520.0, 270.0, PI * 0.12, PI * 0.42),   // Conversation (outer bottom-right)
    ];

    for (sector_idx, members) in buckets.iter().enumerate() {
        let (rx, ry, start, end) = sectors[sector_idx];
        let denom = members.len().saturating_sub(1).max(1) as f32;
        for (slot, &idx) in members.iter().enumerate() {
            let t = if members.len() == 1 {
                0.5
            } else {
                (slot as f32) / denom
            };
            let hash = fnv1a_hash64(&nodes[idx].id);
            let jitter_norm = ((hash & 0xFFFF) as f32) / 65535.0 - 0.5;
            let ring_scale = 0.88 + 0.24 * (((hash >> 16) & 0xFF) as f32 / 255.0);
            let angle = start + (end - start) * t + jitter_norm * 0.04;
            nodes[idx].x = rx * ring_scale * angle.cos();
            nodes[idx].y = ry * ring_scale * angle.sin();
        }
    }
}

fn run_fruchterman_reingold(
    nodes: &mut [LayoutNode],
    undirected: &BTreeMap<(usize, usize), EdgeKind>,
    active: &[usize],
    is_hub: &[bool],
) {
    let m = active.len();
    if m <= 1 {
        return;
    }

    let area = (2.0 * WORLD_HALF_X) * (2.0 * WORLD_HALF_Y);
    let k = (area / (m as f32)).sqrt().max(1.0) * 0.72;
    let k_sq = k * k;
    let mut disp = vec![(0.0_f32, 0.0_f32); nodes.len()];
    let mut is_active = vec![false; nodes.len()];
    for &u in active {
        is_active[u] = true;
    }

    let active_edges: Vec<(usize, usize, EdgeKind)> = undirected
        .iter()
        .filter(|&(&(u, v), _)| is_active[u] && is_active[v])
        .map(|(&(u, v), &kind)| (u, v, kind))
        .collect();

    for iter in 0..FR_ITERATIONS {
        let remain = 1.0 - (iter as f32) / (FR_ITERATIONS as f32);
        let temp = 95.0 * remain * remain + 0.6;
        for &u in active {
            disp[u] = (0.0, 0.0);
        }

        // Pairwise repulsion with kind-tiered weights and leaf cutoffs.
        for (i, &u) in active.iter().enumerate() {
            let (ux, uy) = (nodes[u].x, nodes[u].y);
            let u_hub = is_hub[u];
            let u_agent = nodes[u].kind == HubNodeKind::Agent;

            for &v in &active[(i + 1)..] {
                let dx = ux - nodes[v].x;
                let dy = uy - nodes[v].y;
                let d_sq = dx * dx + dy * dy;
                let v_hub = is_hub[v];
                let weight = if u_hub && v_hub {
                    if u_agent && nodes[v].kind == HubNodeKind::Agent {
                        3.4
                    } else {
                        1.9
                    }
                } else if u_hub || v_hub {
                    if d_sq > 260.0 * 260.0 {
                        continue;
                    }
                    1.2
                } else {
                    if d_sq > 190.0 * 190.0 {
                        continue;
                    }
                    0.65
                };

                let (nx, ny) = unit_dir(dx, dy, d_sq, u.wrapping_add(v));
                let d = d_sq.sqrt().max(MIN_DIST_EPS);
                let force = weight * k_sq / d;
                let fx = nx * force;
                let fy = ny * force;
                disp[u].0 += fx;
                disp[u].1 += fy;
                disp[v].0 -= fx;
                disp[v].1 -= fy;
            }
        }

        // Edge attraction scaled by EdgeKind precedence and degree damping.
        for &(u, v, kind) in &active_edges {
            let dx = nodes[u].x - nodes[v].x;
            let dy = nodes[u].y - nodes[v].y;
            let d_sq = dx * dx + dy * dy;
            let d = d_sq.sqrt().max(MIN_DIST_EPS);
            let (nx, ny) = unit_dir(dx, dy, d_sq, u.wrapping_add(v));

            let deg_u = nodes[u].degree.max(1);
            let deg_v = nodes[v].degree.max(1);
            let kind_scale = if kind.is_operational() {
                1.0
            } else if kind == EdgeKind::Parent {
                0.85
            } else {
                0.55
            };
            let mut weight = kind_scale / ((deg_u as f32) * (deg_v as f32)).powf(0.28);
            if deg_u <= 2 || deg_v <= 2 {
                weight *= 1.45;
            }

            let force = weight * (d * d) / k;
            let fx = nx * force;
            let fy = ny * force;
            disp[u].0 -= fx;
            disp[u].1 -= fy;
            disp[v].0 += fx;
            disp[v].1 += fy;
        }

        // Mild anisotropic landscape gravity and finite displacement clamp.
        for &u in active {
            disp[u].0 -= nodes[u].x * 0.016;
            disp[u].1 -= nodes[u].y * 0.055;
            let mag = (disp[u].0 * disp[u].0 + disp[u].1 * disp[u].1)
                .sqrt()
                .max(MIN_DIST_EPS);
            let step = mag.min(temp);
            let next_x = nodes[u].x + (disp[u].0 / mag) * step;
            let next_y = nodes[u].y + (disp[u].1 / mag) * step;
            nodes[u].x = if next_x.is_finite() {
                next_x.clamp(-1400.0, 1400.0)
            } else {
                0.0
            };
            nodes[u].y = if next_y.is_finite() {
                next_y.clamp(-900.0, 900.0)
            } else {
                0.0
            };
        }
    }
}

fn normalize_wide_canvas(nodes: &mut [LayoutNode], active: &[usize]) {
    if active.len() <= 1 {
        if let Some(&only) = active.first() {
            nodes[only].x = 0.0;
            nodes[only].y = 0.0;
        }
        return;
    }

    let bounds = GraphBounds::from_nodes(active.iter().map(|&i| &nodes[i]));
    let center = bounds.center();
    let w = bounds.width().max(1.0);
    let h = bounds.height().max(1.0);
    let natural_aspect = w / h;
    let x_boost = if natural_aspect < 1.45 {
        (1.65 / natural_aspect).clamp(1.0, 1.35)
    } else {
        1.0
    };
    let scale = ((2.0 * NORM_HALF_X) / (w * x_boost)).min((2.0 * NORM_HALF_Y) / h);

    for &i in active {
        let nx = (nodes[i].x - center.x) * x_boost * scale;
        let ny = (nodes[i].y - center.y) * scale;
        nodes[i].x = if nx.is_finite() {
            nx.clamp(-NORM_HALF_X, NORM_HALF_X)
        } else {
            0.0
        };
        nodes[i].y = if ny.is_finite() {
            ny.clamp(-NORM_HALF_Y, NORM_HALF_Y)
        } else {
            0.0
        };
    }
}

fn separate_overlapping_nodes(nodes: &mut [LayoutNode], active: &[usize]) {
    for _ in 0..16 {
        let mut moved = false;
        for (i, &u) in active.iter().enumerate() {
            for &v in &active[(i + 1)..] {
                let min_d = nodes[u].radius + nodes[v].radius + 8.0;
                let dx = nodes[u].x - nodes[v].x;
                let dy = nodes[u].y - nodes[v].y;
                let d_sq = dx * dx + dy * dy;
                if d_sq < min_d * min_d {
                    let d = d_sq.sqrt().max(MIN_DIST_EPS);
                    let push = (min_d - d) * 0.5 + 0.5;
                    let (nx, ny) = unit_dir(dx, dy, d_sq, u.wrapping_add(v));
                    nodes[u].x = (nodes[u].x + nx * push).clamp(-LEAF_CLAMP_X, LEAF_CLAMP_X);
                    nodes[u].y = (nodes[u].y + ny * push).clamp(-LEAF_CLAMP_Y, LEAF_CLAMP_Y);
                    nodes[v].x = (nodes[v].x - nx * push).clamp(-LEAF_CLAMP_X, LEAF_CLAMP_X);
                    nodes[v].y = (nodes[v].y - ny * push).clamp(-LEAF_CLAMP_Y, LEAF_CLAMP_Y);
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
}

fn place_leaves_around_hubs(
    nodes: &mut [LayoutNode],
    adj: &[Vec<(usize, EdgeKind)>],
    leaves: &[usize],
    is_hub: &[bool],
) {
    let mut by_hub: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut isolated = Vec::new();

    for &leaf in leaves {
        let primary = adj[leaf]
            .iter()
            .filter(|&&(nb, _)| is_hub[nb])
            .min_by(|&&(a, ka), &&(b, kb)| {
                ka.precedence()
                    .cmp(&kb.precedence())
                    .then_with(|| nodes[b].degree.cmp(&nodes[a].degree))
                    .then_with(|| a.cmp(&b))
            })
            .map(|&(nb, _)| nb);

        if let Some(hub) = primary {
            by_hub.entry(hub).or_default().push(leaf);
        } else {
            isolated.push(leaf);
        }
    }

    for (hub, group) in &by_hub {
        fan_concentric(
            nodes,
            group,
            (nodes[*hub].x, nodes[*hub].y),
            (46.0, 20.0, 20.0),
            8,
        );
    }
    fan_concentric(nodes, &isolated, (0.0, 0.0), (520.0, 24.0, 22.0), 24);
}

fn fan_concentric(
    nodes: &mut [LayoutNode],
    group: &[usize],
    center: (f32, f32),
    radii: (f32, f32, f32),
    min_cap: usize,
) {
    let (cx, cy) = center;
    let (base_r, ring_step, arc_spacing) = radii;
    let mut cursor = 0usize;
    let mut ring = 0usize;

    while cursor < group.len() {
        let r = base_r + ring_step * (ring as f32);
        let cap = ((TAU * r / arc_spacing).floor() as usize).max(min_cap);
        let end = (cursor + cap).min(group.len());
        let len = (end - cursor).max(1) as f32;
        for (slot, &leaf) in group[cursor..end].iter().enumerate() {
            let angle = TAU * (slot as f32) / len + (ring as f32) * GOLDEN_ANGLE;
            nodes[leaf].x = cx + r * angle.cos();
            nodes[leaf].y = cy + r * angle.sin();
        }
        cursor = end;
        ring += 1;
    }
}

fn unit_dir(dx: f32, dy: f32, d_sq: f32, seed: usize) -> (f32, f32) {
    if d_sq.is_finite() && d_sq >= 1e-6 {
        let d = d_sq.sqrt();
        (dx / d, dy / d)
    } else {
        let angle = (seed as f32) * GOLDEN_ANGLE;
        (angle.cos(), angle.sin())
    }
}

fn fnv1a_hash64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

// ---------------------------------------------------------------------------
// Vault ingestion and frontmatter parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
struct RawFrontmatter {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    project_slug: Option<String>,
    #[serde(default)]
    tags: Option<serde_json::Value>,
    // Declared relations (EdgeKind::Declared = 0)
    #[serde(default)]
    skills: Option<serde_json::Value>,
    #[serde(default)]
    brains: Option<serde_json::Value>,
    #[serde(default)]
    workflows: Option<serde_json::Value>,
    #[serde(default)]
    reviewers: Option<serde_json::Value>,
    #[serde(default)]
    peer_reviewers: Option<serde_json::Value>,
    #[serde(default)]
    collaborators: Option<serde_json::Value>,
    // Routing relations (EdgeKind::Routing = 1)
    #[serde(default)]
    owner: Option<serde_json::Value>,
    #[serde(default)]
    owner_agent: Option<serde_json::Value>,
    #[serde(default)]
    lead_agent: Option<serde_json::Value>,
    #[serde(default)]
    agents: Option<serde_json::Value>,
    #[serde(default)]
    specialists: Option<serde_json::Value>,
}

fn parse_raw_frontmatter(content: &str) -> (RawFrontmatter, &str) {
    let (yaml_opt, body) = split_frontmatter(content);
    let fm = yaml_opt
        .and_then(|yaml| serde_saphyr::from_str::<RawFrontmatter>(yaml).ok())
        .unwrap_or_default();
    (fm, body)
}

fn collect_json_strings(val: Option<&serde_json::Value>, out: &mut Vec<String>) {
    match val {
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_owned());
            }
        }
        Some(serde_json::Value::Array(items)) => {
            for item in items {
                if let Some(s) = item.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_owned());
                    }
                }
            }
        }
        _ => {}
    }
}

fn extract_relations(fm: &RawFrontmatter) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut tags = Vec::new();
    collect_json_strings(fm.tags.as_ref(), &mut tags);
    let mut dedup_tags: BTreeSet<String> = BTreeSet::new();
    for raw_tag in tags {
        let norm = normalize_tag(&raw_tag);
        if !norm.is_empty() {
            dedup_tags.insert(norm);
        }
    }

    let mut declared = Vec::new();
    collect_json_strings(fm.skills.as_ref(), &mut declared);
    collect_json_strings(fm.brains.as_ref(), &mut declared);
    collect_json_strings(fm.workflows.as_ref(), &mut declared);
    collect_json_strings(fm.reviewers.as_ref(), &mut declared);
    collect_json_strings(fm.peer_reviewers.as_ref(), &mut declared);
    collect_json_strings(fm.collaborators.as_ref(), &mut declared);

    let mut routing = Vec::new();
    collect_json_strings(fm.owner.as_ref(), &mut routing);
    collect_json_strings(fm.owner_agent.as_ref(), &mut routing);
    collect_json_strings(fm.lead_agent.as_ref(), &mut routing);
    collect_json_strings(fm.agents.as_ref(), &mut routing);
    collect_json_strings(fm.specialists.as_ref(), &mut routing);

    (dedup_tags.into_iter().collect(), declared, routing)
}

fn resolve_slug(candidates: &[Option<&str>]) -> Option<String> {
    for raw in candidates.iter().flatten() {
        let slug = slugify_id(raw);
        if !slug.is_empty() {
            return Some(slug);
        }
    }
    None
}

fn collect_agents(vault_root: &Path, pending: &mut Vec<PendingNode>) -> Result<(), VaultError> {
    let Some(agents_root) = safe_subdir(vault_root, &["AI Team", "Agents"]) else {
        return Ok(());
    };
    for dir in sorted_dir_entries(&agents_root)? {
        if !is_safe_dir(&dir) {
            continue;
        }
        let agent_md = dir.join("AGENT.md");
        let Some(content) = read_safe_markdown(&agent_md) else {
            continue;
        };
        let dir_name = dir
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let (fm, body) = parse_raw_frontmatter(&content);
        let Some(slug) = resolve_slug(&[fm.id.as_deref(), Some(&dir_name)]) else {
            continue;
        };
        let id = format!("agent:{slug}");
        let title = fm
            .name
            .clone()
            .or_else(|| fm.title.clone())
            .unwrap_or_else(|| dir_name.clone());
        let rel_path = to_vault_rel(vault_root, &agent_md);
        let (tags, declared_raw, routing_raw) = extract_relations(&fm);

        let mut aliases = vec![dir_name];
        if let Some(raw_id) = fm.id {
            aliases.push(raw_id);
        }
        if let Some(role) = fm.role {
            aliases.push(role);
        }

        let explicit_parent = fm.parent_id.or(fm.parent);
        let in_text_raw = extract_wikilink_targets(body);
        pending.push(PendingNode {
            node: GraphNode {
                id,
                kind: HubNodeKind::Agent,
                title,
                rel_path,
                tags,
                parent_id: None,
                description: clean_optional(fm.description),
            },
            aliases,
            declared_raw,
            routing_raw,
            explicit_parent,
            project_parent_hint: None,
            in_text_raw,
        });
    }
    Ok(())
}

fn collect_skills(vault_root: &Path, pending: &mut Vec<PendingNode>) -> Result<(), VaultError> {
    let Some(skills_root) = safe_subdir(vault_root, &["Skills"]) else {
        return Ok(());
    };
    for dir in sorted_dir_entries(&skills_root)? {
        if !is_safe_dir(&dir) {
            continue;
        }
        let skill_md = dir.join("SKILL.md");
        let Some(content) = read_safe_markdown(&skill_md) else {
            continue;
        };
        let dir_name = dir
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let (fm, body) = parse_raw_frontmatter(&content);
        let Some(slug) = resolve_slug(&[fm.name.as_deref(), Some(&dir_name)]) else {
            continue;
        };
        let id = format!("skill:{slug}");
        let title = fm
            .title
            .clone()
            .or_else(|| fm.name.clone())
            .unwrap_or_else(|| dir_name.clone());
        let rel_path = to_vault_rel(vault_root, &skill_md);
        let (tags, declared_raw, routing_raw) = extract_relations(&fm);

        let mut aliases = vec![dir_name];
        if let Some(name) = fm.name {
            aliases.push(name);
        }

        let explicit_parent = fm.parent_id.or(fm.parent);
        let in_text_raw = extract_wikilink_targets(body);
        pending.push(PendingNode {
            node: GraphNode {
                id,
                kind: HubNodeKind::Skill,
                title,
                rel_path,
                tags,
                parent_id: None,
                description: clean_optional(fm.description),
            },
            aliases,
            declared_raw,
            routing_raw,
            explicit_parent,
            project_parent_hint: None,
            in_text_raw,
        });
    }
    Ok(())
}

fn collect_workflows(vault_root: &Path, pending: &mut Vec<PendingNode>) -> Result<(), VaultError> {
    let Some(wf_root) = safe_subdir(vault_root, &["Workflows"]) else {
        return Ok(());
    };
    for path in sorted_dir_entries(&wf_root)? {
        if !is_safe_markdown_file(&path) {
            continue;
        }
        let stem = path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        if stem.is_empty()
            || stem.eq_ignore_ascii_case("catalog")
            || stem.eq_ignore_ascii_case("readme")
        {
            continue;
        }
        let Some(content) = read_safe_markdown(&path) else {
            continue;
        };
        let (fm, body) = parse_raw_frontmatter(&content);
        let Some(slug) = resolve_slug(&[fm.id.as_deref(), Some(&stem)]) else {
            continue;
        };
        let id = format!("workflow:{slug}");
        let title = fm
            .title
            .clone()
            .or_else(|| fm.name.clone())
            .or_else(|| extract_h1_title(body))
            .unwrap_or_else(|| stem.clone());
        let rel_path = to_vault_rel(vault_root, &path);
        let (tags, declared_raw, routing_raw) = extract_relations(&fm);

        let mut aliases = vec![stem];
        if let Some(raw_id) = fm.id {
            aliases.push(raw_id);
        }

        let explicit_parent = fm.parent_id.or(fm.parent);
        let in_text_raw = extract_wikilink_targets(body);
        pending.push(PendingNode {
            node: GraphNode {
                id,
                kind: HubNodeKind::Workflow,
                title,
                rel_path,
                tags,
                parent_id: None,
                description: clean_optional(fm.description),
            },
            aliases,
            declared_raw,
            routing_raw,
            explicit_parent,
            project_parent_hint: None,
            in_text_raw,
        });
    }
    Ok(())
}

fn collect_wiki_tree(
    vault_root: &Path,
    subdir: &str,
    id_prefix: &str,
    pending: &mut Vec<PendingNode>,
) -> Result<(), VaultError> {
    let Some(root) = safe_subdir(vault_root, &[subdir]) else {
        return Ok(());
    };
    collect_wiki_recursive(&root, &root, vault_root, id_prefix, 0, pending)
}

fn collect_wiki_recursive(
    dir: &Path,
    section_root: &Path,
    vault_root: &Path,
    id_prefix: &str,
    depth: usize,
    pending: &mut Vec<PendingNode>,
) -> Result<(), VaultError> {
    if depth > MAX_WALK_DEPTH {
        return Ok(());
    }
    for path in sorted_dir_entries(dir)? {
        let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if is_safe_dir(&path) {
            collect_wiki_recursive(
                &path,
                section_root,
                vault_root,
                id_prefix,
                depth + 1,
                pending,
            )?;
            continue;
        }
        collect_wiki_note(&path, section_root, vault_root, id_prefix, pending);
    }
    Ok(())
}

fn collect_wiki_note(
    path: &Path,
    section_root: &Path,
    vault_root: &Path,
    id_prefix: &str,
    pending: &mut Vec<PendingNode>,
) {
    if !is_safe_markdown_file(path) {
        return;
    }
    let Some(content) = read_safe_markdown(path) else {
        return;
    };
    let rel_under_section = path
        .strip_prefix(section_root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let slug_path = slugify_rel_path(&rel_under_section);
    if slug_path.is_empty() {
        return;
    }
    let id = format!("{id_prefix}{slug_path}");
    let stem = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let (fm, body) = parse_raw_frontmatter(&content);
    let title = fm
        .title
        .clone()
        .or_else(|| fm.name.clone())
        .or_else(|| extract_h1_title(body))
        .unwrap_or_else(|| stem.clone());
    let rel_path = to_vault_rel(vault_root, path);
    let (tags, declared_raw, routing_raw) = extract_relations(&fm);

    let explicit_parent = fm.parent_id.or(fm.parent);
    let in_text_raw = extract_wikilink_targets(body);
    pending.push(PendingNode {
        node: GraphNode {
            id,
            kind: HubNodeKind::Wiki,
            title,
            rel_path,
            tags,
            parent_id: None,
            description: clean_optional(fm.description),
        },
        aliases: Vec::new(),
        declared_raw,
        routing_raw,
        explicit_parent,
        project_parent_hint: None,
        in_text_raw,
    });
}

fn collect_projects(vault_root: &Path, pending: &mut Vec<PendingNode>) -> Result<(), VaultError> {
    let Some(projects_root) = safe_subdir(vault_root, &["Projects"]) else {
        return Ok(());
    };
    collect_projects_recursive(&projects_root, vault_root, 0, pending)
}

fn collect_projects_recursive(
    dir: &Path,
    vault_root: &Path,
    depth: usize,
    pending: &mut Vec<PendingNode>,
) -> Result<(), VaultError> {
    if depth > MAX_PROJECT_WALK_DEPTH {
        return Ok(());
    }
    for path in sorted_dir_entries(dir)? {
        let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if is_safe_dir(&path) {
            if matches!(
                name,
                "inputs"
                    | "work"
                    | "deliverables"
                    | "reviews"
                    | "briefs"
                    | "sandboxes"
                    | "characters"
                    | "keyframes"
                    | "flow"
                    | "ready ones"
                    | "node_modules"
            ) {
                continue;
            }
            collect_projects_recursive(&path, vault_root, depth + 1, pending)?;
            continue;
        }
        if !name.eq_ignore_ascii_case("PROJECT.md") || !is_safe_markdown_file(&path) {
            continue;
        }
        let Some(content) = read_safe_markdown(&path) else {
            continue;
        };
        let parent_dir_name = path
            .parent()
            .and_then(Path::file_name)
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let (fm, body) = parse_raw_frontmatter(&content);
        let Some(slug) =
            resolve_slug(&[fm.slug.as_deref(), fm.id.as_deref(), Some(&parent_dir_name)])
        else {
            continue;
        };
        let id = format!("project:{slug}");
        let title = fm
            .title
            .clone()
            .or_else(|| fm.name.clone())
            .or_else(|| extract_h1_title(body))
            .unwrap_or_else(|| parent_dir_name.clone());
        let rel_path = to_vault_rel(vault_root, &path);
        let (tags, declared_raw, routing_raw) = extract_relations(&fm);

        let mut aliases = vec![parent_dir_name];
        if let Some(raw_slug) = fm.slug {
            aliases.push(raw_slug);
        }

        let explicit_parent = fm.parent_id.or(fm.parent);
        let in_text_raw = extract_wikilink_targets(body);
        pending.push(PendingNode {
            node: GraphNode {
                id,
                kind: HubNodeKind::Project,
                title,
                rel_path,
                tags,
                parent_id: None,
                description: clean_optional(fm.description),
            },
            aliases,
            declared_raw,
            routing_raw,
            explicit_parent,
            project_parent_hint: None,
            in_text_raw,
        });
    }
    Ok(())
}

fn collect_conversations(
    vault_root: &Path,
    pending: &mut Vec<PendingNode>,
) -> Result<(), VaultError> {
    let Some(conv_root) = safe_subdir(vault_root, &["Conversations"]) else {
        return Ok(());
    };
    for path in sorted_dir_entries(&conv_root)? {
        if !is_safe_markdown_file(&path) {
            continue;
        }
        let Some(content) = read_safe_markdown(&path) else {
            continue;
        };
        let stem = path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        if stem.is_empty() {
            continue;
        }
        let (fm, body) = parse_raw_frontmatter(&content);
        let Some(slug) = resolve_slug(&[fm.id.as_deref(), Some(&stem)]) else {
            continue;
        };
        let id = format!("conversation:{slug}");
        let title = fm
            .title
            .clone()
            .or_else(|| fm.name.clone())
            .or_else(|| extract_h1_title(body))
            .unwrap_or_else(|| stem.clone());
        let rel_path = to_vault_rel(vault_root, &path);
        let (tags, declared_raw, routing_raw) = extract_relations(&fm);

        let mut aliases = vec![stem];
        if let Some(raw_id) = fm.id {
            aliases.push(raw_id);
        }

        let explicit_parent = fm.parent_id.or(fm.parent);
        let project_parent_hint = fm
            .project_slug
            .as_deref()
            .map(slugify_id)
            .filter(|slug| !slug.is_empty())
            .map(|slug| format!("project:{slug}"));
        let in_text_raw = extract_wikilink_targets(body);
        pending.push(PendingNode {
            node: GraphNode {
                id,
                kind: HubNodeKind::Conversation,
                title,
                rel_path,
                tags,
                parent_id: None,
                description: clean_optional(fm.description),
            },
            aliases,
            declared_raw,
            routing_raw,
            explicit_parent,
            project_parent_hint,
            in_text_raw,
        });
    }
    Ok(())
}

fn finalize_graph(mut pending: Vec<PendingNode>) -> LinkGraph {
    // Sort deterministically by (canonical id, rel_path) and deduplicate by id
    // before building every index so nodes, symbols, tags, kinds, and edges stay
    // 100% consistent.
    pending.sort_by(|a, b| {
        a.node
            .id
            .cmp(&b.node.id)
            .then_with(|| a.node.rel_path.cmp(&b.node.rel_path))
    });
    pending.dedup_by(|a, b| a.node.id == b.node.id);

    let mut nodes: BTreeMap<String, GraphNode> = BTreeMap::new();
    let mut folder_hubs: BTreeMap<String, String> = BTreeMap::new();
    let mut symbols = LinkSymbolTable::default();

    for item in &pending {
        nodes.insert(item.node.id.clone(), item.node.clone());
        symbols.register(&item.node.id, &item.node.title, &item.node.rel_path);
        for alias in &item.aliases {
            symbols.register_alias(alias, &item.node.id);
        }
        if item.node.kind == HubNodeKind::Wiki {
            register_folder_hub(&item.node.rel_path, &item.node.id, &mut folder_hubs);
        }
    }

    let mut forward: BTreeMap<String, Vec<GraphEdge>> = BTreeMap::new();
    let mut reverse: BTreeMap<String, Vec<GraphEdge>> = BTreeMap::new();
    let mut all_edges: Vec<GraphEdge> = Vec::new();
    let mut by_kind: BTreeMap<HubNodeKind, Vec<String>> = BTreeMap::new();
    let mut by_tag: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for item in pending {
        let source_id = item.node.id.clone();

        // Resolve parent hierarchy: explicit frontmatter > conversation project > wiki folder hub.
        let resolved_parent = item
            .explicit_parent
            .as_deref()
            .and_then(|raw| symbols.resolve(raw).map(ToOwned::to_owned))
            .or_else(|| {
                item.project_parent_hint
                    .as_deref()
                    .and_then(|hint| symbols.resolve(hint).map(ToOwned::to_owned))
            })
            .or_else(|| {
                if item.node.kind == HubNodeKind::Wiki {
                    infer_wiki_parent(&item.node.rel_path, &source_id, &folder_hubs)
                } else {
                    None
                }
            })
            .filter(|pid| pid != &source_id && nodes.contains_key(pid));

        if let Some(entry) = nodes.get_mut(&source_id) {
            entry.parent_id.clone_from(&resolved_parent);
        }

        by_kind
            .entry(item.node.kind)
            .or_default()
            .push(source_id.clone());

        for tag in &item.node.tags {
            by_tag
                .entry(tag.clone())
                .or_default()
                .push(source_id.clone());
        }

        // Deduplicate outgoing edges keeping lowest EdgeKind::precedence().
        let mut merged: BTreeMap<String, EdgeKind> = BTreeMap::new();
        let mut record = |raw: &str, kind: EdgeKind| {
            let Some(target) = symbols.resolve(raw) else {
                return;
            };
            if target == source_id || !nodes.contains_key(target) {
                return;
            }
            merged
                .entry(target.to_owned())
                .and_modify(|existing| {
                    if kind.precedence() < existing.precedence() {
                        *existing = kind;
                    }
                })
                .or_insert(kind);
        };

        for raw in &item.declared_raw {
            record(raw, EdgeKind::Declared);
        }
        for raw in &item.routing_raw {
            record(raw, EdgeKind::Routing);
        }
        if let Some(pid) = resolved_parent.as_deref() {
            record(pid, EdgeKind::Parent);
        }
        for raw in &item.in_text_raw {
            record(raw, EdgeKind::InText);
        }

        for (target, kind) in merged {
            let edge = GraphEdge {
                source: source_id.clone(),
                target: target.clone(),
                kind,
            };
            forward
                .entry(source_id.clone())
                .or_default()
                .push(edge.clone());
            reverse.entry(target).or_default().push(edge.clone());
            all_edges.push(edge);
        }
    }

    for list in forward.values_mut() {
        list.sort_by(|a, b| {
            a.kind
                .precedence()
                .cmp(&b.kind.precedence())
                .then_with(|| a.target.cmp(&b.target))
        });
    }
    for list in reverse.values_mut() {
        list.sort_by(|a, b| {
            a.kind
                .precedence()
                .cmp(&b.kind.precedence())
                .then_with(|| a.source.cmp(&b.source))
        });
    }
    all_edges.sort_by(|a, b| {
        a.source
            .cmp(&b.source)
            .then_with(|| a.kind.precedence().cmp(&b.kind.precedence()))
            .then_with(|| a.target.cmp(&b.target))
    });
    for list in by_kind.values_mut() {
        list.sort();
        list.dedup();
    }
    for list in by_tag.values_mut() {
        list.sort();
        list.dedup();
    }

    LinkGraph {
        nodes,
        edges: all_edges,
        forward,
        reverse,
        by_kind,
        by_tag,
        symbols,
    }
}

fn register_folder_hub(rel_path: &str, node_id: &str, hubs: &mut BTreeMap<String, String>) {
    let norm = rel_path.replace('\\', "/");
    let Some((dir, file)) = norm.rsplit_once('/') else {
        return;
    };
    let lower_file = file.to_ascii_lowercase();
    let dir_key = dir.to_ascii_lowercase();
    let rank = match lower_file.as_str() {
        "index.md" => 0u8,
        "overview.md" => 1,
        "readme.md" => 2,
        _ => return,
    };

    let should_replace = hubs.get(&dir_key).is_none_or(|existing_id| {
        let existing_rank = if existing_id.ends_with("/index") || existing_id == "wiki:index" {
            0
        } else if existing_id.ends_with("/overview") || existing_id == "wiki:overview" {
            1
        } else {
            2
        };
        rank < existing_rank
    });
    if should_replace {
        hubs.insert(dir_key, node_id.to_owned());
    }
}

fn infer_wiki_parent(
    rel_path: &str,
    self_id: &str,
    hubs: &BTreeMap<String, String>,
) -> Option<String> {
    let norm = rel_path.replace('\\', "/");
    let mut cur_dir = norm.rsplit_once('/').map(|(d, _)| d.to_ascii_lowercase())?;
    loop {
        if let Some(hub_id) = hubs.get(&cur_dir)
            && hub_id != self_id
        {
            return Some(hub_id.clone());
        }
        let (parent, _) = cur_dir.rsplit_once('/')?;
        if parent.is_empty() {
            return None;
        }
        cur_dir = parent.to_owned();
    }
}

// ---------------------------------------------------------------------------
// Safe filesystem helpers (zero symlink following, 2 MiB file cap)
// ---------------------------------------------------------------------------

fn safe_subdir(parent: &Path, segments: &[&str]) -> Option<PathBuf> {
    let mut cur = parent.to_path_buf();
    for seg in segments {
        cur.push(seg);
        if !is_safe_dir(&cur) {
            return None;
        }
    }
    Some(cur)
}

fn is_safe_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_dir())
}

fn is_safe_markdown_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        && std::fs::symlink_metadata(path)
            .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_file())
}

fn read_safe_markdown(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_MARKDOWN_BYTES {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    file.take(MAX_MARKDOWN_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if (buf.len() as u64) > MAX_MARKDOWN_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn sorted_dir_entries(dir: &Path) -> Result<Vec<PathBuf>, VaultError> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        paths.push(entry.path());
    }
    paths.sort();
    Ok(paths)
}

fn to_vault_rel(vault_root: &Path, path: &Path) -> String {
    path.strip_prefix(vault_root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

// ---------------------------------------------------------------------------
// Protected-region masking, wikilink, and string normalization helpers
// ---------------------------------------------------------------------------

fn clamp_char_boundary(text: &str, pos: usize) -> usize {
    let mut idx = pos.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn blank_range(out: &mut [u8], start: usize, end: usize) {
    let end = end.min(out.len());
    if start >= end {
        return;
    }
    for byte in &mut out[start..end] {
        if *byte != b'\n' && *byte != b'\r' {
            *byte = b' ';
        }
    }
}

fn find_line_end_inclusive(text: &str, start: usize) -> usize {
    text[start..]
        .find('\n')
        .map_or(text.len(), |rel| start + rel + 1)
}

fn trim_line_ending(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

fn expand_tabs_4(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let spaces = 4 - (col % 4);
            for _ in 0..spaces {
                out.push(' ');
            }
            col += spaces;
        } else {
            out.push(ch);
            col += 1;
        }
    }
    out
}

fn is_block_start_byte(b: u8) -> bool {
    matches!(
        b,
        b'>' | b'-' | b'+' | b'*' | b'0'..=b'9' | b'`' | b'~' | b'#' | b'<' | b'=' | b'_'
    )
}

fn quote_prefix(expanded: &str, limit: Option<usize>) -> (usize, usize) {
    let bytes = expanded.as_bytes();
    let mut depth = 0usize;
    let mut offset = 0usize;

    while limit.is_none_or(|lim| depth < lim) {
        let mut cur = offset;
        let mut spaces = 0usize;
        while cur < bytes.len() && bytes[cur] == b' ' && spaces < 3 {
            cur += 1;
            spaces += 1;
        }
        if cur >= bytes.len() || bytes[cur] != b'>' {
            break;
        }
        cur += 1;
        if cur < bytes.len() && bytes[cur] == b' ' {
            cur += 1;
        }
        depth += 1;
        offset = cur;
    }

    (depth, offset)
}

fn match_list_marker(body: &str, indent: usize) -> Option<usize> {
    let slice = body.get(indent..)?;
    let bytes = slice.as_bytes();
    let first = *bytes.first()?;
    let after_marker = if matches!(first, b'-' | b'+' | b'*') {
        1usize
    } else if first.is_ascii_digit() {
        let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 || digits > 9 {
            return None;
        }
        let punct = *bytes.get(digits)?;
        if punct != b'.' && punct != b')' {
            return None;
        }
        digits + 1
    } else {
        return None;
    };

    let ws = bytes[after_marker..]
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    if ws == 0 {
        return None;
    }
    Some(indent + after_marker + ws)
}

fn is_list_item_start(content: &str) -> bool {
    let bytes = content.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    let after_marker = if matches!(first, b'-' | b'+' | b'*') {
        1usize
    } else if first.is_ascii_digit() {
        let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 || digits > 9 {
            return false;
        }
        let Some(&punct) = bytes.get(digits) else {
            return false;
        };
        if punct != b'.' && punct != b')' {
            return false;
        }
        digits + 1
    } else {
        return false;
    };
    bytes
        .get(after_marker)
        .is_none_or(|&b| b == b' ' || b == b'\t')
}

fn parse_fence_opener(content: &str) -> Option<(u8, usize)> {
    let bytes = content.as_bytes();
    let first = *bytes.first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = bytes.iter().take_while(|&&b| b == first).count();
    if count < 3 {
        return None;
    }
    let rest = &content[count..];
    if first == b'`' && rest.contains('`') {
        return None;
    }
    Some((first, count))
}

fn is_fence_closer(body: &str, baseline: usize, marker: u8, minimum: usize) -> bool {
    let bytes = body.as_bytes();
    let leading = bytes.iter().take_while(|&&b| b == b' ').count();
    if leading > baseline + 3 {
        return false;
    }
    let count = bytes[leading..]
        .iter()
        .take_while(|&&b| b == marker)
        .count();
    if count < minimum {
        return false;
    }
    bytes[leading + count..]
        .iter()
        .all(|&b| b == b' ' || b == b'\t')
}

fn is_atx_start(content: &str) -> bool {
    let bytes = content.as_bytes();
    let hashes = bytes.iter().take_while(|&&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return false;
    }
    bytes.get(hashes).is_none_or(|&b| b == b' ' || b == b'\t')
}

fn is_thematic_break(content: &str) -> bool {
    let bytes = content.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !matches!(first, b'*' | b'_' | b'-') {
        return false;
    }
    let mut count = 0usize;
    for &b in bytes {
        if b == first {
            count += 1;
        } else if b != b' ' && b != b'\t' {
            return false;
        }
    }
    count >= 3
}

fn is_setext_underline(content: &str) -> bool {
    let bytes = content.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if first != b'=' && first != b'-' {
        return false;
    }
    let run = bytes.iter().take_while(|&&b| b == first).count();
    run >= 1 && bytes[run..].iter().all(|&b| b == b' ' || b == b'\t')
}

fn is_thematic_or_underline(content: &str) -> bool {
    is_thematic_break(content) || is_setext_underline(content)
}

fn inline_code_limit(text: &str, index: usize, baseline: usize) -> usize {
    let line_start = text[..index].rfind('\n').map_or(0, |p| p + 1);
    let Some(rel_nl) = text[index..].find('\n') else {
        return text.len();
    };
    let line_end = index + rel_nl;
    let first = expand_tabs_4(text[line_start..line_end].trim_end_matches('\r'));
    let (depth, column) = quote_prefix(&first, None);
    let mut content = first[column..].trim_start_matches(' ');
    if let Some(m_end) = match_list_marker(content, 0) {
        content = &content[m_end..];
    }
    if is_atx_start(content) {
        return line_end + 1;
    }

    let mut cursor = line_end + 1;
    let bytes = text.as_bytes();
    while cursor < text.len() {
        let following_end = find_line_end_inclusive(text, cursor);
        let first_byte = bytes[cursor];
        let is_ws = text[cursor..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace);
        if !is_block_start_byte(first_byte) && !is_ws {
            cursor = following_end;
            continue;
        }
        let line = expand_tabs_4(trim_line_ending(&text[cursor..following_end]));
        let (line_depth, col) = quote_prefix(&line, None);
        let body = &line[col..];
        let trimmed = body.trim_start_matches(' ');
        if trimmed.is_empty() || line_depth > depth {
            return cursor;
        }
        let indent = body.len() - trimmed.len();
        if is_setext_underline(trimmed)
            && !is_thematic_break(trimmed)
            && (line_depth < depth || indent < baseline)
        {
            cursor = following_end;
            continue;
        }
        if indent < baseline + 4
            && (parse_fence_opener(trimmed).is_some()
                || is_atx_start(trimmed)
                || is_thematic_or_underline(trimmed)
                || is_list_item_start(trimmed)
                || trimmed.starts_with("<!--"))
        {
            return cursor;
        }
        cursor = following_end;
    }
    text.len()
}

fn collect_backtick_runs(text: &str) -> BTreeMap<usize, Vec<usize>> {
    let bytes = text.as_bytes();
    let mut runs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            runs.entry(i - start).or_default().push(start);
        } else {
            i += 1;
        }
    }
    runs
}

fn collect_wikilink_spans(text: &str) -> BTreeMap<usize, usize> {
    let bytes = text.as_bytes();
    let mut spans: BTreeMap<usize, usize> = BTreeMap::new();
    let mut cursor = 0usize;
    while let Some(rel) = text[cursor..].find("[[") {
        let opening = cursor + rel;
        let start = if opening > cursor && bytes[opening - 1] == b'!' {
            opening - 1
        } else {
            opening
        };
        let body_start = opening + 2;
        if let Some(stop_rel) = text[body_start..].find([']', '\r', '\n']) {
            let stop = body_start + stop_rel;
            if stop > body_start && bytes[stop] == b']' && bytes.get(stop + 1) == Some(&b']') {
                spans.insert(start, stop + 2);
                cursor = stop + 2;
            } else if stop > body_start {
                cursor = stop;
            } else {
                cursor = opening + 1;
            }
        } else {
            break;
        }
    }
    spans
}

fn has_odd_preceding_backslashes(text: &str, pos: usize) -> bool {
    let bytes = text.as_bytes();
    let mut count = 0usize;
    let mut i = pos;
    while i > 0 && bytes[i - 1] == b'\\' {
        count += 1;
        i -= 1;
    }
    count % 2 == 1
}

fn find_math_closer(text: &str, search: usize, limit: usize, is_display: bool) -> Option<usize> {
    let delim = if is_display { "$$" } else { "$" };
    let mut cur = search;
    while cur < limit {
        let rel = text[cur..limit].find(delim)?;
        let closing = cur + rel;
        let escaped = has_odd_preceding_backslashes(text, closing);
        let prev_ws = !is_display
            && text[..closing]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        if closing > search && !escaped && !prev_ws {
            return Some(closing);
        }
        cur = closing + delim.len();
    }
    None
}

fn emit_rewritten_wikilink(
    inner: &str,
    is_embed: bool,
    symbol_table: &LinkSymbolTable,
    out: &mut String,
) {
    let (path_part, heading_opt, alias_opt) = split_wikilink_inner(inner);

    if is_embed {
        let lower = path_part.to_ascii_lowercase();
        if lower.contains("avatars/") || lower.contains("portraits/") {
            return;
        }
    }

    let explicit_label = alias_opt.map(collapse_spaces).filter(|a| !a.is_empty());

    // Same-document heading anchor `[[#Heading]]`.
    if path_part.is_empty() {
        let raw_label =
            explicit_label.unwrap_or_else(|| default_label_for_target(path_part, heading_opt));
        let label = sanitize_link_label(&raw_label);
        if let Some(heading) = heading_opt {
            let slug = slugify_heading(heading);
            if !slug.is_empty() {
                let _ = write!(out, "[{label}](#{slug})");
                return;
            }
        }
        out.push_str(&label);
        return;
    }

    if let Some(node_id) = symbol_table.resolve(path_part) {
        let raw_label = explicit_label.unwrap_or_else(|| {
            if let Some(display) = symbol_table.display_label(node_id) {
                let clean = collapse_spaces(display);
                if !clean.is_empty() {
                    if let Some(h) = heading_opt
                        && !h.is_empty()
                    {
                        return format!("{clean} ({})", collapse_spaces(h));
                    }
                    return clean;
                }
            }
            default_label_for_target(path_part, heading_opt)
        });
        let label = sanitize_link_label(&raw_label);
        let safe_id = sanitize_url_id(node_id);
        let slug = heading_opt.map(slugify_heading).filter(|s| !s.is_empty());
        if let Some(anchor) = slug {
            let _ = write!(out, "[{label}](clipnic://{safe_id}#{anchor})");
        } else {
            let _ = write!(out, "[{label}](clipnic://{safe_id})");
        }
    } else {
        // Leave unresolved wikilinks readable as escaped plain text so no raw
        // Markdown links, GFM table breaks, or HTML tags can be injected.
        let fallback =
            explicit_label.unwrap_or_else(|| default_label_for_target(path_part, heading_opt));
        out.push_str(&sanitize_link_label(&fallback));
    }
}

fn split_wikilink_inner(inner: &str) -> (&str, Option<&str>, Option<&str>) {
    let esc_pos = inner.find("\\|");
    let plain_pos = inner.find('|');
    let (target_part, alias_part) = match (esc_pos, plain_pos) {
        (Some(ep), Some(pp)) if ep < pp => (&inner[..ep], Some(&inner[ep + 2..])),
        (Some(ep), None) => (&inner[..ep], Some(&inner[ep + 2..])),
        (_, Some(pp)) => (&inner[..pp], Some(&inner[pp + 1..])),
        (None, None) => (inner, None),
    };

    let (path_part, heading_part) = if let Some(hash_pos) = target_part.find('#') {
        (&target_part[..hash_pos], Some(&target_part[hash_pos + 1..]))
    } else {
        (target_part, None)
    };

    (
        path_part.trim(),
        heading_part.map(str::trim),
        alias_part.map(str::trim),
    )
}

fn default_label_for_target(path_part: &str, heading: Option<&str>) -> String {
    let clean_path = path_part.trim().replace('\\', "/");
    let no_ext = strip_md_suffix(&clean_path);
    let base = no_ext.rsplit('/').next().unwrap_or(no_ext).trim();
    let label = if base.eq_ignore_ascii_case("SKILL")
        || base.eq_ignore_ascii_case("AGENT")
        || base.eq_ignore_ascii_case("PROJECT")
    {
        let mut parts = no_ext.rsplit('/');
        let _ = parts.next();
        parts.next().unwrap_or(base).trim()
    } else {
        base
    };
    match heading {
        Some(h) if !h.is_empty() && label.is_empty() => collapse_spaces(h),
        Some(h) if !h.is_empty() => format!("{} ({})", collapse_spaces(label), collapse_spaces(h)),
        _ => collapse_spaces(label),
    }
}

fn sanitize_link_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for ch in label.chars() {
        if ch.is_control() {
            continue;
        }
        match ch {
            '\\' => out.push_str("\\\\"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            '|' => out.push_str("\\|"),
            '<' | '>' => {}
            _ => out.push(ch),
        }
    }
    out
}

fn sanitize_url_id(node_id: &str) -> String {
    node_id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ':' | '/' | '-' | '_' | '.'))
        .collect()
}

fn unwrap_target_token(raw: &str) -> &str {
    let trimmed = raw.trim();
    let unquoted = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .or_else(|| trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
        .unwrap_or(trimmed)
        .trim();
    let inner = unquoted
        .strip_prefix("![[")
        .or_else(|| unquoted.strip_prefix("[["))
        .and_then(|s| s.strip_suffix("]]"))
        .unwrap_or(unquoted);
    let (path_part, _, _) = split_wikilink_inner(inner);
    path_part
        .strip_prefix("vault://")
        .or_else(|| path_part.strip_prefix("clipnic://"))
        .or_else(|| path_part.strip_prefix("vhp://"))
        .or_else(|| path_part.strip_prefix("aimh://"))
        .unwrap_or(path_part)
        .trim()
}

fn normalize_target_key(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let stripped = replaced.trim_start_matches("./").trim_start_matches('/');
    let without_md = strip_md_suffix(stripped);
    collapse_spaces(without_md).to_ascii_lowercase()
}

fn strip_md_suffix(path: &str) -> &str {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".md") {
        &path[..bytes.len() - 3]
    } else {
        path
    }
}

fn normalize_tag(tag: &str) -> String {
    collapse_spaces(tag).to_ascii_lowercase()
}

fn clean_optional(val: Option<String>) -> Option<String> {
    val.map(|s| collapse_spaces(&s)).filter(|s| !s.is_empty())
}

fn collapse_spaces(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_ws = false;
    for ch in input.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn slugify_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_hyphen = false;
    for ch in raw.chars() {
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
    out
}

fn slugify_rel_path(rel_path: &str) -> String {
    let no_ext = strip_md_suffix(rel_path);
    no_ext
        .split('/')
        .map(slugify_id)
        .filter(|seg| !seg.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

fn split_frontmatter(content: &str) -> (Option<&str>, &str) {
    let trimmed = content.trim_start_matches('\u{feff}');
    let Some((first_line, rest)) = split_first_line(trimmed) else {
        return (None, trimmed);
    };
    if first_line.trim() != "---" {
        return (None, trimmed);
    }

    let mut offset = 0usize;
    while offset < rest.len() {
        let slice = &rest[offset..];
        let (line, line_len) = slice
            .find('\n')
            .map_or((slice, slice.len()), |pos| (&slice[..pos], pos + 1));
        let marker = line.trim();
        if marker == "---" || marker == "..." {
            let yaml = &rest[..offset];
            let body = &rest[offset + line_len..];
            return (Some(yaml), body);
        }
        offset += line_len;
    }

    (None, trimmed)
}

fn split_first_line(input: &str) -> Option<(&str, &str)> {
    if input.is_empty() {
        return None;
    }
    Some(
        input
            .find('\n')
            .map_or((input, ""), |pos| (&input[..pos], &input[pos + 1..])),
    )
}

fn skip_leading_blank_lines(mut input: &str) -> &str {
    while let Some((line, rest)) = split_first_line(input) {
        if line.trim().is_empty() {
            input = rest;
        } else {
            break;
        }
    }
    input
}

fn strip_trailing_atx_hashes(heading: &str) -> &str {
    let trimmed = heading.trim();
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.len() < trimmed.len()
        && without_hashes
            .chars()
            .last()
            .is_some_and(char::is_whitespace)
    {
        without_hashes.trim_end()
    } else {
        trimmed
    }
}

fn take_opening_paragraph(input: &str) -> Option<(String, &str)> {
    let first_trimmed = split_first_line(input)?.0.trim();
    if first_trimmed.is_empty()
        || first_trimmed.starts_with('#')
        || first_trimmed.starts_with("```")
        || first_trimmed.starts_with("~~~")
        || first_trimmed.starts_with("- ")
        || first_trimmed.starts_with("* ")
        || first_trimmed.starts_with("+ ")
        || first_trimmed.starts_with("> ")
        || first_trimmed.starts_with('|')
        || first_trimmed == "---"
    {
        return None;
    }

    let mut collected = String::new();
    let mut cursor = input;
    while let Some((line, rest)) = split_first_line(cursor) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Some((collected, rest));
        }
        if !collected.is_empty() {
            collected.push(' ');
        }
        collected.push_str(trimmed);
        cursor = rest;
    }
    Some((collected, ""))
}

fn extract_h1_title(markdown: &str) -> Option<String> {
    markdown.lines().map(str::trim).find_map(|line| {
        line.strip_prefix("# ")
            .map(|rest| strip_trailing_atx_hashes(rest).trim().to_owned())
            .filter(|t| !t.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn w4_bundled_links_resolve() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault");
        let graph = LinkGraph::build(&root).unwrap();
        assert!(graph.symbols.resolve("wiki/index.md").is_some());
        for node in graph.nodes.values() {
            let content = fs::read_to_string(root.join(&node.rel_path)).unwrap();
            for target in extract_wikilink_targets(&content) {
                assert!(
                    graph.symbols.resolve(&target).is_some(),
                    "{} links to {target}",
                    node.rel_path
                );
            }
        }
        assert!(
            graph
                .symbols
                .resolve("references/nonexistent-ledger.md")
                .is_none()
        );
    }

    fn write_doc(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&path, content).expect("write test markdown");
    }

    #[test]
    fn edge_precedence_and_self_or_unknown_edges_dropped() {
        let tmp = tempfile::tempdir().expect("tempdir");

        write_doc(
            tmp.path(),
            "AI Team/Agents/Code-Video Engineer/AGENT.md",
            r#"---
id: "forge"
name: "Forge"
role: "Code-Video Engineer"
skills:
  - "Skills/fframes-studio/SKILL.md"
  - "Skills/does-not-exist/SKILL.md"
reviewers:
  - "forge"
  - "lens"
  - "ghost-reviewer"
---

# Forge

Uses [[Skills/fframes-studio/SKILL]] and links to [[agent:forge]] and [[wiki/missing]].
"#,
        );

        write_doc(
            tmp.path(),
            "AI Team/Agents/Visual Design Critic/AGENT.md",
            r#"---
id: "lens"
name: "Lens"
role: "Visual Design Critic"
---

# Lens
"#,
        );

        write_doc(
            tmp.path(),
            "Skills/fframes-studio/SKILL.md",
            r#"---
name: "fframes-studio"
owner_agent: "forge"
parent_id: "wiki:engines/fframes"
tags: ["Motion", "Rust", "rust"]
---

# fframes-studio

Built with [[agent:forge]] and [[wiki/engines/fframes]].
"#,
        );

        write_doc(
            tmp.path(),
            "wiki/engines/fframes.md",
            r#"---
title: "FFrames Engine"
tags: ["rust", "engine"]
---

# FFrames Engine

See [[Skills/fframes-studio/SKILL|FFrames Skill]].
"#,
        );

        let graph = LinkGraph::build(tmp.path()).expect("build graph");

        // Forge -> fframes-studio appears in Declared (skills) and InText: Declared wins.
        // Forge -> lens appears in Declared (reviewers).
        // Self-edge (forge -> forge) and unknown targets are dropped.
        let forge_out = graph.outgoing("agent:forge");
        assert_eq!(
            forge_out,
            &[
                GraphEdge {
                    source: "agent:forge".to_owned(),
                    target: "agent:lens".to_owned(),
                    kind: EdgeKind::Declared,
                },
                GraphEdge {
                    source: "agent:forge".to_owned(),
                    target: "skill:fframes-studio".to_owned(),
                    kind: EdgeKind::Declared,
                },
            ]
        );

        // Skill -> forge appears in Routing (owner_agent) and InText: Routing wins.
        // Skill -> wiki:engines/fframes appears in Parent (parent_id) and InText: Parent wins.
        let skill_out = graph.outgoing("skill:fframes-studio");
        assert_eq!(
            skill_out,
            &[
                GraphEdge {
                    source: "skill:fframes-studio".to_owned(),
                    target: "agent:forge".to_owned(),
                    kind: EdgeKind::Routing,
                },
                GraphEdge {
                    source: "skill:fframes-studio".to_owned(),
                    target: "wiki:engines/fframes".to_owned(),
                    kind: EdgeKind::Parent,
                },
            ]
        );

        // Wiki -> skill appears only in body wikilink: InText.
        let wiki_out = graph.outgoing("wiki:engines/fframes");
        assert_eq!(
            wiki_out,
            &[GraphEdge {
                source: "wiki:engines/fframes".to_owned(),
                target: "skill:fframes-studio".to_owned(),
                kind: EdgeKind::InText,
            }]
        );

        assert_eq!(EdgeKind::Declared.precedence(), 0);
        assert_eq!(EdgeKind::Routing.precedence(), 1);
        assert_eq!(EdgeKind::Parent.precedence(), 2);
        assert_eq!(EdgeKind::InText.precedence(), 3);
    }

    #[test]
    fn backlinks_related_nodes_by_kind_and_by_tag() {
        let tmp = tempfile::tempdir().expect("tempdir");

        write_doc(
            tmp.path(),
            "AI Team/Agents/Orchestrator/AGENT.md",
            r#"---
id: "orchestrator"
name: "Atlas"
skills:
  - "Skills/engine-router/SKILL.md"
brains:
  - "wiki/index.md"
reviewers:
  - "verifier"
tags: ["Orchestration", "Core"]
---
# Atlas
"#,
        );
        write_doc(
            tmp.path(),
            "AI Team/Agents/Verifier/AGENT.md",
            r#"---
id: "verifier"
name: "Scout"
skills:
  - "Skills/engine-router/SKILL.md"
tags: ["Quality", "Core"]
---
# Scout
"#,
        );
        write_doc(
            tmp.path(),
            "Skills/engine-router/SKILL.md",
            r#"---
name: "engine-router"
tags: ["Core"]
---
# engine-router
"#,
        );
        write_doc(
            tmp.path(),
            "Workflows/WF-001-demo.md",
            r#"---
id: "WF-001-demo"
title: "Demo Workflow"
owner_agent: "orchestrator"
---
# Demo Workflow
Uses [[Skills/engine-router/SKILL]].
"#,
        );
        write_doc(
            tmp.path(),
            "wiki/index.md",
            r#"---
title: "Master Index"
---
# Master Index
"#,
        );
        write_doc(
            tmp.path(),
            "wiki/hot.md",
            r#"---
title: "Hot Cache"
---
# Hot Cache
Mentions [[agent:orchestrator]].
"#,
        );
        write_doc(
            tmp.path(),
            "Projects/Active/launch-demo/PROJECT.md",
            r#"---
slug: "launch-demo"
title: "Launch Demo"
---
# Launch Demo
"#,
        );
        write_doc(
            tmp.path(),
            "Conversations/2026-12-14-launch-abc12345.md",
            r#"---
id: "conv-launch"
title: "Launch Session"
project_slug: "launch-demo"
lead_agent: "orchestrator"
---
# Launch Session
"#,
        );

        let graph = LinkGraph::build(tmp.path()).expect("build graph");

        // All 6 node kinds indexed cleanly.
        assert_eq!(graph.nodes_of_kind(HubNodeKind::Agent).len(), 2);
        assert_eq!(graph.nodes_of_kind(HubNodeKind::Skill).len(), 1);
        assert_eq!(graph.nodes_of_kind(HubNodeKind::Workflow).len(), 1);
        assert_eq!(graph.nodes_of_kind(HubNodeKind::Wiki).len(), 2);
        assert_eq!(graph.nodes_of_kind(HubNodeKind::Project).len(), 1);
        assert_eq!(graph.nodes_of_kind(HubNodeKind::Conversation).len(), 1);

        // Wiki folder hierarchy: wiki/hot.md inherits wiki:index as parent.
        assert_eq!(
            graph.node("wiki:hot").and_then(|n| n.parent_id.as_deref()),
            Some("wiki:index")
        );
        // Conversation inherits project:launch-demo as parent and links lead_agent as Routing.
        assert_eq!(
            graph
                .node("conversation:conv-launch")
                .and_then(|n| n.parent_id.as_deref()),
            Some("project:launch-demo")
        );

        // Backlinks ("Used by") for skill:engine-router: Declared (2 agents) then InText (workflow).
        let used_by = graph.backlinks("skill:engine-router");
        assert_eq!(used_by.len(), 3);
        assert_eq!(used_by[0].source, "agent:orchestrator");
        assert_eq!(used_by[0].kind, EdgeKind::Declared);
        assert_eq!(used_by[1].source, "agent:verifier");
        assert_eq!(used_by[1].kind, EdgeKind::Declared);
        assert_eq!(used_by[2].source, "workflow:wf-001-demo");
        assert_eq!(used_by[2].kind, EdgeKind::InText);

        // Case-insensitive tag lookup.
        assert_eq!(
            graph.nodes_with_tag("  CORE "),
            &[
                "agent:orchestrator".to_owned(),
                "agent:verifier".to_owned(),
                "skill:engine-router".to_owned(),
            ]
        );
        assert_eq!(graph.nodes_with_tag("   ").len(), 0);

        // Related nodes ranking: Declared + shared neighbors beat InText-only neighbors.
        let related = graph.related_nodes("agent:orchestrator", 3);
        assert_eq!(related.len(), 3);
        let related_ids: Vec<&str> = related.iter().map(|n| n.id.as_str()).collect();
        assert!(!related_ids.contains(&"agent:orchestrator"));
        assert!(related_ids.contains(&"skill:engine-router"));
        assert!(related_ids.contains(&"agent:verifier"));
    }

    #[test]
    fn rewrite_wikilinks_handles_headings_aliases_tables_and_skips_code() {
        let mut symbols = LinkSymbolTable::default();
        symbols.register(
            "agent:secretary",
            "Nova",
            "AI Team/Agents/Secretary/AGENT.md",
        );
        symbols.register(
            "wiki:engines/fframes",
            "FFrames Engine",
            "wiki/engines/fframes.md",
        );
        symbols.register(
            "skill:fframes-studio",
            "fframes-studio",
            "Skills/fframes-studio/SKILL.md",
        );

        let input = "\
See [[wiki/engines/fframes#Core Mechanics (src-04)|FFrames Core]] and [[wiki/engines/fframes#Audio Map]] and [[agent:secretary]].
Table row: | [[AI Team/Agents/Secretary/AGENT\\|Secretary]] | [[Skills/fframes-studio/SKILL|Studio]] |
Same doc: [[#Summary Section]] and unresolved: [[wiki/unknown-note|Missing Note]] and [[wiki/plain-missing]].
Inline code: `[[agent:secretary]]` and double `` `[[wiki/engines/fframes]]` `` stay intact.
UTF-8 check: caf\u{00e9} [[wiki/engines/fframes|Caf\u{00e9} Notes]] end.
```rust
let ignored = \"[[agent:secretary]]\";
```
~~~markdown
Also ignored: [[wiki/engines/fframes#Core|Nope]]
~~~
After fence: [[agent:secretary|Nova Lead]].
";

        let rewritten = rewrite_wikilinks(input, &symbols);

        assert!(
            rewritten
                .contains("[FFrames Core](clipnic://wiki:engines/fframes#core-mechanics-src-04)")
        );
        assert!(
            rewritten
                .contains("[FFrames Engine (Audio Map)](clipnic://wiki:engines/fframes#audio-map)")
        );
        assert!(rewritten.contains("[Nova](clipnic://agent:secretary)"));
        assert!(rewritten.contains(
            "| [Secretary](clipnic://agent:secretary) | [Studio](clipnic://skill:fframes-studio) |"
        ));
        assert!(rewritten.contains("[Summary Section](#summary-section)"));
        assert!(rewritten.contains("unresolved: Missing Note and plain-missing."));
        assert!(rewritten.contains("`[[agent:secretary]]`"));
        assert!(rewritten.contains("`` `[[wiki/engines/fframes]]` ``"));
        assert!(
            rewritten
                .contains("caf\u{00e9} [Caf\u{00e9} Notes](clipnic://wiki:engines/fframes) end.")
        );
        assert!(rewritten.contains("let ignored = \"[[agent:secretary]]\";"));
        assert!(rewritten.contains("Also ignored: [[wiki/engines/fframes#Core|Nope]]"));
        assert!(rewritten.contains("After fence: [Nova Lead](clipnic://agent:secretary)."));
    }

    #[test]
    fn strip_duplicate_h1_and_description_cleans_frontmatter_and_dupes() {
        let doc = "---\r\nname: \"fframes-studio\"\r\ndescription: \"Fast Rust video engine.\"\r\n---\r\n\r\n# fframes-studio\r\n\r\nFast Rust\r\nvideo engine.\r\n\r\n## Operating Rules\r\n1. Use theme tokens.\r\n";
        let cleaned = strip_duplicate_h1_and_description(
            doc,
            "FFrames-Studio",
            Some("Fast Rust video engine."),
        );
        assert_eq!(cleaned, "## Operating Rules\r\n1. Use theme tokens.\r\n");

        let keep_other = "---\ntitle: \"Alpha\"\n---\n\n# Different Heading\n\nOpening note.\n";
        let kept = strip_duplicate_h1_and_description(keep_other, "Alpha", Some("Opening note."));
        assert_eq!(kept, "# Different Heading\n\nOpening note.\n");
    }

    #[test]
    fn graph_layout_is_bit_identical_finite_and_hit_tests_accurately() {
        let tmp = tempfile::tempdir().expect("tempdir");

        write_doc(
            tmp.path(),
            "AI Team/Agents/Orchestrator/AGENT.md",
            "---\nid: \"orchestrator\"\nname: \"Atlas\"\nskills:\n  - \"Skills/engine-router/SKILL.md\"\nbrains:\n  - \"wiki/index.md\"\nreviewers:\n  - \"verifier\"\n---\n# Atlas\n",
        );
        write_doc(
            tmp.path(),
            "AI Team/Agents/Verifier/AGENT.md",
            "---\nid: \"verifier\"\nname: \"Scout\"\nskills:\n  - \"Skills/engine-router/SKILL.md\"\n---\n# Scout\n",
        );
        write_doc(
            tmp.path(),
            "Skills/engine-router/SKILL.md",
            "---\nname: \"engine-router\"\n---\n# engine-router\n",
        );
        write_doc(
            tmp.path(),
            "Workflows/WF-001-demo.md",
            "---\nid: \"WF-001-demo\"\ntitle: \"Demo\"\nowner_agent: \"orchestrator\"\n---\n# Demo\n",
        );
        write_doc(
            tmp.path(),
            "wiki/index.md",
            "---\ntitle: \"Index\"\n---\n# Index\n",
        );
        write_doc(
            tmp.path(),
            "Projects/Active/orphan-proj/PROJECT.md",
            "---\nslug: \"orphan-proj\"\ntitle: \"Orphan\"\n---\n# Orphan\n",
        );

        let graph = LinkGraph::build(tmp.path()).expect("build graph");
        let layout_a = GraphLayout::build_from_index(&graph);
        let layout_b = GraphLayout::build_from_index(&graph);

        assert_eq!(layout_a.nodes.len(), 6);
        assert_eq!(layout_a.nodes.len(), layout_b.nodes.len());
        assert!(layout_a.world_bounds.is_valid());
        assert!(layout_a.backbone_bounds.is_valid());
        assert!((layout_a.grid.cell_size() - SPATIAL_GRID_CELL_PX).abs() < f32::EPSILON);

        for (na, nb) in layout_a.nodes.iter().zip(layout_b.nodes.iter()) {
            assert!(na.x.is_finite() && na.y.is_finite() && na.radius.is_finite());
            assert_eq!(
                (&na.id, na.x.to_bits(), na.y.to_bits(), na.radius.to_bits()),
                (&nb.id, nb.x.to_bits(), nb.y.to_bits(), nb.radius.to_bits())
            );
        }

        // Hit-test every node at its exact center and verify miss far away.
        for (idx, node) in layout_a.nodes.iter().enumerate() {
            let hit_idx = layout_a.grid.hit_test(node.x, node.y, &layout_a.nodes, 0.0);
            assert_eq!(hit_idx, Some(idx), "grid hit mismatch for {}", node.id);

            let hit_node = layout_a.hit_test(node.x, node.y, 4.0);
            assert_eq!(hit_node.map(|n| n.id.as_str()), Some(node.id.as_str()));
        }

        assert!(layout_a.hit_test(99_999.0, 99_999.0, 4.0).is_none());
        assert!(layout_a.hit_test(f32::NAN, 0.0, 4.0).is_none());
        assert!(layout_a.hit_test(0.0, f32::INFINITY, 4.0).is_none());
    }

    #[test]
    fn vault_indexing_refuses_symlinks_and_caps_oversized_files() {
        let tmp = tempfile::tempdir().expect("tempdir");

        write_doc(
            tmp.path(),
            "wiki/real.md",
            "---\ntitle: \"Real Note\"\n---\n# Real Note\n",
        );

        // Oversized markdown (> 2 MiB) must be skipped safely without error.
        let oversized = format!(
            "---\ntitle: \"Huge\"\n---\n{}",
            "x".repeat((MAX_MARKDOWN_BYTES as usize) + 64)
        );
        write_doc(tmp.path(), "wiki/huge.md", &oversized);

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().expect("outside tempdir");
            write_doc(
                outside.path(),
                "secret.md",
                "---\ntitle: \"Secret\"\n---\n# Secret\n",
            );
            write_doc(
                outside.path(),
                "EvilAgent/AGENT.md",
                "---\nid: \"evil\"\nname: \"Evil\"\n---\n# Evil\n",
            );

            fs::create_dir_all(tmp.path().join("AI Team/Agents")).expect("mkdir agents");
            std::os::unix::fs::symlink(
                outside.path().join("secret.md"),
                tmp.path().join("wiki/linked.md"),
            )
            .expect("symlink file");
            std::os::unix::fs::symlink(
                outside.path().join("EvilAgent"),
                tmp.path().join("AI Team/Agents/EvilAgent"),
            )
            .expect("symlink dir");
        }

        let graph = LinkGraph::build(tmp.path()).expect("build graph");
        assert_eq!(graph.nodes.len(), 1);
        assert!(graph.node("wiki:real").is_some());
        assert!(graph.node("wiki:huge").is_none());
        assert!(graph.node("wiki:linked").is_none());
        assert!(graph.node("agent:evil").is_none());
    }

    #[test]
    fn rewrite_wikilinks_prevents_markdown_link_breakout_and_unresolved_injection() {
        let mut symbols = LinkSymbolTable::default();
        symbols.register(
            "agent:secretary",
            "Nova",
            "AI Team/Agents/Secretary/AGENT.md",
        );

        let resolved_attack = rewrite_wikilinks(
            "[[agent:secretary|click\\](javascript:alert(1))]]",
            &symbols,
        );
        assert_eq!(
            resolved_attack,
            "[click\\\\\\](javascript:alert(1))](clipnic://agent:secretary)"
        );

        let unresolved_attack =
            rewrite_wikilinks("[[missing|[Click](javascript:alert(1))]]", &symbols);
        assert_eq!(unresolved_attack, "\\[Click\\](javascript:alert(1))");

        let table_pipe = rewrite_wikilinks("[[agent:secretary|Col A|Col B<script>]]", &symbols);
        assert_eq!(
            table_pipe,
            "[Col A\\|Col Bscript](clipnic://agent:secretary)"
        );

        let unresolved_html = rewrite_wikilinks("[[missing|<img src=x>|cell]]", &symbols);
        assert_eq!(unresolved_html, "img src=x\\|cell");
        assert!(!unresolved_html.contains('<'));
        assert!(!unresolved_html.contains('>'));
    }

    #[test]
    fn utf8_multibyte_inputs_never_panic_in_strip_resolve_or_rewrite() {
        let mut symbols = LinkSymbolTable::default();
        let samples = [
            "\u{1f3ac}",
            "\u{00fc}\u{00fc}",
            "Caf\u{00e9} a",
            "a\u{65e5}\u{672c}\u{8a9e}",
        ];

        for sample in samples {
            assert_eq!(strip_md_suffix(sample), sample);
            let with_md = format!("{sample}.MD");
            assert_eq!(strip_md_suffix(&with_md), sample);
            assert!(symbols.resolve(sample).is_none());
            let wiki = format!("[[{sample}]]");
            assert_eq!(rewrite_wikilinks(&wiki, &symbols), sample);
        }

        symbols.register("wiki:cafe", "Caf\u{00e9} a", "wiki/cafe.md");
        assert_eq!(symbols.resolve("Caf\u{00e9} a"), Some("wiki:cafe"));
        assert_eq!(
            rewrite_wikilinks("[[Caf\u{00e9} a]]", &symbols),
            "[Caf\u{00e9} a](clipnic://wiki:cafe)"
        );
    }

    #[test]
    fn spatial_grid_hit_test_guards_dos_non_finite_and_f32_overflow() {
        let nodes = vec![
            LayoutNode {
                id: "agent:alpha".to_owned(),
                kind: HubNodeKind::Agent,
                x: 0.0,
                y: 0.0,
                radius: 12.0,
                degree: 1,
            },
            LayoutNode {
                id: "skill:beta".to_owned(),
                kind: HubNodeKind::Skill,
                x: 100.0,
                y: 0.0,
                radius: 12.0,
                degree: 1,
            },
            LayoutNode {
                id: "wiki:far".to_owned(),
                kind: HubNodeKind::Wiki,
                x: 5000.0,
                y: 5000.0,
                radius: 12.0,
                degree: 0,
            },
        ];
        let grid = SpatialGrid::build(&nodes, SPATIAL_GRID_CELL_PX);

        // Huge extra_hit_pad falls back to O(N) scan immediately instead of looping cells.
        assert_eq!(grid.hit_test(0.0, 0.0, &nodes, 1e9), Some(0));
        assert_eq!(grid.hit_test(100.0, 0.0, &nodes, 1e9), Some(1));

        // Non-finite inputs return None immediately.
        assert!(grid.hit_test(0.0, 0.0, &nodes, f32::INFINITY).is_none());
        assert!(grid.hit_test(0.0, 0.0, &nodes, f32::NAN).is_none());
        assert!(grid.hit_test(f32::INFINITY, 0.0, &nodes, 4.0).is_none());
        assert!(grid.hit_test(0.0, f32::NAN, &nodes, 4.0).is_none());

        // Huge coordinates never hang or produce false-positive hits from f32 dist_sq overflow.
        assert!(grid.hit_test(1e30, 1e30, &nodes, 4.0).is_none());
        assert!(grid.hit_test(1e30, 1e30, &nodes, 1e20).is_none());
        assert!(grid.hit_test(1e30, 1e30, &nodes, 1e30).is_none());

        // Empty grid returns None cleanly.
        let empty_grid = SpatialGrid::build(&[], SPATIAL_GRID_CELL_PX);
        assert!(empty_grid.hit_test(0.0, 0.0, &[], 10.0).is_none());
    }

    #[test]
    fn vault_root_symlink_is_refused_and_file_root_returns_empty() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_vault = tmp.path().join("real-vault");
        write_doc(
            &real_vault,
            "wiki/note.md",
            "---\ntitle: \"Note\"\n---\n# Note\n",
        );

        let plain_file = tmp.path().join("not-a-dir.md");
        fs::write(&plain_file, "# File").expect("write plain file");
        let empty = LinkGraph::build(&plain_file).expect("non-dir root returns empty graph");
        assert_eq!(empty.nodes.len(), 0);

        #[cfg(unix)]
        {
            let symlink_root = tmp.path().join("symlink-vault");
            std::os::unix::fs::symlink(&real_vault, &symlink_root).expect("symlink vault root");
            let err = LinkGraph::build(&symlink_root).expect_err("symlink vault root refused");
            assert!(matches!(
                err,
                VaultError::Core(vh_core::CoreError::PathConfined(_))
            ));
        }
    }

    #[test]
    fn duplicate_canonical_ids_stay_consistent_across_all_indices() {
        let tmp = tempfile::tempdir().expect("tempdir");

        write_doc(
            tmp.path(),
            "wiki/foo-bar.md",
            "---\ntitle: \"Hyphen Note\"\ntags: [\"hyphen-only\"]\n---\n# Hyphen Note\nSee [[wiki/target-a]].\n",
        );
        write_doc(
            tmp.path(),
            "wiki/foo_bar.md",
            "---\ntitle: \"Underscore Note\"\ntags: [\"underscore-only\"]\n---\n# Underscore Note\nSee [[wiki/target-b]].\n",
        );
        write_doc(
            tmp.path(),
            "wiki/target-a.md",
            "---\ntitle: \"Target A\"\n---\n# Target A\n",
        );
        write_doc(
            tmp.path(),
            "wiki/target-b.md",
            "---\ntitle: \"Target B\"\n---\n# Target B\n",
        );

        let graph = LinkGraph::build(tmp.path()).expect("build graph");

        assert_eq!(graph.nodes.len(), 3);
        assert_eq!(graph.nodes_of_kind(HubNodeKind::Wiki).len(), 3);

        let kept = graph.node("wiki:foo-bar").expect("canonical node kept");
        assert_eq!(kept.rel_path, "wiki/foo-bar.md");
        assert_eq!(kept.title, "Hyphen Note");
        assert_eq!(kept.tags, vec!["hyphen-only".to_owned()]);
        assert_eq!(
            graph.symbols.display_label("wiki:foo-bar"),
            Some("Hyphen Note")
        );

        assert_eq!(
            graph.nodes_with_tag("hyphen-only"),
            &["wiki:foo-bar".to_owned()]
        );
        assert_eq!(graph.nodes_with_tag("underscore-only").len(), 0);

        let out = graph.outgoing("wiki:foo-bar");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].target, "wiki:target-a");
        assert_eq!(graph.backlinks("wiki:target-a").len(), 1);
        assert_eq!(graph.backlinks("wiki:target-b").len(), 0);
    }

    #[test]
    fn empty_slug_ids_fallback_or_skip_malformed_entries() {
        let tmp = tempfile::tempdir().expect("tempdir");

        write_doc(
            tmp.path(),
            "AI Team/Agents/Valid Fallback/AGENT.md",
            "---\nid: \"---\"\nname: \"Fallback Agent\"\n---\n# Fallback Agent\n",
        );
        write_doc(
            tmp.path(),
            "AI Team/Agents/---/AGENT.md",
            "---\nid: \"---\"\nname: \"Broken Agent\"\n---\n# Broken Agent\n",
        );

        let graph = LinkGraph::build(tmp.path()).expect("build graph");
        assert_eq!(graph.nodes.len(), 1);
        assert!(graph.node("agent:valid-fallback").is_some());
        assert!(graph.node("agent:").is_none());
    }

    #[test]
    fn mask_protected_regions_preserves_offsets_and_blocks_all_non_prose_links() {
        let doc = "\
Real link [[wiki/real-top]] and price $5 to $10 with [[wiki/after-currency]].
Inline `[[wiki/in-inline-code]]` and double `` `[[wiki/in-double-ticks]]` `` here.
Inline math $x + [[wiki/in-inline-math]]$ and escaped \\$ keeps [[wiki/after-escaped-dollar]].
Display math:
$$
a = [[wiki/in-display-math]] + b
$$
HTML comment <!-- [[wiki/in-html-comment]] --> and Obsidian %% [[wiki/in-obsidian-comment]] %%.
Escaped \\[[wiki/escaped-link]] stays ignored.

    [[wiki/in-indented-code-block]]

Paragraph line
    [[wiki/indented-continuation-is-prose]]

```rust
let ignored = \"[[wiki/in-backtick-fence]]\";
```
~~~~markdown
Also ignored: [[wiki/in-tilde-fence]]
~~~
still inside 4-tilde fence [[wiki/still-in-tilde-fence]]
~~~~
UTF-8 caf\u{00e9} <!-- caf\u{00e9} [[wiki/in-utf8-comment]] --> [[wiki/real-bottom]].
";

        let masked = mask_protected_regions(doc);
        assert_eq!(masked.len(), doc.len(), "byte length must match exactly");
        assert_eq!(
            masked.lines().count(),
            doc.lines().count(),
            "line count must match exactly"
        );

        let targets = extract_wikilink_targets(doc);
        assert_eq!(
            targets,
            vec![
                "wiki/real-top".to_owned(),
                "wiki/after-currency".to_owned(),
                "wiki/after-escaped-dollar".to_owned(),
                "wiki/indented-continuation-is-prose".to_owned(),
                "wiki/real-bottom".to_owned(),
            ]
        );

        let mut symbols = LinkSymbolTable::default();
        symbols.register("wiki:real-top", "Real Top", "wiki/real-top.md");
        symbols.register(
            "wiki:in-html-comment",
            "In Html Comment",
            "wiki/in-html-comment.md",
        );
        symbols.register(
            "wiki:in-obsidian-comment",
            "In Obsidian Comment",
            "wiki/in-obsidian-comment.md",
        );
        symbols.register(
            "wiki:in-inline-math",
            "In Inline Math",
            "wiki/in-inline-math.md",
        );
        symbols.register(
            "wiki:in-indented-code-block",
            "Indented Code",
            "wiki/in-indented-code-block.md",
        );

        let rewritten = rewrite_wikilinks(doc, &symbols);
        assert!(rewritten.contains("[Real Top](clipnic://wiki:real-top)"));
        assert!(rewritten.contains("<!-- [[wiki/in-html-comment]] -->"));
        assert!(rewritten.contains("%% [[wiki/in-obsidian-comment]] %%"));
        assert!(rewritten.contains("$x + [[wiki/in-inline-math]]$"));
        assert!(rewritten.contains("    [[wiki/in-indented-code-block]]"));
        assert!(rewritten.contains("\\[[wiki/escaped-link]]"));
    }

    #[test]
    fn pagerank_handles_dangling_nodes_and_ranks_hubs_highest() {
        let tmp = tempfile::tempdir().expect("tempdir");

        write_doc(
            tmp.path(),
            "wiki/hub.md",
            "---\ntitle: \"Hub\"\n---\n# Hub\nDangling sink note.\n",
        );
        write_doc(
            tmp.path(),
            "wiki/a.md",
            "---\ntitle: \"A\"\n---\n# A\nLinks to [[wiki/hub]].\n",
        );
        write_doc(
            tmp.path(),
            "wiki/b.md",
            "---\ntitle: \"B\"\n---\n# B\nLinks to [[wiki/hub]] and [[wiki/a]].\n",
        );
        write_doc(
            tmp.path(),
            "wiki/c.md",
            "---\ntitle: \"C\"\n---\n# C\nLinks to [[wiki/hub]].\n",
        );

        let graph = LinkGraph::build(tmp.path()).expect("build graph");
        let pr = graph.pagerank_default();
        assert_eq!(pr.len(), 4);

        let total: f64 = pr.values().sum();
        assert!(
            (total - 1.0).abs() < 1e-6,
            "pagerank must sum to ~1.0, got {total}"
        );

        let hub_score = pr["wiki:hub"];
        let a_score = pr["wiki:a"];
        let b_score = pr["wiki:b"];
        let c_score = pr["wiki:c"];
        assert!(hub_score > a_score);
        assert!(a_score > b_score);
        assert!((b_score - c_score).abs() < 1e-9);

        // Empty graph returns empty map.
        let empty = LinkGraph::default();
        assert!(empty.pagerank_default().is_empty());
    }

    #[test]
    fn graph_neighbors_resolves_vault_uri_and_returns_one_and_two_hop_bridges() {
        let tmp = tempfile::tempdir().expect("tempdir");

        write_doc(
            tmp.path(),
            "wiki/root.md",
            "---\ntitle: \"Root\"\n---\n# Root\nSee [[wiki/mid]].\n",
        );
        write_doc(
            tmp.path(),
            "wiki/mid.md",
            "---\ntitle: \"Mid\"\n---\n# Mid\nSee [[wiki/leaf]].\n",
        );
        write_doc(
            tmp.path(),
            "wiki/leaf.md",
            "---\ntitle: \"Leaf\"\n---\n# Leaf\nEnd.\n",
        );
        write_doc(
            tmp.path(),
            "wiki/caller.md",
            "---\ntitle: \"Caller\"\n---\n# Caller\nPoints to [[wiki/root]].\n",
        );
        write_doc(
            tmp.path(),
            "wiki/upstream.md",
            "---\ntitle: \"Upstream\"\n---\n# Upstream\nPoints to [[wiki/caller]].\n",
        );

        let graph = LinkGraph::build(tmp.path()).expect("build graph");

        // Resolve via vault:// URI with heading fragment and depth clamped to 2.
        let res = graph
            .graph_neighbors("vault://wiki/root.md#intro", 5, NeighborDirection::Both)
            .expect("resolve vault URI");
        assert_eq!(res.node_id, "wiki:root");
        assert_eq!(res.depth, 2);
        assert_eq!(res.direction, NeighborDirection::Both);
        assert_eq!(res.backlinks.len(), 1);
        assert_eq!(res.backlinks[0].id, "wiki:caller");
        assert_eq!(res.backlinks[0].hop, 1);
        assert_eq!(res.outlinks.len(), 1);
        assert_eq!(res.outlinks[0].id, "wiki:mid");
        assert_eq!(res.outlinks[0].hop, 1);

        let bridge_ids: Vec<&str> = res.two_hop_bridges.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(bridge_ids, vec!["wiki:leaf", "wiki:upstream"]);
        assert!(
            res.two_hop_bridges
                .iter()
                .all(|b| b.hop == 2 && b.via.is_some())
        );

        // Direction::Out with depth=2 only follows outgoing chain root -> mid -> leaf.
        let out_only = graph
            .graph_neighbors("wiki:root", 2, NeighborDirection::Out)
            .expect("resolve canonical id");
        assert!(out_only.backlinks.is_empty());
        assert_eq!(out_only.outlinks.len(), 1);
        assert_eq!(out_only.two_hop_bridges.len(), 1);
        assert_eq!(out_only.two_hop_bridges[0].id, "wiki:leaf");
        assert_eq!(out_only.two_hop_bridges[0].via.as_deref(), Some("wiki:mid"));

        // Depth 0 clamps to 1 and produces no two-hop bridges.
        let depth_one = graph
            .graph_neighbors("wiki/root.md", 0, NeighborDirection::In)
            .expect("resolve rel path");
        assert_eq!(depth_one.depth, 1);
        assert_eq!(depth_one.backlinks.len(), 1);
        assert!(depth_one.outlinks.is_empty());
        assert!(depth_one.two_hop_bridges.is_empty());
    }
}
