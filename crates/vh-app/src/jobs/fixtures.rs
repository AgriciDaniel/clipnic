//! Test-only media. Keep the directory alive until the test thread exits.
use std::path::{Path, PathBuf};
use std::process::Command;

thread_local! {
    static MEDIA: tempfile::TempDir = tempfile::tempdir().unwrap();
}

pub(crate) fn clip(name: &str) -> PathBuf {
    let supplied = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(name);
    if supplied.is_file() {
        return supplied;
    }
    MEDIA.with(|dir| {
        let path = dir.path().join(name);
        if !path.is_file() {
            let seconds = match name {
                "short-real-2s.mp4" => "2",
                "short-real-6s.mp4" => "6",
                _ => panic!("unknown fixture {name}"),
            };
            generate(
                &path,
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc=size=320x180:rate=30000/1001",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:sample_rate=48000",
                    "-t",
                    seconds,
                    "-c:a",
                    "aac",
                ],
            );
        }
        path
    })
}

fn generate(path: &Path, args: &[&str]) {
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error"])
        .args(args)
        .args([
            "-fflags",
            "+bitexact",
            "-flags:v",
            "+bitexact",
            "-flags:a",
            "+bitexact",
            "-threads",
            "1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(path)
        .status()
        .expect("Cannot start ffmpeg. Install with sudo dnf install ffmpeg");
    assert!(status.success(), "could not generate {}", path.display());
}

pub(crate) fn walk_media(target: &Path, name: &str) -> PathBuf {
    let supplied = target.join("walk-vault").join(name);
    if supplied.is_file() {
        return supplied;
    }
    MEDIA.with(|dir| {
        let path = dir.path().join(name);
        if !path.is_file() {
            // Give the real transcription workflow speech and a distinct pause.
            let speech = dir.path().join("speech.wav");
            if !speech.exists() {
                let text = "Hello everyone and welcome to the video editing studio. Today we will cut a recording and review the sound. We can move the play head and select a word to remove it. ";
                assert!(Command::new("espeak-ng")
                    .arg("-w").arg(&speech).arg(text.repeat(10)).status().expect("Cannot start espeak-ng. Install with sudo dnf install espeak-ng").success());
            }
            let seconds = match name {
                "recording-86s.mkv" => 86,
                "replacement.mkv" => 76,
                _ => panic!("unknown fixture {name}"),
            };
            // Let PCM supply the final 86 ms, less than one 10 fps frame.
            let video = format!("testsrc=size=640x360:rate=10:duration={seconds}");
            let duration = format!("{seconds}.086");
            generate(&path, &[
                "-f", "lavfi", "-i", &video,
                "-i", speech.to_str().unwrap(),
                "-af", "aresample=48000,volume=0:enable='between(t,12,16)',apad",
                "-t", &duration, "-c:a", "pcm_s16le",
            ]);
        }
        path
    })
}

#[test]
fn gap_walk_durations() {
    for (name, ms) in [("recording-86s.mkv", 86086), ("replacement.mkv", 76086)] {
        let file = walk_media(MEDIA.with(|dir| dir.path().to_owned()).as_path(), name);
        assert_eq!(vh_media::probe_duration_ms(&file).unwrap(), ms);
    }
}
