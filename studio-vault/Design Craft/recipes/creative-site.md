# Recipe: creative, award-style or portfolio site

Goal: an experience built from the subject's own material (its work, imagery, objects, story),
without breaking accessibility or performance.

## Stack (pick only what the concept needs)
- GSAP 3.15 (`gsap`) with ScrollTrigger and SplitText (free, proprietary "no charge" license: fine for client sites, not for building a competing animation tool).
- Lenis (`lenis`) only when scroll is the story; disable under reduced motion and on touch.
- 3D only when the object is best seen rendered: `three` r187 with `@react-three/fiber` 9 and `@react-three/drei`; WebGL2 fallback for WebGPU; `@gltf-transform/core` for Meshopt/Draco plus KTX2.
- Page transitions: native View Transitions or Swup (`swup`) for multi-page sites.

## Budgets
- 3D payload above the fold: 3 to 5 MB max; DPR capped at 2; render loop paused off-screen and in hidden tabs.
- Static poster renders first (LCP); canvas loads after hydration via dynamic import.
- Split text keeps an accessible label on the parent and hides the split spans (`aria-hidden="true"`).

## Steps
1. Study real anatomy in `../references/` and collect 4 to 8 references with take and ignore. Choose the carrier and source the imagery per `../techniques/art-direction-and-visual-assets.md`. A shader, 3D scene or instrument is the carrier only when it is the work itself.
2. Storyboard the scroll in chapters from the material, not a section template; scroll moves real material, not ornament. Each chapter has a static reduced-motion state, and each motion has a one-line job.
3. One designed theme. Build the static page first, then layer timelines.
4. Test keyboard navigation through pinned sections and the reduced-motion path.
5. Profile with Lighthouse mobile and a mid-range Android throttle; screenshots at 390px and 1440px beside the references; blind critic pass (`../prompts/05-separate-critic.md`).

## Avoid
Locomotive Scroll v4 patterns (v5 is rebuilt on Lenis), Theatre.js for new work (dormant since 2024-04), curtains.js (dormant), SplitType and Splitting.js (dormant), code-drawn ornament as the hero (rings, contours, starfields, particle fields).
