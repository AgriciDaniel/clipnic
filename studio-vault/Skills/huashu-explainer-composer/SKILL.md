---
name: "huashu-explainer-composer"
category: "explainer"
engine: "huashu-art-motion"
status: "active"
updated: "2026-12-14"
keywords: ["huashu-explainer-composer", "huashu-art-motion", "explainer", "painterly-explainer", "kurzgesagt", "3b1b", "vox", "whiteboard", "finance-chart", "storytime", "kinetic-type", "keynote-ui"]
description: "Compose schema-validated huashu-art-motion Rail Track explainer clips and ProRes 4444 alpha overlays across all 8 Canvas explainer grammars (plus Open-Field y6 presenter reference) using clip_lint.py, render.py --spec, and concat_shots.py."
---

# huashu-explainer-composer

Compose parameterized explainer clips, data visuals, procedural diagrams, and ProRes 4444 alpha overlays on `alchaincyf/huashu-art-motion` (`src-18`, `v1.3.2`, MIT, pinned commit `ca7faa69ef7fd4e811a097ed4363d04810767157`) Rail Track (`--spec clip.json` -> `clip.html?render=1`) across all 8 Canvas explainer grammars (plus the Open-Field-only `y6_presenter_explainer` reference pattern).

## Runtime Environment
Keep `$HAM` strictly read-only; copy `$HAM/scripts/engine` to `<project>/engine/` when rendering project shots:

```bash
export HAM="$HOME/.local/share/clipnic/engines/huashu-art-motion"
export PY="$HOME/.local/share/clipnic/venvs/huashu-suite/bin/python"
export PLAYWRIGHT_BROWSERS_PATH="$HOME/.cache/ms-playwright"
```

## Grammar Routing (`src-18`)
Select at most 2 explainer grammars per film sharing one `"theme"` (see [[wiki/huashu-art-motion/explainer-grammars]] and `$HAM/references/09-explainer-grammars.md`):
1. `y1_kurzgesagt`: Flat science explainers with logarithmic scale zooms.
2. `y2_vox`: Editorial paper and archive collage (12 fps stepped elements + smooth camera); default Rail Track choice for documentary timelines.
3. `y3_whiteboard`: RSA-style whiteboard drawing, lateral pans, and overview pull-outs (exclude non-MIT Arphic `scripts/engine/reference_films/spacex/spacex_wb/assets/strokes.js`).
4. `y4_storytime`: Reaction close-ups and narrative beat progression (24 fps original frame library + 60 fps camera; exclude non-MIT Huashu likeness frames).
5. `y5_kinetic_type`: Beat-synced kinetic typography capped at `<= 8` tokens per shot.
6. `y6_presenter_explainer`: Presenter explainer, documentary timeline, and procedural breakdown card (upstream ships reference snapshot `scripts/engine/reference_films/spacex/spacex_lin/` without a parameterized clip runner; build original Open-Field scenes or `--alpha` overlays).
7. `t1_3b1b`: 3Blue1Brown visual math and mechanism transforms (`MO.smooth`, `diagram.js` `DG`); default choice for procedural diagrams.
8. `t2_keynote_ui`: Full-bleed UI showcases with frosted glass and pulse callouts (reference `scripts/engine/examples/t2_fullbleed_pulse.json`).
9. `t3_finance_chart`: Axes-first finance and data charts (reference `scripts/engine/examples/t3_finance_chart.json`: 7s, 30 fps, 1920x1080, `theme: "paper"`, 4 timed cues at `0.3s, 1.7s, 2.7s, 4.4s`).

## Execution Procedure
1. **Author `clip.json`:** Borrow JSON schema structure (never demo copy) from `$HAM/scripts/engine/examples/<grammar>.json`. Pick one of the 8 named themes (`paper`, `poster`, `ink`, `navy`, `bauhaus`, `snow`, `wood`, `chalk`) and optional top-level `finish` (`clean`, `soft`, `film`, `punch`). Configure safe zones (`y < 920` at 1080p) and cap each single clip at `<= 8s` (split longer beats across shots).
   - **Silent config trap:** Snap-push requires `{"data": {"camera": "snap"}}` inside top-level `data`. Placing `"camera"` at spec root or inside a cue's `data` is caught by `clip_lint.py` and otherwise silently does nothing.
2. **Clear and localize assets:** Verify zero blocked upstream assets (Huashu likeness in `demos/_shared/hero/`, `demos/long_scroll/frames/`, `assets/characters/`; Clawd GIFs `assets/showcase/clawd-*.gif`; unattributed SIL OFL fonts in `scripts/engine/lib/fonts/`; Arphic `strokes.js`). Log `AssetRightsRecord` for every custom media file and allowlist paths via `scripts/engine/spec_assets.py` (`spec_assets.localize(...)`, `[[wiki/huashu-art-motion/asset-licensing-and-security]]`).
3. **Run pre-render lints and static scan:** Execute `scan_untrusted_source_tree` on `.py/.html/.htm/.js` files, then lint storyboard and clip spec against `scripts/engine/clip_schema.json`:
   ```bash
   "$PY" "$HAM/scripts/storyboard_lint.py" <project>/storyboard.md [--script <project>/script.txt]
   "$PY" "$HAM/scripts/clip_lint.py" <project>/shots/shot_01.json --strict
   ```
   Resolve every red and strict-yellow error before rendering.
4. **Render `--stills`, layout audit, and shot clips inside sandbox (`scripts/engine/render.py`):** Run inside `bwrap --unshare-net --die-with-parent` (or `podman --network=none --read-only`) with `HOME`, `XDG_RUNTIME_DIR`, `WAYLAND_DISPLAY`, and `DISPLAY` stripped. Fail non-zero on any `pageerror` or `console.error`:
   ```bash
   # Preview stills and layout audit
   "$PY" <project>/engine/render.py --spec <project>/shots/shot_01.json --stills 0.5,2,4 --out <project>/stills/shot_01
   "$PY" <project>/engine/render.py --spec <project>/shots/shot_01.json --audit

   # Render 30fps MP4 shot (or pass --alpha for ProRes 4444 .mov overlay)
   "$PY" <project>/engine/render.py --spec <project>/shots/shot_01.json --fps 30 --out <project>/shots/shot_01.mp4 [--alpha]
   ```
5. **Approve stills and assemble multi-shot film:** Obtain human plus blind `Lens` sign-off on `--stills` PNGs ([[wiki/craft/anti-slop-video-rules]]). Assemble hard-cut shot sequences deterministically via `concat_shots.py` (never `ffmpeg -safe 0`), or composite `--alpha` overlays in `vh-edl`:
   ```bash
   "$PY" "$HAM/scripts/concat_shots.py" <project>/shots --out <project>/final.mp4 [--audio <project>/narration.wav]
   ```
6. **Hand off to QA:** Run `Skills/huashu-anti-slideshow-qa/SKILL.md` (`qa.py --spec`, `subzone_gate.py`, `film_gate.py`, `AntiSlideshowReport`, `deliver.py` -> `deliver.py --verify`) before delivery.

## Reference Notes
- [[wiki/huashu-art-motion/huashu-overview]]
- [[wiki/huashu-art-motion/explainer-grammars]]
- [[wiki/huashu-art-motion/anti-slideshow-qa-gates]]
- [[wiki/huashu-art-motion/asset-licensing-and-security]]
- [[wiki/governance/engine-selection-matrix]]
