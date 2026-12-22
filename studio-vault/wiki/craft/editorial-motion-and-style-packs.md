---
title: Editorial Motion Grammar and Style Packs
type: craft
status: active
updated: 2026-12-22
tags:
  - craft
  - motion
  - style-packs
  - remotion
  - fframes
---

# Editorial Motion Grammar and Style Packs

Clipnic v10 ports the deterministic motion grammar, keyframe easing curves, 6 editorial style packs, and 36-component proof catalog cleanly into native Rust (`vh-timeline`, `vh-edl`, and `vh-codefilm`).

## Deterministic Keyframe Easing

All timeline and code-video interpolation uses deterministic, reproducible math:
- `linear`: constant velocity for continuous drifts and progress rails.
- `ease-in`, `ease-out`, `ease-in-out`: exact 64-iteration bisection CSS cubic-bezier curves.
- `spring`: normalized analytic under-damped spring (`decay = 6.0`, `frequency = 12.0`) that settles cleanly at `1.0` without frame-rate drift.
- `hold`: step hold for comprehension pauses before the next beat.

## Anti-Slop Motion Discipline

- Use at most one purposeful camera move per clip (`slow-push-in`, `proof-punch-in`, `detail-glide-left`, `context-pull-back`) followed by a `comprehension-hold` so viewers can read evidence.
- Scout's visual QC gate flags more than two consecutive aggressive moves without a stillness beat (`perpetual-motion` warning).
- Every generated bridge clip (made elsewhere and imported) passes `SSIM` endpoint continuity (`>= 0.995` triggers a 1-frame duplicate anchor trim) and `signalstats` luma-jump inspection.

## Six Editorial Style Packs

- Light editorial: `Porcelain Coral`, `Porcelain Sage`, `Porcelain Rose`.
- Dark studio: `Graphite Coral`, `Graphite Mint`, `Graphite Rose`.

## Related Notes

- [[anti-slop-video-rules]]
- [[caption-typography]]
- [[style-teardown]]
