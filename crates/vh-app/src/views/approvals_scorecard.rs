//! Quality Scorecard (Scout 6-dimension rubric + Lens Blind Design Brain Critic
//! panel + clickable QA strips / 3x2 contact sheets) and Zero-Standing-Authority
//! Approvals + 6-Stage SHA-256 Evidence Lifecycle Gate.

use crate::state::{InspectorTab, StudioApp};
use crate::theme::{
    MONO_FONT, Palette, critic_dot_color, score_dot_color, stage_dot_color,
};
use crate::views::primitives::{
    card_surface, primary_button, quiet_dot_badge, scrollable_pane, subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use vh_core::{AgentId, ApprovalDecision, CriticStatus, LifecycleStage};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityFixRoute {
    pub agent_id: &'static str,
    pub agent_name: &'static str,
    pub prompt: String,
}

#[derive(Debug, Clone)]
struct QualityFinding {
    category: String,
    title: String,
    detail: String,
    critical: bool,
}

/// Routes a quality finding to the best specialist and builds a focused docked-chat fix prompt.
pub fn route_quality_finding(category: &str, detail: &str) -> QualityFixRoute {
    let haystack = format!("{category} {detail}").to_ascii_lowercase();

    if haystack.contains("lufs")
        || haystack.contains("loudness")
        || haystack.contains("audio")
        || haystack.contains("silence")
        || haystack.contains("clipping")
        || haystack.contains("voice")
        || haystack.contains("dbtp")
        || haystack.contains("echo")
    {
        return QualityFixRoute {
            agent_id: "audio",
            agent_name: "Echo",
            prompt: format!(
                "Fix this audio/loudness quality finding ({category}): {detail}. Target -14.0 LUFS integrated and -1.0 dBTP true peak, then confirm the fix."
            ),
        };
    }

    if haystack.contains("slideshow")
        || haystack.contains("static")
        || haystack.contains("frozen")
        || haystack.contains("freeze")
        || haystack.contains("perpetual")
        || haystack.contains("motion")
        || haystack.contains("ken burns")
    {
        return QualityFixRoute {
            agent_id: "motion",
            agent_name: "Dash",
            prompt: format!(
                "Fix this static/motion quality finding ({category}): {detail}. Apply subtle purposeful camera motion or kinetic pacing via studio_timeline / studio_timeline_apply_ops (or the clipnic timeline, clipnic brain, and clipnic skills CLI equivalents) without gimmicky effects."
            ),
        };
    }

    if haystack.contains("missing on disk")
        || haystack.contains("artifact")
        || haystack.contains("remotion")
        || haystack.contains("fframes")
        || haystack.contains("render")
        || haystack.contains("sha256")
    {
        return QualityFixRoute {
            agent_id: "forge",
            agent_name: "Forge",
            prompt: format!(
                "Fix this render/artifact quality finding ({category}): {detail}. Verify the active deliverable on disk and refresh the timeline render if needed."
            ),
        };
    }

    if haystack.contains("safe-zone")
        || haystack.contains("safe zone")
        || haystack.contains("framing")
        || haystack.contains("black frame")
        || haystack.contains("slop")
        || haystack.contains("visual")
        || haystack.contains("blind critic")
        || haystack.contains("contrast")
        || haystack.contains("typography")
        || haystack.contains("secret")
        || haystack.contains("crop")
    {
        return QualityFixRoute {
            agent_id: "lens",
            agent_name: "Lens",
            prompt: format!(
                "Inspect and fix this visual/framing quality finding ({category}): {detail}. Propose exact framing, safe-zone, or visual polish edits we can apply immediately."
            ),
        };
    }

    QualityFixRoute {
        agent_id: "story-editor",
        agent_name: "Vega",
        prompt: format!(
            "Fix this pacing/editorial quality finding ({category}): {detail}. Apply clean non-destructive timeline adjustments via studio_timeline / studio_timeline_apply_ops (or the clipnic timeline, clipnic brain, and clipnic skills CLI equivalents)."
        ),
    }
}

fn dispatch_quality_fix(
    this: &mut StudioApp,
    route: &QualityFixRoute,
    window: &mut Window,
    cx: &mut Context<StudioApp>,
) {
    this.studio_chat_route = Some(AgentId::new(route.agent_id));
    this.inspector_open = true;
    this.inspector_tab = InspectorTab::Chat;
    let prompt = route.prompt.clone();
    this.docked_chat_input.update(cx, |s, cx| {
        s.set_value(prompt, window, cx);
    });
    if this.selected_slug.is_some() {
        this.submit_docked_studio_chat(window, cx);
    } else {
        let focus = this.docked_chat_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }
    cx.notify();
}

/// A score part in plain words: its name, and what it found when the score crate only
/// gives machine notes (`key=value`). The routing category keeps the crate's own label.
pub fn plain_dimension(dim: &vh_score::DimensionScore) -> (&'static str, String) {
    let name = match dim.id.as_str() {
        "technical" => "The video file",
        "audio" => "Sound and loudness",
        "visual" => "Picture and framing",
        "plan" => "Follows the shot plan",
        "review" => "Open notes",
        "governance" => "Project notes and files",
        _ => "Other",
    };
    let machine = dim.evidence.contains('=');
    let detail = match dim.id.as_str() {
        "review" if machine => {
            let num = |key: &str| {
                dim.evidence
                    .split_whitespace()
                    .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('=')?.parse::<u32>().ok())
                    .unwrap_or(0)
            };
            format!(
                "{} open note(s), {} review(s) asking for changes",
                num("open_notes"),
                num("fail_reviews")
            )
        }
        "governance" if machine => {
            "The project's notes or files are incomplete; the team fills them in as it works."
                .to_owned()
        }
        _ if machine => "Details are in the project's check files.".to_owned(),
        _ => dim.evidence.replace("promoted artifact", "finished video"),
    };
    (name, detail)
}

fn collect_quality_findings(
    sc_opt: Option<&vh_score::Scorecard>,
    vqc_opt: Option<&vh_score::VisualQcSummary>,
) -> Vec<QualityFinding> {
    let mut findings = Vec::new();

    if let Some(sc) = sc_opt {
        for dim in &sc.dimensions {
            if !dim.passed {
                let (name, detail) = plain_dimension(dim);
                findings.push(QualityFinding {
                    category: dim.label.clone(),
                    title: format!("{name} ({}/{})", dim.points, dim.max_points),
                    detail,
                    critical: dim.points == 0,
                });
            }
        }
        if let Some(ref verdict) = sc.critic_verdict {
            if !verdict.slop_flags.is_empty() {
                findings.push(QualityFinding {
                    category: "Lens Blind Critic Slop".to_owned(),
                    title: format!("Looks generic in {} place(s)", verdict.slop_flags.len()),
                    detail: verdict.slop_flags.join(", "),
                    critical: verdict.status == CriticStatus::Reject,
                });
            }
            if verdict.status != CriticStatus::Ship {
                for note in &verdict.findings {
                    findings.push(QualityFinding {
                        category: "Lens Blind Critic".to_owned(),
                        title: "Fresh eyes found something".to_owned(),
                        detail: note.clone(),
                        critical: verdict.status == CriticStatus::Reject,
                    });
                }
            }
        }
    }

    if let Some(vqc) = vqc_opt {
        if vqc.black_frame_count > 0 {
            findings.push(QualityFinding {
                category: "Black Frames".to_owned(),
                title: format!("{} black frame(s)", vqc.black_frame_count),
                detail: "Trim or cover black frames where clips meet.".to_owned(),
                critical: true,
            });
        }
        if vqc.frozen_frame_count > 0 {
            findings.push(QualityFinding {
                category: "Frozen / Static Slideshow".to_owned(),
                title: format!("The picture stands still {} time(s)", vqc.frozen_frame_count),
                detail: "Add subtle camera motion or cut static holds so the viewer stays engaged."
                    .to_owned(),
                critical: false,
            });
        }
        if vqc.is_vfr {
            findings.push(QualityFinding {
                category: "Variable Frame Rate".to_owned(),
                title: "Sound may drift from the picture".to_owned(),
                detail: "The clip's frame rate changes; convert it to a steady frame rate."
                    .to_owned(),
                critical: false,
            });
        }
        for breach in &vqc.safe_zone_breaches {
            findings.push(QualityFinding {
                category: "Safe-Zone Framing".to_owned(),
                title: "Something sits too close to the edge".to_owned(),
                detail: breach.clone(),
                critical: false,
            });
        }
        for warn in &vqc.perpetual_motion_warnings {
            findings.push(QualityFinding {
                category: "Anti-Slideshow Motion".to_owned(),
                title: "A part with no movement".to_owned(),
                detail: warn.clone(),
                critical: false,
            });
        }
        for leak in &vqc.secret_warnings {
            findings.push(QualityFinding {
                category: "Secret Leak Hygiene".to_owned(),
                title: "A password or key may be visible".to_owned(),
                detail: leak.clone(),
                critical: true,
            });
        }
    }

    findings
}

/// Compact, AI-actionable Quality inspector panel mounted inside `Studio -> Edit`.
pub fn render_quality_inspector_panel(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let sc_opt = app.selected_slug.as_ref().and_then(|s| app.scorecards.get(s));
    let vqc_opt = app.visual_qc_summary.as_ref();
    let tl = &app.timeline_history.current.timeline;

    let (score_label, score_dot) = if let Some(sc) = sc_opt {
        (
            format!("{}/{} {}", sc.total_score, sc.max_score, sc.grade),
            score_dot_color(sc.total_score, p),
        )
    } else {
        ("Needs render".to_owned(), p.text_muted)
    };

    let lufs_txt = sc_opt
        .and_then(|sc| sc.measured_lufs)
        .map_or_else(|| "Loudness not measured".to_owned(), |v| format!("Loudness {v:.1}"));
    let res_txt = sc_opt
        .and_then(|sc| sc.measured_resolution.clone())
        .unwrap_or_else(|| format!("{}x{}", tl.width, tl.height));
    let fps_txt = format!("{} fps", tl.fps.max(1));

    let vqc_issue_count = vqc_opt.map_or(0, |v| {
        v.black_frame_count
            + v.frozen_frame_count
            + usize::from(v.is_vfr)
            + v.safe_zone_breaches.len()
            + v.secret_warnings.len()
    });
    let (vqc_lbl, vqc_dot) = match vqc_opt {
        None => ("Picture check: not run".to_owned(), p.text_muted),
        Some(_) if vqc_issue_count == 0 => ("Picture check: clean".to_owned(), p.dot_green),
        Some(_) => (format!("Picture check: {vqc_issue_count} to look at"), p.dot_amber),
    };

    let (motion_lbl, motion_dot) = match vqc_opt {
        None => ("Motion check: not run".to_owned(), p.text_muted),
        Some(v) if v.perpetual_motion_warnings.is_empty() && v.frozen_frame_count == 0 => {
            ("Motion check: fine".to_owned(), p.dot_green)
        }
        Some(v) => (
            format!(
                "Motion check: {} to look at",
                v.perpetual_motion_warnings.len() + v.frozen_frame_count
            ),
            p.dot_amber,
        ),
    };

    let (critic_lbl, critic_dot) = match sc_opt.and_then(|sc| sc.critic_verdict.as_ref()) {
        None => ("Fresh eyes: not run".to_owned(), p.text_muted),
        Some(v) => (
            format!("Fresh eyes: {}", v.status.as_str()),
            critic_dot_color(v.status, p),
        ),
    };

    let findings = collect_quality_findings(sc_opt, vqc_opt);

    let mut content = div()
        .v_flex()
        .gap(px(10.0))
        .pb(px(14.0))
        // Score header + triggers
        .child(
            card_surface(p)
                .p(px(12.0))
                .v_flex()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child("Quality"),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child(format!("{lufs_txt} · {res_txt} · {fps_txt}")),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child(quiet_dot_badge(score_label, score_dot, p)),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            primary_button("ins-qc-rerun", p)
                                .px(px(9.0))
                                .py(px(4.5))
                                .text_size(px(11.5))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.run_scout_verifier();
                                    this.trigger_visual_qc();
                                    cx.notify();
                                }))
                                .child("Check again"),
                        )
                        .child(
                            subtle_button("ins-qc-critic", p)
                                .px(px(9.0))
                                .py(px(4.5))
                                .text_size(px(11.5))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.trigger_automated_blind_critic();
                                    cx.notify();
                                }))
                                .child("Fresh eyes"),
                        )
                        .child(
                            subtle_button("ins-qc-sheet", p)
                                .px(px(9.0))
                                .py(px(4.5))
                                .text_size(px(11.5))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.trigger_contact_sheet();
                                    cx.notify();
                                }))
                                .child("Frame sheet"),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(5.0))
                        .child(quiet_dot_badge(vqc_lbl, vqc_dot, p))
                        .child(quiet_dot_badge(motion_lbl, motion_dot, p))
                        .child(quiet_dot_badge(critic_lbl, critic_dot, p)),
                ),
        );

    // Actionable Findings section with 1-click "Ask AI to Fix"
    content = content.child(
        div()
            .v_flex()
            .gap(px(6.0))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(2.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_semibold()
                            .text_color(p.text_muted)
                            .child(format!("THINGS TO FIX ({})", findings.len())),
                    ),
            )
            .child(if findings.is_empty() {
                card_surface(p)
                    .p(px(12.0))
                    .h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(if sc_opt.is_some() || vqc_opt.is_some() {
                                p.dot_green
                            } else {
                                p.text_muted
                            })
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.text_secondary)
                            .child(if sc_opt.is_some() || vqc_opt.is_some() {
                                "No open quality defects on the active deliverable."
                            } else {
                                "Click Check again to look at loudness, framing and motion."
                            }),
                    )
                    .into_any_element()
            } else {
                div()
                    .v_flex()
                    .gap(px(6.0))
                    .children(findings.into_iter().enumerate().map(|(idx, f)| {
                        let route = route_quality_finding(&f.category, &f.detail);
                        let route_click = route.clone();
                        let dot_col = if f.critical { p.dot_rose } else { p.dot_amber };
                        card_surface(p)
                            .p(px(10.0))
                            .v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .size(px(6.0))
                                            .rounded_full()
                                            .bg(dot_col)
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(12.0))
                                            .font_medium()
                                            .text_color(p.text)
                                            .truncate()
                                            .child(f.title),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_secondary)
                                    .child(f.detail),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(div())
                                    .child(
                                        subtle_button(
                                            SharedString::from(format!("ins-qc-fix-{idx}")),
                                            p,
                                        )
                                        .px(px(8.0))
                                        .py(px(3.5))
                                        .text_size(px(11.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            dispatch_quality_fix(this, &route_click, window, cx);
                                        }))
                                        .child("Ask the team to fix"),
                                    ),
                            )
                    }))
                    .into_any_element()
            }),
    );

    // Visual QA Strips & Contact Sheets gallery (always shown when any QA image exists;
    // render Contact Sheet and Eye Contact Strip separately so neither shadows the other)
    let has_first_or_last = app.qa_first_img.is_some() || app.qa_last_img.is_some();
    let has_any_qa_visual =
        has_first_or_last || app.latest_contact_sheet.is_some() || app.qa_eyes_img.is_some();
    if has_any_qa_visual {
        let mut qa_gallery: Vec<PathBuf> = Vec::new();
        for qa in [
            app.qa_first_img.as_ref(),
            app.qa_last_img.as_ref(),
            app.latest_contact_sheet.as_ref(),
            app.qa_eyes_img.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if !qa_gallery.contains(&qa.0) {
                qa_gallery.push(qa.0.clone());
            }
        }

        content = content.child(
            card_surface(p)
                .p(px(10.0))
                .v_flex()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_semibold()
                        .text_color(p.text_muted)
                        .child("FRAMES"),
                )
                .when(has_first_or_last, |el| {
                    el.child(
                        div()
                            .h_flex()
                            .gap(px(8.0))
                            .when_some(app.qa_first_img.as_ref(), |row, (qa_path, qa_img)| {
                                let real_path = qa_path.clone();
                                let gallery = qa_gallery.clone();
                                let im = qa_img.clone();
                                row.child(
                                    div()
                                        .id("ins-qa-first-zoom")
                                        .flex_1()
                                        .min_w_0()
                                        .cursor_pointer()
                                        .v_flex()
                                        .gap(px(4.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_image_lightbox(
                                                real_path.clone(),
                                                gallery.clone(),
                                            );
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(p.text_muted)
                                                .truncate()
                                                .child("First Frame"),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .h(px(74.0))
                                                .rounded(px(7.0))
                                                .overflow_hidden()
                                                .bg(p.well)
                                                .border_1()
                                                .border_color(p.hairline)
                                                .child(
                                                    app.media_image(im)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover),
                                                ),
                                        ),
                                )
                            })
                            .when_some(app.qa_last_img.as_ref(), |row, (qa_path, qa_img)| {
                                let real_path = qa_path.clone();
                                let gallery = qa_gallery.clone();
                                let im = qa_img.clone();
                                row.child(
                                    div()
                                        .id("ins-qa-last-zoom")
                                        .flex_1()
                                        .min_w_0()
                                        .cursor_pointer()
                                        .v_flex()
                                        .gap(px(4.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_image_lightbox(
                                                real_path.clone(),
                                                gallery.clone(),
                                            );
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(p.text_muted)
                                                .truncate()
                                                .child("Last Frame"),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .h(px(74.0))
                                                .rounded(px(7.0))
                                                .overflow_hidden()
                                                .bg(p.well)
                                                .border_1()
                                                .border_color(p.hairline)
                                                .child(
                                                    app.media_image(im)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover),
                                                ),
                                        ),
                                )
                            }),
                    )
                })
                .when_some(
                    app.latest_contact_sheet.as_ref(),
                    |el, (sheet_path, sheet_img)| {
                        let real_path = sheet_path.clone();
                        let gallery = qa_gallery.clone();
                        let im = sheet_img.clone();
                        el.child(
                            div()
                                .id("ins-qa-sheet-zoom")
                                .w_full()
                                .cursor_pointer()
                                .v_flex()
                                .gap(px(4.0))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_image_lightbox(real_path.clone(), gallery.clone());
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child("Contact Sheet (click to zoom)"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(88.0))
                                        .rounded(px(7.0))
                                        .overflow_hidden()
                                        .bg(p.well)
                                        .border_1()
                                        .border_color(p.hairline)
                                        .child(app.media_image(im).size_full().object_fit(ObjectFit::Contain)),
                                ),
                        )
                    },
                )
                .when_some(app.qa_eyes_img.as_ref(), |el, (qa_path, qa_img)| {
                    let real_path = qa_path.clone();
                    let gallery = qa_gallery.clone();
                    let im = qa_img.clone();
                    el.child(
                        div()
                            .id("ins-qa-eyes-zoom")
                            .w_full()
                            .cursor_pointer()
                            .v_flex()
                            .gap(px(4.0))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_image_lightbox(real_path.clone(), gallery.clone());
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.text_muted)
                                    .truncate()
                                    .child("Eye Contact Strip (click to zoom)"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(88.0))
                                    .rounded(px(7.0))
                                    .overflow_hidden()
                                    .bg(p.well)
                                    .border_1()
                                    .border_color(p.hairline)
                                    .child(app.media_image(im).size_full().object_fit(ObjectFit::Contain)),
                            ),
                    )
                }),
        );
    }

    // Compact rubric breakdown when a scorecard is present
    if let Some(sc) = sc_opt {
        content = content.child(
            div()
                .v_flex()
                .gap(px(5.0))
                .child(
                    div()
                        .px(px(2.0))
                        .text_size(px(11.0))
                        .font_semibold()
                        .text_color(p.text_muted)
                        .child("HOW THE SCORE ADDS UP"),
                )
                .children(sc.dimensions.iter().map(|d| {
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(9.0))
                        .bg(p.surface)
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .size(px(5.5))
                                        .rounded_full()
                                        .bg(if d.passed { p.dot_green } else { p.dot_amber })
                                        .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_secondary)
                                        .truncate()
                                        .child(plain_dimension(d).0),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(MONO_FONT)
                                .text_size(px(11.0))
                                .text_color(p.text)
                                .child(format!("{}/{}", d.points, d.max_points)),
                        )
                })),
        );
    }

    scrollable_pane("ins-quality-scroll", content).into_any_element()
}

/// The line on an approval card that says why an action approved before needs a new approval.
pub(crate) fn asks_again_line(
    apr: &vh_ledger::ApprovalRecord,
    app: &StudioApp,
    p: Palette,
) -> Option<Div> {
    let reason = apr.asks_again_because(&app.approvals)?;
    let id = apr.approval_id.clone();
    Some(
        div()
            .debug_selector(move || format!("asks-again-{id}"))
            .text_size(px(11.0))
            .text_color(p.text)
            .child(reason),
    )
}

/// What a waiting spend request would pay for (length, format and prompt of the shot), or what
/// became of the call that an approved one paid for.
pub(crate) fn spend_subject(
    apr: &vh_ledger::ApprovalRecord,
    app: &StudioApp,
    p: Palette,
) -> Option<Div> {
    let text = app.approval_shots.get(&apr.approval_id)?.clone();
    let id = apr.approval_id.clone();
    Some(
        div()
            .debug_selector(move || format!("spend-subject-{id}"))
            .w_full()
            .min_w_0()
            .text_size(px(11.0))
            .text_color(p.text)
            .child(text),
    )
}

/// Compact Lifecycle Gates, Open Agent Decisions, and Approvals panel inside `Studio -> Edit`.
pub fn render_gates_inspector_panel(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let current_stage = app
        .selected_slug
        .as_ref()
        .and_then(|s| app.projects.iter().find(|pr| &pr.slug == s))
        .map_or(LifecycleStage::Draft, |pr| pr.stage);

    let stage_rail = [
        (LifecycleStage::Draft, "Brief"),
        (LifecycleStage::TechnicalCheck, "Plan"),
        (LifecycleStage::EditorialReview, "Cut"),
        (LifecycleStage::HumanAccepted, "Checked"),
        (LifecycleStage::Submitted, "Review"),
        (LifecycleStage::Live, "Ship"),
    ];

    let pending_count = app
        .approvals
        .iter()
        .filter(|a| a.human_decision == ApprovalDecision::Pending)
        .count();
    let open_questions: Vec<_> = app
        .questions
        .iter()
        .filter(|q| q.answer.is_none())
        .collect();

    let content = div()
        .v_flex()
        .gap(px(10.0))
        .pb(px(14.0))
        // 6-stage lifecycle rail
        .child(
            card_surface(p)
                .p(px(12.0))
                .v_flex()
                .gap(px(9.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child("Stage"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child(format!("Current: {}", current_stage.as_str())),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .child(
                                    subtle_button("ins-gate-scout", p)
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .text_size(px(11.0))
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.record_scout_pass();
                                            cx.notify();
                                        }))
                                        .child("Quick check"),
                                )
                                .child(
                                    primary_button("ins-gate-advance", p)
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .text_size(px(11.0))
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.advance_stage_next();
                                            cx.notify();
                                        }))
                                        .child("Advance"),
                                ),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .gap(px(3.0))
                        .children(stage_rail.into_iter().map(|(st, short_lbl)| {
                            let active = st == current_stage;
                            let done = st.rank() < current_stage.rank();
                            div()
                                .flex_1()
                                .min_w_0()
                                .py(px(5.0))
                                .px(px(3.0))
                                .rounded(px(7.0))
                                .bg(if active { p.surface_active } else { p.well })
                                .border_1()
                                .border_color(if active { p.hairline_strong } else { p.hairline })
                                .v_flex()
                                .items_center()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .size(px(5.5))
                                        .rounded_full()
                                        .bg(if active || done {
                                            stage_dot_color(st, p)
                                        } else {
                                            p.text_muted.opacity(0.35)
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .when(active, gpui_kit::component::StyledExt::font_medium)
                                        .text_color(if active { p.text } else { p.text_muted })
                                        .truncate()
                                        .child(short_lbl),
                                )
                        })),
                ),
        )
        // Open Agent Questions with quick-answer chips
        .when(!open_questions.is_empty(), |el| {
            el.child(
                div()
                    .v_flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .px(px(2.0))
                            .text_size(px(11.0))
                            .font_semibold()
                            .text_color(p.text_muted)
                            .child(format!("OPEN DECISIONS ({})", open_questions.len())),
                    )
                    .children(open_questions.into_iter().map(|q| {
                        let qid = q.question_id.clone();
                        card_surface(p)
                            .p(px(10.0))
                            .v_flex()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_medium()
                                    .text_color(p.text)
                                    .child(q.question.clone()),
                            )
                            .child(div().h_flex().flex_wrap().gap(px(5.0)).children(
                                q.options.iter().enumerate().map(|(oi, opt)| {
                                    let qid_c = qid.clone();
                                    let ans = opt.clone();
                                    subtle_button(
                                        SharedString::from(format!(
                                            "ins-q-opt-{}-{oi}",
                                            q.question_id
                                        )),
                                        p,
                                    )
                                    .px(px(8.0))
                                    .py(px(3.5))
                                    .text_size(px(11.0))
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        this.answer_question(&qid_c, &ans);
                                        cx.notify();
                                    }))
                                    .child(opt.clone())
                                }),
                            ))
                    })),
            )
        })
        // Zero-Standing-Authority Approvals
        .child(
            div()
                .v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .px(px(2.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_semibold()
                                .text_color(p.text_muted)
                                .child(format!("APPROVALS ({})", app.approvals.len())),
                        )
                        .when(pending_count > 0, |el| {
                            el.child(quiet_dot_badge(
                                format!("{pending_count} pending"),
                                p.dot_amber,
                                p,
                            ))
                        }),
                )
                .child(if app.approvals.is_empty() {
                    card_surface(p)
                        .p(px(12.0))
                        .text_size(px(12.0))
                        .text_color(p.text_muted)
                        .child("Nothing waits for your approval.")
                        .into_any_element()
                } else {
                    div()
                        .v_flex()
                        .gap(px(6.0))
                        .children(app.approvals.iter().map(|apr| {
                            let id_ok = apr.approval_id.clone();
                            let id_no = apr.approval_id.clone();
                            let (status_lbl, dot) = match apr.human_decision {
                                ApprovalDecision::Approved => ("Approved", p.dot_green),
                                ApprovalDecision::Denied => ("Rejected", p.dot_rose),
                                _ => ("Pending", p.dot_amber),
                            };
                            card_surface(p)
                                .p(px(10.0))
                                .v_flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(12.0))
                                                .font_medium()
                                                .text_color(p.text)
                                                .truncate()
                                                .child(format!(
                                                    "{} -> {}",
                                                    apr.action_class.as_str(),
                                                    apr.target
                                                )),
                                        )
                                        .child(quiet_dot_badge(status_lbl, dot, p)),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child(format!(
                                            "{} · {} · {}",
                                            apr.cost_ceiling,
                                            apr.blast_radius,
                                            apr.action_hash.short_hex()
                                        )),
                                )
                                .when(apr.human_decision == ApprovalDecision::Pending, |el| {
                                    el.children(asks_again_line(apr, app, p))
                                })
                                .children(spend_subject(apr, app, p))
                                .when(apr.human_decision == ApprovalDecision::Pending, |el| {
                                    el.child(
                                        div()
                                            .h_flex()
                                            .gap(px(6.0))
                                            .child(
                                                primary_button(
                                                    SharedString::from(format!(
                                                        "ins-apr-ok-{}",
                                                        apr.approval_id
                                                    )),
                                                    p,
                                                )
                                                .px(px(9.0))
                                                .py(px(4.0))
                                                .text_size(px(11.0))
                                                .on_click(cx.listener(move |this, _, _w, cx| {
                                                    this.decide_approval(
                                                        &id_ok,
                                                        ApprovalDecision::Approved,
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Approve"),
                                            )
                                            .child(
                                                subtle_button(
                                                    SharedString::from(format!(
                                                        "ins-apr-no-{}",
                                                        apr.approval_id
                                                    )),
                                                    p,
                                                )
                                                .px(px(9.0))
                                                .py(px(4.0))
                                                .text_size(px(11.0))
                                                .on_click(cx.listener(move |this, _, _w, cx| {
                                                    this.decide_approval(
                                                        &id_no,
                                                        ApprovalDecision::Denied,
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Reject"),
                                            ),
                                    )
                                })
                        }))
                        .into_any_element()
                }),
        )
        // Compact Specialist Reviews summary when recorded
        .when(!app.reviews.is_empty(), |el| {
            el.child(
                div()
                    .v_flex()
                    .gap(px(5.0))
                    .child(
                        div()
                            .px(px(2.0))
                            .text_size(px(11.0))
                            .font_semibold()
                            .text_color(p.text_muted)
                            .child(format!("RECENT REVIEWS ({})", app.reviews.len())),
                    )
                    .children(app.reviews.iter().take(5).map(|rev| {
                        card_surface(p)
                            .p(px(9.0))
                            .v_flex()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_medium()
                                            .text_color(p.text)
                                            .child(rev.reviewer_role.clone()),
                                    )
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_size(px(10.5))
                                            .text_color(p.text_muted)
                                            .child(rev.verdict.as_str().to_owned()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_secondary)
                                    .child(rev.notes.clone()),
                            )
                    })),
            )
        });

    scrollable_pane("ins-gates-scroll", content).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::route_quality_finding;

    #[test]
    fn quality_routing_maps_audio_and_lufs_to_echo() {
        let route = route_quality_finding("Audio Loudness", "Measured -19.4 LUFS, target -14.0 LUFS");
        assert_eq!(route.agent_id, "audio");
        assert_eq!(route.agent_name, "Echo");
        assert!(route.prompt.contains("-14.0 LUFS"));
    }

    #[test]
    fn quality_routing_maps_static_and_slideshow_to_dash() {
        let route = route_quality_finding(
            "Anti-Slideshow Motion",
            "Static hold detected for 8.4s with frozen frames",
        );
        assert_eq!(route.agent_id, "motion");
        assert_eq!(route.agent_name, "Dash");
        assert!(route.prompt.contains("studio_timeline"));
        assert!(route.prompt.contains("studio_timeline_apply_ops"));
        assert!(route.prompt.contains("clipnic timeline"));
        assert!(route.prompt.contains("clipnic brain"));
        assert!(route.prompt.contains("clipnic skills"));
    }

    #[test]
    fn quality_routing_maps_missing_artifact_to_forge() {
        let route = route_quality_finding(
            "Deliverable Check",
            "Artifact missing on disk: deliverables/studio-reel-v4.mp4",
        );
        assert_eq!(route.agent_id, "forge");
        assert_eq!(route.agent_name, "Forge");
        assert!(route.prompt.contains("deliverables/studio-reel-v4.mp4"));
    }

    #[test]
    fn score_parts_and_findings_read_in_plain_words() {
        let dim = |id: &str, label: &str, evidence: &str| vh_score::DimensionScore {
            id: id.to_owned(),
            label: label.to_owned(),
            points: 0,
            max_points: 20,
            passed: false,
            evidence: evidence.to_owned(),
        };
        let (name, detail) = super::plain_dimension(&dim(
            "technical",
            "Technical Decode & SHA-256",
            "No promoted artifact yet",
        ));
        assert_eq!(name, "The video file");
        assert_eq!(detail, "No finished video yet");
        let (name, detail) = super::plain_dimension(&dim(
            "review",
            "Review Notes & Dissent",
            "open_notes=2 pass_reviews=0 fail_reviews=1",
        ));
        assert_eq!(name, "Open notes");
        assert_eq!(detail, "2 open note(s), 1 review(s) asking for changes");
        let (_, detail) = super::plain_dimension(&dim(
            "governance",
            "Governance & Provenance",
            "stage=draft obsidian_md=false pending_approvals=0",
        ));
        assert!(!detail.contains('='), "{detail}");
        assert_eq!(crate::production::shot_words("shot-03"), "Shot 3");
        assert_eq!(crate::production::shot_words("_sound"), "_sound");
    }

    #[test]
    fn quality_routing_maps_framing_and_slop_to_lens() {
        let route = route_quality_finding(
            "Safe-Zone Framing",
            "Lower-third breaches bottom safe zone by 24px",
        );
        assert_eq!(route.agent_id, "lens");
        assert_eq!(route.agent_name, "Lens");
        assert!(route.prompt.contains("safe zone"));
    }

    #[test]
    fn quality_routing_defaults_pacing_to_vega() {
        let route = route_quality_finding("Editorial Pacing", "Opening hook takes 9s before payoff");
        assert_eq!(route.agent_id, "story-editor");
        assert_eq!(route.agent_name, "Vega");
        assert!(route.prompt.contains("Opening hook"));
        assert!(route.prompt.contains("studio_timeline"));
        assert!(route.prompt.contains("studio_timeline_apply_ops"));
        assert!(route.prompt.contains("clipnic timeline"));
        assert!(route.prompt.contains("clipnic brain"));
        assert!(route.prompt.contains("clipnic skills"));
    }
}
