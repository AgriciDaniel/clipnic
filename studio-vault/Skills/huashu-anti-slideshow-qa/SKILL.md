---
name: "huashu-anti-slideshow-qa"
category: "qa"
engine: "huashu-art-motion"
status: "active"
updated: "2026-12-14"
keywords: ["huashu-anti-slideshow-qa", "anti-slideshow", "qa", "film-gate", "subzone-gate", "deliver", "concat-shots", "visual-qc", "huashu-art-motion"]
description: "Run all 6 huashu-art-motion QA gates (storyboard_lint.py, clip_lint.py, qa.py, subzone_gate.py, film_gate.py, deliver.py --verify), Clipnic's Rust+FFmpeg AntiSlideshowReport fallback, blind Lens review, and SHA-256 delivery verification."
---

# huashu-anti-slideshow-qa

Enforce anti-slideshow motion quality, render determinism, subtitle-band safety, palette discipline, and tamper-evident delivery on every `huashu-art-motion` (`src-18`, `v1.3.2`) output before promotion.

## Runtime Environment
All verification scripts live directly under `~/.local/share/clipnic/engines/huashu-art-motion/scripts/` and run on the unified `huashu-suite` Python 3.12 venv:

```bash
export HAM="$HOME/.local/share/clipnic/engines/huashu-art-motion"
export PY="$HOME/.local/share/clipnic/venvs/huashu-suite/bin/python"
export PLAYWRIGHT_BROWSERS_PATH="$HOME/.cache/ms-playwright"
```

## Verification Sequence

### 1. Pre-Code, Schema, and Concatenation Gates (`storyboard_lint.py`, `clip_lint.py`, `concat_shots.py`)
```bash
"$PY" "$HAM/scripts/storyboard_lint.py" <project>/storyboard.md [--script <project>/script.txt]
"$PY" "$HAM/scripts/clip_lint.py" <project>/shots/shot_01.json --strict
"$PY" "$HAM/scripts/concat_shots.py" <project>/shots --out <project>/final.mp4 [--audio <project>/narration.wav]
```
- `storyboard_lint.py`: verifies locked `Style:` / `Palette:` / `Character:`, concrete subjects (no abstract-only shots), zero unapproved blue-purple AI slop (`225-300 deg`, `S >= 0.30`), `<= 8` words per shot, `2-6s` shot lengths (`> 8s` red), and `<= 30%` text-led shots.
- `clip_lint.py --strict`: validates every Rail Track `clip.json` against `scripts/engine/clip_schema.json`, catching silent config traps (such as misplaced `"camera"` outside top-level `spec.data`) and clips `> 8s`.
- `concat_shots.py`: assembles zero-padded relative project shots deterministically without shell globbing or `ffmpeg -f concat -safe 0`.

### 2. Render Determinism and Frame QA (`scripts/qa.py`)
```bash
# Parametric clip spec
"$PY" "$HAM/scripts/qa.py" --spec <project>/shots/shot_01.json --out <project>/qa/shot_01

# Open-Field scene project
"$PY" "$HAM/scripts/qa.py" --project <project>/engine --ids <id,...> --fps 30 --out <project>/qa/scenes
```
- Checks scene load stability (`__bootErrors`) and cold-vs-hot pixel match across identical timestamps (`await window.prepare(t); window.renderFrame(t)`).
- Measures frame render ms (with `1x1 getImageData` flush), pixel motion area (`% diff > 12`), still-pair ratio (`< 0.05%`), smoothness spikes vs smooth camera events (`<= 2.0s`), and transition smoke frames at `p = 0.25, 0.5, 0.75`.
- Reports framing clues for text clipping, label overlap, subtitle-band intrusions (`y >= 920` at 1080p), and near-blank frames. Retain `qa.json`, `qa.md`, and 4-frame + heatmap `.jpg` artifacts.

### 3. Subtitle-Band Guard (`scripts/subzone_gate.py`)
```bash
"$PY" "$HAM/scripts/subzone_gate.py" <project>/final.mp4 --band 920 --fps 10 --thresh 150
```
- Scans clean (subtitle-free) light-background renders (`whiteboard`, `paper`, light keynote) for dark non-text graphic intrusions (`luma < 95`) inside the bottom `y >= 920` (1080p) subtitle band.
- Skip on textured backdrops (such as Vox kraft paper) where luma thresholds cause false positives, relying on `qa.py` framing clues and visual review instead.

### 4. MP4 Anti-Slideshow Hard Gate (`scripts/film_gate.py`)
```bash
"$PY" "$HAM/scripts/film_gate.py" <project>/final.mp4 [--json] [--vertical auto|yes|no] [--sub-band 0.15]
```
Exit codes: `RED = 2`, `YELLOW` or `GREEN = 0`, unreadable input `= 1`. Works on any MP4 via FFmpeg + OpenCV.
- **Fail immediately (RED blockers):**
  - `fast_ratio < 0.035`
  - `blank_run_s >= 0.3s`
  - `blue_purple_share >= 0.30` (pass `--allow-blue-purple "<reason>"` only with explicit user approval)
- **Investigate and revise (YELLOW warnings):**
  - `fast_ratio < 0.06`
  - `blue_purple_share >= 0.12`
  - Inspect diagnostic metrics (`slow_zoom_share`, `push_in_per_min`, `page_frame_share`, `dead_bg`, `dissolve_share`) to eliminate disguised slideshows and consecutive push-in chains.
- Note: intentional reading holds are valid in explainer grammars; never inject artificial jitter to game motion thresholds. Cap automated fix-and-rerender loops at 2 cycles.

### 5. Native Rust+FFmpeg Fallback (`AntiSlideshowReport`)
- Run Clipnic's engine-agnostic Rust+FFmpeg `AntiSlideshowReport` (mandatory whenever Python/OpenCV is unavailable, and recommended alongside `film_gate.py`).
- Verify acceptable static-frame ratio, zero `> 3.5s` frozen-slide holds, sufficient motion energy, and no monotonous zoom chains.

### 6. Blind `Lens` Review and Tamper-Evident Delivery (`scripts/deliver.py`)
- Pass `--stills` PNGs, `qa.py` contact sheets/heatmaps, and QA telemetry to blind `Lens` (isolated from author scratchpads and external scraped text) to grade all **Six Failure Modes** (Slideshow PPT, Copied demo assets, Abstract text-only shot, Dead/empty frame, Code-drawn substitute for real assets, Style collage/AI slop) into `<project>/review/review.md`; require `CriticVerdict: ship` ([[wiki/craft/anti-slop-video-rules]]).
- Run `deliver.py` (which executes `film_gate.py` first, exits `2` on RED without copying, copies green/yellow renders to `--out`, and writes a SHA-256 tamper-evident facts block to `--out/delivery-notes.md`), then verify integrity:
  ```bash
  "$PY" "$HAM/scripts/deliver.py" <project>/final.mp4 --root <project> --qa <project>/qa/<dir> --out <project>/output/ \
    [--project <project>/engine | --spec <project>/shots/shot_01.json]
  "$PY" "$HAM/scripts/deliver.py" --verify <project>/output/delivery-notes.md
  ```
- Never hand-edit the facts block inside `delivery-notes.md`; add commentary only in the Production Notes section. Confirm `AssetRightsRecord` completeness and `"$PY" "$HAM/scripts/check_release.py"` pass before `vh-media` SHA-256 atomic promotion ([[wiki/huashu-art-motion/asset-licensing-and-security]]).

## Reference Notes
- [[wiki/huashu-art-motion/anti-slideshow-qa-gates]]
- [[wiki/huashu-art-motion/huashu-overview]]
- [[wiki/huashu-art-motion/asset-licensing-and-security]]
- [[wiki/craft/anti-slop-video-rules]]
