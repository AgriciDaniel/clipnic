# Third-Party Notices

Clipnic (Rust workspace and `studio-vault/`) is licensed under the Apache
License, Version 2.0 (see [LICENSE](LICENSE) and [NOTICE](NOTICE)).

This document records the licenses, attribution notices, and terms for:
1. Third-party Rust crates and embedded assets shipped or linked by Clipnic.
2. Third-party brand icons and trademarks referenced nominatively in the UI.
3. Architectural inspirations (concepts only, zero copied code).
4. Optional user-installed external tools, models, and services that Clipnic
   invokes or documents, which are NOT bundled in this repository.

---

## 1. Shipped and Linked Third-Party Software & Assets

### 1.1 Rust Workspace Dependencies (`Cargo.lock`)

The Rust workspace builds against registry crates listed in `Cargo.lock` and
governed by `deny.toml`. All active Linux dependencies (604 external crates)
and cross-platform dependencies in `Cargo.lock` (818 external crates across
`--target all`) satisfy the allowed license set: `MIT`, `Apache-2.0`,
`BSD-2-Clause`, `BSD-3-Clause`, `0BSD`, `ISC`, `Zlib`, `Unicode-3.0`,
`MPL-2.0`, `CC0-1.0`, and `NCSA` (non-Linux fuzz target only).

- **Dual-licensed crates with a copyleft alternative (permissive option elected):**
  - `self_cell` 1.3.0 (`Apache-2.0 OR GPL-2.0-only`, active via `cosmic-text`):
    used under **Apache-2.0**.
  - `r-efi` 5.3.0 and 6.0.0 (`MIT OR Apache-2.0 OR LGPL-2.1-or-later`, UEFI
    targets only): used under **Apache-2.0 / MIT**.
- **Bundled SQLite (`rusqlite` 0.43.0 / `libsqlite3-sys` 0.40.0):**
  - Rust bindings are licensed under the **MIT License**.
  - The bundled SQLite C amalgamation is dedicated to the **Public Domain**
    (`https://www.sqlite.org/copyright.html`).
- **Weak-copyleft crates (`MPL-2.0`, file-level copyleft):**
  Per MPL-2.0 Sections 3.2(a) and 3.3 ("Larger Work"), Clipnic does not modify
  these files and provides source links below:
  - `option-ext` 0.2.0 (active on Linux via `dirs-sys` -> `dirs`):
    `https://github.com/soc/option-ext` (`MPL-2.0`, `https://mozilla.org/MPL/2.0/`).
  - `cbindgen` 0.28.0 (macOS/iOS build-dependency only via `gpui-pre-apple`):
    `https://github.com/mozilla/cbindgen` (`MPL-2.0`).
  - `dwrote` 0.11.5 (Windows target only via `zed-font-kit`):
    `https://github.com/servo/dwrote-rs` (`MPL-2.0`).
- **Additional multi-license / notice-bearing crates:**
  - `encoding_rs` 0.8.44 (`(Apache-2.0 OR MIT) AND BSD-3-Clause`):
    Copyright Mozilla Foundation. Includes data derived from the WHATWG
    Encoding Standard under the BSD 3-Clause License
    (`https://github.com/hsivonen/encoding_rs`).
  - `unicode-ident` 1.0.27, `unicode-properties` 0.1.5, and Unicode-3.0 crates:
    Copyright (c) 1991-2026 Unicode, Inc., licensed under the Unicode License
    v3 (`https://www.unicode.org/license.txt`).
  - `cfg_aliases` 0.2.2 (`MIT`): includes macro code derived from
    `tectonic_cfg_support` (`MIT`, `https://github.com/tectonic-typesetting/tectonic`).
  - `ring` 0.17.14 (`Apache-2.0 AND ISC`, WASM target only via
    `gpui-kit-assets` -> `gpui-pre-reqwest` -> `rustls`; not linked on Linux):
    uses ISC and BoringSSL Apache-2.0 / OpenSSL notices (`https://github.com/briansmith/ring`).
  - `libfuzzer-sys` 0.4.13 (`(MIT OR Apache-2.0) AND NCSA`, `--target all` /
    optional fuzzing target via `rav1e`; not linked on Linux): University of
    Illinois/NCSA Open Source License (`https://github.com/rust-fuzz/libfuzzer`).
  - `enum-iterator` 2.3.0 & `enum-iterator-derive` 1.5.0 (`0BSD`):
    BSD Zero Clause License (`https://github.com/stephaneyfx/enum-iterator`).

### 1.2 Zed GPUI & Longbridge GPUI Kit / GPUI Component

- **Zed GPUI (`gpui-pre` 0.3.14 and companion `gpui-pre-*` crates):**
  Copyright (c) Zed Industries, Inc. Licensed under the Apache License, Version
  2.0 (`https://github.com/zed-industries/zed`).
- **Longbridge GPUI Kit (`gpui-kit`, `gpui-base`, `gpui-component`, `gpui-kit-assets` 0.11.0):**
  Copyright (c) Longbridge Technologies Ltd. Licensed under the Apache License,
  Version 2.0 (`https://github.com/longbridge/gpui-kit`).

### 1.3 Embedded Icons (`gpui-kit-assets` & `crates/vh-app/assets`)

Clipnic's `AppAssets` embeds the Lucide icon catalog via
`gpui_kit::assets::AllAssets` (1,818 Lucide 1.43.0 SVGs + 12 GPUI Kit SVGs) and
ships two derived video icon SVGs (`crates/vh-app/assets/clipnic.svg` and
`crates/vh-app/assets/icons/video-brand.svg`). No font binaries (`.ttf`, `.otf`,
`.woff`, `.woff2`) are bundled in this repository; UI and subtitle rendering use
system-installed fonts.

#### Lucide Icons (ISC License)

```text
ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
```

#### Feather Icons (MIT License, for Feather-derived icons in Lucide)

```text
The MIT License (MIT)

Copyright (c) 2013-present Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

#### AnimateIcons / Lucide `VideoIcon` (MIT License)

Used in `crates/vh-app/assets/clipnic.svg` and
`crates/vh-app/assets/icons/video-brand.svg`.

- Author: Avijit Dey (`@avijit07x`), `https://animateicons.in`
- License: MIT License (with underlying `video` path geometry derived from
  Lucide Icons, ISC License above).

```text
MIT License

Copyright (c) Avijit Dey (@avijit07x)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## 2. Third-Party Brand Icons & Trademarks (Not Licensed Under Apache 2.0)

Per Apache License 2.0 Section 6 (Trademarks), this license does not grant
permission to use third-party trade names, trademarks, or product logos. The
following monochrome SVG marks in `crates/vh-app/assets/icons/` are included
strictly for nominative identification of supported external AI assistant CLIs
and remain the property of their respective trademark owners:

- `crates/vh-app/assets/icons/brand-claude.svg`: Claude mark, trademark of
  Anthropic, PBC.
- `crates/vh-app/assets/icons/brand-codex.svg`: OpenAI / Codex mark, trademark
  of OpenAI, Inc.
- `crates/vh-app/assets/icons/brand-antigravity.svg`: Google Antigravity mark,
  trademark of Google LLC.

Clipnic is an independent project and is not affiliated with, endorsed by, or
sponsored by Anthropic, OpenAI, or Google.

Documentation media in `docs/assets/` and AI Team portraits in
`studio-vault/AI Team/Portraits/` are original screenshots and generated assets
created for Clipnic by Daniel Agrici.

---

## 3. Architectural Inspirations (Concepts Only, Zero Copied Code)

Clipnic implements clean-room Rust code inspired by architectural patterns from
the following projects. No source code is copied from these repositories:

1. **TensaikunYT/Videohub** (`MIT License`, `https://github.com/TensaikunYT/Videohub`)
   - Architectural concepts only (zero source code copied): review studio
     layout, scene Plan cards, frame annotations, incremental chunk render
     guard, and 4-tool UI coordination MCP tool names (`hub_plan`, `hub_live`,
     `hub_ask`, `hub_wait`).
2. **AI-Marketing-Hub/video-hub** (Private, Daniel Agrici)
   - Original 23-role AI Team contracts (`Nova`, `Atlas`, `Scout`, and
     specialists), zero-standing-authority approval policy, SHA-256 evidence
     lifecycle, and Obsidian vault compatibility.
3. **OpenMontage** (`AGPL-3.0`, `https://github.com/OpenMontageInc/OpenMontage`)
   - Clean-room architectural patterns only (zero source code copied): Tier 0
     zero-key open archive sourcing workflow and declarative stage-approval
     gates.
4. **Subtitle Edit** (`MIT` core / `GPL-3.0` plugins / `LGPL-3.0` `libse`,
   `https://github.com/SubtitleEdit/subtitleedit`)
   - Clean-room pure-Rust caption quality rules only (zero code copied or
     linked); optionally usable by the operator as an external Flatpak tool.
5. **Sous Chef** (`MIT`, `https://github.com/tonbistudio/sous-chef`)
   - Clean-room native Rust implementation of padded transcript cuts and smart
     zoom keyframes.

---

## 4. Optional User-Installed External Tools, Models, and Services (Not Bundled)

Clipnic does NOT bundle or redistribute the tools, weights, or media listed
below. Users install or connect them separately and are responsible for
complying with each upstream license or terms of service.

### 4.1 FFmpeg (System Binary, Out-of-Process)
- **License:** GNU LGPL v2.1+ by default, or **GNU GPL v2+ / v3+** when
  compiled with `--enable-gpl` and GPL encoders such as `libx264`
  (`https://ffmpeg.org/legal.html`).
- **How Clipnic uses it:** Clipnic invokes the user's system `ffmpeg`,
  `ffprobe`, and `ffplay` binaries out-of-process over CLI arguments. Clipnic
  does not link `libav*` libraries or distribute FFmpeg binaries. If you
  package a combined installer that bundles a GPL-enabled FFmpeg binary, you
  must satisfy the GPL source-distribution obligations for that FFmpeg binary.

### 4.2 Local Speech Transcription (Optional On-Demand Download)
When the user runs `clipnic install --transcription`, Clipnic creates a private
Python virtual environment and downloads:
- **NVIDIA Parakeet TDT 0.6B v2**
  - Creator: NVIDIA Corporation (`https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2`)
  - ONNX int8 conversion: Ilya Stupakov (`https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx`)
  - License: **Creative Commons Attribution 4.0 International (CC BY 4.0)**
    (`https://creativecommons.org/licenses/by/4.0/`).
  - Obligation: Per CC BY 4.0 Section 3(a), if you redistribute the model
    weights or adapted material, you must credit NVIDIA Corporation (and Ilya
    Stupakov for the ONNX int8 export), link to the CC BY 4.0 license, and
    indicate any modifications.
- **`onnx-asr`** (pinned `0.10.0`, Ilya Stupakov, `https://github.com/istupakov/onnx-asr`): **MIT License**.
- **`onnxruntime` / `onnxruntime-gpu`** (pinned `1.22.1`, Microsoft Corporation,
  `https://github.com/microsoft/onnxruntime`): **MIT License**.
- **`huggingface-hub`** (pinned `0.34.4`, Hugging Face Inc.,
  `https://github.com/huggingface/huggingface_hub`): **Apache License 2.0**.

### 4.3 Remotion (`remotion-dev/remotion`)
- **License:** **Remotion License** (source-available,
  `https://github.com/remotion-dev/remotion/blob/main/LICENSE.md` and
  `https://www.remotion.dev/license`).
- **Threshold:** Free for individuals, non-profits, evaluators, and for-profit
  organizations with **up to 3 people** (including founders, employees, and
  contractors). For-profit organizations with **4 or more people** must hold a
  paid Remotion Company License before using Remotion commercially.
- **How Clipnic uses it:** Clipnic does **not** bundle Remotion packages or
  source code. Clipnic includes original Apache-2.0 TSX starter templates in
  `crates/vh-codefilm/src/motion_kit.rs` (importing `"remotion"` and
  `"@remotion/transitions"`) and exports `@remotion/captions`-compatible JSON.
  Users install Node/Remotion separately in their own project directory.

### 4.4 21st.dev (`21st.dev/community/video`)
- **Terms & License:** Governed by the **21st.dev Terms of Service** (21st Labs
  Inc., `https://21st.dev/terms`) plus each community component's individual
  author license (commonly MIT). Platform-generated previews, demos, and
  metadata remain 21st Labs IP; bulk scraping and AI model training are
  prohibited under Section 3 of the Terms of Service. Clipnic bundles no
  21st.dev components or preview assets; users fetch components on demand via
  their own 21st CLI.

### 4.5 Huashu Suite (`alchaincyf/*`)
Optional user-installed local engines (not bundled in this repository):
- **`alchaincyf/huashu-motion`** (`MIT License` for core code; **excludes**
  "bean Huashu" cartoon character likeness assets; music catalog tracks carry a
  no-YouTube-Content-ID-registration restriction and no Content-ID warranty,
  see `music/LICENSE.md`).
- **`alchaincyf/huashu-art-motion`** (`MIT License` for engine code; **excludes**
  bundled character likeness frames, Clawd showcase GIFs, 43 SIL OFL 1.1 fonts
  with Reserved Font Names, and Arphic `strokes.js`).
- **`alchaincyf/huashu-design`** (`MIT License` for code; verify any bundled
  sticker/asset exclusions per upstream `LICENSE`).
- **`alchaincyf/nuwa-skill`** and **`alchaincyf/darwin-skill`** (`MIT License`).

### 4.6 Earshot (`Leonxlnx/earshot`)
- **License:** **MIT License** (`https://github.com/Leonxlnx/earshot`).
  Optional listening-critic weights if enabled by the user: LAION CLAP
  (`Apache-2.0`) and MIT AudioSet AST (`BSD-3-Clause`).
- **Supply-chain note:** Install strictly from GitHub (`Leonxlnx/earshot`), not
  the unrelated PyPI package of the same name. Clipnic does not bundle Earshot.

### 4.7 Laya (`NandhaKishorM/laya`)
- **License:** **Apache License 2.0** (`https://github.com/NandhaKishorM/laya`).
  Optional CPU-only user-installed Python environment; not bundled.

### 4.8 Herdr (`herdrdev/herdr`)
- **License:** **Apache License 2.0** (`https://github.com/herdrdev/herdr`).
  Optional external multi-agent terminal runtime invoked out-of-process via the
  `herdr` CLI and `herdr.sock`; not bundled or linked.

### 4.9 FFrames (`dmtrKovalenko/fframes`)
- **License:** **MIT License** (`https://github.com/dmtrKovalenko/fframes`).
  Optional user-installed Cargo CLI; not bundled.

### 4.10 Pexels API (`pexels.com`)
- **Terms & License:** **Pexels API Terms / Guidelines**
  (`https://www.pexels.com/api/documentation/#guidelines`) and **Pexels
  License** (`https://www.pexels.com/license/`).
- **Obligations:** Applications using the Pexels API must display a prominent
  link back to Pexels (`Photos and videos provided by Pexels` ->
  `https://www.pexels.com`) and credit individual photographers/creators where
  possible. Users supply their own `PEXELS_API_KEY`. Clipnic displays the
  required Pexels attribution link and creator credit in the Media Bin Pexels
  view and writes photographer attribution into each project's
  `AssetRightsRecord`.

### 4.11 Open Archives (Wikimedia Commons, Internet Archive, NASA)
- **Licenses:** Per-item licenses vary (Public Domain, CC0, CC BY, CC BY-SA,
  and NASA Media Usage Guidelines `https://www.nasa.gov/nasa-brand-center/images-and-media/`).
- **Obligations:** Clipnic bundles no archival media. Users must inspect each
  downloaded item's license badge and maintain `ATTRIBUTIONS.md` and
  `AssetRightsRecord` entries for every imported clip (especially CC BY
  attribution, CC BY-SA share-alike compatibility, and NASA no-endorsement
  rules).

### 4.12 Google Flow / Veo (`ai.google.dev`)
- **Terms:** **Google Gemini API Additional Terms of Service**
  (`https://ai.google.dev/gemini-api/terms`) and Google Cloud Service Terms /
  Prohibited Use Policy.
- **Status:** The paid Veo call is switched off. Google shut its model down on
  22 October 2026, and Clipnic refuses the call.
- **Obligations:** Videos made with Veo, earlier or elsewhere, embed Google
  DeepMind SynthID watermarks; users must not strip provenance watermarks and
  must confirm their billing tier permits their intended commercial use.

### 4.13 Mixkit (`mixkit.co`)
- **License:** **Mixkit Sound Effects Free License** (`https://mixkit.co/license/`).
- **Important restriction:** Mixkit prohibits redistributing raw items:
  *"You can't redistribute the Item on its own, as stock, in a tool or
  template, or with source files."* Accordingly, Clipnic ships **zero** Mixkit
  audio files. Users who download Mixkit audio directly for their own finished
  videos may place files locally under `~/Music/sound effects/` or
  `studio-vault/Audio Library/SFX/` without committing them to a public
  repository.
