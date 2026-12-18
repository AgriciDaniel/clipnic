---
type: "note"
title: "Reanimate Haskell SVG and LaTeX Animation Engine (Opt-In)"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["engine", "reanimate-haskell", "haskell", "svg", "opt-in"]
---

# Reanimate Haskell SVG and LaTeX Animation Engine (Opt-In)

**Answer first:** `reanimate/reanimate` (BSD-3-Clause, src-17) is a Haskell programmatic SVG, LaTeX, and mathematical animation engine configured as **opt-in only**. Default to native Rust `FFrames` (`dmtrKovalenko/fframes`, MIT, src-04) for SVG and math motion graphics unless an explicit LaTeX equation morphing or Haskell combinator requirement justifies the sandboxed toolchain cost.

## Why Opt-In Only (src-17, src-04)
- **Toolchain footprint:** Installing GHC, Cabal, Hackage build caches, and a TeX/LaTeX distribution adds roughly 3 GB of disk overhead and slow cold builds on first compile.
- **Default Rust coverage:** [[wiki/engines/fframes]] (`dmtrKovalenko/fframes`, MIT, src-04) already handles high-speed `svgr!` SVG trees, compile-time SVG caching, shaders, and Vulkan/CPU rendering natively inside the Rust workspace with zero extra language runtimes.
- **When to opt in:** Enable `reanimate/reanimate` only when the brief explicitly requires TeX/LaTeX equation typesetting with smooth SVG path morphing or pure Haskell animation combinators (`Animation`, `parA`, `seqA`, `signalA`).

## Sandbox and Supply-Chain Boundaries
- Require explicit operator approval before installing GHC, Cabal, or LaTeX or activating the opt-in adapter.
- Run all Haskell compilation and frame rendering inside a strict sandbox using `bwrap` (Bubblewrap) or `podman --network=none` with stripped environment variables (`env_clear()`), read-only source mounts, and bounded execution timeouts so build hooks or TeX `\write18` shell escapes cannot reach the host or network.
- Pass every `.hs` and `.cabal` file through `vh-codefilm::scan_untrusted_source_tree` before building to block `System.Process`, `unsafePerformIO`, arbitrary FFI calls, custom `Setup.hs` execution hooks, or external network references.

## Licensing
- `reanimate/reanimate` carries a permissive BSD-3-Clause licence (src-17), compatible with commercial and personal deliverables when attribution notices are retained; audit third-party Hackage or TeX packages separately ([[wiki/governance/licensing-matrix]]).

## Related Notes
- [[wiki/engines/fframes]]
- [[wiki/governance/video-repo-catalog]]
- [[wiki/governance/licensing-matrix]]
