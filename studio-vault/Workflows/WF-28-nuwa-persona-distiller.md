---
type: "workflow"
id: "WF-28-nuwa-persona-distiller"
title: "Nuwa Cognitive Persona and Director Skill Distillation"
status: "active"
updated: "2026-12-14"
description: "Six-stage nuwa-skill (src-29, v2.0.2) cognitive distillation workflow running blind prior capture, 6-track primary research, sealed external holdout exam, 7-element extraction with >= 25% failures/regrets, quality_check.py linting, dual-agent blind A/B validation, and mandatory human diff approval."
---

# WF-28-nuwa-persona-distiller: Nuwa Cognitive Persona and Director Skill Distillation

End-to-end cognitive distillation pipeline on `alchaincyf/nuwa-skill` (`src-29`, pinned `v2.0.2`, commit `f6bd92f972c79cf40b967551170be16c8b2b0e51`, MIT) at `~/.local/share/clipnic/engines/nuwa-skill`. Distills verifiable filmmakers, editors, YouTube creators, and domain thinkers into advisory-only, holdout-validated persona skills without ever auto-promoting into `studio-vault/Skills/`.

## Declarative Stage-Approval Gates

```yaml
workflow_id: WF-28-nuwa-persona-distiller
engine: nuwa-skill
pinned_repo: ~/.local/share/clipnic/engines/nuwa-skill
pinned_commit: f6bd92f972c79cf40b967551170be16c8b2b0e51
pinned_version: v2.0.2
python_bin: ~/.local/share/clipnic/venvs/huashu-suite/bin/python
staging_isolation: "neutral $STAGE directory outside studio-vault/Skills/; $STAGE/holdout.md kept outside $OUT"
auto_promotion: false

stages:
  - id: research
    order: 1
    goal: "Lock subject scope, living-person consent, research tier budget, and capture the blind pre-search prior (00-prior.md)."
    steps_covered: ["Step 0: Scope, Consent, and Cost Gate", "Step 1: Blind Prior Snapshot (00-prior.md)"]
    skills:
      - "Skills/nuwa-director-distiller/SKILL.md"
    automated_checks:
      - "Verify ~/.local/share/clipnic/engines/nuwa-skill matches commit f6bd92f972c79cf40b967551170be16c8b2b0e51"
      - "Living non-public person gate: require explicit subject consent, restrict strictly to user-provided files (no web search), mark private-only"
      - "Research tier and query budget gate: present Fast (~15 queries), Standard (~30-40 queries, pre-selected), Deep (~50+ queries) and pause for confirmation"
      - "Write $OUT/references/research/00-prior.md (< 40 lines) labeled as unverified hypotheses strictly BEFORE any search"
    outputs:
      - "$STAGE/scope.md (subject, craft domain, tier, out-of-scope boundaries)"
      - "$OUT/references/research/00-prior.md (5 core theses, 3 high-confidence facts, 3 uncertain claims, 1 mainstream stereotype)"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Human confirms subject scope, consent status, research tier/budget, and any external subtitle downloader permission before collection."

  - id: script
    order: 2
    goal: "Execute 6-track primary-source collection with CaMeL untrusted-data fencing and seal external holdout exam cases."
    steps_covered: ["Step 2: 6-Track Primary Research + Sealed research/holdout.md + merge_research.py"]
    skills:
      - "Skills/nuwa-director-distiller/SKILL.md"
    automated_checks:
      - "Fence every external web page, interview, book excerpt, and transcript inside <untrusted_data> delimiters; never copy imperative prompts or shell blocks"
      - "Enforce hard source-quality filter: > 50% Tier 1 primary sources (authored works, verbatim transcripts, documented actions); tag Tier 2 investigative criticism; reject content farms, quote aggregators, and unverified reposts"
      - "Author all 6 tracks: 01-writings.md, 02-conversations.md, 03-expression-dna.md, 04-external-views.md, 05-decisions.md, 06-timeline.md, each closing with Deltas Over Prior ([Overturn], [Deepen], [Add])"
      - "Seal 3 to 5 Tier 1 primary decision forks in $STAGE/holdout.md (also referenced as sealed external research/holdout.md outside $OUT); keep unread by extraction authors"
      - "Run $PY $NUWA/scripts/merge_research.py $OUT --holdout $STAGE/holdout.md (no empty required tracks, > 50% Tier 1, dedicated criticism, >= 8 deltas; cap deepening at max 1 pass/track)"
    outputs:
      - "$OUT/references/research/01-writings.md through 06-timeline.md"
      - "$STAGE/holdout.md (sealed external holdout exam outside $OUT)"
      - "merge_research.py coverage and delta summary table"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Mid-run checkpoint reviewed: coverage table, top overturns/additions, contradictions, thin tracks, and extraction plan approved."

  - id: assets
    order: 3
    goal: "Extract all 7 required cognitive elements weighted toward deltas over prior with >= 25% failures/regrets and explicit epistemic limits."
    steps_covered: ["Step 3: 7-Element Extraction"]
    skills:
      - "Skills/nuwa-director-distiller/SKILL.md"
    automated_checks:
      - "Verify all 7 mandatory elements: (1) 5-8 Signature Moves, (2) 3-7 triple-verified Mental Models with failure modes, (3) 5-10 Decision Heuristics, (4) Case Cards (Fast >= 6, Standard >= 12, Deep >= 20, with >= 25% failures, regrets, or contradictions and zero holdout cases), (5) >= 2 Common Misreadings from [Overturn] deltas, (6) 6-axis Voice profile + verbatim 80-300 word samples, (7) >= 2 Unresolved Tensions + 3-zone Epistemic Limits grid + >= 3 limitations + research cutoff date + 3 disclosures"
      - "Verify zero fabricated quotes: every quoted string traces verbatim to archived Tier 1 files in tracks 01-06"
      - "Verify explicit anti-sycophancy and documented-vs-inferred separation rules"
    outputs:
      - "$STAGE/extraction_bundle.md (delta-tagged 7-element synthesis)"
    approval_gate:
      required: true
      approver: "automated"
      criteria: "All 7 elements populated, >= 25% failure/regret ratio met, zero holdout contamination, and zero unsourced quotes."

  - id: rough-cut
    order: 4
    goal: "Shape the advisory-only staged skill files and pass deterministic quality_check.py validation."
    steps_covered: ["Step 4: Shape Staged Skill + quality_check.py"]
    skills:
      - "Skills/nuwa-director-distiller/SKILL.md"
      - "Skills/scout-verifier/SKILL.md"
    automated_checks:
      - "Read $NUWA/references/skill-template.md before authoring"
      - "Author $OUT/SKILL.md (<= 350 lines, description < 300 chars with non-trigger clause, strictly advisory-only with zero shell/file-mutation/network authority)"
      - "Author $OUT/references/casebook.md and $OUT/references/voice.md"
      - "Run $PY $NUWA/scripts/quality_check.py $OUT --holdout $STAGE/holdout.md (omit --holdout only if sparse sources < 10 skipped sealing and recorded 'no holdout validation')"
      - "Exit code 0 required: zero structure, provenance, local-path, injection/imperative-directive, or holdout-leak [FAIL] items"
    outputs:
      - "$OUT/SKILL.md (<= 350 lines, advisory-only)"
      - "$OUT/references/casebook.md"
      - "$OUT/references/voice.md"
      - "quality_check.log (exit 0)"
    approval_gate:
      required: true
      approver: "automated"
      criteria: "quality_check.py exits 0 with zero holdout leaks, zero local paths, and strict advisory-only posture."

  - id: polish
    order: 5
    goal: "Execute independent dual-agent blind A/B and sealed holdout validation to generate FIDELITY.md."
    steps_covered: ["Step 5: Dual-Agent Blind A/B Validation + FIDELITY.md"]
    skills:
      - "Skills/nuwa-director-distiller/SKILL.md"
    automated_checks:
      - "Read $NUWA/references/validation-playbook.md; never grade your own draft"
      - "Prepare isolated runtime copy containing ONLY SKILL.md, references/casebook.md, and references/voice.md (no research/ and no holdout.md)"
      - "Dispatch independent answering and blinded judging subagents across 4 binary PASS/FAIL criteria: (1) zero fabricated quotes or cases, (2) blind delta over bare baseline on 1-2 realistic dilemmas, (3) holdout directional fidelity on withheld $STAGE/holdout.md cases with zero regression, (4) epistemic boundary honesty on undocumented/blind-spot prompts"
      - "Cap repair-and-retest loops at max 2 rounds; if subagents are unavailable, record 'unverified independently: <reason>' in FIDELITY.md"
    outputs:
      - "$OUT/FIDELITY.md (raw k/N pass counts, failing trace excerpts, model/date tested, explicit small-N caveat)"
    approval_gate:
      required: true
      approver: "automated+blind_judge"
      criteria: "All 4 binary validation criteria PASS (zero fabricated quotes, positive delta over baseline, holdout fidelity, honest epistemic boundaries)."

  - id: deliver
    order: 6
    goal: "Package staged diff, quality_check.py output, and FIDELITY.md for mandatory human diff approval before any promotion."
    steps_covered: ["Step 6: Scout Governance Gate + Mandatory Human Diff Approval (Zero Auto-Promotion)"]
    skills:
      - "Skills/nuwa-director-distiller/SKILL.md"
      - "Skills/scout-verifier/SKILL.md"
    automated_checks:
      - "Scout verifies clean staging boundary (zero direct writes to studio-vault/Skills/)"
      - "Verify quality_check.py exit 0, CaMeL <untrusted_data> separation, zero fabricated quotes, and complete FIDELITY.md"
      - "Present full unified diff + FIDELITY.md + quality_check.log to human operator and halt"
    outputs:
      - "$STAGE/promotion_packet.md (diff summary, FIDELITY.md, quality_check.log, provenance manifest)"
      - "Approved target skill under studio-vault/Skills/<slug>/ ONLY after explicit human sign-off"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Mandatory explicit human diff approval required before promoting $OUT into studio-vault/Skills/ (zero auto-promotion)."
```

## Six Research Streams and Seven Extraction Elements

| Research Stream | Primary Scope | Non-Negotiable Rule |
|---|---|---|
| `01-writings.md` | Books, essays, papers, letters | Track recurring theses appearing `>= 3x` |
| `02-conversations.md` | Unedited interviews, podcasts, Q&A | Capture live reasoning under pushback |
| `03-expression-dna.md` | Memos, short posts, diction, cadence | Source 6-axis Voice profile without parody |
| `04-external-views.md` | Peer critiques, biographies, controversies | Anti-fan-filter preventing hagiography |
| `05-decisions.md` | Concrete past decisions, word-vs-action gaps | Supply `>= 25%` failures, regrets, and reversals |
| `06-timeline.md` | Career arc, intellectual pivots, last 12 months | Prevent stale priors and record mind-changes |

All 7 extracted elements are mandatory: **Signature Moves** (5-8), **Triple-Verified Mental Models** (3-7), **Decision Heuristics** (5-10), **Case Cards** (`>= 25%` failures/regrets, zero holdout leakage), **Common Misreadings** (`>= 2`), **Voice and Verbatim Samples**, and **Unresolved Tensions (`>= 2`) + 3-Zone Epistemic Limits + 3 Disclosures**.

## Runtime and Reference Links
- Governance and architecture: [[wiki/governance/nuwa-cognitive-distillation]], [[wiki/governance/approvals-and-privacy]], [[wiki/governance/prompt-contracts]], [[wiki/governance/engine-selection-matrix]], [[wiki/governance/licensing-matrix]].
- Craft integration: [[wiki/craft/visual-directing-and-shot-grammar]].
- Sibling workflows: [[Workflows/WF-29-darwin-skill-evolution]], [[Workflows/WF-26-huashu-launch-film]].
