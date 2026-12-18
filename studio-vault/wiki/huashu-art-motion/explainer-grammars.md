---
type: "note"
title: "Huashu Art Motion Explainer Grammars"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["huashu-art-motion", "explainer", "grammars", "motion-design", "src-18"]
---

# Huashu Art Motion Explainer Grammars

**Answer first:** Map every explainer shot to one of the 8 Canvas explainer grammars in `scripts/engine/clips/` and `scripts/engine/examples/` (plus the Open-Field-only `y6_presenter_explainer` reference pattern in `references/animation-grammars/`, `src-18`). Use the Rail Track (`--spec clip.json` -> `clip.html?render=1`) for repeatable `<= 8s` explainer beats and alpha overlays, and the Open-Field Track for custom multi-beat compositions.

## The 8 Canvas Explainer Grammars (`src-18`)

| ID | Style Grammar | Motion Signature and Engine Primitives | Track / Upstream Reference |
|---|---|---|---|
| `y1_kurzgesagt` | Kurzgesagt flat science | Crisp geometric silhouettes, color-coded systems, logarithmic scale zooms (`camera.js`, `motion.js`) | Rail Track and Open-Field |
| `y2_vox` | Vox editorial paper and archive collage | 12fps stepped paper/photo cutouts layered under smooth 60fps camera travel (`collage.js`, `camera.js`) | Rail Track and Open-Field |
| `y3_whiteboard` | RSA-style whiteboard drawing | Progressive stroke drawing, lateral camera pans, and structural overview pull-outs | Rail Track and Open-Field (exclude non-MIT `strokes.js`) |
| `y4_storytime` | Reaction close-ups and narrative beats | 24fps beat/reaction frame library paired with 60fps camera punch-ins and holds | Open-Field and Rail Track (use original artwork only) |
| `y5_kinetic_type` | Beat-synced kinetic typography | Rhythm-locked headline choreography (`typo.js`, `motion.js`), strict `<= 8` tokens per shot | Rail Track and Open-Field |
| `t1_3b1b` | 3Blue1Brown visual math and mechanism transforms | Smooth topological transforms (`MO.smooth`), procedural nodes and arrows (`diagram.js` `DG`), equation/state morphs | Rail Track and Open-Field |
| `t2_keynote_ui` | Keynote / Apple UI showcase | Full-bleed UI screenshots, frosted-glass layers, focus highlights and pulses (`ui.js`; example `t2_fullbleed_pulse.json`) | Rail Track (`--spec`) |
| `t3_finance_chart` | Axes-first finance and data charts | Axes establish first, bars/lines animate to exact timed cues (`chart.js`; example `scripts/engine/examples/t3_finance_chart.json`) | Rail Track (`--spec`) |

### Open-Field Presenter Reference (`y6_presenter_explainer`)
Upstream also documents `y6_presenter_explainer` (presenter card, timeline callouts, and structured documentary breakdown) via a reference snapshot at `scripts/engine/reference_films/spacex/spacex_lin/` (`references/animation-grammars/y6_presenter_explainer.md`), with no parameterized clip runner in `scripts/engine/clips/`. Author presenter breakdowns on the Open-Field Track or composite `--alpha` overlays via `vh-edl`.

### Verified `t3_finance_chart` Reference Spec (`src-18`)
`scripts/engine/examples/t3_finance_chart.json` demonstrates the canonical Rail Track contract:
- **Canvas and cadence:** `7s` duration (under the `<= 8s` single-clip cap), `30fps`, `1920x1080`, `theme: "paper"`.
- **Data payload:** Nvidia FY2021-FY2025 revenue bars (`16.68..130.50` $B) with a `"7.8x"` highlight callout.
- **Choreographed cues:** 4 explicit timed cues at `0.3s`, `1.7s`, `2.7s`, and `4.4s` so the chart builds rhythmically rather than appearing as a static slide.

## Documentary Timelines and Procedural Diagrams
Two frequent Clipnic explainer patterns map cleanly onto the 8 Canvas explainer grammars (and the Open-Field presenter reference):
- **Documentary Timeline:** Use `y2_vox` on the Rail Track when stepping through archival cutouts, headlines, and dated markers at 12fps over a smooth camera pan; use `y6_presenter_explainer` on the Open-Field Track (or as `--alpha` ProRes 4444 overlays on a talking-head cut) when anchoring timeline milestones beside a presenter.
- **Procedural Diagram:** Use `t1_3b1b` driven by `scripts/engine/lib/diagram.js` (`DG`) and `motion.js` (`MO.smooth`) when visualizing architecture, pipelines, or causal state machines so nodes transform continuously instead of cutting between boxed slides.

## Rail Track Authoring Rules
1. Validate every `clip.json` against `clip_schema.json` using `clip_lint.py` before rendering ([[wiki/huashu-art-motion/anti-slideshow-qa-gates]]).
2. Choose one of the 8 named themes (`paper`, `poster`, `ink`, `navy`, `bauhaus`, `snow`, `wood`, `chalk`) and 4 finish presets (`clean`, `soft`, `film`, `punch`).
3. Respect `safe` zones and keep all essential text/legends above the `y >= 920` subtitle band at 1080p.
4. Cap single-clip specs at `<= 8s`; split longer stories into multi-clip sequences assembled in `vh-edl`.
5. Pass `--alpha` for ProRes 4444 `.mov` exports when layering explainers over talking-head footage ([[wiki/governance/engine-selection-matrix]]); otherwise use the default 1s GOP H.264 MP4 output.

See also: [[wiki/huashu-art-motion/huashu-overview]], [[wiki/huashu-art-motion/art-style-recipes]], [[wiki/huashu-art-motion/asset-licensing-and-security]].
