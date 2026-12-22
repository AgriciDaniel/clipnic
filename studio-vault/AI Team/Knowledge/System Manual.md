---
type: "guide"
title: "Clipnic System Manual"
updated: "2026-12-22"
status: "active"
---

# Clipnic System Manual

- **Shell:** Native Rust + `gpui-kit 0.11` desktop studio with three main screens (**New video**, **Studio**, and **Settings**) and all other tools reached through `Ctrl+K` (`#141416` / `#0C0C0E` neutral graphite, borderless resting controls, monochrome SVG marks, zero visible Herdr chrome).
- **Runtime:** `vh-runtime` streams `Claude`, `Codex`, and `Agy` natively via NDJSON with `vh-ledger` conversation persistence and Prompting Master Brain fixed-context-first prompts, paired with CPU-only `Laya` calibrated System-1 routing and decision gates (`venvs/laya`).
- **Tier 1 Main Creation Suite (Huashu Best One):** `huashu-motion` (GSAP 3.14.2 + `three.js` r186 launch films), `huashu-art-motion` (painterly HTML5 Canvas films across 53 art styles and 8 Canvas explainer grammars), `huashu-design` (HTML prototypes, UI mockups, editable PPTX/PDF decks, App Store exports), plus governance meta-skills `nuwa-skill` (6-dimensional persona distillation) and `darwin-skill` (blind behavioral skill evolution), sharing `venvs/huashu-suite` and `node/huashu-node-modules`.
- **Tier 2 Core Video, Audio, 3D, and Specialist Engines:** `vh-polish` (talking-head Maxine NIMs + EBU R 128 `-14.0 LUFS`), `Sculta` (`ScultaAdapter`, `wrong-nebula/sculta` `v0.4.7` strictly out-of-process GPL-3.0-or-later CLI/MCP, zero crate linking, `.blend` banned, watertight GLB/STEP/3MF/SVG + zero-GPU `render-video` MP4 feeding `huashu-motion` `OM3.gltf` PBR films or `clipnic produce`), `Earshot` (100% local CPU procedural SFX + optional CLAP/AST listening critic), `Rea-Video` (offline reference forensics to `VIDEO.md`), `Google Flow` (offline shot planning and preflight, plus import of clips made elsewhere; the paid Veo call is switched off because Google shut its model down on 22 October 2026), `vh-codefilm` (`FFramesAdapter` Rust + `Remotion21stAdapter` React/21st.dev + CaMeL static scanner), `vh-edl` (alpha overlay + multi-clip assembly), and **Design Craft** anti-slop visual QC (`Design Craft/INDEX.md`, `SLOP-BANLIST.md`, 38 Design Mind dossiers).
- **Governance:** Stateless MCP 2.0 (`2026-07-28`) via `clipnic-mcp` (`0600` Unix socket + live `StudioEventBus`) and Brainstein v3 SSS+ `studio-vault/scripts/brain_mcp_server.py`.
- **Verification:** Run `python3 studio-vault/scripts/lint_vault.py --vault studio-vault --json`, `python3 studio-vault/scripts/eval_brain.py --json`, and `python3 studio-vault/scripts/audit_brain.py --repo studio-vault --run-tests --json`.
