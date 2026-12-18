# Audio Library (User-Supplied Local Sound Effects)

Clipnic does not redistribute third-party stock audio files in this repository.
In particular, the Mixkit Sound Effects Free License (`https://mixkit.co/license/`)
states: "You can't redistribute the Item on its own, as stock, in a tool or
template, or with source files."

## Adding your own sound effects

Clipnic automatically scans local `.wav`, `.mp3`, `.ogg`, and `.flac` files
(skipping symlinks, up to 2 subdirectories deep) from:

1. `studio-vault/Audio Library/SFX/` (vault-local drop folder for this workspace)
2. `~/Music/sound effects/` (personal sound effects folder)
3. Optional user-created `studio-vault/Audio Library/mixkit/sounds/` with a local
   `library-manifest.json` (kept untracked and never committed to a public repo)

## Recommended sources

- **CC0 1.0 (Public Domain) packs:**
  - Kenney Audio Packs (`https://kenney.nl/assets/category:Audio`, CC0 1.0)
  - Freesound CC0 (`https://freesound.org/browse/tags/cc0/`, CC0 1.0)
  - OpenGameArt CC0 (`https://opengameart.org/`, filter by CC0)
- **Procedural local SFX (zero attribution):**
  - Install [Earshot](https://github.com/Leonxlnx/earshot) (MIT License) into
    `~/.local/share/clipnic/venvs/earshot/` as described in `docs/INSTALL.md` to
    generate original commercial-safe sound effects locally on CPU.
- **Personally downloaded stock audio:**
  - If you download Mixkit sound effects directly from
    `https://mixkit.co/free-sound-effects/` for your own finished videos, keep
    them local (for example in `~/Music/sound effects/` or `Audio Library/SFX/`)
    and do not redistribute the raw audio files in a public repository or template.
