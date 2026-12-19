//! Unified Brain & Team Hub shell (`List | Graph` mode switcher, `Agents | Skills | Workflows |
//! Wiki & Brains` sub-tabs, 32-step Back stack, clickable `[[wikilink]]` routing, Backlinks /
//! Related footer, and background off-thread vault graph/doc loading).

use crate::assets::icon_svg;
use crate::state::{NavSection, StudioApp};
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::{
    borderless_pill, card_surface, normalize_us_english, open_external_https_url, primary_button,
    quiet_dot_badge, quiet_meta_chip, render_markdown_block_with_links, scrollable_pane,
    strip_leading_h1, subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use vh_core::AgentId;
use vh_vault::{
    AgentLinks, AiRoleContract, BrainNoteEntry, GraphLayout, GraphNode, HubNodeKind, LinkGraph,
    StudioSkill, StudioWorkflow,
};

use super::ai_team::{render_agent_detail, render_agents_list};
use super::graph_canvas::{GraphPalette, GraphViewState, render_graph_canvas_pane};
use super::workflows::{render_workflow_detail, render_workflows_list};

pub(super) const MAX_HUB_HISTORY: usize = 32;
const MAX_ASYNC_DOC_CACHE: usize = 96;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum HubMode {
    #[default]
    List,
    Graph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum HubTab {
    Agents,
    Skills,
    Workflows,
    #[default]
    Wiki,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum HubSelection {
    Agent(String),
    Skill(String),
    Workflow(String),
    Wiki(String),
    Node(String),
}

/// Bounded 32-step Back history stack for cross-tab and wikilink navigation.
#[derive(Debug, Clone, Default)]
pub(super) struct HubHistory {
    entries: Vec<HubSelection>,
}

impl HubHistory {
    pub(super) fn push(&mut self, item: HubSelection) {
        if self.entries.last() == Some(&item) {
            return;
        }
        self.entries.push(item);
        if self.entries.len() > MAX_HUB_HISTORY {
            let excess = self.entries.len() - MAX_HUB_HISTORY;
            self.entries.drain(0..excess);
        }
    }

    pub(super) fn pop(&mut self) -> Option<HubSelection> {
        self.entries.pop()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Parsed target of a rewritten `clipnic://<node-id>[#<heading-slug>]` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VhpLinkTarget {
    pub node_id: String,
    pub heading: Option<String>,
}

pub(super) fn parse_vhp_link(raw_url: &str) -> Option<VhpLinkTarget> {
    let trimmed = raw_url.trim();
    let rest = trimmed
        .strip_prefix("clipnic://")
        .or_else(|| trimmed.strip_prefix("vhp://"))?;
    if rest.is_empty() {
        return None;
    }
    let (node_part, heading_part) = match rest.split_once('#') {
        Some((node, heading)) => (
            node.trim(),
            Some(heading.trim())
                .filter(|h| !h.is_empty())
                .map(ToOwned::to_owned),
        ),
        None => (rest.trim(), None),
    };
    if node_part.is_empty() {
        return None;
    }
    Some(VhpLinkTarget {
        node_id: node_part.to_owned(),
        heading: heading_part,
    })
}

#[derive(Debug, Clone)]
pub(super) enum DocCacheEntry {
    Loaded(String),
    Unavailable,
}

/// View-local cached state for the unified Brain & Team Hub.
#[derive(Default)]
pub(super) struct BrainHubState {
    pub mode: HubMode,
    pub active_tab: HubTab,
    pub last_entry_section: Option<NavSection>,
    pub history: HubHistory,
    pub selected_node_id: Option<String>,
    pub active_custom_node: Option<String>,
    pub graph_view: GraphViewState,
    // Off-thread vault graph, layout, and agent-links cache keyed by vault root.
    pub indexed_root: Option<PathBuf>,
    pub indexing_in_flight: bool,
    pub graph: Option<Arc<LinkGraph>>,
    pub layout: Option<Arc<GraphLayout>>,
    pub agent_links: HashMap<String, AgentLinks>,
    // Bounded off-thread markdown cache for uncached wiki notes and graph nodes.
    pub doc_bodies: HashMap<PathBuf, DocCacheEntry>,
    pub doc_order: VecDeque<PathBuf>,
    pub doc_loading: HashSet<PathBuf>,
}

static HUB_STATE: OnceLock<Mutex<BrainHubState>> = OnceLock::new();

pub(super) fn hub_state() -> &'static Mutex<BrainHubState> {
    HUB_STATE.get_or_init(|| Mutex::new(BrainHubState::default()))
}

pub(super) fn slugify_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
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

pub(super) fn kind_dot_color(kind: HubNodeKind, is_dark: bool) -> Hsla {
    let gp = GraphPalette::for_palette(Palette::for_mode(is_dark), is_dark);
    gp.kind_color(kind)
}

pub(super) fn canonical_node_id_for_agent(
    role: &AiRoleContract,
    graph: Option<&LinkGraph>,
) -> String {
    let candidate = format!("agent:{}", slugify_key(&role.id));
    if let Some(g) = graph {
        if g.node(&candidate).is_some() {
            return candidate;
        }
        if let Some(id) = g
            .symbols
            .resolve(&role.id)
            .or_else(|| g.symbols.resolve(&role.role_dir))
            .or_else(|| g.symbols.resolve(&role.name))
        {
            return id.to_owned();
        }
    }
    candidate
}

pub(super) fn canonical_node_id_for_skill(
    skill: &StudioSkill,
    graph: Option<&LinkGraph>,
) -> String {
    let candidate = format!("skill:{}", slugify_key(&skill.name));
    if let Some(g) = graph {
        if g.node(&candidate).is_some() {
            return candidate;
        }
        if let Some(id) = g.symbols.resolve(&skill.name) {
            return id.to_owned();
        }
    }
    candidate
}

pub(super) fn canonical_node_id_for_workflow(
    wf: &StudioWorkflow,
    graph: Option<&LinkGraph>,
) -> String {
    let candidate = format!("workflow:{}", slugify_key(&wf.id));
    if let Some(g) = graph {
        if g.node(&candidate).is_some() {
            return candidate;
        }
        if let Some(id) = g
            .symbols
            .resolve(&wf.id)
            .or_else(|| g.symbols.resolve(&wf.title))
        {
            return id.to_owned();
        }
    }
    candidate
}

pub(super) fn canonical_node_id_for_wiki(
    note: &BrainNoteEntry,
    graph: Option<&LinkGraph>,
) -> String {
    if let Some(g) = graph {
        if let Some(id) = g
            .symbols
            .resolve(&note.rel_path)
            .or_else(|| g.symbols.resolve(&note.title))
        {
            return id.to_owned();
        }
        for node in g.nodes.values() {
            if node.rel_path.eq_ignore_ascii_case(&note.rel_path) {
                return node.id.clone();
            }
        }
    }
    format!("wiki:{}", slugify_key(&note.rel_path))
}

type HubIndexSnapshot = (
    Option<Arc<LinkGraph>>,
    Option<Arc<GraphLayout>>,
    HashMap<String, AgentLinks>,
    bool,
);

/// Ensures the vault `LinkGraph`, `GraphLayout`, and `AgentLinks` are built on a background
/// thread, never blocking `render()`.
fn ensure_hub_index_loaded(app: &StudioApp, cx: &mut Context<StudioApp>) -> HubIndexSnapshot {
    let vault_root = app.vault.root().to_path_buf();
    let should_spawn = {
        let mut st = hub_state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root_matches = st.indexed_root.as_deref() == Some(vault_root.as_path());
        if root_matches && (st.graph.is_some() || st.indexing_in_flight) {
            return (
                st.graph.clone(),
                st.layout.clone(),
                st.agent_links.clone(),
                st.indexing_in_flight,
            );
        }
        st.indexed_root = Some(vault_root.clone());
        st.indexing_in_flight = true;
        st.graph = None;
        st.layout = None;
        st.agent_links.clear();
        st.doc_bodies.clear();
        st.doc_order.clear();
        st.doc_loading.clear();
        st.graph_view.camera_initialized = false;
        true
    };

    if should_spawn {
        cx.spawn(async move |weak, cx| {
            let root_bg = vault_root.clone();
            let (graph, layout, links) = cx
                .background_executor()
                .spawn(async move {
                    let g = LinkGraph::build(&root_bg).unwrap_or_default();
                    let l = GraphLayout::build_from_index(&g);
                    let agent_links = vh_vault::load_all_agent_links(&root_bg);
                    (Arc::new(g), Arc::new(l), agent_links)
                })
                .await;

            {
                let mut st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if st.indexed_root.as_deref() == Some(vault_root.as_path()) {
                    st.graph = Some(graph);
                    st.layout = Some(layout);
                    let mut map = HashMap::new();
                    for item in links {
                        let id_key = item.agent_id.to_ascii_lowercase();
                        let folder_key = slugify_key(&item.role_folder);
                        if !folder_key.is_empty() && folder_key != id_key {
                            map.insert(folder_key, item.clone());
                        }
                        map.insert(id_key, item);
                    }
                    st.agent_links = map;
                    st.indexing_in_flight = false;
                }
            }

            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    (None, None, HashMap::new(), true)
}

fn read_vault_doc_bounded(vault_root: &Path, full_path: &Path) -> Option<String> {
    const MAX_BYTES: u64 = 2 * 1024 * 1024;
    let canon_root = std::fs::canonicalize(vault_root).ok()?;
    let meta = std::fs::symlink_metadata(full_path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let canon_file = std::fs::canonicalize(full_path).ok()?;
    if !canon_file.starts_with(&canon_root) {
        return None;
    }
    let file = std::fs::File::open(&canon_file).ok()?;
    let mut limited = file.take(MAX_BYTES);
    let mut bytes = Vec::new();
    limited.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Returns cached markdown body for `rel_path`, or schedules an off-thread read so
/// `render()` never performs blocking disk I/O. Failed/unavailable reads are cached
/// as `DocCacheEntry::Unavailable` to prevent infinite retry loops.
fn resolve_or_load_vault_doc(
    app: &StudioApp,
    rel_path: &str,
    cx: &mut Context<StudioApp>,
) -> Option<String> {
    let full_path = app.vault.root().join(rel_path);
    if let Some(cached) = app.cached_knowledge_doc(&full_path) {
        return Some(cached.to_owned());
    }

    let needs_spawn = {
        let mut st = hub_state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = st.doc_bodies.get(&full_path) {
            return match entry {
                DocCacheEntry::Loaded(body) => Some(body.clone()),
                DocCacheEntry::Unavailable => {
                    Some("This vault note could not be loaded safely from disk.".to_owned())
                }
            };
        }
        if st.doc_loading.contains(&full_path) {
            false
        } else {
            st.doc_loading.insert(full_path.clone());
            true
        }
    };

    if needs_spawn {
        let vault_root = app.vault.root().to_path_buf();
        let target_path = full_path;
        cx.spawn(async move |weak, cx| {
            let root_bg = vault_root.clone();
            let path_bg = target_path.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move { read_vault_doc_bounded(&root_bg, &path_bg) })
                .await;

            {
                let mut st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                st.doc_loading.remove(&target_path);
                let cache_entry = match loaded {
                    Some(body) => DocCacheEntry::Loaded(body),
                    None => DocCacheEntry::Unavailable,
                };
                if !st.doc_bodies.contains_key(&target_path) {
                    st.doc_order.push_back(target_path.clone());
                }
                st.doc_bodies.insert(target_path, cache_entry);
                while st.doc_order.len() > MAX_ASYNC_DOC_CACHE {
                    if let Some(oldest) = st.doc_order.pop_front() {
                        st.doc_bodies.remove(&oldest);
                    }
                }
            }

            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    None
}

fn current_hub_selection(app: &StudioApp, st: &BrainHubState) -> Option<HubSelection> {
    if let Some(custom_id) = st.active_custom_node.as_ref() {
        return Some(HubSelection::Node(custom_id.clone()));
    }
    match st.active_tab {
        HubTab::Agents => app
            .ai_roles
            .get(app.selected_role_idx)
            .map(|r| HubSelection::Agent(r.id.clone())),
        HubTab::Skills => app
            .skills
            .get(app.selected_skill_idx)
            .map(|s| HubSelection::Skill(s.name.clone())),
        HubTab::Workflows => app
            .workflows
            .get(app.selected_workflow_idx)
            .map(|w| HubSelection::Workflow(w.id.clone())),
        HubTab::Wiki => app
            .brain_notes
            .get(app.selected_wiki_idx)
            .map(|n| HubSelection::Wiki(n.rel_path.clone())),
    }
}

pub(super) fn push_current_to_history(app: &StudioApp) {
    let mut st = hub_state()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(sel) = current_hub_selection(app, &st) {
        st.history.push(sel);
    }
}

fn find_role_index(app: &StudioApp, token: &str) -> Option<usize> {
    let norm = slugify_key(token.strip_prefix("agent:").unwrap_or(token));
    let trimmed = token.trim();
    app.ai_roles.iter().position(|role| {
        role.id.eq_ignore_ascii_case(trimmed)
            || slugify_key(&role.id) == norm
            || role.name.eq_ignore_ascii_case(trimmed)
            || slugify_key(&role.name) == norm
            || role.role_dir.eq_ignore_ascii_case(trimmed)
            || slugify_key(&role.role_dir) == norm
    })
}

fn find_skill_index(app: &StudioApp, token: &str) -> Option<usize> {
    let stripped = token
        .trim()
        .strip_prefix("skill:")
        .unwrap_or(token.trim())
        .trim_start_matches('/');
    let norm = slugify_key(stripped);
    let path_stem = stripped
        .strip_prefix("Skills/")
        .and_then(|rest| rest.split('/').next())
        .map(slugify_key);
    app.skills.iter().position(|sk| {
        sk.name.eq_ignore_ascii_case(stripped)
            || slugify_key(&sk.name) == norm
            || path_stem.as_deref() == Some(slugify_key(&sk.name).as_str())
    })
}

fn find_workflow_index(app: &StudioApp, token: &str) -> Option<usize> {
    let stripped = token.trim().strip_prefix("workflow:").unwrap_or(token.trim());
    let norm = slugify_key(stripped);
    let stem = stripped
        .rsplit('/')
        .next()
        .unwrap_or(stripped)
        .trim_end_matches(".md");
    let stem_norm = slugify_key(stem);
    app.workflows.iter().position(|wf| {
        wf.id.eq_ignore_ascii_case(stripped)
            || wf.id.eq_ignore_ascii_case(stem)
            || slugify_key(&wf.id) == norm
            || slugify_key(&wf.id) == stem_norm
            || wf.title.eq_ignore_ascii_case(stripped)
    })
}

fn find_wiki_index(app: &StudioApp, token: &str, rel_path_hint: Option<&str>) -> Option<usize> {
    let trimmed = token.trim();
    let norm_token = trimmed.trim_end_matches(".md");
    app.brain_notes.iter().position(|note| {
        if let Some(rp) = rel_path_hint
            && note.rel_path.eq_ignore_ascii_case(rp)
        {
            return true;
        }
        let note_no_ext = note.rel_path.trim_end_matches(".md");
        note.rel_path.eq_ignore_ascii_case(trimmed)
            || note_no_ext.eq_ignore_ascii_case(norm_token)
            || note.title.eq_ignore_ascii_case(trimmed)
            || note_no_ext
                .rsplit('/')
                .next()
                .is_some_and(|stem| stem.eq_ignore_ascii_case(norm_token))
    })
}

/// Navigates the Brain & Team Hub to a target graph node ID, raw path, or alias,
/// optionally pushing the previous selection onto the 32-step Back stack.
pub(super) fn navigate_to_graph_node(
    app: &mut StudioApp,
    raw_target: &str,
    push_history: bool,
    cx: &mut Context<StudioApp>,
) {
    let trimmed = raw_target.trim();
    if trimmed.is_empty() {
        return;
    }

    let (resolved_node, prev_sel) = {
        let st = hub_state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let prev = current_hub_selection(app, &st);
        let node = st.graph.as_ref().and_then(|g| {
            g.node(trimmed)
                .or_else(|| g.symbols.resolve(trimmed).and_then(|id| g.node(id)))
                .cloned()
        });
        (node, prev)
    };

    let mut navigated = false;
    let mut next_tab: Option<HubTab> = None;
    let mut next_selected_node_id: Option<String> = None;
    let mut next_custom_node: Option<String> = None;

    if let Some(node) = resolved_node {
        next_selected_node_id = Some(node.id.clone());
        match node.kind {
            HubNodeKind::Agent => {
                if let Some(idx) = find_role_index(app, &node.id)
                    .or_else(|| find_role_index(app, &node.title))
                {
                    app.selected_role_idx = idx;
                    next_tab = Some(HubTab::Agents);
                    navigated = true;
                } else {
                    next_custom_node = Some(node.id);
                    navigated = true;
                }
            }
            HubNodeKind::Skill => {
                if let Some(idx) = find_skill_index(app, &node.id)
                    .or_else(|| find_skill_index(app, &node.rel_path))
                {
                    app.selected_skill_idx = idx;
                    app.selected_library_tab = 1;
                    next_tab = Some(HubTab::Skills);
                    navigated = true;
                } else {
                    next_custom_node = Some(node.id);
                    navigated = true;
                }
            }
            HubNodeKind::Workflow => {
                if let Some(idx) = find_workflow_index(app, &node.id)
                    .or_else(|| find_workflow_index(app, &node.rel_path))
                {
                    app.selected_workflow_idx = idx;
                    next_tab = Some(HubTab::Workflows);
                    navigated = true;
                } else {
                    next_custom_node = Some(node.id);
                    navigated = true;
                }
            }
            HubNodeKind::Wiki => {
                if let Some(idx) = find_wiki_index(app, &node.title, Some(&node.rel_path)) {
                    app.selected_wiki_idx = idx;
                    app.selected_library_tab = 0;
                    next_tab = Some(HubTab::Wiki);
                    navigated = true;
                } else {
                    next_tab = Some(HubTab::Wiki);
                    next_custom_node = Some(node.id);
                    navigated = true;
                }
            }
            HubNodeKind::Project | HubNodeKind::Conversation => {
                next_custom_node = Some(node.id);
                navigated = true;
            }
        }
    } else if let Some(idx) = find_role_index(app, trimmed) {
        app.selected_role_idx = idx;
        next_tab = Some(HubTab::Agents);
        next_selected_node_id = Some(format!("agent:{}", slugify_key(&app.ai_roles[idx].id)));
        navigated = true;
    } else if let Some(idx) = find_skill_index(app, trimmed) {
        app.selected_skill_idx = idx;
        app.selected_library_tab = 1;
        next_tab = Some(HubTab::Skills);
        next_selected_node_id = Some(format!("skill:{}", slugify_key(&app.skills[idx].name)));
        navigated = true;
    } else if let Some(idx) = find_workflow_index(app, trimmed) {
        app.selected_workflow_idx = idx;
        next_tab = Some(HubTab::Workflows);
        next_selected_node_id = Some(format!("workflow:{}", slugify_key(&app.workflows[idx].id)));
        navigated = true;
    } else if let Some(idx) = find_wiki_index(app, trimmed, None) {
        app.selected_wiki_idx = idx;
        app.selected_library_tab = 0;
        next_tab = Some(HubTab::Wiki);
        next_selected_node_id = Some(format!(
            "wiki:{}",
            slugify_key(&app.brain_notes[idx].rel_path)
        ));
        navigated = true;
    }

    if navigated {
        {
            let mut st = hub_state()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if push_history && let Some(prev) = prev_sel {
                st.history.push(prev);
            }
            if let Some(tab) = next_tab {
                st.active_tab = tab;
            }
            st.selected_node_id = next_selected_node_id;
            st.active_custom_node = next_custom_node;
        }
        cx.notify();
    } else {
        app.show_notice(format!("Link target not found in vault: {trimmed}"));
        cx.notify();
    }
}

fn navigate_back(app: &mut StudioApp, cx: &mut Context<StudioApp>) {
    let prev = {
        let mut st = hub_state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        st.history.pop()
    };
    let Some(sel) = prev else {
        return;
    };

    match sel {
        HubSelection::Agent(id) => {
            if let Some(idx) = find_role_index(app, &id) {
                app.selected_role_idx = idx;
            }
            let mut st = hub_state()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            st.active_tab = HubTab::Agents;
            st.active_custom_node = None;
            let next_id = app
                .ai_roles
                .get(app.selected_role_idx)
                .map(|r| canonical_node_id_for_agent(r, st.graph.as_deref()));
            st.selected_node_id = next_id;
        }
        HubSelection::Skill(name) => {
            if let Some(idx) = find_skill_index(app, &name) {
                app.selected_skill_idx = idx;
                app.selected_library_tab = 1;
            }
            let mut st = hub_state()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            st.active_tab = HubTab::Skills;
            st.active_custom_node = None;
            let next_id = app
                .skills
                .get(app.selected_skill_idx)
                .map(|s| canonical_node_id_for_skill(s, st.graph.as_deref()));
            st.selected_node_id = next_id;
        }
        HubSelection::Workflow(id) => {
            if let Some(idx) = find_workflow_index(app, &id) {
                app.selected_workflow_idx = idx;
            }
            let mut st = hub_state()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            st.active_tab = HubTab::Workflows;
            st.active_custom_node = None;
            let next_id = app
                .workflows
                .get(app.selected_workflow_idx)
                .map(|w| canonical_node_id_for_workflow(w, st.graph.as_deref()));
            st.selected_node_id = next_id;
        }
        HubSelection::Wiki(rel_path) => {
            if let Some(idx) = find_wiki_index(app, &rel_path, Some(&rel_path)) {
                app.selected_wiki_idx = idx;
                app.selected_library_tab = 0;
            }
            let mut st = hub_state()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            st.active_tab = HubTab::Wiki;
            st.active_custom_node = None;
            let next_id = app
                .brain_notes
                .get(app.selected_wiki_idx)
                .map(|n| canonical_node_id_for_wiki(n, st.graph.as_deref()));
            st.selected_node_id = next_id;
        }
        HubSelection::Node(node_id) => {
            navigate_to_graph_node(app, &node_id, false, cx);
            return;
        }
    }
    cx.notify();
}

/// Strips duplicate H1 and repeated leading description, then rewrites `[[wikilinks]]`
/// into clickable `clipnic://<node-id>` links when the graph symbol table is ready.
pub(super) fn prepare_hub_markdown(
    raw: &str,
    title: &str,
    description: Option<&str>,
    graph: Option<&LinkGraph>,
) -> String {
    let stripped = vh_vault::strip_duplicate_h1_and_description(raw, title, description);
    let deduped = strip_leading_h1(&stripped);
    if let Some(g) = graph {
        vh_vault::rewrite_wikilinks(&deduped, &g.symbols)
    } else {
        deduped
    }
}

/// Normalizes British spelling (`Colourist`, `Favourite`, `Licence`) in Markdown prose
/// while leaving `](...)` link destinations untouched so `clipnic://` and `https://` targets
/// stay verbatim.
fn normalize_markdown_display_us_english(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(open_idx) = rest.find("](") {
        let (before, after_open) = rest.split_at(open_idx + 2);
        out.push_str(&normalize_us_english(before));
        if let Some(close_idx) = after_open.find(')') {
            let (target, tail) = after_open.split_at(close_idx + 1);
            out.push_str(target);
            rest = tail;
        } else {
            out.push_str(after_open);
            return out;
        }
    }
    out.push_str(&normalize_us_english(rest));
    out
}

/// Shared Markdown block renderer for all Hub detail panes: handles deduplicated H1s,
/// clickable `clipnic://` vault wikilinks, Obsidian callouts, GFM tables, and safe `https://` links.
pub(super) fn render_hub_markdown(
    id: impl Into<ElementId>,
    raw: &str,
    title: &str,
    description: Option<&str>,
    graph: Option<&Arc<LinkGraph>>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let prepared = normalize_markdown_display_us_english(&prepare_hub_markdown(
        raw,
        title,
        description,
        graph.map(Arc::as_ref),
    ));
    let weak_app = cx.weak_entity();
    render_markdown_block_with_links(id, prepared, p, move |url, _ev, _window, cx| {
        let url_str = url.as_str();
        if let Some(target) = parse_vhp_link(url_str) {
            let _ = weak_app.update(cx, |this, cx| {
                navigate_to_graph_node(this, &target.node_id, true, cx);
                if let Some(ref heading) = target.heading {
                    this.show_notice(format!("Opened {} (#{heading})", target.node_id));
                }
            });
        } else if let Err(err) = open_external_https_url(url_str) {
            let _ = weak_app.update(cx, |this, cx| {
                this.show_notice(err);
                cx.notify();
            });
        }
    })
}

/// Shared Backlinks (`Used By`) and `Related` footer section for any vault node.
pub(super) fn render_backlinks_and_related(
    node_id: &str,
    graph: Option<&Arc<LinkGraph>>,
    is_dark: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Option<Div> {
    let graph = graph?;
    let mut seen_backlinks = HashSet::new();
    let backlinks: Vec<GraphNode> = graph
        .backlinks(node_id)
        .iter()
        .filter_map(|edge| {
            if seen_backlinks.insert(edge.source.as_str()) {
                graph.node(&edge.source).cloned()
            } else {
                None
            }
        })
        .take(12)
        .collect();

    let related: Vec<GraphNode> = graph
        .related_nodes(node_id, 10)
        .into_iter()
        .filter(|n| !seen_backlinks.contains(n.id.as_str()))
        .take(10)
        .cloned()
        .collect();

    let tags: Vec<String> = graph
        .node(node_id)
        .map_or_else(Vec::new, |n| n.tags.clone());

    if backlinks.is_empty() && related.is_empty() && tags.is_empty() {
        return None;
    }

    let mut container = div()
        .flex_shrink_0()
        .w_full()
        .pt(px(14.0))
        .border_t_1()
        .border_color(p.hairline)
        .v_flex()
        .gap(px(12.0));

    if !backlinks.is_empty() {
        container = container.child(
            div()
                .v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_medium()
                        .text_color(p.text_muted)
                        .child(format!("Used By ({})", backlinks.len())),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(backlinks.into_iter().enumerate().map(|(i, target)| {
                            render_node_jump_pill(
                                SharedString::from(format!("hub-backlink-{node_id}-{i}")),
                                &target,
                                is_dark,
                                p,
                                cx,
                            )
                        })),
                ),
        );
    }

    if !related.is_empty() {
        container = container.child(
            div()
                .v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_medium()
                        .text_color(p.text_muted)
                        .child(format!("Related ({})", related.len())),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(related.into_iter().enumerate().map(|(i, target)| {
                            render_node_jump_pill(
                                SharedString::from(format!("hub-related-{node_id}-{i}")),
                                &target,
                                is_dark,
                                p,
                                cx,
                            )
                        })),
                ),
        );
    }

    if !tags.is_empty() {
        container = container.child(
            div()
                .h_flex()
                .flex_wrap()
                .gap(px(5.0))
                .children(tags.into_iter().take(12).map(|tag| {
                    quiet_meta_chip(format!("#{tag}"), p)
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                })),
        );
    }

    Some(container)
}

fn render_node_jump_pill(
    id: SharedString,
    node: &GraphNode,
    is_dark: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let target_id = node.id.clone();
    let dot = kind_dot_color(node.kind, is_dark);
    div()
        .id(id)
        .h_flex()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .bg(p.surface_subtle)
        .cursor_pointer()
        .hover(move |s| s.bg(p.surface_hover))
        .on_click(cx.listener(move |this, _, _w, cx| {
            navigate_to_graph_node(this, &target_id, true, cx);
        }))
        .child(div().size(px(6.0)).rounded_full().bg(dot).flex_shrink_0())
        .child(
            div()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child(normalize_us_english(&node.title)),
        )
}

/// Public entry point for `NavSection::Library` (delegates to the unified Brain & Team Hub).
pub fn render_library_view(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let default_tab = if app.selected_library_tab == 1 {
        HubTab::Skills
    } else {
        HubTab::Wiki
    };
    render_brain_hub(app, NavSection::Library, default_tab, p, cx)
}

/// Unified Brain & Team Hub shell shared by `render_ai_team_view`, `render_library_view`,
/// and `render_workflows_view`.
pub(super) fn render_brain_hub(
    app: &StudioApp,
    entry_section: NavSection,
    default_tab: HubTab,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let (graph, layout, agent_links, indexing) = ensure_hub_index_loaded(app, cx);

    // Sync initial tab cleanly whenever entering from a different sidebar NavSection.
    let (mode, active_tab, history_len, selected_node_id, active_custom_node) = {
        let mut st = hub_state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if st.last_entry_section != Some(entry_section) {
            st.last_entry_section = Some(entry_section);
            st.active_tab = default_tab;
            st.active_custom_node = None;
        }
        let sel_id = st.selected_node_id.clone().or_else(|| {
            let g_ref = graph.as_deref();
            match st.active_tab {
                HubTab::Agents => app
                    .ai_roles
                    .get(app.selected_role_idx)
                    .map(|r| canonical_node_id_for_agent(r, g_ref)),
                HubTab::Skills => app
                    .skills
                    .get(app.selected_skill_idx)
                    .map(|s| canonical_node_id_for_skill(s, g_ref)),
                HubTab::Workflows => app
                    .workflows
                    .get(app.selected_workflow_idx)
                    .map(|w| canonical_node_id_for_workflow(w, g_ref)),
                HubTab::Wiki => app
                    .brain_notes
                    .get(app.selected_wiki_idx)
                    .map(|n| canonical_node_id_for_wiki(n, g_ref)),
            }
        });
        (
            st.mode,
            st.active_tab,
            st.history.len(),
            sel_id,
            st.active_custom_node.clone(),
        )
    };

    let header = render_hub_header(app, mode, active_tab, history_len, indexing, p, cx);

    let body: AnyElement = match mode {
        HubMode::List => {
            let list_pane = match active_tab {
                HubTab::Agents => render_agents_list(app, p, cx),
                HubTab::Skills => render_skills_list(app, p, cx),
                HubTab::Workflows => render_workflows_list(app, p, cx),
                HubTab::Wiki => render_wiki_list(app, p, cx),
            };
            let detail_content = render_shared_detail_content(
                app,
                active_tab,
                active_custom_node.as_deref(),
                graph.as_ref(),
                &agent_links,
                p,
                cx,
            );
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .h_flex()
                .gap(px(18.0))
                .child(
                    div()
                        .w(px(if active_tab == HubTab::Agents && app.studio_narrow { 232. } else { 330. }))
                        .h_full()
                        .min_h_0()
                        .flex_shrink_0()
                        .v_flex()
                        .child(list_pane),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .min_h_0()
                        .v_flex()
                        .child(scrollable_pane(
                        SharedString::from(format!("hub-detail-scroll-{active_tab:?}")),
                        detail_content,
                    )),
                )
                .into_any_element()
        }
        HubMode::Graph => {
            let canvas_area: AnyElement = if let (Some(g), Some(l)) = (graph.as_ref(), layout.as_ref())
            {
                render_graph_canvas_pane(app, g, l, selected_node_id.as_deref(), p, cx)
            } else {
                card_surface(p)
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(p.text_muted)
                    .child("Indexing vault knowledge graph in background...")
                    .into_any_element()
            };

            let detail_content = render_shared_detail_content(
                app,
                active_tab,
                active_custom_node.as_deref(),
                graph.as_ref(),
                &agent_links,
                p,
                cx,
            );

            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .h_flex()
                .gap(px(14.0))
                .child(canvas_area)
                .child(
                    div()
                        .w(px(430.0))
                        .h_full()
                        .min_h_0()
                        .flex_shrink_0()
                        .v_flex()
                        .child(scrollable_pane("hub-graph-detail-scroll", detail_content)),
                )
                .into_any_element()
        }
    };

    div()
        .size_full()
        .min_h_0()
        .v_flex()
        .p(px(20.0))
        .gap(px(14.0))
        .child(header)
        .child(body)
}

fn render_hub_header(
    app: &StudioApp,
    mode: HubMode,
    active_tab: HubTab,
    history_len: usize,
    indexing: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let health = app.vault_health.as_ref();
    let tabs = [
        (
            "hub-tab-agents",
            HubTab::Agents,
            format!("Agents ({})", app.ai_roles.len()),
        ),
        (
            "hub-tab-skills",
            HubTab::Skills,
            format!("Skills ({})", app.skills.len()),
        ),
        (
            "hub-tab-workflows",
            HubTab::Workflows,
            format!("Workflows ({})", app.workflows.len()),
        ),
        (
            "hub-tab-wiki",
            HubTab::Wiki,
            format!("Wiki & Brains ({})", app.brain_notes.len()),
        ),
    ];

    div()
        .flex_shrink_0()
        .w_full()
        .v_flex()
        .gap(px(10.0))
        .pb(px(10.0))
        .border_b_1()
        .border_color(p.hairline)
        // Top row: title, health dot badge, Back button, List | Graph switcher
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(18.0))
                                .font_semibold()
                                .text_color(p.text)
                                .whitespace_nowrap()
                                .child("Brain & Team"),
                        )
                        .when_some(health, |el, h| {
                            el.child(quiet_dot_badge(
                                format!(
                                    "{} notes · {} skills · {} broken",
                                    h.wiki_note_count,
                                    h.skill_count,
                                    h.broken_paths.len()
                                ),
                                if h.broken_paths.is_empty() {
                                    p.dot_green
                                } else {
                                    p.dot_amber
                                },
                                p,
                            ))
                        })
                        .when(indexing, |el| {
                            el.child(quiet_dot_badge("Indexing graph", p.dot_blue, p))
                        })
                        .when(history_len > 0, |el| {
                            let label = if history_len > 1 {
                                format!("Back ({history_len})")
                            } else {
                                "Back".to_owned()
                            };
                            el.child(
                                subtle_button("hub-nav-back", p)
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        navigate_back(this, cx);
                                    }))
                                    .child(icon_svg("icons/chevron-left.svg", 12.5, p.text_secondary))
                                    .child(label),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap(px(2.0))
                        .p(px(2.5))
                        .rounded(px(10.0))
                        .bg(p.surface)
                        .child(mode_switch_btn(
                            "hub-mode-list",
                            "icons/columns-2.svg",
                            "List",
                            mode == HubMode::List,
                            HubMode::List,
                            p,
                            cx,
                        ))
                        .child(mode_switch_btn(
                            "hub-mode-graph",
                            "icons/git-branch.svg",
                            "Graph",
                            mode == HubMode::Graph,
                            HubMode::Graph,
                            p,
                            cx,
                        )),
                ),
        )
        // Sub-tab row: Agents | Skills | Workflows | Wiki & Brains
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .h_flex()
                .items_center()
                .flex_wrap()
                .gap(px(4.0))
                .children(tabs.into_iter().map(|(id, tab, label)| {
                    let active = active_tab == tab;
                    borderless_pill(id, active, p)
                        .text_size(px(12.5))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            {
                                let mut st = hub_state()
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                if st.active_tab != tab || st.active_custom_node.is_some() {
                                    if let Some(prev) = current_hub_selection(this, &st) {
                                        st.history.push(prev);
                                    }
                                    st.active_tab = tab;
                                    st.active_custom_node = None;
                                    let next_id = {
                                        let g_ref = st.graph.as_deref();
                                        match tab {
                                            HubTab::Agents => this
                                                .ai_roles
                                                .get(this.selected_role_idx)
                                                .map(|r| canonical_node_id_for_agent(r, g_ref)),
                                            HubTab::Skills => this
                                                .skills
                                                .get(this.selected_skill_idx)
                                                .map(|s| canonical_node_id_for_skill(s, g_ref)),
                                            HubTab::Workflows => this
                                                .workflows
                                                .get(this.selected_workflow_idx)
                                                .map(|w| canonical_node_id_for_workflow(w, g_ref)),
                                            HubTab::Wiki => this
                                                .brain_notes
                                                .get(this.selected_wiki_idx)
                                                .map(|n| canonical_node_id_for_wiki(n, g_ref)),
                                        }
                                    };
                                    st.selected_node_id = next_id;
                                }
                            }
                            if tab == HubTab::Skills {
                                this.selected_library_tab = 1;
                            } else if tab == HubTab::Wiki {
                                this.selected_library_tab = 0;
                            }
                            cx.notify();
                        }))
                        .child(label)
                })),
        )
}

fn mode_switch_btn(
    id: &'static str,
    icon_path: &'static str,
    label: &'static str,
    active: bool,
    target: HubMode,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    borderless_pill(id, active, p)
        .py(px(4.5))
        .rounded(px(7.5))
        .on_click(cx.listener(move |_this, _, _w, cx| {
            {
                let mut st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                st.mode = target;
            }
            cx.notify();
        }))
        .child(icon_svg(
            icon_path,
            12.5,
            if active { p.text } else { p.text_muted },
        ))
        .child(label)
}

fn render_shared_detail_content(
    app: &StudioApp,
    active_tab: HubTab,
    custom_node_id: Option<&str>,
    graph: Option<&Arc<LinkGraph>>,
    agent_links: &HashMap<String, AgentLinks>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    if let Some(node_id) = custom_node_id
        && let Some(g) = graph
        && let Some(node) = g.node(node_id)
    {
        return render_custom_graph_node_detail(app, node, g, p, cx);
    }

    match active_tab {
        HubTab::Agents => render_agent_detail(app, graph, agent_links, p, cx),
        HubTab::Skills => render_skill_detail(app, graph, p, cx),
        HubTab::Workflows => render_workflow_detail(app, graph, p, cx),
        HubTab::Wiki => render_wiki_detail(app, graph, p, cx),
    }
}

fn render_wiki_list(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> AnyElement {
    let list = div().v_flex().gap(px(4.0)).pr(px(4.0)).children(
        app.brain_notes.iter().enumerate().map(|(i, note)| {
            let active = i == app.selected_wiki_idx;
            div()
                .id(SharedString::from(format!("hub-wiki-row-{i}")))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(10.0))
                .cursor_pointer()
                .bg(if active {
                    p.surface_active
                } else {
                    transparent_black()
                })
                .hover(move |s| {
                    s.bg(if active {
                        p.surface_active
                    } else {
                        p.surface_hover
                    })
                })
                .on_click(cx.listener(move |this, _, _w, cx| {
                    push_current_to_history(this);
                    this.selected_wiki_idx = i;
                    this.selected_library_tab = 0;
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.active_custom_node = None;
                        let next_id = this
                            .brain_notes
                            .get(i)
                            .map(|n| canonical_node_id_for_wiki(n, st.graph.as_deref()));
                        st.selected_node_id = next_id;
                    }
                    cx.notify();
                }))
                .v_flex()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_medium()
                        .text_color(p.text)
                        .truncate()
                        .child(normalize_us_english(&note.title)),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(11.0))
                        .text_color(p.text_muted)
                        .truncate()
                        .child(note.rel_path.clone()),
                )
        }),
    );

    scrollable_pane("hub-list-wiki", list).into_any_element()
}

fn render_skills_list(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> AnyElement {
    let list = div().v_flex().gap(px(4.0)).pr(px(4.0)).children(
        app.skills.iter().enumerate().map(|(i, sk)| {
            let active = i == app.selected_skill_idx;
            div()
                .id(SharedString::from(format!("hub-skill-row-{i}")))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(10.0))
                .cursor_pointer()
                .bg(if active {
                    p.surface_active
                } else {
                    transparent_black()
                })
                .hover(move |s| {
                    s.bg(if active {
                        p.surface_active
                    } else {
                        p.surface_hover
                    })
                })
                .on_click(cx.listener(move |this, _, _w, cx| {
                    push_current_to_history(this);
                    this.selected_skill_idx = i;
                    this.selected_library_tab = 1;
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.active_custom_node = None;
                        let next_id = this
                            .skills
                            .get(i)
                            .map(|s| canonical_node_id_for_skill(s, st.graph.as_deref()));
                        st.selected_node_id = next_id;
                    }
                    cx.notify();
                }))
                .v_flex()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(12.5))
                        .font_medium()
                        .text_color(p.text)
                        .truncate()
                        .child(format!("/{}", sk.name)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_muted)
                        .truncate()
                        .child(normalize_us_english(&sk.description)),
                )
        }),
    );

    scrollable_pane("hub-list-skills", list).into_any_element()
}

fn render_wiki_detail(
    app: &StudioApp,
    graph: Option<&Arc<LinkGraph>>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let Some(note) = app.brain_notes.get(app.selected_wiki_idx) else {
        return card_surface(p)
            .p(px(24.0))
            .text_color(p.text_muted)
            .child("No wiki notes found.")
            .into_any_element();
    };

    let node_id = canonical_node_id_for_wiki(note, graph.map(Arc::as_ref));
    let body_opt = resolve_or_load_vault_doc(app, &note.rel_path, cx);
    let prompt = format!(
        "Use our studio wiki note '{}' ({}) to advise on our active video project.",
        note.title, note.rel_path
    );
    let footer = render_backlinks_and_related(&node_id, graph, app.is_dark, p, cx);

    card_surface(p)
        .p(px(22.0))
        .v_flex()
        .gap(px(14.0))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .h_flex()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(18.0))
                                .font_semibold()
                                .text_color(p.text)
                                .child(normalize_us_english(&note.title)),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(11.0))
                                .text_color(p.text_muted)
                                .child(format!(
                                    "{} · {} · {}",
                                    note.rel_path,
                                    note.status,
                                    note.updated.as_deref().unwrap_or("2026-12-14")
                                )),
                        ),
                )
                .child(
                    primary_button("hub-wiki-use-chat", p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_chat_with_specialist(
                                AgentId::new("secretary"),
                                Some(prompt.clone()),
                                window,
                                cx,
                            );
                        }))
                        .child(icon_svg("icons/message-square.svg", 13.0, p.primary_fg))
                        .child("Use in Chat"),
                ),
        )
        .child(if let Some(body) = body_opt {
            render_hub_markdown(
                SharedString::from(format!("hub-wiki-md-{}", app.selected_wiki_idx)),
                &body,
                &note.title,
                None,
                graph,
                p,
                cx,
            )
        } else {
            div()
                .py(px(12.0))
                .text_size(px(12.5))
                .text_color(p.text_muted)
                .child(format!("Loading {}...", note.rel_path))
                .into_any_element()
        })
        .when_some(footer, ParentElement::child)
        .into_any_element()
}

fn render_skill_detail(
    app: &StudioApp,
    graph: Option<&Arc<LinkGraph>>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let Some(sk) = app.skills.get(app.selected_skill_idx) else {
        return card_surface(p)
            .p(px(24.0))
            .text_color(p.text_muted)
            .child("No studio skills found.")
            .into_any_element();
    };

    let node_id = canonical_node_id_for_skill(sk, graph.map(Arc::as_ref));
    let skill_slug = sk.name.clone();
    let prompt = format!("/{} on our active film project.", sk.name);
    let desc_opt = (!sk.description.trim().is_empty()).then_some(sk.description.as_str());
    let footer = render_backlinks_and_related(&node_id, graph, app.is_dark, p, cx);

    card_surface(p)
        .p(px(22.0))
        .v_flex()
        .gap(px(14.0))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .h_flex()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(4.0))
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(16.5))
                                .font_semibold()
                                .text_color(p.text)
                                .child(format!("/{}", sk.name)),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(p.text_secondary)
                                .child(normalize_us_english(&sk.description)),
                        ),
                )
                .child(
                    primary_button("hub-skill-run-chat", p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_chat_with_library_action(
                                AgentId::new("secretary"),
                                crate::chat_routing::LibraryChatAction::RunSkill {
                                    slug: skill_slug.clone(),
                                },
                                prompt.clone(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon_svg("icons/play.svg", 12.5, p.primary_fg))
                        .child("Run Skill"),
                ),
        )
        .child(render_hub_markdown(
            SharedString::from(format!("hub-skill-md-{}", sk.name)),
            &sk.markdown,
            &sk.name,
            desc_opt,
            graph,
            p,
            cx,
        ))
        .when_some(footer, ParentElement::child)
        .into_any_element()
}

fn render_custom_graph_node_detail(
    app: &StudioApp,
    node: &GraphNode,
    graph: &Arc<LinkGraph>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let body_opt = resolve_or_load_vault_doc(app, &node.rel_path, cx);
    let prompt = format!(
        "Reference vault document '{}' ({}) for our active video project.",
        node.title, node.rel_path
    );
    let footer = render_backlinks_and_related(&node.id, Some(graph), app.is_dark, p, cx);
    let dot = kind_dot_color(node.kind, app.is_dark);

    card_surface(p)
        .p(px(22.0))
        .v_flex()
        .gap(px(14.0))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .h_flex()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(4.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(7.0))
                                .child(div().size(px(7.0)).rounded_full().bg(dot).flex_shrink_0())
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(node.kind.as_str()),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(18.0))
                                .font_semibold()
                                .text_color(p.text)
                                .child(normalize_us_english(&node.title)),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(11.0))
                                .text_color(p.text_muted)
                                .child(node.rel_path.clone()),
                        ),
                )
                .child(
                    primary_button("hub-node-use-chat", p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_chat_with_specialist(
                                AgentId::new("secretary"),
                                Some(prompt.clone()),
                                window,
                                cx,
                            );
                        }))
                        .child(icon_svg("icons/message-square.svg", 13.0, p.primary_fg))
                        .child("Use in Chat"),
                ),
        )
        .child(if let Some(body) = body_opt {
            render_hub_markdown(
                SharedString::from(format!("hub-node-md-{}", node.id)),
                &body,
                &node.title,
                node.description.as_deref(),
                Some(graph),
                p,
                cx,
            )
        } else {
            div()
                .py(px(12.0))
                .text_size(px(12.5))
                .text_color(p.text_muted)
                .child(format!("Loading {}...", node.rel_path))
                .into_any_element()
        })
        .when_some(footer, ParentElement::child)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_vault::LinkSymbolTable;

    #[::core::prelude::v1::test]
    fn hub_history_pushes_dedups_caps_at_32_and_pops_lifo() {
        let mut history = HubHistory::default();
        assert!(history.is_empty());
        assert_eq!(history.pop(), None);

        // Consecutive duplicate is ignored.
        history.push(HubSelection::Agent("vega".to_owned()));
        history.push(HubSelection::Agent("vega".to_owned()));
        assert_eq!(history.len(), 1);

        // Push 40 distinct items; cap must keep the most recent 32.
        for i in 0..40 {
            history.push(HubSelection::Wiki(format!("wiki/note-{i}.md")));
        }
        assert_eq!(history.len(), MAX_HUB_HISTORY);
        assert_eq!(
            history.pop(),
            Some(HubSelection::Wiki("wiki/note-39.md".to_owned()))
        );
        assert_eq!(
            history.pop(),
            Some(HubSelection::Wiki("wiki/note-38.md".to_owned()))
        );

        let mut remaining = Vec::new();
        while let Some(item) = history.pop() {
            remaining.push(item);
        }
        assert_eq!(remaining.len(), MAX_HUB_HISTORY - 2);
        // Oldest retained entry should be note-8 (40 - 32 = 8).
        assert_eq!(
            remaining.last(),
            Some(&HubSelection::Wiki("wiki/note-8.md".to_owned()))
        );
    }

    #[::core::prelude::v1::test]
    fn parse_vhp_link_handles_ids_headings_and_rejects_invalid() {
        assert_eq!(
            parse_vhp_link("clipnic://agent:vega"),
            Some(VhpLinkTarget {
                node_id: "agent:vega".to_owned(),
                heading: None,
            })
        );
        assert_eq!(
            parse_vhp_link("  clipnic://wiki:index#master-catalog  "),
            Some(VhpLinkTarget {
                node_id: "wiki:index".to_owned(),
                heading: Some("master-catalog".to_owned()),
            })
        );
        assert_eq!(
            parse_vhp_link("clipnic://skill:video-polish#"),
            Some(VhpLinkTarget {
                node_id: "skill:video-polish".to_owned(),
                heading: None,
            })
        );
        assert_eq!(parse_vhp_link("clipnic://"), None);
        assert_eq!(
            parse_vhp_link("vhp://agent:vega"),
            parse_vhp_link("clipnic://agent:vega")
        );
        assert_eq!(parse_vhp_link("clipnic://#only-heading"), None);
        assert_eq!(parse_vhp_link("https://example.com"), None);
        assert_eq!(parse_vhp_link("javascript:alert(1)"), None);
    }

    #[::core::prelude::v1::test]
    fn prepare_hub_markdown_strips_duplicate_h1_description_and_rewrites_wikilinks() {
        let mut symbols = LinkSymbolTable::default();
        symbols.register("wiki:index", "Master Index", "wiki/index.md");
        let graph = LinkGraph {
            symbols,
            ..LinkGraph::default()
        };

        let raw = "---\ntitle: Video Polish\n---\n\n# Video Polish\n\nClean audio and eye contact.\n\nSee [[wiki/index|Master Index]] and `[[wiki/index]]`.\n";
        let prepared = prepare_hub_markdown(
            raw,
            "Video Polish",
            Some("Clean audio and eye contact."),
            Some(&graph),
        );
        assert!(!prepared.starts_with("# Video Polish"));
        assert!(!prepared.contains("Clean audio and eye contact."));
        assert!(prepared.contains("[Master Index](clipnic://wiki:index)"));
        assert!(prepared.contains("`[[wiki/index]]`"));
    }

    #[::core::prelude::v1::test]
    fn normalize_markdown_display_keeps_link_targets_verbatim() {
        let input =
            "Ask the Colourist about our Favourite [Licence Guide](clipnic://wiki:licence-guide).";
        let out = normalize_markdown_display_us_english(input);
        assert_eq!(
            out,
            "Ask the Colorist about our Favorite [License Guide](clipnic://wiki:licence-guide)."
        );
    }
}
