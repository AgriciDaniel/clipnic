# Clipnic Studio Brain

<p align="center">
  <img src="assets/svg/hero-frontispiece.svg" alt="Clipnic Studio Brain editorial frontispiece" width="100%"/>
</p>

Clipnic Studio Brain is an evidence-gated Obsidian brain for Multi-engine desktop video production covering talking-head finishing, Rust FFrames programmatic video, Remotion v4 with 21st.dev video components, anti-slop visual QC, and cross-model AI team orchestration.

**Current maturity:** live embedded studio vault verified by `scripts/lint_vault.py`,
`scripts/eval_brain.py`, and `scripts/audit_brain.py`.

This folder is the vault itself. `SKILL.md`, `Stations/`, `docs/LEAD_GUIDE.md` and
`scripts/` are the agent-facing operating layer.

## Buyer

Creators and AI video studio operators producing talking-head, SaaS product demo, and high-speed programmatic motion videos locally on Linux

## Outputs

- Engine Selection Matrix across Talking-Head, FFrames, Remotion + 21st.dev, and Hybrid
- Anti-Slop Visual QC and Style Teardown Rules
- Video Engine Licensing and Security Boundary Matrix
- Cross-Model AI Team Prompt Contract Standard
- Studio Brain Health Scorecard

## Quick Start

```bash
python3 studio-vault/scripts/lint_vault.py --vault studio-vault
python3 studio-vault/scripts/eval_brain.py --repo studio-vault
python3 studio-vault/scripts/audit_brain.py --repo studio-vault
```

## Boundaries

V1 is advisory and read-only. It does not mutate accounts, systems, books,
pipelines, publishing tools, customer records, or live production data.

Domain claims are release-blocked until `references/current-requirements.md`,
`references/market-research.md`, `references/source-map.md`, and
`references/source-ledger.json` contain dated source material from trustworthy
sources.

## Maturity Gates

1. Scaffolded: product shell, vault, source pack, scripts, tests, and demo exist.
2. Researched: dated trustworthy sources replace placeholder research.
3. Domain-adapted: real domain importer, synthesis, reports, fixtures, and tests exist.
4. Demo-verified: live vault passes lint, declarative evals, and source-cited deliverable checks.
5. Market-ready: audit score is at least 90 with no critical failures.

Scores are capped by maturity. A scaffold cannot become market-ready by edited
markdown alone.

## Research Policy

Use official, primary, or vendor documentation first. Use market or practitioner
sources only as supporting evidence. Do not treat blog roundups or AI summaries
as primary truth. Record evidence in `references/source-ledger.json`; prose-only
research notes do not satisfy the gate.
