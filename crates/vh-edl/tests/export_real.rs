//! Real ffmpeg renders of ordinary edits through the app's own export function.
//!
//! Every test synthesizes small clips with `testsrc2`, renders them with
//! `compile_timeline_and_render_in_project`, and checks the real output file: exit status,
//! duration, loudness and pixel colour.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use vh_core::ConfinedPath;
use vh_edl::{
    ExportOptions, ExportPresetKind, compile_timeline_and_render_in_project,
    compile_timeline_graph_with_probe,
};
use vh_timeline::{OverlayClip, OverlayKind, ProjectTimeline, TransitionKind, VideoTrackClip};

fn run_ffmpeg(args: &[&str], out: &Path) {
    let st = Command::new("ffmpeg")
        .args(["-nostdin", "-y", "-v", "error"])
        .args(args)
        .arg(out)
        .stdin(Stdio::null())
        .status()
        .expect("spawn ffmpeg");
    assert!(
        st.success(),
        "ffmpeg failed to synthesize {}",
        out.display()
    );
}

/// testsrc2 video plus a sine tone at `-20 dB`, H.264 + AAC.
fn synth_clip(dir: &Path, name: &str, size: &str, rate: u32, dur: f64, freq: u32) -> PathBuf {
    let out = dir.join(name);
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=duration={dur}:size={size}:rate={rate}"),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={freq}:duration={dur}:sample_rate=44100"),
            "-af",
            "volume=-20dB",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ],
        &out,
    );
    out
}

fn synth_silent_clip(dir: &Path, name: &str, dur: f64) -> PathBuf {
    let out = dir.join(name);
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=duration={dur}:size=320x240:rate=25"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ],
        &out,
    );
    out
}

fn synth_still(dir: &Path, name: &str) -> PathBuf {
    let out = dir.join(name);
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=401x301",
            "-frames:v",
            "1",
        ],
        &out,
    );
    out
}

fn clip(
    path: &Path,
    dur_ms: u64,
    transition: TransitionKind,
    transition_ms: u64,
) -> VideoTrackClip {
    let mut c = VideoTrackClip::new(path.to_path_buf(), "c".into(), dur_ms);
    c.transition_in = transition;
    c.transition_ms = transition_ms;
    c
}

fn render(dir: &Path, timeline: &ProjectTimeline, out_name: &str) -> PathBuf {
    render_with_probe(dir, timeline, out_name).0
}

/// Renders and also returns the probe JSON the export hands back.
fn render_with_probe(
    dir: &Path,
    timeline: &ProjectTimeline,
    out_name: &str,
) -> (PathBuf, serde_json::Value) {
    let dest = ConfinedPath::new(dir, Path::new(out_name)).expect("dest");
    let opts = ExportOptions {
        preset: ExportPresetKind::Youtube1080pFast,
        use_nvenc: false,
        burn_captions_ass: None,
    };
    let (_sha, probe) = compile_timeline_and_render_in_project(timeline, dir, &dest, &opts, |_| {})
        .unwrap_or_else(|e| panic!("render {out_name} failed: {e}"));
    let probe = serde_json::from_str(&probe).expect("probe json");
    (dest.as_path().to_path_buf(), probe)
}

fn probe_duration(path: &Path) -> f64 {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .expect("ffprobe");
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .expect("duration")
}

fn assert_duration(path: &Path, expected: f64) {
    let got = probe_duration(path);
    assert!(
        (got - expected).abs() < 0.12,
        "{}: expected duration {expected:.3}s, got {got:.3}s",
        path.display()
    );
}

/// Average (R, G, B) of a crop of one decoded frame.
fn sample_rgb(path: &Path, at: &str, crop: &str) -> (f64, f64, f64) {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", at, "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            crop,
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("ffmpeg sample");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let px = out.stdout.len() / 3;
    assert!(px > 0);
    let mut sum = [0u64; 3];
    for chunk in out.stdout.as_chunks::<3>().0 {
        for (s, &b) in sum.iter_mut().zip(chunk) {
            *s += u64::from(b);
        }
    }
    let n = px as f64;
    (sum[0] as f64 / n, sum[1] as f64 / n, sum[2] as f64 / n)
}

/// Integrated loudness (LUFS) and true peak (dBTP) of the file's audio, measured by ebur128.
fn measure_loudness(path: &Path) -> (f64, f64) {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-nostats", "-i"])
        .arg(path)
        .args(["-map", "0:a", "-af", "ebur128=peak=true", "-f", "null", "-"])
        .stdin(Stdio::null())
        .output()
        .expect("ffmpeg ebur128");
    assert!(out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    let summary = &err[err.rfind("Summary:").expect("ebur128 summary")..];
    let grab = |key: &str| -> f64 {
        let at = summary.find(key).expect(key) + key.len();
        summary[at..]
            .split_whitespace()
            .next()
            .expect("value")
            .parse()
            .expect("number")
    };
    (grab("I:"), grab("Peak:"))
}

#[test]
fn cut_then_fade_renders() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let a = synth_clip(dir, "a.mp4", "640x360", 30, 1.2, 330);
    let b = synth_clip(dir, "b.mp4", "640x360", 30, 1.2, 440);
    let c = synth_clip(dir, "c.mp4", "640x360", 30, 1.2, 550);
    let tl = ProjectTimeline {
        video_clips: vec![
            clip(&a, 1_000, TransitionKind::Cut, 0),
            clip(&b, 1_000, TransitionKind::Cut, 0),
            clip(&c, 1_000, TransitionKind::Fade, 300),
        ],
        ..ProjectTimeline::default()
    };
    let out = render(dir, &tl, "cut-fade.mp4");
    assert_duration(&out, 2.7);
}

#[test]
fn fade_cut_fade_renders() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let a = synth_clip(dir, "a.mp4", "640x360", 30, 1.2, 330);
    let b = synth_clip(dir, "b.mp4", "640x360", 24, 1.2, 440);
    let c = synth_clip(dir, "c.mp4", "640x360", 30, 1.2, 550);
    let e = synth_clip(dir, "e.mp4", "640x360", 25, 1.2, 660);
    let tl = ProjectTimeline {
        video_clips: vec![
            clip(&a, 1_000, TransitionKind::Cut, 0),
            clip(&b, 1_000, TransitionKind::Fade, 300),
            clip(&c, 1_000, TransitionKind::Cut, 0),
            clip(&e, 1_000, TransitionKind::Fade, 300),
        ],
        ..ProjectTimeline::default()
    };
    let out = render(dir, &tl, "fade-cut-fade.mp4");
    assert_duration(&out, 3.4);
}

/// Six clips: mixed sizes and frame rates, a still image, a clip without audio, and every
/// kind of join (cut, fade, cut, dissolve, cut). Also the final master loudness target.
#[test]
fn six_clip_mix_renders_and_masters_to_minus_14_lufs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let a = synth_clip(dir, "a.mp4", "640x360", 30, 1.5, 330);
    let b = synth_clip(dir, "b.mp4", "320x240", 24, 1.5, 440);
    let still = synth_still(dir, "still.png");
    let silent = synth_silent_clip(dir, "silent.mp4", 1.5);
    let e = synth_clip(dir, "e.mp4", "1280x720", 60, 1.5, 660);
    let f = synth_clip(dir, "f.mp4", "640x480", 25, 1.5, 770);
    let tl = ProjectTimeline {
        fps: 30,
        video_clips: vec![
            clip(&a, 1_000, TransitionKind::Cut, 0),
            clip(&b, 1_000, TransitionKind::Fade, 250),
            clip(&still, 1_000, TransitionKind::Cut, 0),
            clip(&silent, 1_000, TransitionKind::Dissolve, 250),
            clip(&e, 1_000, TransitionKind::Cut, 0),
            clip(&f, 1_000, TransitionKind::Fade, 250),
        ],
        ..ProjectTimeline::default()
    };
    let out = render(dir, &tl, "six-mix.mp4");
    assert_duration(&out, 6.0 - 0.75);
    let (lufs, tp) = measure_loudness(&out);
    eprintln!("six-clip master: {lufs} LUFS integrated, {tp} dBTP true peak");
    assert!(
        (lufs + 14.0).abs() <= 1.0,
        "integrated loudness {lufs} LUFS, want -14 +-1"
    );
    assert!(tp <= -1.5, "true peak {tp} dBTP, want <= -1.5");
}

/// Every frame rate the timeline can hold (1..=120, rendered clamped to 24..=60) must give a
/// graph that ffmpeg accepts for cut, then fade, then cut, then fade.
#[test]
fn cut_fade_graph_runs_at_every_timeline_fps() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let a = synth_clip(dir, "a.mp4", "160x120", 30, 0.6, 330);
    let b = synth_clip(dir, "b.mp4", "160x120", 25, 0.6, 440);
    let mut fps_list: Vec<u32> = (24..=60).collect();
    fps_list.extend([1, 23, 61, 120]);
    let run_one = |fps: u32| -> Result<(), String> {
        let tl = ProjectTimeline {
            fps,
            video_clips: vec![
                clip(&a, 500, TransitionKind::Cut, 0),
                clip(&b, 500, TransitionKind::Cut, 0),
                clip(&a, 500, TransitionKind::Fade, 200),
                clip(&b, 500, TransitionKind::Cut, 0),
                clip(&a, 500, TransitionKind::WipeLeft, 200),
            ],
            ..ProjectTimeline::default()
        };
        let g = compile_timeline_graph_with_probe(&tl, &[true; 5], &ExportOptions::default())
            .map_err(|e| format!("fps {fps}: graph: {e}"))?;
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-nostdin", "-v", "error", "-threads", "2"]);
        for input in &g.clip_inputs {
            if let Some((seek, read)) = input.window {
                cmd.args(["-ss", &format!("{seek:.3}"), "-t", &format!("{read:.3}")]);
            }
            cmd.arg("-i").arg(&input.path);
        }
        let out = cmd
            .args(["-filter_complex", &g.filter_complex])
            .args([
                "-map",
                &g.video_map,
                "-map",
                &g.audio_map,
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("fps {fps}: spawn: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "fps {fps}: {}",
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    };
    let failures: Vec<String> = fps_list
        .chunks(8)
        .flat_map(|chunk| {
            std::thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|&fps| scope.spawn(move || run_one(fps)))
                    .collect();
                handles
                    .into_iter()
                    .filter_map(|h| h.join().expect("join").err())
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A transparent overlay over a white base: the transparent area must stay white and the
/// opaque box must show its own colour.
fn assert_alpha_overlay_composites(overlay_name: &str, encode: &[&str]) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let base = dir.join("white.mp4");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=640x360:r=30:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ],
        &base,
    );
    // 1920x1080 overlay: fully transparent black, with an opaque blue box on the left half.
    let ov = dir.join(overlay_name);
    let mut args = vec![
        "-f",
        "lavfi",
        "-i",
        "color=c=black@0.0:s=1920x1080:r=30:d=2,format=rgba,drawbox=x=0:y=0:w=960:h=1080:color=blue@1.0:t=fill:replace=1",
    ];
    args.extend_from_slice(encode);
    run_ffmpeg(&args, &ov);

    let tl = ProjectTimeline {
        video_clips: vec![VideoTrackClip::new(base, "base".into(), 2_000)],
        overlays: vec![OverlayClip {
            overlay_id: "ov".into(),
            kind: OverlayKind::VideoPip,
            source_or_text: ov.to_string_lossy().into_owned(),
            start_ms: 0,
            duration_ms: 2_000,
            x_norm: 0.0,
            y_norm: 0.0,
            scale: 1.0,
            opacity: 1.0,
        }],
        ..ProjectTimeline::default()
    };
    let out = render(dir, &tl, "alpha.mp4");
    assert_duration(&out, 2.0);
    let (r, g, b) = sample_rgb(&out, "1.0", "crop=200:200:1500:400");
    assert!(
        r > 200.0 && g > 200.0 && b > 200.0,
        "{overlay_name}: transparent area must show the white base, got rgb({r:.0},{g:.0},{b:.0})"
    );
    let (r, g, b) = sample_rgb(&out, "1.0", "crop=200:200:300:400");
    assert!(
        b > 180.0 && r < 60.0 && g < 60.0,
        "{overlay_name}: opaque box must be blue, got rgb({r:.0},{g:.0},{b:.0})"
    );
}

#[test]
fn vp9_webm_alpha_overlay_stays_transparent() {
    assert_alpha_overlay_composites(
        "overlay.webm",
        &[
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-b:v",
            "1M",
        ],
    );
}

/// Matroska tools and `-metadata:s:v:0 alpha_mode=1` write the tag as `ALPHA_MODE`.
#[test]
fn vp9_alpha_overlay_with_upper_case_tag_stays_transparent() {
    assert_alpha_overlay_composites(
        "overlay-upper.webm",
        &[
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-b:v",
            "1M",
            "-metadata:s:v:0",
            "alpha_mode=1",
        ],
    );
}

#[test]
fn vp8_webm_alpha_overlay_stays_transparent() {
    assert_alpha_overlay_composites(
        "overlay-vp8.webm",
        &[
            "-c:v",
            "libvpx",
            "-pix_fmt",
            "yuva420p",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-b:v",
            "1M",
            "-auto-alt-ref",
            "0",
        ],
    );
}

#[test]
fn prores_4444_alpha_overlay_stays_transparent() {
    assert_alpha_overlay_composites(
        "overlay.mov",
        &[
            "-c:v",
            "prores_ks",
            "-profile:v",
            "4444",
            "-pix_fmt",
            "yuva444p10le",
        ],
    );
}

/// A VP9 alpha file used as a main clip must decode through libvpx (alpha present) and still
/// render as an ordinary opaque clip at full length.
#[test]
fn vp9_alpha_webm_as_main_clip_renders() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let ov = dir.join("main.webm");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=black@0.0:s=320x240:r=30:d=1.5,format=rgba,drawbox=x=0:y=0:w=160:h=240:color=blue@1.0:t=fill:replace=1",
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
        ],
        &ov,
    );
    let a = synth_clip(dir, "a.mp4", "320x240", 30, 1.5, 330);
    let tl = ProjectTimeline {
        video_clips: vec![
            clip(&a, 1_000, TransitionKind::Cut, 0),
            clip(&ov, 1_000, TransitionKind::Fade, 300),
        ],
        ..ProjectTimeline::default()
    };
    let out = render(dir, &tl, "alpha-main.mp4");
    assert_duration(&out, 1.7);
}

/// Percussive audio with a high crest factor: a single linear gain to -14 LUFS would push peaks
/// past the ceiling. The linear master keeps the true peak at or below -1.5 and never goes louder
/// than -14 LUFS; it lands quieter, by as much as the peaks demand.
#[test]
fn peaky_audio_masters_within_true_peak_ceiling() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let hits = dir.join("hits.mp4");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=4:size=320x240:rate=30",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.95*sin(2*PI*90*t)*exp(-40*mod(t\\,0.5))+0.02*sin(2*PI*1000*t):s=48000:d=4",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "256k",
            "-shortest",
        ],
        &hits,
    );
    let tl = ProjectTimeline {
        video_clips: vec![
            clip(&hits, 2_000, TransitionKind::Cut, 0),
            clip(&hits, 2_000, TransitionKind::Fade, 300),
        ],
        ..ProjectTimeline::default()
    };
    let out = render(dir, &tl, "peaky.mp4");
    assert_duration(&out, 3.7);
    let (lufs, tp) = measure_loudness(&out);
    eprintln!("peaky master: {lufs} LUFS integrated, {tp} dBTP true peak");
    assert!(
        lufs <= -13.0,
        "integrated loudness {lufs} LUFS, must not exceed -14 +1"
    );
    // The original one-pass export gave this clip -17.1 LUFS; never come out quieter.
    assert!(
        lufs >= -17.1,
        "{lufs} LUFS is quieter than the original export (-17.1)"
    );
    assert!(tp <= -1.5, "true peak {tp} dBTP, want <= -1.5");
}

const SPEECH_TEXT: &str = "Hello and welcome back. Today I will show you how this tool works, \
step by step. First we open the project, then we pick the clips, and we cut the parts we do \
not need. Finally we export the film and check the sound before we publish it.";

/// espeak-ng speech, shaped by `audio_filter`, muxed under testsrc2 video. `None` when
/// espeak-ng is not installed.
fn synth_speech_clip(
    dir: &Path,
    name: &str,
    audio_filter: &str,
    plosive_pops: bool,
) -> Option<(PathBuf, f64)> {
    let wav = dir.join(format!("{name}.wav"));
    let spoke = Command::new("espeak-ng")
        .arg("-w")
        .arg(&wav)
        .arg(SPEECH_TEXT)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|st| st.success());
    if !spoke {
        eprintln!("espeak-ng not available; skipping {name}");
        return None;
    }
    let mov = dir.join(format!("{name}.mov"));
    let wav_s = wav.to_string_lossy().into_owned();
    // Plosive pops: short low thumps every 1.3 s, far above the voice, like a close mic.
    let pops = "aevalsrc=0.9*exp(-200*mod(t\\,1.3))*sin(2*PI*120*t):s=48000:d=30";
    let audio_graph = if plosive_pops {
        format!(
            "[1:a]aresample=48000,{audio_filter}[s];[2:a]volume=0dB[p];[s][p]amix=inputs=2:duration=first:normalize=0[a]"
        )
    } else {
        format!("[1:a]aresample=48000,{audio_filter}[a]")
    };
    let mut args = vec![
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=30:size=320x240:rate=30",
        "-i",
        &wav_s,
    ];
    if plosive_pops {
        args.extend(["-f", "lavfi", "-i", pops]);
    }
    args.extend([
        "-filter_complex",
        &audio_graph,
        "-map",
        "0:v",
        "-map",
        "[a]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "pcm_s16le",
        "-shortest",
    ]);
    run_ffmpeg(&args, &mov);
    let dur = probe_duration(&mov);
    Some((mov, dur))
}

/// Shaped noise bursts at syllable rate with sharp onsets, a speech stand-in that needs no
/// speech synthesizer.
fn synth_burst_clip(dir: &Path, name: &str, peak_boost: &str) -> PathBuf {
    let out = dir.join(name);
    let env = format!(
        "volume='if(lt(mod(t\\,0.23)\\,0.17)\\,exp(-14*mod(t\\,0.23))*(1+{peak_boost}*lt(mod(t\\,1.3)\\,0.004))\\,0.03)':eval=frame"
    );
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=12:size=320x240:rate=30",
            "-f",
            "lavfi",
            "-i",
            "anoisesrc=seed=271828:c=pink:a=0.5:d=12:r=48000,highpass=f=120,lowpass=f=5000",
            "-af",
            &format!("{env},volume=-12dB"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "pcm_s16le",
            "-shortest",
        ],
        &out,
    );
    out
}

fn master_report(probe: &serde_json::Value) -> String {
    probe
        .get("vh_master_loudness")
        .map_or_else(|| "none".to_owned(), ToString::to_string)
}

fn assert_on_target(label: &str, out: &Path, probe: &serde_json::Value) {
    let (lufs, tp) = measure_loudness(out);
    eprintln!(
        "{label}: {lufs} LUFS, {tp} dBTP, report {}",
        master_report(probe)
    );
    assert!(
        (lufs + 14.0).abs() <= 0.5,
        "{label}: {lufs} LUFS, want -14 +-0.5"
    );
    assert!(tp <= -1.5, "{label}: true peak {tp} dBTP, want <= -1.5");
}

/// Speech with a moderate crest (lightly compressed, like a cleaned voice track) needs a few dB
/// of limiting: it must land on -14 LUFS within 0.5 and at or below -1.5 dBTP after AAC.
#[test]
fn speech_needing_some_limiting_lands_on_target() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let Some((speech, dur)) = synth_speech_clip(
        dir,
        "speech-moderate",
        "acompressor=threshold=-24dB:ratio=2.5:attack=5:release=80,volume=-12dB",
        false,
    ) else {
        return;
    };
    let ms = (dur * 1000.0) as u64 - 50;
    let tl = ProjectTimeline {
        video_clips: vec![clip(&speech, ms, TransitionKind::Cut, 0)],
        ..ProjectTimeline::default()
    };
    let (out, probe) = render_with_probe(dir, &tl, "speech-moderate-out.mp4");
    assert_on_target("speech moderate", &out, &probe);
    assert_eq!(probe["vh_master_loudness"]["mode"], "limited");
}

/// Raw peaky speech (synthetic voice plus plosive pops) would need far more than 8 dB of
/// limiting: the master switches to dynamic loudnorm with the limiter only as the ceiling, stays
/// under the peak ceiling, says so in the result, and is never quieter than the original
/// one-pass export gave this material (-17.3 LUFS).
#[test]
fn raw_peaky_speech_goes_dynamic_and_is_not_quieter_than_before() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let Some((speech, dur)) = synth_speech_clip(dir, "speech-peaky", "volume=-14dB", true) else {
        return;
    };
    let ms = (dur * 1000.0) as u64 - 50;
    let tl = ProjectTimeline {
        video_clips: vec![clip(&speech, ms, TransitionKind::Cut, 0)],
        ..ProjectTimeline::default()
    };
    let (out, probe) = render_with_probe(dir, &tl, "speech-peaky-out.mp4");
    let (lufs, tp) = measure_loudness(&out);
    eprintln!(
        "speech peaky: {lufs} LUFS, {tp} dBTP, report {}",
        master_report(&probe)
    );
    assert!(tp <= -1.5, "true peak {tp} dBTP, want <= -1.5");
    assert_eq!(probe["vh_master_loudness"]["mode"], "dynamic");
    assert!(
        lufs >= -17.3,
        "{lufs} LUFS is quieter than the original export (-17.3)"
    );
}

/// Speech stand-in without a synthesizer: shaped noise bursts with sharp onsets.
#[test]
fn speech_like_noise_bursts_land_on_target() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let bursts = synth_burst_clip(dir, "bursts.mov", "0");
    let tl = ProjectTimeline {
        video_clips: vec![
            clip(&bursts, 6_000, TransitionKind::Cut, 0),
            clip(&bursts, 5_500, TransitionKind::Fade, 300),
        ],
        ..ProjectTimeline::default()
    };
    let (out, probe) = render_with_probe(dir, &tl, "bursts-out.mp4");
    assert_on_target("noise bursts", &out, &probe);
}

/// A recording like the real one: HEVC 2560x1440 at 30000/1001 in Matroska with AAC, whose
/// picture carries a burned-in frame counter (flat luma `16 + 4 * (N mod 50)`).
fn synth_counter_recording(dir: &Path) -> PathBuf {
    let out = dir.join("rec.mkv");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "nullsrc=s=64x36:r=30000/1001:d=20.02,geq=lum='16+4*mod(N\\,50)':cb=128:cr=128,scale=2560:1440:flags=neighbor",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=330:duration=20.02:sample_rate=48000",
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-x265-params",
            "log-level=error:keyint=60",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ],
        &out,
    );
    out
}

/// Mean luma of the centre of every frame of `path` (or of `vf_prefix` applied first).
fn frame_lumas(path: &Path, vf_prefix: &str) -> Vec<f64> {
    let vf = format!("{vf_prefix}crop=iw/2:ih/2,scale=8:8,format=gray");
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args(["-map", "0:v", "-vf", &vf, "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .output()
        .expect("ffmpeg lumas");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
        .chunks(64)
        .map(|c| c.iter().map(|&b| f64::from(b)).sum::<f64>() / 64.0)
        .collect()
}

fn stream_durations(path: &Path) -> (f64, f64) {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .expect("ffprobe");
    let text = String::from_utf8_lossy(&out.stdout);
    let get = |kind: &str| -> f64 {
        text.lines()
            .find(|l| l.starts_with(kind))
            .and_then(|l| l.split(',').nth(1))
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or_else(|| panic!("no {kind} duration in {text}"))
    };
    (get("video"), get("audio"))
}

/// Hand-made splits of one recording, with static scale, keyframed scale and rotation next to
/// plain clips, a backward jump and a long gap. Every output frame must show the same source
/// frame as decoding that span from the start of the file (frame-exact input seek and shared
/// inputs), the export must not fail on SAR, and sound must end exactly with the picture.
#[test]
fn split_recording_renders_frame_exact_with_sound_on_picture() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let rec = synth_counter_recording(dir);
    let span = |in_ms: u64, out_ms: u64| {
        let mut c = VideoTrackClip::new(rec.clone(), "span".into(), 100);
        c.source_in_ms = in_ms;
        c.source_out_ms = out_ms;
        c
    };
    let plain0 = span(0, 3_003);
    let mut scaled = span(3_003, 5_005);
    scaled.transform.scale = 1.12;
    let mut keyed = span(5_506, 8_008);
    keyed.keyframes = vec![
        vh_timeline::ClipKeyframe {
            time_ms: 0,
            property: "scale".into(),
            value: 1.0,
            easing: vh_timeline::KeyframeEasing::Linear,
        },
        vh_timeline::ClipKeyframe {
            time_ms: 2_000,
            property: "scale".into(),
            value: 1.3,
            easing: vh_timeline::KeyframeEasing::Linear,
        },
    ];
    let mut rotated = span(8_008, 10_010);
    rotated.transform.rotation_deg = 8.0;
    let backwards = span(2_002, 4_004);
    let mut after_gap = span(15_015, 18_018);
    after_gap.transform.scale = 1.12;
    let mut faded = span(18_018, 19_019);
    faded.transition_in = TransitionKind::Fade;
    faded.transition_ms = 300;
    let clips = vec![plain0, scaled, keyed, rotated, backwards, after_gap, faded];
    let tl = ProjectTimeline {
        fps: 30,
        video_clips: clips.clone(),
        ..ProjectTimeline::default()
    };

    // Rising spans share one input; the backward jump and the 11 s gap each start a new one.
    let g = compile_timeline_graph_with_probe(&tl, &[true; 7], &ExportOptions::default())
        .expect("graph");
    assert_eq!(g.clip_inputs.len(), 3, "inputs: {:?}", g.clip_inputs);

    let out = render(dir, &tl, "split.mp4");
    let got = frame_lumas(&out, "");

    // Expected frames per clip, from cumulative boundaries at 30 fps.
    let mut bounds = vec![0_u64];
    let mut cum = 0.0;
    for c in &clips {
        cum += (c.source_out_ms - c.source_in_ms) as f64 / 1000.0;
        let end = ((cum * 30.0).round() as u64).max(bounds.last().unwrap() + 1);
        bounds.push(end);
    }
    let fade_f = 9_u64; // 300 ms at 30 fps
    let mut checked = 0;
    for (i, c) in clips.iter().enumerate() {
        let n = bounds[i + 1] - bounds[i];
        let reference = frame_lumas(
            &rec,
            &format!(
                "trim=start={:.3}:end={:.3},setpts=PTS-STARTPTS,fps=30,tpad=stop=-1:stop_mode=clone,trim=end_frame={n},",
                c.source_in_ms as f64 / 1000.0,
                c.source_out_ms as f64 / 1000.0
            ),
        );
        assert_eq!(reference.len() as u64, n, "reference frames for clip {i}");
        // The last clip fades in over the previous one, so its frames start fade_f earlier and
        // the overlapped frames on both sides are mixed.
        let out_start = if i == 6 {
            bounds[i] - fade_f
        } else {
            bounds[i]
        };
        for k in 0..n {
            let mixed = (i == 6 && k < fade_f) || (i == 5 && k >= n - fade_f);
            if mixed {
                continue;
            }
            let o = got[(out_start + k) as usize];
            let r = reference[k as usize];
            assert!(
                (o - r).abs() <= 1.5,
                "clip {i} frame {k}: output luma {o:.1}, source frame luma {r:.1}"
            );
            checked += 1;
        }
    }
    assert!(checked > 400, "checked only {checked} frames");

    let (v, a) = stream_durations(&out);
    let expected = (bounds[7] - fade_f) as f64 / 30.0;
    eprintln!(
        "split recording: video {v:.6}s audio {a:.6}s expected {expected:.6}s, {checked} frames matched"
    );
    assert!(
        (v - expected).abs() < 0.001,
        "video {v} vs planned {expected}"
    );
    assert!(
        (a - v).abs() < 0.001,
        "sound {a}s must end with picture {v}s"
    );
}

#[test]
fn loudnorm_ends_at_last_video_frame() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let rec = synth_clip(dir, "speed.mp4", "320x240", 30, 6.0, 440);
    let mut first = clip(&rec, 1175, TransitionKind::Cut, 0);
    first.speed = 1.5;
    let mut last = clip(&rec, 6000, TransitionKind::Cut, 0);
    last.source_in_ms = 2475;
    last.speed = 1.5;
    let tl = ProjectTimeline {
        video_clips: vec![first, last],
        ..ProjectTimeline::default()
    };
    let (v, a) = stream_durations(&render(dir, &tl, "speed-out.mp4"));
    assert!((v - a).abs() < 0.002, "video {v}, audio {a}");
}

#[test]
fn many_spans_can_read_audio_without_queueing_video() {
    let tl = ProjectTimeline {
        video_clips: (0..80)
            .map(|i| {
                let mut c = clip(
                    Path::new("rec.mp4"),
                    i * 2000 + 1000,
                    TransitionKind::Cut,
                    0,
                );
                c.source_in_ms = i * 2000;
                c
            })
            .collect(),
        ..ProjectTimeline::default()
    };
    let graph = compile_timeline_graph_with_probe(&tl, &[true; 80], &ExportOptions::default())
        .expect("graph");
    assert_eq!(graph.clip_inputs.len(), 2);
    assert!(graph.filter_complex.contains("[0:v]split=80"));
    assert!(graph.filter_complex.contains("[1:a]asplit=80"));
}
