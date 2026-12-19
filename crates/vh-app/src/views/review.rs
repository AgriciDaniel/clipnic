//! Studio review, drawing, chat and selection settings.
//! - Cinema video player with `Big | Small | Bars` + `Fit` framing, `-1f / +1f` frame step,
//!   10%/5% Safe-Grid hairline overlay, `Draft | Half | Full` quality selector, interactive
//!   `Move on screen` clip transform handles, Draw-on-Frame vector callouts with 1-click
//!   "Send region to Chat", Before/After compare, and Multi-Scene switcher pills
//! - Scrubbable multi-track timeline (`render_filmstrip_timeline`)
//! - Chat by default, clip settings on selection, other panels from the Studio menu.

use crate::assets::icon_svg;
use crate::state::{
    ActiveChatRun, AspectRatioGuide, DrawTool, DrawnOverlay, InspectorTab, StudioApp,
};
use crate::theme::{MONO_FONT, Palette, format_ms};
use crate::views::director_panel::render_director_inspector_panel;
use crate::views::docked_chat::render_clip_properties_inspector;
use crate::views::files::render_files_inspector_panel;
use crate::views::media_bin::render_media_bin_drawer;
use crate::views::primitives::{
    borderless_pill, borderless_trigger, card_surface, extract_checklist_progress,
    format_tool_step_summary, quiet_dot_badge, scrollable_pane, subtle_button,
};
use crate::views::timeline_view::{
    ClipSubTab, PreviewSizeMode, TimelineInspectorMode, TimelineUiState,
    count_timeline_keyframes, read_ui_state, render_filmstrip_timeline,
    set_active_timeline_project, update_ui_state,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::Path;
use std::sync::Arc;
use vh_core::ProjectSlug;
use vh_timeline::{
    ClipKeyframe, ClipTransform, EffectiveClipTransform, KeyframeEasing, MotionPreset, OverlayKind,
    TimelineOp, TransitionKind,
};

/// Clamps normalized screen-space clip offsets within safe viewport range.
pub fn clamp_transform_offset(offset: f32) -> f32 {
    offset.clamp(-0.50, 0.50)
}

/// Formats active drawn overlays on the current frame into a crisp Chat prompt with
/// timecode, clip label, and normalized region coordinates.
pub fn format_drawn_regions_prompt(
    playhead_ms: u64,
    clip_label: &str,
    overlays: &[DrawnOverlay],
) -> String {
    let tc = format_ms(playhead_ms);
    if overlays.is_empty() {
        return format!("Inspect clip '{clip_label}' at {tc} and suggest a clean visual polish.");
    }
    let regions: Vec<String> = overlays
        .iter()
        .enumerate()
        .map(|(i, ov)| {
            let x0 = ov.start_x.min(ov.end_x);
            let x1 = ov.start_x.max(ov.end_x);
            let y0 = ov.start_y.min(ov.end_y);
            let y1 = ov.start_y.max(ov.end_y);
            format!(
                "#{} {} [x:{x0:.2}..{x1:.2}, y:{y0:.2}..{y1:.2}]",
                i + 1,
                ov.tool.label()
            )
        })
        .collect();
    format!(
        "At {tc} on clip '{clip_label}', inspect the drawn frame region(s): {}. Apply a clean non-destructive fix or callout targeting this exact area.",
        regions.join("; ")
    )
}

fn active_clip_label(app: &StudioApp) -> String {
    let tl = &app.timeline_history.current.timeline;
    app.selected_timeline_clip_id
        .as_deref()
        .and_then(|id| tl.video_clips.iter().find(|c| c.clip_id == id))
        .or_else(|| tl.video_clips.first())
        .map_or_else(|| "Active Video".to_owned(), |c| c.label.clone())
}

fn transform_position(size: f32, offset: f32) -> f32 {
    (0.5 - size * 0.5 + offset).max(0.04).min(0.96 - size)
}

fn overlay_length(length: f32, scale: f32, minimum: f32) -> f32 {
    (length * 0.28 * scale.clamp(0.15, 2.5))
        .max(minimum)
        .min(length * 0.92)
}

fn apply_clip_transform_op(
    this: &mut StudioApp,
    clip_id: &str,
    transform: ClipTransform,
    summary: &str,
) {
    let Some(slug) = this.selected_slug.clone() else {
        this.show_notice("Select a film project first");
        return;
    };
    if this.timeline_blocked {
        return;
    }
    this.agent_touched_clips.remove(clip_id);
    match this.timeline_history.apply_ops(
        "Human",
        summary,
        &[TimelineOp::SetTransform {
            clip_id: clip_id.to_owned(),
            transform,
        }],
    ) {
        Ok(rev) => {
            this.save_timeline(&slug);
            this.refresh_stage_preview_after_clip_edit();
            this.show_notice(format!("{summary} (rev {rev})"));
        }
        Err(e) => this.show_notice(format!("Transform skipped: {e}")),
    }
}

fn apply_clip_keyframes_op(
    this: &mut StudioApp,
    clip_id: &str,
    keyframes: Vec<ClipKeyframe>,
    summary: &str,
) {
    let Some(slug) = this.selected_slug.clone() else {
        this.show_notice("Select a film project first");
        return;
    };
    if this.timeline_blocked {
        return;
    }
    this.agent_touched_clips.remove(clip_id);
    match this.timeline_history.apply_ops(
        "Human",
        summary,
        &[TimelineOp::SetKeyframes {
            clip_id: clip_id.to_owned(),
            keyframes,
        }],
    ) {
        Ok(rev) => {
            this.save_timeline(&slug);
            this.show_notice(format!("{summary} (rev {rev})"));
        }
        Err(e) => this.show_notice(format!("Keyframe edit skipped: {e}")),
    }
}

fn send_regions_to_docked_chat(
    this: &mut StudioApp,
    overlays: &[DrawnOverlay],
    window: &mut Window,
    cx: &mut Context<StudioApp>,
) {
    let label = active_clip_label(this);
    let prompt = format_drawn_regions_prompt(this.playhead_ms, &label, overlays);
    this.show_inspector(InspectorTab::Chat);
    let draft = this.docked_chat_input.read(cx).value().to_string();
    let prompt = format!("{draft}\n{prompt}").trim().to_owned();
    this.docked_chat_input.update(cx, |s, cx| {
        s.set_value(prompt, window, cx);
    });
    let focus = this.docked_chat_input.read(cx).focus_handle(cx);
    window.focus(&focus, cx);
    this.show_notice("Loaded drawn region into Chat");
    cx.notify();
}

fn format_live_agent_step_summary(run: &ActiveChatRun, vault_root: &Path) -> String {
    let last_is_checklist = run
        .tool_steps
        .last()
        .is_some_and(|s| s.name.eq_ignore_ascii_case("update_steps"));
    if last_is_checklist
        && let Some(progress) = extract_checklist_progress(&run.tool_steps, vault_root)
    {
        return progress;
    }
    if let Some(raw) = run.active_tool_label.as_deref() {
        let clean = format_tool_step_summary(raw, vault_root);
        if !clean.is_empty() {
            return clean;
        }
    }
    if let Some(progress) = extract_checklist_progress(&run.tool_steps, vault_root) {
        return progress;
    }
    if let Some(last) = run.tool_steps.last() {
        let raw = if last.summary.trim().is_empty() {
            last.name.as_str()
        } else {
            last.summary.as_str()
        };
        let clean = format_tool_step_summary(raw, vault_root);
        if !clean.is_empty() {
            return clean;
        }
    }
    "Working".to_owned()
}

fn render_live_agent_editing_bar(
    app: &StudioApp,
    run: &ActiveChatRun,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Stateful<Div> {
    let agent_name = app
        .role_by_id(&run.agent_id)
        .map_or_else(|| "Specialist".to_owned(), |r| r.name.clone());
    let step_summary = format_live_agent_step_summary(run, app.vault.root());
    let elapsed_secs = run.started_at.elapsed().as_secs();
    let elapsed_mm_ss = format!("{:02}:{:02}", elapsed_secs / 60, elapsed_secs % 60);

    div()
        .id("rev-live-agent-bar")
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(10.0))
        .bg(p.surface_elevated)
        .border_1()
        .border_color(p.hairline_strong)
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
                        .size(px(6.5))
                        .rounded_full()
                        .bg(p.dot_green)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_medium()
                        .text_color(p.text)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child(format!("{agent_name} editing live")),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.text_muted)
                        .flex_shrink_0()
                        .child("\u{00b7}"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.text_secondary)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(step_summary),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text_muted)
                        .whitespace_nowrap()
                        .child(format!("\u{00b7} {elapsed_mm_ss}")),
                )
                .when(app.user_locked_stage_frame, |el| {
                    el.child(
                        borderless_trigger("rev-follow-live-btn", false, p)
                            .px(px(7.0))
                            .py(px(2.5))
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.user_locked_stage_frame = false;
                                this.selected_live_still_path = None;
                                if let Some(s) = this.live_agent_stills.last() {
                                    this.frame_image = Some(Arc::clone(&s.image));
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .size(px(5.0))
                                    .rounded_full()
                                    .bg(p.dot_green)
                                    .flex_shrink_0(),
                            )
                            .child(div().text_size(px(10.5)).font_medium().child("Follow live")),
                    )
                }),
        )
}

fn render_live_beat_filmstrip(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let still_count = app.live_agent_stills.len();
    let is_live = app.active_run_for_selected_project().is_some();
    let gallery: Vec<std::path::PathBuf> = app
        .live_agent_stills
        .iter()
        .map(|s| s.path.clone())
        .collect();

    div()
        .w_full()
        .h(px(54.0))
        .flex_shrink_0()
        .px(px(8.0))
        .rounded(px(9.0))
        .bg(p.surface)
        .border_1()
        .border_color(p.hairline)
        .h_flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(
                    div()
                        .size(px(5.5))
                        .rounded_full()
                        .bg(if is_live { p.dot_green } else { p.text_muted })
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_medium()
                        .text_color(p.text_secondary)
                        .child(format!("Live Beats ({still_count})")),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .h_full()
                        .overflow_x_scrollbar()
                        .id("rev-live-beats-strip")
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .children(app.live_agent_stills.iter().enumerate().map(|(idx, still)| {
                            let is_selected = app.selected_live_still_path.as_ref()
                                == Some(&still.path)
                                || (app.selected_live_still_path.is_none()
                                    && !app.user_locked_stage_frame
                                    && idx + 1 == still_count);
                            let img_click = Arc::clone(&still.image);
                            let img_render = Arc::clone(&still.image);
                            let path_click = still.path.clone();
                            let path_dbl = still.path.clone();
                            let gallery_dbl = gallery.clone();
                            let path_lb = still.path.clone();
                            let gallery_lb = gallery.clone();

                            div()
                                .id(SharedString::from(format!("rev-live-beat-{idx}")))
                                .w(px(68.0))
                                .h(px(38.0))
                                .flex_shrink_0()
                                .rounded(px(6.0))
                                .overflow_hidden()
                                .relative()
                                .cursor_pointer()
                                .bg(p.well)
                                .when(is_selected, |el| el.border_2().border_color(p.primary))
                                .when(!is_selected, |el| {
                                    el.border_1().border_color(p.hairline_strong)
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                        this.selected_live_still_path = Some(path_click.clone());
                                        this.user_locked_stage_frame = true;
                                        this.frame_image = Some(Arc::clone(&img_click));
                                        if ev.click_count >= 2 {
                                            this.open_image_lightbox(
                                                path_dbl.clone(),
                                                gallery_dbl.clone(),
                                            );
                                            window.focus(&this.focus_handle, cx);
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child(app.media_image(img_render).size_full().object_fit(ObjectFit::Cover))
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "rev-live-beat-expand-{idx}"
                                        )))
                                        .absolute()
                                        .top(px(2.0))
                                        .right(px(2.0))
                                        .size(px(15.0))
                                        .rounded(px(4.0))
                                        .bg(rgba(0x0909_0bcc))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgba(0x1f1f_23e6)))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_image_lightbox(
                                                path_lb.clone(),
                                                gallery_lb.clone(),
                                            );
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }))
                                        .child(icon_svg(
                                            "icons/maximize-2.svg",
                                            9.0,
                                            rgb(0xf4_f4f6).into(),
                                        )),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .px(px(3.5))
                                        .py(px(1.0))
                                        .bg(hsla(0.0, 0.0, 0.0, 0.72))
                                        .child(
                                            div()
                                                .text_size(px(8.5))
                                                .text_color(rgb(0xf4_f4f6))
                                                .truncate()
                                                .child(still.label.clone()),
                                        ),
                                )
                        })),
                ),
        )
}

pub fn render_review_tab(
    app: &StudioApp,
    window: &mut Window,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    // Keep secondary text legible on the light panel and active track fills.
    let p = if app.is_dark {
        p
    } else {
        Palette {
            text_muted: p.text_secondary,
            ..p
        }
    };
    set_active_timeline_project(app.selected_slug.as_ref().map(ProjectSlug::as_str));
    let ui = read_ui_state();
    let split = app.active_section == crate::state::NavSection::Conversation && app.split_studio_open;
    let duplicate_chat = split && !ui.transcript_panel && !app.media_bin_drawer_open
        && effective_inspector_tab(app) == InspectorTab::Chat;
    let show_inspector = app.inspector_open && !app.fullscreen_preview && !duplicate_chat;
    let mut available = f32::from(window.viewport_size().width) - app.visible_sidebar_width();
    if split {
        available -= super::conversation::split_chat_width(available);
    }
    if show_inspector {
        available -= app.inspector_width;
    }
    let active_run = app.active_run_for_selected_project();
    let overlays_for_frame: Vec<DrawnOverlay> = app
        .overlays
        .iter()
        .filter(|o| o.frame_ms.abs_diff(app.playhead_ms) <= 1000)
        .cloned()
        .collect();

    div()
        .size_full()
        .min_h_0()
        .h_flex()
        .bg(p.canvas)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .min_h_0()
                .v_flex()
                .when(crate::views::status_bar::on_stage(app).is_some(), |el| {
                    el.children(crate::views::shell::topbar::render_topbar(app, p, cx))
                })
                .when_some(
                    active_run.filter(|_| ui.show_live && !app.fullscreen_preview),
                    |el, run| el.child(render_live_agent_editing_bar(app, run, p, cx)),
                )
                .child(render_video_canvas(app, &ui, &overlays_for_frame, p, cx))
                .when(!app.fullscreen_preview, |el| {
                    el.when_some(
                        crate::views::production_strip::render_production_strip(app, p, cx),
                        ParentElement::child,
                    )
                })
                .when(
                    ui.show_live && !app.live_agent_stills.is_empty() && !app.fullscreen_preview,
                    |el| el.child(render_live_beat_filmstrip(app, p, cx)),
                )
                .when(ui.annotating, |el| el.child(render_tool_strip(app, p, cx)))
                .child(crate::views::timeline_view::render_transport_bar(
                    app,
                    app.effective_total_duration_ms(),
                    available,
                    p,
                    cx,
                ))
                .when(!app.fullscreen_preview, |el| {
                    el.child(render_filmstrip_timeline(app, window, p, cx))
                }),
        )
        .when(show_inspector, |el| {
            el.child(render_right_inspector(app, &ui, &overlays_for_frame, p, cx))
        })
}

fn picture_bounds(mut bounds: Bounds<Pixels>, aspect: f32, contain: bool) -> Bounds<Pixels> {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let width = if contain { w.min(h * aspect) } else { w.max(h * aspect) };
    let height = width / aspect;
    bounds.origin.x += px((w - width) / 2.);
    bounds.origin.y += px((h - height) / 2.);
    bounds.size = size(px(width), px(height));
    bounds
}

/// Computes the transformed image draw rectangle from its fitted `base_rect`
/// using the exact anchor and offset math as `vh-edl`'s `zoompan` / `scale+crop` / `scale+pad`.
fn transformed_image_bounds(
    base_rect: Bounds<Pixels>,
    transform: &EffectiveClipTransform,
) -> Bounds<Pixels> {
    if transform.is_identity() {
        return base_rect;
    }
    let s = transform.scale.clamp(0.25, 4.0);
    let x_off = transform.x_offset.clamp(-1.0, 1.0);
    let y_off = transform.y_offset.clamp(-1.0, 1.0);
    let bw = f32::from(base_rect.size.width);
    let bh = f32::from(base_rect.size.height);
    let bx = f32::from(base_rect.origin.x);
    let by = f32::from(base_rect.origin.y);
    let cw = bw * s;
    let ch = bh * s;
    let cx = bx + bw * (1.0 - s) * (0.5 + 0.5 * x_off);
    let cy = by + bh * (1.0 - s) * (0.5 + 0.5 * y_off);
    Bounds::new(point(px(cx), px(cy)), size(px(cw), px(ch)))
}

/// Renders an already-decoded stage `RenderImage` inside a clipped container with the clip's
/// effective zoom, pan, and opacity transform applied purely on the GPU (no layout shift, no
/// extra frame decode).
fn render_stage_frame(
    app: &StudioApp,
    frame: Arc<RenderImage>,
    transform: EffectiveClipTransform,
    fit_contain: bool,
) -> Div {
    app.track_image(&frame);
    let fit = if fit_contain {
        ObjectFit::Contain
    } else {
        ObjectFit::Cover
    };
    div().size_full().overflow_hidden().child(
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _cx| {
                if frame.frame_count() == 0
                    || bounds.size.width <= Pixels::ZERO
                    || bounds.size.height <= Pixels::ZERO
                {
                    return;
                }
                let base_rect = fit.get_bounds(bounds, frame.size(0));
                let clip_bounds = bounds.intersect(&base_rect);
                if clip_bounds.size.width <= Pixels::ZERO
                    || clip_bounds.size.height <= Pixels::ZERO
                {
                    return;
                }
                let img_bounds = transformed_image_bounds(base_rect, &transform);
                let opacity = transform.opacity.clamp(0.0, 1.0);
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: clip_bounds,
                    }),
                    |window| {
                        if transform.scale < 0.999 {
                            window.paint_quad(fill(clip_bounds, rgb(0x00_0000)));
                        }
                        let _ = window.paint_image(
                            clip_bounds,
                            img_bounds,
                            Corners::default(),
                            Arc::clone(&frame),
                            0,
                            false,
                        );
                        if opacity < 0.995 {
                            window.paint_quad(fill(
                                clip_bounds,
                                Hsla::from(rgb(0x00_0000)).opacity(1.0 - opacity),
                            ));
                        }
                    },
                );
            },
        )
        .size_full(),
    )
}

fn render_video_canvas(
    app: &StudioApp,
    ui: &TimelineUiState,
    frame_overlays: &[DrawnOverlay],
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let active_ann = app
        .annotations
        .iter()
        .enumerate()
        .find(|(_, a)| a.frame_ms.abs_diff(app.playhead_ms) <= 1000);
    let mut overlays_for_frame = frame_overlays.to_vec();
    if let (Some((sx, sy)), Some((cx_p, cy_p))) = (app.drag_start, app.drag_current)
        && app.active_tool != DrawTool::Select
    {
        overlays_for_frame.push(DrawnOverlay {
            tool: app.active_tool,
            frame_ms: app.playhead_ms,
            start_x: sx,
            start_y: sy,
            end_x: cx_p,
            end_y: cy_p,
            color: app.draw_color,
        });
    }
    let tl_for_stage = &app.timeline_history.current.timeline;
    let v1_visible = tl_for_stage.is_track_visible("V1");
    let v2_visible = tl_for_stage.is_track_visible("V2") && !app.check_fixes_mode;
    let t1_visible = tl_for_stage.is_track_visible("T1") && !app.check_fixes_mode;
    let active_tl_overlays: Vec<_> = if v2_visible {
        tl_for_stage
            .overlays
            .iter()
            .filter(|ov| {
                matches!(
                    ov.kind,
                    OverlayKind::TextTitle | OverlayKind::LowerThird
                ) && app.playhead_ms >= ov.start_ms
                    && app.playhead_ms <= ov.start_ms.saturating_add(ov.duration_ms)
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let active_image_overlays: Vec<(vh_timeline::OverlayClip, Arc<RenderImage>)> = if v2_visible {
        let proj_dir = app
            .selected_slug
            .as_ref()
            .map(|slug| app.vault.project_dir(slug));
        tl_for_stage
            .overlays
            .iter()
            .filter(|ov| {
                ov.kind == OverlayKind::Image
                    && app.playhead_ms >= ov.start_ms
                    && app.playhead_ms <= ov.start_ms.saturating_add(ov.duration_ms)
            })
            .filter_map(|ov| {
                let raw = Path::new(ov.source_or_text.trim());
                if raw.as_os_str().is_empty()
                    || raw
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    return None;
                }
                let resolved = if raw.is_absolute() {
                    raw.to_path_buf()
                } else {
                    proj_dir.as_ref()?.join(raw)
                };
                let thumb = app
                    .stage_overlay_thumbs
                    .get(&resolved)
                    .or_else(|| app.stage_overlay_thumbs.get(raw))
                    .or_else(|| app.chat_media_thumbs.get(&resolved))
                    .or_else(|| app.chat_media_thumbs.get(raw))?;
                Some((ov.clone(), Arc::clone(thumb)))
            })
            .collect()
    } else {
        Vec::new()
    };
    let active_stage_captions: Vec<String> = if t1_visible {
        tl_for_stage
            .captions
            .iter()
            .filter(|cap| {
                app.playhead_ms >= cap.start_ms
                    && app.playhead_ms <= cap.end_ms
                    && !cap.text.trim().is_empty()
            })
            .map(|cap| cap.text.trim().to_owned())
            .collect()
    } else {
        Vec::new()
    };
    let selected_clip = {
        let tl = &app.timeline_history.current.timeline;
        app.selected_timeline_clip_id
            .as_deref()
            .and_then(|id| tl.video_clips.iter().find(|c| c.clip_id == id))
            .cloned()
    };
    let bounds_cell = app.canvas_bounds.clone();
    let picture_cell = app.picture_bounds.clone();
    let safe_guide = app.aspect_guide;
    let safe_grid = ui.safe_grid_enabled;
    let fit_contain = ui.fit_contain;
    let is_dark = app.is_dark;
    let matte_bg: Hsla = if is_dark {
        rgb(0x08_080a).into()
    } else {
        p.well
    };
    let bezel_col: Hsla = if is_dark {
        rgba(0xff_ffff12).into()
    } else {
        p.hairline_strong
    };
    let hud_bg: Hsla = if is_dark {
        rgba(0x0c0c_0ed4).into()
    } else {
        p.surface_elevated.opacity(0.90)
    };
    let send_overlays = frame_overlays.to_vec();
    let (stage_frame_image, active_live_still_label): (Option<Arc<RenderImage>>, Option<String>) =
        if let Some(ref locked_path) = app.selected_live_still_path
            && let Some(still) = app
                .live_agent_stills
                .iter()
                .find(|s| &s.path == locked_path)
        {
            (Some(Arc::clone(&still.image)), Some(still.label.clone()))
        } else if let Some(ref frame) = app.frame_image {
            let matched_label = app
                .live_agent_stills
                .iter()
                .rev()
                .find(|s| Arc::ptr_eq(&s.image, frame))
                .map(|s| s.label.clone());
            (Some(Arc::clone(frame)), matched_label)
        } else if let Some(still) = app.live_agent_stills.last() {
            (Some(Arc::clone(&still.image)), Some(still.label.clone()))
        } else {
            (None, None)
        };

    let stage_transform = if app.selected_live_still_path.is_some() {
        EffectiveClipTransform::default()
    } else if let Some((active_idx, mut xf)) =
        tl_for_stage.effective_transform_at_ms(app.playhead_ms)
    {
        if let Some((live_x, live_y)) = ui.move_live_offset {
            let dragged_id = selected_clip
                .as_ref()
                .or_else(|| tl_for_stage.video_clips.first())
                .map(|c| c.clip_id.as_str());
            if dragged_id == Some(tl_for_stage.video_clips[active_idx].clip_id.as_str()) {
                xf.x_offset = live_x.clamp(-1.0, 1.0);
                xf.y_offset = live_y.clamp(-1.0, 1.0);
            }
        }
        xf
    } else {
        EffectiveClipTransform::default()
    };

    let aspect = stage_frame_image.as_ref().map_or_else(
        || tl_for_stage.width.max(1) as f32 / tl_for_stage.height.max(1) as f32,
        |frame| {
            let dims = frame.size(0);
            dims.width.0.max(1) as f32 / dims.height.0.max(1) as f32
        },
    );
    let missing = tl_for_stage.clip_index_at_ms(app.playhead_ms)
        .map(|i| &tl_for_stage.video_clips[i].asset_path)
        .filter(|path| app.missing_media.contains(*path)).cloned();
    let stage_canvas = div()
        .id("review-video-canvas")
        .debug_selector(|| "review-canvas".into())
        .when(ui.preview_size_mode == PreviewSizeMode::Big, |el| {
            el.size_full().min_h_0()
        })
        .when(ui.preview_size_mode == PreviewSizeMode::Small, |el| {
            el.w(px(560.0)).h(px(315.0)).max_w_full().max_h_full()
        })
        .when(ui.preview_size_mode == PreviewSizeMode::Bars, |el| {
            el.w_full().h_full().my(px(14.0)).mx(px(24.0))
        })
        .bg(matte_bg)
        .relative()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _w, cx| {
                let ui_now = read_ui_state();
                let bounds = this.picture_bounds.get();
                let width = f32::from(bounds.size.width).max(1.0);
                let height = f32::from(bounds.size.height).max(1.0);
                let nx = ((f32::from(ev.position.x) - f32::from(bounds.origin.x)) / width)
                    .clamp(0., 1.);
                let ny = ((f32::from(ev.position.y) - f32::from(bounds.origin.y)) / height)
                    .clamp(0., 1.);

                if ui_now.move_on_screen {
                    let tl = &this.timeline_history.current.timeline;
                    if let Some(clip) = this
                        .selected_timeline_clip_id
                        .as_deref()
                        .and_then(|id| tl.video_clips.iter().find(|c| c.clip_id == id))
                        .or_else(|| tl.video_clips.first())
                    {
                        let ox = clip.transform.x_offset;
                        let oy = clip.transform.y_offset;
                        update_ui_state(|st| {
                            st.move_drag_origin = Some((nx, ny, ox, oy));
                            st.move_live_offset = Some((ox, oy));
                        });
                        cx.notify();
                    }
                    return;
                }

                if this.active_tool == DrawTool::Select || !bounds.contains(&ev.position) {
                    return;
                }
                this.drag_start = Some((nx, ny));
                this.drag_current = Some((nx, ny));
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| {
            let ui_now = read_ui_state();
            if let Some((start_nx, start_ny, orig_x, orig_y)) = ui_now.move_drag_origin {
                if ev.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let bounds = this.picture_bounds.get();
                let width = f32::from(bounds.size.width).max(1.0);
                let height = f32::from(bounds.size.height).max(1.0);
                let nx = ((f32::from(ev.position.x) - f32::from(bounds.origin.x)) / width)
                    .clamp(0., 1.);
                let ny = ((f32::from(ev.position.y) - f32::from(bounds.origin.y)) / height)
                    .clamp(0., 1.);
                let next_x = clamp_transform_offset(orig_x + (nx - start_nx));
                let next_y = clamp_transform_offset(orig_y + (ny - start_ny));
                update_ui_state(|st| st.move_live_offset = Some((next_x, next_y)));
                cx.notify();
                return;
            }
            if this.drag_start.is_none() {
                return;
            }
            let bounds = this.picture_bounds.get();
            let width = f32::from(bounds.size.width).max(1.0);
            let height = f32::from(bounds.size.height).max(1.0);
            let nx = ((f32::from(ev.position.x) - f32::from(bounds.origin.x)) / width)
                .clamp(0., 1.);
            let ny = ((f32::from(ev.position.y) - f32::from(bounds.origin.y)) / height)
                .clamp(0., 1.);
            this.drag_current = Some((nx, ny));
            cx.notify();
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseUpEvent, _w, cx| {
                let ui_now = read_ui_state();
                if let Some((start_nx, start_ny, orig_x, orig_y)) = ui_now.move_drag_origin {
                    update_ui_state(|st| {
                        st.move_drag_origin = None;
                        st.move_live_offset = None;
                    });
                    let bounds = this.picture_bounds.get();
                    let width = f32::from(bounds.size.width).max(1.0);
                    let height = f32::from(bounds.size.height).max(1.0);
                    let nx = ((f32::from(ev.position.x) - f32::from(bounds.origin.x)) / width)
                        .clamp(0., 1.);
                    let ny = ((f32::from(ev.position.y) - f32::from(bounds.origin.y)) / height)
                        .clamp(0., 1.);
                    let next_x = clamp_transform_offset(orig_x + (nx - start_nx));
                    let next_y = clamp_transform_offset(orig_y + (ny - start_ny));
                    let tl = &this.timeline_history.current.timeline;
                    if let Some(clip) = this
                        .selected_timeline_clip_id
                        .as_deref()
                        .and_then(|id| tl.video_clips.iter().find(|c| c.clip_id == id))
                        .or_else(|| tl.video_clips.first())
                        .cloned()
                    {
                        let next_xf = ClipTransform {
                            x_offset: next_x,
                            y_offset: next_y,
                            ..clip.transform
                        };
                        apply_clip_transform_op(
                            this,
                            &clip.clip_id,
                            next_xf,
                            &format!(
                                "Moved '{}' ({next_x:+.2}, {next_y:+.2})",
                                clip.label
                            ),
                        );
                    }
                    cx.notify();
                    return;
                }

                let Some((sx, sy)) = this.drag_start.take() else {
                    return;
                };
                this.drag_current = None;
                let bounds = this.picture_bounds.get();
                let width = f32::from(bounds.size.width).max(1.0);
                let height = f32::from(bounds.size.height).max(1.0);
                let ex = ((f32::from(ev.position.x) - f32::from(bounds.origin.x)) / width)
                    .clamp(0., 1.);
                let ey = ((f32::from(ev.position.y) - f32::from(bounds.origin.y)) / height)
                    .clamp(0., 1.);
                let dist = (ex - sx).hypot(ey - sy);
                if dist >= 0.015 || this.active_tool == DrawTool::Pin {
                    this.push_vector_overlay(sx, sy, ex, ey);
                }
                cx.notify();
            }),
        )
        .when(app.check_fixes_mode, |el| {
            el.child(
                div()
                    .size_full()
                    .h_flex()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .relative()
                            .bg(p.well)
                            .when_some(app.prev_frame_image.clone(), |e, prev| {
                                e.child(render_stage_frame(app, prev, stage_transform, fit_contain))
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(10.0))
                                    .left(px(10.0))
                                    .child(quiet_dot_badge("Before", p.dot_amber, p)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .relative()
                            .bg(p.well)
                            .when_some(stage_frame_image.clone(), |e, cur| {
                                e.child(render_stage_frame(app, cur, stage_transform, fit_contain))
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(10.0))
                                    .left(px(10.0))
                                    .child(quiet_dot_badge("After", p.dot_green, p)),
                            ),
                    ),
            )
        })
        .when_some(missing.clone(), |el, path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            el.child(div().v_flex().items_center().max_w_full().gap(px(8.))
                .p(px(16.)).bg(p.surface).rounded(px(8.))
                .text_color(p.warning_text).child("Media file missing")
                .child(div().max_w_full().truncate().text_color(p.text).child(name))
                .child(borderless_trigger("locate-media", false, p)
                    .child("Choose file")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |app, _, _, cx| app.locate_media(path.clone(), cx)))))
        })
        .when(!app.check_fixes_mode && missing.is_none(), |el| {
            el.when(!v1_visible, |e| {
                e.child(
                    div()
                        .v_flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(icon_svg("icons/eye.svg", 22.0, p.text_muted.opacity(0.45)))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.text_muted)
                                .child("Track V1 hidden"),
                        ),
                )
            })
            .when(v1_visible, |e| {
                e.when_some(stage_frame_image.clone(), |inner, frame| {
                    inner.child(render_stage_frame(app, frame, stage_transform, fit_contain))
                })
                .when(stage_frame_image.is_none(), |inner| {
                    inner.child(
                        div()
                            .v_flex()
                            .items_center()
                        .gap(px(8.0))
                        .child(icon_svg("icons/film.svg", 24.0, p.text_muted))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_medium()
                                .text_color(p.text)
                                .child("No video frame loaded"),
                        )
                        .child(
                            borderless_trigger("stage-import", true, p)
                                .debug_selector(|| "stage-import".into())
                                .child("Import footage")
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.trigger_import();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.text_muted)
                                .child("Or drop media into the timeline."),
                        ),
                    )
                })
            })
        })
        // Vector overlay + Contained 16:9 Bezel + Aspect-ratio safe-zone guides + 10%/5% Safe Grid
        .child(
            canvas(
                move |bounds, _window, _cx| {
                    bounds_cell.set(bounds);
                    picture_cell.set(picture_bounds(bounds, aspect, fit_contain));
                },
                move |bounds, (), window, _cx| {
                    let bounds = picture_bounds(bounds, aspect, fit_contain);
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    let bx = f32::from(bounds.origin.x);
                    let by = f32::from(bounds.origin.y);

                    // 10% action-safe + 5% title-safe + center crosshair hairline overlay
                    if safe_grid && w > 20.0 && h > 20.0 {
                        let draw_rect = |inset_x: f32, inset_y: f32, alpha: f32, win: &mut Window| {
                            let mut path = PathBuilder::stroke(px(1.0));
                            path.move_to(point(px(bx + inset_x), px(by + inset_y)));
                            path.line_to(point(px(bx + w - inset_x), px(by + inset_y)));
                            path.line_to(point(px(bx + w - inset_x), px(by + h - inset_y)));
                            path.line_to(point(px(bx + inset_x), px(by + h - inset_y)));
                            path.line_to(point(px(bx + inset_x), px(by + inset_y)));
                            if let Ok(built) = path.build() {
                                win.paint_path(built, Hsla::from(rgb(0xf4_f4f6)).opacity(alpha));
                            }
                        };
                        // 5% outer title-safe / margin guide and 10% inner action-safe guide
                        draw_rect(w * 0.05, h * 0.05, 0.28, window);
                        draw_rect(w * 0.10, h * 0.10, 0.45, window);

                        // Subtle center crosshair
                        let mut cross = PathBuilder::stroke(px(1.0));
                        cross.move_to(point(px(bx + w * 0.5 - 10.0), px(by + h * 0.5)));
                        cross.line_to(point(px(bx + w * 0.5 + 10.0), px(by + h * 0.5)));
                        cross.move_to(point(px(bx + w * 0.5), px(by + h * 0.5 - 10.0)));
                        cross.line_to(point(px(bx + w * 0.5), px(by + h * 0.5 + 10.0)));
                        if let Ok(built) = cross.build() {
                            window.paint_path(built, Hsla::from(rgb(0xf4_f4f6)).opacity(0.32));
                        }
                    }

                    // Optional aspect-ratio safe-zone crop overlay (9:16 Shorts / 1:1 / 16:9)
                    if safe_guide != AspectRatioGuide::Off {
                        let (gw, gh) = match safe_guide {
                            AspectRatioGuide::Ratio16x9 => (w * 0.90, h * 0.90),
                            AspectRatioGuide::Ratio9x16 => {
                                ((h * 9.0 / 16.0).min(w * 0.96), h * 0.96)
                            }
                            AspectRatioGuide::Ratio1x1 => {
                                let side = h.min(w) * 0.92;
                                (side, side)
                            }
                            AspectRatioGuide::Off => (0.0, 0.0),
                        };
                        let ox = bx + (w - gw) * 0.5;
                        let oy = by + (h - gh) * 0.5;
                        let mut guide_path = PathBuilder::stroke(px(1.5));
                        guide_path.move_to(point(px(ox), px(oy)));
                        guide_path.line_to(point(px(ox + gw), px(oy)));
                        guide_path.line_to(point(px(ox + gw), px(oy + gh)));
                        guide_path.line_to(point(px(ox), px(oy + gh)));
                        guide_path.line_to(point(px(ox), px(oy)));
                        if let Ok(built) = guide_path.build() {
                            window.paint_path(built, Hsla::from(rgb(0xf5_b82e)).opacity(0.65));
                        }
                    }

                    for ov in &overlays_for_frame {
                        let x0 = bounds.origin.x + bounds.size.width * ov.start_x;
                        let y0 = bounds.origin.y + bounds.size.height * ov.start_y;
                        let x1 = bounds.origin.x + bounds.size.width * ov.end_x;
                        let y1 = bounds.origin.y + bounds.size.height * ov.end_y;
                        let mut path = PathBuilder::stroke(px(2.5));
                        match ov.tool {
                            DrawTool::Rect => {
                                path.move_to(point(x0, y0));
                                path.line_to(point(x1, y0));
                                path.line_to(point(x1, y1));
                                path.line_to(point(x0, y1));
                                path.line_to(point(x0, y0));
                            }
                            DrawTool::Circle | DrawTool::Pin => {
                                let radius = if ov.tool == DrawTool::Pin {
                                    10.0_f32
                                } else {
                                    (f32::from(x1) - f32::from(x0))
                                        .hypot(f32::from(y1) - f32::from(y0))
                                        .max(12.0)
                                };
                                let center_x = f32::from(x0);
                                let center_y = f32::from(y0);
                                let steps = 28_u32;
                                for i in 0..=steps {
                                    let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
                                    let pt = point(
                                        px(center_x + radius * ang.cos()),
                                        px(center_y + radius * ang.sin()),
                                    );
                                    if i == 0 {
                                        path.move_to(pt);
                                    } else {
                                        path.line_to(pt);
                                    }
                                }
                            }
                            DrawTool::Arrow => {
                                path.move_to(point(x0, y0));
                                path.line_to(point(x1, y1));
                                let dx = f32::from(x1) - f32::from(x0);
                                let dy = f32::from(y1) - f32::from(y0);
                                if dx.hypot(dy) > 8.0 {
                                    let ang = dy.atan2(dx);
                                    let head = 13.0_f32;
                                    let spread = 0.45_f32;
                                    path.move_to(point(
                                        px(f32::from(x1) - head * (ang - spread).cos()),
                                        px(f32::from(y1) - head * (ang - spread).sin()),
                                    ));
                                    path.line_to(point(x1, y1));
                                    path.line_to(point(
                                        px(f32::from(x1) - head * (ang + spread).cos()),
                                        px(f32::from(y1) - head * (ang + spread).sin()),
                                    ));
                                }
                            }
                            DrawTool::Select => {
                                path.move_to(point(x0, y0));
                                path.line_to(point(x1, y1));
                            }
                        }
                        if let Ok(built) = path.build() {
                            window.paint_path(built, rgb(ov.color));
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        // Interactive Move-on-Screen transform handles when enabled on selected clip
        .when(ui.move_on_screen, |el| {
            let (live_x, live_y) = ui.move_live_offset.unwrap_or_else(|| {
                selected_clip
                    .as_ref()
                    .map_or((0.0, 0.0), |c| (c.transform.x_offset, c.transform.y_offset))
            });
            let scale_val = selected_clip
                .as_ref()
                .map_or(1.0, |c| c.transform.scale);
            let box_size_frac = (0.76 * scale_val).clamp(0.32, 0.92);
            let left_frac = transform_position(box_size_frac, live_x);
            let top_frac = transform_position(box_size_frac, live_y);
            let cid_scale_up = selected_clip.as_ref().map(|c| c.clip_id.clone());
            let cid_scale_dn = selected_clip.as_ref().map(|c| c.clip_id.clone());
            let cid_reset = selected_clip.as_ref().map(|c| c.clip_id.clone());

            el.child(
                div()
                    .absolute()
                    .left(relative(left_frac))
                    .top(relative(top_frac))
                    .w(relative(box_size_frac))
                    .h(relative(box_size_frac))
                    .border_1()
                    .border_color(p.dot_blue.opacity(0.85))
                    .rounded(px(4.0))
                    // 4 subtle corner resize handles
                    .child(
                        div()
                            .id("mv-handle-nw")
                            .absolute()
                            .top(px(-5.0))
                            .left(px(-5.0))
                            .size(px(10.0))
                            .rounded_full()
                            .bg(p.primary)
                            .border_1()
                            .border_color(p.dot_blue)
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                cx.stop_propagation();
                                if let Some(ref cid) = cid_scale_up {
                                    this.timeline_set_scale(cid, scale_val + 0.08);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .id("mv-handle-ne")
                            .absolute()
                            .top(px(-5.0))
                            .right(px(-5.0))
                            .size(px(10.0))
                            .rounded_full()
                            .bg(p.primary)
                            .border_1()
                            .border_color(p.dot_blue)
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                cx.stop_propagation();
                                if let Some(ref cid) = cid_scale_dn {
                                    this.timeline_set_scale(cid, (scale_val - 0.08).max(0.5));
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(-5.0))
                            .left(px(-5.0))
                            .size(px(10.0))
                            .rounded_full()
                            .bg(p.primary)
                            .border_1()
                            .border_color(p.dot_blue),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(-5.0))
                            .right(px(-5.0))
                            .size(px(10.0))
                            .rounded_full()
                            .bg(p.primary)
                            .border_1()
                            .border_color(p.dot_blue),
                    )
                    // Transform readout pill
                    .child(
                        div()
                            .absolute()
                            .top(px(8.0))
                            .left(px(8.0))
                            .h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(8.0))
                            .py(px(3.5))
                            .rounded(px(7.0))
                            .bg(rgba(0x0909_0bd9))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xf4_f4f5))
                                    .child(format!(
                                        "Drag to move · X {live_x:+.2} Y {live_y:+.2} · {scale_val:.2}x"
                                    )),
                            )
                            .when_some(cid_reset, |e, cid| {
                                e.child(
                                    div()
                                        .id("mv-handle-reset")
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(5.0))
                                        .bg(p.surface_active)
                                        .text_size(px(10.0))
                                        .text_color(p.text)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            cx.stop_propagation();
                                            this.timeline_reset_transform_and_audio(&cid);
                                            cx.notify();
                                        }))
                                        .child("Reset"),
                                )
                            }),
                    ),
            )
        })
        // Live V2 Image overlays cached off-thread (top-left `(W*x_norm, H*y_norm)` matching `vh-edl`)
        .children(active_image_overlays.into_iter().map(|(ov, thumb)| {
            let bounds = app.canvas_bounds.get();
            let cw = f32::from(bounds.size.width).max(320.0);
            let ch = f32::from(bounds.size.height).max(180.0);
            let tl = &app.timeline_history.current.timeline;
            let ar = (tl.width.max(1) as f32) / (tl.height.max(1) as f32);
            let vid_w = cw.min(ch * ar);
            let vid_h = vid_w / ar;
            let pad_x = ((cw - vid_w) * 0.5).max(0.0);
            let pad_y = ((ch - vid_h) * 0.5).max(0.0);
            let box_w = overlay_length(vid_w, ov.scale, 36.0);
            let box_h = overlay_length(vid_h, ov.scale, 28.0);
            let left_px = (pad_x + vid_w * ov.x_norm.clamp(0.0, 1.0))
                .max(pad_x).min(pad_x + vid_w - box_w);
            let top_px = (pad_y + vid_h * ov.y_norm.clamp(0.0, 1.0))
                .max(pad_y).min(pad_y + vid_h - box_h);
            div()
                .absolute()
                .left(px(left_px))
                .top(px(top_px))
                .w(px(box_w))
                .h(px(box_h))
                .opacity(ov.opacity.clamp(0.05, 1.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .child(app.media_image(thumb).size_full().object_fit(ObjectFit::Contain))
        }))
        // Live V2 TextTitle / LowerThird preview overlays strictly inside the contained 16:9 video frame
        .children(active_tl_overlays.into_iter().map(|ov| {
            let is_title = ov.kind == OverlayKind::TextTitle;
            let clean_text = ov.source_or_text.replace(" | ", " · ");
            let bounds = app.canvas_bounds.get();
            let cw = f32::from(bounds.size.width).max(320.0);
            let ch = f32::from(bounds.size.height).max(180.0);
            let tl = &app.timeline_history.current.timeline;
            let ar = (tl.width.max(1) as f32) / (tl.height.max(1) as f32);
            let vid_w = cw.min(ch * ar);
            let vid_h = vid_w / ar;
            let pad_x = ((cw - vid_w) * 0.5).max(0.0);
            let pad_y = ((ch - vid_h) * 0.5).max(0.0);
            let safe_left = pad_x + (vid_w * 0.055).max(18.0);
            let safe_bottom = pad_y + (vid_h * 0.11).max(36.0);
            let safe_top = pad_y + (vid_h * 0.11).max(28.0);

            let mut badge = div()
                .absolute()
                .px(px(if is_title { 16.0 } else { 12.0 }))
                .py(px(if is_title { 8.0 } else { 6.0 }))
                .rounded(px(8.0))
                .bg(hsla(0.0, 0.0, 0.05, 0.84))
                .h_flex()
                .items_center()
                .gap(px(8.0));
            if is_title {
                let left_px = pad_x + vid_w * ov.x_norm.clamp(0.06, 0.62);
                let top_px = (pad_y + vid_h * ov.y_norm.clamp(0.10, 0.68)).max(safe_top);
                badge = badge.left(px(left_px)).top(px(top_px));
            } else {
                badge = badge.bottom(px(safe_bottom)).left(px(safe_left));
            }
            badge
                .child(
                    div()
                        .w(px(2.5))
                        .h(px(if is_title { 18.0 } else { 14.0 }))
                        .rounded_full()
                        .bg(p.dot_amber),
                )
                .child(
                    div()
                        .text_size(px(if is_title { 16.0 } else { 12.5 }))
                        .font_medium()
                        .text_color(rgb(0xf4_f4f6))
                        .child(clean_text),
                )
        }))
        // Live T1 CaptionClip preview strictly inside the contained video frame
        .when(!active_stage_captions.is_empty(), |el| {
            let caption_line = active_stage_captions.join("\n");
            let bounds = app.canvas_bounds.get();
            let cw = f32::from(bounds.size.width).max(320.0);
            let ch = f32::from(bounds.size.height).max(180.0);
            let tl = &app.timeline_history.current.timeline;
            let ar = (tl.width.max(1) as f32) / (tl.height.max(1) as f32);
            let vid_w = cw.min(ch * ar);
            let vid_h = vid_w / ar;
            let pad_x = ((cw - vid_w) * 0.5).max(0.0);
            let pad_y = ((ch - vid_h) * 0.5).max(0.0);
            let safe_bottom = pad_y + (vid_h * 0.08).max(24.0);
            let max_cap_w = (vid_w * 0.84).max(180.0);

            el.child(
                div()
                    .absolute()
                    .left(px(pad_x))
                    .right(px(pad_x))
                    .bottom(px(safe_bottom))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(max_cap_w))
                            .px(px(14.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .bg(hsla(0.0, 0.0, 0.04, 0.84))
                            .text_size(px(14.0))
                            .font_semibold()
                            .text_color(rgb(0xff_ffff))
                            .child(caption_line),
                    ),
            )
        })
        // Active frame callout badge
        .when_some(active_ann, |el, (idx, ann)| {
            let left_frac = ann.x_norm.clamp(0.05, 0.72);
            let top_frac = ann.y_norm.clamp(0.06, 0.84);
            el.child(
                div()
                    .absolute()
                    .top(relative(top_frac))
                    .left(relative(left_frac))
                    .h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .size(px(10.0))
                            .rounded_full()
                            .bg(p.dot_amber)
                            .border_2()
                            .border_color(p.text),
                    )
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(p.surface_elevated)
                            .border_1()
                            .border_color(p.hairline_strong)
                            .text_size(px(12.0))
                            .text_color(p.text)
                            .child(format!("#{} {}", idx + 1, ann.note)),
                    ),
            )
        })
        // Floating Draw-on-Frame quick action pill when boxes/arrows/circles/pins exist on current frame
        .when(!send_overlays.is_empty(), |el| {
            let count = send_overlays.len();
            el.child(
                div()
                    .id("rev-send-region-pill")
                    .absolute()
                    .top(px(10.0))
                    .right(px(10.0))
                    .h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(5.5))
                    .rounded_full()
                    .bg(p.surface_elevated)
                    .border_1()
                    .border_color(p.hairline_strong)
                    .shadow_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.surface_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        send_regions_to_docked_chat(this, &send_overlays, window, cx);
                    }))
                    .child(icon_svg("icons/sparkles.svg", 12.0, p.dot_amber))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.text)
                            .child(if count == 1 {
                                "Send region to Chat".to_owned()
                            } else {
                                format!("Send {count} regions to Chat")
                            }),
                    ),
            )
        })
        // Bottom-left live still indicator pill and/or active job badge
        .when(
            (!app.check_fixes_mode && active_live_still_label.is_some())
                || app.jobs.active_job.is_some(),
            |el| {
                let job_lbl = app.jobs.active_job.clone();
                el.child(
                    div()
                        .absolute()
                        .bottom(px(10.0))
                        .left(px(10.0))
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .when_some(
                            active_live_still_label.filter(|_| !app.check_fixes_mode),
                            |row, still_label| {
                                row.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .px(px(8.0))
                                        .py(px(3.5))
                                        .rounded(px(6.0))
                                        .bg(hud_bg)
                                        .border_1()
                                        .border_color(bezel_col)
                                        .child(
                                            div()
                                                .size(px(5.0))
                                                .rounded_full()
                                                .bg(p.dot_green)
                                                .flex_shrink_0(),
                                        )
                                        .child(
                                            div()
                                                .max_w(px(220.0))
                                                .truncate()
                                                .text_size(px(10.5))
                                                .text_color(p.text_secondary)
                                                .child(format!(
                                                    "Live still \u{00b7} {still_label}"
                                                )),
                                        ),
                                )
                            },
                        )
                        .when_some(job_lbl, |row, job_label| {
                            row.child(quiet_dot_badge(job_label, p.dot_blue, p))
                        }),
                )
            },
        );

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(matte_bg)
        .when(!app.fullscreen_preview, |el| el.p(px(if app.studio_narrow {8.} else {12.})))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(stage_canvas)
}

fn render_tool_strip(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    let mut tools = div()
        .debug_selector(|| "annotate-strip".into())
        .w_full()
        .min_w_0()
        .min_h(px(36.))
        .px(px(2.))
        .py(px(3.))
        .h_flex()
        .flex_wrap()
        .items_center()
        .flex_shrink_0()
        .gap(px(1.5));
    for tool in DrawTool::PRIMARY {
        let active = app.active_tool == tool;
        tools = tools.child(
            borderless_trigger(SharedString::from(format!("rev-tool-{tool:?}")), active, p)
                .debug_selector(move || format!("rev-tool-{tool:?}"))
                .focusable().tab_stop(true)
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(5.5))
                .py(px(3.5))
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.active_tool = tool;
                    if tool == DrawTool::Select {
                        update_ui_state(|st| st.annotating = false);
                    } else {
                        this.show_inspector(InspectorTab::Chat);
                        update_ui_state(|st| {
                            st.move_on_screen = false;
                            st.move_drag_origin = None;
                            st.move_live_offset = None;
                        });
                    }
                    cx.notify();
                }))
                .child(div().text_size(px(14.0)).child(tool.label())),
        );
    }

    tools
        .child(
            div()
                .id("rev-color-dot").focusable().tab_stop(true)
                .debug_selector(|| "rev-color-dot".into())
                .flex_shrink_0()
                .size(px(14.0))
                .mx(px(3.0))
                .rounded_full()
                .bg(rgb(app.draw_color))
                .border_2()
                .border_color(p.text.opacity(0.75))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _w, cx| {
                    this.draw_color = match this.draw_color {
                        0xe0_a458 => 0xf2_f2f5,
                        0xf2_f2f5 => 0xf8_7171,
                        0xf8_7171 => 0x34_d399,
                        _ => 0xe0_a458,
                    };
                    cx.notify();
                })),
        )
}

type TranscriptAction = (&'static str, fn(&mut StudioApp));

fn transcript_actions(has_words: bool) -> Vec<TranscriptAction> {
    let mut rows: Vec<TranscriptAction> = vec![
        (
            "Check words here",
            StudioApp::trigger_whisper_recheck_at_playhead,
        ),
        ("Burn captions", StudioApp::trigger_burn_in_captions),
        ("Find vertical clips", StudioApp::trigger_mine_shorts),
    ];
    if has_words {
        rows.push(("Transcribe again", StudioApp::trigger_parakeet));
    }
    rows
}

fn selected_word(
    selection: Option<(usize, u64)>,
    words: &[vh_transcript::WordStamp],
    ms: u64,
) -> bool {
    selection.is_some_and(|(i, start)| {
        words.get(i).is_some_and(|w| {
            start == (w.start_sec * 1000.).round() as u64
                && (start..(w.end_sec * 1000.).round() as u64).contains(&ms)
        })
    })
}

#[core::prelude::v1::test]
fn transcript_actions_follow_words_and_selection() {
    let labels = |loaded| {
        transcript_actions(loaded)
            .into_iter()
            .map(|a| a.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(false),
        ["Check words here", "Burn captions", "Find vertical clips"]
    );
    assert_eq!(labels(true).last(), Some(&"Transcribe again"));
    let words = [vh_transcript::WordStamp {
        word: "Here".into(),
        start_sec: 0.2,
        end_sec: 0.5,
        confidence: None,
        flagged_mishear: None,
    }];
    assert!(!selected_word(None, &words, 200));
    assert!(selected_word(Some((0, 200)), &words, 200));
    assert!(!selected_word(Some((0, 200)), &words, 500));
    assert!(!selected_word(Some((0, 200)), &[], 200));
}

#[cfg(test)]
thread_local! {
    pub(crate) static TRANSCRIPT_PANEL: std::cell::RefCell<Vec<Bounds<Pixels>>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static TRANSCRIPT_HEADER: std::cell::RefCell<Vec<Bounds<Pixels>>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static TRANSCRIPT_ITEMS: std::cell::RefCell<Vec<Bounds<Pixels>>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn transcript_panel(
    app: &StudioApp,
    ui: &TimelineUiState,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    use super::metrics::{CONTROL_H, GAP, ICON, TEXT_BODY};
    use gpui_kit::component::button::{Button, ButtonVariants as _};
    use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
    let (words, gaps) = app.edited_transcript();
    let loaded = !words.is_empty();
    let weak = cx.entity().downgrade();
    let menu = Button::new("chat-tr-more")
        .ghost()
        .size(px(CONTROL_H))
        .icon(icon_svg("icons/ellipsis.svg", ICON, p.text))
        .accessibility_label("Transcript actions")
        .tooltip("Transcript actions")
        .dropdown_menu(move |mut menu, _, _| {
            for (label, run) in transcript_actions(loaded) {
                let target = weak.clone();
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    let _ = target.update(cx, |app, cx| {
                        run(app);
                        cx.notify();
                    });
                }));
            }
            menu
        });
    let expanded = ui.transcript_expanded;
    let button = |id: &'static str| {
        borderless_trigger(id, false, p)
            .h(px(CONTROL_H))
            .text_size(px(TEXT_BODY))
    };
    let word_selected = expanded && selected_word(ui.transcript_selection, &words, app.playhead_ms);
    // A pause shares the preceding word's index but starts at its end.
    let selected_gap = ui.transcript_selection.and_then(|(i, start)| {
        let gap = *gaps.get(&i)?;
        (expanded && gap.start_ms == start && (start..gap.end_ms).contains(&app.playhead_ms))
            .then_some((i, gap))
    });
    let editing = word_selected || selected_gap.is_some();
    let title = div()
        .truncate()
        .text_color(p.text)
        .font_medium()
        .child("Transcript");
    let heading = if loaded {
        button("chat-tr-toggle")
            .flex_1()
            .min_w_0()
            .px(px(2.))
            .child(icon_svg(
                if expanded {
                    "icons/chevron-down.svg"
                } else {
                    "icons/chevron-right.svg"
                },
                12.,
                p.text_secondary,
            ))
            .child(title)
            .on_click(cx.listener(|_, _, _, cx| {
                update_ui_state(|ui| ui.transcript_expanded = !ui.transcript_expanded);
                cx.notify();
            }))
            .into_any_element()
    } else {
        title.flex_1().into_any_element()
    };
    let header =
        div()
            .h_flex()
            .items_center()
            .gap(px(4.))
            .flex_shrink_0()
            .child(heading)
            .when(loaded && !editing, |el| {
                let noun = if words.len() == 1 { "word" } else { "words" };
                el.child(
                    div()
                        .text_size(px(super::metrics::TEXT_META))
                        .text_color(p.text_secondary)
                        .child(format!("{} {noun}", words.len())),
                )
            })
            .when(editing, |el| {
                el.child(button("chat-tr-cut").child("Cut").on_click(cx.listener(
                    move |app, _, _, cx| {
                        if let Some((i, gap)) = selected_gap {
                            app.cut_transcript_gap(i, gap);
                        } else {
                            app.trigger_cut_at_playhead();
                        }
                        update_ui_state(|ui| ui.transcript_selection = None);
                        cx.notify();
                    },
                )))
            })
            .when(word_selected, |el| {
                el.child(button("chat-tr-fix").child("Fix").on_click(cx.listener(
                    |app, _, _, cx| {
                        app.apply_caption_fixes_and_export();
                        cx.notify();
                    },
                )))
            })
            .child(menu);
    #[cfg(test)]
    let header = header.on_children_prepainted(|bounds, _, _| TRANSCRIPT_HEADER.set(bounds));
    let panel = div()
        .flex_1()
        .min_h_0()
        .v_flex()
        .gap(px(GAP))
        .text_size(px(TEXT_BODY))
        .child(header);
    #[cfg(test)]
    let panel = panel.on_children_prepainted(|bounds, _, _| TRANSCRIPT_PANEL.set(bounds));
    if !loaded {
        return panel.child(
            super::primitives::primary_button("chat-tr-parakeet", p)
                .h(px(CONTROL_H))
                .text_size(px(TEXT_BODY))
                .justify_center()
                .child("Transcribe")
                .on_click(cx.listener(|app, _, _, cx| {
                    update_ui_state(|ui| ui.transcript_expanded = true);
                    app.trigger_parakeet();
                    cx.notify();
                })),
        );
    }
    panel.when(expanded, |panel| {
        let items = div().h_flex().flex_wrap().gap(px(2.));
        #[cfg(test)]
        let items = items.on_children_prepainted(|bounds, _, _| TRANSCRIPT_ITEMS.set(bounds));
        panel.child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .id("chat-tr-words-scroll")
                .child(items.children(
                    words.iter().enumerate().flat_map(|(i, w)| {
                        let start = (w.start_sec * 1000.).round() as u64;
                        let current =
                            (start..(w.end_sec * 1000.).round() as u64).contains(&app.playhead_ms);
                        let low = w.confidence.is_some_and(|c| c < 0.70);
                        let flagged = w.flagged_mishear.is_some();
                        let word = div()
                            .id(("ctr-w", i))
                            .px(px(3.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .text_size(px(TEXT_BODY))
                            .text_color(if current { p.primary_fg } else { p.text })
                            .bg(if current {
                                p.primary
                            } else if low {
                                p.dot_rose.opacity(0.18)
                            } else if flagged {
                                p.dot_amber.opacity(0.18)
                            } else {
                                transparent_black()
                            })
                            .when(low || flagged, Styled::underline)
                            .when(!current, |el| el.hover(move |s| s.bg(p.surface_hover)))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                update_ui_state(|ui| ui.transcript_selection = Some((i, start)));
                                app.seek_to(start);
                                cx.notify();
                            }))
                            .child(w.word.clone());
                        let mark = gaps.get(&i).map(|gap| {
                            let start = gap.start_ms;
                            let selected = selected_gap.is_some_and(|(index, _)| index == i);
                            div()
                                .id(("ctr-gap", i))
                                .px(px(4.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .text_size(px(TEXT_BODY))
                                .text_color(if selected {
                                    p.primary_fg
                                } else {
                                    p.text_secondary
                                })
                                .when(selected, |el| el.bg(p.primary))
                                .when(!selected, |el| el.hover(move |s| s.bg(p.surface_hover)))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    update_ui_state(|ui| {
                                        ui.transcript_selection = Some((i, start));
                                    });
                                    app.seek_to(start);
                                    cx.notify();
                                }))
                                .child("…")
                        });
                        std::iter::once(word).chain(mark)
                    }),
                )),
        )
    })
}

fn render_chat_inspector_body(
    app: &StudioApp,
    ui: &TimelineUiState,
    frame_overlays: &[DrawnOverlay],
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let send_overlays = frame_overlays.to_vec();

    div()
        .debug_selector(|| "right-chat".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .v_flex()
        .gap(px(6.0))
        // Draw-on-Frame visual region chip when overlays are present on current frame
        .when(!send_overlays.is_empty(), |el| {
            let count = send_overlays.len();
            let tc = format_ms(app.playhead_ms);
            el.child(
                div()
                    .flex_shrink_0()
                    .px(px(9.0))
                    .py(px(6.0))
                    .rounded(px(9.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.hairline)
                    .v_flex()
                    .items_start()
                    .gap(px(6.0))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .w_full()
                            .min_w_0()
                            .child(div().size(px(6.0)).rounded_full().bg(p.dot_amber).flex_shrink_0())
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(p.text_secondary)
                                    .truncate()
                                    .child(format!(
                                        "{count} drawn region{} @ {tc}",
                                        if count == 1 { "" } else { "s" }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .flex_shrink_0()
                            .gap(px(3.0))
                            .child(
                                borderless_trigger("chat-region-undo", false, p)
                                    .px(px(5.0))
                                    .py(px(2.5))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.undo_overlay();
                                        cx.notify();
                                    }))
                                    .child(div().text_size(px(10.5)).child("Undo")),
                            )
                            .child(
                                subtle_button("chat-region-send", p)
                                    .px(px(7.0))
                                    .py(px(2.5))
                                    .text_size(px(10.5))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        send_regions_to_docked_chat(
                                            this,
                                            &send_overlays,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("Send to Chat"),
                            ),
                    ),
            )
        })
        .when(ui.transcript_panel, |el| el.child(transcript_panel(app, ui, p, cx)))
        // Primary live docked AI chat
        .when(!ui.transcript_panel, |el| el.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .v_flex()
                .child(crate::views::conversation::render_chat(
                    app,
                    crate::views::conversation::ChatSurface::Studio,
                    p,
                    cx,
                )),
        ))
        .into_any_element()
}

pub(crate) struct ClipPoster {
    key: (std::path::PathBuf, u64),
    image: Option<std::sync::Arc<RenderImage>>,
    loading: bool,
}

pub(crate) fn prepare_clip_poster(app: &mut StudioApp, cx: &mut Context<StudioApp>) {
    if !app.inspector_open || app.inspector_tab != InspectorTab::Clip {
        return;
    }
    let Some(slug) = &app.selected_slug else { return };
    let Some(clip) = app
        .timeline_history
        .current
        .timeline
        .video_clips
        .iter()
        .find(|clip| app.selected_timeline_clip_id.as_ref() == Some(&clip.clip_id))
    else {
        app.clip_poster = None;
        return;
    };
    let dir = app.vault.project_dir(slug);
    let key = (dir.join(&clip.asset_path), clip.source_in_ms);
    if app.clip_poster.as_ref().is_some_and(|poster| poster.key == key) {
        return;
    }
    // Coalesce trim drags. The running job will request a redraw for the latest selection.
    if let Some(poster) = app.clip_poster.as_mut().filter(|p| p.loading) {
        poster.image = None;
        return;
    }
    app.clip_poster = Some(ClipPoster {
        key: key.clone(),
        image: None,
        loading: true,
    });
    cx.spawn(async move |this, cx| {
        let (path, ms) = key.clone();
        let image = cx
            .background_executor()
            .spawn(async move {
                let path = crate::state::validate_local_ffmpeg_input_path(&path, Some(&dir)).ok()?;
                let bytes = vh_media::extract_preview_frame_png(&path, ms, 720).ok()?;
                crate::jobs::decode_image_bytes_bounded(&bytes, 720).map(|(image, _)| image)
            })
            .await;
        let _ = this.update(cx, |app, cx| {
            if let Some(poster) = app.clip_poster.as_mut().filter(|p| p.key == key) {
                poster.image = image;
                poster.loading = false;
            }
            cx.notify();
        });
    })
    .detach();
}

fn render_clip_inspector_body(
    app: &StudioApp,
    ui: &TimelineUiState,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let timeline = &app.timeline_history.current.timeline;
    let selected_idx = app
        .selected_timeline_clip_id
        .as_deref()
        .and_then(|id| timeline.video_clips.iter().position(|c| c.clip_id == id))
        .unwrap_or(0);
    let clip_opt = timeline.video_clips.get(selected_idx).cloned();
    let Some(clip) = clip_opt.as_ref() else {
        return div().into_any_element();
    };
    let start = timeline.clip_start_ms(selected_idx);
    let end = start.saturating_add(clip.effective_duration_ms());
    let mut content = div()
        .v_flex()
        .w_full()
        .gap(px(8.))
        .pb(px(24.))
        .text_size(px(14.))
        .text_color(p.text)
        .when_some(
            app.clip_poster.as_ref().and_then(|poster| poster.image.as_ref()),
            |el, frame| {
                el.child(
                    app.media_image(frame.clone())
                        .w_full()
                        .h(px((app.inspector_width - 32.) * 9. / 16.))
                        .rounded(px(8.))
                        .object_fit(ObjectFit::Contain),
                )
            },
        )
        .child(div().font_semibold().child(clip.label.clone()))
        .child(
            div()
                .text_size(px(12.))
                .text_color(p.text_secondary)
                .child(format!(
                    "Picture · {} / {}",
                    format_ms(start),
                    format_ms(end)
                )),
        );
    for (label, value) in [
        ("Scale", format!("{:.0}%", clip.transform.scale * 100.)),
        (
            "Color",
            if clip.color == vh_timeline::ClipColorGrade::default() {
                "Neutral"
            } else {
                "Adjusted"
            }
            .to_owned(),
        ),
        ("Motion", clip.transform.motion_preset.label().to_owned()),
        ("Speed", format!("{}x", clip.speed)),
        (
            "Volume",
            if clip.muted {
                "Muted".to_owned()
            } else {
                format!("{} dB", clip.gain_db)
            },
        ),
        ("More settings", String::new()),
    ] {
        if matches!(label, "Scale" | "Speed" | "More settings") {
            content = content.child(div().mt(px(8.)).h(px(1.)).bg(p.hairline_strong));
            if label != "More settings" {
                content =
                    content.child(div().text_size(px(12.)).text_color(p.text_secondary).child(
                        if label == "Scale" {
                            "Picture"
                        } else {
                            "Playback"
                        },
                    ));
            }
        }
        let open = ui.clip_section == Some(label);
        content = content.child(
            div()
                .id(label)
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .h_flex()
                .h(px(36.))
                .items_center()
                .justify_between()
                .child(label)
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .w(px(128.))
                        .h(px(32.))
                        .rounded(px(8.))
                        .px(px(12.))
                        .when(!value.is_empty(), |el| el.bg(p.surface_active))
                        .child(div().truncate().child(value))
                        .child(icon_svg(
                            if open {
                                "icons/chevron-down.svg"
                            } else {
                                "icons/chevron-right.svg"
                            },
                            16.,
                            p.text_secondary,
                        )),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    update_ui_state(|ui| {
                        ui.clip_section = (!open).then_some(label);
                        ui.inspector_mode = if !open && label == "More settings" {
                            TimelineInspectorMode::Keyframes
                        } else {
                            TimelineInspectorMode::Shots
                        };
                    });
                    cx.notify();
                })),
        );
        if !open {
            continue;
        }
        if label != "Motion" {
            content = content.child(render_clip_properties_inspector(app, label, p, cx));
        }
        if let Some(sub) = match label {
            "Color" => Some(ClipSubTab::Color),
            "Motion" => Some(ClipSubTab::Moves),
            "Speed" => Some(ClipSubTab::Speed),
            "More settings" => Some(ClipSubTab::Place),
            _ => None,
        } {
            content = content.child(render_focused_clip_subtab(Some(clip), sub, p, cx));
        }
        if label == "More settings" {
            content = content
                .child(
                    borderless_trigger("clip-move", ui.move_on_screen, p)
                        .focusable()
                        .tab_stop(true)
                        .child("Move on screen")
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.active_tool = DrawTool::Select;
                            update_ui_state(|ui| {
                                ui.move_on_screen = !ui.move_on_screen;
                                ui.move_drag_origin = None;
                                ui.move_live_offset = None;
                            });
                            cx.notify();
                        })),
                )
                .child(render_focused_clip_subtab(
                    Some(clip),
                    ClipSubTab::Blend,
                    p,
                    cx,
                ))
                .child(format!(
                    "Keyframes ({})",
                    count_timeline_keyframes(timeline)
                ))
                .child(render_clip_keyframes_panel(app, Some(clip), p, cx));
        }
    }
    scrollable_pane("clip-settings", content).into_any_element()
}

fn render_clip_keyframes_panel(
    app: &StudioApp,
    clip_opt: Option<&vh_timeline::VideoTrackClip>,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let Some(clip) = clip_opt else {
        return card_surface(p)
            .p(px(12.0))
            .text_size(px(12.0))
            .text_color(p.text_muted)
            .child("Select a clip on V1 to inspect or add keyframes.")
            .into_any_element();
    };

    let cid_scale = clip.clip_id.clone();
    let cid_opacity = clip.clip_id.clone();
    let existing_kfs = clip.keyframes.clone();
    let cur_scale = clip.transform.scale;
    let cur_opacity = clip.transform.opacity;
    let playhead = app.playhead_ms;

    let mut panel = div()
        .v_flex()
        .gap(px(8.0))
        .pb(px(24.0))
        .child(
            card_surface(p)
                .p(px(10.0))
                .v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_medium()
                                .text_color(p.text)
                                .truncate()
                                .child(clip.label.clone()),
                        )
                        .child(quiet_dot_badge(
                            clip.transform.motion_preset.label(),
                            if clip.transform.motion_preset == MotionPreset::None {
                                p.text_muted
                            } else {
                                p.dot_blue
                            },
                            p,
                        )),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text_muted)
                        .child(format!(
                            "Scale {:.2}x · Offset ({:+.2}, {:+.2}) · Opacity {:.0}%",
                            clip.transform.scale,
                            clip.transform.x_offset,
                            clip.transform.y_offset,
                            clip.transform.opacity * 100.0
                        )),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(5.0))
                        .child({
                            let mut next_kfs = existing_kfs.clone();
                            next_kfs.push(ClipKeyframe {
                                time_ms: playhead,
                                property: "scale".to_owned(),
                                value: cur_scale,
                                easing: KeyframeEasing::EaseInOut,
                            });
                            subtle_button("kf-add-scale", p)
                                .px(px(8.0))
                                .py(px(3.5))
                                .text_size(px(10.5))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    apply_clip_keyframes_op(
                                        this,
                                        &cid_scale,
                                        next_kfs.clone(),
                                        "Added scale keyframe",
                                    );
                                    cx.notify();
                                }))
                                .child("+ Scale @ Playhead")
                        })
                        .child({
                            let mut next_kfs = existing_kfs;
                            next_kfs.push(ClipKeyframe {
                                time_ms: playhead,
                                property: "opacity".to_owned(),
                                value: cur_opacity,
                                easing: KeyframeEasing::EaseOut,
                            });
                            subtle_button("kf-add-opacity", p)
                                .px(px(8.0))
                                .py(px(3.5))
                                .text_size(px(10.5))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    apply_clip_keyframes_op(
                                        this,
                                        &cid_opacity,
                                        next_kfs.clone(),
                                        "Added opacity keyframe",
                                    );
                                    cx.notify();
                                }))
                                .child("+ Opacity @ Playhead")
                        }),
                ),
        );

    if clip.keyframes.is_empty() {
        panel = panel.child(
            card_surface(p)
                .p(px(12.0))
                .text_size(px(11.5))
                .text_color(p.text_muted)
                .child("No keyframes on this clip yet. Add one at the playhead or pick a camera motion preset in Shots -> Moves."),
        );
    } else {
        for (idx, kf) in clip.keyframes.iter().enumerate() {
            let cid_del = clip.clip_id.clone();
            let mut remaining = clip.keyframes.clone();
            remaining.remove(idx);
            let seek_ms = kf.time_ms;
            panel = panel.child(
                card_surface(p)
                    .p(px(9.0))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("kf-seek-{idx}")))
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .v_flex()
                            .gap(px(2.0))
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                this.seek_to(seek_ms);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(p.text)
                                    .child(format!("{} = {:.2}", kf.property, kf.value)),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(10.0))
                                    .text_color(p.text_muted)
                                    .child(format!("{} · {:?}", format_ms(kf.time_ms), kf.easing)),
                            ),
                    )
                    .child(
                        borderless_trigger(SharedString::from(format!("kf-del-{idx}")), false, p)
                            .px(px(6.0))
                            .py(px(2.5))
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                apply_clip_keyframes_op(
                                    this,
                                    &cid_del,
                                    remaining.clone(),
                                    "Removed keyframe",
                                );
                                cx.notify();
                            }))
                            .child(icon_svg("icons/x.svg", 11.0, p.text_muted)),
                    ),
            );
        }
    }

    panel.into_any_element()
}

fn render_focused_clip_subtab(
    clip_opt: Option<&vh_timeline::VideoTrackClip>,
    sub: ClipSubTab,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    let Some(clip) = clip_opt else {
        return card_surface(p)
            .p(px(12.0))
            .text_size(px(12.0))
            .text_color(p.text_muted)
            .child("Select a clip on V1 to adjust properties.")
            .into_any_element();
    };

    let cid = clip.clip_id.clone();

    match sub {
        ClipSubTab::Place => {
            let xf = clip.transform.clone();
            let cid_reset = cid.clone();
            let cid_flip = cid.clone();
            let cid_in = cid.clone();
            let cid_out = cid.clone();

            div()
                .v_flex()
                .gap(px(10.0))
                .pb(px(24.0))
                .child(
                    card_surface(p)
                        .p(px(10.0))
                        .v_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_semibold()
                                        .text_color(p.text_secondary)
                                        .child("POSITION & SCALE"),
                                )
                                .child(
                                    borderless_trigger("sub-place-reset", false, p)
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.timeline_reset_transform_and_audio(&cid_reset);
                                            cx.notify();
                                        }))
                                        .child(div().text_size(px(10.5)).child("Reset")),
                                ),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(11.0))
                                .text_color(p.text_muted)
                                .child(format!(
                                    "Scale {:.2}x \u{00b7} X {:+.2} \u{00b7} Y {:+.2}",
                                    xf.scale, xf.x_offset, xf.y_offset
                                )),
                        )
                        .child(div().h_flex().flex_wrap().gap(px(4.0)).children(
                            [0.85_f32, 1.0, 1.12, 1.25, 1.40].into_iter().map(|sc| {
                                let active = (xf.scale - sc).abs() < 0.02;
                                let cid_s = cid.clone();
                                borderless_pill(
                                    SharedString::from(format!("sub-sc-{}", (sc * 100.0) as u32)),
                                    active,
                                    p,
                                )
                                .px(px(8.0))
                                .py(px(3.5))
                                .text_size(px(11.0))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.timeline_set_scale(&cid_s, sc);
                                    cx.notify();
                                }))
                                .child(format!("{sc:.2}x"))
                            }),
                        ))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(4.0))
                                .child(
                                    borderless_pill("sub-flip-x", xf.flip_x, p)
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .text_size(px(11.0))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.timeline_toggle_flip_x(&cid_flip);
                                            cx.notify();
                                        }))
                                        .child("Flip Horizontal"),
                                )
                                .child(
                                    borderless_pill("sub-trim-in", false, p)
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .text_size(px(11.0))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.timeline_nudge_trim(&cid_in, 250, 0);
                                            cx.notify();
                                        }))
                                        .child("Trim In +0.25s"),
                                )
                                .child(
                                    borderless_pill("sub-trim-out", false, p)
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .text_size(px(11.0))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.timeline_nudge_trim(&cid_out, 0, -250);
                                            cx.notify();
                                        }))
                                        .child("Trim Out -0.25s"),
                                ),
                        ),
                )
                .into_any_element()
        }
        ClipSubTab::Color => {
            let cid_reset = cid.clone();
            let presets: [(&'static str, f32, f32, f32, f32); 4] = [
                ("Neutral", 0.0, 1.0, 1.0, 0.0),
                ("Warm Editorial", 0.04, 1.06, 1.06, 0.06),
                ("Crisp Studio", 0.03, 1.12, 1.04, -0.02),
                ("Moody Film", -0.06, 1.16, 0.90, -0.04),
            ];
            div()
                .v_flex()
                .gap(px(10.0))
                .pb(px(24.0))
                .child(
                    card_surface(p)
                        .p(px(10.0))
                        .v_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_semibold()
                                        .text_color(p.text_secondary)
                                        .child("COLOR LOOKS"),
                                )
                                .child(
                                    borderless_trigger("sub-color-reset", false, p)
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.timeline_reset_clip_color(&cid_reset);
                                            cx.notify();
                                        }))
                                        .child(div().text_size(px(10.5)).child("Reset")),
                                ),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(p.text_muted)
                                .child(format!(
                                    "Exp {:+.2} \u{00b7} Con {:.2} \u{00b7} Sat {:.2} \u{00b7} Temp {:+.2}",
                                    clip.color.exposure,
                                    clip.color.contrast,
                                    clip.color.saturation,
                                    clip.color.temperature
                                )),
                        )
                        .child(div().h_flex().flex_wrap().gap(px(5.0)).children(
                            presets.into_iter().enumerate().map(|(i, (lbl, e, c, s, t))| {
                                let cid_c = cid.clone();
                                let active = (clip.color.exposure - e).abs() < 0.015
                                    && (clip.color.contrast - c).abs() < 0.02
                                    && (clip.color.saturation - s).abs() < 0.02
                                    && (clip.color.temperature - t).abs() < 0.015;
                                borderless_pill(
                                    SharedString::from(format!("sub-clr-pre-{i}")),
                                    active,
                                    p,
                                )
                                .px(px(8.0))
                                .py(px(4.0))
                                .text_size(px(11.0))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.timeline_set_color_channel(
                                        &cid_c,
                                        Some(e),
                                        Some(c),
                                        Some(s),
                                        Some(t),
                                    );
                                    cx.notify();
                                }))
                                .child(lbl)
                            }),
                        )),
                )
                .into_any_element()
        }
        ClipSubTab::Moves => {
            let motions = [
                MotionPreset::None,
                MotionPreset::SlowPushIn,
                MotionPreset::SlowPullOut,
                MotionPreset::ProofPunchIn,
                MotionPreset::DetailGlideLeft,
                MotionPreset::StakesPush,
            ];
            div()
                .v_flex()
                .gap(px(10.0))
                .pb(px(24.0))
                .child(
                    card_surface(p)
                        .p(px(10.0))
                        .v_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_semibold()
                                .text_color(p.text_secondary)
                                .child("CAMERA MOTION PRESETS"),
                        )
                        .children(motions.chunks(2).enumerate().map(|(r, row)| {
                            div().h_flex().gap(px(5.0)).children(row.iter().enumerate().map(
                                |(c, &preset)| {
                                    let active = clip.transform.motion_preset == preset;
                                    let cid_m = cid.clone();
                                    borderless_pill(
                                        SharedString::from(format!("sub-mot-{r}-{c}")),
                                        active,
                                        p,
                                    )
                                    .flex_1()
                                    .justify_center()
                                    .px(px(6.0))
                                    .py(px(4.5))
                                    .text_size(px(11.0))
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        this.timeline_set_motion_preset(&cid_m, preset);
                                        cx.notify();
                                    }))
                                    .child(preset.label())
                                },
                            ))
                        })),
                )
                .into_any_element()
        }
        ClipSubTab::Speed => {
            let speeds = [0.75_f32, 1.0, 1.25, 1.5, 2.0];
            div().v_flex()
                .child(div().v_flex()
                        .child(div().h_flex().flex_wrap().gap(px(4.0)).children(
                            speeds.into_iter().map(|sp| {
                                let active = (clip.speed - sp).abs() < 0.05;
                                let cid_sp = cid.clone();
                                borderless_pill(
                                    SharedString::from(format!("sub-spd-{}", (sp * 100.0) as u32)),
                                    active,
                                    p,
                                )
                                .px(px(8.0))
                                .py(px(3.5))
                                .text_size(px(11.0))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.timeline_set_audio_params(&cid_sp, Some(sp), None, None);
                                    cx.notify();
                                }))
                                .child(format!("{sp:.2}x"))
                            }),
                        )),
                )
                .into_any_element()
        }
        ClipSubTab::Blend => {
            let transitions = [
                TransitionKind::Cut,
                TransitionKind::Fade,
                TransitionKind::Dissolve,
                TransitionKind::WipeLeft,
                TransitionKind::SlideLeft,
                TransitionKind::ZoomIn,
            ];
            let opacities = [1.0_f32, 0.85, 0.65, 0.40];
            let base_xf = clip.transform.clone();

            div()
                .v_flex()
                .gap(px(10.0))
                .pb(px(24.0))
                .child(
                    card_surface(p)
                        .p(px(10.0))
                        .v_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_semibold()
                                .text_color(p.text_secondary)
                                .child("OPACITY"),
                        )
                        .child(div().h_flex().gap(px(4.0)).children(opacities.into_iter().map(
                            |op| {
                                let active = (base_xf.opacity - op).abs() < 0.04;
                                let cid_op = cid.clone();
                                let next_xf = ClipTransform {
                                    opacity: op,
                                    ..base_xf.clone()
                                };
                                borderless_pill(
                                    SharedString::from(format!("sub-op-{}", (op * 100.0) as u32)),
                                    active,
                                    p,
                                )
                                .flex_1()
                                .justify_center()
                                .px(px(6.0))
                                .py(px(3.5))
                                .text_size(px(11.0))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    apply_clip_transform_op(
                                        this,
                                        &cid_op,
                                        next_xf.clone(),
                                        &format!("Set opacity to {:.0}%", op * 100.0),
                                    );
                                    cx.notify();
                                }))
                                .child(format!("{:.0}%", op * 100.0))
                            },
                        ))),
                )
                .child(
                    card_surface(p)
                        .p(px(10.0))
                        .v_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_semibold()
                                .text_color(p.text_secondary)
                                .child("TRANSITION IN"),
                        )
                        .children(transitions.chunks(3).enumerate().map(|(r, row)| {
                            div().h_flex().gap(px(4.0)).children(row.iter().enumerate().map(
                                |(c, &kind)| {
                                    let active = clip.transition_in == kind;
                                    let cid_tr = cid.clone();
                                    borderless_pill(
                                        SharedString::from(format!("sub-tr-{r}-{c}")),
                                        active,
                                        p,
                                    )
                                    .flex_1()
                                    .justify_center()
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .text_size(px(11.0))
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        this.timeline_set_clip_transition(&cid_tr, kind, 400);
                                        cx.notify();
                                    }))
                                    .child(kind.label())
                                },
                            ))
                        }))
                        .child(
                            borderless_pill("sub-blend-l3", false, p)
                                .justify_center()
                                .py(px(5.0))
                                .text_size(px(11.0))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.timeline_add_text_overlay(
                                        OverlayKind::LowerThird,
                                        "Clipnic \u{00b7} Live Cut",
                                    );
                                    cx.notify();
                                }))
                                .child("+ Add Lower-Third at Playhead"),
                        ),
                )
                .into_any_element()
        }
    }
}

fn shot_title(index: usize, title: &str) -> String {
    let title = title.trim();
    let number = title.strip_prefix("Beat ").or_else(|| title.strip_prefix("Shot "))
        .and_then(|rest| {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let (number, suffix) = rest.split_at(digits);
            if suffix.starts_with(char::is_alphanumeric) {
                return None;
            }
            number.parse::<usize>().ok()
        });
    if number == Some(index + 1) {
        title.to_owned()
    } else {
        format!("{}. {title}", index + 1)
    }
}

fn shot_selector<T: Copy + Eq + 'static>(
    label: &'static str,
    current: T,
    choices: &'static [T],
    name: fn(T) -> &'static str,
    set: fn(&mut vh_core::StoryboardShot, T),
    cx: &mut Context<StudioApp>,
) -> impl IntoElement + use<T> {
    use gpui_kit::component::button::{Button, ButtonVariants as _};
    use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

    let weak = cx.entity().downgrade();
    Button::new(label)
        .ghost()
        .h(px(32.))
        .w_full()
        .label(format!("{label}: {}", name(current)))
        .dropdown_caret(true)
        .dropdown_menu(move |mut menu, _, _| {
            for &kind in choices {
                let target = weak.clone();
                menu = menu.item(
                    PopupMenuItem::new(name(kind))
                        .checked(current == kind)
                        .on_click(move |_, _, cx| {
                            let _ = target.update(cx, |app, cx| {
                                app.mutate_selected_storyboard_shot(|shot| set(shot, kind));
                                cx.notify();
                            });
                        }),
                );
            }
            menu
        })
}

fn render_shots(
    app: &StudioApp,
    ui: &TimelineUiState,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> AnyElement {
    use crate::views::director_panel::{short_carrier_label, short_engine_label};
    use vh_core::{VideoEngineKind, VisualCarrierKind};
    let mut panel = div()
        .v_flex()
        .flex_1()
        .min_h_0()
        .gap(px(8.))
        .text_size(px(14.))
        .text_color(p.text)
        .children(super::production_strip::render_shot_progress(app, p, cx));
    let Some(board) = &app.hybrid_storyboard else {
        return panel
            .child(render_director_inspector_panel(app, p, cx))
            .into_any_element();
    };
    panel = panel.child(
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .child("Shots")
            .child(
                borderless_trigger("shots-more", ui.shot_more, p)
                    .focusable()
                    .tab_stop(true)
                    .child(if ui.shot_more { "Less" } else { "More" })
                    .on_click(cx.listener(|_, _, _, cx| {
                        update_ui_state(|ui| ui.shot_more = !ui.shot_more);
                        cx.notify();
                    })),
            ),
    );
    if ui.shot_more {
        return panel
            .child(render_director_inspector_panel(app, p, cx))
            .into_any_element();
    }
    let index = app
        .director_selected_shot_idx
        .min(board.shots.len().saturating_sub(1));
    let mut list = div()
        .w_full()
        .v_flex()
        .gap(px(8.))
        .children(board.shots.iter().enumerate().map(|(i, shot)| {
            let group = SharedString::from(format!("shot-row-{i}"));
            div()
                .group(group.clone())
                .h_flex()
                .items_center()
                .child(
                    borderless_trigger(group.clone(), index == i, p)
                        .flex_1()
                        .min_w_0()
                        .min_h(px(32.))
                        .py(px(2.))
                        .line_height(px(20.))
                        .child(div().w_full().whitespace_normal().child(shot_title(i, &shot.title)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.director_selected_shot_idx = i;
                            cx.notify();
                        })),
                )
                .child(
                    borderless_trigger(SharedString::from(format!("delete-shot-{i}")), false, p)
                        .overflow_hidden()
                        .w_0()
                        .px_0()
                        .justify_center()
                        .group_hover(group, |s| s.w(px(60.)))
                        .focus(|s| s.w(px(60.)))
                        .child("Delete")
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.delete_hybrid_storyboard_shot(i);
                            cx.notify();
                        })),
                )
        }))
        .child(
            subtle_button("shot-add", p)
                .child("Add shot")
                .on_click(cx.listener(|app, _, _, cx| {
                    app.add_hybrid_storyboard_shot();
                    cx.notify();
                })),
        );
    if let Some(shot) = board.shots.get(index) {
        list = list
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child("Duration")
                    .child(subtle_button("shorten", p).child("-").on_click(cx.listener(
                        |app, _, _, cx| {
                            app.mutate_selected_storyboard_shot(|s| {
                                s.duration_ms = s.duration_ms.saturating_sub(500).max(500);
                            });
                            cx.notify();
                        },
                    )))
                    .child(format!("{:.1}s", shot.duration_ms as f64 / 1000.))
                    .child(subtle_button("extend", p).child("+").on_click(cx.listener(
                        |app, _, _, cx| {
                            app.mutate_selected_storyboard_shot(|s| {
                                s.duration_ms = s
                                    .duration_ms
                                    .saturating_add(500)
                                    .min(vh_core::storyboard::MAX_SHOT_DURATION_MS);
                            });
                            cx.notify();
                        },
                    ))),
            )
            .child(shot_selector(
                "Shot type",
                shot.engine,
                &VideoEngineKind::ALL,
                short_engine_label,
                |s, kind| s.engine = kind,
                cx,
            ))
            .child(shot_selector(
                "Subject",
                shot.carrier,
                &VisualCarrierKind::ALL,
                short_carrier_label,
                |s, kind| s.carrier = kind,
                cx,
            ))
            .when(
                shot.carrier.requires_source_path()
                    && shot
                        .carrier_source_path
                        .as_deref()
                        .is_none_or(str::is_empty),
                |el| el.child("Missing media. Choose a file under More."),
            );
    }
    panel
        .child(scrollable_pane("shot-list", list))
        .child(
            div()
                .h_flex()
                .gap(px(8.))
                .child(
                    subtle_button("shot-assemble", p)
                        .child("Put on timeline")
                        .on_click(cx.listener(|app, _, _, cx| {
                            if !app.director_assembling {
                                app.trigger_assemble_storyboard();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    subtle_button("shot-chat", p)
                        .child("Ask in chat")
                        .on_click(cx.listener(|app, _, w, cx| {
                            use crate::views::director_panel::{
                                format_hybrid_director_chat_brief, recommended_director_agent,
                            };
                            if let Some(board) = &app.hybrid_storyboard {
                                let i = app
                                    .director_selected_shot_idx
                                    .min(board.shots.len().saturating_sub(1));
                                let brief = format_hybrid_director_chat_brief(
                                    app.selected_slug.as_ref(),
                                    board,
                                    i,
                                );
                                app.studio_chat_route = board.shots.get(i).map(|shot| {
                                    vh_core::AgentId::new(recommended_director_agent(shot.engine))
                                });
                                app.show_inspector(InspectorTab::Chat);
                                let draft = app.docked_chat_input.read(cx).value().to_string();
                                app.docked_chat_input.update(cx, |input, cx| {
                                    input.set_value(
                                        format!("{draft}\n{brief}").trim().to_owned(),
                                        w,
                                        cx,
                                    );
                                });
                                w.focus(&app.docked_chat_input.read(cx).focus_handle(cx), cx);
                                cx.notify();
                            }
                        })),
                ),
        )
        .into_any_element()
}

fn effective_inspector_tab(app: &StudioApp) -> InspectorTab {
    let has_clip = app
        .timeline_history
        .current
        .timeline
        .video_clips
        .iter()
        .any(|clip| Some(&clip.clip_id) == app.selected_timeline_clip_id.as_ref());
    if app.inspector_tab == InspectorTab::Clip && !has_clip {
        InspectorTab::Chat
    } else {
        app.inspector_tab
    }
}

fn render_right_inspector(
    app: &StudioApp,
    ui: &TimelineUiState,
    frame_overlays: &[DrawnOverlay],
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let tab = effective_inspector_tab(app);
    let chat = tab == InspectorTab::Chat && !ui.transcript_panel && !app.media_bin_drawer_open;
    let body = if app.media_bin_drawer_open {
        render_media_bin_drawer(app, p, cx).into_any_element()
    } else {
        match tab {
            InspectorTab::Chat => render_chat_inspector_body(app, ui, frame_overlays, p, cx),
            InspectorTab::Clip => render_clip_inspector_body(app, ui, p, cx),
            InspectorTab::Files => render_files_inspector_panel(app, p, cx),
            _ => render_shots(app, ui, p, cx),
        }
    };
    div()
        .h_full()
        .min_h_0()
        .w(px(app.inspector_width))
        .flex_shrink_0()
        .relative()
        .v_flex()
        .bg(p.surface)
        .border_l_1()
        .border_color(p.hairline_strong)
        .overflow_hidden()
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .flex_shrink_0()
                .h(px(if app.studio_narrow {
                    crate::views::metrics::HEADER_H_NARROW
                } else {
                    crate::views::metrics::HEADER_H
                }))
                .px(px(16.))
                .border_b_1()
                .border_color(p.hairline_strong)
                .when(chat, |el| {
                    el.child(crate::views::docked_chat::render_studio_chat_header(p))
                })
                .when(!chat, |el| {
                    el.child(
                        borderless_trigger("back-chat", false, p)
                            .focusable()
                            .tab_stop(true)
                            .h(px(32.))
                            .text_size(px(14.))
                            .child(icon_svg("icons/arrow-left.svg", 16., p.text_secondary))
                            .child("Back to chat")
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.show_inspector(InspectorTab::Chat);
                                w.focus(&app.docked_chat_input.read(cx).focus_handle(cx), cx);
                                cx.notify();
                            })),
                    )
                    .when(tab == InspectorTab::Clip, |el| {
                        el.child(
                            borderless_trigger("clip-delete", false, p)
                                .focusable()
                                .tab_stop(true)
                                .text_size(px(14.))
                                .child("Delete")
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.timeline_delete_selected_clip();
                                    cx.notify();
                                })),
                        )
                    })
                    .when(
                        tab == InspectorTab::Files && !app.media_bin_drawer_open,
                        |el| {
                            el.child(
                                borderless_trigger("libraries", false, p)
                                    .debug_selector(|| "files-libraries".into())
                                    .focusable()
                                    .tab_stop(true)
                                    .child("Libraries")
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.stop_playback_streams();
                                        app.film_tab = crate::state::FilmTab::Media;
                                        cx.notify();
                                    })),
                            )
                        },
                    )
                }),
        )
        .child(div().flex_1().min_h_0().v_flex().p(px(16.)).child(body))
        .child(
            div()
                .id("ins-resize-handle")
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(5.))
                .cursor_col_resize()
                .hover(move |s| s.bg(p.hairline_strong))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.inspector_resizing = true;
                        cx.notify();
                    }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use gpui_kit::gpui;

    #[gpui::test]
    fn w1r_review_save(cx: &mut gpui::TestAppContext) {
        use super::{
            ClipKeyframe, ClipTransform, KeyframeEasing, apply_clip_keyframes_op,
            apply_clip_transform_op,
        };
        use crate::state::StudioApp;
        use crate::theme::apply_studio_theme;
        use std::sync::Arc;
        use vh_mcp::StudioEventBus;
        use vh_vault::StudioVault;

        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = std::env::temp_dir().join(format!(
            "vh-review-{}",
            ulid::Ulid::new().to_string().to_ascii_lowercase()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let vault = StudioVault::new(tmp.clone());
        let bus = Arc::new(StudioEventBus::new());
        let v = vault.clone();
        let (view, win) = cx.add_window_view(|window, cx| StudioApp::new(v, bus, window, cx));

        view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().unwrap();
            app.timeline_add_clip("inputs/test.mp4".into(), "clip".into(), 5000);
            app.flush_timeline_saves();
            let clip_id = app.timeline_history.current.timeline.video_clips[0]
                .clip_id
                .clone();
            let file = vh_timeline::TimelineHistory::timeline_file(&vault.project_dir(&slug));
            std::fs::rename(&file, file.with_extension("orig")).unwrap();
            std::fs::create_dir(&file).unwrap();

            let transform = |app: &mut StudioApp| {
                apply_clip_transform_op(
                    app,
                    &clip_id,
                    ClipTransform {
                        scale: 1.15,
                        ..ClipTransform::default()
                    },
                    "Transform",
                );
            };
            let keyframes = |app: &mut StudioApp| {
                apply_clip_keyframes_op(
                    app,
                    &clip_id,
                    vec![ClipKeyframe {
                        time_ms: 500,
                        property: "scale".into(),
                        value: 1.1,
                        easing: KeyframeEasing::EaseInOut,
                    }],
                    "Keyframe",
                );
            };
            transform(app);
            app.flush_timeline_saves();
            assert!(app.timeline_warning.take().is_some());
            keyframes(app);
            app.flush_timeline_saves();
            assert!(app.timeline_warning.is_some());
            let log = std::fs::read_to_string(app.diagnostics.log_path()).unwrap();
            assert_eq!(log.matches("timeline.save").count(), 2);
            app.timeline_blocked = true;
            let revision = app.timeline_history.current.revision;
            transform(app);
            keyframes(app);
            assert_eq!(app.timeline_history.current.revision, revision);
        });
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn w1r_scaled_clip() {
        let size = (0.76_f32 * 1.22).clamp(0.32, 0.92);
        assert!((super::transform_position(size, 0.) - 0.04).abs() < 1e-6);
    }

    #[test]
    fn w1r_tiny_video() {
        for (length, minimum) in [(38., 36.), (30., 28.)] {
            assert!(super::overlay_length(length, 1., minimum) <= length * 0.92);
        }
    }

    #[test]
    fn only_matching_shot_or_beat_prefix_replaces_index() {
        use super::shot_title;
        for title in ["Shot 2", "Beat 02: Intro"] {
            assert_eq!(shot_title(1, title), title);
        }
        for title in ["360 spin", "2025 recap", "Shot 5", "Shot 20", "Beat 2x"] {
            assert_eq!(shot_title(1, title), format!("2. {title}"));
        }
    }

    #[test]
    fn annotations_exclude_both_kinds_of_matte() {
        use super::{Bounds, picture_bounds, point, px, size};
        let stage = Bounds::new(point(px(10.), px(20.)), size(px(400.), px(400.)));
        let wide = picture_bounds(stage, 2., true);
        assert_eq!(wide.origin.y, px(120.));
        assert_eq!(wide.size.height, px(200.));
        let tall = picture_bounds(stage, 0.5, true);
        assert_eq!(tall.origin.x, px(110.));
        assert_eq!(tall.size.width, px(200.));
    }

    use super::{clamp_transform_offset, format_drawn_regions_prompt};
    use crate::state::{DrawTool, DrawnOverlay};
    use crate::views::timeline_view::{PreviewQuality, step_frame_ms};

    #[test]
    fn frame_step_advances_and_clamps_to_bounds() {
        assert_eq!(step_frame_ms(100, 1, 1000), 133);
        assert_eq!(step_frame_ms(100, -1, 1000), 67);
        assert_eq!(step_frame_ms(10, -1, 1000), 0);
        assert_eq!(step_frame_ms(990, 1, 1000), 1000);
    }

    #[test]
    fn preview_quality_cycles_draft_half_full() {
        assert_eq!(PreviewQuality::Draft.next(), PreviewQuality::Half);
        assert_eq!(PreviewQuality::Half.next(), PreviewQuality::Full);
        assert_eq!(PreviewQuality::Full.next(), PreviewQuality::Draft);
    }

    #[test]
    fn clamp_transform_offset_bounds_values() {
        assert!((clamp_transform_offset(0.95) - 0.50).abs() < f32::EPSILON);
        assert!((clamp_transform_offset(-0.80) + 0.50).abs() < f32::EPSILON);
        assert!((clamp_transform_offset(0.12) - 0.12).abs() < f32::EPSILON);
    }

    #[test]
    fn drawn_region_prompt_includes_timecode_clip_and_coords() {
        let ov = DrawnOverlay {
            tool: DrawTool::Rect,
            frame_ms: 4250,
            start_x: 0.20,
            start_y: 0.30,
            end_x: 0.65,
            end_y: 0.80,
            color: 0xe0_a458,
        };
        let prompt = format_drawn_regions_prompt(4250, "intro-take-2", &[ov]);
        assert!(prompt.contains("0:04.25"));
        assert!(prompt.contains("intro-take-2"));
        assert!(prompt.contains("Box"));
        assert!(prompt.contains("x:0.20..0.65"));
        assert!(prompt.contains("y:0.30..0.80"));
    }

    fn make_zoom_test_pattern_rgba(w: u32, h: u32) -> image::RgbaImage {
        let mut img = image::RgbaImage::new(w, h);
        let bw = ((w as f32) * 0.05).round() as u32;
        let bh = ((h as f32) * 0.05).round() as u32;
        let gx0 = ((w as f32) * 0.30).round() as u32;
        let gx1 = ((w as f32) * 0.70).round() as u32;
        let gy0 = ((h as f32) * 0.30).round() as u32;
        let gy1 = ((h as f32) * 0.70).round() as u32;
        for y in 0..h {
            for x in 0..w {
                let px_rgba = if x < bw || x >= w - bw || y < bh || y >= h - bh {
                    [235, 25, 25, 255]
                } else if x >= gx0 && x < gx1 && y >= gy0 && y < gy1 {
                    [25, 215, 45, 255]
                } else if x < w / 2 && y < h / 2 {
                    [235, 210, 30, 255]
                } else {
                    [30, 70, 210, 255]
                };
                img.put_pixel(x, y, image::Rgba(px_rgba));
            }
        }
        img
    }

    fn rgba_to_render_image(rgba: &image::RgbaImage) -> std::sync::Arc<gpui_kit::RenderImage> {
        let mut bgra = rgba.clone();
        for px in bgra.pixels_mut() {
            px.0.swap(0, 2);
        }
        std::sync::Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(bgra)]))
    }

    fn crop_picture_region(
        shot: &image::RgbaImage,
        pic: gpui_kit::Bounds<gpui_kit::Pixels>,
        scale_factor: f32,
    ) -> image::RgbaImage {
        let x0 = ((f32::from(pic.origin.x) * scale_factor).ceil().max(0.0) as u32)
            .min(shot.width().saturating_sub(1));
        let y0 = ((f32::from(pic.origin.y) * scale_factor).ceil().max(0.0) as u32)
            .min(shot.height().saturating_sub(1));
        let x1 = ((f32::from(pic.origin.x + pic.size.width) * scale_factor)
            .floor()
            .max(0.0) as u32)
            .min(shot.width());
        let y1 = ((f32::from(pic.origin.y + pic.size.height) * scale_factor)
            .floor()
            .max(0.0) as u32)
            .min(shot.height());
        let w = x1.saturating_sub(x0).max(1);
        let h = y1.saturating_sub(y0).max(1);
        image::imageops::crop_imm(shot, x0, y0, w, h).to_image()
    }

    fn mean_rgb_in_band(img: &image::RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> [f64; 3] {
        let mut sum = [0.0_f64; 3];
        let mut count = 0u64;
        for y in y0.min(img.height())..y1.min(img.height()) {
            for x in x0.min(img.width())..x1.min(img.width()) {
                let p = img.get_pixel(x, y).0;
                sum[0] += f64::from(p[0]);
                sum[1] += f64::from(p[1]);
                sum[2] += f64::from(p[2]);
                count += 1;
            }
        }
        let n = count.max(1) as f64;
        [sum[0] / n, sum[1] / n, sum[2] / n]
    }

    #[test]
    fn headless_stage_preview_applies_keyframe_zoom_and_preserves_unkeyframed_clip() {
        use crate::state::{NavSection, StudioApp};
        use crate::{AppAssets, StudioEventBus, StudioVault, apply_studio_theme};
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::*;
        use std::sync::Arc;
        use vh_timeline::{ClipKeyframe, KeyframeEasing};

        let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("repo root");
        let target_dir = repo_root.join("target");
        std::fs::create_dir_all(&target_dir).expect("target dir");
        let tmp = tempfile::tempdir_in(&target_dir).expect("tempdir");
        let vault = StudioVault::new(tmp.path().to_owned());

        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(AppAssets),
            platform::current_headless_renderer,
        );
        let (handle, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Point::default(),
                        size: size(px(1280.0), px(800.0)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                move |w, cx| {
                    cx.new(|cx| StudioApp::new(vault, Arc::new(StudioEventBus::new()), w, cx))
                },
            )
            .expect("open headless window")
        });

        let pattern = make_zoom_test_pattern_rgba(640, 360);
        let render_img = rgba_to_render_image(&pattern);

        let render_frame = |cx: &mut HeadlessAppContext| {
            cx.run_until_parked();
            cx.update_window(handle, |_, w, cx| {
                w.refresh();
                w.render_frame(cx);
            })
            .expect("render frame");
        };

        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.active_section = NavSection::Studio;
                app.inspector_open = false;
                let clip = vh_timeline::VideoTrackClip::new(
                    std::path::PathBuf::from("inputs/pattern.mp4"),
                    "Pattern".into(),
                    3_000,
                );
                app.timeline_history.current.timeline.video_clips = vec![clip];
                app.duration_ms = 3_000;
                app.playhead_ms = 0;
                app.frame_image = Some(Arc::clone(&render_img));
                app.prev_frame_image = Some(Arc::clone(&render_img));
            });
        });

        render_frame(&mut cx);
        let pic_bounds = cx.update(|cx| view.read(cx).picture_bounds.get());
        assert!(
            f32::from(pic_bounds.size.width) > 100.0 && f32::from(pic_bounds.size.height) > 50.0,
            "stage picture bounds must be measured, got {pic_bounds:?}"
        );
        let shot_plain = cx.capture_screenshot(handle).expect("screenshot plain");
        let scale_factor = (shot_plain.width() as f32) / 1280.0;
        let crop_plain = crop_picture_region(&shot_plain, pic_bounds, scale_factor);

        // Now add scale keyframes: 1.00 at 0ms -> 1.15 at 1500ms -> 1.15 at 3000ms.
        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.timeline_history.current.timeline.video_clips[0].keyframes = vec![
                    ClipKeyframe {
                        time_ms: 0,
                        property: "scale".into(),
                        value: 1.0,
                        easing: KeyframeEasing::Linear,
                    },
                    ClipKeyframe {
                        time_ms: 1_500,
                        property: "scale".into(),
                        value: 1.15,
                        easing: KeyframeEasing::Linear,
                    },
                    ClipKeyframe {
                        time_ms: 3_000,
                        property: "scale".into(),
                        value: 1.15,
                        easing: KeyframeEasing::Linear,
                    },
                ];
                app.playhead_ms = 0;
            });
        });

        render_frame(&mut cx);
        let shot_100 = cx.capture_screenshot(handle).expect("screenshot 1.00");
        let crop_100 = crop_picture_region(&shot_100, pic_bounds, scale_factor);

        // A clip at 1.00 renders identically to the clip without keyframes.
        assert_eq!(
            crop_plain.as_raw(),
            crop_100.as_raw(),
            "scale 1.00 keyframe must match unkeyframed baseline pixel-for-pixel"
        );

        // Scrub to 1500ms where scale is 1.15.
        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.playhead_ms = 1_500;
            });
        });
        render_frame(&mut cx);
        let shot_115 = cx.capture_screenshot(handle).expect("screenshot 1.15");
        let crop_115 = crop_picture_region(&shot_115, pic_bounds, scale_factor);

        let t_dir = repo_root.join("t");
        let _ = std::fs::create_dir_all(&t_dir);
        crop_100
            .save(t_dir.join("zoom-1.00.png"))
            .expect("save t/zoom-1.00.png");
        crop_115
            .save(t_dir.join("zoom-1.15.png"))
            .expect("save t/zoom-1.15.png");

        // At 1.00x, the outer 2% top border is the red test border (R >> B).
        let band_h = ((crop_100.height() as f32) * 0.025).round().max(2.0) as u32;
        let x_inset = ((crop_100.width() as f32) * 0.60).round() as u32;
        let x_end = ((crop_100.width() as f32) * 0.85).round() as u32;
        let edge_100 = mean_rgb_in_band(&crop_100, x_inset, 2, x_end, 2 + band_h);
        let edge_115 = mean_rgb_in_band(&crop_115, x_inset, 2, x_end, 2 + band_h);

        assert!(
            edge_100[0] > 180.0 && edge_100[2] < 80.0,
            "expected red outer border at 1.00x, got RGB {edge_100:?}"
        );
        assert!(
            edge_115[2] > 150.0 && edge_115[0] < 80.0,
            "expected 1.15x zoom to crop off the 5% red border into blue interior, got RGB {edge_115:?}"
        );

        // Also check the center green square grew in size at 1.15x (sample just outside 1.00x green boundary at x=0.285).
        let probe_x = ((crop_100.width() as f32) * 0.285).round() as u32;
        let probe_y = crop_100.height() / 2;
        let px_100 = crop_100.get_pixel(probe_x, probe_y).0;
        let px_115 = crop_115.get_pixel(probe_x, probe_y).0;
        assert!(
            px_100[2] > 150 && px_100[1] < 120,
            "at 1.00x x=0.285 must be outside center green box (blue), got {px_100:?}"
        );
        assert!(
            px_115[1] > 160 && px_115[2] < 100,
            "at 1.15x x=0.285 must lie inside zoomed center green box, got {px_115:?}"
        );

        // Verify check_fixes_mode renders BOTH Before and After panes with the active transform.
        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.check_fixes_mode = true;
                app.playhead_ms = 0;
            });
        });
        render_frame(&mut cx);
        let shot_cmp_100 = cx.capture_screenshot(handle).expect("screenshot cmp 1.00");

        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.playhead_ms = 1_500;
            });
        });
        render_frame(&mut cx);
        let shot_cmp_115 = cx.capture_screenshot(handle).expect("screenshot cmp 1.15");

        let canvas_bounds = cx.update(|cx| view.read(cx).canvas_bounds.get());
        let left_half = Bounds::new(
            canvas_bounds.origin,
            size(canvas_bounds.size.width * 0.48, canvas_bounds.size.height),
        );
        let right_half = Bounds::new(
            point(
                canvas_bounds.origin.x + canvas_bounds.size.width * 0.52,
                canvas_bounds.origin.y,
            ),
            size(canvas_bounds.size.width * 0.48, canvas_bounds.size.height),
        );
        let before_100 = crop_picture_region(&shot_cmp_100, left_half, scale_factor);
        let before_115 = crop_picture_region(&shot_cmp_115, left_half, scale_factor);
        let after_100 = crop_picture_region(&shot_cmp_100, right_half, scale_factor);
        let after_115 = crop_picture_region(&shot_cmp_115, right_half, scale_factor);
        assert_ne!(
            before_100.as_raw(),
            before_115.as_raw(),
            "check_fixes_mode Before pane must reflect 1.15x zoom"
        );
        assert_ne!(
            after_100.as_raw(),
            after_115.as_raw(),
            "check_fixes_mode After pane must reflect 1.15x zoom"
        );
    }

    #[test]
    fn headless_preview_matches_real_exported_zoomed_frame() {
        use crate::state::{NavSection, StudioApp};
        use crate::{AppAssets, StudioEventBus, StudioVault, apply_studio_theme};
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::*;
        use std::process::{Command, Stdio};
        use std::sync::Arc;
        use vh_core::ConfinedPath;
        use vh_edl::{ExportOptions, compile_timeline_and_render_in_project};
        use vh_timeline::{ClipKeyframe, KeyframeEasing, ProjectTimeline, VideoTrackClip};

        let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("repo root");
        let target_dir = repo_root.join("target");
        std::fs::create_dir_all(&target_dir).expect("target dir");
        let tmp = tempfile::tempdir_in(&target_dir).expect("tempdir");
        let proj_dir = tmp.path().join("proj");
        std::fs::create_dir_all(&proj_dir).expect("proj dir");

        // 1. Synthesize a 2.5s 16:9 clip from our crisp geometric pattern.
        let pattern_png = proj_dir.join("pattern.png");
        let pattern = make_zoom_test_pattern_rgba(640, 360);
        pattern.save(&pattern_png).expect("save pattern.png");
        let clip_mp4 = proj_dir.join("input.mp4");
        let st = Command::new("ffmpeg")
            .args(["-nostdin", "-y", "-v", "error", "-loop", "1", "-i"])
            .arg(&pattern_png)
            .args([
                "-t",
                "2.5",
                "-r",
                "30",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "10",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&clip_mp4)
            .stdin(Stdio::null())
            .status()
            .expect("spawn ffmpeg synth");
        assert!(st.success(), "ffmpeg failed to synthesize input.mp4");

        // 2. Build a timeline with both zoom (1.20x) and asymmetric pan (+0.30, -0.25).
        let mut clip = VideoTrackClip::new(clip_mp4.clone(), "ZoomPan".into(), 2_500);
        clip.keyframes = vec![
            ClipKeyframe {
                time_ms: 0,
                property: "scale".into(),
                value: 1.0,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 1_000,
                property: "scale".into(),
                value: 1.20,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 2_500,
                property: "scale".into(),
                value: 1.20,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 0,
                property: "x_offset".into(),
                value: 0.0,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 1_000,
                property: "x_offset".into(),
                value: 0.30,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 2_500,
                property: "x_offset".into(),
                value: 0.30,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 0,
                property: "y_offset".into(),
                value: 0.0,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 1_000,
                property: "y_offset".into(),
                value: -0.25,
                easing: KeyframeEasing::Linear,
            },
            ClipKeyframe {
                time_ms: 2_500,
                property: "y_offset".into(),
                value: -0.25,
                easing: KeyframeEasing::Linear,
            },
        ];
        let timeline = ProjectTimeline {
            title: "ZoomParity".into(),
            fps: 30,
            width: 1920,
            height: 1080,
            video_clips: vec![clip],
            ..ProjectTimeline::default()
        };

        // 3. Export using the project's own export path.
        let dest = ConfinedPath::new(&proj_dir, std::path::Path::new("export.mp4")).expect("dest");
        compile_timeline_and_render_in_project(
            &timeline,
            &proj_dir,
            &dest,
            &ExportOptions::default(),
            |_| {},
        )
        .expect("export zoomed slice");

        // 4. Extract frame at t=1.5s from BOTH the real export and the source clip.
        let extract_png = |video: &std::path::Path| -> image::RgbaImage {
            let out = Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-ss", "1.5", "-i"])
                .arg(video)
                .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"])
                .stdin(Stdio::null())
                .output()
                .expect("extract frame");
            assert!(out.status.success(), "ffmpeg extract failed for {video:?}");
            image::load_from_memory(&out.stdout)
                .expect("decode extracted png")
                .into_rgba8()
        };
        let exported_rgba = extract_png(dest.as_path());
        let source_rgba = extract_png(&clip_mp4);

        // 5. Render the same source frame at playhead_ms=1500 in the headless Studio preview.
        let vault_dir = tmp.path().join("vault");
        std::fs::create_dir_all(&vault_dir).expect("vault dir");
        let vault = StudioVault::new(vault_dir);
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(AppAssets),
            platform::current_headless_renderer,
        );
        let (handle, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Point::default(),
                        size: size(px(1280.0), px(800.0)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                move |w, cx| {
                    cx.new(|cx| StudioApp::new(vault, Arc::new(StudioEventBus::new()), w, cx))
                },
            )
            .expect("open headless window")
        });

        let src_render = rgba_to_render_image(&source_rgba);
        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.active_section = NavSection::Studio;
                app.inspector_open = false;
                app.timeline_history.current.timeline = timeline.clone();
                app.duration_ms = 2_500;
                app.playhead_ms = 1_500;
                app.frame_image = Some(src_render);
            });
        });
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.refresh();
            w.render_frame(cx);
        })
        .expect("render preview");

        let pic_bounds = cx.update(|cx| view.read(cx).picture_bounds.get());
        let shot = cx.capture_screenshot(handle).expect("capture preview");
        let scale_factor = (shot.width() as f32) / 1280.0;
        let preview_crop = crop_picture_region(&shot, pic_bounds, scale_factor);

        // Resize exported frame to match preview crop size and compute pixel difference.
        let exported_resized = image::imageops::resize(
            &exported_rgba,
            preview_crop.width(),
            preview_crop.height(),
            image::imageops::FilterType::Triangle,
        );

        let t_dir = repo_root.join("t");
        let _ = std::fs::create_dir_all(&t_dir);
        let _ = preview_crop.save(t_dir.join("preview-zoomed-1.20.png"));
        let _ = exported_resized.save(t_dir.join("export-zoomed-1.20.png"));

        let mut abs_sum = 0.0_f64;
        let mut close_pixels = 0u64;
        let total_pixels = u64::from(preview_crop.width()) * u64::from(preview_crop.height());
        for (p_prev, p_exp) in preview_crop.pixels().zip(exported_resized.pixels()) {
            let dr = (i32::from(p_prev.0[0]) - i32::from(p_exp.0[0])).abs();
            let dg = (i32::from(p_prev.0[1]) - i32::from(p_exp.0[1])).abs();
            let db = (i32::from(p_prev.0[2]) - i32::from(p_exp.0[2])).abs();
            abs_sum += f64::from(dr + dg + db) / 3.0;
            if dr <= 20 && dg <= 20 && db <= 20 {
                close_pixels += 1;
            }
        }
        let mean_abs_diff = abs_sum / (total_pixels.max(1) as f64);
        let pct_close = (close_pixels as f64) * 100.0 / (total_pixels.max(1) as f64);
        eprintln!(
            "EXPORT_VS_PREVIEW_DIFF: dims={}x{} mean_abs_rgb={mean_abs_diff:.3}/255 pct_within_20={pct_close:.2}%",
            preview_crop.width(),
            preview_crop.height()
        );
        assert!(
            mean_abs_diff < 8.0,
            "preview vs real export mean abs RGB diff too high: {mean_abs_diff:.3}/255"
        );
        assert!(
            pct_close > 96.0,
            "preview vs real export close-pixel ratio too low: {pct_close:.2}%"
        );
    }
}
