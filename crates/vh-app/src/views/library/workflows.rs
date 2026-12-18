//! Studio Workflows browser (`WF-001`..`WF-029`, 27 active studio workflows) inside the unified
//! Brain & Team Hub with clip-free scroll, non-overlapping Launch CTA, clickable `[[wikilinks]]`,
//! and Backlinks.

use crate::assets::icon_svg;
use crate::state::{NavSection, StudioApp};
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::{
    card_surface, normalize_us_english, primary_button, scrollable_pane,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;
use vh_core::AgentId;
use vh_vault::LinkGraph;

use super::knowledge::{
    HubTab, canonical_node_id_for_workflow, hub_state, push_current_to_history,
    render_backlinks_and_related, render_brain_hub, render_hub_markdown,
};

/// Public entry point for `NavSection::Workflows` (delegates to the unified Brain & Team Hub).
pub fn render_workflows_view(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    render_brain_hub(app, NavSection::Workflows, HubTab::Workflows, p, cx)
}

/// Clip-free scrollable left workflows list for the `Workflows` tab.
pub(super) fn render_workflows_list(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let list = div().v_flex().gap(px(4.0)).pr(px(4.0)).children(
        app.workflows.iter().enumerate().map(|(i, wf)| {
            let active = i == app.selected_workflow_idx;
            div()
                .id(SharedString::from(format!("hub-wf-row-{i}")))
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
                    this.selected_workflow_idx = i;
                    {
                        let mut st = hub_state()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.active_custom_node = None;
                        let next_id = this
                            .workflows
                            .get(i)
                            .map(|w| canonical_node_id_for_workflow(w, st.graph.as_deref()));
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
                        .text_size(px(11.0))
                        .text_color(p.text_muted)
                        .truncate()
                        .child(wf.id.clone()),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_medium()
                        .text_color(p.text)
                        .truncate()
                        .child(normalize_us_english(&wf.title)),
                )
        }),
    );

    scrollable_pane("hub-list-workflows", list).into_any_element()
}

/// Shared detail card for the selected studio workflow playbook.
pub(super) fn render_workflow_detail(
    app: &StudioApp,
    graph: Option<&Arc<LinkGraph>>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let Some(wf) = app.workflows.get(app.selected_workflow_idx) else {
        return card_surface(p)
            .p(px(24.0))
            .text_color(p.text_muted)
            .child("No studio workflows found.")
            .into_any_element();
    };

    let node_id = canonical_node_id_for_workflow(wf, graph.map(Arc::as_ref));
    let wf_id = wf.id.clone();
    let prompt = format!(
        "/{} ({}) for our active video project.",
        wf.id, wf.title
    );
    let desc_opt = (!wf.description.trim().is_empty()).then_some(wf.description.as_str());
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
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .child(wf.id.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(18.0))
                                .font_semibold()
                                .text_color(p.text)
                                .child(normalize_us_english(&wf.title)),
                        )
                        .when_some(desc_opt, |el, desc| {
                            el.child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(p.text_secondary)
                                    .child(normalize_us_english(desc)),
                            )
                        }),
                )
                .child(
                    primary_button("wf-launch-selected", p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_chat_with_library_action(
                                AgentId::new("secretary"),
                                crate::chat_routing::LibraryChatAction::LaunchWorkflow {
                                    workflow_id: wf_id.clone(),
                                },
                                prompt.clone(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon_svg("icons/play.svg", 12.5, p.primary_fg))
                        .child("Launch Workflow"),
                ),
        )
        .child(render_hub_markdown(
            SharedString::from(format!("hub-wf-md-{}", wf.id)),
            &wf.markdown,
            &wf.title,
            desc_opt,
            graph,
            p,
            cx,
        ))
        .when_some(footer, ParentElement::child)
        .into_any_element()
}
