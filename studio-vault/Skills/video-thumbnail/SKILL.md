---
name: video-thumbnail
description: Create high-CTR YouTube thumbnails using Daniel's approved light composite 4K plates, $0 agy creative art + exact text/logo compositing, real proof_kit.py screenshots, headline-to-face gap checks, variety checks, and < 2 MB JPEG export.
category: packaging
engine: talking-head
---

# Video Thumbnail Production (`video-thumbnail`)

Canonical studio skill for YouTube thumbnails aligned with Daniel's approved `~/.claude/skills/thumbnail/SKILL.md` standards.

## Approved Routes (Pick First)

1. **`agy` art + exact composite ($0 default for new creative art):**
   - Generate text-free 16:9 art from Daniel's real reference photos via `agy` (Google AI Ultra, `$0`) leaving clear room for typography.
   - Composite exact Inter Display Bold headlines, Instrument Serif Italic kickers, and real bare brand logos (no glossy tiles) on top.
2. **Light composite house default (4K `3840x2160` plates):**
   - Reuse approved free studio plates in `~/.claude/skills/thumbnail/assets/plates/` first (`daniel-smile-{laugh,tilt,up}-2026-12-11.jpeg`).
   - Only plan new Nano Banana 2.1 plates (`plates_nb21.py` dry-run plan + cost disclosure + explicit human approval) when a new outfit or look is requested. Never use colored rim light.
3. **Proof thumbnails (real screenshots, never redrawn fake charts):**
   - Use Daniel's real screenshots (Search Console, PageSpeed, GitHub stars, metrics) composited as tilted cards via `proof_kit.py` (`shot`, `circled_shot` with thin red loop `sw 4.5`, `peek`, `person`, `headline`).
   - Never crop off half a phone preview, ring, or metric label.

## Mandatory Quality Gates

1. **Headline-to-face gap check:** Verify at least `60 px` gap on 4K light composite (flag any `< 20 px` gap on proof cards) and inspect full-resolution crops, never downscaled previews alone.
2. **Bottom-right corner clear:** Leave room for the YouTube timestamp badge.
3. **Variety check:** Run `proof_kit.py variety A B C` before Test & Compare handoff; change layout geometry, not only words.
4. **Upload export:** Deliver `3840x2160` JPEGs strictly under `2 MB` into `upload-4k/` alongside a labelled contact sheet.
5. **Titles:** Provide crisp Title Case titles under ~60 characters that complement (never repeat) thumbnail text, using only verified real numbers.
6. **Zero dashes and zero unapproved spend:** Never use em or en dashes anywhere, and require explicit approval before any paid Nano Banana API call.
