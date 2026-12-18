---
name: "fframes-studio"
category: "motion"
engine: "fframes"
status: "active"
updated: "2026-12-14"
description: "Scaffold, author, security-scan, preview, and render high-speed native Rust programmatic videos using dmtrKovalenko/fframes (svgr!, Skia Vulkan/CPU, AudioMap)."
---

# fframes-studio

Scaffold, author, security-scan, preview, and render high-speed native Rust programmatic videos using dmtrKovalenko/fframes (svgr!, Skia Vulkan/CPU, AudioMap).

## Operating Rules
1. Scaffold inside `<project>/sandboxes/fframes-<id>/` via `clipnic fframes new` or `FFramesAdapter::scaffold_project`.
2. Route every color, font, and timing constant through `src/theme.rs` (zero hardcoded hex inside scene functions).
3. Enable `features = ["compile-time-svgtree"]`; prefer `fframes_skia_renderer` Vulkan on a supported GPU with automatic `tiny-skia` CPU fallback.
4. Use `AudioMap` / `AudioTrack` for beat-grid alignment, ducking, and master limiting.
5. Pass `scan_untrusted_source_tree` before building, emit a 3x2 contact sheet PNG, submit to blind `Lens` review, and promote final MP4 through `vh-media::verify_full_decode` + `promote_atomic`.
