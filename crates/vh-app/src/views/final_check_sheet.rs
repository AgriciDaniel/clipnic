//! One verdict for the current cut. Supporting reports stay behind the menu.
use crate::assets::icon_svg;
use crate::final_check::{CheckOutcome, open_questions, pending_approvals};
use crate::state::{AttachmentTarget, FilmTab, InspectorTab, NavSection, StudioApp};
use crate::theme::{MONO_FONT, Palette, format_ms};
use crate::views::primitives::{
    borderless_trigger, primary_button, scrollable_pane, subtle_button,
};
use crate::views::{approvals_scorecard as reports, films, metrics::*, status_bar::Details};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vh_core::ApprovalDecision;
use vh_timeline::ProjectTimeline;

pub fn final_check_summary(needs_you: usize) -> String {
    match needs_you {
        0 => "Nothing waits for you".to_owned(),
        1 => "1 thing needs you".to_owned(),
        n => format!("{n} things need you"),
    }
}

#[derive(Clone)]
struct Finding {
    title: String,
    detail: String,
    time: Option<u64>,
}

fn shot_time(tl: &ProjectTimeline, id: &str, path: Option<&str>) -> Option<u64> {
    tl.video_clips
        .iter()
        .position(|clip| {
            clip.clip_id == id
                || clip.label == id
                || clip.asset_path.file_stem().is_some_and(|stem| stem == id)
                || path.is_some_and(|p| !p.is_empty() && clip.asset_path.ends_with(p))
        })
        .map(|index| tl.clip_start_ms(index))
}

fn shot(app: &StudioApp, id: &str, fix: &str) -> Finding {
    let plan = app
        .hybrid_storyboard
        .as_ref()
        .and_then(|s| s.shots.iter().find(|v| v.shot_id == id));
    let output = app
        .production_view
        .as_ref()
        .and_then(|(_, p)| p.units.iter().find(|u| u.id == id))
        .and_then(|u| u.output.as_deref())
        .or_else(|| plan.and_then(|s| s.rendered_clip_path.as_deref()));
    let mut title = crate::production::shot_words(id);
    if let Some(s) = plan
        && !s.title.trim().is_empty()
        && s.title != title
    {
        title.push_str(" · ");
        title.push_str(s.title.split(" (").next().unwrap_or_default());
    }
    Finding {
        title,
        detail: if fix.is_empty() {
            "Redo this shot".into()
        } else {
            fix.into()
        },
        time: shot_time(&app.timeline_history.current.timeline, id, output),
    }
}

fn edit(app: &mut StudioApp, window: &mut Window, cx: &mut Context<StudioApp>) {
    app.final_check_open = false;
    app.active_section = NavSection::Studio;
    app.film_tab = FilmTab::Review;
    window.focus(&app.focus_handle, cx);
    cx.notify();
}

// Use one request for the whole set. Never send a separate draft or its files.
fn fix(
    app: &mut StudioApp,
    findings: &[Finding],
    window: &mut Window,
    cx: &mut Context<StudioApp>,
) {
    if !app.docked_chat_input.read(cx).value().trim().is_empty()
        || !app
            .staged_attachments(AttachmentTarget::DockedChat)
            .is_empty()
    {
        app.show_notice("Finish the current chat draft before asking for fixes.");
        cx.notify();
        return;
    }
    let notes = findings
        .iter()
        .map(|f| format!("{}: {}", f.title, f.detail))
        .collect::<Vec<_>>()
        .join("\n");
    let mut route = reports::route_quality_finding("Final check", &notes);
    if findings.len() > 1 {
        route.agent_id = "story-editor";
        route.prompt = format!(
            "Fix all of these findings in the current video, then check the result.\n{notes}"
        );
    }
    edit(app, window, cx);
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Chat;
    app.studio_chat_route = Some(vh_core::AgentId::new(route.agent_id));
    app.docked_chat_input
        .update(cx, |s, cx| s.set_value(route.prompt, window, cx));
    app.submit_docked_studio_chat(window, cx);
}

fn menu(p: Palette, cx: &mut Context<StudioApp>) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    Button::new("check-menu")
        .ghost()
        .size(px(CONTROL_H))
        .icon(icon_svg("icons/ellipsis.svg", ICON, p.text))
        .accessibility_label("Check details and history")
        .tooltip("Check details and history")
        .dropdown_menu(move |menu, _, _| {
            let review = weak.clone();
            let history = weak.clone();
            let fresh = weak.clone();
            let frames = weak.clone();
            menu.item(
                PopupMenuItem::new("Review details and frames").on_click(move |_, _, cx| {
                    let _ = review.update(cx, |app, cx| {
                        app.shell.details = Some(Details::Review);
                        cx.notify();
                    });
                }),
            )
            .item(PopupMenuItem::new("Fresh eyes").on_click(move |_, _, cx| {
                let _ = fresh.update(cx, |app, cx| {
                    app.trigger_automated_blind_critic();
                    cx.notify();
                });
            }))
            .item(PopupMenuItem::new("Frame sheet").on_click(move |_, _, cx| {
                let _ = frames.update(cx, |app, cx| {
                    app.trigger_contact_sheet();
                    app.shell.details = Some(Details::Review);
                    cx.notify();
                });
            }))
            .item(
                PopupMenuItem::new("History and stage").on_click(move |_, _, cx| {
                    let _ = history.update(cx, |app, cx| {
                        app.shell.details = Some(Details::History);
                        cx.notify();
                    });
                }),
            )
        })
}

fn waiting(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    let mut body = div().v_flex().gap(px(GAP_GROUP));
    for q in app.questions.iter().filter(|q| q.answer.is_none()) {
        body =
            body.child(q.question.clone())
                .child(div().h_flex().flex_wrap().gap(px(GAP)).children(
                    q.options.iter().enumerate().map(|(i, opt)| {
                        let id = q.question_id.clone();
                        let answer = opt.clone();
                        subtle_button(SharedString::from(format!("answer-{id}-{i}")), p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.answer_question(&id, &answer);
                                cx.notify();
                            }))
                            .child(opt.clone())
                    }),
                ));
    }
    for a in app
        .approvals
        .iter()
        .filter(|a| a.human_decision == ApprovalDecision::Pending)
    {
        body = body
            .child(format!("{} · {}", a.action_class.as_str(), a.target))
            .children(reports::asks_again_line(a, app, p))
            .children(reports::spend_subject(a, app, p))
            .child(div().text_color(p.text_secondary).child(format!(
                "{} · {} · {}",
                a.cost_ceiling,
                a.blast_radius,
                a.action_hash.short_hex()
            )))
            .child(
                div().h_flex().gap(px(GAP)).children(
                    [
                        ("Approve", ApprovalDecision::Approved),
                        ("Reject", ApprovalDecision::Denied),
                    ]
                    .into_iter()
                    .map(|(label, decision)| {
                        let id = a.approval_id.clone();
                        subtle_button(SharedString::from(format!("{label}-{id}")), p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.decide_approval(&id, decision);
                                cx.notify();
                            }))
                            .child(label)
                    }),
                ),
            );
    }
    body
}

fn verdict_title(count: usize, revise: bool, checked: bool, waiting: usize) -> String {
    match count {
        1 => "Fix one thing before export".into(),
        n if n > 1 => format!("Fix {n} things before export"),
        _ if revise => "Needs another pass".into(),
        _ if waiting > 0 => final_check_summary(waiting),
        _ if checked => "Ready to export".into(),
        _ => "This version hasn’t been checked".into(),
    }
}

fn issue_row(i: usize, f: &Finding, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    let finding = f.clone();
    div()
        .w_full()
        .min_h(px(93.))
        .py(px(GAP_GROUP))
        .border_t_1()
        .border_color(p.hairline_strong)
        .h_flex()
        .items_center()
        .gap(px(GAP_GROUP))
        .child(icon_svg("icons/film.svg", ICON, p.text_secondary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .v_flex()
                .gap(px(4.))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(GAP))
                        .child(div().min_w_0().font_medium().child(f.title.clone()))
                        .when_some(f.time, |el, time| {
                            el.child(
                                borderless_trigger(
                                    SharedString::from(format!("seek-{i}")),
                                    false,
                                    p,
                                )
                                .font_family(MONO_FONT)
                                .text_size(px(TEXT_META))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    edit(this, w, cx);
                                    this.seek_to(time);
                                }))
                                .child(format_ms(time)),
                            )
                        }),
                )
                .child(div().text_color(p.text_secondary).child(f.detail.clone())),
        )
        .child(
            subtle_button(SharedString::from(format!("fix-{i}")), p)
                .h(px(CONTROL_H))
                .text_size(px(TEXT_BODY))
                .on_click(cx.listener(move |this, _, w, cx| {
                    fix(this, std::slice::from_ref(&finding), w, cx);
                }))
                .child("Fix"),
        )
}

pub fn stale_check(app: &StudioApp, slug: &vh_core::ProjectSlug) -> bool {
    app.shell.videos.get(slug).is_some_and(|status| {
        status.stale
            || app
                .timeline_file_mtime
                .zip(status.checked_at)
                .is_some_and(|(edit, check)| edit > check)
    })
}

fn picture_findings(q: &vh_score::VisualQcSummary) -> Vec<Finding> {
    let mut issues = Vec::new();
    let mut add = |title: &str, detail: String| {
        issues.push(Finding {
            title: title.into(),
            detail,
            time: None,
        });
    };
    if q.black_frame_count > 0 {
        add(
            "Black frames",
            format!("Check {} black frames around cuts.", q.black_frame_count),
        );
    }
    if q.frozen_frame_count > 0 {
        add(
            "Frozen picture",
            format!("Check {} unexpected pauses.", q.frozen_frame_count),
        );
    }
    if q.is_vfr {
        add(
            "Sound may drift",
            "Convert the video to a steady frame rate.".into(),
        );
    }
    for detail in &q.safe_zone_breaches {
        add("Too close to the edge", detail.clone());
    }
    for detail in &q.perpetual_motion_warnings {
        add("Movement", detail.clone());
    }
    if !q.secret_warnings.is_empty() {
        add(
            "Private information",
            "Check the picture for exposed passwords or keys and hide them.".into(),
        );
    }
    issues
}

// Keep frames reachable when the legacy report would show an old or conflicting score.
fn frames(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> AnyElement {
    let images = [
        ("First frame", app.qa_first_img.as_ref()),
        ("Last frame", app.qa_last_img.as_ref()),
        ("Frame sheet", app.latest_contact_sheet.as_ref()),
        ("Eye contact", app.qa_eyes_img.as_ref()),
    ];
    let gallery: Vec<_> = images
        .iter()
        .filter_map(|(_, img)| img.map(|(path, _)| path.clone()))
        .collect();
    let mut body = div()
        .v_flex()
        .gap(px(GAP_GROUP))
        .text_color(p.text_secondary);
    if gallery.is_empty() {
        body = body.child("No review frames yet.").child(
            subtle_button("make-frames", p)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.trigger_contact_sheet();
                    cx.notify();
                }))
                .child("Make frame sheet"),
        );
    }
    for (label, image) in images {
        if let Some((path, frame)) = image {
            let path = path.clone();
            let gallery = gallery.clone();
            body = body.child(
                div()
                    .id(label)
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.open_image_lightbox(path.clone(), gallery.clone());
                        w.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .v_flex()
                    .child(label)
                    .child(
                        app.media_image(frame.clone())
                            .w_full()
                            .h(px(320.))
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        }
    }
    scrollable_pane("check-frames", body).into_any_element()
}

fn export_label(open: bool) -> &'static str {
    if open { "Export anyway" } else { "Export" }
}

fn offer_fix_all(count: usize) -> bool {
    count >= 2
}

pub fn render_final_check_sheet(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let Some(slug) = app.selected_slug.as_ref() else {
        return div()
            .p(px(GAP_SECTION))
            .child("Open a video first")
            .into_any_element();
    };
    let project = app.projects.iter().find(|v| &v.slug == slug);
    let stale = stale_check(app, slug);
    let check = app
        .check_verdicts
        .get(slug)
        .filter(|_| !stale && !app.production_is_live());
    let score = app.scorecards.get(slug).filter(|s| {
        !stale
            && s.artifact_sha256.is_some()
            && s.artifact_sha256 == project.and_then(|v| v.latest_sha256)
    });
    if let Some(details) = app.shell.details {
        let report = match details {
            Details::History => reports::render_gates_inspector_panel(app, p, cx),
            Details::Review if score.is_some() && check.is_none() && !app.production_is_live() => {
                reports::render_quality_inspector_panel(app, p, cx)
            }
            Details::Review => frames(app, p, cx),
        };
        return div()
            .v_flex()
            .size_full()
            .max_w(px(680.))
            .mx_auto()
            .p(px(20.))
            .gap(px(GAP_GROUP))
            .child(
                borderless_trigger("back-to-check", false, p)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shell.details = None;
                        cx.notify();
                    }))
                    .child("Back to Final check"),
            )
            .child(report)
            .into_any_element();
    }
    let blocked = check.is_some_and(|v| v.outcome == CheckOutcome::Blocked);
    let mut issues = Vec::new();
    let mut revise = false;
    let mut checked = false;
    if let Some(v) = check {
        checked = true;
        revise = v.outcome == CheckOutcome::Revise;
        issues.extend(v.fixes.iter().map(|(id, fix)| shot(app, id, fix)));
        if revise && issues.is_empty() && !v.summary.is_empty() {
            issues.push(Finding {
                title: "Video".into(),
                detail: v.summary.clone(),
                time: None,
            });
        }
    } else if let Some((_, ready)) = films::format_quality_badge(score)
        && !app.production_is_live()
    {
        checked = true;
        revise = !ready;
        if let Some(s) = score {
            for dim in s.dimensions.iter().filter(|d| !d.passed) {
                let (title, detail) = reports::plain_dimension(dim);
                issues.push(Finding {
                    title: title.into(),
                    detail,
                    time: None,
                });
            }
        }
    }
    if let Some((video, revision)) = &app.shell.picture_check
        && video == slug
        && *revision == app.timeline_history.current.revision
        && let Some(q) = &app.visual_qc_summary
    {
        issues.extend(picture_findings(q));
    }
    let decisions = pending_approvals(&app.approvals) + open_questions(&app.questions);
    let has_result = checked || !issues.is_empty();
    let title = if blocked {
        "The check could not finish".to_owned()
    } else {
        verdict_title(issues.len(), revise, checked, decisions)
    };
    let open = blocked || revise || !issues.is_empty() || decisions > 0;
    let export = if checked && !open {
        primary_button("check-export", p)
    } else {
        subtle_button("check-export", p)
    };
    let tl = &app.timeline_history.current.timeline;
    let mut body =
        div()
            .w_full()
            .max_w(px(680.))
            .mx_auto()
            .px(px(20.))
            .pt(px(if app.studio_narrow { 64. } else { 120. }))
            .v_flex()
            .text_size(px(TEXT_BODY))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(GAP_GROUP))
                    .mb(px(36.))
                    .child(films::poster(app, slug, 100., 56., p))
                    .child(
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .child(div().font_semibold().child(
                                project.map_or_else(|| slug.to_string(), |v| v.title.clone()),
                            ))
                            .child(
                                div()
                                    .text_size(px(TEXT_META))
                                    .text_color(p.text_secondary)
                                    .child(format!(
                                        "{} · {}",
                                        films::format_poster_duration(
                                            app.effective_total_duration_ms()
                                        ),
                                        films::format_aspect_ratio(tl.width, tl.height)
                                            .unwrap_or_default()
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(GAP))
                    .mb(px(GAP_SECTION))
                    .child(div().size(px(12.)).rounded_full().bg(if open {
                        p.dot_amber
                    } else if checked {
                        p.dot_green
                    } else {
                        p.text_secondary
                    }))
                    .child(div().font_semibold().text_size(px(TEXT_TITLE)).child(title)),
            );
    if let Some(v) = check
        && !v.summary.is_empty()
        && (!revise || !v.fixes.is_empty())
    {
        body = body.child(
            div()
                .mb(px(GAP_GROUP))
                .text_color(p.text_secondary)
                .child(v.summary.clone()),
        );
    }
    for (i, f) in issues.iter().enumerate() {
        body = body.child(issue_row(i, f, p, cx));
    }
    if decisions > 0 {
        body = body.child(waiting(app, p, cx).my(px(GAP_GROUP)));
    }
    body = body.child(
        div()
            .h_flex()
            .items_center()
            .border_t_1()
            .border_color(p.hairline_strong)
            .pt(px(GAP_GROUP))
            .gap(px(GAP))
            .child(
                (if has_result {
                    borderless_trigger("check-again", false, p)
                } else {
                    primary_button("check-again", p)
                })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.run_scout_verifier();
                        this.trigger_visual_qc();
                        cx.notify();
                    }))
                    .child(if blocked {
                        "Run check again"
                    } else if has_result {
                        "Check again"
                    } else {
                        "Run check"
                    }),
            )
            .child(menu(p, cx))
            .child(div().flex_1())
            .when(offer_fix_all(issues.len()), |el| {
                el.child(
                    primary_button("fix-all", p)
                        .h(px(CONTROL_H))
                        .text_size(px(TEXT_BODY))
                        .on_click(cx.listener(move |this, _, w, cx| fix(this, &issues, w, cx)))
                        .child("Fix all"),
                )
            })
            .child(
                export
                    .h(px(CONTROL_H))
                    .text_size(px(TEXT_BODY))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_export_modal();
                        cx.notify();
                    }))
                    .child(export_label(open)),
            ),
    );
    scrollable_pane("final-check", body).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{final_check_summary, shot_time, verdict_title};
    #[test]
    fn summary_uses_plain_words_and_counts() {
        assert_eq!(final_check_summary(0), "Nothing waits for you");
        assert_eq!(final_check_summary(1), "1 thing needs you");
        assert_eq!(final_check_summary(3), "3 things need you");
    }
    #[test]
    fn only_a_clean_current_check_allows_a_ready_verdict() {
        assert_eq!(verdict_title(0, false, false, 0), "This version hasn’t been checked");
        assert_eq!(verdict_title(0, false, true, 1), "1 thing needs you");
        assert_eq!(
            verdict_title(2, true, true, 0),
            "Fix 2 things before export"
        );
        assert_eq!(verdict_title(0, false, true, 0), "Ready to export");
    }
    #[test]
    fn fix_all_and_export_follow_open_findings() {
        assert!(!super::offer_fix_all(0));
        assert!(!super::offer_fix_all(1));
        assert!(super::offer_fix_all(2));
        assert_eq!(super::export_label(true), "Export anyway");
        assert_eq!(super::export_label(false), "Export");
    }

    #[test]
    fn picture_problems_are_actionable_without_copying_private_text() {
        let qc = vh_score::VisualQcSummary {
            black_frame_count: 2,
            secret_warnings: vec!["sensitive sample".into()],
            ..vh_score::VisualQcSummary::default()
        };
        let rows = super::picture_findings(&qc);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| !r.detail.contains("sensitive sample")));
    }

    #[test]
    fn shot_seek_uses_edited_order_and_never_guesses_from_a_number() {
        let mut tl = vh_timeline::ProjectTimeline::default();
        for id in ["shot-05", "shot-01"] {
            tl.video_clips.push(vh_timeline::VideoTrackClip::new(
                format!("out/{id}.mp4").into(),
                "Cut".into(),
                1500,
            ));
        }
        assert_eq!(shot_time(&tl, "shot-01", None), Some(1500));
        assert_eq!(shot_time(&tl, "shot-05", None), Some(0));
        assert_eq!(shot_time(&tl, "shot-02", None), None);
        assert_eq!(
            shot_time(&tl, "custom", Some("out/shot-01.mp4")),
            Some(1500)
        );
    }
}
