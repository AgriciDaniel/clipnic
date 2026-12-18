# Dashboard and Data UX (agent procedure)

Follow the steps in order. Each step leaves something a reviewer can check: a line in `DESIGN.md`, a count, or a screenshot. Values marked `Default:` are starting points you may change with a written reason; everything else is a rule. Bracketed keys such as [few-message] point to the grounding list at the end.

## 1. Question and message, before any layout
- Write in `DESIGN.md`: who looks at this screen, how often, and one sentence stating what they need to know right now. Then write the verdict or figure that answers it, as it will appear on screen (for example "6.86 MW, 1.54 MW under the cap. 3 bays need a technician.").
- One screen serves one cadence: live monitoring or analytical review. Do not mix them.
- List every metric with its comparison (target, prior period or normal range) and its exception threshold. A metric with neither is cut or moved off the first screen.
- Check: the sentence exists, and the answer is readable in the first viewport within five seconds without hovering or clicking. [few-message] [few-context] [linear-purpose] [radar-verdict]

## 2. Hierarchy: one primary view, the rest ranked
- Rank the views in `DESIGN.md`: one primary view that answers the question, then supporting views in order of importance. Low-rank views go below the fold or behind a link.
- The primary view dominates the first screen: it is the largest element and the first place the eye lands. Supporting views are visibly smaller or quieter; equal sizes are only for true peers such as small multiples on one scale.
- A row of equal bordered KPI cards, each with a delta pill, status chip and sparkline, is the template look. Replace it with a principle: the headline figures belong to the primary view. For example, one figure strip where selecting a figure drives the main chart, or the verdict figure set large beside the chart it summarizes. This is an example, not a required layout.
- Views stay linked: a selection or brush in one filters the others, so the screen tells one story.
- Check: the rank list exists; at 1440x900 the primary view is the largest element. [plausible-strip] [fathom-slab] [tufte-adjacent] [schoger-quiet] [wattenberger-views]

## 3. Exceptions first, one loud level
- After the verdict, the next thing read is what needs action now, ranked by severity and time. Healthy is quiet: no green chips or "OK" badges; nominal values are neutral text.
- Saturated color is reserved for states that need action. `Default:` one data hue plus grays, and at most two status hues (act now, watch). Color the number or the row, not a chip, a bar, an icon and a border at once.
- Every color cue has a non-color partner (word, shape or position). Use a categorical palette (Okabe-Ito or Paul Tol Bright) only for true categories, and a one-hue sequential scale for ordered values. Chart marks meet 3:1 against their background.
- Check: with no breach in the data, no element on screen is in a status hue. With a breach, the count of status-colored elements equals the items in that state. In a grayscale screenshot the exception still draws the eye first. [few-color] [vercel-status] [radar-hue] [bremer-focal] [schoger-gray]

## 4. Structure from tone, spacing and alignment before borders
- Group by spacing and alignment first, then by a background tone. Push gridlines, axes and dividers to low contrast.
- A box is a deliberate structure: a table, a grid of small multiples, an input. It is not a wrapper for every panel, and boxes do not nest.
- WCAG 1.4.11 asks 3:1 for the visual information that identifies a control. A fill, an underline or a text label can carry it; a border on every element is not required.
- Check: `Default:` at most 6 fully bordered boxes in the first viewport, not counting inputs and table rules; no bordered box inside another. [schoger-borders] [few-quiet-chrome] [tufte-debris] [plausible-boxes]

## 5. Typography of numbers
- The figure that answers the question is the largest text on screen. `Default:` at least 3 times body size. Labels are small and quiet next to their figure; units are set smaller than the figure on the same baseline.
- `font-variant-numeric: tabular-nums` on every figure that updates or sits in a column; numeric columns right-aligned; one reused `Intl.NumberFormat` per format with fixed precision.
- Monospace only for code and identifiers (IDs, fault codes). Labels, captions and figures use the text face. Choose that face on purpose; falling back to `system-ui` by default is not a choice.
- Write real symbols (≥, °C, ×) and use layout to separate values, never ASCII operators (`>=`, `<=`) or pipes.
- Check: ratio of largest figure to body text; list every monospace element and confirm each is code or an identifier. `Default:` 3 to 5 distinct text sizes per screen. [fathom-numerals] [radar-verdict] [schoger-quiet] [plausible-boxes]

## 6. Chart craft
- Form follows the comparison: position or length on a common scale. A target metric gets a bullet graph, not a radial gauge. Different units get small multiples on one shared x-axis, not dual y-axes. No pie for comparing more than a few parts.
- Label series directly at the line end or on the bar; drop the legend. `Default:` up to 5 labelled series per chart; past that, use small multiples.
- Annotate on the chart: a threshold is one labelled rule that turns alarming only when crossed; events, peaks and the current value are marked in place, never revealed by a button.
- Draw comparative context in place: the target, the same period last week as a thin neutral line, or a normal range computed from real history.
- Show the unfinished current period as unfinished (dotted or lighter, labelled), so a partial day does not read as a drop.
- Honest scales: bars start at zero; a non-zero line axis is labelled; do not smooth away variability.
- Sparklines only where they show a history the figure hides, on a stated scale with the end value. The same squiggle on every tile or row is decoration.
- Data must look like real data. A seeded generator models noise, daily and weekly seasonality, gaps, outliers and at least one step change. No analytic curves (sine waves, Gaussian bumps) as history.
- Every complex chart has a short takeaway as its accessible name plus a data table. An interactive chart is one tab stop with arrow-key navigation.
- Check: plot a week of generated data next to a real public series of the same kind; if a reviewer can tell which is fake in five seconds, fix the generator. Count legends and buttons that reveal annotations: both should be zero unless justified. [owid-labels] [fathom-partial] [tufte-sparkline] [tufte-variability] [few-bullet] [bremer-code] [vault-note]

## 7. Table craft
- Default sort is what needs action (severity, recency, magnitude), not alphabetical, and the order stays stable between visits.
- Ranked lists carry their magnitude in the row (a light proportional bar behind the label) where comparing shares helps.
- Text left, numbers right, headers aligned with their column, units in the header. Row height from explicit tiers (`Default:` 40 px rows; 32 px for dense monitoring; 64 px only for two-line rows).
- Mark only abnormal rows, on the status cell, in text plus color. Healthy rows carry no pill.
- Sort: a native `<button>` inside each sortable `<th>` with `aria-sort`; sticky header with an opaque background and matching `scroll-padding-top`.
- Filter: one search field and at most one or two selects. Counts per status can be quiet text tabs, not a wall of outlined chips. Show applied filters, each removable, only once something is applied.
- Above a few hundred rows virtualize (keep `aria-rowcount` and `aria-rowindex`); under 100 rows do not.
- Check: first row is the most urgent; visible filter controls `Default:` 3 or fewer. [plausible-rows] [few-stable] [vault-note] [nng-facets]

## 8. Controls: few, grouped, quiet
- Keep the controls an operator actually uses: time range, a filter, a primary action if one exists. Group them in one place. Secondary actions are text buttons or tabs, not outlined boxes. Settings such as theme and density live in a menu.
- No demo affordances in product chrome: no scenario or state switchers, seed numbers, "simulate" or "highlight" buttons, and no text telling the user how to operate the chart. Put them behind a presenter flag such as `?demo=1`.
- A live feed has a pause control next to its freshness stamp (WCAG 2.2.2) and announces batched summaries in one `aria-live="polite"` node.
- Check: list every visible control and who presses it; any control only a presenter would press fails. `Default:` 8 or fewer controls in the first viewport outside the table, at most one filled. [tufte-debris] [plausible-strip] [vault-note]

## 9. Empty, loading, error and stale states
- Design each state as part of the product: first use, filtered to zero, no permission, error, loading (nothing under 1 s, a skeleton of the data shape from 1 to 10 s, determinate progress past 10 s) and stale (last-updated time, a stale mark past the expected interval, a refresh action).
- Each state is reached by a real condition (failed request, empty result, old timestamp). For review, trigger it with a dev-only URL parameter, not a switcher in the chrome.
- Check: one screenshot per state, each triggered by its condition. [vault-note]

## 10. No cockpit metaphors
- Do not art-direct the screen as a cockpit, mission control, control panel, oscilloscope or switchgear bench. The subject's own vocabulary is the art: its units, its labels, and its native diagrams when operators really use them (for example an electrical single-line diagram).
- Check: `DESIGN.md` names no metaphor; nothing on screen imitates hardware. [tufte-cockpit] [bremer-live]

## 11. Compare side by side, then verify
- Screenshot the first viewport at 1440x900 and place it beside two reference dashboards that do the same job (see `../references/`). Answer in `DESIGN.md`: where does the eye land first, and is that the answer from step 1? Could this screen belong to any other product in the category? If yes, it is the template; go back to step 2.
- Then run the floor: 4.5:1 text, 3:1 chart marks and control boundaries, non-color cues, visible focus not hidden by sticky headers, 24 by 24 CSS px targets, reduced motion, 200% zoom. On a phone show the verdict, the exceptions and the primary view; drop table columns before shrinking text, and keep the identifier column sticky.
- If you ship two themes, check each one; sequential scales invert in dark mode.
- Check: the side-by-side image and the two answers are in `DESIGN.md`. [tufte-exemplar] [wattenberger-sidebyside]

## Grounding
Vault paths are relative to `vault/wiki/`.
- [few-message] Paraphrase: Few writes the quantitative message in one to three plain sentences before picking a visual form. `entities/Stephen Few.md`, https://www.perceptualedge.com/blog/?p=1668
- [few-context] Paraphrase: Few asks for audience, cadence, actions and exception thresholds first, and attaches targets, history or ranges to every measure. `entities/Stephen Few.md`, https://www.perceptualedge.com/articles/misc/Dashboard_Design_Requirements_Questionnaire.pdf
- [few-color] Paraphrase: Few uses muted colors for bulk data and saturated color only for exceptions or the focal series. `entities/Stephen Few.md`, https://www.perceptualedge.com/articles/visual_business_intelligence/rules_for_using_color.pdf
- [few-quiet-chrome] Paraphrase: Few pushes gridlines, borders and axes into low contrast so the data leads. `entities/Stephen Few.md`, https://www.perceptualedge.com/articles/Whitepapers/Common_Pitfalls.pdf
- [few-bullet] Few's bullet graph replaces gauges. `entities/Stephen Few.md`, https://www.perceptualedge.com/articles/misc/Bullet_Graph_Design_Spec.pdf
- [few-stable] Paraphrase: Few keeps a monitoring dashboard's layout and sort order stable so users learn where things are. `entities/Stephen Few.md`, https://www.perceptualedge.com/blog/?p=2138
- [tufte-adjacent] Paraphrase: Tufte prefers comparisons placed side by side in one eyespan over comparisons hidden in tabs, clicks or hovers. `entities/Edward Tufte.md`, https://www.edwardtufte.com/notebook/iphone-interface-design/
- [tufte-debris] Paraphrase: Tufte strips administrative chrome and heavy borders, not data. `entities/Edward Tufte.md`, https://www.edwardtufte.com/notebook/sparkline-theory-and-practice-edward-tufte/
- [tufte-sparkline] Paraphrase: Tufte defines sparklines as word-sized graphics that show a long history beside the current number. `entities/Edward Tufte.md`, same URL.
- [tufte-variability] Paraphrase: Tufte resists smoothed summaries that hide variability. `entities/Edward Tufte.md`, https://www.edwardtufte.com/wp-content/uploads/2026/08/ET-Truth-Matters-Evidence-and-Conclusions-open-source.pdf
- [tufte-cockpit] Paraphrase: Tufte avoids cockpit and mission-control metaphors for monitoring and favors plain high-resolution tables and annotations. `entities/Edward Tufte.md`, https://www.edwardtufte.com/notebook/executive-dashboards/
- [tufte-exemplar] Paraphrase: Tufte judges a display side by side against an exemplar. `entities/Edward Tufte.md`, https://www.edwardtufte.com/notebook/maps-moving-in-time-a-standard-of-excellence-for-data-displays/
- [schoger-quiet] Paraphrase: Schoger builds hierarchy with weight and color and makes secondary elements quieter rather than primary ones louder. `entities/Steve Schoger.md`, https://refactoringui.com/
- [schoger-gray] Paraphrase: Schoger works in grayscale first so layout, spacing and weight carry the hierarchy. `entities/Steve Schoger.md`, https://fullstackradio.com/74
- [schoger-borders] Paraphrase: Schoger replaces dividing borders with background shifts, shadows or more space. `entities/Steve Schoger.md`, https://refactoringui.com/
- [bremer-focal] Paraphrase: Bremer keeps embellishment for outliers and focal points. `entities/Nadieh Bremer.md`, https://www.visualcinnamon.com/img/books/chart/CHART_SamplePages.pdf
- [bremer-code] Paraphrase: Bremer designs in code against the real data because its shape decides what works. `entities/Nadieh Bremer.md`, https://www.visualcinnamon.com/2017/10/data-sketches-talk/
- [bremer-live] Paraphrase: Bremer reserves bespoke forms for fixed datasets rather than live dashboards. `entities/Nadieh Bremer.md`, https://www.visualcinnamon.com/about/
- [wattenberger-views] Paraphrase: Wattenberger keeps multiple views synchronized over one underlying truth. `entities/Amelia Wattenberger.md`, https://wattenberger.com/thoughts/evolving-the-infinite-canvas
- [wattenberger-sidebyside] Paraphrase: Wattenberger compares cheap prototypes side by side before committing. `entities/Amelia Wattenberger.md`, https://www.augmentcode.com/blog/building-faster-than-you-can-think
- [vault-note] Thresholds for states, tables, live feeds and accessibility. `concepts/Dashboard and Data UX.md` and its sources.
- [nng-facets] https://www.nngroup.com/articles/filters-vs-facets/
- [plausible-strip] [plausible-boxes] [plausible-rows] Plausible: the figure strip is one container whose selected figure drives the single chart; one bordered element above the fold; only two header controls (filter, date range); system sans with no monospace; bar-in-row ranked lists. https://plausible.io/plausible.io
- [fathom-slab] [fathom-numerals] [fathom-partial] Fathom: figures in one slab with no inner borders, set large and light; the incomplete period drawn dotted. https://app.usefathom.com/demo
- [radar-verdict] [radar-hue] Cloudflare Radar: the share stated as a large verdict figure ("6.0 in 10"); one hue for the map and its bars. https://radar.cloudflare.com/
- [vercel-status] Vercel Observability: neutral table, only the error rate in red. https://vercel.com/products/observability
- [owid-labels] Our World in Data: series labelled at the line end, a definition under the title, a source line under the chart. https://ourworldindata.org/grapher/life-expectancy
- [linear-purpose] Linear: one purpose per dashboard. https://linear.app/now/dashboards-best-practices
