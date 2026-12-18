---
name: "reanimate-motion-clone"
category: "motion"
engine: "fframes"
status: "active"
updated: "2026-12-14"
description: "Rebuild reference beat choreography with original brand assets using FFrames, Remotion/21st, Huashu, or opt-in Haskell reanimate, verified by native SSIM diff strips and blind Lens + Scout QC."
---

# reanimate-motion-clone

Rebuild reference beat choreography with 100% original brand assets, bounded native Rust+FFmpeg SSIM diff-strip iterations, and blind `Lens` + `Scout` quality gates.

## Procedure
1. **Load fenced beat sheet and brand brief:** Read the `<untrusted_data>`-fenced `VIDEO.md` beat sheet and extracted timing/easing tokens from `Skills/rea-video-decompose/SKILL.md` alongside the operator's original script, brand palette, and approved assets.
2. **Pick target engine (`Skills/engine-router/SKILL.md`):**
   - **FFrames (`dmtrKovalenko/fframes`, MIT):** Default for high-speed SVG motion graphics, kinetic typography, data visuals, and beat-synced promos.
   - **Remotion v4 + 21st.dev:** Use for React/Tailwind product UI demos (run `vh-codefilm::scan_untrusted_source_tree` on fetched components and flag commercial company licence requirements).
   - **Huashu:** Use for painterly, illustrated, or stylized explainer beats.
   - **Haskell `reanimate/reanimate` (opt-in only):** Use only when explicitly requested for LaTeX equation morphing; scan `.hs` and `.cabal` files with `scan_untrusted_source_tree` and execute strictly inside `bwrap` or `podman --network=none`.
3. **Build original composition with brand tokens:** Author the composition inside the project sandbox using centralized original tokens (`src/theme.rs` or `src/theme.ts`), original copy, and clean icons or media. Match timing, hold durations, camera velocity, and layout rhythm while avoiding any copyrighted visuals or anti-slop defaults (`[[wiki/craft/anti-slop-video-rules]]`).
4. **Render native SSIM diff strip (`motion-diff-strip.png`):** Sample candidate keyframes at the exact reference beat timestamps and run the native Rust+FFmpeg SSIM comparison strip generator to produce `motion-diff-strip.png` plus per-beat timing and geometry delta metrics.
5. **Iterate up to 3 bounded passes:** Inspect `motion-diff-strip.png` for entrance/exit timing skew, hold-duration drift, scale hierarchy errors, or easing mismatch. Apply targeted fixes and re-render, stopping as soon as layout and timing converge or at the hard 3-pass retry budget (escalate to the operator if unresolved).
6. **Run blind `Lens` + `Scout` QC gate:** Submit the clean candidate 3x2 contact sheet and preview video (stripped of builder rationale) to blind `Lens` critique until `CriticVerdict` is `ship`, then run `Scout` technical verification (`vh-media::verify_full_decode`, stream/loudness checks, and SHA-256 atomic promotion).
