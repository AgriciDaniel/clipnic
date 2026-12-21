# Station: huashu-motion

Pinned engine: `~/.local/share/clipnic/engines/huashu-motion` (`om.js`, Node + GSAP + Chrome).

## Render example
Set the film canvas and timeline to the shot dimensions and duration. Set `FPS` to its frame rate.
```bash
HM="$HOME/.local/share/clipnic/engines/huashu-motion"
if [ ! -d "$HM" ]; then HM="$HOME/.local/share/video-hub-pro/engines/huashu-motion"; fi
OM="$HM/cli/om.js"
DIR="work/shots/<id>"

# Scaffold from empty folder (templates: blank, object-3d, keynote-ui, kinetic-type, etc.)
timeout 60 node "$OM" new "$DIR/src" --template blank < /dev/null
# Edit $DIR/src/index.html: set data-om-signature="off" on #film, wire window.__timelines['film']

# Preview layout and diagnose frame errors
timeout 60 node "$OM" check "$DIR/src" --json < /dev/null

# Render MP4
timeout 120 node "$OM" render "$DIR/src" --format mp4 --fps "$FPS" --silent --out "$DIR/clip.mp4" < /dev/null

# Alpha overlay WebM (optional; html/body/#film must have background: transparent)
timeout 120 node "$OM" render "$DIR/src" --transparent --format webm --fps "$FPS" --out "$DIR/overlay.webm" < /dev/null

# Production probes and decodes the clip. Repeat manually only to diagnose a failure.
```

## Sculta 3D GLB + Flagship PBR Look-Dev
For 3D product hardware shots built with [[Stations/sculta.md|Sculta]] ([[Workflows/WF-31-sculta-3d-asset-to-film|WF-31]]):
- Scaffold `--template object-3d`, copy the strict-verified `work/3d/<asset>/scene.glb` into `$DIR/src/assets/scene.glb`, and set `data-om-signature="off"` on `#film`.
- Load the local `.glb` via `OM3.gltf('assets/scene.glb')` (XHR/Blob wrapper for `file://`). Sculta exports Y-up in SI meters (`sculta_yup: true`), so normalize scale onto `y = 0` with `THREE.Box3` and wrap named parts (`getObjectByName`) in local pivots for moving-part animation.
- For flagship 4K (`3840x2160` at `30 fps`) or `1080p` (`60 fps`) product commercials (both fit inside the 300s Linux `--software` render budget; avoid full-screen 4K software DoF BokehPass), copy `studio-vault/assets/sculta-product-studio.js` into `vendor/` to enable the offline float-HDR studio softbox PMREM rig, procedural brushed-metal/anodized micro-roughness maps, grounded soft contact shadows, live OLED overlays, and `om sound` foley described in [[Stations/sculta.md|Stations/sculta.md]].

For alpha WebM diagnostics, put `-c:v libvpx-vp9` before `-i` so alpha (`yuva420p`) is decoded:
```bash
timeout 30 ffprobe -v error -c:v libvpx-vp9 -select_streams v:0 -count_frames \
  -show_entries stream=codec_name,width,height,pix_fmt,r_frame_rate,nb_read_frames,duration \
  -of csv=p=0 "$DIR/overlay.webm" < /dev/null
timeout 30 ffmpeg -v error -c:v libvpx-vp9 -i "$DIR/overlay.webm" -f null - < /dev/null
```

## Layout
- `work/shots/<id>/src/{index.html,vendor/,assets/}`
- `work/shots/<id>/clip.mp4` (and/or `overlay.webm`)

## Known Traps
- Never pass `--workers 2`: engine default (up to 8) is faster (40s vs 52s).
- `om new` omits `data-om-signature="off"`; add it to `<div id="film">` to hide the watermark (`clipnic huashu-motion new` sets it automatically).
- `om render --help` does not exist (it tries to render cwd); use `node "$OM" --help`.
- VP9 WebM alpha: without `-c:v libvpx-vp9` before `-i`, `ffprobe`/`ffmpeg` drops alpha (`yuv420p`). Stream `duration` reports `N/A`; rely on `nb_read_frames`.
- Licensing ban: never use `storytime` template or `runtime/clip/lib/toon.js`.
