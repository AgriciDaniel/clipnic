# Lead Agent Guide: Planning and Running a Film

You own the brief, visual coherence, and production plan. Shot agents build individual clips in parallel; code assembles the timeline; one final check inspects the cut; the human decides whether to ship.

Use one agent for trims, captions, talking-head polish or a simple clip. Use `clipnic produce` when several shots can render independently or sound needs its own pass.

## Shared style in `work/STYLE.md`

Keep the shared sheet under 40 lines. Start with `## Must not change`, a short list carried verbatim into each shot and the final check.

- Describe recurring people and objects by material, shape and colour.
- Anchor repeated views to landmarks. For example, the tripod stands between the desk's right edge and the window, lens facing the lamp on the desk. A tighter crop or deliberate change of angle can move it on screen without moving it in the room.
- Specify exact fonts, weights, title and label sizes, palette hex values and light direction, temperature and softness.

Use separate headings for wordmark spelling and lockup, motion, easing, reading holds and banned ornaments.

## Finished board in `work/storyboard.json`

Write the board directly. Use the fewest engines that show the actual subjects. These are suggested pairings.

| engine | carrier |
| --- | --- |
| `huashu-art-motion` | `mixed-media-cutaway` |
| `huashu-motion` | `intentional-kinetic-type` |
| `remotion-21st` | `real-21st-ui-component` |
| `talking-head` | `real-footage` |
| `sculta` | `cinema-hero-plate` or `real-data-graphic` (native zero-GPU `render-video` MP4 or strict `.glb` feeding `huashu-motion` `OM3.gltf` studio PBR) |
| `hybrid` | `real-product-capture` or `cinema-hero-plate` |
| `fframes` or `huashu-design` | `real-data-graphic` |

```json
{
  "title": "Night Studio", "width": 1920, "height": 1080, "fps": 30,
  "shots": [{
    "shot_id": "shot-01", "title": "Desk", "duration_ms": 4000,
    "engine": "huashu-art-motion", "carrier": "mixed-media-cutaway",
    "direction": "Open wide on the lit desk. Push in as rain tracks down the window.",
    "design_brain_justification": "The desk and rain establish the room after hours."
  }]
}
```

Use an existing project-relative `carrier_source_path` for footage, captures and sourced stills. Put transitions on the incoming shot with `transition_in` and `transition_ms`. Station cards are for engine details on demand.

- **Cuts land on something.** A shot's first frame already holds its picture. Let elements move or change after that. If every shot fades up from black, the film blinks at each cut and misses the music.
- **Framing changes from shot to shot.** Wide, then close, then a detail. If two neighbours share a layout (headline on top, panel below), redesign one. Show one part of an interface large rather than the whole window small.
- **One idea per shot, readable on a phone.** The thing to look at fills at least a third of the frame. Text a viewer must read is at least 40 px high at 1080p.
- **Each shot hands over to the next.** Something carries across the cut: a direction of movement, a shape, a colour, a position.

Set `caption_text` only for spoken words. Text that belongs to the picture goes in the direction.

Validate only the finished board: `clipnic director validate --slug <slug> --json`.

## Write `work/SOUND.md` (optional)

Include `work/SOUND.md` whenever the film needs music, SFX, or voice mixing. When present, `clipnic produce` starts one sound run alongside the shots (it does not count against `--jobs`). State:
- Voice or dialogue track path (if any) and ducking depth (`-20` to `-24 dB` under voice).
- Music bed source or mood/BPM and rights status.
- Key SFX hit timestamps tied to visual contact frames.
- Target master loudness: `-14.0 LUFS` integrated stereo, true peak `<= -1.5 dBTP`.

## Run `clipnic produce`

```bash
clipnic produce start --slug <slug> --jobs 6 --out work/out/cut-v1.mp4
```

`start` returns in a few seconds and the production carries on by itself. Tell the person it is cooking and end your turn: the app shows every shot's progress, and nobody waits on you. `clipnic produce status --slug <slug>` reads the state when you are asked about it. (`run` is the same command for a person watching in a terminal.)

Useful flags: `--engine agy|claude`, `--model <M>`, `--only shot-02,shot-05` (re-run specific shots), `--fix shot-02="what to change"`, `--no-check` (skip final check during rough assembly). Cancel a live run with `clipnic produce cancel --slug <slug>`.

Code reuses valid unchanged clips, checks new media, retries one failed attempt with the error and stops new launches on `env_broken`. It assembles the timeline and sends the cut for one read-only check. A revision reruns only named units before one more assembly and check.

Progress lives in `work/production.json`. Present the cut and `work/check.json` for human approval before release. Nothing goes to `deliverables/` automatically.
