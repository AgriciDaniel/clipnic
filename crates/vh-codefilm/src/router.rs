use serde::{Deserialize, Serialize};
use vh_core::VideoEngineKind;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProductionIntent {
    pub has_live_camera_or_screen: bool,
    pub needs_talking_head_polish: bool,
    pub needs_react_ui_mockups_or_21st: bool,
    pub needs_high_speed_vector_or_shader_motion: bool,
    pub needs_alpha_overlays_over_footage: bool,
    pub target_fps: u32,
    pub prompt_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineRecommendation {
    pub engine: VideoEngineKind,
    pub rationale: String,
    pub tradeoffs: Vec<String>,
    pub required_tools: Vec<String>,
    pub recommended_specialists: Vec<String>,
}

/// Deterministic engine selection rubric elevating Huashu Best One as Clipnic's
/// primary creation suite while keeping talking-head, `Remotion+21st`, and `FFrames` lanes crisp.
pub struct EngineRouter;

impl EngineRouter {
    pub fn recommend(intent: &ProductionIntent) -> EngineRecommendation {
        let prompt = intent.prompt_summary.to_ascii_lowercase();

        let mentions_talking_head = prompt.contains("talking head")
            || prompt.contains("talking-head")
            || prompt.contains("eye contact")
            || prompt.contains("voice polish")
            || prompt.contains("lufs")
            || prompt.contains("cam ")
            || prompt.ends_with(" cam")
            || prompt == "cam"
            || prompt.contains("live camera")
            || prompt.contains("screen recording");

        let mentions_explicit_remotion = prompt.contains("remotion")
            || prompt.contains("21st")
            || prompt.contains("react")
            || prompt.contains("tailwind")
            || prompt.contains("saas")
            || prompt.contains("workspace tour");

        let mentions_explicit_fframes = prompt.contains("fframes")
            || prompt.contains("svgr!")
            || prompt.contains("svgr")
            || prompt.contains("rust svg")
            || prompt.contains("rust/svg")
            || prompt.contains("skia")
            || prompt.contains("shader");

        let mentions_huashu_design = prompt.contains("huashu-design")
            || prompt.contains("huashu_design")
            || prompt.contains("huashu design")
            || prompt.contains("html prototype")
            || prompt.contains("ui mockup")
            || prompt.contains("pptx")
            || prompt.contains("pdf deck")
            || prompt.contains("pitch deck")
            || prompt.contains("deck")
            || prompt.contains("slides")
            || prompt.contains("infographic")
            || prompt.contains("app store")
            || prompt.contains("app-store")
            || prompt.contains("appstore")
            || prompt.contains("xhs")
            || prompt.contains("style specimen");

        let mentions_huashu_art = prompt.contains("huashu-art")
            || prompt.contains("huashu_art")
            || prompt.contains("huashu art")
            || prompt.contains("painterly")
            || prompt.contains("art-history")
            || prompt.contains("art history")
            || prompt.contains("canvas explainer")
            || prompt.contains("explainer")
            || prompt.contains("3b1b")
            || prompt.contains("3blue1brown")
            || prompt.contains("kurzgesagt")
            || prompt.contains("vox")
            || prompt.contains("whiteboard")
            || prompt.contains("finance chart")
            || prompt.contains("finance-chart")
            || prompt.contains("storytime")
            || prompt.contains("ink wash")
            || prompt.contains("watercolor")
            || prompt.contains("ukiyo")
            || prompt.contains("postimp");

        let mentions_huashu_motion = prompt.contains("huashu-motion")
            || prompt.contains("huashu_motion")
            || prompt.contains("huashu motion")
            || prompt.contains("launch film")
            || prompt.contains("launch-film")
            || prompt.contains("studio motion")
            || prompt.contains("gsap")
            || prompt.contains("kinetic promo")
            || prompt.contains("brand film")
            || prompt.contains("alpha overlay")
            || prompt.contains("alpha-overlay")
            || prompt.contains("om studio");

        let wants_live = intent.has_live_camera_or_screen
            || intent.needs_talking_head_polish
            || mentions_talking_head;
        let wants_remotion = intent.needs_react_ui_mockups_or_21st || mentions_explicit_remotion;
        let wants_fframes =
            intent.needs_high_speed_vector_or_shader_motion || mentions_explicit_fframes;

        let words: Vec<_> = prompt.split(|c: char| !c.is_ascii_alphanumeric()).collect();
        let modeling = words
            .iter()
            .any(|word| matches!(*word, "sculta" | "glb" | "cad" | "stl" | "stp"))
            || prompt.contains(".step")
            || (words.contains(&"step")
                && (intent
                    .prompt_summary
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|w| w == "STEP")
                    || prompt.contains("step file")
                    || prompt.contains("step export")))
            || ((words.contains(&"3d") || words.contains(&"parametric"))
                && words.iter().any(|word| {
                    matches!(
                        *word,
                        "model"
                            | "models"
                            | "modeling"
                            | "prop"
                            | "props"
                            | "enclosure"
                            | "enclosures"
                            | "gear"
                            | "gears"
                            | "mesh"
                            | "meshes"
                            | "asset"
                            | "assets"
                            | "object"
                            | "objects"
                            | "part"
                            | "parts"
                    )
                }));
        if modeling && !wants_remotion && !wants_fframes {
            let live = intent.has_live_camera_or_screen
                || intent.needs_talking_head_polish
                || (mentions_talking_head
                    && ![
                        "no talking",
                        "without talking",
                        "without live talking",
                        "no live talking",
                    ]
                    .iter()
                    .any(|phrase| prompt.contains(phrase)))
                || intent.needs_alpha_overlays_over_footage
                || (prompt.contains("live footage")
                    && !prompt.contains("without live footage")
                    && !prompt.contains("no live footage"))
                || prompt.contains("live video");
            let mut required_tools = vec!["sculta".to_owned(), "node/huashu-motion".to_owned()];
            if live {
                required_tools.push("ffmpeg".to_owned());
            }
            return EngineRecommendation {
                engine: if live { VideoEngineKind::Hybrid } else { VideoEngineKind::HuashuMotion },
                rationale: "Run Sculta out-of-process to generate a watertight .glb for Huashu Motion (three.js r186).".to_owned(),
                tradeoffs: vec!["Sculta requires a separate GPL-3.0-or-later external binary. Strict checks can reject non-manifold geometry.".to_owned()],
                required_tools,
                recommended_specialists: vec!["Forge".to_owned(), "Dash".to_owned()],
            };
        }

        if wants_live
            && (intent.needs_alpha_overlays_over_footage
                || wants_remotion
                || wants_fframes
                || mentions_huashu_motion
                || mentions_huashu_art)
        {
            return EngineRecommendation {
                engine: VideoEngineKind::Hybrid,
                rationale: "Combines talking-head /video-polish base footage with transparent Huashu Motion, FFrames, or Remotion+21st.dev graphic overlays composited in vh-edl.".to_owned(),
                tradeoffs: vec![
                    "Requires matching frame rates and exact audio clock sync between base footage and motion overlays.".to_owned(),
                    "Two render stages (overlay alpha pass + vh-edl composite), verified via full decode and blind Design Brain critic.".to_owned(),
                ],
                required_tools: vec![
                    "ffmpeg".to_owned(),
                    if wants_remotion {
                        "node/pnpm/remotion".to_owned()
                    } else if wants_fframes {
                        "cargo-fframes".to_owned()
                    } else {
                        "node/huashu-motion".to_owned()
                    },
                ],
                recommended_specialists: vec![
                    "Atlas".to_owned(),
                    "Echo".to_owned(),
                    "Dash".to_owned(),
                    "Forge".to_owned(),
                    "Lens".to_owned(),
                    "Scout".to_owned(),
                ],
            };
        }

        if wants_live {
            return EngineRecommendation {
                engine: VideoEngineKind::TalkingHead,
                rationale: "Direct talking-head or screen-recording finish using Daniel's maintained /video-polish chain (-0.5 semitone, 2026-11-16 Voice EQ, -14.0 LUFS stereo master, Maxine NIMs on demand, Parakeet 2x42 captions, ready ones/ export).".to_owned(),
                tradeoffs: vec![
                    "Run Maxine Eye Contact and Studio Voice NIMs strictly one at a time and stop containers immediately after.".to_owned(),
                ],
                required_tools: vec!["ffmpeg".to_owned(), "ffprobe".to_owned()],
                recommended_specialists: vec![
                    "Vega".to_owned(),
                    "Echo".to_owned(),
                    "Lumen".to_owned(),
                    "Lens".to_owned(),
                    "Scout".to_owned(),
                ],
            };
        }

        if mentions_huashu_design && !wants_remotion {
            return EngineRecommendation {
                engine: VideoEngineKind::HuashuDesign,
                rationale: "Primary Huashu Best One HTML-native visual engine for prototypes, UI mockups, editable PPTX/PDF decks, infographics, and App Store shots with 100 style specimens and design_lint.py QA.".to_owned(),
                tradeoffs: vec![
                    "Outputs static HTML visuals, slides, PDF/PPTX decks, and App Store shots rather than timeline video; hand off motion beats to Huashu Motion.".to_owned(),
                    "Offline by default: remote ref_board URLs are SSRF-guarded and offline bundling requires explicit origin allowlists.".to_owned(),
                ],
                required_tools: vec![
                    "python3 (huashu-suite)".to_owned(),
                    "node (huashu-node-modules)".to_owned(),
                    "playwright-chromium".to_owned(),
                ],
                recommended_specialists: vec![
                    "Pixel".to_owned(),
                    "Dash".to_owned(),
                    "Lens".to_owned(),
                    "Scout".to_owned(),
                ],
            };
        }

        if mentions_huashu_art {
            return EngineRecommendation {
                engine: VideoEngineKind::HuashuArtMotion,
                rationale: "Primary Huashu Best One painterly and Canvas explainer engine spanning 53 art-history styles and 8 explainer grammars (3b1b, Kurzgesagt, Vox, whiteboard, finance chart, storytime) with anti-slideshow QA gates.".to_owned(),
                tradeoffs: vec![
                    "Headless Chromium Canvas capture runs inside bwrap/podman with network disabled; render preview stills before full clip passes.".to_owned(),
                    "Non-MIT demo character packs are hard-blocked by the Rust asset allowlist.".to_owned(),
                ],
                required_tools: vec![
                    "python3 (huashu-suite)".to_owned(),
                    "playwright-chromium".to_owned(),
                    "ffmpeg".to_owned(),
                ],
                recommended_specialists: vec![
                    "Dash".to_owned(),
                    "Forge".to_owned(),
                    "Lyra".to_owned(),
                    "Lens".to_owned(),
                    "Scout".to_owned(),
                ],
            };
        }

        if wants_remotion {
            return EngineRecommendation {
                engine: VideoEngineKind::Remotion21st,
                rationale: "Best fit for explicit React/Tailwind SaaS workspace tours and reusable 21st.dev/community/video blocks with Zod-typed inputProps.".to_owned(),
                tradeoffs: vec![
                    "Headless Chromium rendering is slower than Rust FFrames; mitigate with 10-frame smoke renders and pulled stills before full export.".to_owned(),
                    "Verify Remotion source-available company licence (remotion.dev/license) before commercial team production.".to_owned(),
                ],
                required_tools: vec![
                    "node".to_owned(),
                    "pnpm".to_owned(),
                    "chromium".to_owned(),
                    "21st CLI".to_owned(),
                ],
                recommended_specialists: vec![
                    "Milo".to_owned(),
                    "Dash".to_owned(),
                    "Forge".to_owned(),
                    "Pixel".to_owned(),
                    "Lens".to_owned(),
                    "Scout".to_owned(),
                ],
            };
        }

        if wants_fframes {
            return EngineRecommendation {
                engine: VideoEngineKind::FFrames,
                rationale: "Native Rust svgr! + Skia Vulkan GPU / tiny-skia CPU rendering for explicit deterministic Rust/SVG/shader motion renders with built-in agent contact sheets.".to_owned(),
                tradeoffs: vec![
                    "SVG/Skia scene model does not render arbitrary HTML/CSS DOM layouts; use Huashu Motion or Remotion + 21st.dev when HTML/CSS or React layouts are required.".to_owned(),
                    "First sandbox compile downloads/builds fframes crates; subsequent iterations recompile rapidly.".to_owned(),
                ],
                required_tools: vec![
                    "cargo".to_owned(),
                    "cargo-fframes".to_owned(),
                    "ffmpeg".to_owned(),
                ],
                recommended_specialists: vec![
                    "Milo".to_owned(),
                    "Dash".to_owned(),
                    "Forge".to_owned(),
                    "Echo".to_owned(),
                    "Lens".to_owned(),
                    "Scout".to_owned(),
                ],
            };
        }

        EngineRecommendation {
            engine: VideoEngineKind::HuashuMotion,
            rationale: "Primary Huashu Best One HTML + GSAP studio motion engine for launch films, kinetic promos, brand films, alpha overlays, and general motion video with Draw-on-Frame review and beat-synced audio.".to_owned(),
            tradeoffs: vec![
                "Runs offline with project-local OM_HOME and SwiftShader fallback; cloud voice/review scripts stay disabled unless explicitly opted in.".to_owned(),
                "For painterly art-history styles or 3b1b/Kurzgesagt explainers, use Huashu Art Motion; for static decks/mockups, use Huashu Design.".to_owned(),
            ],
            required_tools: vec![
                "node".to_owned(),
                "huashu-motion (om.js)".to_owned(),
                "playwright-chromium".to_owned(),
                "ffmpeg".to_owned(),
            ],
            recommended_specialists: vec![
                "Dash".to_owned(),
                "Forge".to_owned(),
                "Echo".to_owned(),
                "Lens".to_owned(),
                "Scout".to_owned(),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sculta_assets_route_to_motion_or_hybrid() {
        for prompt in [
            "3D modeling",
            "CAD without live talking-head footage",
            "parametric enclosure",
            "3D gears",
            "CAD",
            "STEP",
            "GLB",
            "STL",
            "Sculta",
        ] {
            for live in [false, true] {
                let result = EngineRouter::recommend(&ProductionIntent {
                    prompt_summary: prompt.into(),
                    has_live_camera_or_screen: live,
                    ..Default::default()
                });
                assert_eq!(
                    result.engine,
                    if live {
                        VideoEngineKind::Hybrid
                    } else {
                        VideoEngineKind::HuashuMotion
                    }
                );
                assert!(result.required_tools.iter().any(|t| t == "sculta"));
                assert!(result.rationale.contains("three.js r186"));
            }
        }
        let route = |prompt: &str| {
            EngineRouter::recommend(&ProductionIntent {
                prompt_summary: prompt.into(),
                ..Default::default()
            })
        };
        assert_eq!(
            route("Sculta over talking-head footage").engine,
            VideoEngineKind::Hybrid
        );
        assert!(
            !route("step by step academy tour")
                .required_tools
                .iter()
                .any(|t| t == "sculta")
        );
        // Substring false-positive guard: "3D particle intro" must not match "part".
        assert!(
            !route("3D particle intro")
                .required_tools
                .iter()
                .any(|t| t == "sculta")
        );
        // Explicit Remotion and FFrames requests take precedence over Sculta modeling heuristics.
        assert_eq!(
            route("Remotion 3D model tour").engine,
            VideoEngineKind::Remotion21st
        );
        assert_eq!(
            route("FFrames 3D mesh shader").engine,
            VideoEngineKind::FFrames
        );
    }

    #[test]
    fn huashu_motion_is_primary_default_for_launch_films_and_general_motion() {
        let general = EngineRouter::recommend(&ProductionIntent {
            prompt_summary: "Create a crisp product launch film with kinetic promo graphics"
                .to_owned(),
            ..Default::default()
        });
        assert_eq!(general.engine, VideoEngineKind::HuashuMotion);

        let alpha = EngineRouter::recommend(&ProductionIntent {
            prompt_summary: "Render a transparent alpha overlay title card in GSAP".to_owned(),
            ..Default::default()
        });
        assert_eq!(alpha.engine, VideoEngineKind::HuashuMotion);

        let empty = EngineRouter::recommend(&ProductionIntent::default());
        assert_eq!(empty.engine, VideoEngineKind::HuashuMotion);
    }

    #[test]
    fn huashu_art_motion_handles_painterly_and_canvas_explainers() {
        for prompt in [
            "Painterly watercolor animation of neural networks",
            "Make a 3b1b style math explainer on attention",
            "Kurzgesagt style system explainer on caching",
            "Whiteboard finance chart storytime breakdown",
        ] {
            let rec = EngineRouter::recommend(&ProductionIntent {
                prompt_summary: prompt.to_owned(),
                ..Default::default()
            });
            assert_eq!(
                rec.engine,
                VideoEngineKind::HuashuArtMotion,
                "prompt={prompt}"
            );
        }
    }

    #[test]
    fn huashu_design_handles_decks_prototypes_infographics_and_appstore() {
        for prompt in [
            "Build an HTML prototype and UI mockup for the launch page",
            "Create an editable PPTX pitch deck with 10 slides",
            "Design an infographic and App Store screenshots",
        ] {
            let rec = EngineRouter::recommend(&ProductionIntent {
                prompt_summary: prompt.to_owned(),
                ..Default::default()
            });
            assert_eq!(rec.engine, VideoEngineKind::HuashuDesign, "prompt={prompt}");
        }
    }

    #[test]
    fn explicit_remotion_fframes_talking_head_and_hybrid_still_route_cleanly() {
        let rem = EngineRouter::recommend(&ProductionIntent {
            prompt_summary: "Build a React Tailwind Remotion SaaS workspace tour with 21st.dev"
                .to_owned(),
            ..Default::default()
        });
        assert_eq!(rem.engine, VideoEngineKind::Remotion21st);

        let ff = EngineRouter::recommend(&ProductionIntent {
            prompt_summary: "Deterministic Rust svgr! FFrames shader render".to_owned(),
            ..Default::default()
        });
        assert_eq!(ff.engine, VideoEngineKind::FFrames);

        let th = EngineRouter::recommend(&ProductionIntent {
            has_live_camera_or_screen: true,
            prompt_summary: "Polish my talking head camera footage to -14 LUFS".to_owned(),
            ..Default::default()
        });
        assert_eq!(th.engine, VideoEngineKind::TalkingHead);

        let hyb = EngineRouter::recommend(&ProductionIntent {
            has_live_camera_or_screen: true,
            needs_alpha_overlays_over_footage: true,
            prompt_summary: "Talking head with animated lower third alpha overlays".to_owned(),
            ..Default::default()
        });
        assert_eq!(hyb.engine, VideoEngineKind::Hybrid);
    }
}
