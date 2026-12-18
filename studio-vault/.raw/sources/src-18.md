# Source src-18: alchaincyf/huashu-art-motion Deterministic Editorial Motion System

- **Origin:** `https://github.com/alchaincyf/huashu-art-motion` (official editorial motion graphics system, MIT code with explicit non-MIT bundled asset exclusions; pinned commit `ca7faa69ef7fd4e811a097ed4363d04810767157`, `v1.3.2`, `release-manifest.json` 520 paths; locally hardened English-upgraded Huashu Best One runtime sync at `~/.local/share/video-hub-pro/engines/huashu-art-motion`)
- **Source type:** `official`
- **Retrieved:** `2026-12-14`
- **Refresh due:** `2027-01-13`
- **Confidence:** `evidence-based`
- **Immutable local capture:** Adopted as a Tier 1 Main Creation Suite editorial motion graphics lane in Video Hub Pro (`wiki/huashu-art-motion/huashu-overview.md` and `wiki/governance/video-repo-catalog.md`) with strict licence separation between MIT code and excluded non-MIT bundled assets, running on the unified Python venv `~/.local/share/video-hub-pro/venvs/huashu-suite/` and shared Node dependencies `~/.local/share/video-hub-pro/node/huashu-node-modules/`.
- **Key claims:**
  - `alchaincyf/huashu-art-motion` licenses its engine and pipeline code under MIT while explicitly excluding bundled character art and proprietary/third-party font assets from MIT redistribution; Video Hub Pro uses only clean-licensed or user-supplied characters and fonts.
  - Its architecture defines a Dual-Track production model (Open-Field freeform editorial motion vs Rail Track structured pacing), storyboard-first `--stills` inspection, and deterministic headless Playwright `renderFrame(t)` capture.
  - The system ships 35+ Art Style Recipes, 9 Explainer Grammars, and deterministic anti-slideshow quality gates (`storyboard_lint.py`, `clip_lint.py`, `qa.py`, `film_gate.py`, and `deliver.py`) that block static slide-deck exports and enforce visual motion density before delivery.
  - **Best One local runtime sync:** Synced from the locally hardened English-upgraded Huashu Best One suite into `~/.local/share/video-hub-pro/engines/huashu-art-motion` using the unified `venvs/huashu-suite/` Playwright/Python runtime and shared `node/huashu-node-modules/` Node tree inside offline kernel sandboxes.
