---
type: "workflow"
id: "WF-25-huashu-art-motion-film"
title: "Huashu Art Motion Film & Explainer Production"
status: "active"
updated: "2026-12-14"
description: "Six-stage huashu-art-motion (src-18) art film and explainer workflow with pinned supply chain, sandboxed --stills lock, anti-slideshow QA, blind Lens critique, and SHA-256 delivery."
---

# WF-25-huashu-art-motion-film: Huashu Art Motion Film & Explainer Production

End-to-end production pipeline for `alchaincyf/huashu-art-motion` (`src-18`, pinned `v1.3.2` commit `ca7faa69ef7fd4e811a097ed4363d04810767157`) covering both the **Open-Field Track** (painterly and fine-art HTML5 Canvas films) and the **Rail Track** (schema-validated `<= 8s` explainer clips and `--alpha` ProRes 4444 overlays).

## Declarative Stage-Approval Gates

```yaml
workflow_id: WF-25-huashu-art-motion-film
engine: huashu-art-motion
pinned_repo: ~/.local/share/clipnic/engines/huashu-art-motion
pinned_commit: ca7faa69ef7fd4e811a097ed4363d04810767157
pinned_version: v1.3.2
venv_path: ~/.local/share/clipnic/venvs/huashu-suite
sandbox_primary: "bwrap --unshare-net --die-with-parent"
sandbox_fallback: "podman --network=none --read-only"
strip_env: ["HOME", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "DISPLAY"]

stages:
  - id: research
    order: 1
    goal: "Confirm engine routing, verify pinned upstream integrity, and lock art style or explainer grammar."
    skills:
      - "Skills/huashu-art-motion-director/SKILL.md"
      - "Skills/huashu-explainer-composer/SKILL.md"
    automated_checks:
      - "scripts/check_release.py against release-manifest.json (schema_version: 1, 520 paths)"
      - "Confirm Open-Field Track vs Rail Track selection and non-slop palette plan"
    outputs:
      - "brief.md (track, style recipe from 53 art styles [36 implemented + 17 prototypes] or grammar from 8 Canvas explainer grammars + y6 presenter ref)"
      - "release_check.log"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Brief, track choice, and single style/grammar lock approved before scripting."

  - id: script
    order: 2
    goal: "Author shot list, timed cues, and storyboard or clip.json specs passing pre-code lints."
    skills:
      - "Skills/huashu-art-motion-director/SKILL.md"
      - "Skills/huashu-explainer-composer/SKILL.md"
    automated_checks:
      - "storyboard_lint.py (style/palette lock, no blue-purple 225-300 deg S>=0.30, <=8 text tokens, 2-6s shots, <=30% text-heavy, <=8s single spec)"
      - "clip_lint.py against clip_schema.json (Rail Track specs)"
    outputs:
      - "storyboard.json / shotlist.md"
      - "clip.json specs (Rail Track, named theme + finish preset + safe zones)"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Zero storyboard_lint.py or clip_lint.py errors; narrative pacing approved."

  - id: assets
    order: 3
    goal: "Clear, scan, and allowlist all project media, fonts, and custom scene scripts."
    skills:
      - "Skills/huashu-art-motion-director/SKILL.md"
      - "Skills/huashu-explainer-composer/SKILL.md"
    automated_checks:
      - "scan_untrusted_source_tree across all .py, .html, .htm, and .js files"
      - "Verify zero blocked upstream assets (Huashu likeness/hero/long_scroll, Clawd GIFs, unattributed SIL OFL 1.1 WOFF fonts, Arphic strokes.js)"
      - "Log AssetRightsRecord for every asset localized via spec_assets.localize(...)"
    outputs:
      - "asset_rights_manifest.json (AssetRightsRecord entries)"
      - "camel_scan_report.json"
    approval_gate:
      required: true
      approver: "automated+human"
      criteria: "Clean CaMeL static scan and complete AssetRightsRecord with zero non-MIT leaks."

  - id: rough-cut
    order: 4
    goal: "Enforce storyboard-first --stills lock in kernel isolation before full video encoding."
    skills:
      - "Skills/huashu-art-motion-director/SKILL.md"
      - "Skills/huashu-explainer-composer/SKILL.md"
    automated_checks:
      - "Run render.py --stills 0.5,2,4 inside bwrap/podman with stripped env vars"
      - "Zero pageerror and zero console.error during await window.prepare(t); window.renderFrame(t)"
    outputs:
      - "stills/*.png"
      - "stills_contact_sheet.jpg"
    approval_gate:
      required: true
      approver: "human+lens_blind"
      criteria: "Human sign-off plus blind Lens CriticVerdict == ship on --stills before full frame render."

  - id: polish
    order: 5
    goal: "Render full deterministic video, run all anti-slideshow QA gates, and pass blind final critique."
    skills:
      - "Skills/huashu-anti-slideshow-qa/SKILL.md"
    automated_checks:
      - "Full sandboxed render (1s GOP H.264 MP4 or --alpha ProRes 4444 .mov)"
      - "qa.py (cold vs hot pixel determinism, motion area % diff > 12, still-pair < 0.05%, transitions 0.25/0.5/0.75, subtitle band y > 920/1080)"
      - "subzone_gate.py (y >= 920 intrusion guard)"
      - "film_gate.py (zero RED: fast_ratio >= 0.035, blank_run_s < 0.3s, blue_purple_share < 0.30; review 21 YELLOW metrics)"
      - "Rust+FFmpeg AntiSlideshowReport (static-frame ratio, no >3.5s frozen holds, motion energy, no monotonous zooms)"
    outputs:
      - "qa.json, qa.md, 4-frame + heatmap .jpg"
      - "anti_slideshow_report.json"
      - "master_render.mp4 or overlay_alpha.mov"
    approval_gate:
      required: true
      approver: "automated+lens_blind"
      criteria: "Zero RED film_gate/subzone/AntiSlideshowReport failures and blind Lens CriticVerdict == ship."

  - id: deliver
    order: 6
    goal: "Verify tamper-evident hashes and atomically promote final deliverables."
    skills:
      - "Skills/huashu-anti-slideshow-qa/SKILL.md"
    automated_checks:
      - "deliver.py (blocks copy exit 2 on RED; writes SHA-256 facts block to 交付说明.md)"
      - "deliver.py --verify passes"
      - "vh-media SHA-256 atomic promotion to ready ones/ plus HANDOFF.md"
    outputs:
      - "交付说明.md (verified SHA-256 facts block)"
      - "ready ones/<final>.mp4 (or ProRes 4444 .mov when --alpha requested)"
      - "HANDOFF.md"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Verified SHA-256 delivery receipt and explicit human confirmation before any external publishing."
```

## Runtime and Reference Links
- Engine and Mini-Brain: [[wiki/huashu-art-motion/huashu-overview]], [[wiki/huashu-art-motion/art-style-recipes]], [[wiki/huashu-art-motion/explainer-grammars]], [[wiki/huashu-art-motion/anti-slideshow-qa-gates]], [[wiki/huashu-art-motion/asset-licensing-and-security]].
- Governance and craft standards: [[wiki/governance/video-repo-catalog]], [[wiki/governance/engine-selection-matrix]], [[wiki/governance/licensing-matrix]], [[wiki/craft/anti-slop-video-rules]].
- Alternative engines when routing changes: [[wiki/engines/fframes]], [[wiki/engines/remotion]].
