---
type: "dashboard"
title: "Dashboard"
domain: "Multi-engine desktop video production covering talking-head finishing, Rust FFrames programmatic video, Remotion v4 with 21st.dev video components, Huashu motion, local sound design, anti-slop visual QC, and cross-model AI team orchestration"
status: "evergreen"
created: "2026-12-14"
updated: "2026-12-20"
tags:
  - "domain/clipnic"
  - "type/dashboard"
  - "confidence/practitioner"
confidence: "practitioner"
related:
  - "[[wiki/meta/Start Here|Start Here]]"
  - "[[wiki/CONVENTIONS|CONVENTIONS]]"
  - "[[shipping-rules|Shipping Rules]]"
  - "[[wiki/index|Index]]"
  - "[[wiki/overview|Overview]]"
  - "[[wiki/hot|Hot]]"
  - "[[wiki/log|Log]]"
  - "[[wiki/sources/research-pack-2026-12-14|Research Pack 2026-12-14]]"
  - "[[wiki/deliverables/Health Scorecard|Health Scorecard]]"
source_urls: []
---

# Dashboard

Live studio overview mirroring `python3 scripts/audit_brain.py --json`, `python3 scripts/lint_vault.py --vault . --json`, and `python3 scripts/eval_brain.py --json`.

## Studio Relationship Map

| Domain | Core Notes | Supporting Governance |
|---|---|---|
| Tier 1 Huashu Best One | [[wiki/huashu-art-motion/huashu-launch-films|Huashu Launch Films]], [[wiki/huashu-art-motion/huashu-overview|Huashu Art Motion]], [[wiki/huashu-design/huashu-design-overview|Huashu Design]] | [[wiki/huashu-art-motion/asset-licensing-and-security|Huashu Asset Licensing]], [[wiki/huashu-design/design-lint-and-exporters|Design Lint & Exporters]] |
| Tier 2 Engines & Forensics | [[wiki/engines/talking-head-polish|Talking-Head Polish]], [[wiki/engines/fframes|FFrames]], [[wiki/engines/remotion|Remotion v4]], [[wiki/engines/sculta|Sculta 3D]], [[wiki/engines/rea-video-forensics|Rea-Video Forensics]] | [[wiki/governance/engine-selection-matrix|Engine Selection Matrix]], [[wiki/governance/video-repo-catalog|Video Repo Catalog]] |
| Craft, Sound & Visual QC | [[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director & Optics]], [[wiki/craft/anti-slop-video-rules|Anti-Slop Rules]], [[wiki/craft/earshot-agent-sound-design|Earshot SFX]], [[wiki/craft/audio-loudness-ebu-r128|EBU R 128 Audio]] | [[Design Craft/INDEX.md|Design Craft Index]], [[Design Craft/SLOP-BANLIST.md|Slop Banlist]] |
| Meta-Skills & Decisions | [[wiki/governance/nuwa-cognitive-distillation|Nuwa Distillation]], [[wiki/governance/darwin-skill-evolution|Darwin Evolution]], [[wiki/governance/laya-calibrated-decisions|Laya Decisions]] | [[wiki/governance/approvals-and-privacy|Approvals & Privacy]], [[wiki/governance/prompt-contracts|Prompt Contracts]] |

## Notes by Status

| Bucket | Count / Scope | Reference |
|---|---|---|
| Active Wiki Notes | 43 structured notes with YAML frontmatter | [[wiki/index|Master Index]] |
| AI Specialists | 23 active role contracts (`AGENT.md` + `SOUL.md` + 512px PNG) | [[AI Team/Agents/agent-index.md|AI Team (23 Specialists)]] |
| Production Skills | 45 skill slugs (`studio-vault/Skills/`, `101` total Partition A items) | [[Skills/clipnic/SKILL.md|clipnic Skill]] |
| Production Workflows | 29 active workflows (`WF-001`..`WF-31`, duplicates consolidated) | [[Workflows/Catalog.md|Production Workflows (29)]] |
| Verified Sources | 32 immutable captures (`src-01`..`src-32`, SHA-256 synced in `.raw/.manifest.json`) | [[wiki/sources/research-pack-2026-12-14|Research Pack 2026-12-14]] |

## Seeds Needing Substance

- Zero open seed stubs in `wiki/`; every governance, engine, and craft note carries concrete routing rules, citations, and outgoing wikilinks.
- Refresh all 32 primary sources before `2027-01-13` via [[Workflows/WF-013-research-refresh.md|WF-013 Research Refresh]].

## Contested and Low-Confidence Claims

- Track all single-source and corroborated claims in [[references/claim-ledger.md|Claim Ledger]].
- Non-MIT exclusions (Huashu bundled characters/fonts, PolyForm Shield XHS stickers, Remotion Company Licence, AGPL-3.0 OpenMontage external BYO boundary) are enforced in [[wiki/governance/licensing-matrix|Licensing Matrix]].

## Recently Updated

- `2026-12-20`: Replaced headless Blender workflows with out-of-process **Sculta `v0.4.7`** (`src-32`, GPL-3.0-or-later external CLI/MCP only; [[wiki/engines/sculta|Sculta 3D]], [[Stations/sculta.md|Sculta Station]], [[Skills/sculta-3d-modeling/SKILL.md|sculta-3d-modeling]], [[Workflows/WF-31-sculta-3d-asset-to-film.md|WF-31]]), synced `.raw/.manifest.json` (`32` sources), and verified `45` skills / `29` workflows / `43` wiki notes / `101` Partition A items / `11/11` evals (`100/100 market-ready`).
- `2026-12-15`: Shipped Track 2 **All-in-One Shot-by-Shot Hybrid Director** vault deliverables (`[[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director & Optics]]`, `[[Skills/hybrid-directors-cut/SKILL.md|hybrid-directors-cut]]`, `[[Workflows/WF-30-hybrid-directors-cut.md|WF-30]]`), upgraded 7 creation skills with Design Brain Real Carrier & Zero-Ornament rules, bound 6 AI Team specialists, and verified `44` skills / `28` workflows / `41` wiki notes / `99` Partition A items.
- `2026-12-14`: Consolidated Huashu Best One (`huashu-motion`, `huashu-art-motion`, `huashu-design`, `nuwa-skill`, `darwin-skill`), Earshot, Rea-Video, Laya, Google Flow, and Design Craft; synced all 31 raw sources and passed `audit_brain.py --run-tests` (`100/100 market-ready`). See [[wiki/log|Run Log]].

## Evidence & Governance Queue

- Source pack & raw capture index: [[wiki/sources/research-pack-2026-12-14|Research Pack 2026-12-14]] (`references/source-ledger.json`, `src-01`..`src-32`)
- Claim corroboration ledger: [[references/claim-ledger.md|Claim Ledger]]
- Licensing & security matrix: [[wiki/governance/licensing-matrix|Licensing and Security Matrix]]
- Calibrated System-1 gates: [[wiki/governance/laya-calibrated-decisions|Laya Calibrated Decisions]]
- Cognitive distillation governance: [[wiki/governance/nuwa-cognitive-distillation|Nuwa Cognitive Distillation]]
- Behavioral skill evolution: [[wiki/governance/darwin-skill-evolution|Darwin Skill Evolution]]

## Operating Links

- [[wiki/meta/Start Here|Start Here]]
- [[wiki/deliverables/Health Scorecard|Health Scorecard]]
- [[wiki/governance/video-repo-catalog|Unified Video Production Repo Catalog]]
- [[wiki/governance/engine-selection-matrix|Video Engine Selection Matrix]]
- [[wiki/governance/approvals-and-privacy|Approvals, Credentials, and Privacy Guardrails]]
- [[Workflows/Catalog.md|Production Workflows (29)]]
- [[Workflows/WF-30-hybrid-directors-cut.md|WF-30 Hybrid Director's Cut]]
- [[Workflows/WF-013-research-refresh.md|WF-013 Research Refresh]]
- [[AI Team/Agents/agent-index.md|AI Team (23 Specialists)]]
- [[shipping-rules|Shipping Rules]]
