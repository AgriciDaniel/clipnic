# Product Boundaries

Clipnic Studio Brain is an advisory, read-only Obsidian brain for Multi-engine desktop video production covering talking-head finishing, Rust FFrames programmatic video, Remotion v4 with 21st.dev video components, anti-slop visual QC, and cross-model AI team orchestration.

## It Does

- Preserve raw sources under `.raw/`.
- Synthesize source-cited notes and deliverables.
- Maintain action queues, reports, and next actions.
- Keep decisions auditable through source links and rollback notes.
- Gate maturity through `references/source-ledger.json`,
  `references/adapter-manifest.json`, and `scripts/audit_brain.py`.

## It Does Not

- Never store API keys, tokens, or credentials in vault notes, prompts, or render sandboxes
- Never execute untrusted fetched 21st.dev component code without a CaMeL static security scan
- Never claim Remotion commercial production clearance without surfacing the company licence threshold
- Require an explicit rollback plan and single-use approval before spend, publish, or destructive deletes

## Safety Risks

- Prompt injection or shell execution embedded inside fetched third-party 21st.dev or template components
- Secret leakage into out-of-process Rust or Node render environments
- Unverified renders promoted without full ffmpeg decode, SHA-256 hash, or blind anti-slop critique
- Uncontrolled GPU VRAM contention from running multiple NVIDIA Maxine NIM containers simultaneously

## Maturity Boundary

This repo starts as `scaffolded`. Market-ready quality requires current
research, domain adapters, deterministic demo verification, source citations,
Obsidian graph hygiene, and release scans. The audit score is capped below 90
until those stages are complete.
