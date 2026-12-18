---
type: "note"
title: "Huashu Motion Commercial Launch Films"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["engine", "huashu-motion", "launch-film", "gsap", "src-28"]
---

# Huashu Motion Commercial Launch Films

**Answer first:** Use `alchaincyf/huashu-motion` (`src-28`, `v0.6.1`, MIT core code, pinned commit `eae3d7ff7195b03eba2c386e9c5f163696abc28e`) for macro 30s-60s commercial product-launch films authored as a single `index.html` with paused GSAP 3.14.2 timelines (`window.__timelines[<id>]`) and three.js r186 scenes. Pair it with `[[wiki/huashu-art-motion/huashu-overview]]` for painterly fine-art canvas films, and run every Node/Chromium pass inside an offline kernel sandbox.

## Pinned Local Runtime and Stack (`src-28`)
- **Upstream clone:** `~/.local/share/clipnic/engines/huashu-motion` pinned to commit `eae3d7ff7195b03eba2c386e9c5f163696abc28e` (`v0.6.1`).
- **Core runtime:** `om` CLI backed by `Node >=22`, headless Chromium, and FFmpeg.
- **Scene primitives:**
  - Single-file `index.html` driving paused GSAP 3.14.2 timelines registered on `window.__timelines[<id>]` for deterministic frame stepping.
  - `three.js r186` (MIT) for 3D product hero objects and camera sweeps.
  - 27 bundled SIL OFL 1.1 fonts (log explicit OFL 1.1 attribution and Reserved Font Name compliance in `AssetRightsRecord` whenever shipped).
  - 12 upstream starter templates (11 synced locally; `storytime` excluded for non-MIT likeness): `blank`, `finance-chart`, `keynote-ui`, `kinetic-type`, `kurzgesagt`, `math-3b1b`, `object-3d`, `talking-head`, `ui-space`, `vox-collage`, `whiteboard`.
  - 20 motion languages mapped to shot grammar and editorial pacing (`[[wiki/craft/visual-directing-and-shot-grammar]]`).

## Sandbox and Licensing Boundaries
- **Kernel sandbox required:** Execute all Chromium and Node render steps inside `bwrap --unshare-net` or `podman --network=none --read-only` with `HOME` and `XDG_RUNTIME_DIR` stripped (`[[wiki/huashu-art-motion/asset-licensing-and-security]]`).
- **Blocked non-MIT assets:** Exclude the non-MIT "bean Huashu" cartoon likeness across `toon.js`, the `storytime` template, and upstream demo films. Never reuse, trace, or ship those likeness assets in Clipnic projects (`[[wiki/governance/licensing-matrix]]`).
- **Client signature hygiene:** Disable the automatic `"Made with huashu-motion"` end-card or watermark by setting `data-om-signature="off"` on commercial client masters unless the client explicitly asks to retain it.

## 9-Step Macro Launch Film Pipeline
1. **Harvest real product material:** Run `om learn` and `om grab` on approved product screens, assets, and copy so every shot stays grounded in real UI and hardware.
2. **Explore visual direction:** Produce 3 distinct direction keyframes and extract verified palette tokens with `om swatch`.
3. **Lock `treatment.md`:** Author a rhythm sheet, beat map, and 4 key stills locking pacing, shot scale, and camera intent (`[[wiki/craft/visual-directing-and-shot-grammar]]`).
4. **Build the hardest shot first:** Scaffold with `om new` and prove the most technically demanding hero shot before spending time on connective shots.
5. **Static check and contact sheet:** Run `om check` (must pass with `0` errors), capture `om still` keyframes, and generate a 4 fps contact sheet via `om qa --sheet`.
6. **Build the audio bed:** Mix ducked background music at `-18 LUFS` with SFX accents at `-8 dB`, then normalize the final master to `-14.0 LUFS` in `vh-polish`.
7. **Interactive "Point at the Frame" refinement:** Bridge upstream visual review into Clipnic using **Draw-on-Frame** (`Arrow`, `Box`, `Circle`, `Pin` annotated frames) paired with `studio_look_at_shot`, mirroring the native `om studio` -> `C` + click -> `om inbox` -> `om look <id>` -> minimal targeted edit via `om set` -> `om done` loop.
8. **Render and anti-slideshow QA:** Run `om render` inside the offline sandbox and verify motion density, readability, and safe bands against `[[wiki/huashu-art-motion/anti-slideshow-qa-gates]]`.
9. **Blind review and promotion:** Pass blind `Lens` visual QC (`CriticVerdict: ship`) and complete `Scout` SHA-256 verification before promoting the master to delivery.

## Royalty-Free Music Catalog Rules (`music/catalog.json`, `music/LICENSE.md`)
- **On-demand catalog (zero `.mp3` in git):** 11 CC0-style AI-generated instrumental tracks hosted on GitHub Release `music-v1` and fetched on demand via `om music build`:
  `warm-luminance`, `forward-motion`, `forward-drive`, `calm-tech`, `bright-step`, `grand-reveal`, `gentle-story`, `city-groove`, `focus-minimal`, `playful-spark`, `wide-horizon`.
- **No warranty against third-party claims:** Tracks are provided as-is with no warranty against third-party audio similarity or automated Content ID claims.
- **Strict Content ID registration ban:** It is strictly forbidden to register any catalog track, or any video containing it, with YouTube Content ID or music collecting societies.
- **Mandatory rights ledger entry:** Every use of a catalog track must record exact track name, SHA-256 digest, and `music/LICENSE.md` terms in `AssetRightsRecord`.

## Related Notes
- [[wiki/huashu-art-motion/huashu-overview]]
- [[wiki/huashu-art-motion/anti-slideshow-qa-gates]]
- [[wiki/huashu-art-motion/asset-licensing-and-security]]
- [[wiki/craft/visual-directing-and-shot-grammar]]
- [[wiki/governance/video-repo-catalog]]
- [[wiki/governance/licensing-matrix]]
