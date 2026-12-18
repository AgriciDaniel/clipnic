# UI Build Procedure

Four gates, in order. Each gate leaves proof files in `design-proof/` at the project root. A gate is passed only when its proof files exist; a sentence saying you did it is not proof. Do not start a gate before the previous one is passed. `agent/` and `agents/` paths are from the Design Brain root; `design-proof/` is in the project and never ships in the build.

Never install packages, commit, push, deploy, or enable external CI tools without explicit human approval.

## Scope

- New screen, page, or redesign: all four gates.
- Surgical edit or bug fix: read the project's DESIGN.md, then gate 4 without the critic (unless asked). The edit must stay consistent with the references DESIGN.md cites.

## When rules collide

Two floors are never traded: accessibility (WCAG 2.2 AA outcomes: readable text, keyboard and touch operation, visible focus, motion that can be reduced) and honesty (no invented customers, metrics, quotes, or claims). Meet them by the design's own means (contrast, a fill, an underline, spacing, one footer disclosure line); they never require a styling recipe such as a border on every control or a disclaimer in the hero.

Above the floors, the higher item wins:
1. The page's one job and its taste: a visitor gets what this is in 5 seconds, and it does not look like the category average.
2. The brief's hard constraints (at most 6).
3. Optional features, sections, interactions, and motion. Drop one that hurts item 1 and say so in the gate 4 proof.
4. Mechanics and preferences: stack, file layout, budgets.

## Gate 1: Brief

Fill `agent/prompts/01-design-brief.md` into `design-proof/01-brief.md`. Read DESIGN.md, PRODUCT.md, and local design-system notes first. If the job, audience, or a hard constraint is unclear, ask up to 5 concrete questions and wait; never invent requirements.

Proof: every slot filled; at most 6 hard constraints; an imagery plan with source and license; no fixed section list unless the user gave one.

## Gate 2: Reference study

No references viewed means no build.

1. Open `agent/references/README.md`, then the file for your category. Add every reference the user supplies; theirs come first.
2. Pick 4 to 8. Capture each: `design-brain verify-ui <url> --out design-proof/refs/<name>` (its exit code does not matter here). Open and look at each `desktop-1440x900.png`.
3. Write `design-proof/02-references.md`, one entry per reference: URL, screenshot path, what you see first in one sentence, Take (a principle or structure, measured where you can: boxes above the fold, largest text over body text, accent count), Ignore (its brand look).

Take structure and principles only. Never copy code, brand look, typefaces, colors, illustrations, copy, or assets. Do not ship or commit `design-proof/refs/`: it holds third-party pages captured for study. Do not ship or commit composite or side-by-side images that contain third-party reference captures. If no page can be loaded, stop and ask the user for screenshots.

Proof: 4 to 8 entries, each with a screenshot file that exists.

## Gate 3: Point of view and three directions

Follow `agent/prompts/02-divergent-directions.md`:
1. In `design-proof/03-direction.md`, one sentence on what this page is and is not; the single image or object that carries the first screen; what is deliberately left out.
2. Three first-screen previews in `design-proof/directions/{a,b,c}/` (real HTML, or an image for an image-led direction), with the brief's real copy, captured with `design-brain verify-ui`. They differ on at least three of: layout structure, type, color and ground, imagery medium, density.
3. Choose by putting the three screenshots beside the reference screenshots. Write where each holds up and where it falls short. A human pick, when a human is available, replaces yours; record it. Keep the two losers and their screenshots.
4. Write DESIGN.md from the chosen direction. Every decision cites the reference that informs it (`ref: <name>` from `02-references.md`) or the brief line. A decision with no citation is an unchosen default: back it or change it. Check it against `agent/SLOP-BANLIST.md`.

Proof: `03-direction.md` with point of view, three entries, and the choice; three preview screenshots that visibly differ; DESIGN.md with citations. Prose-only directions fail.

## Gate 4: Build, verify, hand to the critic

1. Build: `agent/prompts/03-build-with-system.md`, with one recipe and its checklist from `agent/recipes/README.md`. One component or layout delta per pass; respect do-not-change areas.
2. Verify: `agent/prompts/04-browser-verify.md`. `python3 <skill-or-repo-root>/scripts/verify_ui.py <url-or-dist> --src <src-dir> --out design-proof/04-verify` must exit 0, plus any axe or visual gates the project already has. Write `design-proof/04-verify.md` from the screenshots, beside the chosen preview and two reference screenshots.
3. Critic: the builder never grades its own work. Hand the build to a separate skeptical evaluator, the `design-critic` agent (`agents/design-critic.md`) running `agent/prompts/05-separate-critic.md`, preferably on another model family. Give it only the brief, the build screenshots, and the gate 2 reference screenshots; never DESIGN.md, the proof notes, or your rationale. Save its verdict to `design-proof/05-critic.json`. Fix and re-run until `SHIP` or the user stops.

Then ask before saving a new rule to DESIGN.md or lint config, committing, pushing, or deploying.

Sources: dated citations in vault note "Design Prompting Playbook" and `references/source-ledger.json`. Reference sets in `agent/references/` were checked 2026-12-07.
