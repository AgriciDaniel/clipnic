# Source src-22: Leonxlnx/earshot Local CPU Procedural SFX Engine

- **Origin:** `https://github.com/Leonxlnx/earshot` (official MIT-licensed local procedural sound effects synthesizer and CPU listening critic; version `1.0.0`, pinned commit `7a7f7c5c70d4a763a1eca4b3666af7c77e313f97`)
- **Source type:** `official`
- **Retrieved:** `2026-12-14`
- **Refresh due:** `2027-01-13`
- **Confidence:** `evidence-based`
- **Immutable local capture:** Catalogued as an MIT-licensed, zero-key local audio synthesis lane in Video Hub Pro (`wiki/governance/video-repo-catalog.md`, `wiki/governance/licensing-matrix.md`, and `wiki/craft/earshot-agent-sound-design.md`).
- **Key claims:**
  - `Leonxlnx/earshot` (`1.0.0`, pinned commit `7a7f7c5c70d4a763a1eca4b3666af7c77e313f97`, MIT License) provides 100% local CPU-only procedural SFX synthesis covering `make` (922 sounds across 384 families), `sfx`/`kit` (252 film bank sounds), 99 cookbook recipes, and `build`/`fit` workflows.
  - Optional local CPU listening critic (`describe`) evaluates rendered audio locally using CLAP (`laion/larger_clap_general`, Apache-2.0) and MIT AudioSet AST (`MIT/ast-finetuned-audioset-10-10-0.4593`, BSD-3-Clause) with zero cloud API calls.
  - Synthesized audio belongs to the renderer and is commercial-safe with zero attribution required (`earshot fit` outputs inherit the license of the input recording).
  - **Critical PyPI supply-chain safety rule:** The `earshot` package on PyPI is an UNRELATED third-party package. Always install strictly pinned from GitHub via `earshot @ git+https://github.com/Leonxlnx/earshot@7a7f7c5c70d4a763a1eca4b3666af7c77e313f97` into `~/.local/share/video-hub-pro/venvs/earshot`.
