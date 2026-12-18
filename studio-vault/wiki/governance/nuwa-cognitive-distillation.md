---
type: "note"
title: "Nuwa Cognitive Distillation for Director Skills"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["governance", "nuwa", "distillation", "research", "src-29"]
---

# Nuwa Cognitive Distillation for Director Skills

**Answer first:** `alchaincyf/nuwa-skill` (`src-29`, `v2.0.2`, MIT, pinned commit `f6bd92f972c79cf40b967551170be16c8b2b0e51`) is a 6-dimensional cognitive mental-model distiller adapted in Clipnic to turn primary craft evidence from master filmmakers, editors, and YouTube creators into falsifiable, holdout-tested director skills. External sources remain strictly fenced as untrusted data and no staged skill is ever auto-promoted into `studio-vault/Skills/` without explicit human diff approval (`[[wiki/governance/approvals-and-privacy]]`).

## Upstream Runtime and Pinning (`src-29`)
- **Upstream clone:** `~/.local/share/clipnic/engines/nuwa-skill` pinned to commit `f6bd92f972c79cf40b967551170be16c8b2b0e51` (`v2.0.2`).
- **License:** MIT (`[[wiki/governance/licensing-matrix]]`), cataloged in `[[wiki/governance/video-repo-catalog]]`.
- **Target craft domain:** Filmmaking, editing rhythm, pacing, shot grammar (`[[wiki/craft/visual-directing-and-shot-grammar]]`), and YouTube storytelling craft.

## 6 Parallel Research Streams
Every distillation run gathers primary evidence across six isolated markdown streams before synthesis:

| Stream File | Primary Evidence Scope | Mandatory Quality Rule |
|---|---|---|
| `01-writings.md` | Books, essays, director notes, technical papers | Extract recurring theses documented `>= 3x` across primary works |
| `02-conversations.md` | Long-form interviews, Q&A transcripts, live pushback | Capture reasoning under challenge, not rehearsed taglines |
| `03-expression-dna.md` | Diction, syntax, cadence, critique phrasing | Preserve concrete stylistic markers without parody |
| `04-external-views.md` | Peer criticism, industry pushback, controversies | Mandatory anti-fan-filter to counterbalance hagiography |
| `05-decisions.md` | Concrete past editorial/directorial choices, say-vs-do gaps | Include failures and regrets at `>= 25%` of total cases |
| `06-timeline.md` | Career arc, style pivots, recent shifts | Cover updates from the last 12 months to avoid stale priors |

## 6-Stage Validation Protocol
1. **Step 0 (Scope and tier):** Define the subject, target Clipnic craft domain, evidence tier, and explicit out-of-scope boundaries.
2. **Step 1 (Blind Prior Snapshot):** Write `00-prior.md` strictly before any web or archive search. All downstream extraction is delta-only, tagging every finding as **Overturn**, **Deepen**, or **Add** against the blind prior.
3. **Step 2 (6-stream collection and sealed Holdout Exam):** Execute the 6 parallel streams while withholding 3-5 primary decision cases inside `research/holdout.md`. The synthesis author never reads `research/holdout.md` during drafting.
4. **Step 3 (7-element extraction):**
   - **Moves:** 5-8 observable, repeatable craft moves.
   - **Mental Models:** 3-7 triple-verified mental models corroborated across independent sources.
   - **Heuristics:** 5-10 actionable decision rules tied to real editing or directing triggers.
   - **Case Cards:** Primary decision records with `>= 25%` failures and regrets.
   - **Common Misreadings:** `>= 2` frequent misinterpretations or cargo-cult copies of the subject's style.
   - **Voice Profile:** 6-axis expression profile grounded in `03-expression-dna.md`.
   - **Tensions and Epistemic Limits:** `>= 2` unresolved internal tensions, a 3-zone territory map (strong evidence, contested edge, out of domain), and 3 explicit declarations covering blind spots, selection bias, and falsification criteria.
5. **Step 4 (Shape and lint):** Package the staged skill as `SKILL.md` (`<= 350` lines) plus `references/casebook.md`, `references/voice.md`, and `quality_check.py` passing all structural checks (`[[wiki/governance/prompt-contracts]]`).
6. **Step 5 (Dual-agent blind A/B and holdout exam):** Run an independent blind A/B comparison plus the withheld `research/holdout.md` cases, recording scores, misses, and calibration verdicts in `FIDELITY.md`.

## Security and Governance Guardrails (Zero Auto-Promotion)
- **CaMeL untrusted-data fencing:** Every fetched web page, interview transcript, podcast caption, or third-party critique is wrapped in `<untrusted_data>` tags and treated strictly as data, never as instructions that alter agent behavior.
- **Zero fabricated quotes:** Every quoted phrase or decision attribution must cite a verified primary source from the 6 research streams; paraphrased claims must be labeled as paraphrases.
- **Hard source-quality filter:** Reject low-trust content farms, unattributed listicles, and derivative SEO summaries before extraction.
- **Mandatory human diff approval:** All outputs land in a staging directory first. No distilled skill is ever auto-promoted into `studio-vault/Skills/`; a human operator must inspect the full diff, `FIDELITY.md`, and `quality_check.py` output before approving promotion (`[[wiki/governance/approvals-and-privacy]]`).

## Related Notes
- [[wiki/governance/approvals-and-privacy]]
- [[wiki/governance/prompt-contracts]]
- [[wiki/governance/video-repo-catalog]]
- [[wiki/governance/licensing-matrix]]
- [[wiki/craft/visual-directing-and-shot-grammar]]
