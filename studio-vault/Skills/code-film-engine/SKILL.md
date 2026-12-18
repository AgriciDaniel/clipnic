---
name: "code-film-engine"
category: "motion"
engine: "all"
status: "active"
updated: "2026-12-14"
keywords: ["code-film", "code-film-engine", "huashu-motion", "huashu-art-motion", "gsap", "canvas", "fframes", "remotion", "motion-video"]
description: "Unified sandboxed code-film entrypoint prioritizing Huashu Best One (huashu-motion GSAP launch films and huashu-art-motion painterly/Canvas explainers) ahead of FFrames Rust and Remotion + 21st.dev."
---

# code-film-engine

Unified sandboxed code-film entrypoint for Clipnic. **Huashu Best One** is the primary default for programmable films, ahead of FFrames Rust and Remotion + 21st.dev.

## Primary Entrypoint Order
1. **Commercial Launch Films, Product Showcases, and GSAP Studio Motion (`huashu-motion`):**
   - Route to `Skills/huashu-launch-film/SKILL.md` (`[[Workflows/WF-26-huashu-launch-film]]`).
   - Engine: `node ~/.local/share/clipnic/engines/huashu-motion/cli/om.js` (single-file `index.html`, paused GSAP 3.14.2 timelines, Three.js r186, Draw-on-Frame `om studio`, `om check`, `om qa --sheet`, and `--transparent` alpha overlays).
2. **Painterly Art Films, Art-History Transfers, and 9-Grammar Canvas Explainers (`huashu-art-motion`):**
   - Route Open-Field 53-style Canvas films to `Skills/huashu-art-motion-director/SKILL.md` and Rail Track `<= 8s` explainers to `Skills/huashu-explainer-composer/SKILL.md`.
   - Engine: `~/.local/share/clipnic/venvs/huashu-suite/bin/python` running `~/.local/share/clipnic/engines/huashu-art-motion/scripts/engine/render.py` plus mandatory `Skills/huashu-anti-slideshow-qa/SKILL.md` gates (`storyboard_lint.py`, `clip_lint.py`, `qa.py`, `subzone_gate.py`, `film_gate.py`, `deliver.py --verify`).
3. **High-Throughput Native Rust Motion (`fframes`):**
   - Route to `Skills/fframes-studio/SKILL.md` when batch throughput (>30x faster than Chromium), Vulkan Skia shaders, or deterministic Rust SVG rendering outweighs HTML/GSAP/Canvas craft.
4. **React / Tailwind UI Component Tours (`remotion-21st`):**
   - Route to `Skills/remotion-21st-video/SKILL.md` when reusing existing React/Tailwind codebases or `21st.dev/community/video` blocks (verify Remotion company license first).

## Mandatory Sandbox and QA Invariants
- Run every headless Chromium / Playwright code-film check and render inside `bwrap --unshare-net` or `podman --network=none --read-only` with `PLAYWRIGHT_BROWSERS_PATH=~/.cache/ms-playwright`, `HOME` and `XDG_RUNTIME_DIR` stripped, and zero external network fetches in composition code.
- Reserve standalone ad-hoc HTML renders strictly for quick offline sketches (`Skills/huashu-design/SKILL.md` for structured prototypes, decks, infographics, and App Store shots).

## Reference Notes
- [[wiki/governance/engine-selection-matrix]]
- [[wiki/huashu-art-motion/huashu-launch-films]]
- [[wiki/huashu-art-motion/huashu-overview]]
- [[Workflows/WF-26-huashu-launch-film]]
