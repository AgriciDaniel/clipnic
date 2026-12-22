# Clipnic Backlog: Deferred v0.2.2 Medium/Low Items and v0.3.0 Features

Captured from the 2026-12-21 live dogfooding run, independent Claude audit on `clipnic-v021-youtube`, and Round 2 cross-model hardening review (`review-r2.md`).
The `fix/0.2.2-hardening` branch implements only the five Critical and High fixes (**P1 through P5**); every item below (`B1` through `B26`) is intentionally deferred and untouched on that branch.

## Deferred v0.2.2 Items (Medium and Low)

| ID | Severity | Item | Target Module / Surface |
|---|---|---|---|
| **B1** | Medium | Add missing station cards `Stations/hybrid.md`, `Stations/fframes.md`, and `Stations/huashu-design.md`, plus a test asserting every `VideoEngineKind::ALL` resolves to an existing card. | `crates/vh-produce/src/lib.rs` (`station_names_for_shot`), `studio-vault/Stations/` |
| **B2** | Medium | Append per-attempt `steps.jsonl` inside each shot directory instead of overwriting one 160-char `last_step`, and rotate `work/produce.log` by production ID instead of truncating with `File::create`. | `crates/vh-produce/src/lib.rs`, `crates/vh-cli/src/commands_produce.rs` (`start_detached`) |
| **B3** | Medium | Unify CLI `clipnic doctor` with GUI `crates/vh-app/src/doctor.rs`: add `huashu-motion`, `huashu-art`, `huashu-design`, `earshot`, Node, and Chrome checks, and compute top-level `ok` across required pillars rather than FFmpeg alone. | `crates/vh-cli/src/commands_studio.rs` (`handle_doctor`) |
| **B4** | Medium / Low | Keep Earshot `HOME` isolated while pointing its model cache to a persistent Clipnic-owned directory so `earshot[listen]` models remain visible; document exact install command and target venv in doctor notes. | `crates/vh-media/src/earshot.rs` |
| **B5** | Medium | Add `clipnic_version`, `vault_root`, and executable path to MCP `studio_status` output, and flag stale `clipnic-mcp` processes from other builds in `clipnic doctor`. | `crates/vh-mcp/src/mcp2/tools.rs` (`studio_status`) |
| **B6** | Medium | Capture Claude cache read tokens, cache write tokens, thinking tokens, and `total_cost_usd` in `extract_usage` and sum them in `production.json` and the ledger. | `crates/vh-runtime/src/engine.rs` (`extract_usage`) |
| **B7** | Medium | Replace duration-only LPT shot sorting in `vh-produce` with engine-weighted LPT (`sculta` > `huashu-motion` > `footage`, later seeded by historical median wall times; estimated ~11% shots-phase speedup). | `crates/vh-produce/src/lib.rs` (`plan_jobs`) |
| **B8** | Medium | Unify `clipnic edl export-otio` and `export-fcpxml` on `work/timeline.json` (currently both emit `clip_count: 0` while `export-mlt` emits all clips) and resolve relative `--out` paths project-relative instead of process CWD. | `crates/vh-cli/src/commands_timeline.rs` (`handle_edl`) |
| **B9** | Low | Pass prompts to `agy` via stdin or temp file instead of `-p=<prompt>` argv (avoids Linux 128 KiB per-argument limit risk and `ps` exposure). | `crates/vh-runtime/src/engine.rs` (`build_agy_cmd`) |
| **B10** | Low | Report `key_source` (`env`, `settings`, `with-key`, `none`) in `clipnic doctor` instead of ambiguous boolean `gemini_api_key_present`. | `crates/vh-codefilm/src/flow.rs` |
| **B11** | Low | Return `ok: true` with `state: "none"` on `clipnic produce status` when no production has run yet so status polling does not record failures. | `crates/vh-cli/src/commands_produce.rs` (`ProduceAction::Status`) |

## Deferred v0.3.0 Features

| ID | Priority | Feature | Target Module / Surface |
|---|---|---|---|
| **B12** | High | Expose `produce` (`start`, `status`, `cancel`, `fix`) via `clipnic-mcp` backed by the existing durable `mcp_tasks` table. | `crates/vh-mcp/src/mcp2/tools.rs` |
| **B13** | High | Add native approval-gated `clipnic audio tts` (`gemini-3.8-flash-tts` Interactions API with `speech_metadata` style annotations) and `clipnic audio music` (`lyria-4` with artist-name pre-linting), logging every attempt (success, blocked, error) to the SQLite spend ledger and wiring output into `huashu-motion beats`. | `crates/vh-cli/src/commands_media.rs` (`AudioAction`), `crates/vh-ledger` |
| **B14** | Medium | Detect the Herdr desktop app (`HC_TERMINAL_SOCKET` / `hc`) separately from the legacy `herdr` CLI in `vh-herdr` and `clipnic doctor`, and add an `hc` worker driver. | `crates/vh-herdr/src/lib.rs` |
| **B15** | Medium | Record CLI `produce` unit runs, assembled master outputs (with SHA-256), and `sculta render-video` jobs into SQLite `render_jobs` and `artifacts` tables. | `crates/vh-produce/src/lib.rs`, `crates/vh-ledger` |
| **B16** | Low | Add `--verifier-engine` and `--verifier-model` CLI flags to `clipnic produce run` (persisting both in `work/production.json`). | `crates/vh-produce/src/lib.rs` (`verifier_request`), `crates/vh-cli/src/commands_produce.rs` |
| **B17** | Low | Classify provider rate-limit / quota errors on failed units and apply bounded backoff before consuming retry attempts. | `crates/vh-produce/src/lib.rs` (`run_units`) |

## Residual Items from Hardening Review R2 (Medium and Low)

Captured from `review-r2.md` (Claude Fable 5.2, lane `t1mh`, Verdict: `PASS`, 0 Critical / 0 High) so none of the post-R2 residuals are lost.

| ID | Severity | Item | Target Module / Surface |
|---|---|---|---|
| **B18** (`M2`) | Low | `agy 1.6.1` enforces Clipnic's `--settings` `permissions.deny` rules (`mcp(*)`, `mcp(*/*)`) under `--mode auto` (verified live on 2026-12-22: `grido/grido_status` blocked with `Permission denied for mcp(grido/grido_status). Matches user-configured deny rule.`), but `agy 1.6.1` still lacks a CLI flag like Claude's `--strict-mcp-config` or Codex's `--ignore-user-config` to skip loading `~/.gemini/config/mcp_config.json` at startup; wire such a flag once `agy` exposes one. | `crates/vh-runtime/src/engine.rs` (`build_agy_cmd`) |
| **B19** (`N1`) | Low | On the one-shot path, when an engine exits `0` without a final answer event (Claude/Agy missing `result`, or Codex empty or >512 KiB final `agent_message`), `response_snapshot` falls back to earlier draft text; require a final answer event on one-shot runs, mirror Claude/Agy empty and oversized handling for Codex, and add regression tests. | `crates/vh-runtime/src/engine.rs` (`spawn_stream`, `response_snapshot`, `is_truncated_result_prefix`) |
| **B20** (`N2`) | Low | `is_truncated_result_prefix` matches `"type":"result"` anywhere in the first 256 bytes, so an oversized `tool_use` line carrying that snippet near the start can misfire as an oversized final result; verify the top-level JSON object starts with `type`/`event` = `"result"` and add a regression test. | `crates/vh-runtime/src/engine.rs` (`is_truncated_result_prefix`) |
| **B21** (`N3`) | Low | `verify_full_decode` checks only FFmpeg exit status without `-xerror` or `-v error` stderr checks, so mid-file corrupted MP4s or a PNG renamed to `.mp4` can pass `qc visual` and `verify`; fail on decoder errors, add a bounded/cancelable decode check in `qc visual`, and unify symlink skip lists between `qc visual` and `vh-score` (including macOS `/var`). | `crates/vh-media/src/lib.rs` (`verify_full_decode`), `crates/vh-cli/src/commands_media.rs` (`has_decodable_video_stream`), `crates/vh-score/src/lib.rs` |
| **B22** (`N4`) | Low | `redact_auth_schemes` handles `Bearer` and `Basic` only, so `Authorization: Token ...` or `Authorization: Key ...` (fal) redacts the scheme name and keeps the credential, and `key=...`, `glpat-...`, PEM private key blocks, and prose secret assignments pass through; redact the full value after `Authorization:` and cover `glpat-` and PEM headers. | `crates/vh-core/src/failure.rs` (`redact_auth_schemes`, `sanitize_failure_message`) |
| **B23** (`L3`) | Low | `parse_ndjson_line` drops any invalid `{`-prefixed line for all engines (plain-text pretty-printed JSON would lose its opening `{`; safe for current stream-json engines, revisit if a plain-text engine is added). | `crates/vh-runtime/src/engine.rs` (`parse_ndjson_line`) |
| **B24** (`L6`) | Low | Anti-slideshow gate errors and its 60 s timeout in `run_final_check` are swallowed with `.ok()` with no warning note or cancel callback; record a non-fatal warning note in production telemetry and wire cancellation. | `crates/vh-produce/src/lib.rs` (`run_final_check`) |
| **B25** (`L7`) | Low | Bare filenames with unlisted extensions and loose words from spaced paths survive path scrubbing in `failures.jsonl`, and raw blocked summaries remain unredacted in project-local `production.json`, `work/check.json`, `response*.txt`, and stderr. | `crates/vh-core/src/failure.rs` (`scrub_paths`), `crates/vh-produce/src/lib.rs` |
| **B26** | Low | Flaky test and possible real cleanup race after owner `SIGKILL`: `proc::tests::no_worker_cgroup_dirs_left_after_normal_exit_error_and_sigkill` failed once under parallel load (two concurrent `agy` runs) leaving an empty `vh-w` cgroup directory uncleaned; pre-existing on `main` (`proc.rs` unchanged on `0.2.2`, passed 2/2 follow-up full runs). | `crates/vh-core/src/proc.rs` (`no_worker_cgroup_dirs_left_after_normal_exit_error_and_sigkill`) |
