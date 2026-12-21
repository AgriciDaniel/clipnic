---
type: "catalog"
title: "Production Workflows Catalog"
updated: "2026-12-20"
---

# Production Workflows (29 Active, WF-001 to WF-31)

Active workflow catalog (29 workflows). Superseded duplicates are consolidated into their canonical replacements: `WF-006` routes to [[Workflows/WF-022-remotion-21st-product-demo|WF-022]] (Remotion + 21st.dev SaaS demo) or [[Workflows/WF-26-huashu-launch-film|WF-26]] (Huashu Motion launch film); `WF-012` routes to [[Workflows/WF-24-reference-to-remake|WF-24]] (rea-video forensics to original remake).

- [[Workflows/WF-001-recording-to-master|WF-001-recording-to-master: Recording to Reviewed Master]] - End-to-end intake, assembly, audio polish, captions, blind visual QC, and ready ones/ delivery.
- [[Workflows/WF-002-screen-tutorial|WF-002-screen-tutorial: Screen Tutorial]] - Software walkthrough with screen legibility, privacy redaction, voice polish, and synced captions.
- [[Workflows/WF-003-talking-head|WF-003-talking-head: Talking-Head Finish]] - Daniel's maintained /video-polish finishing chain: Maxine NIMs one at a time, -0.5 pitch, Voice EQ, -14.0 LUFS, Parakeet captions.
- [[Workflows/WF-004-generated-film|WF-004-generated-film: Generated Short Film]] - Storyboarded generative film with continuity checks, cost approvals, and Rights/Privacy sign-off.
- [[Workflows/WF-005-longform-shorts|WF-005-longform-shorts: Long-Form to Shorts]] - Extract high-retention 9:16 standalone clips from a long-form master with kinetic captions.
- [[Workflows/WF-007-event-multicam|WF-007-event-multicam: Event and Multicam]] - Sync multiple cameras on master audio clock with clean speaker cuts.
- [[Workflows/WF-008-restoration|WF-008-restoration: Restoration and Enhancement]] - Conservative denoise, stabilization, and Studio Voice recovery verified via A/B checks.
- [[Workflows/WF-009-localization|WF-009-localization: Captions and Localization]] - Multi-language subtitle generation and WCAG 2.2 AA readability checks.
- [[Workflows/WF-010-native-handoff|WF-010-native-handoff: Native Editor Handoff]] - Reversible EDL/OTIO interchange bundle with verified media paths.
- [[Workflows/WF-011-quick-edit|WF-011-quick-edit: Quick Local Cut and Export]] - Fast non-destructive trim, loudness check, full-decode promotion, and ready ones/ export.
- [[Workflows/WF-013-research-refresh|WF-013-research-refresh: Research and Vault Refresh]] - Update Brainstein source-ledger.json, re-verify tool versions/licences, and pass audit-brain.
- [[Workflows/WF-014-agent-artcraft|WF-014-agent-artcraft: Agent Asset Pipeline]] - Coherent image, SVG, and motion asset preparation under brand tokens.
- [[Workflows/WF-015-broll-coverage|WF-015-broll-coverage: B-Roll Coverage to Reviewed Inserts]] - Beat-mapped proof inserts placed over uninterrupted dialogue.
- [[Workflows/WF-016-vfx-composite|WF-016-vfx-composite: Alpha Overlay and VFX Composite]] - Temporal alignment and RGBA compositing of motion graphics over base footage.
- [[Workflows/WF-017-creative-review-packet|WF-017-creative-review-packet: Creative Storyboard and Review Packet]] - Scene plan cards, 3x2 contact sheets, and blind Lens critic packet before full render.
- [[Workflows/WF-018-template-benchmark|WF-018-template-benchmark: Reusable Component and Recipe Benchmark]] - Compare FFrames vs Remotion+21st render speed, visual quality, and reuse tokens.
- [[Workflows/WF-019-stack-adoption|WF-019-stack-adoption: Source-to-Stack Adoption]] - Evaluate a new video library or component with CaMeL security scan and licence audit.
- [[Workflows/WF-020-agent-local-production|WF-020-agent-local-production: Agent-Operated Local Production]] - Chat-first multi-specialist production coordinated through Clipnic MCP 2.0.
- [[Workflows/WF-021-fframes-motion-promo|WF-021-fframes-motion-promo: FFrames Rust Motion Promo]] - High-speed native Rust svgr! + Skia Vulkan motion promo with AudioMap beat-sync, contact sheet, and Lens blind QC.
- [[Workflows/WF-022-remotion-21st-product-demo|WF-022-remotion-21st-product-demo: Remotion + 21st.dev Product Demo]] - Search-first 21st.dev/community/video + Remotion v4 product video with CaMeL scan, Zod props, smoke render, and blind QC.
- [[Workflows/WF-023-hybrid-talking-head-motion-overlay|WF-023-hybrid-talking-head-motion-overlay: Hybrid Talking-Head + Motion Overlay]] - Talking-head /video-polish master composited in vh-edl with RGBA alpha overlays rendered in FFrames or Remotion.
- [[Workflows/WF-24-reference-to-remake|WF-24-reference-to-remake: Reference Forensics to Original Remake]] - Decompose a permitted reference with rea-video (or native FFmpeg fallback) into fenced VIDEO.md, rebuild original motion in FFrames/Remotion/Huashu via bounded SSIM diff passes, and pass blind Lens + Scout QC.
- [[Workflows/WF-25-huashu-art-motion-film|WF-25-huashu-art-motion-film: Huashu Art Motion Film and Explainer]] - Dual-Track Huashu Art Motion production from storyboard_lint and --stills visual lock through sandboxed Playwright renderFrame(t), anti-slideshow QA gates (qa.py, film_gate.py, deliver.py + native FFmpeg fallback), and AssetRightsRecord delivery.
- [[Workflows/WF-26-huashu-launch-film|WF-26-huashu-launch-film: Huashu Motion Commercial Launch Film]] - Nine-step om CLI GSAP 3.14.2 and three.js launch film workflow with treatment.md lock, Draw-on-Frame and om studio refinement, Content-ID-compliant music mixing, EBU R 128 -14.0 LUFS master, blind Lens QC, and Scout SHA-256 delivery.
- [[Workflows/WF-27-huashu-design-visuals|WF-27-huashu-design-visuals: Huashu Design HTML Visuals, Decks, and App Store Exports]] - Seven Narrow Bridges and Three-Direction Gate workflow with design_lint.py readability floors, dual Route A/B PPTX and PDF/App Store exporters, PolyForm Shield XHS sticker exclusion, SSRF/origin guardrails, blind Lens QC, and Scout verification.
- [[Workflows/WF-28-nuwa-persona-distiller|WF-28-nuwa-persona-distiller: Nuwa Cognitive Persona and Director Skill Distillation]] - Six-track primary research and blind 00-prior.md distillation with sealed external holdout, 7-element extraction (>= 25% failures/regrets), quality_check.py linting, dual-agent blind A/B FIDELITY.md validation, and mandatory human diff approval.
- [[Workflows/WF-29-darwin-skill-evolution|WF-29-darwin-skill-evolution: Darwin Skill Behavioral Audit and Autoresearch Evolution]] - Phases 0 to 5 behavioral skill evolution with 5 Approval Gates, Immutable Zone protection, E0-E3 evidence ladder, darwin.py check/pair/tally deterministic ratchet, holdout hygiene, optional screenshot.mjs result cards, and mandatory human diff approval.
- [[Workflows/WF-30-hybrid-directors-cut|WF-30-hybrid-directors-cut: All-in-One Shot-by-Shot Hybrid Director's Cut]] - Shot-by-shot multi-engine hybrid film workflow enforcing Design Brain Real Carrier & Zero-Ornament Gates, physical CameraOpticsSpec presets (`clipnic director validate`), per-shot rendering across Real UI/Remotion+21st.dev, Huashu Motion alpha, Huashu Art mixed-media, `$0` cinema plates, and Earshot SFX, unified `vh-edl` assembly (`clipnic director assemble`), `-14.0 LUFS` `yuv420p` render, blind Lens 3x2 contact sheet critique, and Scout SHA-256 delivery.
- [[Workflows/WF-31-sculta-3d-asset-to-film|WF-31-sculta-3d-asset-to-film: Sculta 3D Asset to Film]] - Verify a product model and animate the approved GLB in a timed shot.

## Declarative YAML Stage-Approval Gate Reference

Multi-stage workflows (`WF-24`, `WF-25`, `WF-26`, `WF-27`, `WF-28`, `WF-29`, `WF-30`, `WF-31`, and documentary/long-form pipelines) follow the clean-room six-stage approval gate contract (`src-20`): `research -> script -> assets -> rough-cut -> polish -> deliver`. No stage advances without passing its gate check and recording approval when required.

```yaml
stage_gates:
  - stage: research
    owner: Iris
    gate: "Sources cited, reference VIDEO.md fenced as untrusted_data, rights checked"
    approval: auto_on_pass
  - stage: script
    owner: Lyra
    gate: "Beat timings locked, storyboard_lint green, no abstract-only visual placeholders"
    approval: operator_required
  - stage: assets
    owner: Tess
    gate: "Tier 0 open archives or approved assets verified, ATTRIBUTIONS.md and AssetRightsRecord written, zero non-MIT leaks"
    approval: operator_required
  - stage: rough-cut
    owner: Vega
    gate: "Scene pacing assembled, --stills or studio_look_at_shot verified, Sous Chef suggestions reviewed via studio_timeline_suggest"
    approval: operator_required
  - stage: polish
    owner: Lens
    gate: "Anti-slideshow gate green, blind Lens CriticVerdict pass, EBU R 128 -14.0 LUFS verified"
    approval: blind_critic_and_verifier
  - stage: deliver
    owner: Scout
    gate: "Full-decode SHA-256 atomic promotion, MP4-only export to ready ones/, HANDOFF.md written"
    approval: verifier_pass
```
