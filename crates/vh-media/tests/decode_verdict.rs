//! What the decode check accepts and refuses, format by format.

use std::path::{Path, PathBuf};
use std::process::Command;

use vh_media::{MediaError, verify_full_decode, verify_outside_media};

const VIDEO: &str = "testsrc2=size=320x180:rate=30:duration=3";
const ALPHA: &str = "testsrc2=size=320x180:rate=30:duration=1,format=yuva420p";
const TONE: &str = "sine=frequency=440:duration=3";

/// Every format the suite and its crew render, with the code that asks for it. A new render
/// format belongs in this list. `h264_nvenc` is left out because it needs a GPU; it writes the
/// same H.264 in MP4 as the first row.
const RENDERED: &[(&str, &[&str])] = &[
    // vh-edl timeline and edit renders, vh-media trims, vh-polish masters, Remotion, FFrames.
    (
        "film.mp4",
        &[
            "-f", "lavfi", "-i", VIDEO, "-f", "lavfi", "-i", TONE, "-c:v", "libx264", "-pix_fmt",
            "yuv420p", "-movflags", "+faststart", "-c:a", "aac", "-ac", "2",
        ],
    ),
    // The same without `+faststart` and without sound: silent crew shots.
    (
        "silent.mp4",
        &["-f", "lavfi", "-i", VIDEO, "-c:v", "libx264", "-pix_fmt", "yuv420p"],
    ),
    // vh-edl `ExportPresetKind::AudioWavMaster`.
    ("master.wav", &["-f", "lavfi", "-i", TONE, "-c:a", "pcm_s16le"]),
    // vh-codefilm `hybrid_director` transparent overlays.
    (
        "overlay.webm",
        &["-f", "lavfi", "-i", ALPHA, "-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p"],
    ),
    (
        "overlay.mov",
        &[
            "-f", "lavfi", "-i", ALPHA, "-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt",
            "yuva444p10le",
        ],
    ),
    // Still overlays.
    ("overlay.png", &["-f", "lavfi", "-i", ALPHA, "-frames:v", "1"]),
];

fn render(dir: &Path, name: &str, args: &[&str]) -> PathBuf {
    let path = dir.join(name);
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y"])
        .args(args)
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    path
}

/// Overwrites a stretch in the middle of the file, as a failing disk or a crashed encoder does.
fn damage(path: &Path) {
    let mut bytes = std::fs::read(path).unwrap();
    let start = bytes.len() / 2;
    let len = (bytes.len() / 8).min(4096);
    for (i, byte) in bytes[start..start + len].iter_mut().enumerate() {
        *byte = (i * 73 + 41) as u8;
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn every_format_the_suite_renders_is_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    for (name, args) in RENDERED {
        let path = render(tmp.path(), name, args);
        verify_full_decode(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn a_damaged_or_cut_short_render_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["film.mp4", "silent.mp4", "overlay.mov", "overlay.png"] {
        let (_, args) = RENDERED.iter().find(|(n, _)| n == &name).unwrap();
        let path = render(tmp.path(), name, args);
        damage(&path);
        assert!(
            matches!(verify_full_decode(&path), Err(MediaError::ToolFailed { .. })),
            "{name} with damaged packets was accepted"
        );
    }
    // Not a render format, but FFmpeg 6.1 hides this damage when it decodes sound in threads.
    let path = render(tmp.path(), "tone.flac", &["-f", "lavfi", "-i", TONE]);
    verify_full_decode(&path).unwrap();
    damage(&path);
    assert!(verify_full_decode(&path).is_err(), "damaged FLAC was accepted");
    // The index is at the front, so ffmpeg opens the file and runs out of data.
    let path = render(tmp.path(), "film.mp4", RENDERED[0].1);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() * 6 / 10]).unwrap();
    assert!(
        matches!(verify_full_decode(&path), Err(MediaError::ToolFailed { .. })),
        "a film that ends early was accepted"
    );
    // FFmpeg reads a cut WebM to its last whole packet and reports success, with a word about it.
    let (name, args) = RENDERED.iter().find(|(n, _)| n == &"overlay.webm").unwrap();
    let path = render(tmp.path(), name, args);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() * 6 / 10]).unwrap();
    assert!(verify_full_decode(&path).is_err(), "an overlay that ends early was accepted");
    verify_outside_media(&path, &|| false).expect("the gentler rule takes what can be read");
}

/// Files from outside keep the gentler rule: an MP3 with an `APEv2` tag plays everywhere, though
/// ffmpeg reports the tag as an undecodable packet.
#[test]
fn an_ordinary_tagged_mp3_from_outside_is_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    let path = render(
        tmp.path(),
        "song.mp3",
        &["-f", "lavfi", "-i", TONE, "-c:a", "libmp3lame"],
    );
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(&[0; 32]);
    bytes.extend_from_slice(b"APETAGEX");
    for word in [2000_u32, 32, 1, 0, 0, 0] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    std::fs::write(&path, bytes).unwrap();
    verify_outside_media(&path, &|| false).unwrap();
    // Not media at all is refused by both rules.
    let text = tmp.path().join("notes.mp4");
    std::fs::write(&text, "not a video").unwrap();
    assert!(verify_outside_media(&text, &|| false).is_err());
    assert!(verify_full_decode(&text).is_err());
}
