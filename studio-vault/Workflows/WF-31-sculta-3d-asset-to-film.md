---
type: "workflow"
id: "WF-31-sculta-3d-asset-to-film"
title: "Sculta 3D Asset to Film"
status: "active"
updated: "2026-12-20"
description: "Take a dimensioned product brief through strict Sculta export, preview approval and a timed 3D product shot."
---

# WF-31-sculta-3d-asset-to-film: Sculta 3D Asset to Film

Use [[Skills/sculta-3d-modeling/SKILL.md|sculta-3d-modeling]] and [[Stations/sculta.md|Sculta station]] for geometry (src-32). Keep the animation and shot timing in the chosen film engine.

## Declarative Stage-Approval Gates

```yaml
workflow_id: WF-31-sculta-3d-asset-to-film
engine: sculta
pinned_version: v0.4.7
pinned_commit: 72f85d57e766fcaab7cf7d23e638c77cd653566a
stage_gates:
  - stage: research
    owner: Iris
    gate: "Sources cited, reference VIDEO.md fenced as untrusted_data, rights checked"
    approval: auto_on_pass
  - stage: script
    owner: Lyra
    gate: "Dimensions, shot timing and camera path approved"
    approval: operator_required
  - stage: assets
    owner: Tess
    gate: "AssetRightsRecord and ATTRIBUTIONS.md written, strict GLB export, geometry and quad preview approved"
    approval: operator_required
  - stage: rough-cut
    owner: Dash
    gate: "Timed camera move and framing checked with studio_look_at_shot (built with Forge)"
    approval: operator_required
  - stage: polish
    owner: Lens
    gate: "Anti-slideshow gate green, blind Lens CriticVerdict pass, EBU R 128 -14.0 LUFS verified when audio is present (N/A for silent Path 1 clips)"
    approval: blind_critic_and_verifier
  - stage: deliver
    owner: Scout
    gate: "Full-decode SHA-256 atomic promotion, MP4-only export to ready ones/, HANDOFF.md written"
    approval: verifier_pass
```

## Execution map

1. Verify reference rights, scale and provenance. Require single-use approval before installing the external CLI. Keep the .blend bridge disabled.
2. Lock the hero angle, reveal beat and end frame in the storyboard. Match materials to `work/STYLE.md`.
3. Store Sculta-Pipe, lint (`findings` clean) and inspection JSON, strict `.glb`, quad PNG and dimensioned SVG under `work/3d/<asset>/`. Stop on failed checks. Review the four views with `studio_look_at_shot` before asset sign-off.
4. Choose the delivery path:
   - **Path 1 (Zero-GPU native animated MP4):** Run `clipnic sculta render-video` or MCP `studio_media_tool(action="sculta", sculta_action="render_video")` with parametric `t` motion and a camera preset (`hero_arc`, `orbit`, `dolly_in`, `elevate`, `static`) to produce a silent BT.709 `work/3d/<asset>/clip.mp4` (`256..=1920 x 256..=1080`, `12..=60 fps`, `duration * fps <= 600` frames, requires FFmpeg `libx264`) plus `scene.glb` and `preview.png`.
   - **Path 2 (Cinema studio PBR film):** In [[Workflows/WF-26-huashu-launch-film|huashu-motion]] (src-28), scaffold the `object-3d` template, set `data-om-signature="off"` on `#film` for clean delivery, copy `scene.glb` into `assets/`, and load it via `OM3.gltf('assets/scene.glb')` (which wraps Three.js r186 `GLTFLoader` over XHR/Blob so local `.glb` loads cleanly over `file://`). Normalize the Y-up SI-meter GLB onto `y = 0` with `THREE.Box3`, wrap named parts in local pivots for animation, drive motion from the paused GSAP timeline (`OM3.film` + `OM.space`), and check first, middle, and last frames. Alternatively use Remotion with React Three Fiber after license review. Place the resulting clip at its approved duration in the vh-edl HybridStoryboard.
5. Check highlights, edge shimmer and motion continuity at playback speed. Run blind Lens review and verify stereo loudness at -14.0 LUFS whenever the deliverable includes audio (silent Path 1 clips skip loudness until mixed with sound).
6. Have Scout verify full decode and SHA-256 before atomic delivery. Record source and output paths in HANDOFF.md so revisions can reuse the model.
