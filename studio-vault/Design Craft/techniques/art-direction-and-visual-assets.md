# Art Direction and Visual Assets (agent checklist)

This file is a method, not a look. It prescribes no layout, typeface, palette, radius or hero
pattern. If two projects that follow it look alike, a step was skipped.

## 1. Choose what carries the first screen
1. The first screen is carried by the subject. Pick one carrier from the brief:
   - **Real imagery of the thing**: photograph, illustration with a visible technique, render of
     the actual object, archival material. For physical products, places, people, events, craft.
   - **Real product UI**: a capture of the shipped product, or the real component with real data,
     when the interface is what the buyer evaluates.
   - **A real data graphic**: drawn from real or honestly modelled data, when the claim is a
     number or a pattern.
   - **Type at a scale that is itself the image**: when the idea is a name, a sentence or a claim
     and no picture says it better.
2. Decide by answering in DESIGN.md: "What must a visitor see to believe the one claim of this
   page?" Record the carrier, why the brief needs it, and the references behind it, before layout
   code.
3. Not carriers: code-drawn ornament (rings, tick marks, graticules, contour lines, starfields,
   particle fields, dotted or graph-paper grids, gradient blobs, sine waves), a widget or control
   panel, a shader as atmosphere, a placeholder diagram (slop classes 6 and 7 in
   `../SLOP-BANLIST.md`).
4. An interaction, 3D scene or shader earns a place only when it is the page's subject: the
   product is an interactive tool and the interaction is what it sells, the object is best seen
   rendered, or the site's idea is itself an instrument. Then it is the carrier and is designed as
   one. A playable micro-UI, a spring morph or a pointer-reactive shader added as proof of craft
   fails.

## 2. Source imagery honestly
For free source license tables, generation rules, background removal, grading, export, and the `ASSETS.md` schema, follow `image-sourcing-and-processing.md`.
5. Every image has one recorded source in DESIGN.md:
   - **Generated** with a named tool: record tool, model, prompt and date. Ask before any paid call.
   - **Licensed** (stock or commissioned): record the license and where it was obtained.
   - **Public domain or open-licensed** (archives, museums, agencies): record source URL, license
     and any required credit.
   - **The user's own** photographs, product captures or assets.
6. Never hotlink: download, optimise and self-host. Never use another brand's or a real person's
   imagery without rights. Code-drawn ornament does not count as imagery. A chart or diagram drawn
   from real data counts as a data graphic.
7. Direct generated images like a photographer: subject, material, light, time of day, lens,
   crop. Generate several, choose against the references, reject anything that looks like stock or
   the model's house style.
8. If no honest source exists, say so and choose the type carrier. Never fill the gap with
   ornament. Never draw LLM hand-drawn `<svg>` clipart; inline `<svg>` is only for wordmarks, real
   data charts and icon-pack paths. Moving the same shapes into canvas or WebGL is the same failure.

## 3. Derive the rest from the subject and the references
9. Collect 4 to 8 references of shipped work in the category (`../references/`) plus material from
   the subject's own world (its printed matter, signage, instruments, archive). Write take and
   ignore for each.
10. Palette, type, texture and scale come from the imagery and that material. Each decision cites
    its reference. "Not on the banlist" is not a reason.
11. Decide where the one loud thing on each screen is. Large display type is allowed; the real
    accessibility requirements are in `typography-and-color-craft.md` and do not cap display size.

## 4. Keep projects from converging
12. Before choosing tokens, list the display faces, ground colors, accent hues, hero skeletons and
    carriers of the previous builds in this workspace. Do not reuse one unless the brand owns it.
13. Render 3 first-screen directions that differ in carrier, type and palette. A human picks, or
    the critic picks pairwise against the references.
14. Put the result beside the previous builds. If a stranger would guess one designer made them,
    change the carrier or the type first.

## 5. Mechanics
15. Text over imagery meets WCAG 2.2 AA (4.5:1 normal, 3:1 large) using a local scrim, mask or
    placement, not a full-frame dark wash.
16. LCP: server-rendered headline; hero image with `width`, `height`, `fetchpriority="high"`. If a
    canvas is the carrier, a static poster renders first, the loop pauses off-screen and in hidden
    tabs, and `prefers-reduced-motion: reduce` gets a still frame.
17. Use the stack from the recipe; the stack never decides the look. Registry blocks (21st.dev,
    shadcn) are for component behaviour; follow `../recipes/reference-adaptation.md` for license
    rules (21st.dev needs an account and key, checked 2026-12-07: https://21st.dev/pricing,
    https://21st.dev/terms).
18. Two screenshot passes (1440px and 390px), each reviewed by a blind critic
    (`../prompts/05-separate-critic.md`) with the references side by side; fix P0 and P1, recapture.

## Verify before done
- [ ] DESIGN.md names the carrier, why the brief needs it, and the references behind it.
- [ ] "What real object, product or data is the first screen a picture of?" has a noun answer.
- [ ] Every image has a recorded source (tool and prompt, license, public-domain source, or the user's own); none is hotlinked.
- [ ] No widget, shader, 3D or interaction on the first screen unless it is the subject, stated in one line.
- [ ] Zero LLM hand-drawn `<svg>` clipart and zero code-drawn ornament standing in for imagery.
- [ ] Display face, ground, accent and hero skeleton are not repeated from previous builds.
- [ ] Text over imagery meets AA; LCP is text or a sized image; reduced motion gets a static state.
- [ ] Two screenshot passes were reviewed with the references side by side and P0/P1 fixed.

Sources: web.dev LCP (https://web.dev/articles/lcp), WCAG 2.2 (https://www.w3.org/TR/WCAG22/),
21st.dev pricing and terms (checked 2026-12-07), Design Brain slop review 2026-12-07, vault note
"Art Direction and Visual Assets".
