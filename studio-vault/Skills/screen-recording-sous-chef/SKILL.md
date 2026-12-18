---
name: "screen-recording-sous-chef"
category: "editorial"
engine: "talking-head"
status: "active"
updated: "2026-12-14"
description: "Clean-room Sous Chef workflow for transcript-driven screen-recording rough cuts, 35ms/50ms word-edge padding, 20ms audio micro-crossfades, ClipKeyframe Smart Zooms, Draw-on-Frame visual context, and review-before-commit timeline suggestions."
---

# screen-recording-sous-chef

Clean-room Sous Chef workflow (`src-21`) for turning raw screen recordings and narrated walkthroughs into tight, artifact-free rough cuts and zoomed UI tutorials without silent timeline mutations.

## Editorial Pipeline

### 1. Transcript-Driven Rough Cut with Word-Edge Padding
- Generate or load word-level timestamps from the recording transcript and preserve the uncut source media non-destructively (`non_destructive_cut`).
- Pad every kept speech segment with **35ms leading padding** before the first phoneme and **50ms trailing padding** after the final phoneme so plosives, sibilants, and word endings never clip (`src-21`).
- Keep speech and screen tracks bound together so visual cursor actions stay aligned with the words explaining them.

### 2. 20ms Audio Micro-Crossfades and Sync Lock
- Insert **20ms audio micro-crossfades** (`acrossfade` or matched `afade` out/in transitions) across every jump cut to eliminate clicks, pops, and abrupt room-tone steps.
- Keep `VOICE` `sync_link` strictly locked to the underlying screen footage across every ripple delete and trim so narration never drifts ahead of or behind UI interactions.

### 3. Repeated-Take and Flub Pruning
- Detect repeated phrases, false starts, misspoken commands, extended dead silences (`> 0.6s` without meaningful UI motion), and isolated filler words ("um", "uh", throat clears).
- Keep the cleanest final take by default. When two takes carry slightly different phrasing or stronger visual timing, retain the alternative as an explicit choice inside the suggestion batch instead of discarding it silently.

### 4. Smart Zooms Compiled Purely into `ClipKeyframe`
- Place Smart Zooms only on high-value UI moments: button clicks, command inputs, settings toggles, code edits, and metric proofs.
- Compile every zoom directly into native `ClipKeyframe` records (`target_x`, `target_y`, `scale`, `ease_in_ms`, `ease_out_ms`) with zero duplicate zoom schema structs or parallel state tables (`src-21`).
- Follow each zoom-in with a readable `comprehension-hold` (`>= 1.5s`) before easing back to `1.0` scale when moving across the screen; avoid perpetual zoom ping-pong.

### 5. Draw-on-Frame Visual Context and `studio_look_at_shot`
- Ingest reviewer or director Draw-on-Frame annotations (`Arrow`, `Box`, `Circle`, `Pin`) composited onto `work/inspect/annotated-<ms>.png` with normalized `[0.0..1.0]` bounding boxes.
- Call `studio_look_at_shot` on the annotated and post-zoom frames to confirm:
  - The `ClipKeyframe` target frames the exact annotated UI element cleanly.
  - Private bookmarks, API keys, emails, and tokens are fully redacted before any preview or export.
  - Captions and lower thirds maintain WCAG 2.2 AA `>= 4.5:1` contrast (`src-08`) and do not obscure the active UI control.

### 6. Review-Before-Commit via `studio_timeline_suggest`
- Propose all rough-cut trims, 20ms crossfades, flub removals, and `ClipKeyframe` Smart Zooms through `studio_timeline_suggest` rather than mutating the committed timeline directly (`src-21`).
- Present clear per-item descriptions so the editor can trigger 1-click `Accept All` or granular per-item `Accept` / `Reject`.
- Collapse every accepted operation from a review batch into **1 single atomic Undo step** in `TimelineHistory` so reverting an entire Sous Chef pass takes a single Undo action.

## Verification Checklist
- Word edges preserve 35ms leading and 50ms trailing clearance with zero clipped consonants.
- Every cut boundary carries a 20ms audio micro-crossfade and intact `sync_link`.
- Every Smart Zoom lives purely in `ClipKeyframe` and passes `studio_look_at_shot`.
- Final stereo mix meets `-14.0 +/- 0.3 LUFS` with `-1.5 dBTP` ceiling and zero unredacted PII.
