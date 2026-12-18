# Clipnic

![Clipnic home screen: describe the video you want or drop a recording](docs/assets/clipnic-cover.png)

An AI video editor you direct in plain words. Tell an AI team of agents what video you want, edit video by transcript, add captions, run Final Check and export with FFmpeg, or connect Claude Code and Codex over MCP.

[![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-blue)](LICENSE)
![Platforms: Linux, macOS, Windows](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS*%20%7C%20Windows*-376e54)
![Built with Rust 1.99.1](https://img.shields.io/badge/Rust-1.99.1-b7410e)
[![MCP 2.0 server included](https://img.shields.io/badge/MCP_2.0-Claude_Code_%26_Codex-6554a4)](#connect-claude-code-or-codex-via-mcp)

<!-- DEMO VIDEO: Daniel adds the finished demo here -->

Open the app, say what you want to make, and your AI team gets to work. Specialists draft the shot plan, cut silences and retakes from the transcript, master your audio, sync captions, flag rough spots in Final Check and hand you an export-ready cut on a native Rust timeline.

## Why Clipnic

- **Direct in plain words, refine by hand.** Ask the team to assemble a cut, then tweak any edit yourself without touching the original footage.
- **Edit video by transcript.** Click a word to jump there, delete a retake or trim a long pause while keeping natural breath around the join.
- **Your project files live on your machine.** Projects, timelines, skills and workflows live in a plain folder vault (`studio-vault/`), with crash recovery built in.

## Inside the studio

![Clipnic Studio: timeline, preview and agent chat](docs/assets/clipnic-studio.png)

![Clipnic Studio showing decoded video filmstrips, audio waveform peaks, caption lane and word-level transcript editing](docs/assets/studio.png)

| | |
|---|---|
| ![Multi-agent conversation with Nova, Vega and Echo planning shots, tightening pauses and mastering audio](docs/assets/agent-conversation.png)<br>**AI team in one thread.** Nova plans the shots, Vega tightens pauses on the timeline and Echo balances audio and captions. | ![AI Team hub listing 23 specialist agents, 44 skills and 42 linked studio wiki notes](docs/assets/ai-team.png)<br>**23 AI specialists.** Each role has its own skills, linked notes and clear handoff rules inside the local vault. |
| ![Final Check sheet displaying shot-level review findings with Fix and Fix all actions](docs/assets/final-check.png)<br>**Final Check before export.** Catch pacing gaps or caption overlap per shot and fix them before rendering. | ![Export modal with YouTube 1080p, YouTube 4K, Shorts and Reels presets and burned-in captions toggle](docs/assets/export.png)<br>**One-click FFmpeg export.** Export YouTube 1080p, YouTube 4K or 9:16 Shorts and Reels with optional burned-in captions. |
| ![Workflows catalog showing 28 production workflows with quality gates and Launch Workflow button](docs/assets/workflows.png)<br>**28 repeatable workflows.** Launch structured pipelines for product demos, talking-head polish, shorts and motion graphics. | ![Command palette opened with Ctrl+K for jumping across projects, Studio, media library and settings](docs/assets/command-palette.png)<br>**Keyboard-first navigation.** Hit `Ctrl+K` to jump to any project, view, packaging sheet or studio tool. |

## Watch the 20-second tour

![20-second animated tour of Clipnic from describing a video on the agent dashboard through AI collaboration, timeline editing, Final Check and 1080p export](docs/assets/tour.gif)

[Watch the MP4 with playback controls](docs/assets/tour.mp4)

## How it works

```mermaid
flowchart LR
    P[Describe your video] --> T[AI team plans shots]
    R[Drop in footage] --> W[Edit by transcript]
    T --> W
    W --> C[Final Check]
    C --> E[Export with captions]
```

Behind the desktop app, `clipnic` gives you a CLI and `clipnic-mcp` exposes studio tools over MCP 2.0 to Claude Code, Codex and other assistants. Read [How it works](docs/HOW-IT-WORKS.md) for the full walk-through and performance benchmarks.

## Platforms

| Platform | Status | Notes |
|---|---|---|
| **Linux** (x86-64) | Supported | Tested desktop app, timeline, FFmpeg export, MCP server and sandboxed renders. |
| **macOS** (Intel & Apple silicon) | Experimental | Platform code is in place; native builds and runtime are not yet verified. Render sandbox is Linux-only. |
| **Windows** (x86-64) | Experimental | Platform code is in place; native builds and runtime are not yet verified. Live GUI IPC, focus forwarding and detached runs are Unix-only; render sandbox is Linux-only. |

## Quick start

On Linux, start with the [Fedora, Ubuntu or Arch packages](docs/INSTALL.md#linux-packages) and [Rust via rustup](https://rustup.rs/). Open a terminal in the cloned repository. Keep the bundled [studio-vault](studio-vault/) there. If you set `CARGO_TARGET_DIR`, replace `./target` below with that directory.

```sh
cargo build --release
./target/release/clipnic doctor
./target/release/clipnic files list --slug hello-clipnic
```

The last command lists the sample project files. The [sample note](studio-vault/Projects/Active/hello-clipnic/PROJECT.md) describes example exports. Bring your own footage for playback.

Open `./target/release/clipnic-app`. In **Settings > Tools**, check FFmpeg and the vault. Drop in a short recording, play it with sound and export a test clip. You can do this without an AI account. For local English transcripts, choose **Install transcription** in Tools or run `./target/release/clipnic install --transcription` (about 600 MB plus Python packages).

To preview the Linux launcher and skills for all three assistants, run the first command. The second installs them in your home directory.

```sh
./target/release/clipnic install --target all --dry-run
./target/release/clipnic install --target all
```

### Connect Claude Code or Codex via MCP

[Install and sign in to one assistant](docs/INSTALL.md#connect-an-assistant). Generate the [MCP settings](docs/INSTALL.md#mcp-setup) for your checkout. The installer leaves your client configuration untouched.

```sh
./target/release/clipnic connect --target all --print-snippet
```

For Claude Code, merge the following entry into your project's `.mcp.json`, replacing both copies of `/absolute/path/to/clipnic` with your checkout path. For a custom build directory or Codex TOML, use the generated settings above.

```json
{
  "mcpServers": {
    "clipnic": {
      "command": "/absolute/path/to/clipnic/target/release/clipnic-mcp",
      "args": ["--transport", "stdio"],
      "env": {
        "CLIPNIC_CALLER_PROVIDER": "claude",
        "CLIPNIC_VAULT": "/absolute/path/to/clipnic/studio-vault"
      }
    }
  }
}
```

## FAQ

**Do I need an AI model to edit videos?**
No. You can import footage, scrub the timeline, annotate frames, cut from existing word timings and export locally with FFmpeg without calling any AI provider.

**Where do my videos and projects live?**
On your own drive inside `studio-vault/`. Source footage is never modified in place, timeline edits are journaled for crash recovery and exports never silently overwrite existing files.

**How do word-level transcripts work?**
Clipnic reads word start and end times in seconds. The [transcription notes](docs/INSTALL.md#word-timestamps) cover setup, offline use and importing timed words.

**Which AI assistants work with Clipnic?**
You can work directly in the built-in agent dashboard or connect Claude Code, Codex or any MCP 2.0 client to `clipnic-mcp`. Check your provider's privacy terms before sharing private footage or transcripts.

**Can I run it on Windows or macOS today?**
Both ports are experimental. The workspace includes Windows and macOS platform paths, though builds and playback have only been verified on Linux so far. See [Contributing](CONTRIBUTING.md) for platform build notes.

## Learn more and license

- [How it works & benchmarks](docs/HOW-IT-WORKS.md) | [Changelog](CHANGELOG.md) | [Contributing](CONTRIBUTING.md) | [Security](SECURITY.md)
- Built by Daniel Agrici at AI Marketing Hub. Clipnic (Rust code and `studio-vault/`) is licensed under [Apache 2.0](LICENSE); see [NOTICE](NOTICE), [Third-party notices](THIRD_PARTY_NOTICES.md), and the vault [publishing notice](studio-vault/PUBLISHING_NOTICE.md).
- If you find Clipnic useful or build on it, please star the repo and credit Clipnic (a friendly request, not a license condition).
