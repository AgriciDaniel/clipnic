//! Home v1.0-inspired New Conversation launch canvas inside `#0C0C0E`:
//! generous negative space, centered 3-bar monochrome emblem, crisp Display
//! headline, concentric double-capsule composer (`#121214` outer / `#18181B`
//! inner), borderless resting triggers (Film, Lead Specialist + Team, Engine,
//! Model + Effort, Execution Mode), live `@` / `/` autocomplete popovers, and
//! a collapsible 3x3 suggestion stage powered by live studio state.

use crate::assets::icon_svg;
use crate::state::{AttachmentTarget, StudioApp};
use crate::theme::{DISPLAY_FONT, Palette};
use crate::views::chat_composer::{
    clipboard_paste_handler, render_autocomplete_menu, render_staged_attachment_chips,
};
use crate::views::primitives::{
    borderless_trigger, composer_send_button, composer_textarea_height, popover_anim,
    popover_shell, specialist_avatar, video_brand_mark,
};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vh_core::{AgentId, ApprovalDecision, ExecutionMode};

const DEFAULT_LEAD: &str = "Atlas";

struct SuggestionItem {
    title: String,
    subtitle: String,
    prompt: String,
    agent_id: AgentId,
}

fn default_specialist_starters(active_project: Option<(&str, &str)>) -> Vec<SuggestionItem> {
    let (lens_title, lens_prompt) = match active_project {
        Some((title, slug)) => (
            format!("Blind Visual QA: {title}"),
            format!(
                "/db-critique Run a blind Design Brain visual critique on `{slug}` contact sheets, list any slop flags, and submit a verdict via Lens."
            ),
        ),
        None => (
            "Blind Visual QA".to_owned(),
            "/db-critique Run a blind Design Brain visual critique on our active film or UI frames, list any slop flags, and submit a verdict via Lens."
                .to_owned(),
        ),
    };

    vec![
        SuggestionItem {
            title: "Direct a Hybrid Director film (Huashu + Remotion + 21st + Cinema)".to_owned(),
            subtitle: "Dash \u{00b7} Hybrid Director".to_owned(),
            prompt: "/hybrid-directors-cut Direct a shot-by-shot Hybrid Director film combining real product UI captures, Remotion + 21st.dev, Huashu Motion alpha overlays, Huashu Art mixed-media cutaways, and physical camera optics under Design Brain anti-slop gates."
                .to_owned(),
            agent_id: AgentId::new("motion"),
        },
        SuggestionItem {
            title: "Build a Huashu painterly explainer".to_owned(),
            subtitle: "Forge \u{00b7} Code Video".to_owned(),
            prompt: "/huashu-art-motion-director Build a painterly art-history animation or parametric Canvas explainer (53 art styles, 8 grammars, 6 QA gates)."
                .to_owned(),
            agent_id: AgentId::new("forge"),
        },
        SuggestionItem {
            title: "Design a deck, UI mockup, or infographic".to_owned(),
            subtitle: "Pixel \u{00b7} Visuals".to_owned(),
            prompt: "/huashu-design Design a standalone HTML prototype, UI mockup, editable PPTX/PDF deck, or infographic using our 95 MIT-safe specimens and design_lint.py."
                .to_owned(),
            agent_id: AgentId::new("screen-editor"),
        },
        SuggestionItem {
            title: "Plan a shot-by-shot video and pick the best lane".to_owned(),
            subtitle: "Nova \u{00b7} Secretary".to_owned(),
            prompt: "Take my topic, recommend the best shot-by-shot Hybrid Director plan across Huashu Best One (Motion, Art Motion, Design) and Studio lanes (Talking-Head, Remotion+21st, FFrames), and draft Plan v1 with real visual carriers and acceptance criteria."
                .to_owned(),
            agent_id: AgentId::new("secretary"),
        },
        SuggestionItem {
            title: "Audit quality score or benchmark a skill (Darwin)".to_owned(),
            subtitle: "Scout \u{00b7} Verifier".to_owned(),
            prompt: "/darwin-skill Run our deterministic 6-dimension quality scorecard or audit, benchmark, and blind-judge a SKILL.md file with darwin.py check/pair/tally."
                .to_owned(),
            agent_id: AgentId::new("verifier"),
        },
        SuggestionItem {
            title: "Talking-Head Polish".to_owned(),
            subtitle: "Echo \u{00b7} Audio".to_owned(),
            prompt: "/talking-head-polish Run the talking-head polish chain (Eye Contact blinks kept, Studio Voice blend 25, -14 LUFS master, Parakeet captions) one NIM at a time."
                .to_owned(),
            agent_id: AgentId::new("audio"),
        },
        SuggestionItem {
            title: lens_title,
            subtitle: "Lens \u{00b7} Blind QA".to_owned(),
            prompt: lens_prompt,
            agent_id: AgentId::new("lens"),
        },
        SuggestionItem {
            title: "Hooks & Nuwa Personas".to_owned(),
            subtitle: "Lyra \u{00b7} Script".to_owned(),
            prompt: "/nuwa-director-distiller Write 5 scroll-stopping opening hooks or distill a reusable director or thinker persona skill from primary sources with external holdout QA."
                .to_owned(),
            agent_id: AgentId::new("script"),
        },
        SuggestionItem {
            title: "Cut Silences & Pacing".to_owned(),
            subtitle: "Vega \u{00b7} Story Editor".to_owned(),
            prompt: "/video-story-edit Review the active timeline, cut silences with exact non-destructive transcript cuts, and build a tightened EDL."
                .to_owned(),
            agent_id: AgentId::new("story-editor"),
        },
    ]
}

fn build_studio_suggestions(app: &StudioApp) -> Vec<SuggestionItem> {
    let mut items = Vec::new();

    // Live pending approvals first
    for apr in app
        .approvals
        .iter()
        .filter(|a| a.human_decision == ApprovalDecision::Pending)
        .take(2)
    {
        items.push(SuggestionItem {
            title: format!("Review gate: {}", apr.target),
            subtitle: "Approval \u{00b7} Nova".to_owned(),
            prompt: format!(
                "Summarize the pending approval '{}' ({}) with blast radius and rollback steps before I decide.",
                apr.target,
                apr.action_class.as_str()
            ),
            agent_id: AgentId::new("secretary"),
        });
    }

    let active_proj = app
        .new_conv_project
        .iter()
        .chain(&app.selected_slug)
        .find_map(|slug| app.projects.iter().find(|project| &project.slug == slug))
        .or_else(|| app.projects.first())
        .map(|proj| (proj.title.as_str(), proj.slug.as_str()));

    for starter in default_specialist_starters(active_proj) {
        if items.len() >= 9 {
            break;
        }
        items.push(starter);
    }

    items.truncate(9);
    items
}

pub fn render_new_conversation(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let draft_val = app.new_conv_input.read(cx).value().to_string();
    let has_draft = !draft_val.trim().is_empty()
        || !app
            .staged_attachments(AttachmentTarget::NewConversation)
            .is_empty();
    let ta_h = composer_textarea_height(&draft_val);

    let active_proj_label = app
        .new_conv_project
        .as_ref()
        .and_then(|slug| app.projects.iter().find(|pr| &pr.slug == slug))
        .map_or_else(|| "All Projects".to_owned(), |pr| pr.title.clone());

    let lead_role = app.role_by_id(&app.new_conv_agent);
    let lead_label = lead_role.map_or_else(|| DEFAULT_LEAD.to_owned(), |r| r.name.clone());

    let suggestions = build_studio_suggestions(app);

    // Popover 1: Film / Project selector
    let project_popover = popover_shell("nc-proj-pop", 256.0, p)
        .absolute()
        .left_0()
        .top_full()
        .mt(px(6.0))
        .child(
            div()
                .max_h(px(240.0))
                .overflow_y_scrollbar()
                .id("nc-proj-pop-scroll")
                .v_flex()
                .gap(px(2.0))
                .child(
                    div()
                        .id("nc-proj-all")
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(9.0))
                        .cursor_pointer()
                        .bg(if app.new_conv_project.is_none() {
                            p.surface_active
                        } else {
                            transparent_black()
                        })
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.new_conv_project = None;
                            this.project_menu_open = false;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(p.text)
                                .child("All Studio Projects"),
                        )
                        .when(app.new_conv_project.is_none(), |el| {
                            el.child(icon_svg("icons/check.svg", 13.0, p.text))
                        }),
                )
                .children(app.projects.iter().map(|proj| {
                    let slug = proj.slug.clone();
                    let active = app.new_conv_project.as_ref() == Some(&proj.slug);
                    div()
                        .id(SharedString::from(format!("nc-proj-{}", proj.slug)))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(9.0))
                        .cursor_pointer()
                        .bg(if active {
                            p.surface_active
                        } else {
                            transparent_black()
                        })
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            this.new_conv_project = Some(slug.clone());
                            this.select_project(&slug);
                            this.project_menu_open = false;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .v_flex()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(p.text)
                                        .truncate()
                                        .child(proj.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(proj.kind.as_str()),
                                ),
                        )
                        .when(active, |el| {
                            el.child(icon_svg("icons/check.svg", 13.0, p.text))
                        })
                })),
        );

    // Popover 2: Lead Specialist (23 AI Team)
    let agent_popover = popover_shell("nc-agent-pop", 280.0, p)
        .absolute()
        .left_0()
        .top_full()
        .mt(px(6.0))
        .child(
            div()
                .max_h(px(290.0))
                .overflow_y_scrollbar()
                .id("nc-agent-pop-scroll")
                .v_flex()
                .gap(px(2.0))
                .children(app.ai_roles.iter().map(|role| {
                    let aid = AgentId::new(role.id.clone());
                    let active = app.new_conv_agent == aid;
                    div()
                        .id(SharedString::from(format!("nc-pick-role-{}", role.id)))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .px(px(9.0))
                        .py(px(6.5))
                        .rounded(px(9.0))
                        .cursor_pointer()
                        .bg(if active {
                            p.surface_active
                        } else {
                            transparent_black()
                        })
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            this.new_conv_agent = aid.clone();
                            this.agent_menu_open = false;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(specialist_avatar(app, &AgentId::new(role.id.clone()), 22.0, p))
                                .child(
                                    div()
                                        .v_flex()
                                        .min_w_0()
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
                                                .text_size(px(11.0))
                                                .text_color(p.text_muted)
                                                .truncate()
                                                .child(role.role.clone()),
                                        ),
                                ),
                        )
                        .when(active, |el| {
                            el.child(icon_svg("icons/check.svg", 13.0, p.text))
                        })
                })),
        );

    // Popover 3: Multi-agent Team selector (exact 6-row height + strong elevation)
    let team_popover = popover_shell("nc-team-pop", 284.0, p)
        .shadow_2xl()
        .absolute()
        .left_0()
        .top_full()
        .mt(px(6.0))
        .child(
            div()
                .v_flex()
                .gap(px(4.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .px(px(8.0))
                        .py(px(3.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_medium()
                                .text_color(p.text_muted)
                                .child("Add supporting specialists"),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.text_muted)
                                .child(format!("{} total · scroll", app.ai_roles.len())),
                        ),
                )
                .child(
                    div()
                        .h(px(208.0))
                        .overflow_hidden()
                        .rounded(px(10.0))
                        .child(
                            div()
                                .size_full()
                                .overflow_y_scrollbar()
                                .id("nc-team-pop-scroll")
                                .v_flex()
                                .gap(px(2.0))
                                .pb(px(6.0))
                                .children(app.ai_roles.iter().map(|role| {
                            let aid = AgentId::new(role.id.clone());
                            let selected = app.new_conv_team.contains(&aid);
                            div()
                                .id(SharedString::from(format!("nc-team-role-{}", role.id)))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .px(px(9.0))
                                .py(px(6.0))
                                .rounded(px(9.0))
                                .cursor_pointer()
                                .bg(if selected {
                                    p.surface_active
                                } else {
                                    transparent_black()
                                })
                                .hover(move |s| s.bg(p.surface_hover))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    if let Some(pos) =
                                        this.new_conv_team.iter().position(|x| x == &aid)
                                    {
                                        this.new_conv_team.remove(pos);
                                    } else {
                                        this.new_conv_team.push(aid.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(specialist_avatar(
                                            app,
                                            &AgentId::new(role.id.clone()),
                                            20.0,
                                            p,
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(p.text)
                                                .child(format!("{} · {}", role.name, role.role)),
                                        ),
                                )
                                .when(selected, |el| {
                                    el.child(icon_svg("icons/check.svg", 13.0, p.text))
                                })
                        })),
                        ),
                ),
        );

    let exec_mode_popover = popover_shell("nc-mode-pop", 244.0, p)
        .absolute()
        .right_0()
        .top_full()
        .mt(px(6.0))
        .child(
            div().v_flex().gap(px(2.0)).children(
                [
                    (ExecutionMode::ReadOnly, "Inspect files and plan only"),
                    (ExecutionMode::Edit, "Edit project files and drafts"),
                    (ExecutionMode::Auto, "Edit, render, and verify autonomously"),
                    (ExecutionMode::FullAccess, "Unrestricted tool execution"),
                ]
                .into_iter()
                .map(|(mode, desc)| {
                    let active = app.new_conv_mode == mode;
                    div()
                        .id(SharedString::from(format!("nc-mode-{}", mode.as_str())))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(9.0))
                        .cursor_pointer()
                        .bg(if active {
                            p.surface_active
                        } else {
                            transparent_black()
                        })
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            this.new_conv_mode = mode;
                            this.mode_menu_open = false;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .v_flex()
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(p.text)
                                        .child(mode.label()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(desc),
                                ),
                        )
                        .when(active, |el| {
                            el.child(icon_svg("icons/check.svg", 13.0, p.text))
                        })
                }),
            ),
        );

    // Shared @mention (specialists + media) and /skill autocomplete popover above composer
    let autocomplete_pop = render_autocomplete_menu(app, "nc-ac", p, cx);

    // Build 3x3 suggestion grid (equal-height cards per row, crisp wrapping, zero overlap)
    let mut sug_rows = div().v_flex().gap(px(10.0)).w_full();
    for (row_idx, row_chunk) in suggestions.chunks(3).enumerate() {
        let fillers = 3usize.saturating_sub(row_chunk.len());
        let mut row = div().h_flex().items_stretch().gap(px(10.0)).w_full();
        for (col_idx, sug) in row_chunk.iter().enumerate() {
            let prompt_txt = sug.prompt.clone();
            let agent = sug.agent_id.clone();
            let card_idx = row_idx * 3 + col_idx;
            row = row.child(
                div()
                    .id(SharedString::from(format!("nc-sug-{card_idx}")))
                    .flex_1()
                    .min_w_0()
                    .min_h(px(74.0))
                    .px(px(13.0))
                    .py(px(10.0))
                    .rounded(px(14.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.hairline)
                    .cursor_pointer()
                    .v_flex()
                    .justify_center()
                    .gap(px(5.0))
                    .hover(move |s| s.bg(p.surface_elevated).border_color(p.hairline_strong))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pending_library_action = None;
                        this.new_conv_agent = agent.clone();
                        this.new_conv_input.update(cx, |st, cx| {
                            st.set_value(prompt_txt.clone(), window, cx);
                        });
                        let focus = this.new_conv_input.read(cx).focus_handle(cx);
                        window.focus(&focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(7.0))
                            .min_w_0()
                            .child(specialist_avatar(app, &sug.agent_id, 20.0, p))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_muted)
                                    .truncate()
                                    .child(sug.subtitle.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(16.5))
                            .font_medium()
                            .text_color(p.text)
                            .child(sug.title.clone()),
                    ),
            );
        }
        for _ in 0..fillers {
            row = row.child(div().flex_1().min_w_0());
        }
        sug_rows = sug_rows.child(row);
    }

    let hero_stack = div()
        .w_full()
        .max_w(px(740.0))
        .v_flex()
        .items_center()
        .gap(px(18.0))
        // Centered AnimateIcons / Lucide VideoIcon emblem
        .child(
            div()
                .id("nc-hero-emblem")
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                    this.hero_emblem_hovered = *hovered;
                    this.hero_emblem_interacted = true;
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _, _w, cx| {
                    this.hero_suggestions_open = !this.hero_suggestions_open;
                    cx.notify();
                }))
                .child(video_brand_mark(
                    "nc-hero",
                    42.0,
                    app.hero_emblem_hovered,
                    app.hero_emblem_interacted,
                    app.reduce_motion,
                    p,
                )),
        )
        // Display headline
        .child(
            div()
                .font_family(DISPLAY_FONT)
                .text_size(px(28.0))
                .font_semibold()
                .text_color(p.text)
                .child("What are we making today?"),
        )
        // Concentric double-capsule composer (#121214 outer / #18181B inner)
        .child(
            div()
                .relative()
                .w_full()
                .rounded(px(24.0))
                .bg(p.surface)
                .border_1()
                .border_color(p.hairline_strong)
                .group_drag_over::<ExternalPaths>("nc-drop", move |style| {
                    style.border_color(p.primary).bg(p.surface_elevated)
                })
                .p(px(6.0))
                .v_flex()
                .gap(px(6.0))
                .when_some(autocomplete_pop, |el, pop| {
                    el.child(deferred(pop).with_priority(2))
                })
                // Top borderless context bar: Film/Project + Lead Specialist + Team
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .px(px(6.0))
                        .pt(px(2.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.0))
                                // Film picker
                                .child(
                                    div()
                                        .relative()
                                        .child(
                                            borderless_trigger(
                                                "nc-proj-btn",
                                                app.project_menu_open,
                                                p,
                                            )
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                let next = !this.project_menu_open;
                                                this.close_all_popovers();
                                                this.project_menu_open = next;
                                                cx.notify();
                                            }))
                                            .child(icon_svg("icons/film.svg", 13.0, p.text_muted))
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .child(active_proj_label),
                                            )
                                            .child(icon_svg(
                                                "icons/chevron-down.svg",
                                                11.0,
                                                p.text_muted,
                                            )),
                                        )
                                        .when(app.project_menu_open, |el| {
                                            el.child(deferred(project_popover).with_priority(1))
                                        }),
                                )
                                // Lead specialist picker
                                .child(
                                    div()
                                        .relative()
                                        .child(
                                            borderless_trigger(
                                                "nc-agent-btn",
                                                app.agent_menu_open,
                                                p,
                                            )
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                let next = !this.agent_menu_open;
                                                this.close_all_popovers();
                                                this.agent_menu_open = next;
                                                cx.notify();
                                            }))
                                            .child(specialist_avatar(
                                                app,
                                                &app.new_conv_agent,
                                                17.0,
                                                p,
                                            ))
                                            .child(div().text_size(px(12.5)).child(lead_label))
                                            .child(icon_svg(
                                                "icons/chevron-down.svg",
                                                11.0,
                                                p.text_muted,
                                            )),
                                        )
                                        .when(app.agent_menu_open, |el| {
                                            el.child(deferred(agent_popover).with_priority(1))
                                        }),
                                )
                                // Supporting team toggle
                                .child(
                                    div()
                                        .relative()
                                        .child(
                                            borderless_trigger(
                                                "nc-team-btn",
                                                app.team_menu_open,
                                                p,
                                            )
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                let next = !this.team_menu_open;
                                                this.close_all_popovers();
                                                this.team_menu_open = next;
                                                cx.notify();
                                            }))
                                            .child(icon_svg("icons/plus.svg", 12.5, p.text_muted))
                                            .child(div().text_size(px(12.0)).child(
                                                if app.new_conv_team.is_empty() {
                                                    "Team".to_owned()
                                                } else {
                                                    format!("+{} team", app.new_conv_team.len())
                                                },
                                            )),
                                        )
                                        .when(app.team_menu_open, |el| {
                                            el.child(deferred(team_popover).with_priority(1))
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(8.0))
                                .h(px(22.0))
                                .rounded_full()
                                .bg(p.surface_active)
                                .text_size(px(11.0))
                                .font_medium()
                                .text_color(p.text_secondary)
                                .flex_shrink_0()
                                .opacity(0.0)
                                .group_drag_over::<ExternalPaths>("nc-drop", |s| s.opacity(1.0))
                                .child(icon_svg("icons/paperclip.svg", 11.5, p.text_secondary))
                                .child("Drop to attach"),
                        ),
                )
                // Inner elevated capsule (#18181B) with Textarea + staged attachments
                .child(
                    div()
                        .w_full()
                        .rounded(px(18.0))
                        .bg(p.surface_elevated)
                        .px(px(14.0))
                        .py(px(10.0))
                        .v_flex()
                        .gap(px(8.0))
                        // Staged attachment chips
                        .when_some(
                            render_staged_attachment_chips(
                                app,
                                AttachmentTarget::NewConversation,
                                "nc-att",
                                p,
                                cx,
                            ),
                            ParentElement::child,
                        )
                        .child(
                            Textarea::new(&app.new_conv_input)
                                .appearance(false)
                                .h(px(ta_h))
                                .on_paste(clipboard_paste_handler(
                                    cx.entity(),
                                    AttachmentTarget::NewConversation,
                                )),
                        ),
                )
                // Bottom borderless engine / model / mode / attach / send bar
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .px(px(6.0))
                        .pb(px(2.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.0))
                                // Attach file/clip
                                .child(
                                    borderless_trigger("nc-attach-btn", false, p)
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.prompt_and_attach_paths(
                                                AttachmentTarget::NewConversation,
                                                cx,
                                            );
                                            cx.notify();
                                        }))
                                        .child(icon_svg("icons/paperclip.svg", 13.5, p.text_muted)),
                                )
                                .child(super::model_picker::render(app, &super::model_picker::Target::Draft, p, cx)),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.0))
                                // Mode picker
                                .child(
                                    div()
                                        .relative()
                                        .child(
                                            borderless_trigger(
                                                "nc-mode-btn",
                                                app.mode_menu_open,
                                                p,
                                            )
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                let next = !this.mode_menu_open;
                                                this.close_all_popovers();
                                                this.mode_menu_open = next;
                                                cx.notify();
                                            }))
                                            .child(icon_svg("icons/shield.svg", 12.5, p.text_muted))
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .child(app.new_conv_mode.label()),
                                            ),
                                        )
                                        .when(app.mode_menu_open, |el| {
                                            el.child(deferred(exec_mode_popover).with_priority(1))
                                        }),
                                )
                                // Send button
                                .child(
                                    composer_send_button("nc-send-btn", has_draft, p).on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.submit_new_conversation(window, cx);
                                        }),
                                    ),
                                ),
                        ),
                ),
        )
        // Collapsible suggestion stage trigger + 3x3 grid
        .child(
            div()
                .w_full()
                .v_flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .id("nc-toggle-suggestions")
                        .h_flex()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded_full()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.hero_suggestions_open = !this.hero_suggestions_open;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.text_muted)
                                .child(if app.hero_suggestions_open {
                                    "Hide suggestions"
                                } else {
                                    "Studio suggestions"
                                }),
                        )
                        .child(icon_svg(
                            if app.hero_suggestions_open {
                                "icons/chevron-down.svg"
                            } else {
                                "icons/chevron-right.svg"
                            },
                            11.5,
                            p.text_muted,
                        )),
                )
                .when(app.hero_suggestions_open, |el| {
                    if app.reduce_motion {
                        el.child(sug_rows)
                    } else {
                        el.child(sug_rows.with_animation(
                            "nc-sugs-fade",
                            popover_anim(),
                            Styled::opacity,
                        ))
                    }
                }),
        );

    div()
        .group("nc-drop")
        .size_full()
        .border_1()
        .border_color(transparent_black())
        .drag_over::<ExternalPaths>(move |style, _paths, _, _| {
            style.border_color(p.primary.opacity(0.45))
        })
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
            this.drop_media(AttachmentTarget::NewConversation, paths.paths(), cx);
            cx.notify();
        }))
        .child(
            div()
                .size_full()
                .overflow_y_scrollbar()
                .id("nc-canvas-scroll")
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .px(px(28.0))
                .py(px(36.0))
                .child(hero_stack),
        )
}

#[cfg(test)]
mod tests {
    use super::{StudioApp, build_studio_suggestions, default_specialist_starters};
    use gpui_kit::gpui;

    #[gpui::test]
    fn council_suggestions(cx: &mut gpui::TestAppContext) {
        crate::views::view_regressions::render(cx, |app| {
            let original = app.selected_slug.clone().unwrap();
            let selected = app.create_project_titled("Selected").unwrap();
            let first = app.create_project_titled("First").unwrap();
            app.selected_slug = Some(selected.clone());
            app.new_conv_project = Some(original.clone());
            let check = |app: &StudioApp, slug: &vh_core::ProjectSlug| {
                assert!(build_studio_suggestions(app)
                    .iter()
                    .any(|item| item.prompt.contains(slug.as_str())), "missing {slug}");
            };
            check(app, &original);
            app.new_conv_project = Some(vh_core::ProjectSlug::parse("missing").unwrap());
            check(app, &selected);
            app.selected_slug = None;
            check(app, &first);
        });
    }

    #[::core::prelude::v1::test]
    fn council_roles() {
        let items = super::default_specialist_starters(None);
        assert!(items.iter().any(|item| item.agent_id == vh_core::AgentId::new("secretary")
            && item.subtitle == "Nova · Secretary"));
        assert_eq!(super::DEFAULT_LEAD, "Atlas");
    }

    #[::core::prelude::v1::test]
    fn hybrid_director_leads_the_nine_specialist_starters() {
        let items = default_specialist_starters(None);
        assert_eq!(items.len(), 9);
        assert_eq!(items[0].agent_id.as_str(), "motion");
        assert!(items[0].title.contains("Hybrid Director"));
        assert!(items[0].prompt.contains("/hybrid-directors-cut"));
        assert_eq!(items[1].agent_id.as_str(), "forge");
        assert!(items[1].prompt.contains("/huashu-art-motion-director"));
        assert_eq!(items[2].agent_id.as_str(), "screen-editor");
        assert!(items[2].prompt.contains("/huashu-design"));
        assert_eq!(items[3].agent_id.as_str(), "secretary");
        assert!(items[3].title.contains("shot-by-shot"));
        assert!(items[3].prompt.contains("Huashu"));
        assert_eq!(items[4].agent_id.as_str(), "verifier");
        assert!(items[4].prompt.contains("/darwin-skill"));
        assert_eq!(items[5].agent_id.as_str(), "audio");
        assert!(items[5].prompt.contains("/talking-head-polish"));
        assert_eq!(items[6].agent_id.as_str(), "lens");
        assert!(items[6].prompt.contains("/db-critique"));
        assert_eq!(items[7].agent_id.as_str(), "script");
        assert!(items[7].prompt.contains("/nuwa-director-distiller"));
        assert_eq!(items[8].agent_id.as_str(), "story-editor");
        assert!(items[8].prompt.contains("/video-story-edit"));

        for item in &items {
            assert!(!item.title.contains('\u{2013}') && !item.title.contains('\u{2014}'));
            assert!(!item.subtitle.contains('\u{2013}') && !item.subtitle.contains('\u{2014}'));
            assert!(!item.prompt.contains('\u{2013}') && !item.prompt.contains('\u{2014}'));
        }

        let with_project = default_specialist_starters(Some(("Launch Film", "launch-film")));
        assert!(with_project[6].title.contains("Launch Film"));
        assert!(with_project[6].prompt.contains("launch-film"));
        assert!(with_project[6].prompt.contains("/db-critique"));
    }
}
