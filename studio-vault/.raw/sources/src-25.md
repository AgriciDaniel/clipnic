# Source src-25: SubtitleEdit/subtitleedit Captioning Companion and QC Rule Reference

- **Origin:** `https://github.com/SubtitleEdit/subtitleedit` (official Subtitle Edit repository with mixed licensing: MIT core, GPL-3.0 plugins, LGPL-3.0 `libse`; pinned HEAD `7222520b10135d240a449d14ee64cd65a49ad073`)
- **Source type:** `official`
- **Retrieved:** `2026-12-14`
- **Refresh due:** `2027-01-13`
- **Confidence:** `evidence-based`
- **Immutable local capture:** Catalogued as an optional external Linux Flatpak companion only while porting four pure-Rust caption QC rules natively into `vh-transcript` (`wiki/governance/video-repo-catalog.md` and `wiki/governance/licensing-matrix.md`).
- **Key claims:**
  - `SubtitleEdit/subtitleedit` (pinned HEAD `7222520b10135d240a449d14ee64cd65a49ad073`) uses mixed licensing across its codebase: MIT for the core, GPL-3.0 for plugins, and LGPL-3.0 for `libse`.
  - Video Hub Pro treats Subtitle Edit strictly as an optional external Linux Flatpak companion with zero .NET runtime bundled and zero GPL/LGPL code linked into workspace crates.
  - Four core caption QC rules are ported natively in pure Rust inside `vh-transcript`: characters-per-second (CPS) reading-speed bounds, maximum line length and two-line break checks, minimum and maximum cue duration limits, and overlapping-cue or gap validation.
