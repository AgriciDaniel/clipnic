# Slop banlist (read before generating any UI)

**Passing this list proves nothing about quality.** It removes known defaults; it does not
supply taste. A clean, competent, generic page fails review. Quality comes from the brief, real
references of shipped work (`references/`), and real imagery
(`techniques/art-direction-and-visual-assets.md`). A project's own design system or brand guide
overrides this file.

There is no safe neighbour. Every ban below has a next most likely look, and picking it is the
same failure (see "Third wave"). "Differs from a banned item" is never a reason for a choice.

## Before writing code
1. Write the plan: subject, audience, the one claim of the page, and 4 to 8 references of
   shipped work in the category with take and ignore for each. Every major decision (carrier
   image, type, palette, layout) cites a reference or the subject's own material. No plan, no code.
2. For open-ended screens, render 3 directions of the first screen that differ in carrier, type
   and palette; a human picks, or the critic picks pairwise against the references.

## First wave: concrete bans (unless the brief asks for them)
"Decision" says what to decide from the brief and references. It never names a replacement look.
| Pattern | Decision instead | Check |
|---|---|---|
| Purple, indigo or pink gradient backgrounds, glowing gradient cards | Palette from the subject's imagery and references | Decorative gradients per page; more than 1 fails |
| Inter or system font as an unchosen default on brand or marketing pages | Faces chosen for this subject, reason and reference recorded | Each family in the plan has a written reason that is not "not Inter" |
| Bento grid as the default feature layout | Layout from the content's shape (list, table, sequence, comparison, one figure) | Plan names the content shape behind each section layout |
| Fade-up entrance on every section | Motion only with a one-line job (class 14) | Scroll-triggered entrances without a job: 0 |
| Scroll-jacking (hijacked wheel, forced snap on tall sections) | Native scroll unless the scroll itself is the story | PageDown, Space and find-in-page work |
| Unprompted 3D, shader or WebGL hero; a shader or canvas as proof of craft | Hero media shows the subject (class 6) | LCP is not a canvas; "what real thing is this a picture of?" has a noun answer |
| Glassmorphism stacks with low contrast | Decide whether the layer needs to float at all | axe-core contrast: 0 violations |
| One italic accent word in the headline, decorative 01/02/03 numbering | Headline states the claim; numbers only for real sequence | Headline reads as a claim without styling |
| Emoji as icons, or mixed icon sets | One icon set, chosen for the project | Single icon import source |
| Invented stats, logos, testimonials | Real content or clearly marked placeholders | No number without a source |
| Gray text on gray, hover-only affordances, missing focus rings | WCAG 2.2 AA, visible `:focus-visible` | axe-core plus a keyboard-only pass |
| LLM hand-drawn `<svg>` illustrations or clipart (sine waves, ellipses, box mockups as raw `<path>`/`<rect>`) | Decide what the picture must show; source it per the art-direction technique. Inline `<svg>` only for wordmarks, real data charts, icon-pack paths | Inspect every inline `<svg>`; 0 clipart. Moving the shapes to canvas or WebGL is class 6 |
| Static cards with a `-2px` hover lift pretending to be interactive | Decide whether the element is interactive at all; static is fine | 0 fake affordances. Adding a spring morph, specular border or playable micro-UI to compensate is class 7 or 14 |

## Second wave (2026): the "tasteful" defaults that replaced purple gradients
Fine when the brief or the brand asks for them; slop when the model picks them unprompted.
| Pattern | Decision instead | Check |
|---|---|---|
| Warm cream (about #F4F1EA) with serif display (often italic) and terracotta (about #D97757) | Palette and type from the subject's material and references | Plan cites the reference for each token family |
| Near-black with acid-green or vermilion highlights | Same | Same |
| Hairline-rule broadsheet grid as the default layout | Layout from content structure | A sentence of justification does not pass; cite the reference |
| Identical rounded cards with soft shadows and an icon tile above every heading | Group by space, scale and tone first; decide where a container is the subject | Class 1 count |
| Template chrome: tracked ALL-CAPS eyebrows, middle-dot metadata, mono micro-labels, trailing arrows on every button, pills everywhere | Decide what each label must tell the reader; drop the device if nothing | Class 2 and 4 counts |
| "Introducing X" or status-dot pill above the `<h1>` | Decide the first thing the visitor must read | 0 pills above `<h1>` unless a real live status is the page's subject |
| 4-column monospace telemetry strip in the hero | Decide whether any number belongs on the first screen; if so, set it as content | 0 telemetry strips, including inside a hero widget |

## Third wave: the second-order kit (one look, not separate items)
What a model picks once the first two waves are banned. Swapping one piece for its neighbour
keeps the look. Substitution chains observed in Design Brain's own showcase builds (review of
2026-12-07):
- cream, italic serif and terracotta became cool gray-blue paper, upright Cormorant or Fraunces,
  and brass or amber
- Inter became Manrope or Plus Jakarta Sans plus JetBrains Mono as a free third face
- the purple gradient became one saturated cobalt (hue near 260) on cool neutral paper
- rounded cards became 1px hairline planes; every region still enclosed
- the mono telemetry strip moved inside the hero widget; the status-dot pill stayed "because the
  feed is real"; 01/02/03 became "Step 1 of 3"
- SVG clipart became canvas or WebGL rings, tick marks, graticules, topographic contours,
  starfields, dotted or graph-paper grids
- an inset rounded hero frame with a giant medium-weight wordmark bottom left, a blurb and a pill
  CTA with an arrow in a circle bottom right (once encoded in this product from popular registry
  blocks)
- four separate builds converged on light grounds near `#EEF0F2` and dark grounds near `#0C0F14`

Check: for each choice, ask "is this the next most likely pick after a banned one?" If yes, or
if its only reason is that it avoids a ban, it fails. Compare display face, ground color, accent
hue and hero skeleton with the previous builds in this workspace; a repeat fails unless the brand
already owns it.

## Detection classes
Each class has a check answerable from a screenshot or a count. Where a signal is named,
`scripts/verify_ui.py` reports it under `taste_signals` as an advisory WARN; its thresholds are
uncalibrated defaults kept in that file, not facts. Other numbers here are defaults too.
| # | Class | Check | Signal |
|---|---|---|---|
| 1 | Container reflex: grouping by 1px boxes, boxes nested | Is grouping done by lines around things rather than space, scale and tone? Count bordered boxes in the first viewport and their nesting depth | `bordered_boxes`, `bordered_nesting_depth` |
| 2 | Control chrome soup: every action a bordered button, pill or chip | Are secondary actions boxes where text would do? | `outlined_pill_controls_fold` |
| 3 | Typographic timidity: flat scale, nothing leads | Name the one typographic event on the screen; if none, fail | `type_scale`, `small_text_13px_share` |
| 4 | Mono as costume | Is every mono string code, a command or an identifier? | `mono_char_share` |
| 5 | Second-order kit | Third-wave check above; fonts and grounds repeated across builds | none |
| 6 | Generative ornament instead of imagery | "What real object, product or data is this a picture of?" "A vibe" fails | `hero_media_coverage` |
| 7 | Widget in the hero | Inputs, sliders, tabs or buttons other than the primary action in the hero: more than 1 fails unless the interaction is the page's subject | none |
| 8 | Self-narrating and compliance copy | Visible operating verbs (click, drag, scroll, press, use arrow keys), disclaimer words (illustrative, fictional, sample, demo), ASCII operators (`>=`, `<=`, `<-`, pipes as separators): default warn above 2, or any operator | none |
| 9 | Demo affordances in product chrome | For every control: would the real user press it? A presenter-only control fails | none |
| 10 | Signal inflation | At rest with no breach, how many elements wear a status hue? | `status_colored_elements` |
| 11 | Synthetic-looking data | A week of generated data next to a real public series: if a reviewer spots the fake in 5 seconds, fail | none |
| 12 | Section template sameness | Write each section's skeleton as a token string (`H2 lede frame`); more than half identical, or the order equals the category default, fails | `repeated_section_skeletons` |
| 13 | Two themes, zero designed | Side-by-side captures: is one a color swap of the other? A toggle on a brand page with an undesigned second theme fails | `distinct_bg_tones` (weak proxy) |
| 14 | Motion as proof of craft | List each animation with its job in one line; "feel premium", "add life" or no job fails | none |

Sources: Anthropic frontend-design skill (https://github.com/anthropics/skills/blob/main/skills/frontend-design/SKILL.md),
Impeccable (https://www.paulbakaus.com/impeccable-by-design/), Claude prompting guide
(https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/prompting-claude-sonnet-5),
checked 2026-12-05 (vault note "Design Prompting Playbook"); third wave and classes from the Design
Brain slop review, 2026-12-07.

## Motion rules
- Every animation has a one-line job; animate transform and opacity; 150 to 300 ms for UI feedback.
- Every animation has a `prefers-reduced-motion: reduce` path that keeps status feedback.
- No continuously running animation without a pause path.

## Done means
Clean build, zero console errors, zero critical axe-core violations, reduced-motion path tested,
LCP and CLS within budget on a mobile profile, screenshots at desktop and mobile widths reviewed
side by side with the references, and no class above left unexplained.

Sources: Vercel Web Interface Guidelines (https://github.com/vercel-labs/web-interface-guidelines),
WCAG 2.2 (https://www.w3.org/TR/WCAG22/), Best Ones panel 2026-12-05 (vault note
"Best Ones Panel Review 2026-12-05").
