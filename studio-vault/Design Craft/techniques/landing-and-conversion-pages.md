# Landing and Conversion Pages (agent checklist)

1. Place the core offer, proof, and primary CTA within the first two screenfuls (57% viewing time above the fold, 74% within 2,160 px on 1920x1080) and size heroes below `100vh` (such as `min-height: min(76svh, 720px)`) without `overflow: hidden` so section two peeks at the fold and text scales to 200% without clipping.
2. Render one `<h1>` and sequential `<h2>`/`<h3>` headings starting with the most information-carrying nouns and outcomes (front-loading the opening 2 to 3 words). Section count, order and shape come from the content and the references in `../references/`, not a fixed stack (slop class 12).
3. Build the hero as server-rendered HTML: one concrete claim, a supporting sentence if needed, the primary action, and the carrier chosen in `art-direction-and-visual-assets.md` (real product UI, real imagery, a real data graphic, or type as the image). No fixed bullet count. No widget unless the interaction is what the product sells.
4. Write explicit CTA labels stating the exact next action and destination (never `Get Started`, `Learn More`, or `Submit`), use one primary action per view and add a secondary action only if a real visitor needs it (it does not need a button shape), add risk-reducing microcopy below high-commitment actions, and use `<a href>` for navigation and `<button>` for actions.
5. Enforce WCAG 2.2 AA contrast of at least 4.5:1 for normal text and 3:1 for large text (24 CSS px regular or about 18.5 CSS px bold). SC 1.4.11 needs 3:1 only for the visual information that identifies a control and its state, and for focus indicators; a fill, an underline or the text itself can carry it, and a border on every control is not required (https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html, checked 2026-12-07). Reserve the primary accent fill for the primary CTA, and provide a visible `:focus-visible` outline (at least 2 px with 2 px offset).
6. Size all pointer targets to at least 24x24 CSS px (WCAG 2.2 SC 2.5.8 AA, except inline prose links or targets meeting the 24 CSS px diameter spacing exception) and size primary touch targets to at least 48x48 CSS px (or 44x44 pt on Apple platforms, 60x60 pt on visionOS) with at least 8 px spacing horizontally and vertically between adjacent targets.
7. Disable or simplify non-essential hover, scroll, and interaction animations inside `@media (prefers-reduced-motion: reduce)` so interaction-triggered motion can be turned off cleanly.
8. Place primary mobile CTAs in the bottom and center thumb-reach zone rather than top corners (49% one-handed hold, 75% thumb-driven interactions), and set `scroll-padding-bottom` at least equal to any sticky bottom bar height so keyboard focus is never obscured under WCAG 2.2 SC 2.4.11 AA.
9. Place verifiable social proof (high-profile logo strip under the hero, named testimonials with role, company, real headshot, and concrete metric near objections) with `loading="lazy"`, explicit `width` and `height`, and concise `alt` text on below-the-fold images.
10. Display per-tier prices or representative typical-case ranges openly along with taxes, fees, and add-ons upfront so visitors are not gated behind `Contact Sales` or hit by hidden extra costs.
11. Keep checkout and lead forms near 8 visible fields total, allow guest checkout without forced account creation, and follow form usability guidelines to lift first-try completion toward 78%.
12. Keep hero markup lightweight for LCP at or below 2.5 s and minimize main-thread blocking for INP at or below 200 ms at the 75th percentile across landing and checkout flows.
13. Never stop a fixed-horizon A/B test early based on interim peeks; run to the preset sample size so peeking at every 10% increment does not inflate false positives from 10% to 30%.

## Verify before done

- [ ] Hero height stays below `100vh` (for example `min(76svh, 720px)`) with no `overflow: hidden` lock, section two is visible at the bottom edge on 1366x768, 1440x900, and mobile viewports, and text scales to 200% without clipping.
- [ ] Heading hierarchy uses one `<h1>` and sequential `<h2>`/`<h3>` levels with information-carrying words front-loaded in the opening 2 to 3 words.
- [ ] Zero generic CTA labels (`Get Started`, `Learn More`, `Submit`) exist; navigation uses `<a href>` and actions use `<button>`.
- [ ] Primary CTA text contrast is at least 4.5:1 (3:1 for large text: 24 CSS px regular or about 18.5 CSS px bold), `:focus-visible` rings and the cue that identifies each control meet at least 3:1 (no border added only for SC 1.4.11), all pointer targets are at least 24x24 CSS px, and primary touch targets are at least 48x48 CSS px with at least 8 px gap.
- [ ] `@media (prefers-reduced-motion: reduce)` disables non-essential interaction and scroll animations, and sticky bars set `scroll-padding-bottom` so focused controls are never covered.
- [ ] Below-the-fold proof images set `loading="lazy"`, explicit `width` and `height`, and descriptive `alt` text.
- [ ] Pricing, billing cadence, typical-case ranges, and extra fees or taxes are visible upfront without a mandatory sales gate.
- [ ] Checkout supports guest completion and keeps visible form fields near 8 total.
- [ ] Hero text is server-rendered HTML, LCP is at or below 2.5 s, and INP is at or below 200 ms at the 75th percentile without layout shift.

Sources: full dated citations live in vault note "Landing and Conversion Pages" and `references/source-ledger.json`.
