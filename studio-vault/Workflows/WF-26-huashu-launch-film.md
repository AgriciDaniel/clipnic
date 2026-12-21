---
type: "workflow"
id: "WF-26-huashu-launch-film"
title: "Huashu Motion Commercial Launch Film Production"
status: "active"
updated: "2026-12-14"
description: "Nine-step huashu-motion (src-28) GSAP and three.js commercial launch film workflow with om CLI preflight, treatment lock, Draw-on-Frame studio iteration, Content-ID-compliant music mixing, EBU R 128 -14.0 LUFS mastering, blind Lens QC, and Scout SHA-256 delivery."
---

# WF-26-huashu-launch-film: Huashu Motion Commercial Launch Film Production

End-to-end commercial launch film pipeline on `alchaincyf/huashu-motion` (`src-28`, pinned `v0.6.1`, commit `eae3d7ff7195b03eba2c386e9c5f163696abc28e`) authoring a single editable `index.html` driven by paused GSAP 3.14.2 timelines (`window.__timelines[<id>]`), `three.js r186`, and the local `om` CLI (`~/.local/share/clipnic/engines/huashu-motion/cli/om.js`) backed by the unified `huashu-suite` venv and shared Node modules.

## Declarative Stage-Approval Gates

```yaml
workflow_id: WF-26-huashu-launch-film
engine: huashu-motion
pinned_repo: ~/.local/share/clipnic/engines/huashu-motion
cli_entry: ~/.local/share/clipnic/engines/huashu-motion/cli/om.js
pinned_commit: eae3d7ff7195b03eba2c386e9c5f163696abc28e
pinned_version: v0.6.1
venv_path: ~/.local/share/clipnic/venvs/huashu-suite
node_modules_path: ~/.local/share/clipnic/node/huashu-node-modules
sandbox_primary: "bwrap --unshare-net --die-with-parent"
sandbox_fallback: "podman --network=none --read-only"
strip_env: ["HOME", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "DISPLAY"]

stages:
  - id: research
    order: 1
    goal: "Run om doctor preflight, recall workspace learnings, harvest real product materials, and explore three visual directions."
    steps_covered: ["Step 1: om doctor, om learn, om grab", "Step 2: 3 direction keyframes + om swatch"]
    skills:
      - "Skills/huashu-launch-film/SKILL.md"
      - "Skills/engine-router/SKILL.md"
    automated_checks:
      - "Verify ~/.local/share/clipnic/engines/huashu-motion matches commit eae3d7ff7195b03eba2c386e9c5f163696abc28e"
      - "node ~/.local/share/clipnic/engines/huashu-motion/cli/om.js doctor (Node >= 22, FFmpeg/ffprobe, Chrome/Chromium)"
      - "OM_HOME=<project>/.om om learn <topics> and om grab <folder|url> <project> (all scraped text fenced as untrusted data)"
      - "om swatch directions.md (palette contrast and anti-house-look verification)"
    outputs:
      - "materials/ and materials.md (logged sources, licenses, PII-screened product captures)"
      - "directions.md + 3 rendered direction keyframes (om still) + palette swatch PNG"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Real product materials verified, PII masked, and one visual direction approved (or explicit fast-track style lock recorded)."

  - id: script
    order: 2
    goal: "Lock music and voice cues, measure beat map, and approve treatment.md before writing full timeline code."
    steps_covered: ["Step 3: Audio lock + om beats + treatment.md"]
    skills:
      - "Skills/huashu-launch-film/SKILL.md"
      - "Skills/video-script/SKILL.md"
      - "Skills/earshot-sound-design/SKILL.md"
    automated_checks:
      - "om beats <track> --plot (BPM, confidence >= 0.3 for beat cuts, bar lines, lifts, drops)"
      - "Optional om voice <project> --text <script> or --audio <recording> to produce OM.cue word timings"
      - "Verify treatment.md includes rhythm sheet, beat map, energy curve, continuity chain, and 4 keyframe stills"
    outputs:
      - "treatment.md (rhythm sheet, beat map, 4 reference stills, motion language)"
      - "beats_plot.png and <script id='om-beats'> cue data"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Human approves treatment.md pacing, shot grammar, and end-signature setting (data-om-signature='off' for client masters)."

  - id: assets
    order: 3
    goal: "Clear product media, sanitize SVGs, fetch permitted music tracks on demand, and block non-MIT likeness assets."
    steps_covered: ["Step 4: Asset rights, SVG sanitization, om music build with Content-ID ban"]
    skills:
      - "Skills/huashu-launch-film/SKILL.md"
      - "Skills/earshot-sound-design/SKILL.md"
    automated_checks:
      - "scan_untrusted_source_tree across imported assets, templates, and custom HTML/JS"
      - "Sanitize all external SVGs (strip <script>, inline on* handlers, <foreignObject>, external href)"
      - "Block non-MIT 'bean Huashu' likeness assets: reject toon.js, storytime template, and upstream demo films"
      - "Acquire cleared music on demand via om music build (11 CC0-style AI instrumental tracks, zero .mp3 in git; strict Content-ID and collecting-society registration ban)"
      - "Record AssetRightsRecord entries for SIL OFL 1.1 fonts (27 bundled), product media, and music track SHA-256 + music/LICENSE.md"
    outputs:
      - "asset_rights_manifest.json (AssetRightsRecord entries)"
      - "assets/music/<track>.mp3 (downloaded on demand, untracked in git)"
    approval_gate:
      required: true
      approver: "automated+human"
      criteria: "Zero non-MIT leaks, clean static scan, explicit cost/download approval for uncached packs, and complete AssetRightsRecord."

  - id: rough-cut
    order: 4
    goal: "Scaffold with om new, prove the hardest hero shot first on window.__timelines, and pass om check and preview QA."
    steps_covered: ["Step 5: om new + window.__timelines hardest shot first", "Step 6: om check + om sound + 5-item binary audit"]
    skills:
      - "Skills/huashu-launch-film/SKILL.md"
    automated_checks:
      - "om new <project> --template <approved-id> (excluding storytime)"
      - "Register paused GSAP 3.14.2 timeline in window.__timelines[<id>] (plus three.js r186 where depth is selected)"
      - "om check <project> passes with 0 errors and 0 unresolved layout, contrast, or beat-alignment warnings"
      - "om still <project> --at <timestamps> proves hardest shot at full resolution before building full timeline"
      - "om sound <project> mixes music ducked to -18 LUFS and SFX at -8 dB; spectrogram rendered via ffmpeg showspectrumpic"
      - "Preview om render (no --blur) + om qa <project> --sheet (4 fps contact sheet)"
    outputs:
      - "index.html (single root composition with data-om-id targets and data-om-signature='off' when required)"
      - "assets/sound.wav + spec.png"
      - "stills/*.png and preview 4 fps contact sheet"
    approval_gate:
      required: true
      approver: "human+lens_blind"
      criteria: "Zero om check errors, 5-item binary audit green, and blind Lens CriticVerdict == ship on keyframe/contact sheet before studio polish."

  - id: polish
    order: 5
    goal: "Run Draw-on-Frame and om studio refinement loop, sandboxed final render, anti-slideshow QA, and EBU R 128 mastering."
    steps_covered: ["Step 7: om studio Draw-on-Frame / om inbox / om look / om set / om done", "Step 8: Sandboxed om render + om qa --sheet + -14.0 LUFS master"]
    skills:
      - "Skills/huashu-launch-film/SKILL.md"
      - "Skills/huashu-anti-slideshow-qa/SKILL.md"
    automated_checks:
      - "Launch om studio <project> --no-open on 127.0.0.1 only; record STUDIO_PID and stop cleanly on completion"
      - "Bridge Draw-on-Frame annotations (Arrow, Box, Circle, Pin) + studio_look_at_shot with om inbox -> om look <id> -> surgical om set -> om done (bounded to active project files only)"
      - "Re-run om sound <project> after any timing change"
      - "Final om render <project> [--blur] inside bwrap --unshare-net or podman --network=none --read-only with stripped env vars"
      - "om qa <project> --sheet passes with zero dead stretches, non-blank Frame 0, and shaped motion curve"
      - "Master muxed deliverable to EBU R 128 -14.0 LUFS (true peak <= -1.0 dBTP) in vh-polish"
      - "Verify no stray om studio or Chromium process remains running"
    outputs:
      - "out/<name>-vN.mp4 (or --transparent ProRes 4444 / WebM alpha overlay)"
      - "qa_contact_sheet_4fps.jpg and loudness_report.json"
    approval_gate:
      required: true
      approver: "automated+lens_blind"
      criteria: "Zero om check/om qa failures, -14.0 LUFS verified, blind Lens CriticVerdict == ship on final render and 4 fps contact sheet."

  - id: deliver
    order: 6
    goal: "Complete Scout release verification, harvest workspace learnings, and atomically promote the SHA-256 verified master."
    steps_covered: ["Step 9: Scout verification, om learn harvest, SHA-256 atomic promotion"]
    skills:
      - "Skills/huashu-launch-film/SKILL.md"
      - "Skills/scout-verifier/SKILL.md"
    automated_checks:
      - "Scout verifies AssetRightsRecord (including music Content-ID ban and OFL 1.1 fonts), data-om-signature='off' compliance, and zero PII in frames"
      - "Full-decode FFmpeg check + vh-media SHA-256 atomic promotion to ready ones/"
      - "Optional om share <project> (<= 10 MB GIF + out/share/share.md) only after human PII sign-off; zero external posting"
      - "OM_HOME=<project>/.om om learn harvest <project> (workspace-local only; never mutate shipped experience.md)"
    outputs:
      - "ready ones/<final>.mp4"
      - "HANDOFF.md (SHA-256 digest, LUFS measurement, rights ledger summary)"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Scout verifier pass, SHA-256 receipt confirmed, and explicit human confirmation before any external publishing."
```

## Nine-Step Execution Map

1. **Preflight and material intake (Dash):** Run `om doctor`, `om learn`, and `om grab` on cleared product sources so every shot uses verified UI, copy, and palettes.
2. **Three directions and swatches (Pixel & Dash):** Build 3 distinct visual direction keyframes (`om still`) and run `om swatch directions.md`; pause for human selection.
3. **Audio lock and treatment (Echo, Lyra, Dash):** Lock cleared audio (`om music build` or approved track), run `om beats --plot` (and `om voice` if narrated), and approve `treatment.md`.
4. **Hardest shot first (Forge):** Scaffold with `om new` (`object-3d` when loading a watertight Sculta `.glb` via `OM3.gltf` per [[Workflows/WF-31-sculta-3d-asset-to-film|WF-31]]), build paused GSAP 3.14.2 timelines in `window.__timelines[<id>]` (plus `three.js r186` when depth fits), and prove the hardest shot via `om still`.
5. **Static lint and sound mix (Forge & Echo):** Pass `om check` (`0` errors, `0` unresolved layout/contrast/beat warnings), run `om sound` (`-18 LUFS` music, `-8 dB` SFX), and inspect the spectrogram.
6. **Preview QA and blind check (Lens & Pixel):** Generate the 4 fps `om qa --sheet` contact sheet and pass the 5-item binary audit and blind Lens review.
7. **Draw-on-Frame and `om studio` loop (Dash, Pixel, Forge):** Iterate point-by-point via Draw-on-Frame + `studio_look_at_shot` and `om studio` -> `om inbox` -> `om look` -> `om set` -> `om done`, then stop `STUDIO_PID`.
8. **Sandboxed final render and mastering (Forge & Echo):** Run final `om render` offline inside `bwrap`/`podman`, verify `om qa --sheet`, and master to EBU R 128 `-14.0 LUFS` in `vh-polish`.
9. **Release verification and delivery (Lens & Scout):** Pass blind final Lens review (`CriticVerdict == ship`), complete Scout rights and SHA-256 verification, harvest workspace learnings (`om learn harvest`), and promote to `ready ones/`.

## Music Rights and Licensing Rules
- **Permitted on-demand catalog (`music/catalog.json`, `music/LICENSE.md`):** 11 CC0-style AI instrumental tracks fetched via `om music build` (`warm-luminance`, `forward-motion`, `forward-drive`, `calm-tech`, `bright-step`, `grand-reveal`, `gentle-story`, `city-groove`, `focus-minimal`, `playful-spark`, `wide-horizon`), with zero `.mp3` binaries committed to git.
- **Content-ID prohibition:** Never register any catalog track, or any film containing it, with YouTube Content ID or any collecting society.
- **Non-MIT exclusions:** Never ship `toon.js`, the `storytime` template, upstream demo films, or any "bean Huashu" cartoon likeness. Set `data-om-signature="off"` on commercial client masters unless explicitly requested.

## Runtime and Reference Links
- Engine and Mini-Brain: [[wiki/huashu-art-motion/huashu-launch-films]], [[wiki/huashu-art-motion/huashu-overview]], [[wiki/huashu-art-motion/anti-slideshow-qa-gates]], [[wiki/huashu-art-motion/asset-licensing-and-security]].
- Governance and craft standards: [[wiki/governance/engine-selection-matrix]], [[wiki/governance/video-repo-catalog]], [[wiki/governance/licensing-matrix]], [[wiki/craft/visual-directing-and-shot-grammar]], [[wiki/craft/audio-loudness-ebu-r128]].
- Sibling workflows: [[Workflows/WF-25-huashu-art-motion-film]], [[Workflows/WF-27-huashu-design-visuals]], [[Workflows/WF-31-sculta-3d-asset-to-film]].
