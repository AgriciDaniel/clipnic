---
title: "Clipnic Studio Research Pack (2026-12-14)"
type: "source-pack"
status: "active"
retrieved: "2026-12-14"
refresh_due: "2027-01-13"
confidence: "evidence-based"
tags: ["research-pack", "video-engines", "fframes", "remotion", "21st-dev", "audio", "prompting", "mcp-2"]
---

# Clipnic Studio Research Pack (2026-12-14)

Consolidated primary-source pack backing the Clipnic multi-engine studio, AI Team contracts, visual anti-slop QC, and MCP 2.0 server. The core twelve foundation sources below trace to `.raw/sources/src-01.md` through `.raw/sources/src-12.md`, while the full `references/source-ledger.json` and `.raw/.manifest.json` now track all 31 sources (`src-01`..`src-31`, including Huashu Best One, Earshot, Rea-Video, Laya, Google Flow, and Design Craft; retrieved `2026-12-14`, next refresh due `2027-01-13`).

## Verified Source Index

| Source ID | Title | Type | Retrieved | URL |
| --- | --- | --- | --- | --- |
| `src-01` | Remotion Fundamentals and Frame Model | official | 2026-12-14 | https://www.remotion.dev/docs/the-fundamentals |
| `src-02` | Remotion AI Prompts and Agent Skills | official | 2026-12-14 | https://www.remotion.dev/docs/ai/skills |
| `src-03` | Remotion Source-Available Company Licence | official | 2026-12-14 | https://www.remotion.dev/license |
| `src-04` | FFrames Rust Programmatic Video Repository | official | 2026-12-14 | https://github.com/dmtrKovalenko/fframes |
| `src-05` | 21st.dev Community Video and Component Registry | official | 2026-12-14 | https://21st.dev/community/video |
| `src-06` | FFmpeg Documentation and Filtergraph Reference | official | 2026-12-14 | https://ffmpeg.org/ffmpeg-filters.html |
| `src-07` | EBU R 128 Loudness Normalisation Specification | standards | 2026-12-14 | https://tech.ebu.ch/publications/r128 |
| `src-08` | W3C WCAG 2.2 Accessibility Guidelines | standards | 2026-12-14 | https://www.w3.org/TR/WCAG22/ |
| `src-09` | Anthropic Claude Prompting Best Practices | official | 2026-12-14 | https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices.md |
| `src-10` | Google Gemini Prompt Design and Long Context Caching | official | 2026-12-14 | https://aistudio.google.com/docs/long-context.md |
| `src-11` | OpenAI Codex and Responses Prompt Engineering Guide | official | 2026-12-14 | https://developers.openai.com/api/docs/guides/prompt-engineering.md |
| `src-12` | Model Context Protocol 2026-07-28 Specification | standards | 2026-12-14 | https://modelcontextprotocol.io/specification |

## Key Findings Applied to Studio Production

1. **Multi-engine video routing (`src-01`, `src-03`, `src-04`, `src-05`):**
   - Use **FFrames (Rust, MIT)** (`src-04`) for high-speed kinetic typography, vector/SVG scenes, shaders, and beat-synced motion with Skia Vulkan GPU or portable `tiny-skia` CPU rendering plus agent-readable contact sheets.
   - Use **Remotion v4 + 21st.dev/community/video** (`src-01`, `src-02`, `src-05`) for SaaS product demos and React/Tailwind UI mockups, enforcing search-first component discovery, CaMeL static scanning on untrusted fetched TSX, and Remotion Company licence disclosure (`src-03`).
   - Use **Talking-Head `/video-polish` + FFmpeg** (`src-06`, `src-07`) for recorded speech, targeting `-14.0 LUFS` integrated stereo loudness with true-peak headroom, silence trim, and one-at-a-time local NVIDIA Maxine NIMs.
2. **Accessibility and anti-slop visual QC (`src-08`):**
   - Enforce WCAG 2.2 AA (`>= 4.5:1` contrast), clear safe zones, reduced-motion awareness, and blind contact-sheet review via `Lens (Visual Design Critic)` before `HumanAccepted`.
3. **Cross-model AI Team prompting and MCP 2.0 (`src-09`, `src-10`, `src-11`, `src-12`):**
   - Place stable vault and project context first for Gemini 4 implicit prefix caching (`src-10`), explain constraint rationales calmly without shouty emphasis (`src-09`), supply exact paths and verification commands for coding steps (`src-11`), and expose stateless MCP 2.0 (`2026-07-28`) tooling with dual-stack legacy `initialize` support (`src-12`).

## Related Notes
- [[wiki/governance/video-repo-catalog|Unified Video Production Repo Catalog]]
- [[wiki/governance/engine-selection-matrix|Video Engine Selection Matrix]]
- [[wiki/governance/licensing-matrix|Video Engine Licensing and Security Matrix]]
- [[wiki/governance/prompt-contracts|Cross-Model Prompt Contract Standard]]
- [[wiki/deliverables/Health Scorecard|Health Scorecard]]
- [[Workflows/WF-013-research-refresh.md|WF-013 Research Refresh]]
