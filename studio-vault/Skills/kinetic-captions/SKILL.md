---
name: "kinetic-captions"
category: "captions"
engine: "all"
status: "active"
updated: "2026-12-14"
description: "Parakeet TDT 0.6B v2 word timestamps with mishear dictionary, 2x42 Onest Medium 64 .ass/.srt, @remotion/captions JSON, and FFrames WebVTT."
---

# kinetic-captions

Parakeet TDT 0.6B v2 word timestamps with mishear dictionary, 2x42 Onest Medium 64 .ass/.srt, @remotion/captions JSON, and FFrames WebVTT.

## Caption Rules
1. Apply `KNOWN_MISHEARS` (`cloud code -> Claude Code`, `codecs -> Codex`, `herder -> Herdr`, `takumi -> Takumi`).
2. Enforce `<= 2` lines and `<= 42` characters per line positioned clear of face bubbles and lower-third safe zones.
3. Emit `.srt`, 1440p `.ass` (Onest Medium 64), `@remotion/captions` JSON (`render_remotion_captions_json`), and FFrames WebVTT (`render_webvtt`).
