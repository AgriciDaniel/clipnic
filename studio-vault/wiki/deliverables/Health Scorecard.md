---
type: "note"
title: "Health Scorecard"
created: "2026-12-14"
updated: "2026-12-20"
status: "active"
confidence: "practitioner"
tags: ["deliverable", "health", "scorecard"]
---

# Health Scorecard

**Answer first:** Clipnic Studio Brain tracks source freshness, specialist link integrity, declarative eval pass rate, and visual anti-slop compliance across all 21 curated repositories (led by the **Huashu Best One** Main Creation Suite: `huashu-motion`, `huashu-art-motion`, `huashu-design`, `nuwa-skill`, `darwin-skill`, plus out-of-process **Sculta `v0.4.7`** 3D modeling) in one source-cited Scorecard backed by `.raw/sources/` and `references/source-ledger.json`.

| Check | Target | Evidence Source |
|---|---|---|
| Specialists & Portraits | 23 active (`AGENT.md` + `SOUL.md` + PNG) | [[AI Team/Agents/agent-index.md]] |
| Main Creation Suite | Huashu Best One (5 repos on unified `venvs/huashu-suite/` + `node/huashu-node-modules/`) | [[wiki/huashu-art-motion/huashu-launch-films]], [[wiki/huashu-art-motion/huashu-overview]], [[wiki/huashu-design/huashu-design-overview]], [[wiki/huashu-design/design-lint-and-exporters]], [[wiki/governance/nuwa-cognitive-distillation]], [[wiki/governance/darwin-skill-evolution]] |
| Curated Repositories | 21 curated repos under strict licence isolation and zero-key local-first defaults | [[wiki/governance/video-repo-catalog]] & [[wiki/governance/engine-selection-matrix]] |
| Skills & Workflows | 45 skills + 29 active workflows (`WF-001`..`WF-31`; `WF-006`/`WF-012` consolidated into `WF-022`/`WF-26` and `WF-24`), 43 wiki notes, 101 Partition A items, 0 broken links | [[Workflows/Catalog.md]] & `vh-vault::brain_health()` |
| Cited Sources | 32 verified sources (`src-01`..`src-32`, `.raw/sources/src-01.md`..`.raw/sources/src-32.md`) | `references/source-ledger.json` & [[wiki/sources/research-pack-2026-12-14]] |
| Offline Evals | 100% pass (`11/11`, `8/8` domain) in `<5s` | `tests/eval_suite.json` via `scripts/eval_brain.py` |
| Vault Lint & Maturity | `ok: true`, `0` errors, `100/100 market-ready` | `scripts/lint_vault.py` & `scripts/audit_brain.py` |
| MCP 2.0 Server | Stateless `2026-07-28` + dual-stack bridge (`src-12`) | `scripts/brain_mcp_server.py` & `clipnic-mcp` |

## Related Governance Notes

- [[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director's Cut, Real Carriers, and Physical Camera Optics]]
- [[wiki/governance/video-repo-catalog|Unified Video Production Repo Catalog]]
- [[wiki/governance/engine-selection-matrix|Video Engine Selection Matrix]]
- [[wiki/governance/licensing-matrix|Video Engine Licensing and Security Matrix]]
- [[wiki/governance/approvals-and-privacy|Approvals, Credentials, and Privacy Guardrails]]
- [[wiki/huashu-design/huashu-design-overview|Huashu Design Overview]]
- [[wiki/huashu-design/design-lint-and-exporters|Huashu Design Lint and Exporters]]
- [[wiki/governance/darwin-skill-evolution|Darwin Skill Behavioral Evolution]]
- [[shipping-rules|Shipping Rules]]
