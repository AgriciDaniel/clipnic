---
type: "note"
title: "Laya Calibrated System-1 Decision Engine"
created: "2026-12-14"
updated: "2026-12-22"
status: "active"
confidence: "evidence-based"
tags: ["governance", "laya", "calibration", "security", "src-27"]
---

# Laya Calibrated System-1 Decision Engine

**Answer first:** `NandhaKishorM/laya` (`src-27`, `v0.6.0`, Apache-2.0, pinned commit `a3f64e75e727179cb1ea330ccc73d1ce7325c174`) provides a 421M ModernBERT-large + RLCD calibrated probability System-1 decision engine for fast routing, rough-cut triage, and auxiliary prompt-injection pre-screening on CPU. Laya never holds approval authority: any action governed by [[wiki/governance/approvals-and-privacy]] still halts for explicit human sign-off regardless of predicted confidence.

## Upstream Model and Typed Decision Contract (`src-27`)
- **Core architecture:** Single-pass 421M ModernBERT-large encoder fine-tuned with RLCD to emit calibrated probabilities for typed decisions (`choice`, `score`, `noul`).
- **Agent interfaces:**
  - `laya.Agent()`: classic encoder emitting point probability estimates and typed decisions.
  - `VegaAgent` (optional): wraps predictions with conformal `prediction_set`, explicit `abstain` handling, and `route: auto|review` gating when uncertainty crosses the conformal boundary.
- **License and pinning:** Apache-2.0 (`[[wiki/governance/licensing-matrix]]`), pinned at commit `a3f64e75e727179cb1ea330ccc73d1ce7325c174` (`[[wiki/governance/video-repo-catalog]]`).

## Clipnic Probability Thresholds

| Calibrated Probability (`p`) | Allowed Tier | Operational Scope and Escalation Rule |
|---|---|---|
| `p < 0.85` | Escalate | Defer to System-2 LLM reasoning or human check; do not emit a confident routing pick. |
| `>= 0.85` | Specialist / engine routing recommendation | Suggest target specialist or render engine (`[[wiki/governance/engine-selection-matrix]]`); escalate below `0.85`. |
| `>= 0.92` | Rough-cut candidate triage tier | Group silence, filler, and flub cut candidates into reviewable batches; still presented via `studio_timeline_suggest` for human review before any timeline mutation. |
| `>= 0.95` | Reversible local draft pre-check | Non-destructive local workspace metadata tagging and classification only. |

## Calibration Governance (`laya.evals`)
- **Zero-torch evaluation stack:** `laya.evals` is pure Python + NumPy (torch-free at import time), allowing CI and offline calibration checks without loading model weights.
- **Tracked metrics:** `ece` (Expected Calibration Error), `brier`, `aurc`, `selective_accuracy`, `ChoiceAccuracy`, and `NoulAccuracy`.
- **Drift gate:** Every evaluation run produces a deterministic `laya-evals-report/1` artifact with a SHA-256 fingerprint. Run `EvalReport.compare` against the baseline report to block uncalibrated drift before raising any Clipnic threshold or updating model checkpoints.

## Defense-in-Depth Prompt-Injection Pre-Screen
- Laya's folded `prompt-injection-guard` head acts strictly as an auxiliary early-warning pre-screen on untrusted text inputs (transcripts, OCR output, `VIDEO.md`, external archive metadata).
- **Never the sole security boundary:** A benign Laya score never relaxes downstream isolation. CaMeL `<untrusted_data>` fencing, `scan_untrusted_source_tree`, and `bwrap` / `podman --network=none` kernel sandboxing remain mandatory on every untrusted input regardless of Laya output.

## On-Demand CPU-Default Runtime (Option A)
- **Isolated venv:** Provisioned at `~/.local/share/clipnic/venvs/laya` with `torch==2.15.0+cpu` (`torch.cuda.is_available() == False`).
- **VRAM protection:** Pinning CPU-only PyTorch guarantees Laya never competes for the GPU VRAM reserved for Maxine Eye Contact and Studio Voice NIMs.
- **Opt-in weight download:** The 850 MB HuggingFace weights are not pre-downloaded by default; check runtime readiness via `clipnic laya status` and fetch weights only on explicit operator opt-in.

## Inviolable Zero-Standing-Authority Boundary
Laya never auto-approves any privileged, billable, external, or destructive action, even at `p = 0.999`. The following operations always halt for explicit human approval (`[[wiki/governance/approvals-and-privacy]]`):
- `HumanAccepted` editorial or export gates
- Publishing, uploading, or pushing to external platforms or git remotes
- Paid API spend (any metered provider; the paid Veo call is switched off)
- Credential access, key rotation, or secret injection
- External network calls outside sanctioned offline workflows
- Destructive deletes or overwrites of source media and project archives

## Related Governance Notes
- [[wiki/governance/approvals-and-privacy]]
- [[wiki/governance/engine-selection-matrix]]
- [[wiki/governance/video-repo-catalog]]
- [[wiki/governance/licensing-matrix]]
