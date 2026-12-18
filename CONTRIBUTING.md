# Contributing to Clipnic

Found a confusing step? Tell us where you got stuck and what you expected to see. For bugs, include the smallest example you can share. Please follow our [Code of Conduct](CODE_OF_CONDUCT.md). See [Security](SECURITY.md) for sensitive reports.

## Platforms and build requirements

- **Linux (x86-64)** is the tested and supported desktop host. Install Git, Rust (`1.99.1`), a C compiler, `pkg-config`, FFmpeg with `ffprobe`, `espeak-ng` (for test speech fixtures), and the development libraries for XCB, `xkbcommon` and `xkbcommon-x11`.
- **macOS (Intel and Apple silicon)** is experimental. Unix socket peer checks (`getpeereid`), exclusive renames (`renamex_np`), process groups and file locking are wired in source, though native builds, Metal shaders in GPUI and playback have not yet been verified on Apple hardware. CodeFilm sandboxed renders are disabled outside Linux.
- **Windows (x86-64)** is experimental. Atomic export (`MoveFileExW`), file locking, transcript sidecar locks and local ledger MCP fallback are wired in source, though native builds and playback have not yet been verified on Windows. Live desktop IPC, focus forwarding, detached production runs and Linux render sandboxing are not available on Windows.

If you test a native build on Windows or macOS, please share your OS version, toolchain, exact commands and observed behavior in an issue or pull request.

## Try a change

Follow the [quick start](README.md#quick-start). Install `espeak-ng` alongside FFmpeg and `ffprobe`. Tests generate their own sample media. Four Studio tests run live transcription through `~/.claude/skills/video-polish/scripts/polish.sh words` and require local Parakeet. Without it, use the test command in [CI](.github/workflows/ci.yml) to skip those four tests.

From the repository root, run the checks that cover your change:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Keep each pull request focused on one change. For a bug fix, add a test that reproduces it. Share the commands you ran, their results and anything you skipped. For a visual change, include a screenshot using neutral sample footage.

Leave out private recordings, personal paths, credentials and generated project files.

CI runs Clippy and the workspace tests on Linux. The default test run leaves manual timing and screenshot tests disabled. CI skips the formatting check while existing files differ from rustfmt output. Keep formatting changes local to the lines you edit.
