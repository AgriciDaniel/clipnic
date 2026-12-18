# Dashboards and data apps: references

Checked 2026-12-07. Sites change. Rules and status words: `README.md` in this folder. Logged-in consoles (Linear app, Vercel dashboard, Stripe, Datadog) could not be loaded, so this set is public demos and vendor renderings of real product UI.

| Site | Status | Why it is here |
|---|---|---|
| Plausible live demo, https://plausible.io/plausible.io | Loaded. Sourced: Mobbin study, 2026 roundups | The restraint benchmark: five stats, one chart, two ranked lists |
| Fathom public demo, https://app.usefathom.com/demo | Loaded (redirects to a public share). Sourced: Browser London 2026 | KPIs as display numerals; the incomplete period drawn dotted |
| Cloudflare Radar, https://radar.cloudflare.com/ | Loaded. Sourced: Cloudflare's own redesign post and changelog only | A verdict number ("6.0 in 10"); one-hue scale for map and bars |
| Our World in Data grapher, https://ourworldindata.org/grapher/life-expectancy | Loaded | Direct labels, one-line definition, source line |
| Vercel Observability, https://vercel.com/products/observability | Loaded, marketing rendering of real UI | Neutral table; only the error rate is red |
| Linear Insights, https://linear.app/insights, and guide https://linear.app/now/dashboards-best-practices | Loaded. Sourced: Browser London 2026 | One question per dashboard; metric against last week and trailing range |
| Dub Analytics, https://dub.co/analytics | Loaded, marketing rendering | KPI strip as the chart selector |

## Measured (first viewport)
| Site | Boxes | Largest / body |
|---|---|---|
| Plausible | 1 | 19/16 = 1.2x (the chart carries the hierarchy) |
| Fathom | 5 | 48/15 = 3.2x, light weight |
| Cloudflare Radar | 9 | 60/14 = 4.3x |
| Our World in Data | 31, all controls | 25/14 = 1.8x |

## Principles to take
- One question, answered in words or one verdict number before the charts. Write it first (Linear: match the design to the dashboard's purpose; fewer dashboards is better).
- One dominant chart, about half the first viewport (Plausible, Fathom); everything else is a ranked list.
- The KPI row is one container with hairline dividers that selects what the big chart shows, not four separate cards.
- Numbers are display type, tabular, right-aligned in tables; the label is small.
- Annotate in place: direct labels at line ends, the partial period drawn dotted, the threshold labelled once. No legends where a label fits.
- Color means something: one data hue; status color only on what needs action. At rest the screen is close to grayscale.
- Tables: a proportional bar behind the row label and one or two right-aligned numbers, not a pill, sparkline, and bar in every row.
- Few boxes; toggles as text tabs. Definitions and data sources are part of the design (OWID).
- Empty space is allowed (Mobbin: "accept white space as part of the design").

## The category default to avoid
Studied as the baseline, not a model: Tremor, https://www.tremor.so/ (Loaded), and the most-used 21st.dev dashboard blocks (thumbnails only): four separately bordered KPI cards with a delta pill and sparkline, a gradient area chart, more cards below, a status color on every tile.

## Rejected after loading
Grafana Play (home is promotional), Fey (product closed), PostHog product analytics page (desktop-OS metaphor site, not a dashboard).

Sources: https://mobbin.com/blog/what-good-dashboard-design-looks-like.md, https://www.browserlondon.com/blog/2026/03/18/best-dashboard-designs-every-product-team-should-look-at-in-2026/, https://blog.cloudflare.com/radar-redesign/ (search result).
