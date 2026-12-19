# Changelog

## 0.1.1, orchestration, model picker and reliability fixes

- **Orchestrator by default and agent-to-agent protocol (`clipnic.a2a.v1`):** Atlas (`orchestrator`) now leads fresh chats and cross-area Studio requests while narrow single-specialist edits, explicit `@mentions`, and casual questions keep the one-turn direct path. Parallel Atlas and Nova rounds wait on a barrier until every helper finishes, return all structured results and dissent to the lead for synthesis, enforce configurable task timeouts (`CLIPNIC_TASK_TIMEOUT_SECS`), and retry failed helpers once with the exact error. Steer reaches active conversation runs. Cancel targets active runs and linked background workers. See the [agent protocol](docs/AGENT-PROTOCOL.md).
- **Council performance and reliability fixes.** Timeline lookups use a linear scan on long edits. Studio stops playback when you open Export or Libraries and lets you clear In/Out marks. Poster extraction skips process cleanup after a failed child has already exited and been reaped.
- **Codex model picker and binary discovery:** Prefer the `PATH` copy and highest numeric Codex CLI version over stale `~/.local/bin`, `~/.npm-global/bin`, and `~/.cargo/bin` leftovers. Show the active Codex path and version in the model menu and Settings, and surface an update-Codex hint when the CLI omits the newest bundled model (such as GPT-6.3 Astra).
- **CI and diagnostics reliability:** Explicitly unlock `failures.jsonl` directory locks on drop so fork-inherited descriptors cannot stall log rotation in parallel runs. Populate `model` and `session_id` on `studio.log` lifecycle events, deduplicate `agy` `run.session` writes, set `approval_policy="never"` on non-interactive Codex resume fallback, log safe static CLI/MCP operations and OS errnos in `failures.jsonl`, and surface redacted background job error reasons in notices.
- **Media, timeline, ledger and MCP fixes:** Refresh cached `timeline_id` on in-place journal reset so post-checkpoint edits survive crash recovery; fix `vh-polish` speech bounds, long-clip filmstrip sampling, untrimmed waveform tail peaks, bounded trim/QC execution, and 64 KiB `ffprobe` dimension probes; scope `artifacts` and `scene_cards` primary keys per project with safe SQLite migration; make `restore_conversation` transactional; allow symlinked `venv/bin/python3` for Laya; sync `clipnic project archive` with SQLite; fix Streamable HTTP `2025-11-25` post-initialize headers, MCP approval consumption ordering, standalone Unix IPC refresh, `vault://` citation reads, and `outputSchema` conflict fields.
- **Studio UI and backlog:** Block NLE shortcuts behind open Export and Archived modals, stop playback streams when navigating away from Review, fix clip trim drag scale oscillation, respect Marked Out points in playback, remove duplicate Chat in Split Studio, preserve the project header and Back to editing button on project Media, pin the Export footer with default cut/destination summary, wrap narrow AI Team and card controls, and group Dependabot updates monthly.
- **Editing and chat.** In/Out markers highlight the playback range. Each slider drag takes one undo step. Diff explains when there is nothing to compare, Annotate wraps on narrow screens, and chat highlights helper dissent and failures. A conversation Undo restores the full conversation.
- **Background work.** Task timeouts track idle time with a hard upper limit. Linux sets media priority per child process, and decoders shut down cleanly.

## 0.1.0, first Clipnic release

- Describe a video in plain words and work with AI agents on a shot plan.
- Cut pauses and retakes from the transcript, then fine-tune the edit on the timeline.
- Balance audio, add captions and check pacing before exporting with FFmpeg.
- Keep projects in local folders and recover timeline edits after a crash.
- Use the desktop app, the command line or an MCP client such as Claude Code or Codex.

Linux is the supported desktop platform. Windows and macOS support is experimental.
