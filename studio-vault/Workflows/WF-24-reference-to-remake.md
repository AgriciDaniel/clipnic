---
type: "workflow"
id: "WF-24-reference-to-remake"
title: "Reference Forensics to Original Remake"
status: "active"
updated: "2026-12-14"
description: "Decompose a permitted reference video with rea-video, rebuild original choreography via bounded SSIM diff-strip iteration, verify with blind Lens and Scout SHA-256 gates, and export MP4-only to ready ones/."
---

# WF-24-reference-to-remake: Reference Forensics to Original Remake

Decompose a permitted reference video with `rea-video` (or native Rust+FFmpeg fallback), rebuild its pacing and motion grammar with 100% original brand assets via bounded SSIM diff-strip iterations, pass blind `Lens` and `Scout` gates, and deliver MP4-only masters into `ready ones/`.

## Stage Approval Gates

```yaml
workflow_id: "WF-24-reference-to-remake"
sequence:
  - research
  - script
  - assets
  - rough-cut
  - polish
  - deliver
stages:
  research:
    owners: ["Iris", "Vale"]
    skill: "Skills/rea-video-decompose/SKILL.md"
    outputs: ["VIDEO.md", "beat-sheet.json", "reference-contact-sheet.png"]
    gate: "Input rights confirmed, CaMeL <untrusted_data> fencing applied, zero copyrighted assets copied"
    approval_required: true
  script:
    owners: ["Lyra", "Vega"]
    outputs: ["script.md", "storyboard-beats.md"]
    gate: "100% original copy aligned to extracted beat hold durations and cut cadence"
    approval_required: true
  assets:
    owners: ["Tess", "Echo", "Forge"]
    outputs: ["src/theme.rs", "brand-assets/", "audio-bed.wav"]
    gate: "Engine selected via engine-router, scan_untrusted_source_tree passed, opt-in Haskell sandbox approved if requested"
    approval_required: true
  rough-cut:
    owners: ["Dash", "Forge"]
    skill: "Skills/reanimate-motion-clone/SKILL.md"
    outputs: ["rough-cut.mp4", "motion-diff-strip.png"]
    gate: "Timing and geometry deltas converged within max 3 bounded SSIM diff-strip passes"
    approval_required: true
  polish:
    owners: ["Echo", "Lumen", "Lens"]
    outputs: ["master-candidate.mp4", "contact-sheet-3x2.png", "lens-verdict.json"]
    gate: "Audio mastered to -14.0 LUFS stereo, WCAG 2.2 AA caption contrast >= 4.5:1, blind Lens CriticVerdict == ship"
    approval_required: true
  deliver:
    owners: ["Scout", "Kite"]
    outputs: ["ready ones/<slug>.mp4", "HANDOFF.md"]
    gate: "Scout vh-media::verify_full_decode passed, SHA-256 atomic promotion complete, MP4-only in ready ones/"
    approval_required: true
```

## Gates
1. **Research (`rea-video-decompose`):** Confirm reference rights (`Vale`), run `Skills/rea-video-decompose/SKILL.md` in `~/.local/share/clipnic/venvs/rea-video` (or native Rust+FFmpeg fallback), wrap OCR/transcript/`VIDEO.md` output in `<untrusted_data>` tags, and extract timing, palette, typography, and easing tokens only.
2. **Script:** Draft 100% original narration, on-screen copy, and beat assignments (`Lyra`, `Vega`) matched to the extracted hold cadence (3-5s per beat) with zero lifted text.
3. **Assets and Engine Selection:** Freeze target engine (`FFrames` default, `Remotion/21st` for React UI, `Huashu` for painterly/explainer, or explicit opt-in `bwrap`/`podman --network=none` Haskell `reanimate`), centralize brand tokens in `src/theme.rs` or `src/theme.ts`, and pass `vh-codefilm::scan_untrusted_source_tree` on all imported code.
4. **Rough Cut (`reanimate-motion-clone`):** Build the original composition (`Dash`, `Forge`), render native Rust+FFmpeg `motion-diff-strip.png`, and iterate up to 3 bounded passes until entrance/exit timing and layout geometry converge.
5. **Polish and Blind `Lens` Review:** Master stereo audio to `-14.0 LUFS` (`Echo`), verify WCAG 2.2 AA caption readability (`Lumen`), emit a clean 3x2 contact sheet (`hub_live`), and obtain `CriticVerdict: ship` from blind `Lens` review without exposing builder rationale.
6. **Verify and Deliver (`Scout` + `Kite`):** Run `Scout` full-decode validation (`vh-media::verify_full_decode`) and `SHA-256` atomic promotion (`promote_atomic`), export MP4-only masters into `ready ones/`, and write `HANDOFF.md`.
