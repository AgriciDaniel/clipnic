# Recipe: Analytics or operations dashboard

Goal: a screen an operator trusts at a glance. It answers one question first, shows what needs action, and stays quiet when things are fine. Composition comes before libraries; pick the stack last.

## Procedure (in order)
1. Question. Write the operator, the cadence, the one sentence they need right now, and the verdict or figure that answers it in `DESIGN.md` (step 1 of `../techniques/dashboard-and-data-ux.md`).
2. References. Open the dashboard set in `../references/`, or collect 3 to 5 screenshots of shipped dashboards that do the same job (public demos such as Plausible, Fathom, Cloudflare Radar and the Our World in Data grapher are a start). Write one thing to take and one to ignore per reference. Borrow structure only, never colors, type or assets. Component registries and template kits are not composition references: their median is the row of equal KPI cards.
3. Composition. Rank the views, then follow steps 2 to 10 of the technique with real-shaped data on screen from the first render: one primary view, exceptions first, one loud level, structure from space and tone, figures as type, charts labelled in place, a table sorted by urgency, few controls, designed states, no cockpit metaphor.
4. Stack. Choose the rendering approach and libraries below only now, for what the composition needs.
5. Verify. Step 11 of the technique (side by side with two references, then the accessibility floor), the browser loop in `../prompts/04-browser-verify.md`, and axe-core (`wcag22aa`) in Playwright.

## Hand-built or library
- Hand-built SVG, or canvas past a few thousand marks, when the primary view is an encoding no library draws well (a bullet graph set, a native domain diagram, a timeline with thresholds and events annotated in place), the mark count is small, or exact control of labels and annotation is the point. Use D3 modules for scales, shapes and axes, and let the UI framework own the DOM.
- A charting library when the views are standard forms (line, bar, area, scatter), there are many of them, the work is exploratory, or zoom, tooltips and brushing must work out of the box. Then restyle its defaults: direct labels instead of the legend, muted gridlines, no gradient fills, your number formats. A library's default look is not a design.
- Grounding: Paraphrase: Bostock stays in high-level grammar-of-graphics tools for dashboards and drops to D3, SVG or canvas only when bespoke interaction or reach justifies the code (`vault/wiki/entities/Mike Bostock.md`, https://observablehq.github.io/plot/why-plot). Paraphrase: Bremer moves from SVG to canvas when element counts stall rendering (`vault/wiki/entities/Nadieh Bremer.md`, https://www.visualcinnamon.com/2015/11/learnings-from-a-d3-js-addict-on-starting-with-canvas/). Paraphrase: Wattenberger lets the UI framework own rendering while D3 handles math and layout (`vault/wiki/entities/Amelia Wattenberger.md`, https://www.newline.co/fullstack-d3).

## Stack (only what earns its place; more options in `../cards/data-visualization-and-tables.md`)
- Charts: Observable Plot (`@observablehq/plot`) for concise standard and exploratory charts; D3 (`d3`) modules for hand-built encodings; Recharts (`recharts`) in a React app that already uses shadcn/ui chart primitives; Apache ECharts (`echarts`) for dense multi-series views rendered on canvas. Maps only when the primary view is spatial: MapLibre GL JS (`maplibre-gl`) or deck.gl (`@deck.gl/core`).
- Tables: TanStack Table (`@tanstack/react-table`) as the headless engine; TanStack Virtual (`@tanstack/react-virtual`) above a few hundred rows.
- Components and shell: whatever the app already uses (see `saas-app.md`).
- Numbers and color: one reused `Intl.NumberFormat` per format and `font-variant-numeric: tabular-nums` on figures and numeric columns; Culori (`culori`) to check data and status hues against both surfaces.
- Verification: Playwright with axe-core, Argos CI (`@argos-ci/playwright`) for visual diffs.

## Avoid
Tremor (`@tremor/react`, watch, dormant; its KPI card blocks are the template look), cmdk (`cmdk`, watch, dormant), Vaul (`vaul`, watch, dormant), radial KPI gauges, dual-scaled Y-axes, legends where direct labels fit, gradient area fills under every line, `content-visibility: auto` on native `<tr>` elements, and cell-level `aria-live` regions.
