# Layout Hierarchy and Placement (agent checklist)

1. Build page grids with 4 columns on mobile, 8 columns at `48rem`, and 12 columns at `64rem` using `minmax(0, 1fr)` and 16px to 24px gutters aligned to columns.
2. Group by space, alignment, scale and tone before drawing a line; a border or card is a decision for the content, not a default wrapper (slop class 1). For repeated items use intrinsic grids with `repeat(auto-fill, minmax(min(100%, 16rem), 1fr))` and `clamp()` gaps so tracks reflow at 320 CSS px without overflow.
3. Align internal card rows across siblings with `grid-template-rows: subgrid` and `grid-row: span N` instead of fixed pixel heights.
4. Set `container-type: inline-size` (never unconstrained `size`) on reusable component slots and switch internal layouts with `@container` rules such as `(min-width: 28rem)`.
5. Map macro shell transitions to window width classes at 600dp, 840dp, 1200dp, and 1600dp, using List-Detail, Supporting Pane, or Feed patterns.
6. Guarantee single-axis vertical reflow at 320 CSS px width (and 256 CSS px height for horizontal-scroll layouts) with zero two-dimensional scroll outside 2D exceptions like maps or data tables.
7. Constrain spacing tokens to 4px and 8px multiples in `rem` (2px to 8px micro, 12px to 24px component, 32px to 64px+ macro).
8. Place primary content at the top leading edge, align peers on one axis, and use logical properties like `padding-inline-start` and `text-align: start` for RTL support.
9. Keep intra-group spacing (4px to 8px label-to-input) strictly smaller than inter-group spacing (16px to 24px field-to-field), and add `1px solid transparent` borders to tinted cards for forced-colors clarity.
10. Structure prose for layer-cake scanning with semantic `<h1>` to `<h4>` headings, front-loaded two-word stems, and asymmetric margins (`2.5rem` top, `0.75rem` bottom).
11. Cap prose containers at `max-inline-size: 65ch` (50 to 75 characters, never over 80 characters or 40 CJK glyphs) with `line-height: 1.5` and start alignment.
12. Limit each view or decision block to one prominent filled primary CTA (at most two ranked prominent buttons per view) placed directly beside its target object, sized at least `24x24 CSS px` or separated so a centered `24 CSS px` diameter circle intersects no other target (`44x44 pt` Apple, `60x60 pt` visionOS, `48x48 dp` Android) with `0.75rem` button gaps and 4.5:1 normal text contrast. Non-primary actions need no box: under SC 1.4.11 only the cue that identifies a control and its state, and the focus indicator, need 3:1 (https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html, checked 2026-12-07).
13. Cap hero height below `100vh` (for example, `clamp(28rem, 75svh, 46rem)`) so the next section peeks above the fold, and render the hero media as an `<img>` with explicit `width`, `height`, `fetchpriority="high"`, and no `loading="lazy"`.
14. Default to Comfortable density, expose a `data-density="compact"` token mode for data tables without shrinking body font size, and eliminate mobile-only accordions or oversized gaps on wide laptop and desktop viewports such as 1440px.
15. Add `isolation: isolate` (no `position: relative` needed) to components with internal `z-index` layers, render modals or menus in the Top Layer with `<dialog>` and `popover` instead of `z-index: 9999`, and set `scroll-padding-top` on sticky headers so focused elements are never fully obscured.

## Verify before done

1. Does the layout reflow at 320 CSS px width (and 256 CSS px height for horizontal-scroll views) with no horizontal scroll or hidden content?
2. Is body prose `<= 75` characters per line (`max-inline-size: 65ch`) and start-aligned?
3. Does zero text clip or overlap at `1.5x` line-height, `2x` paragraph spacing, `0.12x` letter-spacing, and `0.16x` word-spacing?
4. Are all non-inline pointer targets at least `24x24 CSS px` (or positioned so a centered `24 CSS px` diameter circle intersects no other target or undersized target circle), and `44x44 pt` (`60x60 pt` visionOS) / `48x48 dp` for primary touch actions?
5. Does each view or decision block have one prominent primary CTA (at most two ranked prominent buttons per view) placed right next to its context, with at least 4.5:1 normal text contrast, 3:1 for focus indicators and the cue that identifies each control, and no border added only to meet SC 1.4.11?
6. Does the next section peek into the initial viewport below the hero (no false bottom)?
7. Is intra-group spacing strictly smaller than inter-group spacing, and are headings in strict semantic order?
8. Are all modals and popovers using `<dialog>` or `popover`, with zero arbitrary `z-index: 9999` rules and `scroll-padding-top` preventing sticky headers from obscuring keyboard focus?

Sources: full dated citations live in vault note "Layout Hierarchy and Placement" and `references/source-ledger.json`.
