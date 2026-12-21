---
type: "meta"
title: "Studio Brain Conventions"
created: "2026-12-14"
updated: "2026-12-20"
status: "active"
tags: ["meta", "conventions"]
---

# Studio Brain Conventions

- Every wiki note carries YAML frontmatter (`type`, `title`, `created`, `updated`, `status`, `confidence`, `tags`).
- Confidence tags follow `references/CONFIDENCE_TAGS.md`: `evidence-based`, `practitioner`, `contested`, `folklore`.
- Preserve `.raw/` strictly as immutable source material; never edit captured source files in place.
- Never store credentials in the vault, stay read-only on reference sources, and require an explicit rollback note before mutations.
- Cite primary source IDs (`src-01`..`src-32`) from `references/source-ledger.json`.

## Related Notes
- [[wiki/index|Master Index]]
- [[wiki/meta/Start Here|Start Here]]
- [[wiki/governance/approvals-and-privacy|Approvals, Credentials, and Privacy Guardrails]]
- [[wiki/sources/research-pack-2026-12-14|Research Pack 2026-12-14]]
- [[shipping-rules|Shipping Rules]]
