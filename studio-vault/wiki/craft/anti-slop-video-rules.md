---
type: "note"
title: "Design Brain Anti-Slop Visual Craft Rules"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "practitioner"
tags: ["craft", "design-brain", "anti-slop"]
---

# Design Brain Anti-Slop Visual Craft Rules

**Answer first:** Passing a banlist removes AI defaults; real taste comes from a brief, reference teardowns, centralized design tokens, and a separate blind visual critic (`Lens`).

## Banned Defaults (App UI and Rendered Videos)
- No blue-slate + acid-lime `#bef264` or purple/indigo glowing gradient templates.
- No walls of identical 1px bordered boxes (Class 1 Container Reflex) or outlined pill soup on every label/action (Class 2).
- No LLM hand-drawn decorative `<svg>` clipart (Class 6); use real monochrome icons, photography, or parameter-driven motion graphics.
- Maintain WCAG 2.2 AA `>= 4.5:1` text/caption contrast and visible focus + `reduce_motion` paths (src-08).
- Separate builder from critic: `Lens` grades contact sheets and screenshots without seeing builder rationale and records `CriticVerdict` (`ship` | `revise` | `reject`).

## Related Notes
- [[Design Craft/INDEX.md|Design Craft Index]]
- [[Design Craft/SLOP-BANLIST.md|Design Craft Slop Banlist]]
- [[Design Craft/PROMPTING.md|Design Craft Four-Gate Prompting]]
- [[wiki/craft/style-teardown|Reference Video Style Teardown Method]]
- [[wiki/huashu-art-motion/anti-slideshow-qa-gates|Huashu Anti-Slideshow QA Gates]]
