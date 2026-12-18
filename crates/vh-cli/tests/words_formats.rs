//! The `clipnic transcript` commands read both words formats: a `WordStamp` array and the
//! `{"words":[{"w","s","e"}]}` file that `polish.sh words` writes. An empty one is an error.

use std::process::{Command, Stdio};

fn export_vtt(words_json: &std::path::Path, vault: &std::path::Path) -> (bool, serde_json::Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .args(["transcript", "export-vtt", "--words-json"])
        .arg(words_json)
        .arg("--out")
        .arg(vault.join("out.vtt"))
        .arg("--vault")
        .arg(vault)
        .stdin(Stdio::null())
        .output()
        .expect("run clipnic");
    let json = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
    (out.status.success(), json)
}

#[test]
fn transcript_commands_read_parakeet_script_format_and_refuse_empty() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let script = tmp.path().join("script.words.json");
    std::fs::write(
        &script,
        r#"{"words":[{"w":"Hello","s":0.1,"e":0.5},{"w":"world.","s":0.6,"e":1.1}],"text":"Hello world."}"#,
    )
    .expect("write");
    let (ok, json) = export_vtt(&script, tmp.path());
    assert!(ok, "{json}");
    assert_eq!(json["cue_count"], serde_json::json!(1), "{json}");

    let empty = tmp.path().join("empty.words.json");
    std::fs::write(&empty, r#"{"words":[],"text":""}"#).expect("write");
    let (ok, json) = export_vtt(&empty, tmp.path());
    assert!(!ok, "{json}");
    assert!(
        json["error"].as_str().is_some_and(|e| e.contains("empty")),
        "{json}"
    );
}
