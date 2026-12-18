# Station: huashu-art

Pinned engine: `~/.local/share/clipnic/engines/huashu-art-motion` (`render.py`, Playwright Canvas + FFmpeg).

## Render example
Set `W`, `H` and `FPS` from the shot. Use the offline sandbox below for previews and renders. Choose still times inside the shot to judge composition.
```bash
HAM="$HOME/.local/share/clipnic/engines/huashu-art-motion"
PY="$HOME/.local/share/clipnic/venvs/huashu-suite/bin/python"
DIR="work/shots/<id>"

# Scaffold custom Open-Field project (exclude non-MIT rig_huashu.js and toon.js)
mkdir -p "$DIR/src/scenes" "$DIR/src/lib" "$DIR/stills"
cp "$HAM/scripts/engine/"{render.py,spec_assets.py,engine.js,transitions.js} "$DIR/src/"
cp "$HAM/scripts/engine/scenes/index.js" "$DIR/src/scenes/index.js"
for f in util.js paint.js brush.js render.js post.js medium.js motion.js camera.js; do
  cp "$HAM/scripts/engine/lib/$f" "$DIR/src/lib/$f"
done
# Write $DIR/src/index.html (keep #ui block), $DIR/src/eras.js (window.ERAS), $DIR/src/scenes/<era>.js

# Preview stills check
timeout 60 "$PY" "$DIR/src/render.py" --fps "$FPS" --width "$W" --height "$H" --stills 0.5,1.0 --out "$DIR/stills" < /dev/null

# Render MP4
timeout 120 "$PY" "$DIR/src/render.py" --fps "$FPS" --width "$W" --height "$H" --out "$DIR/clip.mp4" < /dev/null

# Production probes and decodes the clip. Repeat manually only to diagnose a failure.
```

Offline `bwrap --unshare-net --die-with-parent` requires `--ro-bind "$HOME/.local/share/uv" "$HOME/.local/share/uv"` (venv python symlinks into uv), `--ro-bind "$HOME/.local/share/clipnic"`, and `--ro-bind "$HOME/.cache/ms-playwright"`.

## Layout
- `work/shots/<id>/src/{index.html,eras.js,render.py,engine.js,transitions.js,lib/,scenes/}`
- `work/shots/<id>/stills/t*.png`, `work/shots/<id>/clip.mp4`

## Known Traps
- In `index.html` include `<div id="ui"><input id="scrub" ...><span id="tt"></span><button id="play"></button></div>` and `body.render #ui{display:none}`. Without it, `engine.js` throws `pageerror: Cannot set properties of null (setting 'max')` and hangs `render.py`.
- Set fps explicitly because full-film and spec modes have different defaults.
- Never copy `lib/rig_huashu.js`, `lib/toon.js`, or upstream `scenes/` character demos (non-MIT likeness ban).
- `eras.js` entries need `dur` (seconds) or `eighths`; each `id` must register `window.SCENES[id] = { draw(c, lt, t) }` in `scenes/<id>.js`.
