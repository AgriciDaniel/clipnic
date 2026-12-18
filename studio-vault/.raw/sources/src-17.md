# Source src-17: reanimate/reanimate BSD-3-Clause Haskell SVG and LaTeX Animation Engine

- **Origin:** `https://github.com/reanimate/reanimate` (official Haskell programmatic SVG and LaTeX animation engine)
- **Source type:** `official`
- **Retrieved:** `2026-12-14`
- **Refresh due:** `2027-01-13`
- **Confidence:** `evidence-based`
- **Immutable local capture:** Catalogued as an opt-in specialist mathematical and vector animation engine in Video Hub Pro (`wiki/engines/reanimate-haskell-svg.md` and `wiki/governance/video-repo-catalog.md`) with Rust FFrames as the default lightweight fallback.
- **Key claims:**
  - `reanimate/reanimate` is a BSD-3-Clause licensed Haskell library for deterministic programmatic SVG and LaTeX animations with high-precision vector interpolation and camera/morph primitives.
  - Its full toolchain (GHC, Cabal/Stack, TeX Live/LaTeX, Inkscape/Blender optional backends) carries roughly a 3 GB disk footprint, making it opt-in only rather than a base desktop dependency.
  - Projects that do not require native LaTeX math typesetting or Haskell SVG combinators should default to Rust FFrames (`src-04`) to keep build times and disk usage minimal.
