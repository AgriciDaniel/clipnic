---
name: video-google-flow
description: Offline Google Flow shot planner, continuity sheets, Veo 3.1 and Omni prompt craft, credit budgets, and identity-bound supplied-clip review without browser automation or unsolicited spend.
category: generation
engine: hybrid
---

# Offline Google Flow Shot Planner (`video-google-flow`)

Local-first pre-production, prompt craft, and supplied-clip review for Google Flow / Veo 3.1 video shots, following `google-flow-brain` conventions.

## Strict Trust and Automation Boundary

- **Offline planning and review only:** This skill NEVER automates Google Flow in a browser, NEVER bypasses login/anti-bot/reCAPTCHA gates, and NEVER submits paid or credit-consuming generations on the user's behalf.
- **Zero standing authority:** Any generation, account access, credit spend, or upload is performed manually by Daniel (or after explicit human approval in a sanctioned workflow).

## Local Deliverables Produced

1. **Shot Packet (`briefs/flow-shot-packet.md`):** Ordered shot table with shot ID, duration, aspect ratio, camera framing/motion, lighting/palette tokens, sound/dialogue cues, reference-image slot mapping, and estimated credit cost.
2. **Continuity Sheet:** Consistent subject wardrobe, props, lens look, color temperature, and background invariants across multi-shot sequences so Veo 3.1 / Omni outputs cut smoothly into talking-head or FFrames timelines.
3. **Prompt Craft (Veo 3.1 / Omni):** Concise, visual, camera-first shot descriptions separating subject action, camera movement, lighting, and audio environment with zero em or en dashes and zero unsupported claims.
4. **Supplied-Clip Review:** When Daniel supplies rendered clips in `inputs/`, inspect frames via `vh-codefilm` contact sheets (`clipnic style-teardown` or `vh-polish` checks), verify resolution/fps/audio via `clipnic media probe`, log findings and continuity breaks, and promote verified keepers atomically through `clipnic media promote-trim` before compositing in `vh-edl`.
