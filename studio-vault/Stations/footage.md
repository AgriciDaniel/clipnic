# Station: Footage (Recordings and Stills)

Turn screen recordings, talking heads, or stills into one exact-spec shot clip (`yuv420p` H.264 MP4, exact `WxH`, `FPS`, duration within 100 ms).

## Layout and Output Contract
- Workspace: `work/shots/<shot_id>/`
- Output clip: `work/shots/<shot_id>/clip.mp4`

## Commands (always pass `< /dev/null` and `timeout`)

Set `W`, `H`, `FPS` and `SECONDS_CLIP` from the shot, and `FRAMES` to the rounded product of seconds and fps.

Normalize screen recording or talking head (clean cover crop, 48 kHz stereo):
```bash
timeout 30 ffmpeg -hide_banner -loglevel error -y -ss 0.5 -t "$SECONDS_CLIP" -i src/screen.mp4 \
  -vf "fps=$FPS,scale=$W:$H:force_original_aspect_ratio=increase:flags=lanczos,crop=$W:$H,setsar=1" \
  -c:v libx264 -preset medium -crf 18 -pix_fmt yuv420p -r "$FPS" -t "$SECONDS_CLIP" \
  -c:a aac -ar 48000 -ac 2 -b:a 192k -movflags +faststart \
  work/shots/<shot_id>/clip.mp4 < /dev/null
```
For UI captures where cropping cuts off chrome, swap `scale+crop` for letterbox pad:
`scale=$W:$H:force_original_aspect_ratio=decrease:flags=lanczos,pad=$W:$H:(ow-iw)/2:(oh-ih)/2:color=#0B0D10,setsar=1`

Still with a slow push in:
```bash
timeout 30 ffmpeg -hide_banner -loglevel error -y -loop 1 -i src/still.png \
  -vf "scale=$((2*W)):$((2*H)):force_original_aspect_ratio=increase:flags=lanczos,crop=$((2*W)):$((2*H)),setsar=1,zoompan=z='min(zoom+0.0008,1.10)':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=$FRAMES:s=${W}x${H}:fps=$FPS,format=yuv420p,setsar=1" \
  -frames:v "$FRAMES" -c:v libx264 -preset medium -crf 18 -pix_fmt yuv420p -an -movflags +faststart \
  work/shots/<shot_id>/clip.mp4 < /dev/null
```

Optional VP9 alpha overlay composite:
```bash
timeout 30 ffmpeg -hide_banner -loglevel error -y -i base.mp4 -c:v libvpx-vp9 -i overlay.webm \
  -filter_complex "[0:v][1:v]overlay=eof_action=pass:format=auto[v]" -map "[v]" -map 0:a? \
  -c:v libx264 -preset medium -crf 18 -pix_fmt yuv420p -r "$FPS" -c:a copy -movflags +faststart \
  work/shots/<shot_id>/clip.mp4 < /dev/null
```

Only to diagnose a rejected clip (production probes and decodes it):
```bash
timeout 30 ffmpeg -v error -i work/shots/<shot_id>/clip.mp4 -f null - < /dev/null
timeout 15 ffprobe -v error -select_streams v:0 -show_entries stream=width,height,r_frame_rate,pix_fmt,nb_frames -show_entries format=duration -of compact=p=0 work/shots/<shot_id>/clip.mp4 < /dev/null
```

## Known Traps
- Always close stdin (`< /dev/null`) on `ffmpeg`/`ffprobe`; under `timeout` in a TTY, stdin reads stop the process group.
- Never omit `-c:v libvpx-vp9` before a VP9 alpha `.webm` input; default decoder drops alpha.
- Use `overlay=eof_action=pass` instead of `shortest=1` if the overlay is shorter than the base clip.
- Cover-scale and crop to twice the target dimensions before `zoompan` to avoid distortion and jitter.
- Never auto-promote clips to `deliverables/`; only write inside `work/shots/<shot_id>/`.
