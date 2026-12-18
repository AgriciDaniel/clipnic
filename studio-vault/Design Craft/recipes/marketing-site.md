# Recipe: marketing or landing site

Goal: a fast, accessible page whose look comes from its subject and real references, not from
the category's default stack.

## Stack (core picks unless noted)
- Framework: Astro (`withastro/astro`) or Next.js (`vercel/next.js`).
- Styling: Tailwind CSS v4 with `@theme` tokens in OKLCH plus sRGB hex fallbacks.
- Components: shadcn/ui (`shadcn-ui/ui`) on Base UI (`@base-ui/react`; avoid deprecated `@base-ui-components/react`).
- Motion: Motion (`motion`) for React islands; CSS scroll-driven animations (wrap in `@supports (animation-timeline: view())`).
- Type: self-hosted fonts via Fontsource (`@fontsource/*`). Icons: one set (Lucide `lucide-react` or the brand's). Images: Sharp (`sharp`) at build time, AVIF plus explicit `width`/`height`.

## Steps
1. Read `../SLOP-BANLIST.md`. Study real anatomy for the category in `../references/` and collect 4 to 8 references with take and ignore. Write the plan; render 3 first-screen directions; a human picks.
2. Decide the sections from the content and the references. There is no default stack: hero, 3 steps, 3 tiers and FAQ is the template, not a plan. Each section's form comes from what it must show.
3. Choose the first-screen carrier and source imagery per `../techniques/art-direction-and-visual-assets.md` before layout code.
4. Tokens: OKLCH colors with sRGB fallbacks, `clamp()` type with a `rem` term tested at 200% zoom (`../techniques/typography-and-color-craft.md`). One designed theme; no theme toggle on a marketing page unless a second theme was designed on purpose.
5. Build from local components; adapt references for structure only (`reference-adaptation.md`).
6. Motion last, each with a one-line job, with its reduced-motion path.
7. Verify: screenshots at 390px and 1440px beside the references, axe-core (`wcag22aa`), Lighthouse mobile. LCP is text or an image, not a canvas. Blind critic pass (`../prompts/05-separate-critic.md`).

## Avoid
AOS (dormant since 2018), Barba.js (dormant), lottie-web (dormant: use dotLottie Web), scroll-jacking, decorative gradients, shaders or widgets as hero filler.
