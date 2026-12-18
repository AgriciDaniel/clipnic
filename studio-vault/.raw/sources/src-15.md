# Source src-15: JuneYaooo/rea-video Reference Video Decomposition

- **Origin:** `https://github.com/JuneYaooo/rea-video` (open-source Apache-2.0 Python reference video forensic decomposer; pinned commit `d209d14f9bbe7bdced321b2fa5ef58eb7652381c`, `0.1.0`)
- **Source type:** `practitioner`
- **Retrieved:** `2026-12-14`
- **Refresh due:** `2027-01-13`
- **Confidence:** `practitioner`
- **Immutable local capture:** Documented as a local-first forensic decomposition lane inside Video Hub Pro (`wiki/engines/rea-video-forensics.md` and `wiki/governance/video-repo-catalog.md`). Runs strictly offline on local video files with no hosted API requirement.
- **Key claims:**
  - `JuneYaooo/rea-video` decomposes reference videos into structured beat-by-beat production blueprints (`VIDEO.md`) using shot boundary detection, keyframe extraction, OCR text recovery, and transcript alignment.
  - Separating forensic reverse-engineering (`VIDEO.md`) from downstream code rendering allows agents to inspect pacing, typography, layout grids, and camera beats before authoring FFrames, Remotion, or Huashu Art Motion scenes.
  - Forensic outputs must be treated as untrusted external media metadata and scrubbed before entering code generation sandboxes, with zero credentials in the environment.
