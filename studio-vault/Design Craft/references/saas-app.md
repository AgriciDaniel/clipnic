# SaaS app screens: references

Checked 2026-12-08 (every entry below was loaded and viewed that day). Sites change. Rules and status words: `README.md` in this folder. This set is real application UI that anyone can open without an account: open source apps, public product pages inside an app, and vendor sandboxes. Logged-in consoles were not loaded. Reputation was not sourced in this run, so every entry is Loaded only.

| Site | Status | What it is | Take | Ignore |
|---|---|---|---|---|
| Excalidraw, https://excalidraw.com/ | Loaded | Open source whiteboard, empty canvas on first visit | The canvas is the screen. One floating tool row, corner controls, and the empty state is hand-written hints with arrows pointing at the real controls | The hand-drawn face and the violet; the hint arrows only suit a drawing tool |
| tldraw, https://www.tldraw.com/ | Loaded | Whiteboard app | Chrome only at the edges: tools bottom center, style panel top right, zoom bottom left. One filled action ("Sign in to share"). Nothing frames the work area | The 16-dot color grid is a drawing tool's need, not a pattern for forms |
| GitHub issues, https://github.com/vercel/next.js/issues | Loaded | Public issue list of a large repo | One list that is the page: title first, labels and meta on a second quiet line, counts as text tabs (Open 1,159 / Closed 24,708), filters as text menus, one green primary (New issue) | Label rainbows come from user data; GitHub's own chrome density |
| Mastodon, https://mastodon.social/explore | Loaded | Federated social app, public explore feed | A single reading column of about 600px in an app shell; side rail holds only what is needed; actions are icon plus number, no boxes | The purple; the feed card for link previews is the one boxed thing on purpose |
| Stripe Checkout demo, https://checkout.stripe.dev/checkout | Loaded (demo shell around a real hosted page) | Sandbox of Stripe's hosted payment page | The checkout column: product, currency choice, totals right-aligned, one black wallet button, then the form. A transactional screen reads top to bottom with one decision per row | The demo shell (toggle panel, browser frame, device switch) is presenter chrome; never copy it into a product |
| Cal.com booking page, https://cal.com/peer | Loaded (redirected to a 15 minute meeting page) | Public scheduling page of a real user | Three panes in the order of the decision: who and what, which day, which time. Available days are filled, others plain; the chosen day is the only dark cell | The banner image and the time-slot outlines; the boxes here are the selectable items, which is the one place a box earns its place |
| Observable notebook, https://observablehq.com/@d3/gallery | Loaded | Notebook app showing a public document | Document first: author, date and actions in one line, then a serif title and prose; the app shell is a hairline top bar and a thin right rail | The thumbnail grid is this notebook's content, not app structure |

## Measured (first viewport, 1440x1000)
| Site | Boxes | Largest / body | Families |
|---|---|---|---|
| Excalidraw | 4 | 18/16 = 1.1x (the logo and hints are drawn, not text) | Assistant plus a hand-drawn face |
| tldraw | 2 | 12/12 = 1.0x | Inter |
| GitHub issues | 10 (3 pills: the counts) | 20/14 = 1.4x | Mona Sans |
| Mastodon | 3 | 18/15 = 1.2x | Inter |
| Stripe Checkout demo | 17 (13 are toggles in the demo shell) | 16/14 = 1.1x | system sans |
| Cal.com booking | 17 (day cells and time slots) | 20/16 = 1.3x | Inter |
| Observable | 5 | probe could not read the notebook, which renders in an iframe; the title looks about 36px | Inter, Spline Sans Mono shell |

App screens are not loud: largest over body sits between 1.0x and 1.4x where the probe could read it. Hierarchy comes from position, weight and one filled action, not size.

## Principles to take
- The main object fills the screen and the chrome sits at the edges (Excalidraw, tldraw, Observable). Ask what the user came to touch and give it the center.
- One filled primary per view: GitHub's New issue, tldraw's sign-in-to-share, Stripe's wallet button. Everything else is text, an icon, or a menu.
- Lists carry the app: title first, meta on a quieter second line, counts as text, status only where it means something (GitHub, Mastodon).
- Decisions run in reading order, one per row or pane (Cal.com's who, day, time; Stripe's product, currency, totals, pay).
- Boxes mark what can be picked or is a separate object (time slots, a link preview, a payment field), not every region.
- Empty states point at the real controls and say what to do next (Excalidraw's hints).
- Numbers that matter are right-aligned and plain (Stripe totals).

## The category default to avoid
The admin template: a left sidebar of ten icons, a header bar with search and avatar, four bordered KPI cards, a chart, a table, and every region in its own rounded card with a soft shadow. None of the seven looks like that.

## Rejected after loading
Sentry sandbox (https://sandbox.sentry.io/, asks for a work email before the demo; not entered), Hoppscotch (https://hoppscotch.io/, loads, but mediocre for this purpose: 15 bordered regions, one size of text, the accent on every primary), Codeberg issues (Forgejo, a terms banner covers the top and it repeats GitHub's pattern with more boxes), Grist templates (cookie dialog; three equal filled buttons and tinted cards read as a template), Squoosh (only the intake screen loads without a file), Photopea (the www address now serves a marketing page, not the editor).
