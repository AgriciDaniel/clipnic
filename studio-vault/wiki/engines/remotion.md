---
type: "note"
title: "Remotion v4 Programmatic Video Best Practices"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["engine", "remotion", "react"]
---

# Remotion v4 Programmatic Video Best Practices

**Answer first:** Use Remotion v4 (src-01, src-02) when a video needs real React/Tailwind UI mockups, complex HTML/CSS layouts, or `21st.dev/community/video` components (src-05).

## Mandatory Engineering Rules (src-01, src-02)
- Keep visuals a pure function of `useCurrentFrame()`.
- Always clamp `interpolate()` with `extrapolateLeft: "clamp"` and `extrapolateRight: "clamp"`.
- Always pass `fps` from `useVideoConfig()` into `spring()`.
- Always prefer `<OffthreadVideo>` over HTML `<video>` for deterministic frame extraction.
- Sequence multi-scene films with `<TransitionSeries>` (`@remotion/transitions`) and type inputs via Zod `schema`.
- Verify every render with `npm run typecheck`, a 10-frame smoke render (`--frames=0-10`), and a pulled contact sheet.
- **Licence gate (src-03):** Remotion is source-available; check `https://www.remotion.dev/license` before commercial team use ([[wiki/governance/licensing-matrix]]).
