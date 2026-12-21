---
name: "sculta-3d-modeling"
category: "motion"
engine: "sculta"
status: "active"
updated: "2026-12-21"
keywords: ["sculta", "3d", "cad", "glb", "step", "stl", "enclosure", "gear", "gears", "turntable", "parametric", "manifold", "blueprint", "mesh"]
description: "Build and inspect a watertight Sculta-Pipe 3D model, quad preview, blueprint, or native animated 3D MP4 for a film shot."
---

# sculta-3d-modeling

## Operating Rules

1. Lock the silhouette, dimensions, units, visible faces and shot scale in the brief. Check [[wiki/engines/sculta]] (src-32). Use only the external GPL-3.0-or-later process. Never link crates or use .blend.
2. Follow [[Stations/sculta.md|Sculta station]] in a fresh `work/3d/<asset>/`. Consult `sculta spec` for selectors. Name moving parts separately so Three.js `getObjectByName` or parametric `t` animation can address them.
3. Lint with imports disabled and inspect every `findings` item (`PART_INTERSECTION`, floating gaps). Fix the source before strict scene export if contacts disagree with the design.
4. Choose Path 1 (`render_video` via CLI or MCP, capped at `duration * fps <= 600` frames and requiring FFmpeg `libx264`) for zero-GPU animated CAD turntables and moving-part clips, or Path 2 (`eval --strict` `scene.glb` into `huashu-motion` `OM3.gltf`) for full studio PBR lighting and typography. Inspect `scene.glb` bounds against the brief and review `preview.png` and `blueprint.svg` with `studio_look_at_shot`.
5. Obtain asset approval and pass the model, clip, preview, drawing and reports to [[Workflows/WF-31-sculta-3d-asset-to-film.md|WF-31]]. Preserve the editable source.

## Hardware Detail Checklist (for Flagship Studio Renders)

- Build multi-layer silhouettes rather than bare primitives: add recessed top plates, secondary chamfers (`bevel("top_rim", ..., segs=3)`), corner hex/socket fastener pockets, ventilation slots, knurled or fluted grip notches on rotary dials, and physical rubber feet.
- Keep stacked components flush (`align_z0`) with zero unintentional gaps or volumetric overlaps so `sculta lint --json` returns `clean: true` and `findings: []`.
- Name every movable or screen-bearing part (`jog_wheel`, `oled_bezel`, `pinion`, `wheel`) cleanly and use descriptive PBR material names (`anodized_graphite`, `machined_aluminum`, `copper_accent`, `piano_glass`, `keycap_dark`) so `assets/sculta-product-studio.js` enhances each surface with matching procedural brushed-metal, bead-blasted anodized, or clearcoat glass micro-maps.
- For flagship 4K (`3840x2160` at `30 fps`) or `1080p` `60 fps` `huashu-motion` renders, copy `studio-vault/assets/sculta-product-studio.js` into `vendor/`, call `ScultaStudio.installHdrStudioEnv(stage)`, mount via `ScultaStudio.mountGlb(stage, 'assets/scene.glb')`, set `data-om-signature="off"` on `#film`, and run `om sound` for synchronized music and foley.
