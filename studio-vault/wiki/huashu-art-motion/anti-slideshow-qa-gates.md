---
type: "note"
title: "Huashu Art Motion Anti-Slideshow QA Gates"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["huashu-art-motion", "qa", "anti-slideshow", "verification", "src-18"]
---

# Huashu Art Motion Anti-Slideshow QA Gates

**Answer first:** Enforce all 6 upstream QA scripts (`src-18`) plus Clipnic's native Rust+FFmpeg `AntiSlideshowReport` as hard release gates. A render that looks like a narrated PowerPoint deck, holds frozen frames, violates subtitle safe zones, or drifts into blue-purple AI slop fails automatically before delivery.

## Six Upstream QA Gates (`src-18`)

### 1. `storyboard_lint.py` (Pre-Code Storyboard Gate)
Run before writing scene code or specs:
- Enforces an explicit style recipe and palette lock ([[wiki/huashu-art-motion/art-style-recipes]]).
- Bans abstract-only subjects and bright blue-purple AI slop (`225-300 deg`, `S >= 0.30`).
- Caps on-screen text at `<= 8` tokens per shot.
- Enforces `2-6s` shot durations, `<= 30%` text-heavy shots across the film, and single-spec duration `<= 8s`.

### 2. `clip_lint.py` (Rail Track Schema Gate)
- Validates every `clip.json` against `clip_schema.json` (theme, finish preset, safe zones, cue timing, duration bounds) before spawning headless Chromium.

### 3. `qa.py` (Render Determinism and Frame Inspection Gate)
- Checks deterministic rendering via cold vs hot pixel match across identical timestamps.
- Logs render ms/frame performance.
- Measures pixel motion area (`% diff > 12`) and flags frozen still-pair frames (`< 0.05%` diff).
- Detects motion smoothness spikes against `<= 2.0s` smooth camera events and inspects transitions at `0.25`, `0.5`, and `0.75` progress marks.
- Flags text clipping, overlapping labels, blank frames, and subtitle-band intrusions (`y > 920/1080`).
- Emits machine-readable `qa.json`, human-readable `qa.md`, and a 4-frame + motion heatmap `.jpg` for blind visual critique.

### 4. `subzone_gate.py` (Subtitle-Band Intrusion Guard)
- Independently verifies that no title, label, chart axis, or callout intrudes into the bottom subtitle safe band (`y >= 920` on 1080p frames).

### 5. `film_gate.py` (MP4 Anti-Slideshow Hard Gate)
Evaluates the encoded MP4 against hard RED blockers and diagnostic YELLOW warnings:
- **Hard RED blockers (block delivery):**
  - `fast_ratio < 0.035` (insufficient lively motion energy; slideshow failure)
  - `blank_run_s >= 0.3s` (unintended blank/black run)
  - `blue_purple_share >= 0.30` (AI-slop palette takeover)
- **Primary YELLOW thresholds:**
  - `fast_ratio < 0.06`
  - `blue_purple_share >= 0.12`
- **21 diagnostic YELLOW metrics:** Includes `slow_zoom_share`, `push_in_per_min`, `page_frame_share`, `dead_bg`, and `dissolve_share`, specifically catching monotonous consecutive Ken Burns camera zooms, boxed slide frames, dead backgrounds, and lazy dissolves.

### 6. `deliver.py` (Tamper-Evident Delivery Gate)
- Invokes `film_gate.py` automatically and blocks copying with exit code `2` on any RED violation.
- Writes a tamper-evident SHA-256 facts block into `交付说明.md` recording file digests and gate outcomes, verifiable afterward via `deliver.py --verify`.

## Clipnic Native Rust+FFmpeg Fallback (`AntiSlideshowReport`)
Clipnic implements an engine-agnostic `AntiSlideshowReport` directly in Rust+FFmpeg so anti-slideshow standards remain enforced even when Python/OpenCV is unavailable or when grading renders from [[wiki/engines/fframes]] and [[wiki/engines/remotion]]:
- Computes overall static-frame ratio across the encoded video.
- Flags any frozen-slide hold exceeding `> 3.5s`.
- Quantifies frame-to-frame motion energy across shots.
- Detects monotonous consecutive zooms that mimic slideshow pacing.

## Blind `Lens` Visual Critique
Automated gates never replace visual taste. Hand the `--stills` PNGs (pre-render) and the `qa.py` 4-frame + heatmap `.jpg` (post-render) to blind `Lens` without builder rationale, and require `CriticVerdict: ship` before atomic promotion ([[wiki/craft/anti-slop-video-rules]]).

See also: [[wiki/huashu-art-motion/huashu-overview]], [[wiki/huashu-art-motion/asset-licensing-and-security]].
