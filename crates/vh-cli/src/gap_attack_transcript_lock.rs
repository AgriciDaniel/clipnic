use std::fs::{self, File};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use vh_core::ProjectSlug;
use vh_ledger::Ledger;
use vh_transcript::{
    TranscriptDoc, build_cues_2x42, parse_parakeet_words, write_transcript_files,
};
use vh_vault::StudioVault;

use crate::commands_timeline::{EdlAction, handle_edl};
use crate::load_and_clean_words;

#[test]
fn gap_attack_cli_reader_skips_directory_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let work_dir = tmp.path().join("work");
    let words = parse_parakeet_words(r#"{"words":[{"w":"hello","s":0,"e":1}]}"#).unwrap();
    let doc = TranscriptDoc {
        cues: build_cues_2x42(&words),
        words,
        applied_fixes: 0,
    };
    write_transcript_files(&work_dir, &doc).unwrap();

    let writer_lock = File::open(&work_dir).unwrap();
    writer_lock.lock().unwrap();

    let words_path = work_dir.join("transcript.words.json");
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let res = load_and_clean_words(&words_path).unwrap();
        let _ = tx.send(res);
    });

    let bypassed = rx.recv_timeout(Duration::from_millis(150)).is_ok();
    drop(writer_lock);
    handle.join().unwrap();

    assert!(
        !bypassed,
        "vh-cli load_and_clean_words read transcript.words.json without waiting for the exclusive work_dir lock"
    );
}

#[test]
fn gap_attack_cli_edl_exports_noclobber_all_types() {
    let tmp = tempfile::tempdir().unwrap();
    let vault = StudioVault::new(tmp.path().join("vault"));
    let slug = ProjectSlug::parse("cli-noclobber").unwrap();
    let _proj_dir = vault.scaffold_project_dirs(&slug).unwrap();
    let mut ledger = Ledger::open(&vault.ledger_path()).unwrap();
    ledger
        .create_project(
            &slug,
            "CLI NoClobber",
            vh_core::ProjectKind::Recorded,
            slug.as_str(),
            &vh_core::ClientRequestId::generate(),
        )
        .unwrap();

    let sentinel = tmp.path().join("sentinel.txt");
    fs::write(&sentinel, b"keep-me").unwrap();

    for kind in ["file", "symlink", "dangling_symlink", "dir"] {
        for format in ["fcpxml", "otio", "mlt"] {
            let sub = tmp.path().join(format!("{kind}-{format}"));
            fs::create_dir(&sub).unwrap();
            let out = sub.join("export.out");
            match kind {
                "file" => fs::write(&out, b"winner").unwrap(),
                #[cfg(unix)]
                "symlink" => std::os::unix::fs::symlink(&sentinel, &out).unwrap(),
                #[cfg(unix)]
                "dangling_symlink" => std::os::unix::fs::symlink("missing", &out).unwrap(),
                "dir" => fs::create_dir(&out).unwrap(),
                _ => continue,
            }
            let action = match format {
                "fcpxml" => EdlAction::ExportFcpxml {
                    slug: slug.as_str().to_owned(),
                    out: out.clone(),
                },
                "otio" => EdlAction::ExportOtio {
                    slug: slug.as_str().to_owned(),
                    out: out.clone(),
                },
                "mlt" => EdlAction::ExportMlt {
                    slug: slug.as_str().to_owned(),
                    out: out.clone(),
                },
                _ => unreachable!(),
            };
            let err = handle_edl(&vault, action).unwrap_err();
            let msg = err.to_string();
            assert!(
                msg.contains("already exists") || msg.contains("symlink refused"),
                "kind={kind} format={format}: expected overwrite or symlink refusal, got {err}"
            );
            match kind {
                "file" => assert_eq!(fs::read(&out).unwrap(), b"winner"),
                "symlink" => {
                    assert_eq!(fs::read_link(&out).unwrap(), sentinel);
                    assert_eq!(fs::read(&sentinel).unwrap(), b"keep-me");
                }
                "dangling_symlink" => {
                    assert_eq!(fs::read_link(&out).unwrap(), Path::new("missing"));
                }
                "dir" => assert!(out.is_dir()),
                _ => {}
            }
            let count = fs::read_dir(&sub).unwrap().count();
            assert_eq!(count, 1, "kind={kind} format={format}: left temp files");
        }
    }
}
