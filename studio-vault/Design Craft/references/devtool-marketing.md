# Developer-tool marketing: references

Checked 2026-12-07. Sites change. Rules and status words: `README.md` in this folder.

| Site | Status | Why it is here |
|---|---|---|
| Linear, https://linear.app/ | Loaded. Sourced: Line25 2026 roundup, Vezadigital, Evil Martians 100-page study | Real product screenshot as hero art; numbered technical line drawings (FIG 0.1, 0.2) |
| Vercel, https://vercel.com/ | Loaded. Sourced: Vezadigital, Line25 | Zero boxes above the fold; one shaded glyph is the only art |
| Resend, https://resend.com/ | Loaded. Sourced: Vezadigital | Serif display, a rendered glass cube, code as the second act |
| PlanetScale, https://planetscale.com/ | Loaded. Sourced: Vezadigital | One mono size for the whole page, committed so it reads as conviction |
| Railway, https://railway.com/ | Loaded. Sourced: Vezadigital | Painted illustration plus the real canvas UI |
| Stripe, https://stripe.com/ | Loaded. Sourced: Vezadigital | A live ticking number as the claim; fragments of real UI |
| Clerk, https://clerk.com/ | Loaded. Sourced: Vezadigital | A real working component as the hero |
| Sentry, https://sentry.io/welcome/ | Loaded. Sourced: Vezadigital | Illustrated mascot and a self-aware voice |

## Measured (first viewport)
| Site | Boxes | Largest / body | Families |
|---|---|---|---|
| Vercel | 0 | 64/24 = 2.7x (body is large) | Geist Sans, Geist Mono |
| Resend | 2 | 96/14 = 6.9x | serif display, Inter, Favorit, Commit Mono |
| Linear | 16, all inside the product screenshot | 64/15 = 4.3x | Inter Variable, Berkeley Mono |
| PlanetScale | 31, one ruled logo grid | 16/16 = 1.0x | ui-monospace only |
| Railway | 3 | 54/18 = 3.0x | IBM Plex Serif display, Inter |

Stripe, Clerk, and Sentry were viewed but not measured. Box count alone is not the signal: boxes are fine as one deliberate structure (a product UI, a ruled grid), not as the wrapper for every element.

## Principles to take
- The hero art is a real, authored asset: product screenshot, rendered object, illustration, or one glyph. None of the eight draws a diagram of its own architecture as the hero.
- None puts a dense interactive widget beside the headline in a 50/50 split. Headline first; art below it or quiet.
- One family plus one mono is normal; contrast comes from scale and weight. Mono is for code.
- Near monochrome: 0 to 1 accent above the fold (Resend colors one word on its first two screens).
- Boxes appear where the product has boxes (UI, a form, a code editor); feature sections are open text or one figure each.
- Motion shows a property of the product (Stripe's counter, Resend's cube), not ambience.
- Copy is one claim per line ("Email for developers"). Evil Martians: "No salesy BS." and "Clever and simple wins." Proof of use near the top.

## The category default to avoid
A headline and a bordered product widget split 45/55, one blue accent on cool gray, mono labels, three ruled feature rows, then hero, steps, pricing, FAQ.

## Watch
PlanetScale owns the all-mono document page; a move toward it in this category will read as a copy.

Sources: https://evilmartians.com/chronicles/we-studied-100-devtool-landing-pages-here-is-what-actually-works-in-2025, https://www.vezadigital.com/post/best-devtool-website-design-examples, https://line25.com/articles/best-landing-page-design-examples-2026/ (search result only).
