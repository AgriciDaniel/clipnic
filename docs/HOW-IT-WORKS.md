# How Clipnic works

This guide follows one real edit from transcript pause removal to Final Check and export, then shows how the workspace crates fit together and lists the December 2026 audit timings.

## What happens when you cut a pause

Imagine you say "Here's the result," wait for a page to load, then say "Look at the chart." You want to keep both sentences and lose the wait.

![Studio timeline with decoded video filmstrips, audio waveform peaks, caption lane and word-level transcript panel](assets/studio.png)

### Find the silence

Local Parakeet gives each word a start and end time. Studio uses the space between the end of "result" and the start of "Look" to show a pause. Click that gap to hear where the cut will land.

### Make the cut

"Cut the pause" is the goal. In Studio, select the gap and choose **Cut**. The timeline keeps natural breath padding around the words so the ends of syllables come through cleanly.

```mermaid
sequenceDiagram
    actor You
    participant Studio
    participant Transcript
    participant Timeline
    participant Check as Final Check
    You->>Studio: Cut the pause between these words
    Studio->>Transcript: Find the selected gap
    Transcript-->>Studio: Start and end times
    Studio->>Timeline: Remove the silence
    Timeline-->>Studio: Show the shorter cut
    Studio-->>You: Preview the join
    You->>Studio: Run Final Check
    Studio->>Check: Review this version
    Check-->>You: Show feedback
```

A cut changes which parts of the recording play without touching your source file. Listen from a few words before the join. If the speaker sounds rushed, use **Undo**. Studio records timeline edits in a journal so it can recover changes after a crash or interruption.

## Bring in the AI team

![Multi-agent conversation where Nova plans shots, Vega trims pauses on the timeline and Echo masters audio and captions](assets/agent-conversation.png)

Atlas (orchestrator) leads new chats by default. Ask for a pause cut and Vega can handle it directly. Ask for a cut and captions together and Atlas brings the specialists together and reviews their work. Nova can also coordinate a team. The [agent protocol](AGENT-PROTOCOL.md) explains handoffs, steering and cancellation.

The [studio vault](../studio-vault/) is a plain folder on your computer. Its 23 AI specialists, 45 skills, 29 workflows and 43 linked wiki notes live as Markdown files alongside your projects.

You can work directly in the desktop app, run `clipnic` from a terminal, or connect Claude Code or Codex [over MCP 2.0](../README.md#connect-claude-code-or-codex-via-mcp). A connected assistant may call an online model provider, so review its settings before giving it access to private projects.

## Check and export

Open **Final Check** when you are happy with the timing. Run the review and inspect each shot-level finding, then apply fixes individually or with **Fix all**.

![Final Check sheet showing two shot-level findings with Fix and Fix all controls](assets/final-check.png)

Choose an export preset (YouTube 1080p, YouTube 4K, or 9:16 Shorts and Reels) and toggle burned-in captions if needed. FFmpeg renders the timeline into a new file without overwriting existing exports.

![Export modal with YouTube 1080p, YouTube 4K, Shorts and Reels presets and captions enabled](assets/export.png)

## How the parts fit

```mermaid
flowchart TB
    D[Desktop app] --> P[Project]
    C[clipnic command line] --> P
    A[Claude Code or Codex] --> M[MCP 2.0 server] --> P
    P --- V[Vault of skills and workflows]
    P --> F[FFmpeg for video]
    P --> T[Parakeet for words]
```

| Folder | What is inside |
|---|---|
| [`vh-app`](../crates/vh-app/) | Native Rust + GPUI desktop editor |
| [`vh-cli`](../crates/vh-cli/) | The `clipnic` command-line interface |
| [`clipnic-mcp`](../crates/vh-mcp/) | MCP 2.0 server for Claude Code, Codex and other clients |
| [`studio-vault`](../studio-vault/) | Projects, 23 AI specialists, 45 skills and 29 workflows |
| [`docs`](.) | Guides, settings reference and media assets |

## Speed and reliability

In the December 2026 audit, Studio showed a 300-clip project in about 15 milliseconds, down from 292. It also started fewer simultaneous media jobs, added crash-recovery journaling for timeline edits and protected existing exports from being overwritten even on filesystems without hard links.

These are the audit's medians from ten runs on the same Linux machine with a release build. Your times will vary. The last row compares build sizes.

| Task | Before | After |
|---|---|---|
| Show Studio with 30 clips | 263 ms | 5.3 ms |
| Show Studio with 300 clips | 292 ms | 14.9 ms |
| Scroll through 300 clips | 26.6 ms, drew 300 clips | 4.4 ms, drew 176 |
| Zoom with 300 clips | 24.6 ms | 4.0 ms |
| Simultaneous media jobs when opening 30 clips | 31 | 2 |
| Check each shot's first frame | 239 ms, 2 FFmpeg calls | 137 ms, 1 call |
| Inspect the finished video | 235 ms, 3 calls | 79 ms, 1 call |
| Inspect 20 files with `clipnic` | 2609 ms, 20 calls | 615 ms, 1 call with repeated `--input` |
| Production test including checks | 5211 ms | 4803 ms |
| Save 300 clips with 50 undo steps | 36 ms | 21 ms, in the background |
| App, `clipnic` and `clipnic-mcp` sizes | Release build 85.2, 20.7 and 14.5 MB | Dist build 63.9, 17.1 and 12.1 MB |
