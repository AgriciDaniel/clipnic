# Docs and long-form content: references

Checked 2026-12-08 (every entry below was loaded and viewed that day). Sites change. Rules and status words: `README.md` in this folder. Reputation was not sourced in this run, so every entry is Loaded only.

| Site | Status | What it is | Take | Ignore |
|---|---|---|---|---|
| Stripe docs, https://docs.stripe.com/payments/accept-a-payment | Loaded | Product documentation, task guide | Three columns with a job each: product sections across the top, the guide's own tree on the left, "On this page" on the right with "Optional" marked on optional steps. The page opens with the task in one sentence, then a choice of path as tabs, then a card that states effort and type with a screenshot of the real result. Page actions for agents ("Copy for LLM", "View as Markdown") sit under the title | The blue links on blue; the AI buttons in the header |
| MDN, https://developer.mozilla.org/en-US/docs/Web/CSS/Reference/Properties/text-wrap | Loaded (course banner on top) | Web platform reference | The first fact is the one readers need (browser support, as a Baseline line), then a one-sentence definition, then a live editor where each value is a clickable example. Every reference page has the same section order, listed on the right | The promo banner; the green banner treatment is MDN's |
| Tailwind CSS docs, https://tailwindcss.com/docs/font-size | Loaded | Utility reference | The reference table comes first: class on the left, exact CSS on the right, then examples. A small caps eyebrow names the section; the sidebar is a long flat list grouped by topic | The book ad in the right column |
| Butterick's Practical Typography, https://practicaltypography.com/line-length.html | Loaded | Long-form book on the web | Typography as the whole design: a 21.8px body in a face chosen for reading, a measure near 65 characters, sidenotes in the left margin, small caps for terms, no visible navigation chrome while reading | The author's licensed faces; copying them is not allowed and not the point |
| Svelte tutorial, https://svelte.dev/tutorial/svelte/welcome-to-svelte | Loaded | Interactive tutorial | Prose on the left at reading width in a serif, a working editor and its live result on the right; the breadcrumb is the lesson path with next and previous; a "solve" button instead of a hidden answer page | The orange accent |
| The Rust Programming Language, https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html | Loaded | Book published with mdBook | A numbered chapter tree that doubles as progress, the current section expanded; big previous and next arrows at the sides; asides set on a tinted panel; print and search as the only tools | The default mdBook palette |
| Josh W. Comeau, https://www.joshwcomeau.com/css/center-a-div/ | Loaded | Tutorial article | Interactive figures inside the text (a slider changes the container and the code beside it updates), a sticky table of contents that marks the current section, "Filed under" and "Last updated" dates under the title, a personal voice | The cloud illustration header and the sound and like widgets are his brand |

## Measured (first viewport, 1440x1000)
| Site | Boxes | Largest / body | Families |
|---|---|---|---|
| Stripe docs | 3 | 32/16 = 2.0x | system sans, Menlo |
| MDN | 1 | 40/16 = 2.5x | Inter, JetBrains Mono for identifiers |
| Tailwind CSS docs | 1 | 30/14 = 2.1x | Inter, IBM Plex Mono |
| Practical Typography | 0 | 27/21.8 = 1.2x (body is large on purpose) | author's own text, caps and sans faces |
| Svelte tutorial | 7 (editor panes) | 30/18 = 1.7x | serif body, Fira Sans, Fira Mono, a serif display |
| Rust book | 0 | 24/16 = 1.5x | Open Sans, Source Code Pro |
| Josh W. Comeau | 0 | 36/18 = 2.0x | Wotfard, Cartograph CF |

## Principles to take
- Reading comes first: body 16 to 22px, a measure near 65 characters, generous line height. Practical Typography proves a page can be all typography.
- Each column has one job: where am I in the whole (left), what is on this page (right), the text (center). Drop a column when the content does not need it (Practical Typography, Svelte tutorial).
- Put the answer first: support status, the reference table, or the task in one sentence comes before explanation (MDN, Tailwind, Stripe).
- Examples run in place: a live editor or a slider beside the code beats a static block (MDN, Svelte, Josh W. Comeau).
- Paths are explicit: tabs for alternative routes, numbered chapters, previous and next, "Optional" on optional steps (Stripe, Rust book).
- Mono only for code and identifiers; it is the one place a second face is required.
- Dates and ownership are visible (Josh W. Comeau's "Last updated"); docs readers need to know what is current.
- Agent readers are readers too: a Markdown view or "Copy for LLM" per page (Stripe), plus `llms.txt` at the root.

## The category default to avoid
A docs framework's theme shipped as is. Studied as the baseline: Astro Starlight's own docs (https://starlight.astro.build/getting-started/, Loaded): three columns, a purple accent, colored callout boxes, link icons beside every heading. It is a sound starting point and a recognizable default; change the type, the measure and the callout style before calling it designed.

## Rejected after loading
None failed to load. Linear's changelog (https://linear.app/changelog) was loaded for another set and not used here.
