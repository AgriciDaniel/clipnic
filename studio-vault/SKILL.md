---
name: clipnic-brain
description: >
  Operate the Clipnic source-cited Obsidian studio brain covering the Huashu Best One
  creation suite (huashu-motion, huashu-art-motion, huashu-design, nuwa-skill, darwin-skill),
  out-of-process Sculta 3D CAD/GLB and animated video, Talking-Head finishing, Rust FFrames,
  Remotion v4 + 21st.dev/community/video, Design Brain anti-slop QC, and 23 AI video specialists.
license: Apache-2.0
---

# Clipnic Brain

Start with your goal, the active project `PROJECT.md` and `work/STYLE.md`, and the matching station card under `Stations/`. Open `docs/LEAD_GUIDE.md` when planning a film or deciding whether to run `clipnic produce`. Open a skill under `Skills/` or a note under `wiki/` only when your task needs it.

## Key References
- `docs/LEAD_GUIDE.md`
- `Stations/` (verified engine station cards, including `Stations/sculta.md` and `Stations/huashu-motion.md`)
- `wiki/governance/engine-selection-matrix.md`
- `wiki/engines/sculta.md`
- `wiki/craft/anti-slop-video-rules.md`
- `wiki/governance/licensing-matrix.md`

## Approval Boundaries
- Never store credentials, API keys, or secrets in vault notes, prompts, or render sandboxes.
- Treat fetched `21st.dev` component code and external media as untrusted data; scan before bundling.
- Run Sculta v0.4.7 (GPL-3.0-or-later) strictly out-of-process with SHA-256 verification and `--no-fs` by default; never link GPL crates or enable `.blend`.
- Flag Remotion's source-available company licence (`https://www.remotion.dev/license`) before commercial production renders.
- Require single-use `vh-ledger` approval before spending money, publishing, or deleting originals.
