---
name: "earshot-sound-design"
category: "audio"
engine: "earshot"
status: "active"
updated: "2026-12-14"
description: "Synthesize, listen-verify, mix, and rights-log offline procedural SFX via pinned Leonxlnx/earshot for Echo, Dash, Vega, Nova, and Scout."
---

# earshot-sound-design

Generate, inspect, and clear offline procedural sound effects with `Leonxlnx/earshot` (`src-22`, pinned commit `7a7f7c5c70d4a763a1eca4b3666af7c77e313f97`, `v1.0.0`, MIT License) without PyPI supply-chain risk, unverified audio commits, or loudness violations.

## Studio Role Responsibilities

- **Echo (Audio Engineer):** Owns SFX selection, Earshot synthesis (`make`, `sfx`, `kit`, `build`, `fit`), mandatory listening inspection, dialogue-priority `SOUNDS` track balance, and final `-14.0 LUFS` EBU R 128 mastering (`src-07`).
- **Dash (Motion Designer):** Supplies frame-accurate transition, kinetic typography, cursor, and UI reveal cues with duration, material, and energy notes so Echo synthesizes frame-locked hits instead of generic stock whooshes.
- **Vega (Story Editor):** Approves dramatic spotting on the `SOUNDS` lane so accent SFX support scene turns and pacing without competing with spoken narration.
- **Nova (Secretary):** Enforces the reuse-first sourcing gate, tracks `AssetRightsRecord` completeness across project deliverables, and blocks any unapproved external upload request (`--yes-upload`).
- **Scout (Verifier):** Audits pinned commit provenance, confirms every promoted Earshot asset passed listening or objective measurement verification, and verifies final EBU R 128 loudness and true-peak ceilings before `HumanAccepted` export.

## Mandatory 5-Step Workflow

### 1. Reuse vs Synthesize Decision Gate
Follow this exact order before invoking Earshot (`src-20`, `src-22`):
1. **Local vetted library first:** Search `~/Music/sound effects/` for real recorded foley, clicks, or stingers already cleared on disk.
2. **Tier 0 open archives second:** Check Mixkit, Wikimedia Commons, Internet Archive, and NASA when genuine acoustic recordings fit the scene, logging licence terms and `ATTRIBUTIONS.md` per [[wiki/craft/zero-key-open-archive-sourcing]].
3. **Earshot procedural synthesis third:** Choose `earshot make`, `sfx`, `kit`, or `build` when the edit needs exact duration sync, custom pitch/material/space shaping, cohesive UI/motion kits (`calm|crisp|minimal|launch`), or repeatable `--seed` variations offline with zero attribution overhead.
4. **Resynthesis (`earshot fit`):** Use only on recordings with verified clearance; fitted outputs inherit the source recording's license.

### 2. Pinned Isolated Venv Execution
- Always invoke the isolated CPU-only binary with explicit offline and thread bounds:
  ```bash
  EARSHOT_THREADS=3 EARSHOT_OFFLINE=1 ~/.local/share/clipnic/venvs/earshot/bin/earshot <subcommand> ...
  ```
- **PyPI collision hard ban:** Plain `earshot` on PyPI is an unrelated third-party package. Never run `pip install earshot` or `uv pip install earshot`. Reinstalls or repairs must strictly pin GitHub commit `7a7f7c5c70d4a763a1eca4b3666af7c77e313f97`:
  ```bash
  uv pip install "earshot @ git+https://github.com/Leonxlnx/earshot@7a7f7c5c70d4a763a1eca4b3666af7c77e313f97"
  ```
- **Synthesis commands (zero models, zero network):**
  - `earshot make` (922 procedural SFX in 384 families; `--set ui|game|arcade|film`; `--bright`, `--hard`, `--ring`, `--size`, `--space`, `--width`, `--energy`, `--motion`, `--lufs`, `--seed`).
  - `earshot sfx` and `earshot kit` (252 film bank sounds; kit presets `calm|crisp|minimal|launch`) plus `earshot recipe` (99 cookbook recipes).
  - `earshot build --no-listen` for offline parametric drafting without cached critic weights.
- **External upload hard ban:** Never pass `earshot llm --yes-upload` without explicit single-use operator approval (uploads audio to the external Gemini API and requires a key).

### 3. Mandatory "Listen Before Promoting" Gate
No synthesized file may enter a committed timeline or final `SOUNDS` lane uninspected:
- **Primary check:** Run `clipnic audio earshot describe --input <clip>` (CPU-only local critic with `torch_cuda_used: False`, using cached pinned CLAP `laion/larger_clap_general` @ `16c8cc3159a3c8a31e8ff5ef1f66b0d9ab3667db` and AST `MIT/ast-finetuned-audioset-10-10-0.4593` @ `f826b80d28226b62986cc218e5cec390b1096902` under `EARSHOT_OFFLINE=1`). Confirm the calibrated z-score tags, alternative readings, and AudioSet labels match the requested visual cue.
- **Zero-model fallback check:** If the optional `listen` extra (~1.1 GB download / ~2.2 GB on disk) is not yet cached, run `earshot measure <clip>` for objective peak, loudness, and duration verification and flag the asset for Echo and Scout manual audition before promotion.
- Reject or re-seed any clip with harsh transients, unintended tonal artifacts, clipping, or mismatched semantic tags before handing it to Dash or Vega.

### 4. `-14.0 LUFS` EBU R 128 Headroom and Dialogue Priority
- Place approved SFX strictly on the dedicated `SOUNDS` lane so `VOICE` remains primary and `MUSIC` stays cleanly separated.
- Duck or tuck SFX under active narration so transient hits accent cuts and UI moves without masking consonants or competing with dialogue.
- Master final stereo deliverables in `vh-polish` and `vh-edl` to `-14.0 LUFS` integrated loudness (`-14.0 +/- 0.3 LUFS`) measured by FFmpeg `ebur128` (`src-07`), holding true peak strictly `< -1.0 dBTP` (studio master limiter target `-1.5 dBTP` per [[wiki/craft/audio-loudness-ebu-r128]]).

### 5. Mandatory `AssetRightsRecord` Logging
Before Scout signs off on export, Echo and Nova must log every promoted Earshot clip in the project's `AssetRightsRecord`:
- **Generator pin:** `Leonxlnx/earshot` `v1.0.0` commit `7a7f7c5c70d4a763a1eca4b3666af7c77e313f97` (`src-22`).
- **Command provenance:** Subcommand (`make`, `sfx`, `kit`, `build`, `forge`, or `fit`), exact parameters/preset, and `--seed` value for deterministic reproduction.
- **Rights status:**
  - `make`, `sfx`, `kit`, `forge`: `MIT-Procedural-Owned` (commercial-safe, zero attribution required).
  - `fit`: Inherit and record the exact source recording license, origin, and commercial-clearance status before commercial release.
- **Verification proof:** Record the `clipnic audio earshot describe` summary (or `earshot measure` + manual audition note when `listen` is uncached) and SHA-256 digest of the promoted WAV file.

## Related References

- [[wiki/craft/earshot-agent-sound-design]]
- [[wiki/craft/audio-loudness-ebu-r128]]
- [[wiki/craft/zero-key-open-archive-sourcing]]
- [[wiki/governance/video-repo-catalog]]
- [[wiki/governance/licensing-matrix]]
