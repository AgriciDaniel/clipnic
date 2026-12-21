# Station: sculta

Use the external Sculta v0.4.7 CLI (src-32) for watertight parametric 3D product models and zero-GPU animated 3D clips. Run from the project root with a fresh asset directory.

## Path 1: Native animated 3D MP4 (zero GPU)

For engineering explainers, mechanical cutouts, or fast 3D turntable shots without WebGL, render directly via Clipnic (`clipnic sculta render-video` or MCP `studio_media_tool` with `action="sculta", sculta_action="render_video"`). Clipnic injects normalized time `t` (`0..1`), `frame`, and `fps` when not already defined, auto-frames the camera (`hero_arc`, `orbit`, `dolly_in`, `elevate`, `static`), exports `scene.glb` and `preview.png`, and encodes a silent BT.709 H.264 `yuv420p +faststart` `clip.mp4` (`duration * fps <= 600` frames max, `12..=60 fps`, `256..=1920 x 256..=1080`, requires FFmpeg `libx264`, overall job bounded by `--timeout`):

```bash
clipnic sculta render-video model.pipe --project my-film --name gears \
  --unit mm --motion hero_arc --duration 3.0 --fps 30 --width 1280 --height 720
```

## Path 2: Static GLB for studio PBR film

```bash
set -eu
S="$HOME/.local/share/clipnic/engines/sculta/bin/sculta"
if [ ! -x "$S" ]; then S=$(command -v sculta); fi
test "$(timeout 5 "$S" --version)" = "sculta 0.4.7"
mkdir -p work/3d/plinth
cd work/3d/plinth
echo 'base = box(0.3,0.2,0.04) | bevel(top_rim,0.005,segs=4)' > script.sculta
timeout 30 "$S" lint --no-fs --strict --json script.sculta > lint.json
timeout 60 "$S" eval --no-fs --strict --scene --out scene.glb --render preview.png --view quad --draw blueprint.svg script.sculta
timeout 30 "$S" inspect --json scene.glb > inspect.json
```

## Layout and review

Keep source, reports, clips, and exports together under `work/3d/<asset>/` (`script.sculta`, `scene.glb`, `preview.png`, `blueprint.svg`, `clip.mp4`). Check `lint.json` `findings` for part intersections or floating gaps, inspect dimensions (GLB exports Y-up in SI meters with named nodes), and review all four views in `preview.png` with `studio_look_at_shot` before passing `scene.glb` to [[Workflows/WF-31-sculta-3d-asset-to-film.md|WF-31]].

## Flagship 4K Studio Look-Dev Preset

When upgrading a Sculta `.glb` into a flagship commercial inside `huashu-motion`:
1. Scaffold `--template object-3d`, copy `work/3d/<asset>/scene.glb` to `assets/scene.glb`, and copy `studio-vault/assets/sculta-product-studio.js` to `vendor/sculta-product-studio.js`.
2. Choose `data-width="3840" data-height="2160"` at `--fps 30` (native 4K UHD) or `1920x1080` at `--fps 60` (verified for 3 to 5s clips inside the 300s Linux `--software` sandbox timeout; split longer sequences per shot or use 1080p30; avoid full-screen `dof` BokehPass in software WebGL at 4K), and set `data-om-signature="off"` on `#film`.
3. Call `ScultaStudio.installHdrStudioEnv(stage)` (true FloatType HDR studio softbox PMREM), `ScultaStudio.mountGlb(stage, 'assets/scene.glb')` (auto-scales Y-up meters, seats on `y = 0`, adds grounded contact shadow and brushed/anodized/glass micro-PBR maps, provides `wrapPivot` and `attachScreenOnNode`), declare `OM.music({ product: 'hardware', style: 'cinematic' })` + `OM.sfx(...)`, and run `om sound` before rendering.

## Known traps

- Without `--scene`, only the last result exports. Use `sculta spec --topic scene` to check grouping.
- Stop on any nonzero exit. Fix geometry on exit 3 and repeat in a fresh directory. Never relax strict mode to ship.
- Use external processes only. The .blend bridge stays disabled. See [[wiki/engines/sculta]] for routing.
