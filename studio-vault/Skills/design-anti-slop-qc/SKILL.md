---
name: "design-anti-slop-qc"
category: "quality"
engine: "all"
status: "active"
updated: "2026-12-15"
description: "Enforce Design Brain SLOP-BANLIST, STYLE_TEARDOWN_METHOD, and blind separate-critic verification on both studio UI and rendered videos."
---

# design-anti-slop-qc

Enforce Design Brain SLOP-BANLIST, STYLE_TEARDOWN_METHOD, and blind separate-critic verification on both studio UI and rendered videos.

## Hard Anti-Slop Checks
1. **Zero AI Slop Kits:** Reject blue-slate + acid-green defaults, purple/indigo glow gradients, walls of identical 1px bordered boxes (Class 1), outlined pill soup (Class 2), decorative hand-drawn SVG clipart (Class 6), and synthetic filler stats (Class 11).
2. **Video Motion Discipline (`STYLE_TEARDOWN_METHOD`):** One accent / one use; slow 3-6% camera push/pan over static compositions instead of jittery elements; 400-800ms opacity crossfades; 3-5s minimum beat holds; clean UI mockups matching the palette rather than raw cluttered screen captures.
3. **Blind Critic Separation (`Lens`):** Give the critic only the production brief, 3x2 contact sheet / key stills, and target captions. Never pass builder rationale. Record `CriticVerdict` (`ship` | `revise` | `reject`) via `studio_submit_critic_verdict`.

## Design Brain Real Carrier and Zero-Ornament Rule
Enforce [[Design Craft/techniques/art-direction-and-visual-assets.md|Art Direction and Visual Assets]] Rules #1 and #3 and [[Design Craft/SLOP-BANLIST.md|Slop Banlist]] on every still, contact sheet, and storyboard:
- **Hard fail on missing real carriers:** Every beat must show a real noun subject (real footage, real product UI capture, real `21st.dev` UI component with real data, verified data graphic, directed cinema plate, or intentional type at scale). Fail any shot whose carrier is "a vibe" or an empty template.
- **Zero-ornament hard ban:** Automatically `reject` or `revise` any frame showing synthetic sine waves (`df/dt`), unprompted floating 3D cards in empty grey rooms, generic geometric solids standing in for product UI, particle fields, neon glow borders, purple/indigo glow gradients, or placeholder diagrams.
- **One film, one visual world:** On films of three or more shots, every shot follows `work/STYLE.md`, with the fewest engines that serve it and no repeated zooms in neighbouring shots. See `docs/LEAD_GUIDE.md`.

## Reference Notes
- [[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director and Optics]]
- [[Skills/hybrid-directors-cut/SKILL.md|hybrid-directors-cut]]
- [[Workflows/WF-30-hybrid-directors-cut.md|WF-30 Hybrid Director's Cut]]
- [[Design Craft/techniques/art-direction-and-visual-assets.md|Art Direction and Visual Assets]]
- [[Design Craft/SLOP-BANLIST.md|Slop Banlist]]
- [[wiki/craft/anti-slop-video-rules|Design Brain Anti-Slop Visual Craft Rules]]
