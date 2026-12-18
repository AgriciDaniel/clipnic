---
name: "scout-verifier"
category: "quality"
engine: "all"
status: "active"
updated: "2026-12-14"
description: "Adversarial verification gate: full ffmpeg decode, SHA-256 integrity, EBU R128 loudness, contact-sheet presence, Lens critic verdict, and preserved dissent."
---

# scout-verifier

Adversarial verification gate: full ffmpeg decode, SHA-256 integrity, EBU R128 loudness, contact-sheet presence, Lens critic verdict, and preserved dissent.

## Verification Checklist
1. Confirm `decoded_ok == true`, live SHA-256 rehash match, and zero leftover `.vh-stage-*` files.
2. Confirm stereo loudness `-14.0 +/- 0.3 LUFS` (`vh-score`), clean contact-sheet PNGs, and zero open high-severity annotations.
3. Confirm `Lens` blind Design Brain verdict is not `reject`; preserve any unresolved dissent verbatim in `PROJECT.md`.
