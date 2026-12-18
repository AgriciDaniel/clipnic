---
type: "note"
title: "Earshot Local Agent Sound Design"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["craft", "audio", "sfx", "earshot"]
---

# Earshot Local Agent Sound Design

**Answer first:** Use `Leonxlnx/earshot` (`src-22`, `v1.0.0`, MIT License, pinned commit `7a7f7c5c70d4a763a1eca4b3666af7c77e313f97`) as Clipnic's offline CPU-only procedural SFX synthesizer and audio-listening critic when bespoke timing, pitch, material, UI/motion transition sync, or repeatable seeded variations beat stock recordings. Always inspect synthesized sounds before timeline promotion and master final stereo mixes to `-14.0 LUFS` EBU R 128 (`src-07`).

## Pinned Runtime and PyPI Collision Guardrail

Plain `earshot` on PyPI is an unrelated third-party package (`src-22`). Never run `pip install earshot` or `uv pip install earshot`. Always install strictly pinned by full GitHub commit SHA into the isolated CPU-only virtual environment:

```bash
uv pip install "earshot @ git+https://github.com/Leonxlnx/earshot@7a7f7c5c70d4a763a1eca4b3666af7c77e313f97"
```

- **Isolated binary path:** `~/.local/share/clipnic/venvs/earshot/bin/earshot` (Python `3.12.16`, CPU-only).
- **Verified offline invocation env:** Set `EARSHOT_THREADS=3` and `EARSHOT_OFFLINE=1` so synthesis and cached listening checks stay deterministic, bounded on CPU threads, and strictly offline with zero outbound network calls.

## Procedural Synthesis Surfaces (`make`, `sfx`, `kit`, `recipe`)

Base synthesis downloads zero models and requires zero network access (`src-22`):

- **`earshot make`:** Generates 922 procedural sound effects across 384 families. This includes 309 learned numeric models derived from 692 CC0 and public-domain recordings (with zero raw audio files shipped in the package), alongside rule-based, physics, interface, ambience, film, drum, and synth generators.
  - Ready-made sets: `--set ui|game|arcade|film`.
  - Tonal, material, spatial, and repeatability axes: `--bright`, `--hard`, `--ring`, `--size`, `--space`, `--width`, `--energy`, `--motion`, `--lufs`, and `--seed`.
- **`earshot sfx` and `earshot kit`:** Accesses 252 film-bank sounds and cohesive kit presets (`calm`, `crisp`, `minimal`, `launch`) for matched UI and motion cue families.
- **`earshot recipe`:** Exposes 99 cookbook recipes for repeatable multi-layer sound construction.

## Local Audio Critic (`describe` and `measure`)

Never promote uninspected procedural audio directly onto a release timeline. Earshot pairs zero-model objective measurement with an optional local CPU-only listening critic (`src-22`):

- **`earshot measure`:** Runs with zero downloaded models and reports objective peak, loudness, duration, and spectral measurements.
- **`earshot describe`:** Runs locally on CPU (`torch_cuda_used: False`, optional `listen` extra, ~1.1 GB download / ~2.2 GB on disk once cached offline under `EARSHOT_OFFLINE=1`) using two pinned safetensors models:
  - **CLAP:** `laion/larger_clap_general` @ `16c8cc3159a3c8a31e8ff5ef1f66b0d9ab3667db` (Apache-2.0)
  - **AudioSet tagger (AST):** `MIT/ast-finetuned-audioset-10-10-0.4593` @ `f826b80d28226b62986cc218e5cec390b1096902` (BSD-3-Clause)
- Outputs calibrated semantic tags (z-scores), alternative readings, AudioSet labels, and objective measurements so agents can verify that a rendered whoosh, click, or impact actually reads as intended before commit.

## Bespoke Authoring (`build` and `fit`)

- **`earshot build`:** Drafts, renders, hears, and tunes bespoke sounds outside the base catalogue from recorded or parametric parts. Passing `--no-listen` keeps `earshot build` completely offline with zero downloaded models.
- **`earshot fit`:** Runs analysis-by-synthesis to translate a user recording into a forge recipe, resynthesis, and spectrogram using `--kind auto|modal|spectral|sines|gesture|hybrid`.

## Commercial Rights and Upload Restrictions

- **Code license:** MIT License (`src-22`).
- **Procedural renders (`make`, `sfx`, `kit`, `forge`):** Every sound rendered by these commands belongs to the renderer and is commercial-safe with zero attribution required.
- **Fitted derivatives (`earshot fit`):** Outputs are derivatives of the input recording and inherit that source recording's license. Verify and log source rights before any commercial use.
- **External upload ban:** Never run `earshot llm --yes-upload` without explicit single-use operator approval. That flag uploads audio to the external Gemini API and requires an API key, violating Clipnic's zero-key offline default.

## Sourcing Boundary and `-14.0 LUFS` Mastering

Apply a strict three-tier sourcing boundary before synthesizing new SFX (`src-20`, `src-22`), then conform every cue to studio loudness targets (`src-07`):

1. **Local curated library first (`~/Music/sound effects/`):** Check already-vetted local recordings on disk for real acoustic foley, risers, and stingers.
2. **Tier 0 open archives second (`src-20`):** Check Mixkit, Wikimedia Commons, Internet Archive, and NASA when genuine real-world acoustic recordings are needed, logging licence and attribution in `ATTRIBUTIONS.md` and `AssetRightsRecord`.
3. **Earshot synthesis third (`src-22`):** Synthesize with `earshot` whenever the scene needs exact frame timing, custom pitch or material character, matched UI/motion transition families, or repeatable seeded variations offline with zero attribution overhead.
4. **Final EBU R 128 mastering (`src-07`):** Master final stereo mixes in `vh-polish` and `vh-edl` to `-14.0 LUFS` integrated loudness (`-14.0 +/- 0.3 LUFS`), tuck SFX cleanly below dialogue priority, and hold true peak strictly `< -1.0 dBTP` (studio master limiter ceiling `-1.5 dBTP`).

## Related Notes

- [[wiki/craft/audio-loudness-ebu-r128]]
- [[wiki/craft/zero-key-open-archive-sourcing]]
- [[wiki/governance/video-repo-catalog]]
- [[wiki/governance/licensing-matrix]]
