---
type: "note"
title: "Huashu Design Overview (HTML-Native Visuals, Decks, and Prototypes)"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["engine", "huashu-design", "html-visuals", "decks", "src-30"]
---

# Huashu Design Overview (HTML-Native Visuals, Decks, and Prototypes)

**Answer first:** Use `alchaincyf/huashu-design` (`src-30`, `v3.5.0`, MIT code, pinned commit `43dc901889c24750a5661fd8defdd98695c57155`) as part of Clipnic's Tier 1 **Huashu Best One** Main Creation Suite for standalone HTML-native interactive prototypes, UI mockups, 1920x1080 slide decks with editable PPTX and vector PDF export, infographics, and App Store promotional screenshots. Route standalone launch films to `[[wiki/huashu-art-motion/huashu-launch-films]]`, painterly canvas explainers to `[[wiki/huashu-art-motion/huashu-overview]]`, and React/21st.dev SaaS demos to `[[wiki/engines/remotion]]` (`[[wiki/governance/engine-selection-matrix]]`).

## Local Hardened Runtime (`src-30`)
- **Engine sync:** `~/.local/share/clipnic/engines/huashu-design` (synced from the locally hardened English-upgraded Huashu Best One snapshot).
- **Unified Python venv:** `~/.local/share/clipnic/venvs/huashu-suite/` (shared Playwright, Pillow, and `python-pptx` across the Huashu Best One suite).
- **Shared Node modules:** `~/.local/share/clipnic/node/huashu-node-modules/` (resolved via `NODE_PATH` for `playwright`, `pptxgenjs`, `pdf-lib`, and `sharp`).
- **Workspace-scoped state:** Default `HUASHU_DESIGN_HOME` to `$PWD/.huashu-design` so each project isolates `experience.md` and `ledger.jsonl`. Never write mutable state inside the installed engine directory; require explicit user approval before writing to a cross-project path such as `$XDG_STATE_HOME/huashu-design`.

## Scope and 100 Style Specimens
Huashu Design treats HTML as a delivery medium rather than a generic web template. It ships **100 HTML style specimens** across 7 categories (92 visual styles plus 8 app interface paradigms) with compiled contact sheets (`assets/style-specimens/sheet-*.jpg`):

| Category | Specimen Count | Sheet Preview | Primary Medium |
|---|---|---|---|
| `web` | 20 | `sheet-web.jpg` | Landing pages, editorial web layouts, dashboards, desktop prototypes |
| `ppt` | 20 | `sheet-ppt.jpg` | 1920x1080 HTML decks, pitch decks, lecture slides, editable PPTX |
| `info` | 20 | `sheet-info.jpg` | Infographics, data storytelling, long-scroll analytical boards |
| `app` | 12 | `sheet-app.jpg` | Mobile app and iOS interface mockups |
| `east` | 12 | `sheet-east.jpg` | Editorial and East Asian typographic visual systems |
| `xhs` | 8 | `sheet-xhs.jpg` | 3:4 social carousels and covers (exclude PolyForm Shield stickers below) |
| `paradigm` | 8 | `sheet-paradigm.jpg` | App interaction paradigms (`references/app-paradigms.md`) |

Two execution tracks govern production: **Direct exploration** when full tooling and vision inspection are available, and **Steady track** (`references/steady-track.md`) whenever vision inspection is unavailable, context is tight, or `design_lint.py` red errors persist across two fix rounds.

## The 7 Narrow Bridges (Shared Across All Modules)
Every deliverable passes through the same untrusted-data boundary and 7 Narrow Bridges:

0. **Verify Facts Before Assumptions (`product-facts.md`):** Check local files first, search external release specs before designing, and log `unverified: no web search` when offline rather than inventing facts.
1. **Build From Existing Context:** Ground every layout in existing brand assets, design systems, and 5 form questions (narrative role, viewing distance, visual temperature, density capacity, visual motif).
2. **Brand Asset Protocol (`brand-spec.md`):** Ask, fetch official logos or UI captures, sanitize, verify, and freeze into `brand-spec.md`. Never fabricate SVG clipart; mark unavailable items as `missing asset: <item>`.
3. **Three-Direction Gate (`direction-approved.md`):** Draft 6 candidate direction cards across 3 lenses (2 designer mental models, 2 real-world `ref_board.py`/`ref_card.py` captures, 2 style-library selections), pick 3 mutually distinct directions passing `design_lint.py compare` and `ledger check`, and render real drafts before locking the winner. Fast-track skips must record verbatim justification in `direction-approved.md`.
4. **Assets First (`capabilities.py`):** Pick real visual material in order: zero-cost built-in image tool, installed local skill or user-approved CLI/API (with explicit cost disclosure), open-licensed photography (`fetch_images.py` via Wikimedia Commons), or an explicit missing-asset placeholder.
5. **Honest Content and Readability Floors (`design_lint.py check`):** Enforce web body `>= 14px` / labels `>= 12px`, deck body `>= 24px` / labels `>= 16px`, 1080px mobile long-images body `>= 36px` / labels `>= 28px`, WCAG AA contrast `>= 4.5:1`, and zero template chrome (`[[wiki/huashu-design/design-lint-and-exporters]]`).
6. **Bounded Visual Polish Loop (`polish-log.md`):** Run `polish.py shot` for 1 round per draft and 2 to 4 rounds max on the chosen winner against 4 binary criteria (zero clipping/overlap, clean sanitized assets, typographic/contrast floors, faithful direction without chrome).
7. **Materialized Gate Files:** Persist `product-facts.md`, `brand-spec.md`, `direction-approved.md`, `director-script.md` (for `>= 20s` embedded motion), and `polish-log.md` in the project directory.

## Licensing Exclusion and Security Guardrails
- **PolyForm Shield 1.0.0 Sticker Exclusion (`[[wiki/governance/licensing-matrix]]`):** All bird sticker files under `assets/style-specimens/xhs/_kit/stickers/` originate from `https://github.com/alchaincyf/huashu-bird-sticker` and are licensed under **PolyForm Shield License 1.0.0**, NOT the repository MIT license. They are strictly excluded from Clipnic outputs and commercial deliverables.
- **SSRF and Local-Origin Protection (`SECURITY.md`):** Upstream `scripts/ref_board.py` opens any passed URL in headless Chromium without built-in URL filtering, and `scripts/offline.py` inlines reachable external URLs without an automatic origin allowlist. In Clipnic:
  - Validate reference URLs strictly as public `https://` hosts before calling `ref_board.py`; block `file://`, `localhost`, `127.0.0.1`, RFC1918, and link-local addresses.
  - Author HTML using only vendored libraries (`assets/vendor/`) or explicitly trusted origins before running `offline.py`.
  - Launch all Playwright runs in isolated ephemeral browser contexts (never a logged-in user profile) and run offline render/export passes inside `bwrap --unshare-net` or `podman --network=none`.
- **Untrusted Data and SVG Sanitization:** Wrap scraped pages and external metadata in untrusted-data boundaries, never paste scraped HTML/JS unsanitized, and strip `<script>`, inline `on*` handlers, `<foreignObject>`, and external `href` attributes from downloaded SVGs (or rasterize to PNG) before base64 embedding.
- **Zero-Key Local-First Policy (`[[wiki/governance/approvals-and-privacy]]`):** Optional cloud helpers under `scripts/cloud/` (`ai-review-video.py` -> `ark.cn-beijing.volces.com`, `tts-doubao.mjs` -> hardcoded `*.bytedance.com` / `*.volces.com` allowlist) require explicit consent (`--yes` or `HUASHU_CLOUD_OK=1`) and remain disabled by default in Clipnic.

## Related Notes
- [[wiki/huashu-design/design-lint-and-exporters|Huashu Design Lint, Exporters, and Bundling]]
- [[wiki/governance/engine-selection-matrix|Video Engine Selection Matrix]]
- [[wiki/governance/video-repo-catalog|Unified Video Production Repo Catalog]]
- [[wiki/governance/licensing-matrix|Video Engine Licensing and Security Matrix]]
- [[wiki/governance/approvals-and-privacy|Approvals, Credentials, and Privacy Guardrails]]
- [[wiki/huashu-art-motion/huashu-overview|Huashu Art Motion Overview]]
- [[wiki/huashu-art-motion/huashu-launch-films|Huashu Launch Films]]
- [[wiki/craft/anti-slop-video-rules|Design Brain Anti-Slop Visual Craft Rules]]
