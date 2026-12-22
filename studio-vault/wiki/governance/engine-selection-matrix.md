---
type: "note"
title: "Video Engine Selection Matrix"
created: "2026-12-14"
updated: "2026-12-22"
status: "active"
confidence: "practitioner"
tags: ["governance", "routing", "deliverable"]
---

# Video Engine Selection Matrix

**Answer first:** Lock **one visual world per film** in `work/STYLE.md` and use **the fewest engines that serve it**. When a film genuinely spans different carriers (such as real footage plus transparent titles), use the **Shot-by-Shot Hybrid Director Orchestration Layer** (`/hybrid-directors-cut`, `WF-30`, `clipnic director {init, optics-presets, validate, plan-shots, assemble}`) to assemble them on one `vh-edl` timeline.

## Orchestration Layer: Shot-by-Shot Hybrid Director (`WF-30`, `/hybrid-directors-cut`)
Choose engines to serve one coherent visual world in `work/STYLE.md`, never to show off multiple tools (`[[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director and Optics]]`, `[[Skills/hybrid-directors-cut/SKILL.md|hybrid-directors-cut]]`, `[[Workflows/WF-30-hybrid-directors-cut.md|WF-30]]`):

| Layer Rule | Requirement | Enforcement |
|---|---|---|
| **One Visual World, Fewest Engines** | Define one shared visual world in `work/STYLE.md` (fonts, palette, wordmark, motion feel, what to avoid) and use the fewest engines that serve the storyboard. Add a second engine only when a shot's real carrier requires it. | Every shot agent receives `work/STYLE.md` whole; final check flags style drift across shots |
| **Design Brain Real Carrier Gate (`src-13`)** | Every shot declares a concrete `VisualCarrierKind` (`RealFootage`, `RealProductCapture`, `Real21stUiComponent`, `CinemaHeroPlate`, `RealDataGraphic`, `IntentionalKineticType`, `MixedMediaCutaway`) and 1-sentence `design_brain_justification` | Hard-rejects missing `carrier_source_path`, synthetic sine waves, floating 3D cards in empty grey rooms, particle fields, purple gradients, neon glow, and placeholder diagrams |
| **Physical `CameraOpticsSpec` & `$0`-First Ladder** | Lock `camera_body`, `lens_mm`, `aperture`, one of 11 mechanical `camera_motion` presets, `lighting_world`, and `mixed_media_pass`; source real footage -> real UI capture -> `$0` `agy` plate -> Tier 0 archives before an imported clip made elsewhere from an offline Google Flow plan (`src-14`, `src-20`) | `clipnic director plan-shots` compiles native optics prompts/curves per engine; `clipnic director assemble` builds one `vh-edl` `work/timeline.json` |

## Tier 1: Main Creation Suite (Huashu Best One)
All Tier 1 creation engines share the locally hardened English-upgraded runtime under `~/.local/share/clipnic/engines/`, unified Python venv `~/.local/share/clipnic/venvs/huashu-suite/`, and shared Node tree `~/.local/share/clipnic/node/huashu-node-modules/`.

| Need | Engine | Why | Primary Tradeoff |
|---|---|---|---|
| Commercial 30s-60s product launch films and 3D hero reveals | `huashu-motion` (`huashu-launch-film`, `src-28`) | Single-HTML paused GSAP 3.14.2 + `three.js` r186 + 20 motion languages + Point-at-the-Frame via Draw-on-Frame + `studio_look_at_shot` | Sandboxed offline render; exclude bean Huashu likeness; never register `music-v1` tracks with Content ID |
| Painterly art films, editorial motion, 8 Canvas explainer grammars | `huashu-art-motion` (`src-18`) | Dual-Track Open-Field vs Rail Track, 53 art styles (36 implemented + 17 prototypes), 8 Canvas explainer grammars (+ Open-Field presenter ref), `--stills` lock, anti-slideshow QA gates | Sandboxed Playwright Chromium (`bwrap`/`podman --network=none`); exclude non-MIT bundled character/font assets |
| Standalone HTML prototypes, UI mockups, editable PPTX/PDF decks, infographics, App Store shots | `huashu-design` (`src-30`) | 100 style specimens, 7 Narrow Bridges, `design_lint.py` floors, Route A (`export_deck_pptx.mjs`) & Route B (`pptx_from_rendered.py`) PPTX, vector PDF, `appstore_render.py`, `offline.py` | Exclude PolyForm Shield XHS stickers (`xhs/_kit/stickers/`); enforce SSRF/public-HTTPS checks on `ref_board.py` and trusted origins on `offline.py` |

## Tier 2: Core Video, Audio, and Specialist Production Engines

| Need | Engine | Why | Primary Tradeoff |
|---|---|---|---|
| Talking-head / webcam / screen edit | `talking-head` (`vh-polish`) | Native FFmpeg + Maxine NIMs + `-14.0 LUFS` + Parakeet (`src-06`, `src-07`) | Maxine NIMs must run one at a time |
| Screen-recording tutorial rough cut + Smart Zooms | `screen-recording-sous-chef` (`vh-transcript` + `ClipKeyframe`, `src-21`) | 35ms/50ms padded cuts, 20ms crossfades, flub pruning, Smart Zooms in `ClipKeyframe`, reviewable via `studio_timeline_suggest` | Requires clean Parakeet word timestamps and human accept step |
| Dimensioned product model, CAD turntable, or blueprint | [[wiki/engines/sculta]] (src-32), [[Workflows/WF-31-sculta-3d-asset-to-film.md]] | Strict GLB export, CPU quad preview, SVG drawing, and zero-GPU `render-video` MP4 (`duration * fps <= 600`) | External GPL-3.0-or-later process only. Path 1 outputs silent CAD MP4 via FFmpeg `libx264`; Path 2 animates `scene.glb` in `huashu-motion` or Remotion |
| Fast motion graphics, kinetic type, shaders, data | `fframes` (Rust, `src-04`) | >30x faster native Rust + Skia Vulkan / tiny-skia + MIT licence | SVG/Skia model, not HTML/CSS DOM |
| SaaS product demos, React UI mockups, `21st` video | `remotion-21st` (`src-01`, `src-05`) | Direct reuse of `21st.dev/community/video` + React/Tailwind + Zod | Slower Chromium render; check Remotion licence (`src-03`) |
| Local procedural sound design, stings, and audio critic | `earshot` (`src-22`) | 100% local CPU procedural SFX (922 `make` sounds, 252 film bank sounds, 99 cookbook recipes) + optional CLAP/AST `describe` | Install strictly from pinned GitHub commit (never PyPI `earshot`) |
| Generative cinema B-roll and hero video shots | `google-flow` (`src-14`) | Deterministic offline preflight (`flow_project.py`, `flow_studio.py`, `review_clip.py`, `lint_vault.py`) then import of a clip that a person makes in Google Flow or elsewhere | Clipnic's paid Veo call is switched off: Google shut its model down on 22 October 2026, so Clipnic refuses it and nothing is charged. Credits in Google Flow are the person's own to spend |
| Reference video forensics + original motion remake | `rea-video` + `reanimate` SSIM loop (`src-15`, `src-16`) | Decomposes reference beats into fenced `VIDEO.md`, then iterates Huashu/FFrames/Remotion via `motion-diff-strip.png` | Must never copy copyrighted logos, text, or frames verbatim |
| Mathematical LaTeX / Haskell SVG morphing (rare) | `reanimate/reanimate` Haskell (`src-17`, opt-in) | BSD-3-Clause Haskell SVG/LaTeX primitives | ~3 GB GHC/LaTeX footprint and slow cold builds; default to Rust `FFrames` |
| Archival documentary assembly + multi-scene pacing | `documentary-scene-director` + `hybrid` (`src-19`, `src-20`) | Tier 0 zero-key open archives (`Wikimedia`/`Archive.org`/`NASA`/`Mixkit`), VOICE/MUSIC/SOUNDS lanes, `studio_look_at_shot` | Requires `ATTRIBUTIONS.md` + `AssetRightsRecord` on every archival asset |
| Talking-head + animated lower thirds / callouts | `hybrid` (`vh-edl` overlay) | Combines authentic speaker with crisp alpha motion graphics | Requires matched fps and audio clock sync |

## Governance and Meta-Skill Lanes

| Need | Engine | Why | Primary Tradeoff |
|---|---|---|---|
| Auditing, benchmarking, and evolving `SKILL.md` files | `darwin-skill` (`src-31`) | `darwin.py check|pair|tally`, E0-E3 evidence ladder, 5 approval gates, Immutable Zone, blind tool-stripped judges, `screenshot.mjs` result cards | Keep/revert requires E2 isolated behavioral runs; never edit Immutable Zone silently |
| Distilling filmmaker / creator craft into director skills | `nuwa-skill` (`nuwa-director-distiller`, `src-29`) | 6-dimensional research + blind prior + holdout exam + explicit epistemic limits | Mandatory human diff approval before promoting into `Skills/`; zero auto-promotion of web text |
| Fast System-1 routing / rough-cut triage / injection pre-screen | `laya` CPU-only venv (`laya-calibrated-decisions`, `src-27`) | Single-pass calibrated probabilities (`0.85` routing, `0.92` rough-cut tier, `0.95` local draft) + `laya.evals` ECE/Brier | Zero standing authority; opt-in 850 MB weights (check with `clipnic laya status`); never sole security boundary |
| YouTube research, teleprompter & 16:9 thumbnail brief prep | `youtube-pro` local-first ref (`src-26`) | Evidence-grounded YouTube analytics, script teleprompter, and 16:9 thumbnail packaging | Keys strictly server-side or injected at run time; keep reference repo read-only |

## Related References
- [[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director's Cut, Real Carriers, and Physical Camera Optics]]
- [[Skills/hybrid-directors-cut/SKILL.md|hybrid-directors-cut Skill]]
- [[Workflows/WF-30-hybrid-directors-cut.md|WF-30 Hybrid Director's Cut]]
- [[wiki/governance/video-repo-catalog|Unified Video Production Repo Catalog]]
- [[wiki/governance/licensing-matrix|Video Engine Licensing and Security Matrix]]
- [[wiki/huashu-art-motion/huashu-launch-films|Huashu Launch Films]]
- [[wiki/huashu-art-motion/huashu-overview|Huashu Art Motion Overview]]
- [[wiki/huashu-design/huashu-design-overview|Huashu Design Overview]]
- [[wiki/huashu-design/design-lint-and-exporters|Huashu Design Lint and Exporters]]
- [[wiki/governance/darwin-skill-evolution|Darwin Skill Behavioral Evolution]]
- [[wiki/governance/nuwa-cognitive-distillation|Nuwa 6-Dimensional Cognitive Distillation]]
- [[wiki/governance/laya-calibrated-decisions|Laya Calibrated System-1 Decisions]]
- [[wiki/craft/earshot-agent-sound-design|Earshot Local Agent Sound Design]]
- [[wiki/engines/rea-video-forensics|rea-video Reference Forensics]]
- [[wiki/engines/reanimate-haskell-svg|Reanimate Haskell SVG Engine (Opt-In)]]
- [[wiki/craft/visual-directing-and-shot-grammar|Visual Directing and Shot Grammar]]
