---
name: "engine-router"
category: "orchestration"
engine: "all"
status: "active"
updated: "2026-12-15"
keywords: ["engine-router", "routing", "engine-selection", "huashu-motion", "huashu-art-motion", "huashu-design", "nuwa-skill", "darwin-skill", "fframes", "remotion", "talking-head", "hybrid"]
description: "Route deterministically across Tier 1 Huashu Best One (huashu-motion, huashu-art-motion, huashu-design, plus nuwa-skill and darwin-skill meta-skills), Talking-Head (/video-polish), FFrames (Rust), Remotion + 21st.dev (React), and Hybrid alpha compositing."
---

# engine-router

Route every Clipnic production request deterministically. Lock **one visual world per film** in `work/STYLE.md` and pick **the fewest engines that serve it**. When a film genuinely spans different carriers (for example real app footage plus transparent kinetic overlays), route through the **Shot-by-Shot Hybrid Director** (`/hybrid-directors-cut`, `Skills/hybrid-directors-cut/SKILL.md`, `[[Workflows/WF-30-hybrid-directors-cut.md|WF-30]]`) on one `vh-edl` timeline. For single-lane jobs, stay in one engine.

## Design Brain Real Carrier and Zero-Ornament Rule
Before committing to an engine route, enforce [[Design Craft/techniques/art-direction-and-visual-assets.md|Art Direction and Visual Assets]] Rules #1 and #3 and [[Design Craft/SLOP-BANLIST.md|Slop Banlist]]:
- **Every beat needs a real visual carrier:** Inventory real footage, real product UI captures, real `21st.dev` components, real data, or `$0` directed cinema plates before writing code.
- **Zero-ornament hard ban:** Reject any route or storyboard proposing synthetic sine waves, unprompted floating 3D cards in empty grey rooms, particle fields, purple/indigo glow gradients, or placeholder diagrams.
- **One visual world, fewest engines:** Every film locks one visual world in `work/STYLE.md` (palette, type, wordmark, motion feel) and uses the fewest engines that serve it. Never mix engines just for variety; switch engines only when a shot's real carrier requires it.

## Tier 1: Huashu Best One (Primary Main Creation Default)
- **Commercial Launch Films, Product Showcases, GSAP Motion, and Transparent Overlays:** Choose `huashu-motion` (`Skills/huashu-launch-film/SKILL.md`, `[[Workflows/WF-26-huashu-launch-film]]`, `node ~/.local/share/clipnic/engines/huashu-motion/cli/om.js`). Default for 30s-60s editable HTML + GSAP + Three.js launch films, beat-synced promos, Draw-on-Frame `om studio` iteration, and `--transparent` ProRes 4444 / WebM overlays.
- **Painterly Art Films, Art-History Transfers, Long-Scrolls, and 9-Grammar Canvas Explainers:** Choose `huashu-art-motion` (`Skills/huashu-art-motion-director/SKILL.md` for Open-Field 53-style Canvas films, `Skills/huashu-explainer-composer/SKILL.md` for Rail Track `<= 8s` explainers across `y1_kurzgesagt`, `y2_vox`, `y3_whiteboard`, `y4_storytime`, `y5_kinetic_type`, `y6_presenter_explainer`, `t1_3b1b`, `t2_keynote_ui`, `t3_finance_chart`, verified via `Skills/huashu-anti-slideshow-qa/SKILL.md`).
- **HTML-Native Visuals, Editable PPTX / Vector PDF Decks, Prototypes, Infographics, and App Store Shots:** Choose `huashu-design` (`Skills/huashu-design/SKILL.md`, `[[Workflows/WF-27-huashu-design-visuals]]`, 100 style specimens, 7 Narrow Bridges, `design_lint.py`, `offline.py`, Route A/B PPTX and PDF exporters, `appstore_render.py`).
- **Meta-Skills (Creator Distillation and Skill Evolution):**
  - Distill a filmmaker, editor, YouTube creator, or public thinker into a holdout-validated advisory persona skill -> `nuwa-skill` (`Skills/nuwa-director-distiller/SKILL.md`, `[[Workflows/WF-28-nuwa-persona-distiller]]`).
  - Audit, benchmark, or evolve any `SKILL.md` via E0-E3 blind-judged behavioral runs -> `darwin-skill` (`Skills/darwin-skill/SKILL.md`, `[[Workflows/WF-29-darwin-skill-evolution]]`).

## Tier 2: Recorded Footage, High-Throughput Rust Renders, React UI Tours, and Hybrid
- **Talking-Head / Screen Recording:** Choose `talking-head` (`vh-polish`, NVIDIA Maxine Eye Contact and Studio Voice NIMs one at a time, Parakeet 2x42 captions, `-14.0 LUFS` master).
- **High-Throughput Kinetic Type, Shaders, Procedural Data Visuals, or 3D SVG (when native Rust speed >30x over headless Chromium is required):** Choose `fframes` (MIT, native Rust, Vulkan Skia GPU / tiny-skia CPU, built-in contact sheets; `Skills/fframes-studio/SKILL.md`).
- **React / Tailwind SaaS Product Tours or `21st.dev/community/video` Component Blocks:** Choose `remotion-21st` (search `21st.dev/community/video` first, Zod `inputProps`, `<OffthreadVideo>`, `<TransitionSeries>`, check Remotion company license; `Skills/remotion-21st-video/SKILL.md`).
- **Talking-Head + Motion Graphics / Lower Thirds / Callouts:** Choose `hybrid` (render transparent ProRes 4444 `.mov` alpha overlay first in `huashu-motion --transparent` or `huashu-art-motion --alpha`, or in FFrames/Remotion when required, and composite over talking-head footage in `vh-edl`).

## Reference Notes
- [[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director and Optics]]
- [[Skills/hybrid-directors-cut/SKILL.md|hybrid-directors-cut]]
- [[Workflows/WF-30-hybrid-directors-cut.md|WF-30 Hybrid Director's Cut]]
- [[wiki/governance/engine-selection-matrix]]
- [[wiki/huashu-art-motion/huashu-launch-films]]
- [[wiki/huashu-art-motion/huashu-overview]]
- [[wiki/huashu-design/huashu-design-overview]]
- [[wiki/governance/nuwa-cognitive-distillation]]
- [[wiki/governance/darwin-skill-evolution]]
