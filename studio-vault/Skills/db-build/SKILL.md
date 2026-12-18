---
name: db-build
description: Build or redesign a UI surface, Remotion SaaS demo screen, or dashboard using the studio Design Craft four-gate procedure (brief, reference study, three divergent directions, build plus verify plus blind critic).
category: design-craft
engine: all
---

# Design Craft: Build (`db-build`)

All Design Craft guides live inside `studio-vault/Design Craft/` (ported from Design Brain snapshot `2026-12-08`).

## Four-Gate Procedure

Read `Design Craft/PROMPTING.md` and `Design Craft/SLOP-BANLIST.md` before writing UI or motion code. A surgical edit runs only Gate 4 without the blind critic.

| Gate | Template in `Design Craft/` | Proof in `design-proof/` |
| --- | --- | --- |
| 1. Brief | `Design Craft/prompts/01-design-brief.md` | `01-brief.md` |
| 2. Reference study | `Design Craft/references/README.md` + `<category>.md` | `02-references.md` + 4 to 8 desktop screenshots |
| 3. Point of view (3 directions) | `Design Craft/prompts/02-divergent-directions.md` | `03-direction.md`, `directions/{a,b,c}/`, `DESIGN.md` |
| 4. Build, verify, blind critic | `Design Craft/prompts/03-build-with-system.md`, `04-browser-verify.md`, `05-separate-critic.md` | `04-verify/`, `04-verify.md`, `05-critic.json` |

No references viewed means no build. The builder never grades itself.

## Recipes, Checklists, and Catalog

- Stack recipes: `Design Craft/recipes/README.md` (`saas-app.md`, `dashboard-app.md`, `marketing-site.md`, `creative-site.md`, `docs-and-content-site.md`, `mobile-app.md`, `reference-adaptation.md`, `agentic-design-loop.md`).
- Craft checklists: `Design Craft/techniques/` (layout, typography and color, motion and parallax, dashboards, app/mobile UX, landing pages, art direction, image sourcing).
- Library picks: `Design Craft/INDEX.md` (CLI: `clipnic design index`, `clipnic design search --query <q>`, `clipnic design slop-list`).

## Done Criteria

1. Gate 1 to 3 proof files exist.
2. `python3 studio-vault/scripts/verify_ui.py <url-or-dist> --src <src-dir> --json` exits `0`.
3. Blind critic passes per `Skills/db-critique/SKILL.md` and verdict is recorded via `clipnic critic submit`.
4. Ask before installing external packages, committing, pushing, or spending money.
