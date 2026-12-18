# Build the Chosen Direction (Gate 4, build)

Build `design-proof/directions/{chosen}` into `{target_files}`. Do not invent tokens, components, props, or slots, and do not install packages without approval.

## 1. DESIGN.md first
Write or update the project's DESIGN.md from the chosen direction: tokens, type, layout, imagery, motion. Every decision cites its source: a reference (`ref: <name>` from `02-references.md`), a brief line, or an existing system token. A decision with no source is an unchosen default: find the reference that supports it or change it.

## 2. Use what the project has
Inspect read-only: DESIGN.md or routed guidelines, shadcn `components.json`, Storybook stories, Figma MCP (`get_design_context`, `get_variable_defs`, `get_code_connect_map`, `get_screenshot`). Reuse existing tokens and components from `{components_dir}`. Component catalogs (shadcn registry, 21st.dev, Kombai) supply parts and behavior, never the look; follow `agent/recipes/reference-adaptation.md`.

## 3. Build
- The first screen matches the chosen preview. If it changes, re-capture and say why in `04-verify.md`.
- Real copy from the brief everywhere. A required disclosure is one plain line, normally in the footer.
- Imagery as planned in the brief, license recorded.
- Add only the sections the content needs.
- Loading, empty, error, and success states where the flow has them.
- Touch only `{allowed_files}`; never `{do_not_change}`.

## 4. Floors (outcomes, met by the design's own means)
- Semantic HTML (`<button>`, `<a>`, `<label>`, `<table>`), accessible names, logical tab order, visible `:focus-visible`.
- WCAG 2.2 AA text contrast. Controls need 3:1 for whatever identifies them (a fill, an underline, a shape); a border is not required.
- Targets at least 24x24 CSS px (44 on touch), mobile inputs at least 16px, paste never blocked.
- Animate `transform` and `opacity`, never `transition: all`; honor `prefers-reduced-motion: reduce`.

## 5. Handoff
List files touched and the tokens and components used, then stop for verification. Do not commit, push, or deploy.
