---
name: "brainstein-vault-ops"
category: "knowledge"
engine: "all"
status: "active"
updated: "2026-12-14"
description: "Maintain, lint, evaluate, audit, and query Clipnic's Brainstein v3 SSS+ knowledge vault and MCP 2.0 server."
---

# brainstein-vault-ops

Maintain, lint, evaluate, audit, and query Clipnic's Brainstein v3 SSS+ knowledge vault and MCP 2.0 server.

## Commands

- Validate vault structure & links: `brainstein validate studio-vault --run-tests --strict-vault --json`
- Run offline declarative evals (<5s): `brainstein eval studio-vault --json`
- Run 51-item SSS+ maturity audit: `brainstein audit-brain studio-vault --require market-ready --json`
- Query read-only MCP 2.0 knowledge server: `python3 studio-vault/scripts/brain_mcp_server.py --transport stdio`

Never store secrets in vault notes or mark a brain market-ready unless `audit-brain` passes.
