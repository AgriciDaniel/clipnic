---
type: "note"
title: "Huashu Art Motion Asset Licensing and Security"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["huashu-art-motion", "licensing", "security", "sandbox", "src-18"]
---

# Huashu Art Motion Asset Licensing and Security

**Answer first:** The upstream MIT license (`Copyright (c) 2026 alchaincyf`, `src-18`) covers code and documentation ONLY. Four bundled asset groups carry non-MIT licenses or third-party likeness rights and are strictly blocked from shipping or reuse in Clipnic projects ([[wiki/governance/licensing-matrix]]). Every render must also run offline inside a stripped kernel sandbox after static scanning.

## MIT Scope vs Blocked Non-MIT Assets (`src-18`)

| Bundled Path / Asset Group | Upstream Rights / License | Clipnic Policy |
|---|---|---|
| Engine code, scripts, and docs (`scripts/engine/*.py`, `scripts/engine/lib/*.js`, `references/`) | MIT (`Copyright (c) 2026 alchaincyf`) | Permitted under MIT attribution at pinned commit `ca7faa69ef7fd4e811a097ed4363d04810767157` |
| **1. Huashu likeness and character frames** (`scripts/engine/demos/_shared/hero/`, `scripts/engine/demos/long_scroll/frames/`, `assets/角色/花叔形象_对比.jpg`, overview/showcase GIFs) | Creator personal likeness and portrait rights (non-MIT) | **BLOCKED:** Never reuse, reference-trace, or ship in any Clipnic project |
| **2. Clawd showcase GIFs** (`assets/showcase/clawd-*.gif`) | Likeness rights belong to Anthropic (non-MIT) | **BLOCKED:** Never reuse or embed in Clipnic demos or outputs |
| **3. Bundled 43 WOFF fonts** (`scripts/engine/lib/fonts/*.woff`) | SIL OFL 1.1 (`OFL.txt`, `LICENSES.md`, Reserved Font Names) | **RESTRICTED / BLOCKED BY DEFAULT:** Do not ship silently under MIT; substitute cleared project fonts or log explicit OFL 1.1 attribution and RFN compliance in `AssetRightsRecord` |
| **4. Chinese stroke-order data** (`scripts/engine/reference_films/spacex/spacex_wb/assets/strokes.js`) | Arphic Public License (`ARPHICPL.TXT`) | **BLOCKED BY DEFAULT:** Exclude from whiteboard renders unless explicitly cleared and attributed |

## Supply-Chain Pinning and Manifest Verification
1. Pin the upstream engine clone at `~/.local/share/clipnic/engines/huashu-art-motion` to commit `ca7faa69ef7fd4e811a097ed4363d04810767157` (`v1.3.2`).
2. Verify repository integrity against `release-manifest.json` (`schema_version: 1`, tracking 520 paths mapped to SHA-256 digests) by running `scripts/check_release.py` before first use and after any update.
3. Rely on `render.py`'s localhost `ThreadingTCPServer` (`127.0.0.1:0`) and `spec_assets.localize(...)` allowlist so Chromium can only read `scripts/engine/` plus explicitly declared project assets.
4. Log a mandatory `AssetRightsRecord` for every external image, font, audio clip, icon, or dataset localized into a scene or `clip.json` before rendering.

## Kernel Isolation and Untrusted Source Scanning
Because headless Chromium runs with `--disable-web-security` to read local canvas assets, host isolation is mandatory:
- **Primary sandbox:** Launch `render.py` inside `bwrap --unshare-net --die-with-parent` (read-only engine mount, writable project output directory only).
- **Container fallback:** Run inside `podman --network=none --read-only` if `bwrap` is unavailable.
- **Environment scrubbing:** Strip `HOME`, `XDG_RUNTIME_DIR`, `WAYLAND_DISPLAY`, and `DISPLAY` from the child environment so neither Playwright nor rendered JS can reach host key stores, sockets, or desktop sessions.
- **Static CaMeL scan:** Run `scan_untrusted_source_tree` across all `.py`, `.html`, `.htm`, and `.js` files in any custom scene, imported template, or updated engine checkout before executing `render.py`.

See also: [[wiki/huashu-art-motion/huashu-overview]], [[wiki/huashu-art-motion/anti-slideshow-qa-gates]], [[wiki/governance/video-repo-catalog]].
