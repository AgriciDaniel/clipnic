# Reference sets

Study material for gate 2 of `agent/PROMPTING.md`: real, shipped, well-regarded work per category, what was measured on it, and the principles worth taking. Open this file, then only the file for your category.

| Category | File | Checked |
|---|---|---|
| Developer-tool marketing | `devtool-marketing.md` | 2026-12-07 |
| Dashboards and data apps | `dashboards-and-data.md` | 2026-12-07 |
| Editorial and cultural | `editorial-and-cultural.md` | 2026-12-07 |
| Studio and portfolio | `studio-and-portfolio.md` | 2026-12-07 |
| SaaS app screens | `saas-app.md` | 2026-12-08 |
| AI product surfaces (chat, agents, playgrounds) | `ai-product.md` | 2026-12-08 |
| Docs and long-form content | `docs-and-content.md` | 2026-12-08 |
| Mobile apps (live mobile web, a product page, platform guidance) | `mobile-app.md` | 2026-12-08 |

Every category above has a set. When a project falls between two (an AI feature inside a SaaS app, docs for a mobile SDK), open both and say which set each reference came from. For a category not listed, ask the user for 4 to 8 references; if they have none, take principles from the nearest set and write in `02-references.md` that the set is borrowed. Never invent a reference: every URL you cite must load and be looked at.

## Rules
- URLs and descriptions only. Nothing here ships screenshots, code, or assets. Capture your own for study with `design-brain verify-ui <url> --out design-proof/refs/<name>`; keep them out of the build and out of commits.
- Take structure and principles. Never copy code, brand look, typefaces, colors, illustrations, copy, or assets.
- Each file carries its check date. Sites change and redesign. If a page no longer matches its note, say so in `02-references.md` and use another.
- User references outrank these lists.
- Status words: Loaded means captured and viewed on the check date. Sourced means an award or published review seen on that date names it. Where only Loaded is given, its reputation was not sourced.
- Measurements: first viewport by DOM probe, at 1440x1000 unless the file says otherwise (`mobile-app.md` uses 390x844). Boxes counts fully bordered elements. Ratio is largest text size over median paragraph size. Text drawn in canvas, SVG, images, or iframes is not counted, so image wordmarks read small.
