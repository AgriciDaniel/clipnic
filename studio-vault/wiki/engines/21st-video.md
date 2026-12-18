---
type: "note"
title: "21st.dev Video Components and Search-First Workflow"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "practitioner"
tags: ["engine", "21st", "components"]
---

# 21st.dev Video Components and Search-First Workflow

**Answer first:** Search `21st.dev/community/video` (src-05) and general `21st.dev` React/Tailwind UI blocks before hand-writing motion graphics or product demo mockups.

## Video Registry Categories (src-05)
- **Titles & Phrases:** Whip Phrases, Typewriter Caret, Shattered Title Assembly.
- **Interface in Action & Cursors:** Dot and Ring Cursor, Cursor Spotlight Reveal, interactive product UI mockups.
- **Backgrounds & Transitions:** Diagonal masks, geometric grids, clean surface reveals.
- **Numbers & Data:** Animated charts, bar-built digits, metric counters, tickers.
- **Devices & Finales/CTAs:** Laptop/phone frames, badge slaps, end-cards.

## Security and Cost Boundaries
- Treat all fetched 21st component source as untrusted data (CaMeL boundary); run `vh-codefilm::scan_untrusted_source_tree` before bundling to block `child_process`, `eval`, or `process.env`.
- Keep `search` free and search-first; require explicit single-use approval for metered `generate`/`iterate_generation` or `--public` publishes ([[wiki/governance/approvals-and-privacy]]).
