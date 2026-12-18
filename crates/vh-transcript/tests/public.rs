#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};
use vh_transcript::{transcribe_with_parakeet, transcribe_with_parakeet_cancelable};

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\nset -eu\n{body}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn resolution() {
    if let Ok(expect) = std::env::var("CLIPNIC_TEST_EXPECT") {
        let media = Path::new("audio with spaces.wav");
        if expect == "cancel" {
            let err = transcribe_with_parakeet_cancelable(media, Duration::from_secs(3), &|| {
                Path::new("running").exists()
            })
            .unwrap_err();
            assert!(err.to_string().contains("cancelled"), "{err}");
            assert!(!Path::new(fs::read_to_string("running").unwrap().trim()).exists());
        } else if expect == "missing" {
            assert!(
                transcribe_with_parakeet(media)
                    .unwrap_err()
                    .to_string()
                    .contains("install --transcription")
            );
        } else {
            let doc = transcribe_with_parakeet(media).unwrap();
            assert_eq!(doc.words[0].word, expect);
            assert_eq!(doc.words[0].start_sec, 1.25);
        }
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let check = |expect: &str, cmd: &str| {
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "resolution"])
                .current_dir(home)
                .env("HOME", home)
                .env("TMPDIR", home)
                .env("CLIPNIC_DATA_DIR", home)
                .env("CLIPNIC_TEST_EXPECT", expect)
                .env("CLIPNIC_TRANSCRIBE_CMD", cmd)
                .env("PATH", home)
                .status()
                .unwrap()
                .success(),
            "{expect}"
        );
    };
    let output = |word: &str| {
        format!(
            r#"echo '{{"words":[{{"w":"{word}","s":1.25,"e":1.5}}]}}' > output
echo "words json: $PWD/output""#
        )
    };
    let root = home.join("transcribe");
    script(&home.join("ffmpeg"), "exit 0");
    script(
        &root.join("venv/bin/python"),
        &format!("test \"$4\" = run\n{}", output("local")),
    );
    fs::write(root.join(".clipnic"), "Clipnic transcription v1").unwrap();
    fs::write(
        root.join("ready.json"),
        r#"{"gpu":false,"files":{"weights.onnx":1}}"#,
    )
    .unwrap();
    check("missing", "");
    script(
        &home.join(".claude/skills/video-polish/scripts/polish.sh"),
        &output("legacy"),
    );
    check("legacy", "");
    fs::write(root.join("weights.onnx"), "w").unwrap();
    check("local", "");
    script(
        &home.join("custom"),
        &format!(
            "test \"$1\" = words\ntest \"$2\" = 'audio with spaces.wav'\n{}",
            output("override")
        ),
    );
    check("override", "custom");
    check("missing", "bad");
    script(
        &root.join("venv/bin/python"),
        "echo \"$7\" > running\nexec /bin/sleep 8",
    );
    check("cancel", "");
}

#[test]
fn segmentation_and_silence() {
    let test = r"
from types import SimpleNamespace
import io
class Model:
    def recognize(self, data, sample_rate):
        assert sample_rate == RATE
        return SimpleNamespace(tokens=['▁hel','lo',' world'],timestamps=[0.1,0.2,0.4])
def run(pcm):
    buf = io.BytesIO()
    with wave.open(buf,'wb') as f:
        f.setparams((1,2,RATE,0,'NONE',''))
        f.writeframes(pcm)
    buf.seek(0)
    with wave.open(buf) as stream:
        return decode(stream,Model(),lambda x:x)
speech = b'\1\0' * RATE
silence = b'\0\0' * RATE
assert run(silence*40) == []
words = run(speech*28 + silence + speech*5)
assert [w['w'] for w in words] == ['hello','world']*2
assert words[2] == dict(w='hello',s=28.15,e=28.33), words
assert run(silence*30 + speech)[0]['s'] == 25.15
";
    assert!(
        Command::new("python3")
            .args([
                "-I",
                "-c",
                &format!(
                    "__name__='test'\n{}\n{test}",
                    include_str!("../python/clipnic_words.py")
                )
            ])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
#[ignore = "host only, downloads packages and weights"]
fn live_install() {
    vh_transcript::engine::install(|msg| eprintln!("{msg}")).unwrap();
    assert!(
        vh_transcript::engine::doctor()
            .1
            .starts_with("Clipnic Parakeet")
    );
}

#[test]
#[ignore = "host only, needs a spoken recording"]
fn live_recording() {
    assert!(
        vh_transcript::engine::doctor()
            .1
            .starts_with("Clipnic Parakeet")
    );
    let doc = transcribe_with_parakeet(Path::new(&std::env::var_os("CLIPNIC_TEST_MEDIA").unwrap()))
        .unwrap();
    assert!(!doc.words.is_empty());
    assert!(
        doc.words
            .windows(2)
            .all(|pair| pair[0].start_sec <= pair[1].start_sec)
    );
    eprintln!("{} words, first {:?}", doc.words.len(), doc.words[0]);
}

#[test]
fn setup_selects_runtime_and_verifies_cache() {
    assert!(
        Command::new("python3")
            .args(["-I", "tests/setup_offline.py"])
            .status()
            .unwrap()
            .success()
    );
}
