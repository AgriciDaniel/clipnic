---
type: "note"
title: "Cross-Model Prompt Contract Standard"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["governance", "prompting", "deliverable"]
---

# Cross-Model Prompt Contract Standard

**Answer first:** Every Clipnic AI specialist contract and runtime prompt follows cross-model best practices verified across Claude, Gemini, and Codex (src-09, src-10, src-11, src-12).

- **Gemini 4 (src-10):** Put fixed vault context (`wiki/hot.md`, role contract, project metadata) FIRST in deterministic order to hit implicit prefix caching (95% discount past 4,096 tokens), and place the specific user task LAST. Never ask Gemini to print verbose step-by-step reasoning outlines.
- **Claude (src-09):** Explain the motivation behind rules, use numbered steps when sequence matters, and omit legacy `"CRITICAL: ALWAYS"` overtriggering emphasis.
- **Codex (src-11):** State concrete behavior, exact file paths, constraints, and exact verification commands.
- **MCP 2.0 (src-12):** Expose studio and vault tools over stateless `2026-07-28` JSON-RPC 2.0 with dual-stack legacy `initialize` compatibility.

## Related Notes
- [[AI Team/Agents/agent-index.md|AI Team (23 Specialists)]]
- [[wiki/governance/approvals-and-privacy|Approvals, Credentials, and Privacy Guardrails]]
- [[wiki/governance/nuwa-cognitive-distillation|Nuwa 6-Dimensional Cognitive Distillation]]
- [[wiki/governance/darwin-skill-evolution|Darwin Skill Behavioral Evolution]]
- [[Design Craft/PROMPTING.md|Design Craft Four-Gate Prompting]]
