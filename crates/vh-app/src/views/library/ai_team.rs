//! AI Team specialist roster, portrait avatars, enriched Linked Skills / Linked Brains /
//! Peer Reviewer chips, Soul & Voice reader, and Agent Contract inspector inside the unified
//! Brain & Team Hub.

use crate::assets::icon_svg;
use crate::state::{NavSection, StudioApp};
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::{
    card_surface, normalize_us_english, primary_button, scrollable_pane, specialist_avatar,
    subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use vh_core::AgentId;
use vh_vault::{AgentLinks, AiRoleContract, HubNodeKind, LinkGraph};

use super::knowledge::{
    HubTab, canonical_node_id_for_agent, hub_state, kind_dot_color, navigate_to_graph_node,
    push_current_to_history, render_backlinks_and_related, render_brain_hub, render_hub_markdown,
    slugify_key,
};

/// Public entry point for `NavSection::AiTeam` (delegates to the unified Brain & Team Hub).
pub fn render_ai_team_view(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    render_brain_hub(app, NavSection::AiTeam, HubTab::Agents, p, cx)
}

/// Clip-free scrollable left specialist list for the `Agents` tab.
pub(super) fn render_agents_list(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let list = div().v_flex().gap(px(4.0)).pr(px(4.0)).children(
        app.ai_roles.iter().enumerate().map(|(i, role)| {
            let active = i == app.selected_role_idx;
            let aid = AgentId::new(role.id.clone());
            div()
                .id(SharedString::from(format!("hub-agent-row-{}", role.id)))
                .h_flex()
                .items_center()
                .gap(px(10.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(11.0))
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
                    this.selected_role_idx = i;
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.active_custom_node = None;
                        let next_id = this
                            .ai_roles
                            .get(i)
                            .map(|r| canonical_node_id_for_agent(r, st.graph.as_deref()));
                        st.selected_node_id = next_id;
                    }
                    cx.notify();
                }))
                .child(specialist_avatar(app, &aid, 34.0, p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(1.5))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_medium()
                                .text_color(p.text)
                                .truncate()
                                .child(role.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(normalize_us_english(&role.role)),
                        ),
                )
        }),
    );

    scrollable_pane("hub-list-agents", list).into_any_element()
}

struct LinkedSkillPill {
    label: String,
    nav_target: String,
    slash_slug: String,
}

struct LinkedBrainPill {
    label: String,
    nav_target: String,
}

struct PeerChip {
    agent_id: AgentId,
    display_name: String,
    nav_target: String,
}

fn lookup_agent_links<'a>(
    role: &AiRoleContract,
    map: &'a HashMap<String, AgentLinks>,
) -> Option<&'a AgentLinks> {
    map.get(&role.id.to_ascii_lowercase())
        .or_else(|| map.get(&slugify_key(&role.role_dir)))
        .or_else(|| map.get(&role.name.to_ascii_lowercase()))
}

fn extract_skill_slug(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .strip_prefix("skill:")
        .unwrap_or(raw.trim())
        .trim_start_matches('/');
    if let Some(after) = trimmed.strip_prefix("Skills/")
        && let Some(first) = after.split('/').next()
        && !first.is_empty()
    {
        return first.trim_end_matches(".md").to_owned();
    }
    trimmed
        .rsplit('/')
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches(".md")
        .to_owned()
}

fn humanize_brain_label(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(".md");
    let tail = trimmed.rsplit('/').next().unwrap_or(trimmed);
    if tail.eq_ignore_ascii_case("index") {
        if let Some((parent, _)) = trimmed.rsplit_once('/') {
            let folder = parent.rsplit('/').next().unwrap_or(parent);
            return format!("{folder} Index");
        }
        return "Master Index".to_owned();
    }
    tail.replace(['-', '_'], " ")
}

fn collect_agent_metadata(
    app: &StudioApp,
    role: &AiRoleContract,
    node_id: &str,
    graph: Option<&LinkGraph>,
    links: Option<&AgentLinks>,
) -> (Vec<LinkedSkillPill>, Vec<LinkedBrainPill>, Vec<PeerChip>) {
    // 1. Linked Skills (merged from role frontmatter, background AgentLinks, and LinkGraph).
    let mut skill_seen = BTreeSet::new();
    let mut skill_pills = Vec::new();

    let mut push_skill = |raw: &str| {
        let slug = extract_skill_slug(raw);
        let norm = slugify_key(&slug);
        if norm.is_empty() || !skill_seen.insert(norm.clone()) {
            return;
        }
        let matched = app
            .skills
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(&slug) || slugify_key(&s.name) == norm);
        let display_slug = matched.map_or(slug, |s| s.name.clone());
        let nav_target = graph
            .and_then(|g| {
                g.symbols
                    .resolve(raw)
                    .or_else(|| g.symbols.resolve(&display_slug))
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| format!("skill:{}", slugify_key(&display_slug)));
        skill_pills.push(LinkedSkillPill {
            label: format!("/{display_slug}"),
            nav_target,
            slash_slug: display_slug,
        });
    };

    if let Some(al) = links {
        for sk in &al.linked_skills {
            push_skill(sk);
        }
    }
    for sk in &role.skills {
        push_skill(sk);
    }
    if let Some(g) = graph {
        for edge in g.outgoing(node_id) {
            if let Some(target) = g.node(&edge.target)
                && target.kind == HubNodeKind::Skill
            {
                push_skill(&target.id);
            }
        }
    }

    // 2. Linked Brains / Wiki notes.
    let mut brain_seen = BTreeSet::new();
    let mut brain_pills = Vec::new();

    let mut push_brain = |raw: &str| {
        let resolved_node = graph.and_then(|g| {
            g.node(raw)
                .or_else(|| g.symbols.resolve(raw).and_then(|id| g.node(id)))
        });
        let (dedup_key, label, nav_target) = if let Some(gn) = resolved_node {
            if gn.kind != HubNodeKind::Wiki {
                return;
            }
            (gn.id.clone(), gn.title.clone(), gn.id.clone())
        } else {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return;
            }
            let matched = app.brain_notes.iter().find(|n| {
                n.rel_path.eq_ignore_ascii_case(trimmed)
                    || n.rel_path
                        .trim_end_matches(".md")
                        .eq_ignore_ascii_case(trimmed.trim_end_matches(".md"))
                    || n.title.eq_ignore_ascii_case(trimmed)
            });
            if let Some(note) = matched {
                (
                    note.rel_path.to_ascii_lowercase(),
                    note.title.clone(),
                    note.rel_path.clone(),
                )
            } else {
                (
                    trimmed.to_ascii_lowercase(),
                    humanize_brain_label(trimmed),
                    trimmed.to_owned(),
                )
            }
        };
        if brain_seen.insert(dedup_key) {
            brain_pills.push(LinkedBrainPill { label, nav_target });
        }
    };

    if let Some(al) = links {
        for b in &al.linked_brains {
            push_brain(b);
        }
    }
    for b in &role.brains {
        push_brain(b);
    }
    if let Some(g) = graph {
        for edge in g.outgoing(node_id) {
            if let Some(target) = g.node(&edge.target)
                && target.kind == HubNodeKind::Wiki
            {
                push_brain(&target.id);
            }
        }
    }

    // 3. Peer Reviewers / Works With (resolved to real AiRoleContract portraits).
    let mut peer_seen = BTreeSet::new();
    let self_norm = slugify_key(&role.id);
    let mut peer_chips = Vec::new();

    let mut push_peer = |raw: &str| {
        let token = raw.trim().strip_prefix("agent:").unwrap_or(raw.trim());
        let norm = slugify_key(token);
        if norm.is_empty() || norm == self_norm {
            return;
        }
        let matched = app.ai_roles.iter().find(|r| {
            r.id.eq_ignore_ascii_case(token)
                || slugify_key(&r.id) == norm
                || r.name.eq_ignore_ascii_case(token)
                || slugify_key(&r.name) == norm
                || r.role_dir.eq_ignore_ascii_case(token)
                || slugify_key(&r.role_dir) == norm
        });
        let Some(peer) = matched else {
            return;
        };
        let peer_norm = slugify_key(&peer.id);
        if peer_norm == self_norm || !peer_seen.insert(peer_norm) {
            return;
        }
        let nav_target = canonical_node_id_for_agent(peer, graph);
        peer_chips.push(PeerChip {
            agent_id: AgentId::new(peer.id.clone()),
            display_name: peer.name.clone(),
            nav_target,
        });
    };

    if let Some(al) = links {
        for rev in &al.peer_reviewers {
            push_peer(rev);
        }
    }
    for rev in &role.reviewers {
        push_peer(rev);
    }
    if let Some(g) = graph {
        for edge in g.outgoing(node_id) {
            if let Some(target) = g.node(&edge.target)
                && target.kind == HubNodeKind::Agent
            {
                push_peer(&target.id);
            }
        }
        for edge in g.backlinks(node_id) {
            if let Some(source) = g.node(&edge.source)
                && source.kind == HubNodeKind::Agent
            {
                push_peer(&source.id);
            }
        }
    }

    (skill_pills, brain_pills, peer_chips)
}

/// Enriched specialist profile card rendered inside the shared detail pane.
pub(super) fn render_agent_detail(
    app: &StudioApp,
    graph: Option<&Arc<LinkGraph>>,
    agent_links_map: &HashMap<String, AgentLinks>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let Some(role) = app.ai_roles.get(app.selected_role_idx) else {
        return card_surface(p)
            .p(px(24.0))
            .text_color(p.text_muted)
            .child("No AI Team contracts found in studio-vault/AI Team/.")
            .into_any_element();
    };

    let aid = AgentId::new(role.id.clone());
    let role_title = normalize_us_english(&role.role);
    let role_prompt = format!(
        "Hi {}, help me with {role_title} on our active video project.",
        role.name
    );
    let node_id = canonical_node_id_for_agent(role, graph.map(Arc::as_ref));
    let agent_links = lookup_agent_links(role, agent_links_map);
    let (skill_pills, brain_pills, peer_chips) =
        collect_agent_metadata(app, role, &node_id, graph.map(Arc::as_ref), agent_links);

    let team_peer_ids: Vec<AgentId> = peer_chips
        .iter()
        .take(4)
        .map(|chip| chip.agent_id.clone())
        .collect();
    let team_names: Vec<String> = peer_chips
        .iter()
        .take(4)
        .map(|chip| chip.display_name.clone())
        .collect();
    let team_prompt = if team_names.is_empty() {
        role_prompt.clone()
    } else {
        format!(
            "Coordinate {}, with peer review from {}, on our active video project.",
            role.name,
            team_names.join(", ")
        )
    };

    let has_meta = !skill_pills.is_empty() || !brain_pills.is_empty() || !peer_chips.is_empty();
    let footer = render_backlinks_and_related(&node_id, graph, app.is_dark, p, cx);
    let skill_dot = kind_dot_color(HubNodeKind::Skill, app.is_dark);
    let brain_dot = kind_dot_color(HubNodeKind::Wiki, app.is_dark);

    let lead_for_header_team = aid.clone();
    let peers_for_header_team = team_peer_ids;
    let prompt_for_header_team = team_prompt;

    card_surface(p)
        .p(px(22.0))
        .v_flex()
        .gap(px(16.0))
        // Non-overlapping specialist header with Start Chat + optional Add to Team CTA
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .h_flex()
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.0))
                        .h_flex()
                        .items_center()
                        .gap(px(14.0))
                        .child(specialist_avatar(app, &aid, 56.0, p))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(20.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .child(role.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(p.text_secondary)
                                        .child(role_title),
                                )
                                .when(!role.area.trim().is_empty(), |el| {
                                    el.child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.0))
                                            .text_color(p.text_muted)
                                            .child(normalize_us_english(&role.area)),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .when(!peers_for_header_team.is_empty(), |el| {
                            el.child(
                                subtle_button("agent-header-start-team", p)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.new_conv_team.clone_from(&peers_for_header_team);
                                        this.start_chat_with_specialist(
                                            lead_for_header_team.clone(),
                                            Some(prompt_for_header_team.clone()),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icon_svg("icons/plus.svg", 12.5, p.text_secondary))
                                    .child("Add to Team"),
                            )
                        })
                        .child(
                            primary_button("agent-start-chat", p)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.new_conv_team.clear();
                                    this.start_chat_with_specialist(
                                        aid.clone(),
                                        Some(role_prompt.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icon_svg("icons/message-square.svg", 13.5, p.primary_fg))
                                .child("Start Chat"),
                        ),
                ),
        )
        // Three calm, borderless metadata rows: Linked Skills, Linked Brains, Peer Reviewers
        .when(has_meta, |el| {
            let role_id_for_keys = role.id.clone();
            let role_aid_for_run = AgentId::new(role.id.clone());
            el.child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .py(px(10.0))
                    .border_t_1()
                    .border_b_1()
                    .border_color(p.hairline)
                    .v_flex()
                    .gap(px(10.0))
                    // Row 1: Linked Skills (click to inspect + quick Run play icon)
                    .when(!skill_pills.is_empty(), |rows| {
                        rows.child(
                            div()
                                .h_flex()
                                .items_start()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .w(px(108.0))
                                        .flex_shrink_0()
                                        .pt(px(4.0))
                                        .text_size(px(11.5))
                                        .font_medium()
                                        .text_color(p.text_muted)
                                        .child("Linked Skills"),
                                )
                                .child(div().flex_1().min_w_0().h_flex().flex_wrap().gap(px(6.0)).children(
                                    skill_pills.into_iter().enumerate().map(|(idx, pill)| {
                                        let nav = pill.nav_target;
                                        let run_prompt =
                                            format!("/{} on our active video project.", pill.slash_slug);
                                        let run_aid = role_aid_for_run.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .rounded(px(8.0))
                                            .bg(p.surface_subtle)
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "agent-skill-jump-{role_id_for_keys}-{idx}"
                                                    )))
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .pl(px(8.0))
                                                    .pr(px(6.0))
                                                    .py(px(4.0))
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(p.surface_hover))
                                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                                        navigate_to_graph_node(this, &nav, true, cx);
                                                    }))
                                                    .child(
                                                        div()
                                                            .size(px(5.5))
                                                            .rounded_full()
                                                            .bg(skill_dot)
                                                            .flex_shrink_0(),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(MONO_FONT)
                                                            .text_size(px(11.5))
                                                            .text_color(p.text_secondary)
                                                            .child(pill.label),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "agent-skill-run-{role_id_for_keys}-{idx}"
                                                    )))
                                                    .px(px(6.0))
                                                    .py(px(4.0))
                                                    .border_l_1()
                                                    .border_color(p.hairline)
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(p.surface_hover))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.start_chat_with_specialist(
                                                                run_aid.clone(),
                                                                Some(run_prompt.clone()),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(icon_svg(
                                                        "icons/play.svg",
                                                        10.5,
                                                        p.text_muted,
                                                    )),
                                            )
                                    }),
                                )),
                        )
                    })
                    // Row 2: Linked Brains (click to jump to Wiki & Brains note)
                    .when(!brain_pills.is_empty(), |rows| {
                        rows.child(
                            div()
                                .h_flex()
                                .items_start()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .w(px(108.0))
                                        .flex_shrink_0()
                                        .pt(px(4.0))
                                        .text_size(px(11.5))
                                        .font_medium()
                                        .text_color(p.text_muted)
                                        .child("Linked Brains"),
                                )
                                .child(div().flex_1().min_w_0().h_flex().flex_wrap().gap(px(6.0)).children(
                                    brain_pills.into_iter().enumerate().map(|(idx, pill)| {
                                        let nav = pill.nav_target;
                                        div()
                                            .id(SharedString::from(format!(
                                                "agent-brain-jump-{role_id_for_keys}-{idx}"
                                            )))
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .px(px(8.5))
                                            .py(px(4.0))
                                            .rounded(px(8.0))
                                            .bg(p.surface_subtle)
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(p.surface_hover))
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                navigate_to_graph_node(this, &nav, true, cx);
                                            }))
                                            .child(
                                                div()
                                                    .size(px(5.5))
                                                    .rounded_full()
                                                    .bg(brain_dot)
                                                    .flex_shrink_0(),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_secondary)
                                                    .child(normalize_us_english(&pill.label)),
                                            )
                                    }),
                                )),
                        )
                    })
                    // Row 3: Peer Reviewers / Works With (clickable mini-portrait avatar chips)
                    .when(!peer_chips.is_empty(), |rows| {
                        rows.child(
                            div()
                                .h_flex()
                                .items_start()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .w(px(108.0))
                                        .flex_shrink_0()
                                        .pt(px(5.0))
                                        .text_size(px(11.5))
                                        .font_medium()
                                        .text_color(p.text_muted)
                                        .child("Works With"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .children(peer_chips.into_iter().enumerate().map(
                                            |(idx, peer)| {
                                                let nav = peer.nav_target;
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "agent-peer-jump-{role_id_for_keys}-{idx}"
                                                    )))
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .pl(px(4.0))
                                                    .pr(px(9.0))
                                                    .py(px(3.0))
                                                    .rounded_full()
                                                    .bg(p.surface_subtle)
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(p.surface_hover))
                                                    .on_click(cx.listener(
                                                        move |this, _, _w, cx| {
                                                            navigate_to_graph_node(
                                                                this, &nav, true, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(specialist_avatar(
                                                        app,
                                                        &peer.agent_id,
                                                        20.0,
                                                        p,
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(p.text_secondary)
                                                            .child(peer.display_name),
                                                    )
                                            },
                                        )),
                                ),
                        )
                    }),
            )
        })
        // Soul & Voice section with clickable wikilinks and H1 dedup
        .when_some(role.soul_markdown.clone(), |el, soul| {
            let soul_id = SharedString::from(format!("hub-agent-soul-{}", role.id));
            el.child(
                div()
                    .p(px(14.0))
                    .rounded(px(12.0))
                    .bg(p.surface_elevated)
                    .border_1()
                    .border_color(p.hairline)
                    .v_flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_medium()
                            .text_color(p.text_muted)
                            .child("Soul & Voice"),
                    )
                    .child(render_hub_markdown(
                        soul_id,
                        &soul,
                        &role.name,
                        None,
                        graph,
                        p,
                        cx,
                    )),
            )
        })
        // Agent Contract section with clickable wikilinks, H1 dedup, and callouts
        .child(
            div()
                .v_flex()
                .gap(px(8.0))
                .pb(px(6.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_medium()
                        .text_color(p.text_muted)
                        .child("Agent Contract"),
                )
                .child(render_hub_markdown(
                    SharedString::from(format!("hub-agent-contract-{}", role.id)),
                    &role.markdown,
                    &role.name,
                    Some(&role.role),
                    graph,
                    p,
                    cx,
                )),
        )
        .when_some(footer, ParentElement::child)
        .into_any_element()
}
