---
name: "remotion-21st-video"
category: "motion"
engine: "remotion-21st"
status: "active"
updated: "2026-12-15"
description: "Build React/Tailwind programmatic videos with Remotion v4 best practices and search-first 21st.dev/community/video + 21st.dev UI components."
---

# remotion-21st-video

Build React/Tailwind programmatic videos with Remotion v4 best practices and search-first 21st.dev/community/video + 21st.dev UI components.

## Operating Rules
1. **Search-first (`21st`):** Search `21st.dev/community/video` (Titles & Phrases, Interface in Action & Cursors, Backgrounds & Transitions, Numbers & Data, Devices & Finales/CTAs) and general `21st.dev` UI components before hand-writing motion/UI blocks. Free `search` first; never fish with metered calls or publish `--public` without single-use approval.
2. **CaMeL Untrusted-Code Gate:** Inspect every fetched 21st component and run `vh-codefilm::scan_untrusted_source_tree` before bundling (`21st-dev/magic-mcp` issue #46).
3. **Remotion v4 Best Practices:** Pure frame-driven rendering via `useCurrentFrame()`, clamp every `interpolate()` (`extrapolateLeft`/`extrapolateRight: "clamp"`), pass `fps` from `useVideoConfig()` into every `spring()`, prefer `<OffthreadVideo>` over `<video>`, sequence scenes with `<TransitionSeries>`, type all props with Zod `schema`, and keep all brand tokens in `src/theme.ts`.
4. **Verification & Licence:** Run `npm run typecheck`, a 10-frame smoke render (`--frames=0-10`), and pull a 3x2 contact sheet for blind `Lens` critique. Always flag Remotion's company licence (`https://www.remotion.dev/license`) before commercial team production.

## Design Brain Real Carrier and Zero-Ornament Rule
Every Remotion composition must obey [[Design Craft/techniques/art-direction-and-visual-assets.md|Art Direction and Visual Assets]] Rules #1 and #3 and [[Design Craft/SLOP-BANLIST.md|Slop Banlist]]:
- **Mount real UI and real data:** Drive `RealProductCapture` and `Real21stUiComponent` beats from actual Playwright/Spectacle app captures or CaMeL-vetted `21st.dev` components populated with real project data, never empty wireframe boxes or invented stats.
- **Zero-ornament hard ban:** Never render synthetic sine waves (`df/dt`), unprompted floating 3D cards in empty grey rooms, particle fields, glowing purple/indigo gradients, neon glow borders, or placeholder diagrams as proof of craft.
- **Multi-beat films route through `/hybrid-directors-cut`:** For multi-beat product launches or showcases, orchestrate shot-by-shot via `Skills/hybrid-directors-cut/SKILL.md` (`[[Workflows/WF-30-hybrid-directors-cut.md|WF-30]]`) so Remotion + `21st.dev` handles crisp real-UI scenes paired with Huashu Motion `--transparent` alpha overlays, Huashu Art mixed-media cutaways, `$0` cinema plates, and `Earshot` SFX on one `vh-edl` timeline.

## Reference Notes
- [[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director and Optics]]
- [[Skills/hybrid-directors-cut/SKILL.md|hybrid-directors-cut]]
- [[Workflows/WF-30-hybrid-directors-cut.md|WF-30 Hybrid Director's Cut]]
- [[wiki/engines/remotion|Remotion v4]]
- [[wiki/engines/21st-video|21st.dev Video Components]]
