---
type: "workflow"
id: "WF-29-darwin-skill-evolution"
title: "Darwin Skill Behavioral Audit and Autoresearch Evolution"
status: "active"
updated: "2026-12-14"
description: "Six-phase darwin-skill (v3.0.3) behavioral evolution workflow with 5 mandatory approval gates, Immutable Zone protection, E0-E3 evidence ladder, darwin.py check/pair/tally deterministic ratchet, strict blind judge holdout hygiene, optional screenshot.mjs result cards, and human diff approval."
---

# WF-29-darwin-skill-evolution: Darwin Skill Behavioral Audit and Autoresearch Evolution

End-to-end behavioral skill evaluation and evolution pipeline on `alchaincyf/darwin-skill` (`v3.0.3`, pinned commit `92669bde044441ad025b7ea223ae5523b84642b9`, MIT) at `~/.local/share/clipnic/engines/darwin-skill`. Runs on `~/.local/share/clipnic/venvs/huashu-suite/bin/python` with optional result-card PNG rendering via `scripts/screenshot.mjs` using shared `NODE_PATH=~/.local/share/clipnic/node/huashu-node-modules`. Document review diagnoses hypotheses only; strictly blinded E2 execution outputs decide every `keep` or `revert` ratchet step, and humans own final diff acceptance.

## Declarative Stage-Approval Gates

```yaml
workflow_id: WF-29-darwin-skill-evolution
engine: darwin-skill
pinned_repo: ~/.local/share/clipnic/engines/darwin-skill
pinned_commit: 92669bde044441ad025b7ea223ae5523b84642b9
pinned_version: v3.0.3
python_bin: ~/.local/share/clipnic/venvs/huashu-suite/bin/python
node_modules_path: ~/.local/share/clipnic/node/huashu-node-modules
temp_workspace_rule: "Isolated workspace W outside all skills directories; darwin-skill install dir remains read-only"
state_log: "<target-repo>/.darwin/results.tsv (or user-approved $XDG_STATE_HOME/darwin-skill/results.tsv)"
auto_promotion: false

stages:
  - id: phase-0-setup
    order: 1
    maps_to_stage: research
    goal: "Confirm audit/evaluate/evolve/re-test scope, run E0 static preflight, confirm rollback method (Gate 1), and lock the Immutable Zone."
    skills:
      - "Skills/darwin-skill/SKILL.md"
      - "Skills/brainstein-vault-ops/SKILL.md"
    automated_checks:
      - "Verify ~/.local/share/clipnic/engines/darwin-skill matches commit 92669bde044441ad025b7ea223ae5523b84642b9"
      - "Run E0 static audit: $PY $DARWIN/scripts/darwin.py check <target-skill-or-parent-dir> (frontmatter, routing, size <= 500 lines, references, Python syntax, secrets, paths, split leakage)"
      - "Create isolated temp workspace W outside all skills directories; copy target to W/s0/ stripping test-prompts.json and trigger-tests.json"
      - "Read <state-path>/results.tsv if present to avoid repeating reverted hypotheses"
      - "Define Immutable Zone operationally: exact protected line ranges or named sections covering user voice/brand standards AND safety/security invariants (refusal boundaries, approval gates, untrusted-data rules, failure guards)"
    outputs:
      - "E0 static audit report (ranked defect table for multi-skill audits)"
      - "W/immutable-zone.md (protected line ranges and safety invariants)"
      - "Confirmed rollback setup (git branch auto-optimize/YYYYMMDD-HHMM or timestamped backup folder)"
    approval_gate:
      required: true
      gate_name: "Approval Gate 1 (Rollback Setup & Immutable Zone)"
      approver: "human"
      criteria: "Human explicitly approves rollback method (branch/commits vs backup folder) and Immutable Zone boundaries before mutating repo state."

  - id: phase-1-test-suite
    order: 2
    maps_to_stage: script
    goal: "Construct or validate dev/holdout test-prompts.json with zero leakage and explicit safety/edge coverage (Gate 2)."
    skills:
      - "Skills/darwin-skill/SKILL.md"
    automated_checks:
      - "Verify minimum smoke suite >= 4 prompts (2 dev, 2 holdout) with >= 1 negative, edge-case, or safety prompt; flag N < 5 per split as directional smoke check (6-10 per split for reliable optimization)"
      - "Enforce source priority: real > user > doc (block doc-only suites from automatic keep without explicit user check review)"
      - "Confirm darwin.py check reports zero ID or prompt overlap between dev and holdout splits"
      - "Prefer deterministic outcome checks over process descriptions"
    outputs:
      - "<target-skill>/test-prompts.json (verified dev and holdout splits)"
    approval_gate:
      required: true
      gate_name: "Approval Gate 2 (Test Suite Sign-off)"
      approver: "human"
      criteria: "Human approves test-prompts.json (explicitly acknowledging N < 5 smoke caveat or doc-only checks if present) before Phase 2."

  - id: phase-2-baseline
    order: 3
    maps_to_stage: assets
    goal: "Execute physically isolated E2 baseline (bare vs s0), blinded lift judging, and E1 diagnostic triage (Gate 3)."
    skills:
      - "Skills/darwin-skill/SKILL.md"
    automated_checks:
      - "Give each executor an isolated working dir (W/in/<arm>/<test-id>/) with outbound network, messaging, and publish tools disabled"
      - "Run parallel bare baseline (W/runs/x/) and skill baseline (W/runs/s0/) on dev prompts only; never mention testing or sibling arms"
      - "Prepare blind pairs: $PY $DARWIN/scripts/darwin.py pair --a W/runs/x --b W/runs/s0 --out W/blind/lift --key W/keys/lift.json --judges 1 --redact W"
      - "Dispatch 1 strictly blinded, tool-stripped judge wrapping outputs in <untrusted_artifact type='candidate_output'>; atomic vote write to W/votes/lift/j1.json"
      - "Tally lift: $PY $DARWIN/scripts/darwin.py tally --key W/keys/lift.json --votes W/votes/lift"
      - "Run 1 independent E1 diagnostic reviewer over <untrusted_artifact type='target_skill'> + W/runs/s0/*/transcript.md (triage only; trace failures outrank rubric impressions)"
      - "Append baseline row to results.tsv (using actual date timestamps)"
    outputs:
      - "Baseline scorecard (9-dim triage + E2 Dim 8 lift W-T-L enum, checks passed, top trace failures)"
      - "results.tsv baseline entry (eval_mode: e2-dev)"
    approval_gate:
      required: true
      gate_name: "Approval Gate 3 (Baseline Sign-off)"
      approver: "human"
      criteria: "Human confirms baseline lift and target priorities before Phase 3 edits (evaluate-only mode stops here and emits Phase 5 report)."

  - id: phase-3-evolution-loop
    order: 4
    maps_to_stage: rough-cut
    goal: "Run up to 3 single-hypothesis trace-anchored evolution rounds with 3-judge blind E2 ratcheting and holdout isolation (Gate 4 if rewrite needed)."
    skills:
      - "Skills/darwin-skill/SKILL.md"
    automated_checks:
      - "Anchor each hypothesis to a concrete failing dev check or transcript detour (routing-only description edits use trigger tests)"
      - "Follow edit priority: Delete -> Rewrite -> Move (to 1-level references/) -> Add; keep body <= 500 lines and never weaken Immutable Zone invariants"
      - "Static non-voting check after each edit: $PY $DARWIN/scripts/darwin.py check <target-skill-dir>"
      - "Snapshot W/s{round}/ (without test files) and execute dev prompts ONLY (never open or run holdout prompts during Phase 3)"
      - "Pair and blind-judge with 3 strictly blinded, tool-stripped judges: $PY $DARWIN/scripts/darwin.py pair --a W/runs/<last-kept> --b W/runs/s{round} --out W/blind/r{round} --key W/keys/r{round}.json --judges 3 --redact W"
      - "Tally ratchet: $PY $DARWIN/scripts/darwin.py tally --key W/keys/r{round}.json --votes W/votes/r{round} --old-skill <last-kept-SKILL.md> --new-skill <current-SKILL.md>"
      - "Verify any judge fact_claim statically and confirm Immutable Zone retention (verified facts and safety invariants override votes)"
      - "Apply deterministic ratchet: keep iff (win > loss with zero check/safety regressions) OR (tied and SKILL.md strictly shorter with all invariants intact); revert via git revert HEAD (NEVER git reset --hard) or backup restore; stop early after 2 consecutive reverts or 2 consecutive majority_slight rounds"
    outputs:
      - "Per-round diffs, W/votes/r{round}/j1..j3.json, and results.tsv round entries"
    approval_gate:
      required: true
      gate_name: "Approval Gate 4 (Exploratory Rewrite Gate, conditional on stall)"
      approver: "automated+human"
      criteria: "Deterministic E2 tally governs targeted rounds; explicit human approval is mandatory before any structural exploratory rewrite."

  - id: phase-4-holdout-verify
    order: 5
    maps_to_stage: polish
    goal: "Run sealed holdout E2 verification (s0 vs sN), final lift score, trigger test if routed, optional live E3 check, and package final diff (Gate 5)."
    skills:
      - "Skills/darwin-skill/SKILL.md"
      - "Skills/scout-verifier/SKILL.md"
    automated_checks:
      - "Confirm holdout prompts and traces were never inspected during Phase 3"
      - "Run W/s0/ vs W/sN/ on holdout prompts in isolated dirs, pair with --judges 3 --redact W, and run darwin.py tally (without --old-skill/--new-skill); flag dev overfitting if lift == majority_loss or median checks regress"
      - "Compute final E1 review + 1 blinded judge comparing W/runs/x vs last kept dev outputs for final Dim 8"
      - "Run neighbor-inclusive trigger test if description changed or E0 flagged routing warnings"
      - "For real-system mutating skills, request user-approved E3 live check; if skipped, record 'unverified: skipped live E3'"
      - "Scout verifies Immutable Zone intact, zero untrusted-artifact escapes, and reversible diff"
    outputs:
      - "results.tsv final holdout row (eval_mode: e2-holdout)"
      - "Unified diff of evolved SKILL.md and references/ + holdout verdict + safety-check retention summary"
    approval_gate:
      required: true
      gate_name: "Approval Gate 5 (Final Sign-off)"
      approver: "human"
      criteria: "Mandatory human approval of full SKILL.md diff, per-round verdicts, holdout result, and safety-check retention before applying or promoting changes (revert to baseline if rejected)."

  - id: phase-5-report-and-promote
    order: 6
    maps_to_stage: deliver
    goal: "Emit the factual 7-section report, render optional visual result card via screenshot.mjs, and record verified evolution history."
    skills:
      - "Skills/darwin-skill/SKILL.md"
      - "Skills/scout-verifier/SKILL.md"
    automated_checks:
      - "Emit all 7 factual sections: Verdict, Scores (before -> after), Behavioral Results, Changes, Verified (E0-E3 level, prompt and judge counts), Unverified (exact reasons), Residual Risks (including N < 5 caveat)"
      - "Optional visual result card: populate templates/result-card.html strictly from results.tsv and darwin.py tally, then run NODE_PATH=~/.local/share/clipnic/node/huashu-node-modules node $DARWIN/scripts/screenshot.mjs /abs/path/card.html /abs/path/card.png --no-open (if headless Chromium is unavailable, deliver HTML and log 'unverified: headless browser unavailable')"
      - "Confirm no stray child processes remain and target skill directory contains zero leaked test artifacts"
    outputs:
      - "7-section Darwin evolution report"
      - "Optional card.html / card.png visual result card"
      - "Updated results.tsv and human-approved SKILL.md"
    approval_gate:
      required: true
      approver: "human"
      criteria: "Human confirms final report and approved diff; never auto-apply or auto-commit evolved SKILL.md diffs."
```

## Evidence Ladder (E0 to E3) and Five Approval Gates

| Level | Command / Method | Permitted Decision Scope |
|---|---|---|
| **E0 Static Audit** | `darwin.py check` (zero tokens, read-only) | Frontmatter, routing, size, references, syntax, secrets, paths, dev/holdout split leakage |
| **E1 Doc Review** | Independent reviewer reading `SKILL.md` + execution transcripts | Coarse triage and failure hypotheses only (never decides `keep` or `revert`) |
| **E2 Behavioral Run** | Isolated executors + blinded tool-stripped judges (`darwin.py pair` + `darwin.py tally`) | Skill lift vs bare baseline, round-over-round `keep`/`revert`, and holdout overfitting checks |
| **E3 Live Verification** | User-approved run in real target environment | Delivery readiness for skills mutating live systems (otherwise mark `unverified: skipped live E3`) |

**Five Mandatory Approval Gates:**
1. **Gate 1 (Phase 0):** Confirm rollback mechanism (git branch vs backup directory) and operational **Immutable Zone**.
2. **Gate 2 (Phase 1):** Approve `test-prompts.json` (`dev`/`holdout` split, safety prompts, and any `N < 5` smoke caveat).
3. **Gate 3 (Phase 2):** Approve E2 baseline lift scorecard and optimization priorities before any file edits.
4. **Gate 4 (Phase 3, conditional):** Approve structural exploratory rewrite if single-hypothesis rounds stall.
5. **Gate 5 (Phase 4):** Approve final `SKILL.md` diff, per-round verdicts, holdout result, and safety-check retention before keeping changes.

## Runtime and Reference Links
- Governance and architecture: [[wiki/governance/darwin-skill-evolution]], [[wiki/governance/approvals-and-privacy]], [[wiki/governance/prompt-contracts]], [[wiki/governance/engine-selection-matrix]].
- Sibling workflows: [[Workflows/WF-28-nuwa-persona-distiller]], [[Workflows/WF-013-research-refresh]].
