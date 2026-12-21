---
type: "note"
title: "Sculta 3D Assets for Film"
created: "2026-12-20"
updated: "2026-12-20"
status: "active"
confidence: "evidence-based"
tags: ["engine", "sculta", "3d"]
---

# Sculta 3D Assets for Film

**Answer first:** Build watertight product geometry with Sculta, then either render a zero-GPU animated MP4 directly via Clipnic `render_video` (`--camera` + parametric `t`) or load the approved .glb into huashu-motion with `OM3.gltf` (Three.js r186 GLTFLoader over XHR/Blob for `file://`) for studio PBR lighting, cyclorama shadows, camera moves, and animation (src-32, src-28). Sculta replaces headless Blender for this modeling step.

## Process boundary (src-32)

Clipnic runs wrong-nebula/sculta v0.4.7 (GPL-3.0-or-later) out-of-process only. Resolve `sculta` or `sculta-mcp` in `~/.local/share/clipnic/engines/sculta/bin/` or on PATH. No sculta-* Cargo dependencies, copied GPL code or .blend bridge. Follow [[wiki/governance/licensing-matrix]].

## Model and verify (src-32)

- Author Sculta-Pipe with named parts and semantic selectors like `top_rim`. Use `--no-fs` by default. For required local imports restrict access with `--allow-import-dir DIR`.
- Check Layer A craftsmanship and the contact graph with `sculta lint --json` and inspect all `findings` (such as `PART_INTERSECTION`). Run `eval --strict` and reject exit 3 for WT!=ok, NM>0 or SCULTA_BOOLEAN_APPROXIMATE. Confirm exported geometry with `sculta inspect --json`.
- Export all parts with `--scene`. GLB exports automatically converted to Y-up (`sculta_yup: true`) in SI meters with preserved part node names, PBR metallic/roughness materials, and LSCM UV unwrapping. For fabrication use analytic B-Rep STEP AP214 where supported, or mesh formats 3MF, STL and OBJ.
- Review the CPU-rendered PNG with `--view quad` or isolate front, back, right, left, top or iso. Use `--camera FILE` (or Clipnic `render_video` with `hero_arc`, `orbit`, `dolly_in`, `elevate`, or `static` plus parametric `t`) for animated shots, and `--draw` for a dimensioned SVG.

## Film handoff

Follow [[Stations/sculta.md|Sculta station]] and [[Workflows/WF-31-sculta-3d-asset-to-film.md|WF-31]]. In huashu-motion, scaffold `object-3d`, load `assets/scene.glb` through `OM3.gltf`, normalize scale onto the `y = 0` cyclorama with `THREE.Box3`, and wrap named nodes in local pivots for moving parts. Remotion with React Three Fiber can also animate the GLB. For a vh-edl HybridStoryboard, reference the rendered shot and retain the source asset for revisions.
