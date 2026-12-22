//! Motion & Render Engines catalog: Main Creation Suite (`Huashu Best One`: `Huashu Motion`,
//! `Huashu Art Motion`, `Huashu Design`, `Nuwa Personas` & `Darwin Skill Lab`), Specialized Lanes
//! (`FFrames`, `Remotion v4 + 21st.dev`, `rea-video` / `reanimate` Forensics, `Laya` Local Router,
//! `Google Flow Studio`, `Sculta 3D`), 6 Editorial `StylePack`s with `HuashuRailPairing` metadata, live
//! `EngineRouter` recommendation banner, `CaMeL`-scanned 21st.dev search, bundled kits, and catalog.

use crate::assets::icon_svg;
use crate::doctor::HuashuSuiteDoctorSnapshot;
use crate::state::StudioApp;
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::{
    borderless_trigger, card_surface, normalize_us_english, open_external_https_url,
    primary_button, quiet_dot_badge, scrollable_pane, subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use vh_codefilm::sculta::{ScultaAdapter, ScultaDoctorReport};
use vh_codefilm::{
    BUNDLED_TRANSITION_PRESETS, BUNDLED_VIDEO_COMPONENTS, EngineRouter, FlowDoctorReport,
    ProductionIntent, ReaVideoAdapter, ReaVideoDoctorReport, StylePack,
    TWENTY_FIRST_VIDEO_CATEGORIES, editorial_style_packs, flow_doctor,
};
use vh_core::paid_video::{VEO_SHUT_DOWN, why_off};
use vh_core::{AgentId, VideoEngineKind};
use vh_runtime::{DecisionAuthority, LayaDecisionEngine, LayaDoctorReport};

const STYLE_PACK_PROFILES: [&str; 6] = [
    "Editorial Tech",
    "Documentary Essay",
    "Product Launch",
    "Fast Explainer",
    "Split Comparison",
    "Kinetic Data",
];

#[derive(Debug, Default, Clone)]
struct SpecializedDoctorSnapshot {
    forensics: Option<ReaVideoDoctorReport>,
    laya: Option<LayaDoctorReport>,
    flow: Option<FlowDoctorReport>,
    sculta: Option<ScultaDoctorReport>,
}

#[derive(Debug, Default)]
struct MotionEnginesViewCache {
    probe_started: bool,
    probe_in_flight: bool,
    snapshot: SpecializedDoctorSnapshot,
}

/// What the Google Flow card offers.
fn flow_card_text() -> String {
    format!(
        "Shot packet manifests, boundary-frame continuity bundles, and import of clips made elsewhere. {}",
        why_off().unwrap_or_else(|| "Paid video calls need your approval.".to_owned())
    )
}

fn engine_cache() -> &'static Mutex<MotionEnginesViewCache> {
    static CACHE: OnceLock<Mutex<MotionEnginesViewCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(MotionEnginesViewCache::default()))
}

fn ensure_engine_doctors_loaded(vault_root: PathBuf, cx: &mut Context<StudioApp>) {
    let should_spawn = {
        let Ok(mut guard) = engine_cache().lock() else {
            return;
        };
        if guard.probe_started {
            false
        } else {
            guard.probe_started = true;
            true
        }
    };
    if should_spawn {
        spawn_engine_doctors_probe(vault_root, cx);
    }
}

fn spawn_engine_doctors_probe(vault_root: PathBuf, cx: &mut Context<StudioApp>) {
    {
        let Ok(mut guard) = engine_cache().lock() else {
            return;
        };
        if guard.probe_in_flight {
            return;
        }
        guard.probe_in_flight = true;
    }
    cx.spawn(async move |weak, cx| {
        struct CacheInFlightReset;
        impl Drop for CacheInFlightReset {
            fn drop(&mut self) {
                if let Ok(mut guard) = engine_cache().lock() {
                    guard.probe_in_flight = false;
                }
            }
        }
        let _reset = CacheInFlightReset;
        let snap = cx
            .background_executor()
            .spawn(async move {
                SpecializedDoctorSnapshot {
                    forensics: Some(ReaVideoAdapter::default().doctor()),
                    laya: Some(LayaDecisionEngine::default().doctor()),
                    flow: Some(flow_doctor(&vault_root)),
                    sculta: Some(ScultaAdapter::default().doctor()),
                }
            })
            .await;
        if let Ok(mut guard) = engine_cache().lock() {
            guard.snapshot = snap;
            guard.probe_in_flight = false;
        }
        let _ = weak.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

fn parse_hex_color(hex: &str, fallback: Hsla) -> Hsla {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6
        && let Ok(val) = u32::from_str_radix(trimmed, 16)
    {
        return rgb(val).into();
    }
    fallback
}

fn style_pack_profile_label(idx: usize) -> &'static str {
    STYLE_PACK_PROFILES
        .get(idx)
        .copied()
        .unwrap_or("Editorial Video")
}

/// Replaces any raw host home directory path (`$HOME`, `/var/home/...`, `/home/...`,
/// `/Users/...`, `C:\Users\...`), including paths inside backticks, `key=` prefixes, or
/// paths containing spaces, with cached env prefix resolution so rendering performs zero I/O.
fn sanitize_host_paths(text: &str) -> String {
    static ENV_PREFIXES: OnceLock<Vec<String>> = OnceLock::new();
    let prefixes = ENV_PREFIXES.get_or_init(|| {
        let mut out = Vec::new();
        for env_key in ["HOME", "CLIPNIC_DATA_DIR", "XDG_DATA_HOME"] {
            if let Some(val) = vh_core::compat::var_os(env_key) {
                let raw = val.to_string_lossy().into_owned();
                if !raw.is_empty() && raw != "/" && !out.contains(&raw) {
                    out.push(raw.clone());
                }
                if let Ok(canon) = std::fs::canonicalize(std::path::Path::new(&raw)) {
                    let c_str = canon.to_string_lossy().into_owned();
                    if !c_str.is_empty() && c_str != "/" && !out.contains(&c_str) {
                        out.push(c_str);
                    }
                }
            }
        }
        out.sort_by_key(|p| std::cmp::Reverse(p.len()));
        out
    });
    let mut out = text.to_owned();
    for prefix in prefixes {
        if out.contains(prefix.as_str()) {
            out = out.replace(prefix.as_str(), "local path");
        }
    }
    for prefix in ["/var/home/", "/home/", "/Users/", "C:\\Users\\"] {
        while let Some(pos) = out.find(prefix) {
            let after_prefix = pos + prefix.len();
            let user_len = out
                .get(after_prefix..)
                .and_then(|s| s.find(['/', '\\', ' ', '"', '\'', '`', ')', ']', ',', ';']))
                .unwrap_or_else(|| out.len().saturating_sub(after_prefix));
            let end = (after_prefix + user_len).min(out.len());
            out.replace_range(pos..end, "local path");
        }
    }
    out
}

fn huashu_engine_badge(
    ready: Option<bool>,
    probe_in_flight: bool,
    p: Palette,
) -> (&'static str, Hsla) {
    match (ready, probe_in_flight) {
        (Some(true), _) => ("Ready", p.dot_green),
        (Some(false), _) => ("Needs Setup", p.dot_amber),
        (None, true) => ("Checking...", p.dot_blue),
        (None, false) => ("Probe Failed", p.dot_amber),
    }
}

fn nuwa_darwin_combined_badge(
    nuwa_ready: Option<bool>,
    darwin_ready: Option<bool>,
    probe_in_flight: bool,
    p: Palette,
) -> (&'static str, Hsla) {
    match (nuwa_ready, darwin_ready) {
        (Some(true), Some(true)) => ("Ready", p.dot_green),
        (Some(true), Some(false)) | (Some(false), Some(true)) => ("Partial (1/2)", p.dot_amber),
        (Some(false), Some(false)) => ("Needs Setup", p.dot_amber),
        _ if probe_in_flight => ("Checking...", p.dot_blue),
        _ => ("Probe Failed", p.dot_amber),
    }
}

fn recommendation_banner_heading(
    has_explicit_recommendation: bool,
    engine: VideoEngineKind,
) -> String {
    if !has_explicit_recommendation
        || matches!(
            engine,
            VideoEngineKind::Hybrid
                | VideoEngineKind::HuashuMotion
                | VideoEngineKind::HuashuArtMotion
                | VideoEngineKind::HuashuDesign
        )
    {
        "All-in-One Creation Suite: Hybrid Director (Huashu \u{00b7} Remotion \u{00b7} 21st.dev \u{00b7} FFrames \u{00b7} Cinema)"
            .to_owned()
    } else {
        format!("Recommended Lane: {}", engine.label())
    }
}

fn recommendation_banner_subtitle(has_explicit_recommendation: bool, rationale: &str) -> String {
    if has_explicit_recommendation {
        normalize_us_english(&sanitize_host_paths(rationale))
    } else {
        "Direct shot-by-shot films combining real product UI captures, Remotion + 21st.dev, Huashu Motion alpha overlays, Huashu Art mixed-media cutaways, and Higgsfield-grade camera optics under Design Brain anti-slop gates."
            .to_owned()
    }
}

fn format_style_pack_chat_prompt(profile: &str, pack: &StylePack) -> String {
    format!(
        "Apply the `{}` ({}) editorial Style Pack (id: `{}`, appearance: {}, canvas: {}, accent: {}, display font: {}, spring damping/stiffness: {:.0}/{:.0}; Huashu pairing: motion `{}`, art `{}` [{}/{}], design `{}`) to our active Huashu Motion, Huashu Art Motion, Huashu Design, Remotion, or FFrames production.",
        pack.name,
        profile,
        pack.id,
        pack.appearance,
        pack.palette.canvas,
        pack.palette.accent,
        pack.typography.display,
        pack.spring.damping,
        pack.spring.stiffness,
        pack.huashu_pairing.motion_template,
        pack.huashu_pairing.art_style_id,
        pack.huashu_pairing.art_theme,
        pack.huashu_pairing.art_finish,
        pack.huashu_pairing.design_specimen,
    )
}

fn format_huashu_design_specimens_line(
    specimen_count: Option<usize>,
    probe_in_flight: bool,
) -> String {
    match specimen_count {
        Some(0) => "0 specimens detected \u{00b7} Editable PPTX/PDF \u{00b7} design_lint".to_owned(),
        Some(n) => format!("{n} MIT-safe specimens \u{00b7} Editable PPTX/PDF \u{00b7} design_lint"),
        None if probe_in_flight => {
            "Probing specimens... \u{00b7} Editable PPTX/PDF \u{00b7} design_lint".to_owned()
        }
        None => "MIT-safe specimens \u{00b7} Editable PPTX/PDF \u{00b7} design_lint".to_owned(),
    }
}

fn format_laya_footer_note(report: Option<&LayaDoctorReport>) -> &'static str {
    match report {
        Some(rep) if rep.laya_ready => "Local router active \u{00b7} CPU-only offline weights ready",
        Some(_) => "CPU fallback active \u{00b7} local router weights optional",
        None => "Checking local router readiness...",
    }
}

fn remotion_license_summary(raw: &str) -> String {
    let cleaned = normalize_us_english(&sanitize_host_paths(raw));
    let lower = cleaned.to_ascii_lowercase();
    if lower.contains("remotion.dev/license") || lower.contains("source-available license") {
        "Source-available license \u{00b7} verify company threshold:".to_owned()
    } else {
        cleaned
            .replace("https://www.", "")
            .replace("https://", "")
            .trim()
            .to_owned()
    }
}

fn compact_meta_pill(label: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .max_w_full()
        .px(px(7.0))
        .py(px(2.5))
        .rounded(px(6.0))
        .bg(p.surface_elevated)
        .border_1()
        .border_color(p.hairline)
        .font_family(MONO_FONT)
        .text_size(px(10.0))
        .text_color(p.text_secondary)
        .truncate()
        .child(label.into())
}

fn engine_status_badge(label: impl Into<SharedString>, dot: Hsla, p: Palette) -> Div {
    quiet_dot_badge(label, dot, p)
        .flex_shrink_0()
        .whitespace_nowrap()
}

pub fn render_components_21st_view(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    ensure_engine_doctors_loaded(app.vault.root().to_path_buf(), cx);

    let (snapshot, specialized_in_flight) = {
        let guard = engine_cache().lock().ok();
        match guard {
            Some(g) => (g.snapshot.clone(), g.probe_in_flight),
            None => (SpecializedDoctorSnapshot::default(), false),
        }
    };
    let probe_in_flight = specialized_in_flight || app.huashu_doctor.probe_in_flight;

    let has_explicit_recommendation = app.latest_recommendation.is_some();
    let rec = app.latest_recommendation.clone().unwrap_or_else(|| {
        EngineRouter::recommend(&ProductionIntent {
            prompt_summary: "Studio launch film and motion graphics with Huashu Best One"
                .to_owned(),
            ..Default::default()
        })
    });

    let body = div()
        .px(px(24.0))
        .pb(px(24.0))
        .v_flex()
        .gap(px(16.0))
        // Primary Recommendation Banner (top of view; sole solid-white primary CTA)
        .child(render_engine_recommendation(
            has_explicit_recommendation,
            rec.engine,
            &rec.rationale,
            p,
            cx,
        ))
        // Main Creation Suite: Top 2 Hero Rows (Huashu Motion, Huashu Art Motion, Huashu Design, Nuwa + Darwin)
        .child(render_huashu_main_suite_grid(
            &app.huashu_doctor,
            probe_in_flight,
            p,
            cx,
        ))
        // Specialized Lanes (FFrames, Remotion v4 + 21st.dev, rea-video Forensics, Laya, Google Flow, Sculta 3D)
        .child(render_specialized_lanes_section(
            app,
            &snapshot,
            probe_in_flight,
            p,
            cx,
        ))
        // Editorial Style Packs with Huashu Rail Pairings
        .child(render_style_packs_section(p, cx))
        // Live 21st.dev Registry Search & CaMeL-Scanned Sandbox Installer
        .child(render_live_search_card(app, p, cx))
        // Bundled Remotion v4 Motion Components (8) + Transitions (6)
        .child(render_bundled_kits_row(p, cx))
        // 5-Category 21st.dev/community/video Catalog
        .child(render_video_categories(p, cx));

    div()
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .v_flex()
        .child(
            div()
                .flex_shrink_0()
                .px(px(24.0))
                .pt(px(18.0))
                .pb(px(10.0))
                .v_flex()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(20.0))
                        .font_semibold()
                        .text_color(p.text)
                        .child("Motion & Render Engines"),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text_muted)
                        .child(
                            "Huashu Best One (Motion \u{00b7} Art \u{00b7} Design \u{00b7} Nuwa \u{00b7} Darwin), Editorial Style Packs, FFrames, Remotion v4 + 21st.dev, Forensics, Laya, Google Flow, and Sculta 3D",
                        ),
                ),
        )
        .child(scrollable_pane("components-21st-scroll", body))
}

fn render_huashu_main_suite_grid(
    huashu: &HuashuSuiteDoctorSnapshot,
    probe_in_flight: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let motion_badge = huashu_engine_badge(
        huashu.motion.as_ref().map(|r| {
            r.ready && r.om_doctor_output.as_ref().is_some_and(|o| o.ok)
        }),
        huashu.probe_in_flight,
        p,
    );
    let art_badge = huashu_engine_badge(
        huashu.art_motion.as_ref().map(|r| r.ready),
        huashu.probe_in_flight,
        p,
    );
    let design_badge = huashu_engine_badge(
        huashu.design.as_ref().map(|r| r.ready),
        huashu.probe_in_flight,
        p,
    );
    let nuwa_darwin_badge = nuwa_darwin_combined_badge(
        huashu.nuwa.as_ref().map(|r| r.ready),
        huashu.darwin.as_ref().map(|r| r.ready),
        huashu.probe_in_flight,
        p,
    );
    let design_specimens_line = format_huashu_design_specimens_line(
        huashu.design.as_ref().map(|r| r.specimen_count),
        huashu.probe_in_flight,
    );

    let suite_ready_count = huashu.ready_count();
    let (suite_badge_label, suite_badge_dot) = if huashu.probe_in_flight && !huashu.all_checked() {
        ("Checking 5 engines...".to_owned(), p.dot_blue)
    } else if suite_ready_count == 5 {
        ("5/5 Ready".to_owned(), p.dot_green)
    } else {
        (format!("{suite_ready_count}/5 Ready"), p.dot_amber)
    };

    div()
        .v_flex()
        .gap(px(12.0))
        // Section header for Main Creation Suite
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .v_flex()
                        .gap(px(1.5))
                        .child(
                            div()
                                .text_size(px(14.5))
                                .font_semibold()
                                .text_color(p.text)
                                .child("Main Creation Suite"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .child("Huashu Best One flagship engines with off-thread health probes"),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(quiet_dot_badge(suite_badge_label, suite_badge_dot, p))
                        .child(
                            subtle_button("eng-huashu-recheck", p)
                                .py(px(4.5))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.refresh_full_doctor();
                                    spawn_engine_doctors_probe(
                                        this.vault.root().to_path_buf(),
                                        cx,
                                    );
                                    cx.notify();
                                }))
                                .child(if probe_in_flight {
                                    "Checking..."
                                } else {
                                    "Re-check"
                                }),
                        ),
                ),
        )
        // Row 1: Main Motion & Art Engines (equal-height 2-up cards)
        .child(
            div()
                .h_flex()
                .items_stretch()
                .w_full()
                .gap(px(12.0))
                // Card 1: Huashu Motion
                .child(
                    card_surface(p)
                        .flex_1()
                        .min_w_0()
                        .p(px(16.0))
                        .v_flex()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_start()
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
                                                        .text_size(px(15.0))
                                                        .font_semibold()
                                                        .text_color(p.text)
                                                        .truncate()
                                                        .child("Huashu Motion"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(p.text_muted)
                                                        .truncate()
                                                        .child("GSAP Launch Films & Studio Motion"),
                                                ),
                                        )
                                        .child(engine_status_badge(
                                            motion_badge.0,
                                            motion_badge.1,
                                            p,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(18.0))
                                        .text_color(p.text_secondary)
                                        .child(
                                            "Main engine for studio motion graphics, launch films, kinetic promos, and alpha overlays.",
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(
                                            "11 MIT templates \u{00b7} GSAP 3.14 + Three.js r186 \u{00b7} om studio",
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    subtle_button("eng-hm-new-film", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("motion"),
                                                Some(
                                                    "/huashu-launch-film Direct a studio GSAP launch film for our active project using Huashu Motion (11 MIT templates, om studio, preview stills before final master)."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("New Launch Film"),
                                )
                                .child(
                                    subtle_button("eng-hm-ask-dash", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("motion"),
                                                Some(
                                                    "Help me pick the strongest Huashu Motion template, GSAP timing rhythm, and alpha overlay plan for our active project."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Ask Dash"),
                                ),
                        ),
                )
                // Card 2: Huashu Art Motion
                .child(
                    card_surface(p)
                        .flex_1()
                        .min_w_0()
                        .p(px(16.0))
                        .v_flex()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_start()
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
                                                        .text_size(px(15.0))
                                                        .font_semibold()
                                                        .text_color(p.text)
                                                        .truncate()
                                                        .child("Huashu Art Motion"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(p.text_muted)
                                                        .truncate()
                                                        .child("Painterly & Canvas Explainers"),
                                                ),
                                        )
                                        .child(engine_status_badge(art_badge.0, art_badge.1, p)),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(18.0))
                                        .text_color(p.text_secondary)
                                        .child(
                                            "Main engine for painterly art-history animations and parametric 3b1b, Kurzgesagt, Vox, and whiteboard explainers.",
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(
                                            "53 art styles \u{00b7} 8 Canvas grammars \u{00b7} 6 QA gates",
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    subtle_button("eng-ha-painterly", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("motion"),
                                                Some(
                                                    "/huashu-art-motion-director Direct a painterly Huashu Art Motion sequence for our active project. Pick from the 53 art-history styles, verify open fonts and MIT-safe assets, and render preview stills before final master."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Painterly Film"),
                                )
                                .child(
                                    subtle_button("eng-ha-explainer", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("forge"),
                                                Some(
                                                    "/huashu-explainer-composer Compose a parametric Canvas explainer for our active project using the 8 Huashu Canvas grammars (3b1b, Keynote UI, Finance Chart, Kurzgesagt, Vox, Whiteboard, Storytime, Kinetic Type) with all 6 QA gates."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Canvas Explainer"),
                                ),
                        ),
                ),
        )
        // Row 2: Main Design & Skill Lab (equal-height 2-up cards)
        .child(
            div()
                .h_flex()
                .items_stretch()
                .w_full()
                .gap(px(12.0))
                // Card 3: Huashu Design
                .child(
                    card_surface(p)
                        .flex_1()
                        .min_w_0()
                        .p(px(16.0))
                        .v_flex()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_start()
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
                                                        .text_size(px(15.0))
                                                        .font_semibold()
                                                        .text_color(p.text)
                                                        .truncate()
                                                        .child("Huashu Design"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(p.text_muted)
                                                        .truncate()
                                                        .child(
                                                            "Prototypes \u{00b7} Decks \u{00b7} Infographics",
                                                        ),
                                                ),
                                        )
                                        .child(engine_status_badge(
                                            design_badge.0,
                                            design_badge.1,
                                            p,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(18.0))
                                        .text_color(p.text_secondary)
                                        .child(
                                            "Main engine for standalone HTML prototypes, UI mockups, editable PPTX/PDF decks, infographics, and App Store shots.",
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(design_specimens_line),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    subtle_button("eng-hd-deck", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("screen-editor"),
                                                Some(
                                                    "/huashu-design Design a standalone HTML prototype, UI mockup, editable PPTX/PDF deck, or infographic for our active project using our MIT-safe specimens and design_lint.py QA."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Design Deck / UI"),
                                )
                                .child(
                                    subtle_button("eng-hd-ask-pixel", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("screen-editor"),
                                                Some(
                                                    "Recommend the sharpest Huashu Design specimen, typography scale, and slide/UI composition system for our active project."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Ask Pixel"),
                                ),
                        ),
                )
                // Card 4: Nuwa Personas & Darwin Skill Lab
                .child(
                    card_surface(p)
                        .flex_1()
                        .min_w_0()
                        .p(px(16.0))
                        .v_flex()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_start()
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
                                                        .text_size(px(15.0))
                                                        .font_semibold()
                                                        .text_color(p.text)
                                                        .truncate()
                                                        .child("Nuwa Personas & Darwin Skill Lab"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(p.text_muted)
                                                        .truncate()
                                                        .child(
                                                            "Thinker Distillation & Blind Skill Evals",
                                                        ),
                                                ),
                                        )
                                        .child(engine_status_badge(
                                            nuwa_darwin_badge.0,
                                            nuwa_darwin_badge.1,
                                            p,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(18.0))
                                        .text_color(p.text_secondary)
                                        .child(
                                            "Distill director or thinker personas from primary sources and audit, benchmark, and evolve SKILL.md files with blind judges.",
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .child(
                                            "6-track research \u{00b7} holdout QA \u{00b7} darwin check/pair/tally",
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    subtle_button("eng-nuwa-distill", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("script"),
                                                Some(
                                                    "/nuwa-director-distiller Distill a director or thinker persona skill from primary sources using 6-track research and external holdout QA."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Distill Persona"),
                                )
                                .child(
                                    subtle_button("eng-darwin-audit", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("verifier"),
                                                Some(
                                                    "/darwin-skill Audit, benchmark, and evolve a SKILL.md file with darwin.py check, randomized blind judge pairing, and ratchet tallying."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Audit Skills"),
                                ),
                        ),
                ),
        )
}

fn render_specialized_lanes_section(
    app: &StudioApp,
    snap: &SpecializedDoctorSnapshot,
    probe_in_flight: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    div()
        .v_flex()
        .gap(px(12.0))
        .child(
            div()
                .v_flex()
                .gap(px(1.5))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_semibold()
                        .text_color(p.text)
                        .child("Specialized Lanes"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_muted)
                        .child(
                            "Native Rust FFrames, Remotion v4 + 21st.dev, Shot Forensics, Laya Local Router, Google Flow Studio, and Sculta 3D",
                        ),
                ),
        )
        // Row 1: FFrames (Native Rust) + Remotion v4 + 21st.dev
        .child(render_engine_cards(app, p, cx))
        // Row 2 + Row 3: rea-video Forensics, Laya Local Router, Google Flow Studio, Sculta 3D
        .child(render_specialized_utility_grid(snap, probe_in_flight, p, cx))
}

fn render_engine_cards(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    div()
        .h_flex()
        .items_stretch()
        .w_full()
        .gap(px(12.0))
        // FFrames Card
        .child(
            card_surface(p)
                .flex_1()
                .min_w_0()
                .p(px(16.0))
                .v_flex()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .v_flex()
                        .gap(px(6.0))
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
                                        .text_size(px(15.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child("FFrames (Native Rust)"),
                                )
                                .child(engine_status_badge(
                                    if app.fframes_doctor.ready {
                                        "Ready"
                                    } else {
                                        "Needs cargo-fframes"
                                    },
                                    if app.fframes_doctor.ready {
                                        p.dot_green
                                    } else {
                                        p.dot_amber
                                    },
                                    p,
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(p.text_secondary)
                                .child(
                                    "Deterministic Rust video via svgr!, Skia GPU / tiny-skia CPU, AudioMap, and fast 3x2 contact sheets.",
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .child(format!(
                                    "Backend: {} \u{00b7} License: {}",
                                    sanitize_host_paths(&app.fframes_doctor.backend_label),
                                    normalize_us_english(&sanitize_host_paths(
                                        &app.fframes_doctor.licence_notice
                                    ))
                                )),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            subtle_button("eng-scaffold-fframes", p)
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.trigger_scaffold_engine(VideoEngineKind::FFrames);
                                    cx.notify();
                                }))
                                .child("Scaffold FFrames Project"),
                        )
                        .child(
                            subtle_button("eng-chat-fframes", p)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_chat_with_specialist(
                                        AgentId::new("forge"),
                                        Some(
                                            "Scaffold and design a native Rust FFrames motion sequence for our active project."
                                                .to_owned(),
                                        ),
                                        window,
                                        cx,
                                    );
                                }))
                                .child("Ask Forge"),
                        ),
                ),
        )
        // Remotion v4 + 21st.dev Card
        .child(
            card_surface(p)
                .flex_1()
                .min_w_0()
                .p(px(16.0))
                .v_flex()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .v_flex()
                        .gap(px(6.0))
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
                                        .text_size(px(15.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child("Remotion v4 + 21st.dev"),
                                )
                                .child(engine_status_badge(
                                    if app.remotion_doctor.ready {
                                        "Ready"
                                    } else {
                                        "Needs Node / pnpm"
                                    },
                                    if app.remotion_doctor.ready {
                                        p.dot_green
                                    } else {
                                        p.dot_amber
                                    },
                                    p,
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(p.text_secondary)
                                .child(
                                    "React video compositions with clamped interpolate(), fps spring(), <OffthreadVideo>, Zod props, and CaMeL pre-scan.",
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.0))
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .child(
                                    div().child(remotion_license_summary(
                                        &app.remotion_doctor.licence_notice,
                                    )),
                                )
                                .child(
                                    div()
                                        .id("eng-remotion-license-link")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .text_color(p.link)
                                        .cursor_pointer()
                                        .hover(move |s| s.text_color(p.text))
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            if let Err(err) = open_external_https_url(
                                                "https://www.remotion.dev/license",
                                            ) {
                                                this.show_notice(err);
                                                cx.notify();
                                            }
                                        }))
                                        .child("remotion.dev/license"),
                                ),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            subtle_button("eng-scaffold-remotion", p)
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.trigger_scaffold_engine(VideoEngineKind::Remotion21st);
                                    cx.notify();
                                }))
                                .child("Scaffold Remotion Sandbox"),
                        )
                        .child(
                            subtle_button("eng-chat-remotion", p)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_chat_with_specialist(
                                        AgentId::new("forge"),
                                        Some(
                                            "Search 21st.dev/community/video and compose a Remotion v4 hero product reveal with Zod inputProps."
                                                .to_owned(),
                                        ),
                                        window,
                                        cx,
                                    );
                                }))
                                .child("Ask Forge"),
                        ),
                ),
        )
}

fn sculta_badge(report: Option<&ScultaDoctorReport>, p: Palette) -> (String, Hsla) {
    let dot = match report {
        Some(rep) if rep.ready => p.dot_green,
        Some(_) => p.dot_amber,
        None => p.dot_blue,
    };
    let label = crate::doctor::sculta_status(report);
    (normalize_us_english(&sanitize_host_paths(&label)), dot)
}

fn render_specialized_utility_grid(
    snap: &SpecializedDoctorSnapshot,
    probe_in_flight: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let sculta_badge = sculta_badge(snap.sculta.as_ref(), p);
    let forensics_badge = match snap.forensics.as_ref() {
        Some(rep) if rep.cli_available => ("rea-video CLI Ready", p.dot_green),
        Some(rep) if rep.fallback_ready => ("Native FFmpeg Fallback Ready", p.dot_green),
        Some(_) => ("Needs FFmpeg", p.dot_amber),
        None => ("Checking...", p.dot_blue),
    };

    let laya_badge = match snap.laya.as_ref() {
        Some(rep) if rep.laya_ready => ("Laya CPU Ready", p.dot_green),
        Some(rep) if rep.fallback_ready => ("Calibrated Fallback Ready", p.dot_green),
        Some(_) => ("Check Router", p.dot_amber),
        None => ("Checking...", p.dot_blue),
    };

    let flow_badge = match snap.flow.as_ref() {
        Some(rep) if rep.offline_scripts_ready => ("Preflight Ready", p.dot_green),
        Some(_) => ("Optional Flow Kit", p.dot_amber),
        None => ("Checking...", p.dot_blue),
    };

    let DecisionAuthority::LocalReversibleOnly = LayaDecisionEngine::offline_fallback_only().authority;
    let authority_label = "LocalReversibleOnly";
    let laya_footer_note = format_laya_footer_note(snap.laya.as_ref());

    div()
        .v_flex()
        .gap(px(12.0))
        // Row 2: rea-video Forensics + Laya Calibrated Local Router (equal-height 2-up)
        .child(
            div()
                .h_flex()
                .items_stretch()
                .w_full()
                .gap(px(12.0))
                // rea-video / reanimate Forensics & Clone Engine
                .child(
                    card_surface(p)
                        .flex_1()
                        .min_w_0()
                        .p(px(16.0))
                        .v_flex()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(6.0))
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
                                                .text_size(px(14.5))
                                                .font_semibold()
                                                .text_color(p.text)
                                                .truncate()
                                                .child("rea-video / reanimate Forensics"),
                                        )
                                        .child(engine_status_badge(
                                            forensics_badge.0,
                                            forensics_badge.1,
                                            p,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(17.5))
                                        .text_color(p.text_secondary)
                                        .child(
                                            "Deterministic shot segmentation, keyframe extraction, audio cadence pacing, fenced VIDEO.md blueprints, and SSIM motion-clone comparison.",
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(quiet_dot_badge(
                                            "Untrusted Metadata Fenced",
                                            p.dot_blue,
                                            p,
                                        ))
                                        .child(quiet_dot_badge(
                                            "Anti-Slideshow Gate",
                                            p.dot_green,
                                            p,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    subtle_button("eng-forensics-analyze", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("motion"),
                                                Some(
                                                    "/reanimate-motion-clone Run a rea-video / FFmpeg shot forensics teardown (`clipnic forensics analyze`) on our reference clip, generate a fenced VIDEO.md blueprint, and plan a clean original motion re-creation."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Analyze Reference Video"),
                                ),
                        ),
                )
                // Laya Calibrated Local Router Status
                .child(
                    card_surface(p)
                        .flex_1()
                        .min_w_0()
                        .p(px(16.0))
                        .v_flex()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(6.0))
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
                                                .text_size(px(14.5))
                                                .font_semibold()
                                                .text_color(p.text)
                                                .truncate()
                                                .child("Laya Calibrated Local Router"),
                                        )
                                        .child(engine_status_badge(laya_badge.0, laya_badge.1, p)),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(17.5))
                                        .text_color(p.text_secondary)
                                        .child(
                                            "Zero-standing-authority local confidence gate for reversible routing, candidate ranking, and quality scoring. Runs CPU-only offline so GPU VRAM stays free for Maxine NIMs.",
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(quiet_dot_badge(authority_label, p.dot_blue, p))
                                        .child(quiet_dot_badge(
                                            "Calibrated Confidence Gate",
                                            p.dot_green,
                                            p,
                                        )),
                                ),
                        )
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
                                        .text_size(px(11.5))
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child(laya_footer_note),
                                )
                                .child(
                                    subtle_button("eng-laya-check", p)
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.refresh_full_doctor();
                                            spawn_engine_doctors_probe(
                                                this.vault.root().to_path_buf(),
                                                cx,
                                            );
                                            this.show_notice(
                                                "Running background Huashu Best One, Laya, Forensics, Flow, and Sculta readiness checks...",
                                            );
                                            cx.notify();
                                        }))
                                        .child(if probe_in_flight {
                                            "Checking..."
                                        } else {
                                            "Run Router Check"
                                        }),
                                ),
                        ),
                ),
        )
        // Row 3: Google Flow Studio + Sculta 3D
        .child(
            div()
                .h_flex()
                .items_stretch()
                .w_full()
                .gap(px(12.0))
                .child(
                    card_surface(p)
                        .flex_1()
                        .min_w_0()
                        .p(px(16.0))
                        .v_flex()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(6.0))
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
                                                .text_size(px(14.5))
                                                .font_semibold()
                                                .text_color(p.text)
                                                .truncate()
                                                .child("Google Flow Studio"),
                                        )
                                        .child(engine_status_badge(flow_badge.0, flow_badge.1, p)),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(17.5))
                                        .text_color(p.text_secondary)
                                        .child(flow_card_text()),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(quiet_dot_badge(
                                            "No Browser Automation",
                                            p.dot_green,
                                            p,
                                        ))
                                        .child(quiet_dot_badge(
                                            if VEO_SHUT_DOWN.is_some() {
                                                "Paid Video Switched Off"
                                            } else {
                                                "Paid API Approval Gate"
                                            },
                                            p.dot_amber,
                                            p,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(8.0))
                                .child(
                                    subtle_button("eng-flow-ask-aster", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("generation"),
                                                Some(
                                                    "Prepare a Google Flow shot manifest and boundary-frame plan for our active project with strict offline preflight checks."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Plan Shots with Aster"),
                                ),
                        ),
                )
                .child(
                    card_surface(p)
                        .flex_1()
                        .min_w_0()
                        .p(px(16.0))
                        .v_flex()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .v_flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .flex_wrap()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(14.5))
                                                .font_semibold()
                                                .text_color(p.text)
                                                .child("Sculta (Pure-Rust 3D Engine)"),
                                        )
                                        .child(engine_status_badge(sculta_badge.0, sculta_badge.1, p)),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(17.5))
                                        .text_color(p.text_secondary)
                                        .child(
                                            "Headless pure-Rust 3D modeling for watertight GLB assets, zero-GPU animated 3D MP4 clips (`render-video`), STEP/3MF CAD, SVG blueprints, and 4-view studio PNGs feeding Huashu Motion `OM3.gltf` PBR films or Remotion.",
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(quiet_dot_badge(
                                            "GPL-3.0 Out-of-Process",
                                            p.dot_green,
                                            p,
                                        ))
                                        .child(quiet_dot_badge(
                                            "Strict Watertight",
                                            p.dot_green,
                                            p,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    subtle_button("eng-sculta-ask-tess", p)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("asset-pipeline"),
                                                Some(
                                                    "/sculta-3d-modeling Model a watertight 3D asset with Sculta (lint zero findings, strict manifold), inspect preview.png via studio_look_at_shot, and either render a zero-GPU animated MP4 (`sculta_action: render_video`) or load scene.glb into a Huashu Motion `OM3.gltf` studio PBR shot."
                                                        .to_owned(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Model 3D Asset"),
                                )
                                .child(
                                    subtle_button("eng-sculta-check", p)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_full_doctor();
                                            spawn_engine_doctors_probe(this.vault.root().to_path_buf(), cx);
                                            cx.notify();
                                        }))
                                        .child(if probe_in_flight { "Checking..." } else { "Re-check" }),
                                ),
                        ),
                ),
        )
}

fn render_style_packs_section(p: Palette, cx: &mut Context<StudioApp>) -> Div {
    let packs = editorial_style_packs();
    let mut rows = div().v_flex().gap(px(10.0));
    for (row_idx, chunk) in packs.chunks(3).enumerate() {
        let fillers = 3usize.saturating_sub(chunk.len());
        let mut r = div().h_flex().items_stretch().w_full().gap(px(12.0));
        for (col_idx, pack) in chunk.iter().enumerate() {
            let idx = row_idx * 3 + col_idx;
            r = r.child(render_style_pack_card(idx, pack, p, cx));
        }
        for _ in 0..fillers {
            r = r.child(div().flex_1().min_w_0());
        }
        rows = rows.child(r);
    }

    div()
        .v_flex()
        .gap(px(10.0))
        .child(
            div()
                .v_flex()
                .gap(px(1.5))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_semibold()
                        .text_color(p.text)
                        .child(format!("Editorial Style Packs ({})", packs.len())),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_muted)
                        .child("Curated light/dark palettes, typography, caption tokens, Huashu pairings, and spring cadence"),
                ),
        )
        .child(rows)
}

fn render_style_pack_card(
    idx: usize,
    pack: &StylePack,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let profile = style_pack_profile_label(idx);
    let swatches = [
        parse_hex_color(&pack.palette.canvas, p.canvas),
        parse_hex_color(&pack.palette.surface, p.surface),
        parse_hex_color(&pack.palette.accent, p.dot_blue),
        parse_hex_color(&pack.palette.secondary, p.dot_green),
    ];
    let prompt = format_style_pack_chat_prompt(profile, pack);

    card_surface(p)
        .flex_1()
        .min_w_0()
        .p(px(16.0))
        .v_flex()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .v_flex()
                .gap(px(7.0))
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
                                .gap(px(1.5))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child(pack.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child(profile),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .gap(px(4.0))
                                .children(swatches.into_iter().map(|col| {
                                    div()
                                        .size(px(12.0))
                                        .rounded_full()
                                        .bg(col)
                                        .border_1()
                                        .border_color(p.hairline_strong)
                                })),
                        ),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text_secondary)
                        .truncate()
                        .child(format!(
                            "{} \u{00b7} {}px cap \u{00b7} d:{:.0} k:{:.0}",
                            pack.appearance,
                            pack.captions.font_size,
                            pack.spring.damping,
                            pack.spring.stiffness
                        )),
                )
                .child(
                    div()
                        .v_flex()
                        .gap(px(4.0))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(5.0))
                                .child(compact_meta_pill(
                                    format!("motion: {}", pack.huashu_pairing.motion_template),
                                    p,
                                ))
                                .child(compact_meta_pill(
                                    format!("art: {}", pack.huashu_pairing.art_style_id),
                                    p,
                                )),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(10.0))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(format!("design: {}", pack.huashu_pairing.design_specimen)),
                        ),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .pt(px(6.0))
                .border_t_1()
                .border_color(p.hairline)
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text_muted)
                        .truncate()
                        .child(pack.palette.accent.clone()),
                )
                .child(
                    borderless_trigger(
                        SharedString::from(format!("eng-style-pack-{idx}")),
                        false,
                        p,
                    )
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(8.0))
                    .py(px(4.0))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_chat_with_specialist(
                            AgentId::new("forge"),
                            Some(prompt.clone()),
                            window,
                            cx,
                        );
                    }))
                    .child(div().text_size(px(11.5)).child("Apply Style Pack in Chat")),
                ),
        )
}

fn render_engine_recommendation(
    has_explicit_recommendation: bool,
    engine: VideoEngineKind,
    rationale: &str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let heading = recommendation_banner_heading(has_explicit_recommendation, engine);
    let clean_rationale = recommendation_banner_subtitle(has_explicit_recommendation, rationale);
    let explicit_specialized = has_explicit_recommendation
        && !matches!(
            engine,
            VideoEngineKind::Hybrid
                | VideoEngineKind::HuashuMotion
                | VideoEngineKind::HuashuArtMotion
                | VideoEngineKind::HuashuDesign
        );
    let specialized_cta_label = match engine {
        VideoEngineKind::FFrames => "Scaffold FFrames",
        VideoEngineKind::Remotion21st => "Scaffold Remotion",
        VideoEngineKind::Sculta => "Scaffold 3D Asset",
        VideoEngineKind::Hybrid => "Scaffold Hybrid Kit",
        VideoEngineKind::TalkingHead => "Start Edit Plan",
        _ => "Initialize Lane",
    };

    card_surface(p)
        .p(px(16.0))
        .h_flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(14.0))
        .child(
            div()
                .flex_1()
                .min_w(px(280.0))
                .v_flex()
                .gap(px(5.0))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_semibold()
                                .text_color(p.text)
                                .child(heading),
                        )
                        .child(quiet_dot_badge("EngineRouter", p.dot_blue, p))
                        .when(has_explicit_recommendation && !explicit_specialized, |el| {
                            el.child(quiet_dot_badge(engine.label(), p.dot_green, p))
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(17.5))
                        .text_color(p.text_secondary)
                        .child(clean_rationale),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .when(explicit_specialized, |el| {
                    el.child(
                        subtle_button("eng-rec-specialized", p)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if engine == VideoEngineKind::TalkingHead {
                                    this.start_chat_with_specialist(
                                        AgentId::new("story-editor"),
                                        Some(
                                            "Build a talking-head edit plan with polish and pacing passes for our active video project."
                                                .to_owned(),
                                        ),
                                        window,
                                        cx,
                                    );
                                } else {
                                    this.trigger_scaffold_engine(engine);
                                    cx.notify();
                                }
                            }))
                            .child(specialized_cta_label),
                    )
                })
                .child(
                    subtle_button("eng-rec-huashu-launch", p)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_chat_with_specialist(
                                AgentId::new("motion"),
                                Some(
                                    "/huashu-launch-film Direct a flagship Huashu Best One launch film for our active project. Select the best GSAP + Three.js template from our 11 MIT templates, verify preview stills with om still and QA gates, and prepare the final master."
                                        .to_owned(),
                                ),
                                window,
                                cx,
                            );
                        }))
                        .child("Launch Huashu Film"),
                )
                .child(
                    primary_button("eng-rec-launch", p)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_chat_with_specialist(
                                AgentId::new("orchestrator"),
                                Some(
                                    "/hybrid-directors-cut Direct an All-in-One Shot-by-Shot Hybrid Director film for our active project combining real product UI captures, Remotion + 21st.dev, Huashu Motion transparent alpha overlays, Huashu Art mixed-media cutaways, and Higgsfield-grade camera optics under Design Brain anti-slop gates."
                                        .to_owned(),
                                ),
                                window,
                                cx,
                            );
                        }))
                        .child("Start Hybrid Director Film"),
                ),
        )
}

fn render_live_search_card(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    card_surface(p)
        .p(px(14.0))
        .v_flex()
        .gap(px(10.0))
        .child(
            div()
                .v_flex()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_semibold()
                        .text_color(p.text)
                        .child("Live 21st.dev Component Search & CaMeL Install"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_muted)
                        .child("Every installed TSX component is static-scanned before bundling"),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(6.5))
                        .rounded(px(9.0))
                        .bg(p.well)
                        .border_1()
                        .border_color(p.hairline_strong)
                        .child(icon_svg("icons/search.svg", 13.5, p.text_muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&app.search_21st_input).appearance(false)),
                        ),
                )
                .child(
                    subtle_button("cat21-run-search", p)
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.trigger_search_21st(cx);
                        }))
                        .child("Search 21st"),
                ),
        )
        .when(!app.search_21st_results.is_empty(), |el| {
            el.child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(p.hairline)
                    .overflow_hidden()
                    .v_flex()
                    .children(app.search_21st_results.iter().enumerate().map(|(i, hit)| {
                        let install_ref = hit.install_ref.clone();
                        div()
                            .px(px(12.0))
                            .py(px(8.5))
                            .when(i > 0, |row| row.border_t_1().border_color(p.hairline))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_medium()
                                            .text_color(p.text)
                                            .child(hit.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.0))
                                            .text_color(p.text_muted)
                                            .truncate()
                                            .child(format!(
                                                "{} \u{00b7} {}",
                                                hit.install_ref, hit.summary
                                            )),
                                    ),
                            )
                            .child(
                                borderless_trigger(
                                    SharedString::from(format!("cat21-install-{i}")),
                                    false,
                                    p,
                                )
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.trigger_install_21st_component(&install_ref);
                                    cx.notify();
                                }))
                                .child(div().text_size(px(12.0)).child("Install to Sandbox")),
                            )
                    })),
            )
        })
}

fn render_bundled_kits_row(p: Palette, cx: &mut Context<StudioApp>) -> Div {
    div()
        .h_flex()
        .items_stretch()
        .w_full()
        .gap(px(12.0))
        .child(
            card_surface(p)
                .flex_1()
                .min_w_0()
                .p(px(14.0))
                .v_flex()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_semibold()
                        .text_color(p.text)
                        .child(format!(
                            "Bundled Video Motion Components ({})",
                            BUNDLED_VIDEO_COMPONENTS.len()
                        )),
                )
                .child(div().v_flex().children(
                    BUNDLED_VIDEO_COMPONENTS.iter().enumerate().map(|(i, comp)| {
                        let prompt = format!(
                            "Compose a scene using our bundled `{}` ({}) component from `src/components/video/{}` with clamped spring timing.",
                            comp.name, comp.category, comp.file_name
                        );
                        div()
                            .py(px(8.0))
                            .when(i > 0, |row| row.border_t_1().border_color(p.hairline))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_medium()
                                            .text_color(p.text)
                                            .child(comp.name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .truncate()
                                            .child(comp.summary),
                                    ),
                            )
                            .child(
                                borderless_trigger(
                                    SharedString::from(format!("kit-comp-{i}")),
                                    false,
                                    p,
                                )
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_chat_with_specialist(
                                        AgentId::new("forge"),
                                        Some(prompt.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(div().text_size(px(11.5)).child("Use")),
                            )
                    }),
                )),
        )
        .child(
            card_surface(p)
                .flex_1()
                .min_w_0()
                .p(px(14.0))
                .v_flex()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_semibold()
                        .text_color(p.text)
                        .child(format!(
                            "Bundled Transition Presets ({})",
                            BUNDLED_TRANSITION_PRESETS.len()
                        )),
                )
                .child(div().v_flex().children(
                    BUNDLED_TRANSITION_PRESETS.iter().enumerate().map(|(i, tr)| {
                        let prompt = format!(
                            "Apply the `{}` transition preset ({}, {} frames) between scenes in our active Remotion composition.",
                            tr.label, tr.presentation, tr.duration_frames
                        );
                        div()
                            .py(px(8.0))
                            .when(i > 0, |row| row.border_t_1().border_color(p.hairline))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(2.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_medium()
                                                    .text_color(p.text)
                                                    .child(tr.label),
                                            )
                                            .child(
                                                div()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(10.5))
                                                    .text_color(p.text_muted)
                                                    .child(format!("{}f", tr.duration_frames)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.text_muted)
                                            .truncate()
                                            .child(tr.summary),
                                    ),
                            )
                            .child(
                                borderless_trigger(
                                    SharedString::from(format!("kit-tr-{i}")),
                                    false,
                                    p,
                                )
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_chat_with_specialist(
                                        AgentId::new("motion"),
                                        Some(prompt.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(div().text_size(px(11.5)).child("Apply")),
                            )
                    }),
                )),
        )
}

fn render_video_categories(p: Palette, cx: &mut Context<StudioApp>) -> Div {
    div()
        .v_flex()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(14.0))
                .font_semibold()
                .text_color(p.text)
                .child("21st.dev/community/video Search-First Catalog"),
        )
        .children(TWENTY_FIRST_VIDEO_CATEGORIES.iter().enumerate().map(|(i, cat)| {
            let prompt = format!(
                "Search 21st.dev/community/video for {} ({}) and adapt a clean component into our Remotion v4 scene using our studio palette.",
                cat.label, cat.slug
            );
            card_surface(p)
                .p(px(15.0))
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(14.0))
                .child(
                    div()
                        .v_flex()
                        .gap(px(4.0))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_medium()
                                .text_color(p.text)
                                .child(cat.label),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.text_secondary)
                                .child(cat.examples.join(" \u{00b7} ")),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(11.0))
                                .text_color(p.text_muted)
                                .child(format!("21st search: {}", cat.search_query)),
                        ),
                )
                .child(
                    subtle_button(SharedString::from(format!("cat21-use-{i}")), p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_chat_with_specialist(
                                AgentId::new("forge"),
                                Some(prompt.clone()),
                                window,
                                cx,
                            );
                        }))
                        .child("Use with Forge"),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn the_flow_card_says_when_paid_video_is_off() {
        if let Some(date) = VEO_SHUT_DOWN {
            let text = flow_card_text();
            assert!(text.contains(date) && !text.contains("approval"), "{text}");
        }
    }

    #[::core::prelude::v1::test]
    fn style_pack_profiles_huashu_pairings_and_hex_color_parser_align() {
        let packs = editorial_style_packs();
        assert_eq!(packs.len(), STYLE_PACK_PROFILES.len());
        for (idx, pack) in packs.iter().enumerate() {
            let profile = style_pack_profile_label(idx);
            assert_ne!(profile, "");
            let fallback = Palette::dark().dot_blue;
            let parsed = parse_hex_color(&pack.palette.accent, fallback);
            assert_ne!(parsed, hsla(0.0, 0.0, 0.0, 0.0));
            let prompt = format_style_pack_chat_prompt(profile, pack);
            assert!(prompt.contains("Huashu Motion"));
            assert!(prompt.contains("Huashu Art Motion"));
            assert!(prompt.contains("Huashu Design"));
            assert!(prompt.contains("Remotion"));
            assert!(prompt.contains("FFrames"));
            assert!(prompt.contains(&pack.huashu_pairing.motion_template));
            assert!(prompt.contains(&pack.huashu_pairing.art_style_id));
            assert!(prompt.contains(&pack.huashu_pairing.design_specimen));
            assert!(!prompt.contains('\u{2013}') && !prompt.contains('\u{2014}'));
        }
        let fallback = Palette::dark().dot_blue;
        assert_eq!(parse_hex_color("invalid", fallback), fallback);
    }

    #[::core::prelude::v1::test]
    fn sculta_badges_use_only_cached_readiness_and_safe_versions() {
        let p = Palette::dark();
        let snap = SpecializedDoctorSnapshot::default();
        assert_eq!(
            sculta_badge(snap.sculta.as_ref(), p),
            ("Checking...".into(), p.dot_blue)
        );
        let mut report = crate::doctor::sample_sculta();
        assert_eq!(
            sculta_badge(Some(&report), p),
            ("Ready v0.4.7".into(), p.dot_green)
        );
        report.version = Some("/var/home/test/private/sculta".into());
        assert_eq!(sculta_badge(Some(&report), p).0, "Ready");
        report.ready = false;
        assert_eq!(
            sculta_badge(Some(&report), p),
            ("Optional Install".into(), p.dot_amber)
        );
    }

    #[::core::prelude::v1::test]
    fn huashu_badges_recommendation_heading_and_host_path_sanitization_are_clean() {
        let p = Palette::dark();
        assert_eq!(huashu_engine_badge(None, true, p).0, "Checking...");
        assert_eq!(huashu_engine_badge(None, false, p).0, "Probe Failed");
        assert_eq!(huashu_engine_badge(Some(true), false, p).0, "Ready");
        assert_eq!(huashu_engine_badge(Some(false), false, p).0, "Needs Setup");

        assert_eq!(
            nuwa_darwin_combined_badge(None, Some(true), true, p).0,
            "Checking..."
        );
        assert_eq!(
            nuwa_darwin_combined_badge(None, Some(true), false, p).0,
            "Probe Failed"
        );
        assert_eq!(
            nuwa_darwin_combined_badge(Some(true), Some(true), false, p).0,
            "Ready"
        );
        assert_eq!(
            nuwa_darwin_combined_badge(Some(true), Some(false), false, p).0,
            "Partial (1/2)"
        );
        assert_eq!(
            nuwa_darwin_combined_badge(Some(false), Some(false), false, p).0,
            "Needs Setup"
        );

        assert_eq!(
            recommendation_banner_heading(false, VideoEngineKind::HuashuMotion),
            "All-in-One Creation Suite: Hybrid Director (Huashu \u{00b7} Remotion \u{00b7} 21st.dev \u{00b7} FFrames \u{00b7} Cinema)"
        );
        assert_eq!(
            recommendation_banner_heading(true, VideoEngineKind::Hybrid),
            "All-in-One Creation Suite: Hybrid Director (Huashu \u{00b7} Remotion \u{00b7} 21st.dev \u{00b7} FFrames \u{00b7} Cinema)"
        );
        let default_sub = recommendation_banner_subtitle(false, "ignored");
        assert!(default_sub.contains("Remotion + 21st.dev"));
        assert!(default_sub.contains("Huashu Motion alpha overlays"));
        assert!(default_sub.contains("Design Brain anti-slop gates"));
        assert!(!default_sub.contains('\u{2013}') && !default_sub.contains('\u{2014}'));
        assert_eq!(
            recommendation_banner_heading(true, VideoEngineKind::FFrames),
            "Recommended Lane: FFrames (Rust)"
        );
        assert_eq!(
            recommendation_banner_heading(true, VideoEngineKind::TalkingHead),
            "Recommended Lane: Talking-Head / FFmpeg"
        );

        let leaked = "Venv Python not found at `/var/home/editor/Desktop/Clipnic Studio/bin/python`; key=/home/alice/x.";
        let sanitized = sanitize_host_paths(leaked);
        assert!(!sanitized.contains("/var/home/"));
        assert!(!sanitized.contains("editor"));
        assert!(!sanitized.contains("/home/alice"));

        let fallback_rep = LayaDecisionEngine::offline_fallback_only().doctor();
        let footer = format_laya_footer_note(Some(&fallback_rep));
        assert_eq!(
            footer,
            "CPU fallback active \u{00b7} local router weights optional"
        );
        assert!(!footer.contains("/var/home/"));
        assert!(!footer.contains("/home/"));

        let lic = remotion_license_summary(
            "Remotion source-available licence: verify company-licence threshold at https://www.remotion.dev/license before commercial team production.",
        );
        assert!(!lic.contains("https://"));
        assert!(!lic.contains("licence"));
        assert!(lic.contains("license"));

        let probing = format_huashu_design_specimens_line(None, true);
        assert!(probing.contains("Probing specimens..."));
        assert!(!probing.contains("95"));

        let unprobed = format_huashu_design_specimens_line(None, false);
        assert!(unprobed.starts_with("MIT-safe specimens"));
        assert!(!unprobed.contains("95"));

        let zero = format_huashu_design_specimens_line(Some(0), false);
        assert_eq!(
            zero,
            "0 specimens detected \u{00b7} Editable PPTX/PDF \u{00b7} design_lint"
        );
        assert!(!zero.contains("95"));

        let populated = format_huashu_design_specimens_line(Some(95), false);
        assert_eq!(
            populated,
            "95 MIT-safe specimens \u{00b7} Editable PPTX/PDF \u{00b7} design_lint"
        );
    }
}
