---
type: "note"
title: "Approvals, Credentials, and Privacy Guardrails"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["governance", "security", "privacy"]
---

# Approvals, Credentials, and Privacy Guardrails

**Answer first:** Clipnic enforces zero standing authority: no agent may spend money, upload media, publish publicly, push git remotes, or delete originals without a single-use `vh-ledger` approval token and an explicit rollback plan.

- Never store API keys, tokens, or credentials in vault notes, prompts, transcripts, or render sandboxes.
- Run FFrames and Remotion sandboxes with `env_clear()` stripped environments (`vh-codefilm::sandbox::sanitized_command`).
- Operate read-only on reference vaults and require rollback notes before mutating production contracts.
- Redact private browser bookmarks, credentials, and personal info from screen recordings before export.

## Related Notes
- [[wiki/governance/licensing-matrix|Video Engine Licensing and Security Matrix]]
- [[wiki/governance/video-repo-catalog|Unified Video Production Repo Catalog]]
- [[wiki/craft/zero-key-open-archive-sourcing|Zero-Key Open Archive Sourcing]]
- [[wiki/governance/laya-calibrated-decisions|Laya Calibrated System-1 Decisions]]
- [[shipping-rules|Shipping Rules]]
