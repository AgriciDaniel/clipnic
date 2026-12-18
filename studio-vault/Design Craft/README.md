# Agent surface

Design Brain ships 310 curated items across 9 categories, 38 design minds across boards D1 to D9, 8 stack recipes, 8 technique checklists, 5 prompt templates, and category reference sets in `references/`.

Read in this order, and load only what the task needs:
1. `INDEX.md`: core picks per category (generated, about 8 KB, 118 core items).
2. `SLOP-BANLIST.md`: first-wave, second-wave, and third-wave defaults plus 14 detection classes (passing it proves nothing on its own).
3. `PROMPTING.md`: four-gate build procedure (brief, reference study, point of view with three rendered directions, build and verify, separate critic), backed by 5 fill-in templates in `prompts/01..05`.
4. `references/`: real, shipped reference sets per category for gate 2 reference study (`references/README.md`).
5. One recipe from `recipes/` (8 total): marketing site, SaaS app, dashboard app, docs and content site, creative site, mobile app, agentic design loop, or reference adaptation.
6. One matching checklist from `techniques/` (8 total): layout and placement, typography and color, motion, scroll and parallax, dashboards and data, app and mobile UX with microcopy, landing and conversion pages, art direction and visual assets, or image sourcing and processing.
7. One card from `cards/` (9 total) only when you need strong/niche alternatives or caveats.
8. For review, a design board: `python3 -m design_brain.minds --vault <client-vault> --board D1` to `D9` (38 minds total).

## Recipes (`recipes/`)

See `recipes/README.md` for the 8-recipe quick-pick table.

The dated evidence behind every pick lives in `../references/catalog.json`, `../references/repo-snapshot.json`, and `../references/source-ledger.json` (for humans and audits; agents do not need to preload them). Regenerate with `python3 -m design_brain.refresh --vault <client-vault>`, and look for new repos with `python3 -m design_brain.discovery --out references/discovery-candidates.json`.
