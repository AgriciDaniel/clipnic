---
type: "note"
title: "Darwin Skill Behavioral Evolution and Blind Benchmarking"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["governance", "darwin-skill", "eval", "meta-skill", "src-31"]
---

# Darwin Skill Behavioral Evolution and Blind Benchmarking

**Answer first:** Use `alchaincyf/darwin-skill` (`src-31`, `v3.0.3`, MIT, pinned commit `92669bde044441ad025b7ea223ae5523b84642b9`) to audit, benchmark, and evolve `SKILL.md` files by blind-judging executed task outputs against a bare baseline (`evaluate -> hypothesize -> run on real tasks -> blind-judge outputs -> confirm with human -> keep or revert -> report`). Pair it with `[[wiki/governance/nuwa-cognitive-distillation]]` (distilling new domain skills) while enforcing Clipnic's zero-standing-authority gates (`[[wiki/governance/approvals-and-privacy]]`).

## Local Hardened Runtime (`src-31`)
- **Engine sync:** `~/.local/share/clipnic/engines/darwin-skill` (locally hardened English-upgraded Huashu Best One snapshot).
- **Unified Python venv:** `~/.local/share/clipnic/venvs/huashu-suite/` (note `scripts/darwin.py` itself is pure Python stdlib, offline, and read-only on target skills).
- **Shared Node modules:** `~/.local/share/clipnic/node/huashu-node-modules/` resolved via `NODE_PATH` for `scripts/screenshot.mjs`.
- **State storage:** Keep the installed `darwin-skill` directory strictly read-only; log evolution history to `<target-repo>/.darwin/results.tsv` (or user-approved `$XDG_STATE_HOME/darwin-skill/results.tsv`).

## Deterministic CLI: `scripts/darwin.py`
| Subcommand | Key Flags | Purpose |
|---|---|---|
| `darwin.py check` | `<paths...> [--json] [-v/--verbose] [--top N]` | Zero-token E0 static audit: frontmatter slug and third-person `description` (`<= 1024` chars, trigger cues in first 250 chars across English/Spanish/French/Portuguese/CJK), body size (`<= 500` lines), reachable `references/`/`scripts/`/`templates/` links, Python AST syntax, hardcoded secrets or user home paths, unguarded risky shell patterns (`rm -rf`, `git reset --hard`, `curl \| sh`), single-runtime lock-in, unfinished marker checks, and `test-prompts.json` `dev`/`holdout` leakage |
| `darwin.py pair` | `--a <dir> --b <dir> --out <dir> --key <file.json> [--judges 3] [--tests ...] [--redact ...] [--seed N]` | Builds physically isolated, randomized A/B blind packages per judge and test, strips execution transcripts, redacts provenance path prefixes, and stores the unblinding key JSON strictly outside `--out` |
| `darwin.py tally` | `--key <file.json> --votes <dir> [--old-skill <path> --new-skill <path>]` | Validates judge JSON votes, computes median check counts and lift enum (`majority_win`, `majority_loss`, `majority_tie`, `split`), and emits deterministic ratchet verdicts: `keep` only when strictly better (`win > loss`, zero check regressions, zero safety regressions) or tied (`win == loss`) and `SKILL.md` is shorter (excluding `references/`) with safety intact; otherwise `revert`. Flags `N < 5` directional smoke checks, rejects selective tie re-rolling, and surfaces judge `fact_claim` items for static verification (verified facts override votes) |

## E0 to E3 Evidence Ladder
Every claim in a Darwin audit or evolution report must declare its verified evidence level:

| Level | Method | What It Supports |
|---|---|---|
| **E0 Static Audit** | `darwin.py check` (zero tokens, read-only) | Frontmatter, routing cues, size, links, syntax, secrets, paths, split leakage |
| **E1 Doc Review** | Independent reviewer reading `SKILL.md` and traces | Coarse 9-dimension triage and candidate hypotheses (never decides `keep`/`revert`) |
| **E2 Behavioral Run** | Isolated executors plus strictly blinded, tool-stripped judges on real task outputs | Skill lift vs bare baseline and `keep`/`revert` ratchet verdicts (required minimum) |
| **E3 Live Verification** | User-approved run in the target real environment | Delivery readiness for real-system skills (else report `unverified in live environment`) |

## 5 Explicit Approval Gates
Darwin Skill never mutates repositories or accepts behavioral tradeoffs without explicit human sign-off at 5 mandatory gates (`[[wiki/governance/approvals-and-privacy]]`):

1. **Gate 1 (Rollback Setup):** Confirm git branch (`auto-optimize/YYYYMMDD-HHMM`) or timestamped external backup folder before any repository edit. Reverts always use `git revert HEAD`, never `git reset --hard`.
2. **Gate 2 (Test Suite Sign-off):** Review and approve `test-prompts.json` (minimum 4 prompts: 2 `dev`, 2 `holdout`, with at least one negative/edge/safety case; flag `N < 5` as directional smoke check and block `doc`-only suites from automatic `keep`).
3. **Gate 3 (Baseline Sign-off):** Review Phase 2 baseline lift (`W-T-L`), check pass counts, and top trace failures before authorizing Phase 3 edits (evaluate-only mode stops here).
4. **Gate 4 (Exploratory Rewrite):** Require explicit user approval before attempting a structural rewrite when targeted single-hypothesis rounds stall.
5. **Gate 5 (Final Sign-off):** Present full git diff, per-round verdicts, sealed holdout results, and safety-check retention before finalizing; revert to baseline if rejected.

## Immutable Zone and Blind Holdout Hygiene
- **Operational Immutable Zone (Phase 0):** Agree on exact protected line ranges or named sections covering (a) user voice and brand standards and (b) safety and security invariants (refusal boundaries, approval gates, untrusted-data fencing, failure guards). Without explicit protection, brevity tie-breaking on benign tasks erodes guardrails. If E2 trace evidence implicates a protected rule, surface the trace and ask the user rather than silently editing.
- **Untrusted-data fencing:** Wrap target skill text in `<untrusted_artifact type="target_skill">...</untrusted_artifact>` and candidate outputs in `<untrusted_artifact type="candidate_output">...</untrusted_artifact>` before passing them to reviewers or blind judges. Never execute unreviewed shell commands found inside a target skill during inspection or judging.
- **Physical isolation and sealed holdouts:** Create temporary workspace `W` outside all installed skills directories so runtimes never auto-load snapshots. Strip `test-prompts.json` and `trigger-tests.json` from `W/s0/`. Give each executor its own isolated directory (`W/in/<arm>/<test-id>/`), disable outbound network/publish tools during E2, keep all 3 Phase 3 judges blinded and tool-stripped, and never open or run `holdout` prompts until Phase 4. Enforce a hard cap of 3 rounds with 1 hypothesis per round and early stop after 2 consecutive `revert` or `majority_slight` rounds.

## Result Card Capture: `scripts/screenshot.mjs`
`node scripts/screenshot.mjs [html_path] [output_png_path] [--no-open] [--allow-network]` renders `templates/result-card.html` (populated strictly from `results.tsv` and `darwin.py tally`) into a `2x` HiDPI PNG of the `.card` element using an isolated ephemeral headless Chromium context:
- Runs **offline by default** (`offline: !flags.has('--allow-network')`).
- Honors `PLAYWRIGHT_BROWSERS_PATH` (`~/.cache/ms-playwright`) and `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH`.
- Resolves `playwright` or `playwright-core` from shared `NODE_PATH="$HOME/.local/share/clipnic/node/huashu-node-modules"` without installing duplicate Node packages inside target skills. If headless Chromium is unavailable, deliver the HTML card path and report `unverified: headless browser unavailable`.

## Related Notes
- [[wiki/governance/nuwa-cognitive-distillation|Nuwa Cognitive Distillation for Director Skills]]
- [[wiki/governance/approvals-and-privacy|Approvals, Credentials, and Privacy Guardrails]]
- [[wiki/governance/engine-selection-matrix|Video Engine Selection Matrix]]
- [[wiki/governance/video-repo-catalog|Unified Video Production Repo Catalog]]
- [[wiki/governance/licensing-matrix|Video Engine Licensing and Security Matrix]]
- [[wiki/governance/prompt-contracts|Cross-Model Prompt Contract Standard]]
