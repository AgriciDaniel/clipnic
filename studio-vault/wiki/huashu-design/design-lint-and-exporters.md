---
type: "note"
title: "Huashu Design Lint, Exporters, and Offline Bundling"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["engine", "huashu-design", "qa", "pptx", "pdf", "src-30"]
---

# Huashu Design Lint, Exporters, and Offline Bundling

**Answer first:** Every `huashu-design` deliverable (`src-30`, `v3.5.0`) passes deterministic Playwright measurements in `design_lint.py` before exporting via Route A (`export_deck_pptx.mjs`) or Route B (`pptx_from_rendered.py`) editable PPTX, vector PDF (`export_deck_pdf.mjs` / `export_deck_stage_pdf.mjs`), App Store PNG slices (`appstore_render.py`), or verified single-file offline bundles (`offline.py`). All Python scripts run via `~/.local/share/clipnic/venvs/huashu-suite/` and all Node exporters resolve shared packages via `NODE_PATH=~/.local/share/clipnic/node/huashu-node-modules` (`[[wiki/huashu-design/huashu-design-overview]]`).

## Deterministic Linter: `scripts/design_lint.py`
`design_lint.py` evaluates verifiable visual facts in headless Chromium and computes a look fingerprint across `check`, `compare`, and `ledger [list|add|check]`:

- **Red flags (blocking, zero permitted before delivery):** Broken images (`naturalWidth === 0`), console or page errors, tiny unreadable text below `--min-body` or `--min-label`, and insufficient WCAG contrast (`< 4.5:1` for normal text, `< 3.0:1` for large text `>= 24px` or `>= 18.66px` bold, `src-08`).
- **Yellow flags (template chrome to strip):** Tracked uppercase eyebrows (`letter-spacing >= 0.06em` at `<= 15px`), `A · B · C` dot chains, trailing arrows on buttons/links, single recolored/italicized heading words, fake `01/02/03` non-sequential numbering, and repeated card-kit shadow boxes.
- **Info flags and Look Ledger:** Detects look families (`warm-paper-serif`, `dark-single-accent`, `hairline-editorial`, `card-kit`) and checks whether three directions are reskins (`design_lint.py compare dir-1.html dir-2.html dir-3.html [--brand] [--ignore-layout]`) or collide with recent deliveries (`design_lint.py ledger check ...`).

| Medium | `--min-body` | `--min-label` | Typical `--viewport` |
|---|---|---|---|
| Web page / dashboard / prototype | `14` (default) | `12` (default) | `1440x900` |
| 16:9 HTML slide deck | `24` | `16` | `1920x1080` |
| 1080px mobile long-image / infographic | `36` | `28` | `1080x1920` |

## Editable PPTX Export: Route A vs Route B
Never mix both PPTX export routes in the same deck project (`references/editable-pptx.md`):

| Dimension | Route A: `export_deck_pptx.mjs` (`html2pptx.js`) | Route B: `pptx_from_rendered.py` |
|---|---|---|
| **Runtime stack** | Node + `playwright` + `pptxgenjs` + `sharp` | Python + `playwright` + `python-pptx` + `Pillow` |
| **CLI invocation** | `node export_deck_pptx.mjs --slides <dir> --out <file.pptx>` | `python3 pptx_from_rendered.py deck.html -o deck.pptx [--template client.pptx --layout "Content" --skip-class logo]` |
| **Best for** | Brand-new decks authored from line 1 for cleanest native PowerPoint text boxes | Already-written visually driven HTML (flex, centering, bare text, CSS gradients, background images, SVG charts) or decks inheriting a client `.pptx` master template |
| **Canvas and mapping** | Requires `body { width: 960pt; height: 540pt; }` matching `pptxgenjs` `LAYOUT_WIDE` (`13.333in x 7.5in`, `+/-0.1in`) | Measures live post-layout `getBoundingClientRect()` coordinates; maps text to native text boxes, shapes to rectangles, images to alpha-baked PNGs, and SVGs to raster PNGs |
| **HTML constraints** | **4 hard constraints:** (1) wrap all text in `<p>`/`<h1>`-`<h6>` (no bare text inside `<div>`), (2) no CSS gradients, (3) no background/border/shadow on `<p>`/`<h*>`, (4) no `background-image` on `<div>` | **Zero HTML rewrites required**; matches client template physical canvas automatically |

## Vector PDF, App Store, Offline Bundling, and Capability Checks
- **Multi-file vector PDF (`scripts/export_deck_pdf.mjs`):** `node export_deck_pdf.mjs --slides <dir> --out <file.pdf> [--width 1920 --height 1080]`. Renders each sorted `.html` file via Playwright Chromium (`emulateMedia({ media: 'screen' })`, `printBackground: true`) and merges pages with `pdf-lib`, keeping text selectable and searchable at 1:1 visual fidelity.
- **Single-file shadow-DOM PDF (`scripts/export_deck_stage_pdf.mjs`):** `node export_deck_stage_pdf.mjs --html <deck.html> --out <file.pdf> [--width 1920 --height 1080]`. Flattens `<section>` slides out of `<deck-stage>` shadow DOM before `page.pdf()` so inactive slotted slides are not dropped.
- **App Store promotional screenshots (`scripts/appstore_render.py`):** `python3 appstore_render.py promo.html --out appstore-out/ [--size 1320x2868] [--min-headline 40]`. Slices `.as-panel` (`440x956` CSS canvas = 1/3 of `1320x2868`) and continuous `.as-strip` (`--n:N`) sections into RGB PNGs (`01.png`, `02.png`, ...) plus `sheet.jpg` and `search-preview.jpg`. Fails with exit code `1` on more than 10 screenshots, clipped frame text, or text crossing a strip seam, and warns when the largest headline falls below `40px`.
- **Standalone offline bundler (`scripts/offline.py`):** `python3 offline.py prototype.html [-o final.html] [--inline-local]`. Swaps React, ReactDOM, and Babel to bundled production copies in `assets/vendor/`, pre-compiles `<script type="text/babel">` in Chromium to drop the ~3 MB Babel runtime, subsets Google Fonts, inlines reachable assets, and reopens the bundle with all HTTP requests blocked to verify pixel diff against the original. Because `offline.py` has no automatic origin allowlist, author HTML using only vendored libraries or explicitly trusted origins before bundling.
- **Read-only environment probe (`scripts/capabilities.py`):** `python3 capabilities.py [--json]`. Inspects installed skill folders, ancestor process runtime (`antigravity`, `gemini`, `codex`, `claude`, `buddy`, `doubao`, `dsh`), local `node`/`ffmpeg`/`npx`/Playwright availability, and presence-only checks of `OPENAI_API_KEY`/`GEMINI_API_KEY` (never prints secret values, writes nothing).

## Shared Node `node_modules` Resolution
Clipnic avoids duplicating heavy `playwright`, `pptxgenjs`, `pdf-lib`, and `sharp` installs inside every project directory:
- Install shared Node dependencies once into `~/.local/share/clipnic/node/huashu-node-modules/`.
- Invoke Node exporters (`export_deck_pptx.mjs`, `export_deck_pdf.mjs`, `export_deck_stage_pdf.mjs`, `render-video.js`, and `darwin-skill`'s `screenshot.mjs`) with `NODE_PATH="$HOME/.local/share/clipnic/node/huashu-node-modules"` and `PLAYWRIGHT_BROWSERS_PATH="$HOME/.cache/ms-playwright"` inside stripped `env_clear()` sandboxes (`[[wiki/governance/approvals-and-privacy]]`).

## Related Notes
- [[wiki/huashu-design/huashu-design-overview|Huashu Design Overview]]
- [[wiki/governance/engine-selection-matrix|Video Engine Selection Matrix]]
- [[wiki/governance/licensing-matrix|Video Engine Licensing and Security Matrix]]
- [[wiki/governance/approvals-and-privacy|Approvals, Credentials, and Privacy Guardrails]]
- [[wiki/craft/anti-slop-video-rules|Design Brain Anti-Slop Visual Craft Rules]]
