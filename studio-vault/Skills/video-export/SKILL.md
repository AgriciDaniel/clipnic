---
name: "video-export"
category: "delivery"
engine: "all"
status: "active"
updated: "2026-12-14"
description: "Encode final delivery masters with full-decode verification and SHA-256 atomic promotion."
---

# video-export

Encode final delivery masters with full-decode verification and SHA-256 atomic promotion.

Stage into `.vh-stage-*`, verify full ffmpeg decode, promote atomically into `deliverables/`, and clean any failed stage files.
