---
type: "note"
title: "Caption Typography, Timing, and Multi-Engine Export"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "practitioner"
tags: ["craft", "captions", "accessibility"]
---

# Caption Typography, Timing, and Multi-Engine Export

**Answer first:** Enforce `2 x 42` character wrapping (`<= 2` lines, `<= 42` chars/line), apply Parakeet mishear corrections, meet WCAG 2.2 AA `>= 4.5:1` contrast (src-08), and keep captions clear of face bubbles and 9:16 Shorts UI overlays.

- Export `.srt` and 1440p `.ass` (Onest Medium 64 on a soft dark backing) for FFmpeg burn-in.
- Export `@remotion/captions` JSON via `vh_transcript::render_remotion_captions_json` for Remotion/21st kinetic captions (src-01, src-05).
- Export WebVTT via `vh_transcript::render_webvtt` for FFrames `webvtt-parser` compositions (src-04).

## Related Notes
- [[wiki/craft/anti-slop-video-rules|Design Brain Anti-Slop Visual Craft Rules]]
- [[wiki/engines/talking-head-polish|Talking-Head Finishing Chain and Media Integrity]]
- [[wiki/engines/remotion|Remotion v4 Programmatic Video Best Practices]]
- [[wiki/engines/fframes|FFrames Rust Programmatic Video Engine]]
