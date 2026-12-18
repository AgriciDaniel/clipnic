---
type: "note"
title: "Audio Loudness and EBU R 128 Mastering"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["craft", "audio", "lufs"]
---

# Audio Loudness and EBU R 128 Mastering

**Answer first:** Every final stereo deliverable targets `-14.0 +/- 0.3 LUFS` integrated loudness measured by FFmpeg `ebur128` (src-06, src-07) with true-peak limiting at `-1.5 dBTP`.

- Measure integrated loudness via `ffmpeg -nostats -i <clip> -filter_complex ebur128 -f null -` (src-06).
- Duck music beds `-20` to `-24 dB` under dialogue in `vh-edl` or FFrames `AudioMap` (src-04).
- Never accept a render whose audio clips or drifts from the video clock.

## Related Notes
- [[wiki/engines/talking-head-polish|Talking-Head Finishing Chain and Media Integrity]]
- [[wiki/craft/earshot-agent-sound-design|Earshot Local Agent Sound Design]]
- [[wiki/engines/fframes|FFrames Rust Programmatic Video Engine]]
- [[wiki/deliverables/Health Scorecard|Health Scorecard]]
