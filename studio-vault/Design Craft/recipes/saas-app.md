# Recipe: SaaS web app or dashboard

Goal: product UI where each screen makes its main object and its main task obvious, and stays maintainable. Do not start from the admin template (sidebar, header bar, a row of KPI cards, a chart, a table, every region in a bordered card); start from the task.

## Procedure (in order)
1. Job. For each screen write in `DESIGN.md` the main object (an invoice, a deploy, a ticket), the main task on it, and what the user must see first. A screen whose job is monitoring numbers follows `dashboard-app.md` instead.
2. References. Open `../references/saas-app.md` (plus `../references/ai-product.md` when the screen has chat, an agent, or generated output), or collect 3 to 5 screenshots of shipped products doing the same job, with one thing to take and one to ignore per reference. Borrow structure only.
3. Composition.
   - Shell: navigation is quiet and the content leads. Use a persistent sidebar only when there are enough destinations to need one; otherwise top navigation or a single list is enough.
   - Lists and tables: follow step 7 of `../techniques/dashboard-and-data-ux.md` (sorted by what needs action, numbers right-aligned with `tabular-nums`, status only on abnormal rows, one search field instead of a wall of filter chips).
   - Settings: group by task, one column of plain labelled fields, an explicit save model (save button or autosave with confirmation), destructive actions set apart.
   - Controls: one primary action per view; secondary actions are text buttons; group by spacing and tone before borders (step 4 of the same technique). No demo affordances in product chrome.
   - States: empty, loading, error and permission states designed and reachable by real conditions (step 9).
4. Stack. Build on the components below; compose existing primitives through the shadcn MCP or Storybook MCP rather than writing one-off markup. Every interactive widget uses a headless primitive, styled through `data-*` state attributes, with visible `:focus-visible` rings.
5. Verify. The browser loop (`../prompts/04-browser-verify.md`), axe-core (`wcag22aa`) in Playwright, Argos on every PR, and a side-by-side screenshot with two references: if the screen could belong to any product in the category, return to step 3.

## Stack (verified against npm 2026-12-07)
- Framework: Next.js (`vercel/next.js`) or Vite + React.
- Components: shadcn/ui on Base UI (`@base-ui/react`, default; avoid deprecated `@base-ui-components/react`; Radix still supported) or React Aria Components (`adobe/react-spectrum`) when accessibility depth matters most. Mantine (`mantinedev/mantine`) if you want a batteries-included kit instead of owned source.
- Tables and long lists: TanStack Table (`@tanstack/react-table`) and TanStack Virtual (`@tanstack/react-virtual`).
- Drag and drop: Pragmatic drag and drop (`@atlaskit/pragmatic-drag-and-drop`, v4.0.0 active, small maintainer group: pin version) or dnd kit's active rewrite `@dnd-kit/react` (pre-1.0 v0.5.3; avoid legacy `@dnd-kit/core` 6.3.1 for new work, last npm publish 2024-12-05).
- Motion: Motion (`motion`) layout animations for reorder and expand, only where the change needs explaining.
- Design system docs for agents: Storybook with its MCP addon (`@storybook/addon-mcp`). Visual regression: Argos CI (`@argos-ci/playwright`).
- Repo root: `AGENTS.md` (build, lint, test commands) and a short `DESIGN.md` (tokens, type, spacing, component rules, the per-screen jobs from step 1).

## Avoid
`react-window` for new work unless you need its exact API (TanStack Virtual or Virtua are the defaults), legacy `@dnd-kit/core` (no npm release since 2024-12), Vaul (unmaintained per its README), `@use-gesture/react` (dormant since 2024-03).
