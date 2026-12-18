# Source src-16: NiazMorshed2007/reanimate Iterative Visual-Diff Motion Cloning Loop

- **Origin:** `https://github.com/NiazMorshed2007/reanimate` (visual-diff motion cloning and iterative frame refinement workflow)
- **Source type:** `practitioner`
- **Retrieved:** `2026-12-14`
- **Refresh due:** `2027-01-13`
- **Confidence:** `practitioner`
- **Immutable local capture:** Captured as the iterative visual-diff motion refinement protocol in Video Hub Pro (`wiki/engines/reanimate-motion-loop.md` and `wiki/governance/video-repo-catalog.md`). Runs locally with frame extraction and SSIM/pixel-diff scoring.
- **Key claims:**
  - `NiazMorshed2007/reanimate` pairs reference frame targets against code-rendered frames using automated visual-diff and SSIM metrics in a bounded refinement loop until motion geometry, timing, and layout converge.
  - Visual-diff loops prevent blind code generation by forcing deterministic frame checks at key timestamps before full-sequence encoding.
  - Iterations must stay bounded by explicit retry caps and wall-clock timeouts inside a stripped sandbox (`env_clear()`), avoiding unbounded compute or external telemetry.
