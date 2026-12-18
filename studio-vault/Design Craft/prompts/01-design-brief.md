# Design Brief

Fill every slot and save as `design-proof/01-brief.md`. A slot you cannot fill is a question for the user (ask up to 5, then wait), never a guess. Do not describe the look with adjectives alone ("clean", "modern", "bold"); the references carry the look.

## 1. Job
- Product or page: {name}
- Category: {devtool-marketing | dashboards-and-data | editorial-and-cultural | studio-and-portfolio | saas-app | ai-product | docs-and-content | mobile-app | other: name it}
- Audience: {who, in what situation}
- The one job of this screen: {what the visitor must understand or do}
- After 10 seconds the visitor remembers: {one sentence}

## 2. References (mandatory, 4 to 8)
From `agent/references/<category>.md` plus every reference the user gives (theirs first). Filled during gate 2, after looking at each screenshot.

| # | URL | Screenshot | Take (principle or structure) | Ignore |
|---|---|---|---|---|
| 1 | {url} | `design-proof/refs/{name}/desktop-1440x900.png` | {principle} | {brand look, colors, type, assets} |
| 2 | | | | |
| 3 | | | | |
| 4 | | | | |

Take structure and principles only; never code, brand look, typefaces, colors, illustrations, copy, or assets.

## 3. Hard constraints (at most 6)
Only what makes the work wrong if broken: a do-not-change boundary, a required stack, a legal or brand rule, a target device. Everything else is a default the design may override with a reference-backed reason. Accessibility (WCAG 2.2 AA outcomes) and honesty (no invented customers, metrics, or claims) always apply and do not count here.
1. {constraint}
2. {constraint or delete}
3. {constraint or delete}

## 4. Imagery plan
Follow `agent/techniques/image-sourcing-and-processing.md` (user assets -> open-licensed/PD -> generation; never hotlink; read each item's own license page). Code-drawn ornament (rings, tick marks, contours, grids, particles, generic shapes) is not imagery.
- Carries the first screen: {photograph | rendered object | illustration | real product UI | data graphic from real data | type alone, with the reason}
- What real thing it shows: {subject}
- Source: {user's assets | open/PD source, exact item URL | stock source, exact item URL and release check | generated with a named tool, ask with cost estimate before any paid call | captured from the real product}
- License, attribution, and `ASSETS.md` record: {license, required credit or none, recorded in ASSETS.md}
- Processing needed: {none | crop/grade/WebP-AVIF srcset | cut-out (state tool and commercial-safe model weights)}
- Other images: {list or none}

## 5. Theme
- Brand, marketing, editorial, studio: one theme, designed. {light or dark, and why from the subject}
- App or dashboard: one theme required. A second only if users need it and it gets its own composition decisions, not an inversion. {one or two, why}

## 6. Content (real, no lorem ipsum)
- Headline or view title: {real}
- Supporting line: {real}
- Primary action: {label}
- Real records or items: {at least 3}
- Empty and error copy: {copy}
- Required disclosure, if any: {one line; it goes in the footer}

Sections and their order come from the content and the references, not a template. List sections only if the user fixed them.

## 7. Templated risk
- What would make this look like every other {category} page: {the 3 most likely defaults for layout, type, color, imagery}
- How we avoid each: {the reference or subject fact that replaces it}

## 8. Success checks
- The one job is done in {n} steps by keyboard and by pointer.
- `design-brain verify-ui` exits 0 at 1440x900 and 390x844.
- Text contrast, visible focus, keyboard reach, and reduced motion meet WCAG 2.2 AA.
- Beside the reference screenshots, the critic cannot pick the build as the machine-made one.
