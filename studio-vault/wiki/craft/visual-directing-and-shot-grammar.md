---
type: "note"
title: "Visual Directing and Shot Grammar"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "practitioner"
tags: ["craft", "directing", "shot-grammar", "dinoctor", "visual-qc"]
---

# Visual Directing and Shot Grammar

**Answer first:** Effective directing pairs an intentional shot progression and separated audio lanes with a mandatory `studio_look_at_shot` visual check before moving to the next scene, preventing framing, overlap, and contrast defects from compounding downstream (`src-19`, `src-08`).

## Shot-Type Progression and Visual Pacing

Structure each narrative beat around a purposeful visual arc distilled from Dinoctor (`src-19`) and editorial craft:

1. **Establishing:** Orient the viewer in space, context, or interface layout before asking them to read details.
2. **Medium:** Introduce the primary subject, narrator, or active workspace window at comfortable reading distance.
3. **Detail / Proof:** Punch in on the exact archival document, metric, UI control, or artifact that proves the spoken claim.
4. **Payoff:** Resolve the beat with a reaction, result state, or visual synthesis before resetting context for the next scene.

Match hold durations to viewer comprehension:
- Hold documentary and desktop explainer proof beats for `3-5s` so viewers can read evidence without racing the voiceover.
- Reset visual framing every `2-3s` in `9:16` vertical shorts while keeping text overlays steady enough to read at phone scale.
- Never let a static slide sit unchanged past the spoken idea it supports, and never cut faster than a viewer can parse the focal element.

## Composition Grid, Safe Zones, and Accessibility

- Anchor subjects, headlines, and UI callouts on a clean 3x3 rule-of-thirds grid or deliberate center lock; avoid drifting subjects into frame edges.
- Respect aspect-specific safe margins:
  - **16:9 widescreen (`1920x1080`):** Keep titles and lower thirds inside the `10%` outer safe margin and reserve the lower-center band for `2 x 42` captions so graphics and subtitles never collide.
  - **9:16 vertical (`1080x1920`):** Keep captions and focal subjects clear of the top `12%` status/header zone, the bottom `22%` title/description overlay, and the right `15%` platform action rail.
- Maintain WCAG 2.2 AA `>= 4.5:1` contrast for all captions, lower thirds, and callout badges, with legible sizing at mobile viewport scale and `reduce_motion` compatible pacing (`src-08`).

## Intentional Camera Motion vs Monotonous Zoom Spam

Every camera move must earn its place through narrative intent rather than filling dead air:
- Use at most one purposeful move per clip (`slow-push-in` for focus, `proof-punch-in` for inspection, `detail-glide-left` for wide archival plates, or `context-pull-back` for reveal), followed by a `comprehension-hold`.
- Avoid monotonous alternating zoom-in/zoom-out spam across consecutive clips; `Scout` flags more than two consecutive aggressive moves without a stillness beat as a `perpetual-motion` anti-slop failure.
- **`Move on screen` transform discipline:** Author position, scale, and framing transitions strictly as native `ClipKeyframe` marks (`target_x`, `target_y`, `scale`, `ease_in_ms`, `ease_out_ms`) with clean cubic-bezier ease ramps. Verify source resolution headroom before scaling past `1.25x` and confirm transformed bounds never expose black canvas borders.

## Separated Audio Lanes (`VOICE`, `MUSIC`, `SOUNDS`)

Keep the soundscape modular across three distinct lanes so speech stays crisp and timing remains editable:
- **`VOICE`:** Line-by-line script blocks that set scene timing and cut rhythm. Keep `VOICE` locked via `sync_link` to the visual beats it describes.
- **`MUSIC`:** Continuous tonal bed ducked `-20` to `-24 dB` underneath active `VOICE`, rising only during intentional transition breathers.
- **`SOUNDS`:** Live-tap accent SFX (shutter clicks, document turns, soft UI taps, restrained low swells) spotted tightly to visual contact frames and mixed below dialogue peak levels.

## Mandatory `studio_look_at_shot` Verify-Before-Moving-On Rule

Before advancing to the next scene or declaring any timeline edit complete, the directing agent MUST inspect the rendered or annotated frame with `studio_look_at_shot` (`src-19`). Verify five non-negotiable criteria:

1. **Framing and crop:** Primary subject or UI target sits cleanly on the composition grid with zero awkward edge clipping or unintended letterboxing.
2. **Zero overlap:** Faces, proof callouts, lower thirds, and captions never stack on top of one another.
3. **Safe margins:** All text and key visuals stay strictly inside `16:9` or `9:16` platform safe zones.
4. **Contrast and legibility:** Captions and overlays clear WCAG 2.2 AA `>= 4.5:1` contrast (`src-08`) against the actual background pixels of that frame.
5. **Draw-on-Frame directives:** Every reviewer markup (`Arrow`, `Box`, `Circle`, `Pin` composited to `work/inspect/annotated-<ms>.png` with normalized coordinates) is satisfied in the updated frame.

If any check fails, repair the current scene immediately and re-run `studio_look_at_shot`. Never carry a known framing or overlap defect forward into subsequent scenes.

## Multi-Scene Planning Tabs (`Scene 1`, `+ Scene`)

Organize multi-beat timelines into explicit scene planning tabs (`Scene 1`, `Scene 2`, `+ Scene`) aligned 1:1 with storyboard cards:
- Each tab scopes a single narrative turn, its shot progression, its line-by-line `VOICE` blocks, its visual source list, and its local `SOUNDS` accents.
- Treat `+ Scene` as a gated transition: open and assemble the next scene tab only after the current scene passes `studio_look_at_shot`.

## `Learn to direct` Quick Reference (Studio Topbar Popover)

Use these five rules as the concise operator checklist inside the Studio topbar popover:

- **One turn per scene:** Open wide to orient, cut to proof to persuade, and hold long enough to read.
- **Voice leads the cut:** Lock `VOICE` script blocks first, duck `MUSIC` cleanly underneath, and tap `SOUNDS` only on visual impact.
- **Move with purpose:** One `Move on screen` transform per shot with smooth easing, followed by stillness.
- **Guard safe zones and contrast:** Keep captions clear of faces and phone UI chrome at `>= 4.5:1` contrast.
- **Look before advancing:** Run `studio_look_at_shot` on every assembled scene and fix defects before clicking `+ Scene`.

## Related Notes

- [[wiki/craft/anti-slop-video-rules]]
- [[wiki/craft/editorial-motion-and-style-packs]]
- [[wiki/craft/zero-key-open-archive-sourcing]]
