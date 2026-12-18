---
type: "note"
title: "Huashu Art Motion Engine Overview"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["engine", "huashu-art-motion", "canvas", "explainer", "src-18"]
---

# Huashu Art Motion Engine Overview

**Answer first:** Use `alchaincyf/huashu-art-motion` (`src-18`, pinned `v1.3.2` at commit `ca7faa69ef7fd4e811a097ed4363d04810767157`) for painterly or fine-art HTML5 Canvas films, editorial explainers (Kurzgesagt, Vox, RSA whiteboard, 3Blue1Brown, finance charts), and alpha-transparent motion overlays backed by automated anti-slideshow QA. Use [[wiki/engines/fframes]] for ultra-fast native Rust SVG/Skia graphics, and [[wiki/engines/remotion]] for React or 21st.dev SaaS UI demos ([[wiki/governance/engine-selection-matrix]]).

## Pinned Local Runtime (`src-18`)
- **Upstream repository clone:** `~/.local/share/clipnic/engines/huashu-art-motion` pinned to commit `ca7faa69ef7fd4e811a097ed4363d04810767157` (`v1.3.2`).
- **Isolated Python environment:** `~/.local/share/clipnic/venvs/huashu-suite` managed via `uv` with Playwright and Pillow, sharing `~/.local/share/clipnic/node/huashu-node-modules` and reusing the host Chromium cache at `~/.cache/ms-playwright/chromium-1255`.
- **Execution boundary:** Always run Chromium rendering inside kernel isolation (`bwrap --unshare-net --die-with-parent` or `podman --network=none --read-only`) with `HOME`, `XDG_RUNTIME_DIR`, `WAYLAND_DISPLAY`, and `DISPLAY` stripped ([[wiki/huashu-art-motion/asset-licensing-and-security]]).

## Rendering Contract (`scripts/engine/render.py`)
1. Starts an in-process localhost `ThreadingTCPServer` bound to `127.0.0.1:0`, serving `scripts/engine/` plus strictly allowlisted spec assets localized by `spec_assets.localize(...)`.
2. Launches headless Chromium via Playwright with `--disable-web-security --enable-gpu-rasterization --ignore-gpu-blocklist`.
3. Steps deterministic frame timestamps by calling `await window.prepare(t); window.renderFrame(t)` and captures lossless PNG frames through `window.__canvas.toDataURL('image/png')`.
4. Fails with a non-zero exit code on any `pageerror` or `console.error`, preventing silent broken frames.

## Dual-Track Architecture
| Track | Entrypoint | Best For | Key Capabilities |
|---|---|---|---|
| **Open-Field Track** | `index.html?render=1[&film=<name>]` or `--solo <id>` | Custom HTML5 Canvas art films, painterly scenes, long-scroll worlds, bespoke choreography | 20 shared JS libraries in `scripts/engine/lib/` (`brush.js`, `camera.js`, `chart.js`, `collage.js`, `diagram.js`, `finish.js`, `fonts.js`, `kit.js`, `media.js`, `medium.js`, `motion.js`, `paint.js`, `palettes.js`, `post.js`, `render.js`, `rig.js`, `toon.js`, `typo.js`, `ui.js`, `util.js`) plus `three.min.js` |
| **Rail Track** | `--spec clip.json` -> `clip.html?render=1` | Repeatable parameterized explainer modules and alpha overlays | Validated against `clip_schema.json`; 8 named themes (`paper`, `poster`, `ink`, `navy`, `bauhaus`, `snow`, `wood`, `chalk`); 4 finish presets (`clean`, `soft`, `film`, `punch`); `safe` zones; optional `--alpha` ProRes 4444 `.mov`; 1s GOP H.264 default; single clip duration capped at `<= 8s` before warning |

## Storyboard-First `--stills` Lock
- Always inspect keyframe stills before rendering full video by running `render.py` with `--stills 0.5,2,4` (skips video encode and writes PNG stills directly).
- Require both human review and blind `Lens` visual approval ([[wiki/craft/anti-slop-video-rules]]) on the stills before spending compute on a full multi-second render.

## Mini-Brain Navigation
- [[wiki/huashu-art-motion/art-style-recipes]]: 53 art styles (36 implemented styles and 17 research prototypes).
- [[wiki/huashu-art-motion/explainer-grammars]]: All 8 Canvas explainer grammars (plus Open-Field `y6_presenter_explainer` reference) with documentary timeline and procedural diagram mappings.
- [[wiki/huashu-art-motion/anti-slideshow-qa-gates]]: Upstream Python/Playwright QA gates and Clipnic's native Rust+FFmpeg `AntiSlideshowReport`.
- [[wiki/huashu-art-motion/asset-licensing-and-security]]: MIT scope, 4 non-MIT blocked asset groups, SHA-256 manifest verification, and sandbox rules.
- Governance links: [[wiki/governance/video-repo-catalog]], [[wiki/governance/engine-selection-matrix]], [[wiki/governance/licensing-matrix]].
