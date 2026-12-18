# Station: Sound (Bed, SFX, and Loudness Master)

Build and master the project audio bed + SFX to 48 kHz stereo PCM at `-14.0 LUFS` integrated loudness and `<= -1.5 dBTP` true peak.

## Mix example

Source SFX (reuse local vetted library first, then offline procedural `earshot`):
```bash
timeout 15 clipnic audio sounds-list --json < /dev/null
timeout 30 clipnic audio earshot make --prompt "soft UI whoosh" --out work/shots/_sound/sfx.wav --variations 1 --json < /dev/null
```

Mix bed + timed SFX hit (e.g. at 2000 ms) into stereo 48 kHz premaster (`normalize=0` preserves gain):
```bash
timeout 30 ffmpeg -hide_banner -loglevel error -y -i bed.wav -i work/shots/_sound/sfx.wav \
  -filter_complex "[0:a]volume=0.8[b];[1:a]aresample=48000,aformat=channel_layouts=stereo,adelay=2000|2000,volume=0.7[s];[b][s]amix=inputs=2:duration=first:normalize=0[m]" \
  -map "[m]" -ar 48000 -ac 2 -c:a pcm_s16le work/shots/_sound/premaster.wav < /dev/null
```

Two-pass EBU R128 `loudnorm` master (`-14 LUFS`, `-1.5 dBTP`):
```bash
timeout 30 ffmpeg -hide_banner -i work/shots/_sound/premaster.wav \
  -af "loudnorm=I=-14:TP=-1.5:LRA=11:print_format=json" -f null - < /dev/null 2> work/shots/_sound/ln.log
sed -n '/^{/,/^}/p' work/shots/_sound/ln.log > work/shots/_sound/ln.json
LN_ARGS=$(python3 -c "import json; d=json.load(open('work/shots/_sound/ln.json')); print(f\"measured_I={d['input_i']}:measured_TP={d['input_tp']}:measured_LRA={d['input_lra']}:measured_thresh={d['input_thresh']}:offset={d['target_offset']}\")")
timeout 30 ffmpeg -hide_banner -loglevel error -y -i work/shots/_sound/premaster.wav \
  -af "loudnorm=I=-14:TP=-1.5:LRA=11:${LN_ARGS}:linear=true" \
  -ar 48000 -ac 2 -c:a pcm_s16le work/shots/_sound/mix.wav < /dev/null
```

Optional diagnostics for unexpected loudness (`ebur128`) and format (`ffprobe`):
```bash
timeout 30 ffmpeg -hide_banner -nostats -i work/shots/_sound/mix.wav -af ebur128=peak=true -f null - < /dev/null 2>&1 | tail -n 12
timeout 15 ffprobe -v error -select_streams a:0 -show_entries stream=codec_name,sample_rate,channels -show_entries format=duration -of compact=p=0 work/shots/_sound/mix.wav < /dev/null
```

## Known Traps
- Always close stdin (`< /dev/null`) on `ffmpeg`/`ffprobe` and `clipnic` calls under `timeout`.
- `clipnic audio earshot make --out` requires an allowed extension (`.wav`, `.flac`, `.ogg`, `.mp3`, `.m4a`, `.webm`); bare paths fail.
- `earshot describe` is not installed (`listen_ready: false`); rely on `clipnic audio earshot make` JSON metrics + `ebur128`.
- Never omit `normalize=0` on `amix` or ffmpeg will divide every input by stream count.
- Keep true peak `<= -1.5 dBTP` in WAV so downstream AAC encoding stays strictly `< -1.0 dBTP`.
- Never auto-promote files to `deliverables/`; only write inside `work/shots/_sound/`.
