# Install Clipnic on Linux

Start with the editor. Add an assistant if you want chat or agent runs. Local speech recognition is an optional download. You can [export captions from timed words](#word-timestamps) without it.

## Updating

Run these steps in a terminal in the root of your Clipnic clone.

1. Close Clipnic and your AI clients, and stop any running CLI and MCP processes.
2. Back up `studio-vault`. It holds your projects and the project database. If your vault is somewhere else, back up that folder.

   ```sh
   cp -a studio-vault "../studio-vault-backup-$(date +%F-%H%M)"
   ```

3. Get the new version and build it. This builds `clipnic`, `clipnic-mcp` and `clipnic-app` together. If you keep copies elsewhere, replace all three. On Fedora Atomic, use the [build command with the extra search path](#fedora-atomic) if you needed it before.

   ```sh
   git pull
   cargo build --release
   ```

4. Update the installed skills and the launcher. An old skill keeps telling your assistant about features that have changed. The installer writes to all three assistants and backs up the skill folders it replaces. Name one with `--target claude`, `codex` or `agy`.

   ```sh
   ./target/release/clipnic install --target all
   ```

5. Start Clipnic and your AI clients again, so that they use the new MCP server. To check, run `./target/release/clipnic --version`.

If `git pull` stops because you changed a file that came with Clipnic, copy your version somewhere else, restore the original with `git restore <file>` and pull again.

If you keep your own vault outside the clone, `git pull` does not change it. Copy the new `studio-vault` pages into it before step 4, because the installer copies the skills from the vault it uses (`./studio-vault`, or the folder in `CLIPNIC_VAULT`).

## Linux packages

Use FFmpeg 6.1 or newer. Older versions are untested. `ffmpeg -version` shows yours.

Use the line for your distribution on an up-to-date x86-64 desktop. These are package lists for the linked package managers. They have not been tested on fresh systems. The Ubuntu list follows the [Linux CI job](../.github/workflows/ci.yml).

**Ubuntu 24.04** ([APT](https://ubuntu.com/server/docs/how-to/software/package-management/))

```sh
sudo apt install git curl build-essential pkg-config libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libasound2-dev libfontconfig1-dev ffmpeg
```

**Fedora Workstation** ([DNF5](https://dnf5.readthedocs.io/en/latest/commands/install.8.html))

```sh
sudo dnf5 install git curl gcc gcc-c++ make pkgconf-pkg-config libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel alsa-lib-devel fontconfig-devel ffmpeg-free
```

Fedora's codec selection can limit H.264 exports. Check for `libx264` before relying on that build. See [FFmpeg Linux packages](https://ffmpeg.org/download.html) for other builds.

**Arch Linux** ([pacman](https://man.archlinux.org/man/pacman.8.en))

```sh
sudo pacman -S git curl base-devel libxcb libxkbcommon libxkbcommon-x11 alsa-lib fontconfig ffmpeg
```

Install Rust with [rustup](https://rustup.rs/). Open a new terminal in the root of your Clipnic clone. The [toolchain file](../rust-toolchain.toml) selects Rust 1.99.1. The first build needs internet access unless you already have the toolchain and crates cached.

### Fedora Atomic

If the linker cannot find `-lxcb`, `-lxkbcommon` or `-lxkbcommon-x11`, first check that the three versioned libraries below exist. When only the development symlinks are missing, run this once from the repository root. The links stay in the ignored `t/` directory.

```sh
mkdir -p t/linux-link-shims
ln -s /usr/lib64/libxcb.so.1 t/linux-link-shims/libxcb.so
ln -s /usr/lib64/libxkbcommon.so.0 t/linux-link-shims/libxkbcommon.so
ln -s /usr/lib64/libxkbcommon-x11.so.0 t/linux-link-shims/libxkbcommon-x11.so
```

For each release build that needs the links, replace the build command below with this one. The extra search path applies only to that command.

```sh
LIBRARY_PATH="$PWD/t/linux-link-shims${LIBRARY_PATH:+:$LIBRARY_PATH}" cargo build --release
```

## Build and check

Run these commands from the checkout root. The examples assume Cargo's default `target/` directory. If you set `CARGO_TARGET_DIR`, use that path in place of `./target` throughout this guide.

```sh
cargo build --release
./target/release/clipnic --version
./target/release/vh --version
./target/release/clipnic-mcp --version
./target/release/clipnic doctor
./target/release/clipnic files list --slug hello-clipnic
```

Keep the executables together in `./target/release/`. The CLI is `clipnic`, the desktop editor is `clipnic-app` and the assistant server is `clipnic-mcp`. The `vh` command is a compatibility alias for `clipnic`.

The sample should list `PROJECT.md` and `clipnic-project.json`. The example videos mentioned in the note are not bundled. A fresh `clipnic project list` can be empty because it reads the local project database.

Keep [studio-vault](../studio-vault/) in the checkout and writable. Back it up before replacing the checkout. It holds your projects.

Running `clipnic project archive` moves the project folder from `Projects/Active/` to `Projects/Archived/`, marks the project archived in the database and prints the new folder path. To restore a CLI-archived project in the desktop app, move the folder back to `Projects/Active/` first.

1. Read `pillars.media` in the Doctor output. Look for `ffmpeg_ok`, `ffprobe_ok` and `ffplay_ok`. The top-level `ok` checks only the first two.
2. Open `./target/release/clipnic-app` from your file manager. In **Settings > Tools**, select **Re-check**. Check the vault and media rows. Optional tools can stay amber.
3. Drop in a short recording. Play it with sound, trim a section, run Final Check and export. Watch the file before starting a longer edit.

## Optional launcher and skills

**Install Studio Skill** in Settings runs the all-client install. To preview it first, run the first line below. Run the second to apply it.

```sh
./target/release/clipnic install --target all --dry-run
./target/release/clipnic install --target all
```

The installer copies instructions, skills, workflows and agent definitions to `~/.claude/skills/clipnic`, `~/.agents/skills/clipnic` and `~/.gemini/config/skills/clipnic`. It backs up existing skill folders under `~/.local/share/clipnic/backups/`. On Linux, with the app beside the CLI, it writes `~/.local/share/applications/clipnic.desktop` and an icon. Reinstall if you move the build or vault.

It prints MCP instructions and leaves client configs alone. You supply the external programs, accounts, models and media described below.

## Connect an assistant

Pick one. These are vendor commands, untested here. Review each installer before running it. Sign in as the user who runs Clipnic. Provider usage can cost money and send project context off your computer.

**Claude Code** ([install](https://code.claude.com/docs/en/setup), [login](https://code.claude.com/docs/en/cli-reference))

```sh
curl -fsSL https://claude.ai/install.sh | bash
claude auth login
```

**Codex** with [Node.js and npm](https://nodejs.org/en/download) ([install](https://github.com/openai/codex), [login](https://developers.openai.com/codex/cli/reference/))

```sh
npm install -g @openai/codex
codex login
```

**Antigravity CLI** ([install](https://antigravity.google/docs/getting-started/), [login](https://antigravity.google/docs/cli/reference/))

```sh
curl -fsSL https://antigravity.google/cli/install.sh | bash
agy login
```

Restart Clipnic and re-check **AI Engines**. Detection checks for an executable. Sign-in is separate. If the desktop session misses your shell's PATH, set the corresponding environment variable to the full executable path before launching the app. The overrides are `CLIPNIC_CLAUDE_BIN`, `CLIPNIC_CODEX_BIN` and `CLIPNIC_AGY_BIN`.

## MCP setup

To let an external assistant call Clipnic tools, generate settings for your actual checkout.

```sh
./target/release/clipnic connect --target all --print-snippet
```

For Claude Code or Codex, you can run the command in your client's `mcp_add_command` field. For manual setup, this [Python 3](https://www.python.org/downloads/) command prints all three snippets without JSON escapes.

```sh
./target/release/clipnic connect --target all --print-snippet | python3 -c 'import json,sys
for client in json.load(sys.stdin)["connections"]:
    print(client["target"], client["snippet"], sep="\n")'
```

Copy only your client's settings, leaving out the client label. Keep your other servers.

| Client | Where to put the entry |
|---|---|
| [Claude Code](https://code.claude.com/docs/en/mcp) | Merge the `clipnic` object into `mcpServers` in the project's `.mcp.json`. Keep local paths out of version control. |
| [Codex](https://developers.openai.com/codex/mcp/) | Add the `[mcp_servers.clipnic]` and `[mcp_servers.clipnic.env]` sections to `~/.codex/config.toml`. |
| [Antigravity](https://antigravity.google/docs/mcp/) | Merge the `clipnic` object into `mcpServers` in `~/.gemini/config/mcp_config.json`. |

Each entry runs the absolute path to `clipnic-mcp` with `["--transport", "stdio"]`. Keep `CLIPNIC_VAULT` pointed at your vault and `CLIPNIC_CALLER_PROVIDER` set to `claude`, `codex` or `agy`. Restart the client and look for Clipnic in its MCP tools. Live client connections were not tested here.

## Word timestamps

For English speech, install FFmpeg and Python 3.12 with `venv` and pip on your PATH. Setup looks for Python 3.12 first and accepts 3.10 through 3.13. Choose **Settings > Tools > Install transcription** or run the following from the repository root.

```sh
./target/release/clipnic install --transcription
./target/release/clipnic install --transcription --check
```

Allow about 600 MB for Parakeet TDT 0.6B v2 plus Python packages. Setup downloads packages from PyPI and weights from Hugging Face. Run the same install command after an interruption to reuse cached downloads. Clipnic creates `transcribe/venv` and `transcribe/cache` under its data directory (normally `~/.local/share/clipnic`, configurable with `CLIPNIC_DATA_DIR`). It selects the GPU runtime when it detects a usable NVIDIA CUDA 12 stack with cuDNN 9, otherwise CPU. Remove the managed environment and caches with `./target/release/clipnic uninstall --transcription`. The studio skill installer is separate.

Choose **Transcribe** on a recording with audible speech. Clipnic runs FFmpeg and recognition locally using cached weights. Doctor checks for the selected executable and, for Clipnic, FFmpeg and installed files. It does not run inference.

The app, CLI and MCP server prefer `CLIPNIC_TRANSCRIBE_CMD` (one executable path or command name, no shell arguments), then the installed Clipnic engine, then `~/.claude/skills/video-polish/scripts/polish.sh`. An invalid override must be fixed or unset. External scripts receive `words` and the media path as separate arguments and print `words json: PATH` with the path to a file in the format below.

If you already have timed words, convert them to this format. Save the example as `words.json` in the repository root. Each word has text, start and end in seconds.

```json
{"words":[{"w":"Hello","s":0.1,"e":0.5},{"w":"world.","s":0.6,"e":1.1}]}
```

```sh
./target/release/clipnic transcript export-vtt --words-json words.json --out out.vtt
```

Open `out.vtt`. You should see one cue from 0.100 to 1.100 seconds. This example exports subtitles only. It leaves your project unchanged.

## Optional tools and media

Skip anything you don't use. The studio skill installer supplies none of these external tools. These paths come from the adapters. Upstream setups have not been tested here. Paths starting with `venvs/`, `cache/` or `engines/` are relative to `~/.local/share/clipnic/` by default. A custom `CLIPNIC_DATA_DIR` overrides that location.

| Feature | What you need and what works without it |
|---|---|
| Sound effects | No third-party stock audio is bundled (Mixkit's license forbids redistributing audio files in a source repo or template). Add your own CC0 or licensed `.wav`, `.mp3`, `.ogg`, or `.flac` files under `studio-vault/Audio Library/SFX/` or `~/Music/sound effects/` (see `studio-vault/Audio Library/README.md`). For local procedural effects and analysis, install [Earshot from GitHub](https://github.com/Leonxlnx/earshot) into a [Python virtual environment](https://docs.python.org/3/library/venv.html) at `venvs/earshot/`. Clipnic needs a real executable at `venvs/earshot/bin/earshot`. It ignores PATH. Avoid the unrelated PyPI namesake. |
| Music | Supply a licensed local track. For the extra catalog, place [Huashu Motion](https://github.com/alchaincyf/huashu-motion) under `engines/huashu-motion/` with `music/catalog.json` and its audio files. Missing or linked files are skipped. Check track rights before publishing. |
| Local decisions | Install [Laya](https://github.com/NandhaKishorM/laya) into `venvs/laya/` with a copied Python interpreter at `bin/python3` and preload weights under `cache/laya/`. Symlinked interpreters fail detection. The adapter runs offline on CPU. Rust rules handle decisions without the model. |
| Open Archives | Online search and downloads require [curl](https://curl.se/download.html) without an API key for [Wikimedia Commons](https://commons.wikimedia.org/), [Internet Archive](https://archive.org/) and [NASA](https://images.nasa.gov/). For copied CLI commands, put the build directory on PATH. Check each item's license and credit. Offline, import local files. |
| Pexels | Search requires [Python 3](https://www.python.org/downloads/) and a [Pexels API key](https://www.pexels.com/api/). Downloads require curl. Follow the [Pexels API Guidelines](https://www.pexels.com/api/documentation/#guidelines) (link to Pexels and credit photographers). |
| Google Flow | Offline shot planning and importing a clip made elsewhere need no key. Paid Veo video is switched off: [Google shut its model down](https://ai.google.dev/gemini-api/docs/deprecations) on 22 October 2026. Clipnic refuses the call and nothing is charged. |
| GPU polish | [NVIDIA drivers](https://www.nvidia.com/en-us/drivers/), [Podman](https://podman.io/docs/installation), [Maxine](https://github.com/NVIDIA-Maxine/nim-clients) and the private polish setup are separate. Skip enhanced voice processing and use ordinary CPU exports without them. |
| Code renders | Install [Bubblewrap](https://github.com/containers/bubblewrap) or Podman for jobs requiring a Linux sandbox. Those jobs refuse to run without one. For [FFrames](https://github.com/dmtrKovalenko/fframes) use Cargo and cargo-fframes. Vulkan acceleration is optional. [Remotion](https://www.remotion.dev/docs/) and [21st](https://21st.dev/community/video) compositions need the Node toolchain and browser dependencies; Remotion is not bundled and requires a [Company License](https://www.remotion.dev/license) for for-profit organizations with 4 or more people. Standard FFmpeg exports work separately. |
| Specialist tools | [Herdr](https://github.com/herdrdev/herdr) adds background workers. For additional rendering and design workflows, follow the upstream setup for [Huashu Motion](https://github.com/alchaincyf/huashu-motion), [Art Motion](https://github.com/alchaincyf/huashu-art-motion) and [Design](https://github.com/alchaincyf/huashu-design), including Chromium and the specified Node or Python dependencies. [Nuwa](https://github.com/alchaincyf/nuwa-skill) and [Darwin](https://github.com/alchaincyf/darwin-skill) add persona and skill workflows. Missing tools affect their own workflows. |

## Optional Sculta 3D modeling

[Sculta v0.4.7](https://github.com/wrong-nebula/sculta/releases/tag/v0.4.7) builds watertight 3D models, 4-view previews, dimensioned SVG blueprints, and zero-GPU animated 3D MP4 clips (`clipnic sculta render-video` / MCP `sculta_action="render_video"`, up to `duration * fps <= 600` frames, requires FFmpeg with `libx264`) locally. Approve the install first, then run:

```bash
clipnic sculta install
clipnic sculta doctor
```

The installer verifies the release archive against its pinned SHA-256 before extraction and stops on any mismatch. Check that `clipnic sculta doctor` finds version `0.4.7` under `~/.local/share/clipnic/engines/sculta/bin/` or on `PATH`. For 4K studio PBR lighting in `huashu-motion`, load the exported `.glb` with `studio-vault/assets/sculta-product-studio.js` as documented in the [Sculta station card](../studio-vault/Stations/sculta.md).

Sculta is GPL-3.0-or-later. Clipnic runs `sculta` and `sculta-mcp` out-of-process only. The `.blend` bridge is disabled and Blender is unnecessary.

## Optional API keys

Set `PEXELS_API_KEY` for Pexels in the environment that launches Clipnic. The Google key (`GEMINI_API_KEY`, or `GOOGLE_AI_API_KEY` if that is empty) served only the paid Veo call, which is switched off, so you do not need one now. Settings keeps the field for a later model.

To save a key on Linux, copy just the key, expand **Advanced** in **Settings** and find **Tools**. Click **Paste and save key** beside the provider. Clipnic masks the value. Clear your clipboard and clipboard history afterwards.

Environment variables take priority over saved keys. Clipnic stores each saved key as unencrypted text with owner-only permissions (`0600`) in `$XDG_CONFIG_HOME/clipnic/keys/` (default `~/.config/clipnic/keys/`). The files are named `PEXELS_API_KEY` and `GEMINI_API_KEY`. Paste again to replace a key or remove its file to forget it. Keep this directory outside the vault. If neither source supplies a key, Clipnic tries the optional `with-key` helper when installed.

## Protect additional secret paths

Set `CLIPNIC_SECRET_PATHS` in the environment that launches Clipnic to add colon-separated names or paths. For example, `export CLIPNIC_SECRET_PATHS="private-store:$HOME/work/credentials"` protects both a store name and a specific directory. Use literal text without wildcards. Clipnic ignores empty entries and matches fragments without regard to ASCII case in attachments, sandbox binds and scanned render source. For sandbox binds, relative entries also identify paths under your home directory so a bind of their parent is refused.

## Troubleshooting

- **Media won't open or export.** Check that the desktop session can find `ffprobe` for inspection and `ffmpeg` for decoding and export. For silent preview, check `ffplay` and your audio output. For H.264 and burned captions, look for `libx264` in the first list and `subtitles` in the second.

```sh
ffmpeg -hide_banner -encoders
ffmpeg -hide_banner -filters
```

- **Out of GPU memory.** Close other GPU jobs, run one job at a time and retry a shorter clip. Use CPU encoding for ordinary exports. This won't replace a missing speech engine.
- **No transcript.** Check `pillars.captions.detail` in Doctor. Reinstall missing files, check the recording for speech or try the [word file example](#word-timestamps).

An optimized Linux release was built offline with cached dependencies. Doctor, the subtitle example, the installer and an MCP `tools/list` request over stdio were checked in an isolated home. Desktop playback, real logins, model runs and fresh distro installs remain unverified.

## Acknowledgements

Optional local speech transcription (`clipnic install --transcription`) downloads and runs the following third-party model and packages in a private environment:

- **NVIDIA Parakeet TDT 0.6B v2** by NVIDIA Corporation ([nvidia/parakeet-tdt-0.6b-v2](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2)), converted to int8 ONNX by Ilya Stupakov ([istupakov/parakeet-tdt-0.6b-v2-onnx](https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx)), licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
- **[onnx-asr](https://github.com/istupakov/onnx-asr)** (MIT License), **[ONNX Runtime](https://github.com/microsoft/onnxruntime)** (MIT License), and **[huggingface-hub](https://github.com/huggingface/huggingface_hub)** (Apache License 2.0).

See [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) and [NOTICE](../NOTICE) for complete third-party license terms.
