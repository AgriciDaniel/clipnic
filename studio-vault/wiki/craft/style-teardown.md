---
type: "note"
title: "Reference Video Style Teardown Method"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "practitioner"
tags: ["craft", "motion", "teardown"]
---

# Reference Video Style Teardown Method

**Answer first:** Extract reusable technique (palette, typography, easing, beat holds) from permitted reference videos into centralized tokens (`theme.ts` / `theme.rs`) without ever reproducing copyrighted logos, UI, or narration.

## Motion Principles
- **One accent, one use:** ~90% neutral stage with one reserved emphasis accent.
- **Camera moves, elements mostly hold:** Slow 3-6% ease-in-out push/pan; reserve element animation for clean 400-600ms ease-out entrances.
- **Crossfade, do not harsh-cut:** 400-800ms opacity crossfades with continuous camera motion.
- **Hold 3-5 seconds per beat:** Give viewers time to read every claim or UI mockup.

## Related Notes
- [[wiki/craft/anti-slop-video-rules|Design Brain Anti-Slop Visual Craft Rules]]
- [[wiki/engines/rea-video-forensics|rea-video Reference Forensics and VIDEO.md]]
- [[wiki/engines/reanimate-motion-loop|Reanimate Visual-Diff Motion Cloning Loop]]
- [[wiki/craft/editorial-motion-and-style-packs|Editorial Motion Grammar and Style Packs]]
- [[Workflows/WF-24-reference-to-remake.md|WF-24 Reference Forensics to Original Remake]]
