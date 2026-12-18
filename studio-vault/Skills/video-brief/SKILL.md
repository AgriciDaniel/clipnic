---
name: "video-brief"
category: "editorial"
engine: "all"
status: "active"
updated: "2026-12-15"
keywords: ["video-brief", "brief", "project-spec", "acceptance-criteria", "engine-choice", "pre-production"]
description: "Define target viewer, core promise, format/aspect ratio, Huashu Best One primary engine choice, and frozen acceptance criteria in PROJECT.md before production."
---

# video-brief

Define target viewer, core promise, format/aspect ratio, engine choice, and falsifiable acceptance criteria in `PROJECT.md` before writing timelines, recording footage, or editing scenes.

## Required `PROJECT.md` Fields
1. **Viewer and Core Promise:** Exact target audience, single takeaway, and hook within the first 3 seconds.
2. **Format and Duration:** Aspect ratio (`16:9`, `9:16`, `1:1`, or deck/App Store pixel specs), target runtime or slide count, and frame rate (`30` or `60` fps).
3. **Engine Choice (Tier 1 Huashu Best One default first; see `Skills/engine-router/SKILL.md`):**
   - `huashu-motion` (Tier 1 default: 30s-60s GSAP product launch films, showcases, `--transparent` overlays)
   - `huashu-art-motion` (Tier 1 default: 53-style painterly HTML5 Canvas films and 9-grammar Rail Track explainers)
   - `huashu-design` (Tier 1 default: HTML-native prototypes, UI mockups, vector PDF / Route A or B editable PPTX decks, infographics, App Store shots)
   - `talking-head` (recorded camera/screen footage via `vh-polish` and Maxine NIMs one at a time)
   - `fframes` (high-throughput Rust SVG/Skia kinetic motion and shaders)
   - `remotion-21st` (React/Tailwind SaaS tours and `21st.dev/community/video` blocks)
   - `hybrid` (All-in-One Shot-by-Shot Hybrid Director via `/hybrid-directors-cut` and `[[Workflows/WF-30-hybrid-directors-cut.md|WF-30]]`, one style from `work/STYLE.md`, the fewest engines that serve it, on one `vh-edl` timeline)
4. **Frozen Acceptance Criteria:** Falsifiable pass/fail gates (such as `clipnic director validate` 0 anti-slop violations, `om check` 0 errors + 5-item binary audit, `film_gate.py` GREEN/YELLOW + `deliver.py --verify`, `design_lint.py` 0 red flags + `polish-log.md`, `-14.0 LUFS` audio master, and blind `Lens` `CriticVerdict: ship`).
5. **Rights and Privacy Scope:** Cleared brand/product assets, `AssetRightsRecord` requirements, and confirmation of zero non-MIT upstream likeness or PolyForm Shield demo sticker reuse.

## Design Brain Real Carrier and Zero-Ornament Rule
Every `PROJECT.md` brief must satisfy [[Design Craft/techniques/art-direction-and-visual-assets.md|Art Direction and Visual Assets]] Rules #1 and #3 and [[Design Craft/SLOP-BANLIST.md|Slop Banlist]] before any storyboard or render begins:
- **Real Carrier Inventory (`$0`-first ladder):** Name the exact real visual carrier for every planned beat (`RealFootage`, `RealProductCapture`, `Real21stUiComponent`, `$0` `agy` `CinemaHeroPlate`, Tier 0 open archive, `RealDataGraphic`, `IntentionalKineticType`, or `MixedMediaCutaway`) and answer "What real object, product, or data is this beat a picture of?" with a concrete noun.
- **Zero-ornament hard ban:** Explicitly forbid synthetic sine waves, unprompted floating 3D cards in empty grey rooms, particle fields, purple/indigo glow gradients, and placeholder diagrams.
- **Films of three or more generated shots:** plan with `docs/LEAD_GUIDE.md` (`work/STYLE.md`, `work/storyboard.json`, optional `work/SOUND.md`), validate with `clipnic director validate`, then `clipnic produce start`. One visual world per film, with the fewest engines that serve it.

## Reference Notes
- [[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director and Optics]]
- [[Skills/hybrid-directors-cut/SKILL.md|hybrid-directors-cut]]
- [[Workflows/WF-30-hybrid-directors-cut.md|WF-30 Hybrid Director's Cut]]
- [[wiki/governance/engine-selection-matrix]]
- [[Workflows/WF-26-huashu-launch-film.md|WF-26 Huashu Launch Film]]
- [[Workflows/WF-27-huashu-design-visuals.md|WF-27 Huashu Design Visuals]]
- [[wiki/huashu-art-motion/huashu-launch-films]]
- [[wiki/huashu-design/huashu-design-overview]]
