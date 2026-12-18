---
type: "note"
title: "Reanimate Visual-Diff Motion Cloning Loop"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "practitioner"
tags: ["engine", "reanimate", "motion", "ssim", "qc"]
---

# Reanimate Visual-Diff Motion Cloning Loop

**Answer first:** Use the iterative visual-diff motion loop inspired by `NiazMorshed2007/reanimate` (src-16) to reconstruct reference beat choreography with 100% original brand assets in FFrames (src-04), Remotion (src-01), or Huashu, verified by native Rust+FFmpeg SSIM diff strips and blind `Lens` craft critique.

## Closed-Loop Workflow (src-16, src-04, src-01)
1. **Decompose reference beat:** Load the CaMeL-fenced `VIDEO.md` beat sheet and timestamped keyframes produced by [[wiki/engines/rea-video-forensics]].
2. **Render original candidate:** Author the beat in the routed engine: native Rust `FFrames` (`dmtrKovalenko/fframes`, MIT, src-04) by default for vector motion graphics and kinetic typography, Remotion v4 + 21st.dev (src-01) for interactive React product UI, or Huashu for painterly and illustrated explainers.
3. **Compute native SSIM diff strip:** Run the Rust+FFmpeg `ssim` comparison pipeline to emit `motion-diff-strip.png`, aligning sampled reference and candidate frames across key beat timestamps alongside per-beat structural similarity and timing deltas.
4. **Critique geometry and timing deltas:** Inspect `motion-diff-strip.png` to isolate entrance/exit timing skew, hold-duration drift, spatial alignment errors, and easing curve mismatches while ignoring deliberate differences in original copy and brand colors.
5. **Bounded retry budget:** Iterate up to 3 bounded refinement passes. Once layout and timing deltas converge, pass the clean candidate 3x2 contact sheet (without builder rationale) to blind `Lens` review (`CriticVerdict`: `ship` | `revise` | `reject`) and `Scout` technical verification.

## Structural Timing Matching vs. Plagiarism
- **Permitted structural alignment:** Shot duration (3-5s holds), cut cadence, entrance/exit easing envelopes (400-600ms ease-out), slow camera push/pan velocity, and focal grid geometry.
- **Prohibited copying:** Verbatim reference copy, competitor palettes, copyrighted logos, proprietary UI screenshots, or pixel-identical clones.
- Route every candidate color, typeface, and icon through centralized original brand tokens (`src/theme.rs` or `src/theme.ts`) and pass [[wiki/craft/anti-slop-video-rules]]. Treat SSIM output as a structural convergence signal across passes, never a goal to reach 1.0 pixel duplication.

## Related Notes
- [[wiki/engines/rea-video-forensics]]
- [[wiki/engines/fframes]]
- [[wiki/craft/anti-slop-video-rules]]
