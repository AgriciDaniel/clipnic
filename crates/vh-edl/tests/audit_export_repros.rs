//! Render regressions for portrait media and caption timing.

use std::path::Path;
use std::process::{Command, Stdio};
use vh_core::ConfinedPath;
use vh_edl::{EditDecisionList, TimelineClip, render_edl_and_promote_in_project};

fn run_ffmpeg(args: &[&str], out: &Path) {
    let st = Command::new("ffmpeg")
        .args(["-nostdin", "-y", "-v", "error"])
        .args(args)
        .arg(out)
        .stdin(Stdio::null())
        .status()
        .expect("spawn ffmpeg");
    assert!(st.success(), "ffmpeg failed for {}", out.display());
}

#[test]
fn render_edl_respects_display_rotation_metadata() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let raw = dir.join("raw.mp4");
    let rot = dir.join("portrait_rot90.mp4");

    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=960x1080:r=30:d=2",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=960x1080:r=30:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2:sample_rate=48000",
            "-filter_complex",
            "[0:v][1:v]hstack=inputs=2[v]",
            "-map",
            "[v]",
            "-map",
            "2:a",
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
        &raw,
    );
    run_ffmpeg(
        &[
            "-display_rotation:v:0",
            "90",
            "-i",
            raw.to_str().expect("utf8"),
            "-c",
            "copy",
        ],
        &rot,
    );

    let edl = EditDecisionList {
        clips: vec![TimelineClip {
            clip_id: "c1".into(),
            source_path: rot,
            video_in_sec: 0.0,
            video_out_sec: 1.5,
            audio_in_sec: 0.0,
            audio_out_sec: 1.5,
            label: "portrait".into(),
        }],
        ..EditDecisionList::default()
    };
    let dest = ConfinedPath::new(dir, Path::new("edl_out.mp4")).expect("dest");
    let (_sha, probe_raw) =
        render_edl_and_promote_in_project(&edl, dir, &dest).expect("render edl");
    let probe: serde_json::Value = serde_json::from_str(&probe_raw).expect("json");
    let v = probe["streams"]
        .as_array()
        .expect("streams")
        .iter()
        .find(|s| s["codec_type"] == "video")
        .expect("video stream");
    let w = v["width"].as_u64().expect("width");
    let h = v["height"].as_u64().expect("height");
    eprintln!("render_edl_and_promote_in_project on 90-deg portrait clip produced: {w}x{h}");
    assert_eq!((w, h), (1080, 1920));
}

fn short_frame(source: &str, ass: Option<&str>, time: &str) -> Vec<u8> {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    let src = dir.join("source.mp4");
    run_ffmpeg(&["-f", "lavfi", "-i", source], &src);
    let path = dir.join("captions.ass");
    if let Some(text) = ass {
        std::fs::write(&path, text).expect("write ass");
    }
    let dest = ConfinedPath::new(dir, Path::new("short.mp4")).expect("dest");
    vh_edl::export_vertical_short_9x16(&src, 2.0, 3.0, ass.map(|_| path.as_path()), &dest)
        .expect("short");
    let frame = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", time, "-i"])
        .arg(dest.as_path())
        .args(["-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"])
        .output()
        .expect("decode");
    assert_eq!(frame.stdout.len(), 1080 * 1920);
    frame.stdout
}

#[test]
fn short_captions_use_recording_time() {
    let ass = "[Script Info]\nScriptType: v4.00+\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:02.20,0:00:02.80,Default,,0,0,0,,HELLO";
    let frame = short_frame("color=black:s=320x240:d=3", Some(ass), "0.4");
    assert!(frame.iter().any(|y| *y > 200));
}

#[test]
fn narrow_short_preserves_square() {
    let frame = short_frame(
        "color=black:s=400x1200:d=3,drawbox=100:500:200:200:white:fill",
        None,
        "0.4",
    );
    let w = frame[960 * 1080..961 * 1080]
        .iter()
        .filter(|y| **y > 128)
        .count();
    let h = frame[540..]
        .iter()
        .step_by(1080)
        .filter(|y| **y > 128)
        .count();
    assert!(w > 0 && w.abs_diff(h) <= 4, "{w}x{h}");
}
