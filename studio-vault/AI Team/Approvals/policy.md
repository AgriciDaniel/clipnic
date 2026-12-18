---
type: "policy"
title: "Zero-Standing-Authority Approval Policy"
updated: "2026-12-14"
status: "active"
---

# Zero-Standing-Authority Approval Policy

`vh-ledger` enforces deterministic single-use approvals in SQLite WAL (`approvals` table).
Every `spend`, `cloud-upload`, `publish`, `external-message`, `destructive-delete`, or `git-push` action requires:
1. A fresh `action_hash` bound to the exact target, cost ceiling, blast radius, and rollback plan.
2. Explicit human `Approved` decision before `authorize_and_consume` emits a one-time `ConsumedApprovalToken`.
3. Replay of any consumed or expired token is unconditionally refused.
