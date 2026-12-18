---
type: "note"
title: "Talking-Head Finishing Chain and Media Integrity"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "practitioner"
tags: ["engine", "talking-head", "polish"]
---

# Talking-Head Finishing Chain and Media Integrity

**Answer first:** Recorded talking-head and screen footage routes through Daniel's maintained `/video-polish` chain in `vh-polish`, `vh-transcript`, and `vh-media` (src-06, src-07).

## Approved Finishing Steps
1. Run NVIDIA Maxine Eye Contact and Studio Voice NIMs strictly one at a time on the GPU and stop containers immediately after.
2. Apply `-0.5` semitone tape pitch, 2026-11-16 Voice EQ, gentle compression, and 2-pass stereo `-14.0 +/- 0.3 LUFS` mastering with `-1.5 dB` limiter (src-07).
3. Trim dead head/tail via `silencedetect`, keep uncut backups (`non_destructive_cut`), and emit `checks/*-first.png`, `-last.png`, and `-eyes-strip.png`.
4. Promote through `vh-media::verify_full_decode` + SHA-256 atomic hard-link promotion and deliver MP4-only into `ready ones/` plus `HANDOFF.md`.

## Related Notes
- [[wiki/craft/audio-loudness-ebu-r128|Audio Loudness and EBU R 128 Mastering]]
- [[wiki/craft/caption-typography|Caption Typography, Timing, and Multi-Engine Export]]
- [[wiki/governance/engine-selection-matrix|Video Engine Selection Matrix]]
- [[Workflows/WF-003-talking-head.md|WF-003 Talking-Head Finish]]
