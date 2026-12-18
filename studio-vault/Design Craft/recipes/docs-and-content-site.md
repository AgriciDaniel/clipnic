# Recipe: Documentation or content site

Goal: pages people read to get something done or to understand something, set so the text itself is the design. Decide the reading and the paths first; pick the framework last.

## Procedure (in order)
1. Job. In `DESIGN.md`, name the readers (doing a task, evaluating, learning, an agent), the page types (guide, reference, tutorial, article), and for each type what the reader must see first.
2. References. Open `../references/docs-and-content.md`, pick 4 with one thing to take and one to ignore each, and capture them with `design-brain verify-ui`. Add the user's own. Borrow structure only.
3. Composition.
   - Type first: a body face chosen for long reading, 16 to 22px, a measure of 60 to 75 characters, line height 1.5 to 1.7. One display level per page. Mono only for code and identifiers.
   - Columns by job: a left tree only when there is a tree; "On this page" only when a page has several sections; long-form articles can drop both.
   - Answer first, by type: reference opens with the table or the support fact; a guide with the task in one sentence and the choice of path as tabs; a tutorial with prose beside a live example; an article with title, date and lede.
   - Paths: previous and next, numbered chapters where order matters, "Optional" on optional steps.
   - Examples run in place when cheap (a live editor, a slider beside the code); screenshots show the real result, never a decorative header.
   - One callout style, used rarely. Visible "last updated" dates. Per-page Markdown and `llms.txt` for agents.
4. Stack. Choose from the list below for what the composition needs, then change the theme's type, measure and callouts: a docs theme shipped unchanged is the category default.
5. Verify. Screenshots at 1440 and 390 beside two references (if the page could be any project's docs, return to step 3). Check characters per line, keyboard through navigation and search, reflow at 320px and 200% zoom, link check, Lighthouse, and axe-core (`wcag22aa`) with Playwright. Text 4.5:1; focus indicators and the visual cue that identifies a control 3:1 (SC 1.4.11 does not require a border on every control).

## Stack (verified against npm 2026-12-07)
- Docs framework: Fumadocs (`fumadocs-core`, `fuma-nama/fumadocs`, MIT, active) for React and MDX; Astro Starlight (`@astrojs/starlight`, `withastro/starlight`, MIT, active) for content-first, low-JS docs with built-in search and i18n. Nextra (`nextra`, `shuding/nextra`, MIT) is a file-system alternative, but its last npm publish (`4.6.1`) was 2025-12-04: prefer the other two.
- Styling and icons: Tailwind CSS v4 (`tailwindcss`); shadcn/ui (`shadcn-ui/ui`) only for interactive demos; one icon set, Lucide (`lucide-react`, license unconfirmed) or Iconify (`iconify/iconify`, MIT).
- Type: the brand's reading face first. Otherwise Inter (`rsms/inter`, OFL-1.1, dormant; allowed in dense docs with `tabular-nums` only, backed by `references/vouch.json`) or Geist (`vercel/geist-font`, OFL-1.1), and Maple Mono (`subframe7536/maple-font`, OFL-1.1) for code, via Fontsource (`@fontsource/*`). Images: Sharp (`sharp`, Apache-2.0) or Unpic (`unpic`, slowing, license unconfirmed).
- Search and agents: the framework's built-in search; `llms.txt` (`AnswerDotAI/llms-txt`, Apache-2.0) at the root.
- Social cards: Satori (`satori`, MPL-2.0) or `@vercel/og` (MPL-2.0, https://vercel.com/docs/og-image-generation); Takumi (`@takumi-rs/core`, `kane50613/takumi`, Apache-2.0) as a faster Rust option. Use the site's own fonts.
- i18n: `next-intl` (`amannn/next-intl`, MIT) for React sites, Starlight's built-in i18n for Astro, or Paraglide JS (`@inlang/paraglide-js`, `generaltranslation/paraglide-js`, MIT); keep translated slugs and `hreflang` aligned.
- Optional email (changelog digests): React Email (`react-email`, MIT), MJML (`mjml`, MIT), or Maizzle (`@maizzle/framework`), sharing the site's tokens.
- Repo root: `AGENTS.md` (build, lint, link-check, i18n commands) and `DESIGN.md` (readers and page types from step 1, type scale, measure, code block and callout rules). Visual diffs: Argos CI (`@argos-ci/playwright`, MIT).

## Avoid
`cmdk` (watch, dormant; use the framework's search), Utopia (watch, dormant), Huetone (watch, dormant), hand-coded HTML email tables, a colored callout box on every section, and a docs theme shipped with its default accent and type.
