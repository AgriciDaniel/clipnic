---
type: "note"
title: "FFrames Rust Programmatic Video Engine"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["engine", "fframes", "rust"]
---

# FFrames Rust Programmatic Video Engine

**Answer first:** Use `dmtrKovalenko/fframes` (MIT, src-04) when you need fast programmatic motion graphics, kinetic typography, data visuals, shaders, 3D SVG, or beat-synced promos. It bypasses headless Chromium and renders >30x faster than browser-based engines.

## Core Mechanics (src-04)
- Define compositions in Rust via the `Video` trait (`FPS`, `WIDTH`, `HEIGHT`, `duration()`, `audio()`, `render_frame()`).
- Author frames with `fframes::svgr!` and enable `features = ["compile-time-svgtree"]` so static SVG subtrees cache across frames.
- Render on Linux with GPU-accelerated `fframes_skia_renderer` (Vulkan on a supported GPU) or portable multi-core `tiny-skia` CPU fallback.
- Mix and duck soundtracks sample-accurately via `AudioMap` / `AudioTrack` plus master limiter, and inspect renders with `cargo-fframes` PNG contact sheets.
- Keep all brand colors and fonts centralized in `src/theme.rs` ([[wiki/craft/anti-slop-video-rules]]).
