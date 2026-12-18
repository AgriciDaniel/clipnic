//! 60fps GPUI interactive Knowledge Graph canvas for the unified Brain & Team Hub.
//!
//! Pure-Rust camera math (`GraphCamera`), scope/kind projection (`GraphProjection`),
//! 1-hop neighborhood focus with breadcrumb state, greedy 8-slot AABB label culling,
//! batched `PathBuilder` edge painting, 6 WCAG-clear geometric node shapes with live
//! Agent portraits, and full cursor-centered zoom / pan / click / double-click UX.

use crate::assets::icon_svg;
use crate::state::StudioApp;
use crate::theme::{Palette, UI_FONT};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use vh_core::AgentId;
use vh_vault::{EdgeKind, GraphBounds, GraphLayout, HubNodeKind, LayoutNode, LinkGraph};

use super::knowledge::{hub_state, navigate_to_graph_node};

const FIT_PADDING_PX: f32 = 38.0;
const FIT_TOP_PADDING_PX: f32 = 56.0;
const FIT_BOTTOM_PADDING_PX: f32 = 54.0;
const FRUSTUM_MARGIN_PX: f32 = 36.0;
const DRAG_THRESHOLD_PX: f32 = 4.0;
const DOUBLE_CLICK_MS: u64 = 400;
const MAX_VISIBLE_LABELS: usize = 84;
const MAX_VISIBLE_EDGES: usize = 420;
const LABEL_HEIGHT_PX: f32 = 18.0;
const LABEL_MARGIN_X_PX: f32 = 4.0;
const LABEL_MARGIN_Y_PX: f32 = 3.0;
const LABEL_MAX_CHARS_OVERVIEW: usize = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum GraphScope {
    #[default]
    Backbone,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GraphKindMask {
    pub agents: bool,
    pub skills: bool,
    pub workflows: bool,
    pub wiki: bool,
    pub projects: bool,
    pub conversations: bool,
}

impl Default for GraphKindMask {
    fn default() -> Self {
        Self {
            agents: true,
            skills: true,
            workflows: true,
            wiki: true,
            projects: true,
            conversations: false,
        }
    }
}

impl GraphKindMask {
    pub(super) const fn contains(self, kind: HubNodeKind) -> bool {
        match kind {
            HubNodeKind::Agent => self.agents,
            HubNodeKind::Skill => self.skills,
            HubNodeKind::Workflow => self.workflows,
            HubNodeKind::Wiki => self.wiki,
            HubNodeKind::Project => self.projects,
            HubNodeKind::Conversation => self.conversations,
        }
    }

    pub(super) fn toggle(&mut self, kind: HubNodeKind) {
        match kind {
            HubNodeKind::Agent => self.agents = !self.agents,
            HubNodeKind::Skill => self.skills = !self.skills,
            HubNodeKind::Workflow => self.workflows = !self.workflows,
            HubNodeKind::Wiki => self.wiki = !self.wiki,
            HubNodeKind::Project => self.projects = !self.projects,
            HubNodeKind::Conversation => self.conversations = !self.conversations,
        }
    }
}

/// Pure-Rust 2D camera centered at `(center_x, center_y)` in world coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GraphCamera {
    pub center_x: f32,
    pub center_y: f32,
    pub zoom: f32,
}

impl Default for GraphCamera {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_y: 0.0,
            zoom: Self::DEFAULT_ZOOM,
        }
    }
}

impl GraphCamera {
    pub(super) const MIN_ZOOM: f32 = 0.25;
    pub(super) const MAX_ZOOM: f32 = 4.0;
    pub(super) const DEFAULT_ZOOM: f32 = 1.0;

    pub(super) fn world_to_screen(self, wx: f32, wy: f32, vp_w: f32, vp_h: f32) -> (f32, f32) {
        (
            vp_w * 0.5 + (wx - self.center_x) * self.zoom,
            vp_h * 0.5 + (wy - self.center_y) * self.zoom,
        )
    }

    pub(super) fn screen_to_world(self, sx: f32, sy: f32, vp_w: f32, vp_h: f32) -> (f32, f32) {
        let z = self.zoom.max(Self::MIN_ZOOM);
        (
            self.center_x + (sx - vp_w * 0.5) / z,
            self.center_y + (sy - vp_h * 0.5) / z,
        )
    }

    pub(super) fn zoom_at_cursor(&mut self, sx: f32, sy: f32, factor: f32, vp_w: f32, vp_h: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let (wx, wy) = self.screen_to_world(sx, sy, vp_w, vp_h);
        let next_zoom = (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        self.zoom = next_zoom;
        self.center_x = wx - (sx - vp_w * 0.5) / next_zoom;
        self.center_y = wy - (sy - vp_h * 0.5) / next_zoom;
    }

    #[cfg(test)]
    pub(super) fn pan_by_screen(&mut self, dx: f32, dy: f32) {
        if dx.is_finite() && dy.is_finite() {
            let z = self.zoom.max(Self::MIN_ZOOM);
            self.center_x -= dx / z;
            self.center_y -= dy / z;
        }
    }

    #[cfg(test)]
    pub(super) fn fit_bounds(&mut self, bounds: GraphBounds, vp_w: f32, vp_h: f32, padding: f32) {
        self.fit_bounds_insets(bounds, vp_w, vp_h, padding, padding, padding, padding);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn fit_bounds_insets(
        &mut self,
        bounds: GraphBounds,
        vp_w: f32,
        vp_h: f32,
        pad_top: f32,
        pad_right: f32,
        pad_bottom: f32,
        pad_left: f32,
    ) {
        if !bounds.is_valid()
            || !vp_w.is_finite()
            || !vp_h.is_finite()
            || vp_w <= 0.0
            || vp_h <= 0.0
        {
            *self = Self::default();
            return;
        }
        let pt = pad_top.max(0.0);
        let pr = pad_right.max(0.0);
        let pb = pad_bottom.max(0.0);
        let pl = pad_left.max(0.0);
        let avail_w = (vp_w - pl - pr).max(1.0);
        let avail_h = (vp_h - pt - pb).max(1.0);
        let bw = bounds.width();
        let bh = bounds.height();
        self.zoom = if bw < 1e-3 && bh < 1e-3 {
            Self::DEFAULT_ZOOM
        } else {
            let zx = if bw > 1e-3 {
                avail_w / bw
            } else {
                Self::MAX_ZOOM
            };
            let zy = if bh > 1e-3 {
                avail_h / bh
            } else {
                Self::MAX_ZOOM
            };
            zx.min(zy).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM)
        };
        let center = bounds.center();
        let target_x = pl + avail_w * 0.5;
        let target_y = pt + avail_h * 0.5;
        self.center_x = center.x - (target_x - vp_w * 0.5) / self.zoom;
        self.center_y = center.y - (target_y - vp_h * 0.5) / self.zoom;
    }

    pub(super) fn snapped_center(self, vp_w: f32, vp_h: f32, scale_factor: f32) -> Self {
        let sf = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let z = self.zoom.max(Self::MIN_ZOOM);
        let (ox, oy) = self.world_to_screen(0.0, 0.0, vp_w, vp_h);
        let snap_origin_x = (ox * sf).round() / sf;
        let snap_origin_y = (oy * sf).round() / sf;
        Self {
            center_x: (vp_w * 0.5 - snap_origin_x) / z,
            center_y: (vp_h * 0.5 - snap_origin_y) / z,
            zoom: z,
        }
    }
}

/// Interactive state persisted across renders inside `BrainHubState`.
#[derive(Debug, Clone)]
pub(super) struct GraphViewState {
    pub scope: GraphScope,
    pub kind_mask: GraphKindMask,
    pub camera: GraphCamera,
    pub camera_initialized: bool,
    pub hovered_node_id: Option<String>,
    pub focus_root_id: Option<String>,
    pub canvas_bounds: Option<Bounds<Pixels>>,
    pub drag_start: Option<(Point<Pixels>, f32, f32)>,
    pub dragged: bool,
    pub last_click: Option<(Instant, String)>,
}

impl Default for GraphViewState {
    fn default() -> Self {
        Self {
            scope: GraphScope::Backbone,
            kind_mask: GraphKindMask::default(),
            camera: GraphCamera::default(),
            camera_initialized: false,
            hovered_node_id: None,
            focus_root_id: None,
            canvas_bounds: None,
            drag_start: None,
            dragged: false,
            last_click: None,
        }
    }
}

/// WCAG-clear muted node and edge palette for dark and light graphite modes.
#[derive(Debug, Clone, Copy)]
pub(super) struct GraphPalette {
    pub canvas_bg: Hsla,
    pub node_cutout: Hsla,
    pub agent: Hsla,
    pub skill: Hsla,
    pub workflow: Hsla,
    pub wiki: Hsla,
    pub project: Hsla,
    pub conversation: Hsla,
    pub edge_solid: Hsla,
    pub edge_soft: Hsla,
    pub selection_ring: Hsla,
    pub hover_ring: Hsla,
    pub focus_ring: Hsla,
    pub label_pill_bg: Hsla,
    pub label_text: Hsla,
    pub label_text_secondary: Hsla,
    pub dimmed_alpha: f32,
}

impl GraphPalette {
    pub(super) fn for_palette(p: Palette, is_dark: bool) -> Self {
        let (agent, workflow, wiki, project, skill, conversation, edge_solid, edge_soft) =
            if is_dark {
                (
                    rgb(0x5c_c8d4).into(),
                    rgb(0xe5_a844).into(),
                    rgb(0xa7_8bfa).into(),
                    rgb(0x52_c48c).into(),
                    rgb(0x8c_9cb0).into(),
                    rgb(0xf0_7a8a).into(),
                    rgba(0xff_ffff22).into(),
                    rgba(0xff_ffff10).into(),
                )
            } else {
                (
                    rgb(0x0e_7490).into(),
                    rgb(0xb4_5309).into(),
                    rgb(0x6d_28d9).into(),
                    rgb(0x04_7857).into(),
                    rgb(0x47_5569).into(),
                    rgb(0xbe_123c).into(),
                    rgba(0x11_131726).into(),
                    rgba(0x11_131712).into(),
                )
            };
        Self {
            canvas_bg: p.canvas,
            node_cutout: p.canvas,
            agent,
            skill,
            workflow,
            wiki,
            project,
            conversation,
            edge_solid,
            edge_soft,
            selection_ring: p.primary,
            hover_ring: p.text,
            focus_ring: p.dot_amber,
            label_pill_bg: p.canvas.opacity(0.92),
            label_text: p.text,
            label_text_secondary: p.text_secondary,
            dimmed_alpha: 0.22,
        }
    }

    pub(super) const fn kind_color(self, kind: HubNodeKind) -> Hsla {
        match kind {
            HubNodeKind::Agent => self.agent,
            HubNodeKind::Skill => self.skill,
            HubNodeKind::Workflow => self.workflow,
            HubNodeKind::Wiki => self.wiki,
            HubNodeKind::Project => self.project,
            HubNodeKind::Conversation => self.conversation,
        }
    }
}

/// Filtered projection of nodes and edges to paint for the current scope, mask, and focus root.
#[derive(Debug, Clone)]
pub(super) struct GraphProjection {
    pub visible_nodes: Vec<usize>,
    pub visible_node_set: HashSet<usize>,
    pub visible_edges: Vec<(usize, usize, EdgeKind)>,
    pub is_focus_mode: bool,
}

impl GraphProjection {
    pub(super) fn build(
        graph: &LinkGraph,
        layout: &GraphLayout,
        scope: GraphScope,
        mask: GraphKindMask,
        focus_root_id: Option<&str>,
    ) -> Self {
        let focus_idx = focus_root_id.and_then(|id| layout.node_index.get(id).copied());
        let is_focus_mode = focus_idx.is_some();

        let visible_nodes: Vec<usize> = if let Some(root_idx) = focus_idx {
            let mut keep = one_hop_neighbor_indices(graph, layout, root_idx);
            keep.insert(root_idx);
            let mut out: Vec<usize> = keep
                .into_iter()
                .filter(|&idx| idx == root_idx || mask.contains(layout.nodes[idx].kind))
                .collect();
            out.sort_unstable();
            out
        } else {
            let has_edges = !graph.edges.is_empty();
            layout
                .nodes
                .iter()
                .enumerate()
                .filter_map(|(idx, node)| {
                    if !mask.contains(node.kind) {
                        return None;
                    }
                    if scope == GraphScope::Backbone {
                        if node.kind == HubNodeKind::Conversation {
                            return None;
                        }
                        if has_edges && node.degree == 0 && node.kind != HubNodeKind::Agent {
                            return None;
                        }
                    }
                    Some(idx)
                })
                .collect()
        };

        let visible_node_set: HashSet<usize> = visible_nodes.iter().copied().collect();

        // Deduplicate undirected pairs keeping the lowest EdgeKind::precedence().
        let mut edge_map: HashMap<(usize, usize), EdgeKind> = HashMap::new();
        for edge in &graph.edges {
            let (Some(&u), Some(&v)) = (
                layout.node_index.get(&edge.source),
                layout.node_index.get(&edge.target),
            ) else {
                continue;
            };
            if u == v || !visible_node_set.contains(&u) || !visible_node_set.contains(&v) {
                continue;
            }
            let key = if u < v { (u, v) } else { (v, u) };
            edge_map
                .entry(key)
                .and_modify(|existing| {
                    if edge.kind.precedence() < existing.precedence() {
                        *existing = edge.kind;
                    }
                })
                .or_insert(edge.kind);
        }

        let mut visible_edges: Vec<(usize, usize, EdgeKind)> = edge_map
            .into_iter()
            .map(|((u, v), kind)| (u, v, kind))
            .collect();

        visible_edges.sort_by_key(|&(u, v, kind)| {
            (
                kind.precedence(),
                Reverse(layout.nodes[u].degree + layout.nodes[v].degree),
                u,
                v,
            )
        });
        if visible_edges.len() > MAX_VISIBLE_EDGES {
            visible_edges.truncate(MAX_VISIBLE_EDGES);
        }

        Self {
            visible_nodes,
            visible_node_set,
            visible_edges,
            is_focus_mode,
        }
    }
}

pub(super) fn one_hop_neighbor_indices(
    graph: &LinkGraph,
    layout: &GraphLayout,
    node_idx: usize,
) -> HashSet<usize> {
    let mut out = HashSet::new();
    let Some(node) = layout.nodes.get(node_idx) else {
        return out;
    };
    for edge in graph.outgoing(&node.id) {
        if let Some(&idx) = layout.node_index.get(&edge.target)
            && idx != node_idx
        {
            out.insert(idx);
        }
    }
    for edge in graph.backlinks(&node.id) {
        if let Some(&idx) = layout.node_index.get(&edge.source)
            && idx != node_idx
        {
            out.insert(idx);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LabelPlacement {
    pub node_idx: usize,
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Copy)]
struct LabelRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl LabelRect {
    fn overlaps(self, other: Self, mx: f32, my: f32) -> bool {
        self.x - mx < other.x + other.w
            && self.x + self.w + mx > other.x
            && self.y - my < other.y + other.h
            && self.y + self.h + my > other.y
    }

    fn overlap_area(self, other: Self) -> f32 {
        let ox = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let oy = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        if ox > 0.0 && oy > 0.0 { ox * oy } else { 0.0 }
    }
}

pub(super) fn node_screen_radius(node: &LayoutNode, zoom: f32) -> f32 {
    let z = zoom.max(GraphCamera::MIN_ZOOM).sqrt();
    match node.kind {
        HubNodeKind::Agent => (17.0 * z).clamp(13.0, 26.0),
        HubNodeKind::Project => (10.5 * z).clamp(7.0, 20.0),
        HubNodeKind::Workflow => (9.0 * z).clamp(6.0, 18.0),
        HubNodeKind::Wiki => (8.5 * z).clamp(5.5, 17.0),
        HubNodeKind::Skill | HubNodeKind::Conversation => (6.5 * z).clamp(4.5, 14.0),
    }
}

fn truncate_label(raw: &str, max_chars: usize) -> String {
    let clean = raw.trim();
    if clean.chars().count() <= max_chars {
        return clean.to_owned();
    }
    if max_chars <= 3 {
        return clean.chars().take(max_chars).collect();
    }
    let prefix: String = clean.chars().take(max_chars - 3).collect();
    format!("{}...", prefix.trim_end())
}

const fn label_kind_priority(kind: HubNodeKind) -> u8 {
    match kind {
        HubNodeKind::Agent => 0,
        HubNodeKind::Workflow => 1,
        HubNodeKind::Project => 2,
        HubNodeKind::Wiki => 3,
        HubNodeKind::Skill => 4,
        HubNodeKind::Conversation => 5,
    }
}

/// Computes non-overlapping screen-space node labels using zoom-tiered LOD
/// and 8-slot greedy AABB collision culling.
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_visible_labels_measured<F>(
    graph: &LinkGraph,
    layout: &GraphLayout,
    proj: &GraphProjection,
    camera: GraphCamera,
    viewport: (f32, f32),
    active_nodes: &[usize],
    max_labels: usize,
    mut measure_text_w: F,
) -> Vec<LabelPlacement>
where
    F: FnMut(&str) -> f32,
{
    let (vp_w, vp_h) = viewport;
    if max_labels == 0 || vp_w <= 0.0 || vp_h <= 0.0 {
        return Vec::new();
    }
    let active_set: HashSet<usize> = active_nodes.iter().copied().collect();
    let zoom = camera.zoom;

    let mut node_obstacles: Vec<(usize, LabelRect)> = Vec::new();
    for &idx in &proj.visible_nodes {
        let node = &layout.nodes[idx];
        if matches!(node.kind, HubNodeKind::Skill | HubNodeKind::Conversation) {
            continue;
        }
        let (sx, sy) = camera.world_to_screen(node.x, node.y, vp_w, vp_h);
        let pad_r = node_screen_radius(node, zoom) + 3.0;
        if sx + pad_r < 0.0 || sx - pad_r > vp_w || sy + pad_r < 0.0 || sy - pad_r > vp_h {
            continue;
        }
        node_obstacles.push((
            idx,
            LabelRect {
                x: sx - pad_r,
                y: sy - pad_r,
                w: pad_r * 2.0,
                h: pad_r * 2.0,
            },
        ));
    }

    let mut candidates: Vec<(u8, u8, usize, usize)> = proj
        .visible_nodes
        .iter()
        .filter_map(|&idx| {
            let node = &layout.nodes[idx];
            let is_active = active_set.contains(&idx);
            let allowed = is_active
                || proj.is_focus_mode
                || match node.kind {
                    HubNodeKind::Agent => true,
                    HubNodeKind::Workflow | HubNodeKind::Project => zoom >= 0.65,
                    HubNodeKind::Wiki => zoom >= 0.85,
                    HubNodeKind::Skill | HubNodeKind::Conversation => zoom >= 1.25,
                };
            let tier = if is_active {
                0
            } else if node.kind == HubNodeKind::Agent {
                1
            } else {
                2
            };
            allowed.then_some((tier, label_kind_priority(node.kind), node.degree, idx))
        })
        .collect();
    candidates.sort_by_key(|&(tier, prio, deg, idx)| (tier, prio, Reverse(deg), idx));

    let in_viewport = |rect: LabelRect| -> bool {
        rect.x >= 6.0
            && rect.x + rect.w <= vp_w - 6.0
            && rect.y >= 6.0
            && rect.y + rect.h <= vp_h - 6.0
    };

    let mut placed: Vec<LabelPlacement> = Vec::with_capacity(max_labels.min(candidates.len()));
    for (_, _, _, idx) in candidates {
        if placed.len() >= max_labels {
            break;
        }
        let node = &layout.nodes[idx];
        let (sx, sy) = camera.world_to_screen(node.x, node.y, vp_w, vp_h);
        let r = node_screen_radius(node, zoom);
        if sx + r < 0.0 || sx - r > vp_w || sy + r < 0.0 || sy - r > vp_h {
            continue;
        }
        let raw_title = graph
            .node(&node.id)
            .map_or(node.id.as_str(), |gn| gn.title.as_str());
        let is_active = active_set.contains(&idx);
        let max_chars = if is_active {
            48
        } else if zoom < 1.25 {
            LABEL_MAX_CHARS_OVERVIEW
        } else if zoom < 1.85 {
            30
        } else {
            44
        };
        let text = truncate_label(raw_title, max_chars);
        if text.is_empty() {
            continue;
        }

        let w = (measure_text_w(&text) + 10.0).max(24.0);
        let h = LABEL_HEIGHT_PX;
        let slots = [
            LabelRect {
                x: sx - w * 0.5,
                y: sy + r + 5.0,
                w,
                h,
            },
            LabelRect {
                x: sx - w * 0.5,
                y: sy - r - 5.0 - h,
                w,
                h,
            },
            LabelRect {
                x: sx + r + 6.0,
                y: sy - h * 0.5,
                w,
                h,
            },
            LabelRect {
                x: sx - r - 6.0 - w,
                y: sy - h * 0.5,
                w,
                h,
            },
            LabelRect {
                x: sx + r * 0.5,
                y: sy + r + 4.0,
                w,
                h,
            },
            LabelRect {
                x: sx - r * 0.5 - w,
                y: sy + r + 4.0,
                w,
                h,
            },
            LabelRect {
                x: sx + r * 0.5,
                y: sy - r - 4.0 - h,
                w,
                h,
            },
            LabelRect {
                x: sx - r * 0.5 - w,
                y: sy - r - 4.0 - h,
                w,
                h,
            },
        ];

        let clear_slot = slots.into_iter().find(|&slot| {
            in_viewport(slot)
                && !placed.iter().any(|p| {
                    slot.overlaps(
                        LabelRect {
                            x: p.x,
                            y: p.y,
                            w: p.w,
                            h: p.h,
                        },
                        LABEL_MARGIN_X_PX,
                        LABEL_MARGIN_Y_PX,
                    )
                })
                && !node_obstacles
                    .iter()
                    .any(|&(obs_idx, obs_rect)| obs_idx != idx && slot.overlaps(obs_rect, 0.0, 0.0))
        });

        let chosen = clear_slot.or_else(|| {
            if !is_active {
                return None;
            }
            let overlap_cost = |slot: LabelRect| -> f32 {
                let label_area: f32 = placed
                    .iter()
                    .map(|p| {
                        slot.overlap_area(LabelRect {
                            x: p.x,
                            y: p.y,
                            w: p.w,
                            h: p.h,
                        })
                    })
                    .sum();
                let obs_area: f32 = node_obstacles
                    .iter()
                    .filter(|&&(obs_idx, _)| obs_idx != idx)
                    .map(|&(_, obs_rect)| slot.overlap_area(obs_rect))
                    .sum();
                label_area + obs_area
            };
            slots
                .into_iter()
                .filter(|&s| in_viewport(s))
                .min_by(|&a, &b| overlap_cost(a).total_cmp(&overlap_cost(b)))
                .or_else(|| {
                    let s = slots[0];
                    Some(LabelRect {
                        x: s.x.max(6.0).min((vp_w - 6.0 - w).max(6.0)),
                        y: s.y.max(6.0).min((vp_h - 6.0 - h).max(6.0)),
                        w,
                        h,
                    })
                })
        });

        if let Some(rect) = chosen {
            placed.push(LabelPlacement {
                node_idx: idx,
                text,
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h,
            });
        }
    }
    placed
}

fn effective_camera_for_viewport(
    layout: &GraphLayout,
    proj: &GraphProjection,
    scope: GraphScope,
    initialized: bool,
    saved: GraphCamera,
    viewport: (f32, f32),
) -> GraphCamera {
    if initialized {
        return saved;
    }
    let bounds = if proj.is_focus_mode {
        GraphBounds::from_nodes(proj.visible_nodes.iter().map(|&i| &layout.nodes[i]))
    } else if scope == GraphScope::Backbone {
        layout.backbone_bounds
    } else {
        layout.world_bounds
    };
    let mut cam = GraphCamera::default();
    cam.fit_bounds_insets(
        bounds,
        viewport.0,
        viewport.1,
        FIT_TOP_PADDING_PX,
        FIT_PADDING_PX,
        FIT_BOTTOM_PADDING_PX,
        FIT_PADDING_PX,
    );
    cam
}

fn hit_test_visible_node(
    layout: &GraphLayout,
    proj: &GraphProjection,
    camera: GraphCamera,
    bounds: Bounds<Pixels>,
    position: Point<Pixels>,
) -> Option<String> {
    let vp_w = f32::from(bounds.size.width);
    let vp_h = f32::from(bounds.size.height);
    if vp_w <= 0.0 || vp_h <= 0.0 {
        return None;
    }
    let sx = f32::from(position.x - bounds.origin.x);
    let sy = f32::from(position.y - bounds.origin.y);
    let (wx, wy) = camera.screen_to_world(sx, sy, vp_w, vp_h);
    let zoom = camera.zoom.max(GraphCamera::MIN_ZOOM);
    let pad = (8.0 / zoom).clamp(2.5, 22.0);

    // Fast path via SpatialGrid when the closest hit is visible.
    if let Some(hit) = layout.hit_test(wx, wy, pad)
        && let Some(&idx) = layout.node_index.get(&hit.id)
        && proj.visible_node_set.contains(&idx)
    {
        return Some(hit.id.clone());
    }

    // Filtered fallback when a hidden node sits inside the SpatialGrid cell.
    let mut best: Option<(usize, f32)> = None;
    for &idx in &proj.visible_nodes {
        let node = &layout.nodes[idx];
        let world_r = (node_screen_radius(node, zoom) + 5.0) / zoom;
        let hit_r = world_r.max(node.radius + pad * 0.5);
        let dist = (node.x - wx).hypot(node.y - wy);
        if dist <= hit_r && best.is_none_or(|(_, best_d)| dist < best_d) {
            best = Some((idx, dist));
        }
    }
    best.map(|(idx, _)| layout.nodes[idx].id.clone())
}

fn diamond_points(cx: f32, cy: f32, r: f32) -> [Point<Pixels>; 4] {
    [
        point(px(cx), px(cy - r)),
        point(px(cx + r), px(cy)),
        point(px(cx), px(cy + r)),
        point(px(cx - r), px(cy)),
    ]
}

fn point_in_frustum(x: f32, y: f32, vp_w: f32, vp_h: f32) -> bool {
    x >= -FRUSTUM_MARGIN_PX
        && x <= vp_w + FRUSTUM_MARGIN_PX
        && y >= -FRUSTUM_MARGIN_PX
        && y <= vp_h + FRUSTUM_MARGIN_PX
}

const fn kind_slot(kind: HubNodeKind) -> usize {
    match kind {
        HubNodeKind::Agent => 0,
        HubNodeKind::Skill => 1,
        HubNodeKind::Workflow => 2,
        HubNodeKind::Wiki => 3,
        HubNodeKind::Project => 4,
        HubNodeKind::Conversation => 5,
    }
}

struct GraphCanvasPrepaint {
    snapped_cam: GraphCamera,
    active_anchor: Option<usize>,
    keep_set: Option<HashSet<usize>>,
    agent_avatars: Vec<AnyElement>,
}

/// Renders the interactive Knowledge Graph canvas with floating control bars.
pub(super) fn render_graph_canvas_pane(
    app: &StudioApp,
    graph: &Arc<LinkGraph>,
    layout: &Arc<GraphLayout>,
    selected_node_id: Option<&str>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let gp = GraphPalette::for_palette(p, app.is_dark);

    let (scope, kind_mask, cam_saved, cam_initialized, hovered_id, focus_root_id) = {
        let st = hub_state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            st.graph_view.scope,
            st.graph_view.kind_mask,
            st.graph_view.camera,
            st.graph_view.camera_initialized,
            st.graph_view.hovered_node_id.clone(),
            st.graph_view.focus_root_id.clone(),
        )
    };

    let proj = Arc::new(GraphProjection::build(
        graph,
        layout,
        scope,
        kind_mask,
        focus_root_id.as_deref(),
    ));

    let hovered_idx = hovered_id
        .as_deref()
        .and_then(|id| layout.node_index.get(id).copied())
        .filter(|idx| proj.visible_node_set.contains(idx));
    let selected_idx = selected_node_id
        .and_then(|id| layout.node_index.get(id).copied())
        .filter(|idx| proj.visible_node_set.contains(idx));
    let focus_idx = focus_root_id
        .as_deref()
        .and_then(|id| layout.node_index.get(id).copied())
        .filter(|idx| proj.visible_node_set.contains(idx));

    // Snapshot lightweight Arc<RenderImage> handles for visible agents so prepaint paints real portraits.
    let mut agent_portraits: HashMap<String, Arc<RenderImage>> = HashMap::new();
    for &idx in &proj.visible_nodes {
        let node = &layout.nodes[idx];
        if node.kind == HubNodeKind::Agent {
            let slug = node.id.strip_prefix("agent:").unwrap_or(&node.id);
            let aid = AgentId::new(slug);
            if let Some(img_handle) = app.portrait_for(&aid) {
                app.track_image(&img_handle);
                agent_portraits.insert(node.id.clone(), img_handle);
            }
        }
    }

    let prepaint_graph = Arc::clone(graph);
    let prepaint_layout = Arc::clone(layout);
    let prepaint_proj = Arc::clone(&proj);
    let paint_graph = Arc::clone(graph);
    let paint_layout = Arc::clone(layout);
    let paint_proj = Arc::clone(&proj);

    let canvas_el = canvas(
        move |bounds, window, cx| {
            let vp_w = f32::from(bounds.size.width);
            let vp_h = f32::from(bounds.size.height);
            let cam = effective_camera_for_viewport(
                &prepaint_layout,
                &prepaint_proj,
                scope,
                cam_initialized,
                cam_saved,
                (vp_w, vp_h),
            );
            {
                let mut st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                st.graph_view.canvas_bounds = Some(bounds);
                st.graph_view.camera = cam;
            }

            let snapped_cam = cam.snapped_center(vp_w, vp_h, window.scale_factor());
            let active_anchor = hovered_idx.or(selected_idx);
            let keep_set: Option<HashSet<usize>> = active_anchor.map(|anchor| {
                let mut set = one_hop_neighbor_indices(&prepaint_graph, &prepaint_layout, anchor);
                set.insert(anchor);
                set
            });

            let mut agent_avatars = Vec::new();
            if vp_w > 0.0 && vp_h > 0.0 {
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);
                for &idx in &prepaint_proj.visible_nodes {
                    let node = &prepaint_layout.nodes[idx];
                    if node.kind != HubNodeKind::Agent {
                        continue;
                    }
                    let Some(portrait) = agent_portraits.get(&node.id) else {
                        continue;
                    };
                    let (sx, sy) = snapped_cam.world_to_screen(node.x, node.y, vp_w, vp_h);
                    if !point_in_frustum(sx, sy, vp_w, vp_h) {
                        continue;
                    }
                    let r = node_screen_radius(node, snapped_cam.zoom);
                    let avatar_size = (r * 1.72).max(16.0);
                    let dimmed = keep_set.as_ref().is_some_and(|keep| !keep.contains(&idx));
                    let mut el = div()
                        .size(px(avatar_size))
                        .rounded_full()
                        .overflow_hidden()
                        .when(dimmed, |s| s.opacity(gp.dimmed_alpha))
                        .child(
                            img(Arc::clone(portrait))
                                .size_full()
                                .rounded_full()
                                .object_fit(ObjectFit::Cover),
                        )
                        .into_any_element();
                    let origin = point(
                        px(ox + sx - avatar_size * 0.5),
                        px(oy + sy - avatar_size * 0.5),
                    );
                    el.prepaint_as_root(
                        origin,
                        size(
                            AvailableSpace::Definite(px(avatar_size)),
                            AvailableSpace::Definite(px(avatar_size)),
                        ),
                        window,
                        cx,
                    );
                    agent_avatars.push(el);
                }
            }

            GraphCanvasPrepaint {
                snapped_cam,
                active_anchor,
                keep_set,
                agent_avatars,
            }
        },
        move |bounds, prepaint, window, cx| {
            let vp_w = f32::from(bounds.size.width);
            let vp_h = f32::from(bounds.size.height);
            if vp_w <= 0.0 || vp_h <= 0.0 {
                return;
            }
            let snapped_cam = prepaint.snapped_cam;
            let ox = f32::from(bounds.origin.x);
            let oy = f32::from(bounds.origin.y);
            let active_anchor = prepaint.active_anchor;
            let highlight_anchor = active_anchor.or(focus_idx);
            let keep_set = prepaint.keep_set;

            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                // 1. Batched edges via PathBuilder.
                let mut solid_ambient = PathBuilder::stroke(px(1.1));
                let mut soft_ambient = PathBuilder::stroke(px(1.0)).dash_array(&[px(4.0), px(4.0)]);
                let mut active_solid: [PathBuilder; 6] =
                    std::array::from_fn(|_| PathBuilder::stroke(px(1.9)));
                let mut active_soft = PathBuilder::stroke(px(1.4)).dash_array(&[px(4.0), px(3.0)]);
                let mut has_solid_ambient = false;
                let mut has_soft_ambient = false;
                let mut has_active_solid = [false; 6];
                let mut has_active_soft = false;

                for &(u, v, kind) in &paint_proj.visible_edges {
                    let na = &paint_layout.nodes[u];
                    let nb = &paint_layout.nodes[v];
                    let (ax, ay) = snapped_cam.world_to_screen(na.x, na.y, vp_w, vp_h);
                    let (bx, by) = snapped_cam.world_to_screen(nb.x, nb.y, vp_w, vp_h);
                    if !point_in_frustum(ax, ay, vp_w, vp_h)
                        && !point_in_frustum(bx, by, vp_w, vp_h)
                    {
                        continue;
                    }
                    let pa = point(px(ox + ax), px(oy + ay));
                    let pb = point(px(ox + bx), px(oy + by));
                    let is_incident = highlight_anchor.is_some_and(|a| u == a || v == a);
                    let is_operational = matches!(kind, EdgeKind::Declared | EdgeKind::Routing);

                    if let Some(anchor) = highlight_anchor.filter(|_| is_incident) {
                        if is_operational {
                            let other = if u == anchor { v } else { u };
                            let slot = kind_slot(paint_layout.nodes[other].kind);
                            active_solid[slot].move_to(pa);
                            active_solid[slot].line_to(pb);
                            has_active_solid[slot] = true;
                        } else {
                            active_soft.move_to(pa);
                            active_soft.line_to(pb);
                            has_active_soft = true;
                        }
                    } else if is_operational {
                        solid_ambient.move_to(pa);
                        solid_ambient.line_to(pb);
                        has_solid_ambient = true;
                    } else {
                        soft_ambient.move_to(pa);
                        soft_ambient.line_to(pb);
                        has_soft_ambient = true;
                    }
                }

                let dim_factor = if active_anchor.is_some() { 0.40 } else { 1.0 };
                if has_soft_ambient && let Ok(path) = soft_ambient.build() {
                    window.paint_path(path, gp.edge_soft.opacity(dim_factor));
                }
                if has_solid_ambient && let Ok(path) = solid_ambient.build() {
                    window.paint_path(path, gp.edge_solid.opacity(dim_factor));
                }
                if has_active_soft && let Ok(path) = active_soft.build() {
                    window.paint_path(path, gp.wiki.opacity(0.75));
                }
                let slot_colors = [
                    gp.agent,
                    gp.skill,
                    gp.workflow,
                    gp.wiki,
                    gp.project,
                    gp.conversation,
                ];
                for (slot, builder) in active_solid.into_iter().enumerate() {
                    if has_active_solid[slot] && let Ok(path) = builder.build() {
                        window.paint_path(path, slot_colors[slot]);
                    }
                }

                // 2. Nodes: distinct geometric shapes per HubNodeKind.
                let mut wiki_cutout = PathBuilder::stroke(px(1.5));
                let mut wiki_fill = PathBuilder::fill();
                let mut wiki_fill_dim = PathBuilder::fill();
                let mut conv_bg = PathBuilder::fill();
                let mut conv_stroke = PathBuilder::stroke(px(1.8));
                let mut conv_stroke_dim = PathBuilder::stroke(px(1.8));
                let mut has_wiki_cutout = false;
                let mut has_wiki = false;
                let mut has_wiki_dim = false;
                let mut has_conv_bg = false;
                let mut has_conv = false;
                let mut has_conv_dim = false;

                let is_node_dimmed =
                    |idx: usize| -> bool { keep_set.as_ref().is_some_and(|k| !k.contains(&idx)) };

                for &idx in &paint_proj.visible_nodes {
                    let node = &paint_layout.nodes[idx];
                    let (sx, sy) = snapped_cam.world_to_screen(node.x, node.y, vp_w, vp_h);
                    if !point_in_frustum(sx, sy, vp_w, vp_h) {
                        continue;
                    }
                    let r = node_screen_radius(node, snapped_cam.zoom);
                    let (node_x, node_y) = (ox + sx, oy + sy);
                    let dimmed = is_node_dimmed(idx);
                    let base_color = gp.kind_color(node.kind);
                    let color = if dimmed {
                        base_color.opacity(gp.dimmed_alpha)
                    } else {
                        base_color
                    };

                    match node.kind {
                        HubNodeKind::Agent => {
                            let outer = r + 1.5;
                            window.paint_quad(quad(
                                Bounds::new(
                                    point(px(node_x - outer), px(node_y - outer)),
                                    size(px(outer * 2.0), px(outer * 2.0)),
                                ),
                                px(outer),
                                gp.node_cutout,
                                px(0.0),
                                transparent_black(),
                                BorderStyle::Solid,
                            ));
                            window.paint_quad(quad(
                                Bounds::new(
                                    point(px(node_x - r), px(node_y - r)),
                                    size(px(r * 2.0), px(r * 2.0)),
                                ),
                                px(r),
                                gp.canvas_bg,
                                px(1.8),
                                color,
                                BorderStyle::Solid,
                            ));
                        }
                        HubNodeKind::Workflow => {
                            window.paint_quad(quad(
                                Bounds::new(
                                    point(px(node_x - r), px(node_y - r)),
                                    size(px(r * 2.0), px(r * 2.0)),
                                ),
                                px(4.0),
                                color,
                                px(1.5),
                                gp.node_cutout,
                                BorderStyle::Solid,
                            ));
                        }
                        HubNodeKind::Project => {
                            let outer = r + 1.5;
                            window.paint_quad(quad(
                                Bounds::new(
                                    point(px(node_x - outer), px(node_y - outer)),
                                    size(px(outer * 2.0), px(outer * 2.0)),
                                ),
                                px(3.5),
                                gp.node_cutout,
                                px(0.0),
                                transparent_black(),
                                BorderStyle::Solid,
                            ));
                            window.paint_quad(quad(
                                Bounds::new(
                                    point(px(node_x - r), px(node_y - r)),
                                    size(px(r * 2.0), px(r * 2.0)),
                                ),
                                px(2.5),
                                gp.canvas_bg,
                                px(2.0),
                                color,
                                BorderStyle::Solid,
                            ));
                        }
                        HubNodeKind::Wiki => {
                            let pts = diamond_points(node_x, node_y, r);
                            wiki_cutout.add_polygon(&pts, true);
                            has_wiki_cutout = true;
                            if dimmed {
                                wiki_fill_dim.add_polygon(&pts, true);
                                has_wiki_dim = true;
                            } else {
                                wiki_fill.add_polygon(&pts, true);
                                has_wiki = true;
                            }
                        }
                        HubNodeKind::Conversation => {
                            let pts = diamond_points(node_x, node_y, r);
                            conv_bg.add_polygon(&pts, true);
                            has_conv_bg = true;
                            if dimmed {
                                conv_stroke_dim.add_polygon(&pts, true);
                                has_conv_dim = true;
                            } else {
                                conv_stroke.add_polygon(&pts, true);
                                has_conv = true;
                            }
                        }
                        HubNodeKind::Skill => {
                            window.paint_quad(quad(
                                Bounds::new(
                                    point(px(node_x - r), px(node_y - r)),
                                    size(px(r * 2.0), px(r * 2.0)),
                                ),
                                px(r),
                                color,
                                px(1.4),
                                gp.node_cutout,
                                BorderStyle::Solid,
                            ));
                        }
                    }

                    // Active focus, selected, or hover rings.
                    if focus_idx == Some(idx) {
                        let ring_r = r + 5.0;
                        window.paint_quad(quad(
                            Bounds::new(
                                point(px(node_x - ring_r), px(node_y - ring_r)),
                                size(px(ring_r * 2.0), px(ring_r * 2.0)),
                            ),
                            px(ring_r),
                            transparent_black(),
                            px(2.4),
                            gp.focus_ring,
                            BorderStyle::Solid,
                        ));
                    } else if selected_idx == Some(idx) {
                        let ring_r = r + 4.5;
                        window.paint_quad(quad(
                            Bounds::new(
                                point(px(node_x - ring_r), px(node_y - ring_r)),
                                size(px(ring_r * 2.0), px(ring_r * 2.0)),
                            ),
                            px(ring_r),
                            transparent_black(),
                            px(2.2),
                            gp.selection_ring,
                            BorderStyle::Solid,
                        ));
                    } else if hovered_idx == Some(idx) {
                        let ring_r = r + 3.5;
                        window.paint_quad(quad(
                            Bounds::new(
                                point(px(node_x - ring_r), px(node_y - ring_r)),
                                size(px(ring_r * 2.0), px(ring_r * 2.0)),
                            ),
                            px(ring_r),
                            transparent_black(),
                            px(1.6),
                            gp.hover_ring,
                            BorderStyle::Solid,
                        ));
                    }
                }

                if has_wiki && let Ok(path) = wiki_fill.build() {
                    window.paint_path(path, gp.wiki);
                }
                if has_wiki_dim && let Ok(path) = wiki_fill_dim.build() {
                    window.paint_path(path, gp.wiki.opacity(gp.dimmed_alpha));
                }
                if has_wiki_cutout && let Ok(path) = wiki_cutout.build() {
                    window.paint_path(path, gp.node_cutout);
                }
                if has_conv_bg && let Ok(path) = conv_bg.build() {
                    window.paint_path(path, gp.canvas_bg);
                }
                if has_conv && let Ok(path) = conv_stroke.build() {
                    window.paint_path(path, gp.conversation);
                }
                if has_conv_dim && let Ok(path) = conv_stroke_dim.build() {
                    window.paint_path(path, gp.conversation.opacity(gp.dimmed_alpha));
                }

                // 2.5. Agent portraits painted cleanly inside their rings.
                for mut avatar in prepaint.agent_avatars {
                    avatar.paint(window, cx);
                }

                // 3. Zoom-tiered labels with greedy AABB collision culling.
                let active_nodes: Vec<usize> = [hovered_idx, selected_idx, focus_idx]
                    .into_iter()
                    .flatten()
                    .collect();
                let label_font = Font {
                    family: SharedString::from(UI_FONT),
                    ..Font::default()
                };
                let font_size = px(11.0);
                let labels = compute_visible_labels_measured(
                    &paint_graph,
                    &paint_layout,
                    &paint_proj,
                    snapped_cam,
                    (vp_w, vp_h),
                    &active_nodes,
                    MAX_VISIBLE_LABELS,
                    |text| {
                        let run = TextRun {
                            len: text.len(),
                            font: label_font.clone(),
                            color: gp.label_text,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        f32::from(
                            window
                                .text_system()
                                .shape_line(
                                    SharedString::from(text.to_owned()),
                                    font_size,
                                    &[run],
                                    None,
                                )
                                .width(),
                        )
                    },
                );

                for lp in labels {
                    let dimmed = is_node_dimmed(lp.node_idx);
                    let is_active = active_nodes.contains(&lp.node_idx);
                    let text_color = if dimmed {
                        gp.label_text_secondary.opacity(gp.dimmed_alpha)
                    } else if is_active {
                        gp.label_text
                    } else {
                        gp.label_text_secondary
                    };
                    let pill_bg = if dimmed {
                        gp.label_pill_bg.opacity(0.35)
                    } else {
                        gp.label_pill_bg
                    };
                    let run = TextRun {
                        len: lp.text.len(),
                        font: label_font.clone(),
                        color: text_color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped = window.text_system().shape_line(
                        SharedString::from(lp.text.clone()),
                        font_size,
                        &[run],
                        None,
                    );
                    window.paint_quad(quad(
                        Bounds::new(
                            point(px(ox + lp.x), px(oy + lp.y)),
                            size(px(lp.w), px(lp.h)),
                        ),
                        px(4.0),
                        pill_bg,
                        px(0.0),
                        transparent_black(),
                        BorderStyle::Solid,
                    ));
                    let pad_x = ((lp.w - f32::from(shaped.width())) * 0.5).max(5.0);
                    let _ = shaped.paint(
                        point(px(ox + lp.x + pad_x), px(oy + lp.y + 2.0)),
                        px(14.0),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            });
        },
    )
    .size_full();

    let move_layout = Arc::clone(layout);
    let move_proj = Arc::clone(&proj);
    let up_layout = Arc::clone(layout);
    let up_proj = Arc::clone(&proj);

    let surface = div()
        .id("hub-graph-surface")
        .size_full()
        .on_hover(cx.listener(|_this, hovered: &bool, _window, cx| {
            if !*hovered {
                let changed = {
                    let mut st = hub_state()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    st.graph_view.hovered_node_id.take().is_some()
                };
                if changed {
                    cx.notify();
                }
            }
        }))
        .on_scroll(cx.listener(|_this, event: &ScrollEvent, _window, cx| {
            let updated = {
                let mut st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(bounds) = st.graph_view.canvas_bounds {
                    let vp_w = f32::from(bounds.size.width);
                    let vp_h = f32::from(bounds.size.height);
                    if vp_w > 0.0 && vp_h > 0.0 {
                        let factor = match event.delta {
                            ScrollDelta::Lines(delta) => (1.0 + delta.y * 0.12).clamp(0.5, 2.0),
                            ScrollDelta::Pixels(delta) => {
                                (1.0 + f32::from(delta.y) * 0.0018).clamp(0.5, 2.0)
                            }
                        };
                        let local_x = f32::from(event.position.x - bounds.origin.x);
                        let local_y = f32::from(event.position.y - bounds.origin.y);
                        st.graph_view
                            .camera
                            .zoom_at_cursor(local_x, local_y, factor, vp_w, vp_h);
                        st.graph_view.camera_initialized = true;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if updated {
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, event: &MouseDownEvent, _window, cx| {
                {
                    let mut st = hub_state()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let cam = st.graph_view.camera;
                    st.graph_view.drag_start = Some((event.position, cam.center_x, cam.center_y));
                    st.graph_view.dragged = false;
                }
                cx.stop_propagation();
            }),
        )
        .on_mouse_move(cx.listener(move |_this, event: &MouseMoveEvent, _window, cx| {
            let (bounds, cam, drag_info, was_dragged) = {
                let st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (
                    st.graph_view.canvas_bounds,
                    st.graph_view.camera,
                    st.graph_view.drag_start,
                    st.graph_view.dragged,
                )
            };

            if let Some((start_pos, start_cx, start_cy)) = drag_info
                && event.pressed_button == Some(MouseButton::Left)
            {
                let dx = f32::from(event.position.x - start_pos.x);
                let dy = f32::from(event.position.y - start_pos.y);
                if was_dragged || dx.hypot(dy) > DRAG_THRESHOLD_PX {
                    let z = cam.zoom.max(GraphCamera::MIN_ZOOM);
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.graph_view.dragged = true;
                        st.graph_view.camera_initialized = true;
                        st.graph_view.camera.center_x = start_cx - dx / z;
                        st.graph_view.camera.center_y = start_cy - dy / z;
                    }
                    cx.notify();
                }
                return;
            }

            let Some(bounds) = bounds else {
                return;
            };
            let hit = hit_test_visible_node(&move_layout, &move_proj, cam, bounds, event.position);
            let changed = {
                let mut st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if st.graph_view.hovered_node_id == hit {
                    false
                } else {
                    st.graph_view.hovered_node_id = hit;
                    true
                }
            };
            if changed {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseUpEvent, _window, cx| {
                let (bounds, cam, had_drag, was_dragged, prev_click) = {
                    let mut st = hub_state()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let res = (
                        st.graph_view.canvas_bounds,
                        st.graph_view.camera,
                        st.graph_view.drag_start.is_some(),
                        st.graph_view.dragged,
                        st.graph_view.last_click.clone(),
                    );
                    st.graph_view.drag_start = None;
                    st.graph_view.dragged = false;
                    res
                };

                if !had_drag || was_dragged {
                    return;
                }
                let Some(bounds) = bounds else {
                    return;
                };
                let Some(hit_id) =
                    hit_test_visible_node(&up_layout, &up_proj, cam, bounds, event.position)
                else {
                    return;
                };

                let is_double = prev_click.is_some_and(|(at, prev_id)| {
                    prev_id == hit_id && at.elapsed() <= Duration::from_millis(DOUBLE_CLICK_MS)
                });
                if is_double {
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.graph_view.last_click = None;
                        if st.graph_view.focus_root_id.as_deref() == Some(hit_id.as_str()) {
                            st.graph_view.focus_root_id = None;
                        } else {
                            st.graph_view.focus_root_id = Some(hit_id.clone());
                        }
                        st.graph_view.camera_initialized = false;
                    }
                    navigate_to_graph_node(this, &hit_id, true, cx);
                } else {
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.graph_view.last_click = Some((Instant::now(), hit_id.clone()));
                    }
                    navigate_to_graph_node(this, &hit_id, true, cx);
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|_this, _event: &MouseUpEvent, _window, _cx| {
                let mut st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                st.graph_view.drag_start = None;
                st.graph_view.dragged = false;
            }),
        )
        .child(canvas_el);

    let focus_title = focus_root_id.as_deref().map(|fid| {
        graph
            .node(fid)
            .map_or_else(|| fid.to_owned(), |n| n.title.clone())
    });

    let top_controls = render_floating_top_bar(scope, kind_mask, focus_title, gp, p, cx);
    let bottom_left =
        render_floating_bottom_left_badge(proj.visible_nodes.len(), proj.visible_edges.len(), p);
    let bottom_right = render_floating_bottom_right_zoom(cam_saved.zoom, p, cx);

    div()
        .id("hub-graph-canvas-container")
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .min_h_0()
        .rounded(px(14.0))
        .border_1()
        .border_color(p.hairline)
        .overflow_hidden()
        .bg(gp.canvas_bg)
        .child(surface)
        .child(top_controls)
        .child(bottom_left)
        .child(bottom_right)
        .into_any_element()
}

fn render_floating_top_bar(
    scope: GraphScope,
    mask: GraphKindMask,
    focus_title: Option<String>,
    gp: GraphPalette,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let kind_items = [
        ("Agents", HubNodeKind::Agent, mask.agents, gp.agent),
        ("Skills", HubNodeKind::Skill, mask.skills, gp.skill),
        (
            "Workflows",
            HubNodeKind::Workflow,
            mask.workflows,
            gp.workflow,
        ),
        ("Wiki", HubNodeKind::Wiki, mask.wiki, gp.wiki),
        ("Projects", HubNodeKind::Project, mask.projects, gp.project),
    ];

    div()
        .absolute()
        .top(px(10.0))
        .left(px(10.0))
        .right(px(10.0))
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        // Backbone | All scope pill
        .child(
            div()
                .id("hub-graph-scope-group")
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .h_flex()
                .items_center()
                .gap(px(2.0))
                .p(px(2.5))
                .rounded(px(10.0))
                .bg(p.surface_elevated.opacity(0.94))
                .border_1()
                .border_color(p.hairline_strong)
                .child(scope_chip(
                    "graph-scope-backbone",
                    "Backbone",
                    scope == GraphScope::Backbone,
                    GraphScope::Backbone,
                    p,
                    cx,
                ))
                .child(scope_chip(
                    "graph-scope-all",
                    "All",
                    scope == GraphScope::All,
                    GraphScope::All,
                    p,
                    cx,
                )),
        )
        // Kind filter toggles
        .child(
            div()
                .id("hub-graph-kind-group")
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.0))
                .p(px(2.5))
                .rounded(px(10.0))
                .bg(p.surface_elevated.opacity(0.94))
                .border_1()
                .border_color(p.hairline_strong)
                .children(kind_items.into_iter().map(|(label, kind, enabled, dot)| {
                    div()
                        .id(SharedString::from(format!("graph-kind-{}", kind.as_str())))
                        .h_flex()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(8.0))
                        .py(px(3.5))
                        .rounded(px(7.0))
                        .cursor_pointer()
                        .bg(if enabled {
                            p.surface_active
                        } else {
                            transparent_black()
                        })
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |_this, _, _w, cx| {
                            {
                                let mut st = hub_state()
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                st.graph_view.kind_mask.toggle(kind);
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .size(px(7.0))
                                .rounded_full()
                                .bg(if enabled { dot } else { dot.opacity(0.28) }),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(if enabled { p.text } else { p.text_muted })
                                .whitespace_nowrap()
                                .child(label),
                        )
                })),
        )
        // Active 1-hop focus breadcrumb chip
        .when_some(focus_title, |el, title| {
            el.child(
                div()
                    .id("graph-focus-clear")
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(9.0))
                    .py(px(4.5))
                    .rounded(px(10.0))
                    .bg(p.surface_elevated.opacity(0.96))
                    .border_1()
                    .border_color(p.dot_amber.opacity(0.65))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.surface_hover))
                    .on_click(cx.listener(|_this, _, _w, cx| {
                        {
                            let mut st = hub_state()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            st.graph_view.focus_root_id = None;
                            st.graph_view.camera_initialized = false;
                        }
                        cx.notify();
                    }))
                    .child(div().size(px(6.0)).rounded_full().bg(p.dot_amber))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.text)
                            .whitespace_nowrap()
                            .child(format!("Focus: {}", truncate_label(&title, 26))),
                    )
                    .child(icon_svg("icons/x.svg", 11.5, p.text_muted)),
            )
        })
}

fn scope_chip(
    id: &'static str,
    label: &'static str,
    active: bool,
    target_scope: GraphScope,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(9.0))
        .py(px(3.5))
        .rounded(px(7.0))
        .cursor_pointer()
        .text_size(px(11.5))
        .font_medium()
        .whitespace_nowrap()
        .bg(if active {
            p.surface_active
        } else {
            transparent_black()
        })
        .text_color(if active { p.text } else { p.text_muted })
        .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
        .on_click(cx.listener(move |_this, _, _w, cx| {
            {
                let mut st = hub_state()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if st.graph_view.scope != target_scope {
                    st.graph_view.scope = target_scope;
                    st.graph_view.camera_initialized = false;
                }
            }
            cx.notify();
        }))
        .child(label)
}

fn render_floating_bottom_left_badge(
    node_count: usize,
    edge_count: usize,
    p: Palette,
) -> Stateful<Div> {
    div()
        .id("hub-graph-count-badge")
        .absolute()
        .bottom(px(10.0))
        .left(px(10.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .px(px(9.0))
        .py(px(4.5))
        .rounded(px(9.0))
        .bg(p.surface_elevated.opacity(0.90))
        .border_1()
        .border_color(p.hairline)
        .text_size(px(11.0))
        .text_color(p.text_muted)
        .whitespace_nowrap()
        .child(format!(
            "{node_count} nodes · {edge_count} links · Double-click to focus 1-hop"
        ))
}

fn render_floating_bottom_right_zoom(
    zoom: f32,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let zoom_pct = (zoom * 100.0).round() as u32;
    div()
        .id("hub-graph-zoom-bar")
        .absolute()
        .bottom(px(10.0))
        .right(px(10.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .h_flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.5))
        .rounded(px(10.0))
        .bg(p.surface_elevated.opacity(0.94))
        .border_1()
        .border_color(p.hairline_strong)
        .child(
            div()
                .id("graph-zoom-out")
                .px(px(7.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(|_this, _, _w, cx| {
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.graph_view.camera.zoom = (st.graph_view.camera.zoom / 1.25)
                            .clamp(GraphCamera::MIN_ZOOM, GraphCamera::MAX_ZOOM);
                        st.graph_view.camera_initialized = true;
                    }
                    cx.notify();
                }))
                .child(icon_svg("icons/zoom-out.svg", 13.0, p.text_secondary)),
        )
        .child(
            div()
                .px(px(6.0))
                .text_size(px(11.0))
                .text_color(p.text_secondary)
                .whitespace_nowrap()
                .child(format!("{zoom_pct}%")),
        )
        .child(
            div()
                .id("graph-zoom-in")
                .px(px(7.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(|_this, _, _w, cx| {
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.graph_view.camera.zoom = (st.graph_view.camera.zoom * 1.25)
                            .clamp(GraphCamera::MIN_ZOOM, GraphCamera::MAX_ZOOM);
                        st.graph_view.camera_initialized = true;
                    }
                    cx.notify();
                }))
                .child(icon_svg("icons/zoom-in.svg", 13.0, p.text_secondary)),
        )
        .child(
            div()
                .id("graph-zoom-fit")
                .h_flex()
                .items_center()
                .gap(px(4.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .text_size(px(11.5))
                .text_color(p.text)
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(|_this, _, _w, cx| {
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.graph_view.camera_initialized = false;
                    }
                    cx.notify();
                }))
                .child(icon_svg("icons/maximize-2.svg", 11.5, p.text_secondary))
                .child("Fit"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use vh_vault::{GraphEdge, GraphNode, SpatialGrid};

    fn sample_graph_and_layout() -> (LinkGraph, GraphLayout) {
        let mut graph = LinkGraph::default();
        let specs = [
            ("agent:vega", HubNodeKind::Agent, "Vega", 0.0_f32, 0.0_f32),
            ("agent:echo", HubNodeKind::Agent, "Echo", 120.0, 0.0),
            (
                "skill:video-polish",
                HubNodeKind::Skill,
                "video-polish",
                60.0,
                90.0,
            ),
            (
                "workflow:wf-001",
                HubNodeKind::Workflow,
                "WF-001 Launch",
                -110.0,
                80.0,
            ),
            (
                "wiki:index",
                HubNodeKind::Wiki,
                "Master Index",
                10.0,
                -110.0,
            ),
            (
                "wiki:isolated",
                HubNodeKind::Wiki,
                "Isolated Note",
                260.0,
                -140.0,
            ),
        ];

        for (id, kind, title, _, _) in specs {
            graph.nodes.insert(
                id.to_owned(),
                GraphNode {
                    id: id.to_owned(),
                    kind,
                    title: title.to_owned(),
                    rel_path: format!("{id}.md"),
                    tags: Vec::new(),
                    parent_id: None,
                    description: None,
                },
            );
            graph.by_kind.entry(kind).or_default().push(id.to_owned());
        }

        let edges = vec![
            GraphEdge {
                source: "agent:vega".to_owned(),
                target: "skill:video-polish".to_owned(),
                kind: EdgeKind::Declared,
            },
            GraphEdge {
                source: "agent:vega".to_owned(),
                target: "agent:echo".to_owned(),
                kind: EdgeKind::Declared,
            },
            GraphEdge {
                source: "workflow:wf-001".to_owned(),
                target: "agent:vega".to_owned(),
                kind: EdgeKind::Routing,
            },
            GraphEdge {
                source: "agent:echo".to_owned(),
                target: "wiki:index".to_owned(),
                kind: EdgeKind::InText,
            },
        ];
        for e in &edges {
            graph
                .forward
                .entry(e.source.clone())
                .or_default()
                .push(e.clone());
            graph
                .reverse
                .entry(e.target.clone())
                .or_default()
                .push(e.clone());
        }
        graph.edges = edges;

        let mut nodes = Vec::new();
        let mut node_index = BTreeMap::new();
        for (idx, (id, kind, _, x, y)) in specs.into_iter().enumerate() {
            let degree = graph.outgoing(id).len() + graph.backlinks(id).len();
            nodes.push(LayoutNode {
                id: id.to_owned(),
                kind,
                x,
                y,
                radius: 14.0,
                degree,
            });
            node_index.insert(id.to_owned(), idx);
        }
        let world_bounds = GraphBounds::from_nodes(nodes.iter());
        let backbone_bounds = GraphBounds::from_nodes(nodes.iter().filter(|n| n.degree > 0));
        let grid = SpatialGrid::build(&nodes, vh_vault::SPATIAL_GRID_CELL_PX);
        let layout = GraphLayout {
            nodes,
            node_index,
            grid,
            world_bounds,
            backbone_bounds,
        };
        (graph, layout)
    }

    #[::core::prelude::v1::test]
    fn camera_world_screen_roundtrip_and_zoom_anchor_invariance() {
        let mut cam = GraphCamera {
            center_x: 42.5,
            center_y: -31.25,
            zoom: 1.4,
        };
        let (vp_w, vp_h) = (1200.0, 760.0);

        for (wx, wy) in [(-300.0, -200.0), (0.0, 0.0), (180.5, 240.25)] {
            let (sx, sy) = cam.world_to_screen(wx, wy, vp_w, vp_h);
            let (rw, ry) = cam.screen_to_world(sx, sy, vp_w, vp_h);
            assert!((rw - wx).abs() < 1e-3);
            assert!((ry - wy).abs() < 1e-3);
        }

        let (cursor_x, cursor_y) = (860.0, 290.0);
        let before = cam.screen_to_world(cursor_x, cursor_y, vp_w, vp_h);
        cam.zoom_at_cursor(cursor_x, cursor_y, 1.5, vp_w, vp_h);
        let after = cam.screen_to_world(cursor_x, cursor_y, vp_w, vp_h);
        assert!((before.0 - after.0).abs() < 1e-3);
        assert!((before.1 - after.1).abs() < 1e-3);

        // Pan by screen delta shifts center inversely by zoom.
        let origin_x = cam.center_x;
        let origin_y = cam.center_y;
        let prev_zoom = cam.zoom;
        cam.pan_by_screen(28.0, -14.0);
        assert!((cam.center_x - (origin_x - 28.0 / prev_zoom)).abs() < 1e-3);
        assert!((cam.center_y - (origin_y + 14.0 / prev_zoom)).abs() < 1e-3);

        // Zoom clamping bounds.
        cam.zoom_at_cursor(cursor_x, cursor_y, 100.0, vp_w, vp_h);
        assert!((cam.zoom - GraphCamera::MAX_ZOOM).abs() < 1e-5);
        cam.zoom_at_cursor(cursor_x, cursor_y, 0.001, vp_w, vp_h);
        assert!((cam.zoom - GraphCamera::MIN_ZOOM).abs() < 1e-5);
    }

    #[::core::prelude::v1::test]
    fn camera_fit_bounds_contains_all_corners() {
        let mut cam = GraphCamera::default();
        let bounds = GraphBounds {
            min_x: -420.0,
            min_y: -260.0,
            max_x: 380.0,
            max_y: 310.0,
        };
        let (vp_w, vp_h) = (1000.0, 700.0);
        cam.fit_bounds(bounds, vp_w, vp_h, 40.0);
        for (wx, wy) in [
            (bounds.min_x, bounds.min_y),
            (bounds.max_x, bounds.min_y),
            (bounds.min_x, bounds.max_y),
            (bounds.max_x, bounds.max_y),
        ] {
            let (sx, sy) = cam.world_to_screen(wx, wy, vp_w, vp_h);
            assert!(sx >= 39.5 && sx <= vp_w - 39.5);
            assert!(sy >= 39.5 && sy <= vp_h - 39.5);
        }
    }

    #[::core::prelude::v1::test]
    fn kind_mask_and_scope_and_one_hop_neighborhood_filtering() {
        let (graph, layout) = sample_graph_and_layout();
        let mut mask = GraphKindMask::default();

        // Backbone hides isolated non-agent wiki node.
        let backbone = GraphProjection::build(&graph, &layout, GraphScope::Backbone, mask, None);
        let iso_idx = layout.node_index["wiki:isolated"];
        assert!(!backbone.visible_node_set.contains(&iso_idx));

        // All scope includes isolated wiki node.
        let all = GraphProjection::build(&graph, &layout, GraphScope::All, mask, None);
        assert!(all.visible_node_set.contains(&iso_idx));

        // Toggling skills removes skill nodes from projection.
        mask.toggle(HubNodeKind::Skill);
        let no_skills = GraphProjection::build(&graph, &layout, GraphScope::All, mask, None);
        let skill_idx = layout.node_index["skill:video-polish"];
        assert!(!no_skills.visible_node_set.contains(&skill_idx));

        // 1-hop neighborhood focus around agent:vega includes vega, echo, skill:video-polish, wf-001, but NOT wiki:index (2 hops away).
        let full_mask = GraphKindMask::default();
        let focused = GraphProjection::build(
            &graph,
            &layout,
            GraphScope::All,
            full_mask,
            Some("agent:vega"),
        );
        assert!(focused.is_focus_mode);
        assert!(
            focused
                .visible_node_set
                .contains(&layout.node_index["agent:vega"])
        );
        assert!(
            focused
                .visible_node_set
                .contains(&layout.node_index["agent:echo"])
        );
        assert!(
            focused
                .visible_node_set
                .contains(&layout.node_index["skill:video-polish"])
        );
        assert!(
            focused
                .visible_node_set
                .contains(&layout.node_index["workflow:wf-001"])
        );
        assert!(
            !focused
                .visible_node_set
                .contains(&layout.node_index["wiki:index"])
        );
    }

    #[::core::prelude::v1::test]
    fn label_aabb_collision_culling_prevents_overlaps() {
        let (mut graph, mut layout) = sample_graph_and_layout();
        // Pack 4 wiki nodes right on top of each other to force collision culling.
        for i in 0..4 {
            let id = format!("wiki:pack-{i}");
            graph.nodes.insert(
                id.clone(),
                GraphNode {
                    id: id.clone(),
                    kind: HubNodeKind::Wiki,
                    title: format!("Packed Knowledge Note Number {i}"),
                    rel_path: format!("wiki/pack-{i}.md"),
                    tags: Vec::new(),
                    parent_id: None,
                    description: None,
                },
            );
            let idx = layout.nodes.len();
            layout.nodes.push(LayoutNode {
                id: id.clone(),
                kind: HubNodeKind::Wiki,
                x: 200.0 + (i as f32) * 2.0,
                y: 200.0 + (i as f32) * 2.0,
                radius: 10.0,
                degree: 2,
            });
            layout.node_index.insert(id, idx);
        }

        let proj = GraphProjection::build(
            &graph,
            &layout,
            GraphScope::All,
            GraphKindMask::default(),
            None,
        );
        let cam = GraphCamera {
            center_x: 100.0,
            center_y: 80.0,
            zoom: 1.5,
        };
        let placed = compute_visible_labels_measured(
            &graph,
            &layout,
            &proj,
            cam,
            (1200.0, 800.0),
            &[],
            40,
            |s| (s.chars().count() as f32) * 6.8,
        );
        assert_ne!(placed.first(), None);

        for (i, a) in placed.iter().enumerate() {
            let ra = LabelRect {
                x: a.x,
                y: a.y,
                w: a.w,
                h: a.h,
            };
            for b in &placed[(i + 1)..] {
                let rb = LabelRect {
                    x: b.x,
                    y: b.y,
                    w: b.w,
                    h: b.h,
                };
                assert!(
                    !ra.overlaps(rb, 0.0, 0.0),
                    "labels '{}' and '{}' overlapped",
                    a.text,
                    b.text
                );
            }
        }
    }
}
