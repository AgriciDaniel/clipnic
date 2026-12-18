# Source src-27: NandhaKishorM/laya Calibrated System-1 Decision Engine

- **Origin:** `https://github.com/NandhaKishorM/laya` (official Apache-2.0 repository; version `v0.6.0`, pinned commit `a3f64e75e727179cb1ea330ccc73d1ce7325c174`)
- **Source type:** `official`
- **Retrieved:** `2026-12-14`
- **Refresh due:** `2027-01-13`
- **Confidence:** `evidence-based`
- **Immutable local capture:** Catalogued and provisioned CPU-only under `~/.local/share/video-hub-pro/venvs/laya` (`wiki/governance/video-repo-catalog.md`, `wiki/governance/licensing-matrix.md`, and `wiki/governance/laya-calibrated-decisions.md`).
- **Key claims:**
  - `NandhaKishorM/laya` (`v0.6.0`, `Apache-2.0`, pinned commit `a3f64e75e727179cb1ea330ccc73d1ce7325c174`) is a 421M ModernBERT-large + RLCD calibrated probability System-1 decision engine exposing the classic `laya.Agent()` encoder plus optional `VegaAgent`.
  - It ships `laya.evals` pure-NumPy calibration metrics (`ece`, `brier`, `aurc`, `selective_accuracy`) and 13 folded fitted heads including `prompt-injection-guard`, `agent-gate`, and `model-routing`.
  - Video Hub Pro provisions Laya using Option A CPU-only inside `~/.local/share/video-hub-pro/venvs/laya` (`torch==2.15.0+cpu`, zero CUDA wheels so Maxine NIM GPU VRAM is never contended, and zero 850 MB Hugging Face checkpoint pre-download; weights are opt-in via `vh laya warmup`).
