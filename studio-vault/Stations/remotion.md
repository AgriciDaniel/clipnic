# Station: remotion

Local stack: Remotion v4 (`4.0.549` cached in `~/.local/share/pnpm/store/v11`) + React 19 + local Chrome (`~/.local/opt/chrome-stable/opt/google/chrome/chrome`).

## Render example
Set composition width, height and fps from the shot. Round duration in seconds times fps to the nearest frame.
```bash
DIR="$PWD/work/shots/<id>"
mkdir -p "$DIR/src"
# Write $DIR/package.json (deps: remotion ^4.0.0, @remotion/cli ^4.0.0, react ^19.0.0, react-dom ^19.0.0;
#   devDeps: @types/react ^19.0.0, typescript ^5.7.0; script: "typecheck": "tsc --noEmit")
# Write $DIR/tsconfig.json, $DIR/remotion.config.ts, $DIR/src/{index.ts,Root.tsx,Shot.tsx}
cat > "$DIR/pnpm-workspace.yaml" <<'EOF'
allowBuilds:
  esbuild: true
EOF

# Offline install from local pnpm store (no network or global installs)
cd "$DIR"
timeout 60 pnpm install --offline --store-dir "$HOME/.local/share/pnpm/store/v11" < /dev/null

# Typecheck + render using local Chrome (skips headless-shell download)
timeout 60 pnpm run typecheck < /dev/null
timeout 120 pnpm exec remotion render src/index.ts Shot "$DIR/clip.mp4" \
  --codec=h264 --pixel-format=yuv420p --crf=16 \
  --browser-executable="$HOME/.local/opt/chrome-stable/opt/google/chrome/chrome" < /dev/null

# Production probes and decodes the clip. Repeat manually only to diagnose a failure.
```

## Layout
- `work/shots/<id>/{package.json,pnpm-workspace.yaml,tsconfig.json,remotion.config.ts,src/{index.ts,Root.tsx,Shot.tsx}}`
- `work/shots/<id>/clip.mp4`

## Known Traps
- pnpm v12 fails with `ERR_PNPM_IGNORED_BUILDS` on `esbuild` unless `pnpm-workspace.yaml` has `allowBuilds:\n  esbuild: true` (`onlyBuiltDependencies` does not work on pnpm v12).
- Omit `--browser-executable` and Remotion downloads `chromium-headless-shell` from the internet; pass local Chrome for fully offline renders.
- `clipnic remotion new` scaffolds without `tsconfig.json`, `@remotion/cli`, or `node_modules`; add those or scaffold directly as above.
- Offline `--store-dir` works for `^4.0.0` (resolves cached `4.0.549`); pinning an uncached patch (e.g. `4.0.489`) fails with `ERR_PNPM_NO_OFFLINE_META`.
- Pure frame rendering: use `useCurrentFrame()`, clamp every `interpolate()`, pass `fps` to `spring()`, and use `<OffthreadVideo>` instead of `<video>`.
- Licence notice: Remotion is source-available; check `remotion.dev/license` for commercial team use.
