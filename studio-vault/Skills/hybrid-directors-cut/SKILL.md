---
name: "hybrid-directors-cut"
category: "orchestration"
engine: "hybrid"
status: "active"
updated: "2026-12-22"
keywords: ["hybrid-directors-cut", "hybrid", "director", "directors-cut", "mixed-media", "camera-optics", "higgsfield", "shot-by-shot", "launch-film", "promo-video", "21st-remotion-huashu", "anti-slop"]
description: "Direct shot-by-shot multi-engine hybrid films combining real product captures, Remotion + 21st.dev UI, Huashu Motion kinetic/alpha overlays, Huashu Art mixed-media cutaways, FFrames/Huashu Design data graphics, physical CameraOpticsSpec presets, Earshot SFX, and Design Brain anti-slop carrier gates on one vh-edl timeline."
---

# hybrid-directors-cut

Direct multi-beat launch films, product showcases, and mixed-media promos on one unified `vh-edl` timeline. Lock **one visual world per film** in `work/STYLE.md` and use **the fewest engines that serve it** (`[[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director and Optics]]`). Use a second engine only when a shot's real carrier genuinely needs it (such as real footage plus transparent alpha titles), never for artificial variety.

## Mandatory Design Brain Carrier Gate (Before Any Code or Render)

Every shot in `work/storyboard.json` follows [[Design Craft/techniques/art-direction-and-visual-assets.md|Art Direction and Visual Assets]] Rules #1 and #3 and [[Design Craft/SLOP-BANLIST.md|Slop Banlist]] before rendering a single frame:

1. **Declare one real `VisualCarrierKind` per beat:** `RealFootage`, `RealProductCapture`, `Real21stUiComponent`, `CinemaHeroPlate`, `RealDataGraphic`, `IntentionalKineticType`, or `MixedMediaCutaway`.
2. **Prove real assets on disk:** Any `RealFootage` or `RealProductCapture` beat must point to a real confined file in `carrier_source_path` (Playwright/Spectacle capture, recorded camera clip, or verified brand asset). Never draw box mockups or placeholder frames.
3. **Write a one-sentence `design_brain_justification`:** Answer "What real object, product, or data is this shot a picture of?" with a concrete noun. "A vibe" or "proof of craft" fails immediately.
4. **Hard Zero-Ornament Ban:** Never ship synthetic sine waves (`df/dt`), unprompted floating 3D cards in empty grey rooms, particle fields, starfields, dotted graph-paper grids, purple/indigo glow gradients, neon glow borders, or placeholder diagrams.
5. **Follow the `$0`-First Carrier Priority Ladder:**
   1. Real camera or screen footage (`RealFootage`)
   2. Real product UI captures (`RealProductCapture`) or CaMeL-scanned `21st.dev` UI components (`Real21stUiComponent`)
   3. `$0` `agy` (Google AI Ultra) hero plates directed with `CameraOpticsSpec` and animated via restrained 2.5D parallax/Ken Burns (`CinemaHeroPlate`)
   4. Tier 0 zero-key open archives (`Wikimedia`, `Archive.org`, `NASA`, `Mixkit`, logged in `ATTRIBUTIONS.md` and `AssetRightsRecord`)
   5. Only when physical/human generative motion is essential: plan the shot offline for Google Flow (`Skills/video-google-flow/SKILL.md`) and import the clip that a person makes there or elsewhere. Clipnic's paid Veo call is switched off: Google shut its model down on 22 October 2026, so Clipnic refuses it and nothing is charged.

## One Visual World, Fewest Engines

Every film defines one shared visual world in `work/STYLE.md` (fonts, palette, wordmark, motion feel, what to avoid). Every shot agent receives `work/STYLE.md` whole. Use the fewest engines that serve the storyboard, and add another engine only when a shot's real carrier calls for it:

- **Hook / Human / Cinema Plate:** `TalkingHead` (`vh-polish`) or `$0` `agy` Nano Banana plate (or an imported clip made elsewhere) for physical grounding.
- **Real Product UI / Live Demo:** Real screen capture (`footage`) or `Remotion21st` (`Skills/remotion-21st-video/SKILL.md`) mounting real captures or vetted `21st.dev` components with real data.
- **Kinetic Titles & Transparent Alpha Overlays (`V2`):** `HuashuMotion` (`Skills/huashu-launch-film/SKILL.md`, `--transparent` / `--alpha` WebM or ProRes 4444) layered cleanly on top of real UI or cinema shots.
- **Editorial / Painterly Cutaways (`1.5s` to `4s`, only if they fit `work/STYLE.md`):** `HuashuArtMotion` (`Skills/huashu-art-motion-director/SKILL.md`).
- **Real Data / Editorial Cards:** `HuashuDesign` (`Skills/huashu-design/SKILL.md`) or `FFrames` (`Skills/fframes-studio/SKILL.md`, `svgr!`) rendering verified metrics.
- **Unified Soundscape (`SOUNDS` + `MUSIC` + `VOICE`):** `Earshot` (`Skills/earshot-sound-design/SKILL.md`, 922 CPU procedural SFX) spotted on visual contact frames, `MUSIC` ducked `-20` to `-24 dB` under `VOICE`, mastered to `-14.0 LUFS` stereo (`<= -1.5 dBTP`).

## Higgsfield-Grade Physical `CameraOpticsSpec` Grammar

Assign explicit optics fields to every `StoryboardShot` (discoverable via `clipnic director optics-presets --json`):

- **`camera_body`:** `ModernClean`, `Film35mm`, `AnamorphicCinema`, `Super16mm`, `HandheldDoc`, `StudioMacro`
- **`lens_mm`:** `16mm`, `24mm`, `35mm`, `50mm`, `85mm`, `100mmMacro`
- **`aperture`:** `F1_4Shallow`, `F2_8Balanced`, `F8_0Deep`
- **`camera_motion` (11 mechanical presets):** `LockedTripod`, `SlowDollyIn`, `PullOutReveal`, `CrashZoom`, `CraneUp`, `WhipPanLeft`, `WhipPanRight`, `OrbitalArc`, `HandheldMicro`, `FpvSweep`, `Snorricam`
- **`lighting_world`:** `NaturalWindow`, `TungstenStudio`, `HighContrastEditorial`, `OvercastSoft`, `GoldenHour`, `DarkGraphiteScreen`
- **`mixed_media_pass`:** `None`, `EditorialPaperCut`, `RisographInk`, `KineticTypeOverlay`, `FilmGrainHalation`, `SplitScreenComparison`

Never chain more than two aggressive camera moves consecutively without a stillness or comprehension hold (`LockedTripod` or `3-5s` proof hold).

## CLI and MCP 2.0 Execution Sequence (`WF-30`)

Run all Hybrid Director operations deterministically through `clipnic director` CLI or the stateless MCP 2.0 `studio_media_tool(tool="hybrid_director")` surface (keeping the 12-tool MCP surface untouched):

```bash
# 1. Inspect canonical Higgsfield-grade optics & camera motion presets
clipnic director optics-presets --json

# 2. Initialize a shot-by-shot hybrid storyboard inside the active project
clipnic director init --slug <project-slug> --title "<film-title>" --json

# 3. Validate work/storyboard.json against Design Brain anti-slop & carrier rules
clipnic director validate --slug <project-slug> --json

# 4. Compile deterministic per-shot engine briefs, optics directives, and render tasks
clipnic director plan-shots --slug <project-slug> --json

# 5. Render each shot in its assigned sandboxed engine (real UI, Huashu alpha, Art cutaway, plate, Earshot SFX)
#    Inspect each shot with studio_look_at_shot before advancing to the next scene.

# 6. Assemble rendered V1 clips, V2 alpha overlays, Earshot/score SOUNDS, and T1 captions into work/timeline.json
clipnic director assemble --slug <project-slug> --json

# 7. Render final deliverable (yuv420p, -14.0 LUFS, +faststart)
clipnic timeline render --slug <project-slug> --out work/renders/master.mp4 --json
```

### MCP 2.0 Equivalent (`studio_media_tool`)
- `studio_media_tool(tool="hybrid_director", action="optics_presets")`
- `studio_media_tool(tool="hybrid_director", action="init", project="<slug>", ...)`
- `studio_media_tool(tool="hybrid_director", action="validate", project="<slug>")`
- `studio_media_tool(tool="hybrid_director", action="plan_shots", project="<slug>")`
- `studio_media_tool(tool="hybrid_director", action="assemble", project="<slug>")`

## Security, Sandboxing, and Blind Review Gates

1. Run `scan_untrusted_source_tree` before bundling any fetched `21st.dev` component or external HTML/JS, and run Chromium/Node renders strictly inside `bwrap --unshare-net` or `podman --network=none --read-only`.
2. Respect every engine's licensing boundary (Remotion Company Licence disclosure `src-03`, Huashu non-MIT likeness and PolyForm Shield XHS sticker exclusions `src-18`/`src-28`/`src-30`, `music-v1` YouTube Content ID ban, `AssetRightsRecord` logging).
3. Inspect each assembled shot with `studio_look_at_shot` (`src-19`), then submit a 3x2 contact sheet PNG plus brief (zero builder rationale) to blind critic `Lens` (`CriticVerdict: ship` required) and pass `Scout` full-decode SHA-256 atomic promotion into `ready ones/`.

## Reference Notes
- [[wiki/craft/hybrid-directors-cut-and-optics|Hybrid Director and Optics]]
- [[Workflows/WF-30-hybrid-directors-cut.md|WF-30 Hybrid Director's Cut]]
- [[Design Craft/techniques/art-direction-and-visual-assets.md|Art Direction and Visual Assets]]
- [[Design Craft/SLOP-BANLIST.md|Slop Banlist]]
- [[wiki/governance/engine-selection-matrix|Engine Selection Matrix]]
- [[wiki/craft/visual-directing-and-shot-grammar|Visual Directing and Shot Grammar]]
- [[wiki/craft/earshot-agent-sound-design|Earshot Local Agent Sound Design]]
