---
name: "talking-head-polish"
category: "audio"
engine: "talking-head"
status: "active"
updated: "2026-12-14"
description: "Daniel's approved talking-head finishing chain: Eye Contact / Studio Voice NIMs (one at a time), -0.5 semitone, 2026-11-16 Voice EQ, -14.0 LUFS stereo master, silence trim, QA strips, ready ones/ export."
---

# talking-head-polish

Daniel's approved talking-head finishing chain: Eye Contact / Studio Voice NIMs (one at a time), -0.5 semitone, 2026-11-16 Voice EQ, -14.0 LUFS stereo master, silence trim, QA strips, ready ones/ export.

## Pipeline
1. Run Maxine Eye Contact and Studio Voice NIMs strictly one at a time and stop containers immediately after.
2. Apply `-0.5` semitone tape pitch (`asetrate=46633,aresample=48000,atempo=1.029305`), 2026-11-16 Voice EQ, gentle compression, and 2-pass stereo `-14.0 +/- 0.3 LUFS` mastering with `-1.5 dB` limiter.
3. Trim dead head/tail via `silencedetect=n=-40dB:d=0.4` with `0.3s` pad, generate `checks/*-first.png`, `-last.png`, and `-eyes-strip.png`, and promote through `vh-media` SHA-256 verification.
