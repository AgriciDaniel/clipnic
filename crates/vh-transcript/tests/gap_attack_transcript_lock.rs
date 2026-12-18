use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use vh_transcript::{
    TranscriptDoc, build_cues_2x42, parse_parakeet_words, read_transcript_files,
    write_transcript_files,
};

fn doc_for(word: &str) -> TranscriptDoc {
    let words =
        parse_parakeet_words(&format!(r#"{{"words":[{{"w":"{word}","s":0,"e":1}}]}}"#)).unwrap();
    TranscriptDoc {
        cues: build_cues_2x42(&words),
        words,
        applied_fixes: 0,
    }
}

#[test]
fn gap_attack_locked_readers_and_writers_no_deadlock_no_torn_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let doc_a = doc_for("alpha");
    let doc_b = doc_for("omega");

    write_transcript_files(dir, &doc_a).unwrap();
    let snap_a = read_transcript_files(dir).unwrap();
    write_transcript_files(dir, &doc_b).unwrap();
    let snap_b = read_transcript_files(dir).unwrap();
    assert_ne!(snap_a, snap_b);

    let done = Arc::new(AtomicBool::new(false));
    // Generous for 2 core CI runners (about 23 s there, 2 s on 6 cores); a real deadlock never finishes.
    let deadline = Instant::now() + Duration::from_secs(120);

    std::thread::scope(|scope| {
        let mut writers = Vec::new();
        for writer_id in 0..2 {
            let doc_a = &doc_a;
            let doc_b = &doc_b;
            writers.push(scope.spawn(move || {
                for i in 0..40 {
                    assert!(
                        Instant::now() < deadline,
                        "writer {writer_id} timed out (possible deadlock)"
                    );
                    let doc = if (i + writer_id) % 2 == 0 {
                        doc_a
                    } else {
                        doc_b
                    };
                    write_transcript_files(dir, doc).unwrap();
                }
            }));
        }

        let mut readers = Vec::new();
        for reader_id in 0..4 {
            let done = Arc::clone(&done);
            let snap_a = &snap_a;
            let snap_b = &snap_b;
            readers.push(scope.spawn(move || {
                let mut reads = 0usize;
                while !done.load(Ordering::Acquire) || reads < 5 {
                    assert!(
                        Instant::now() < deadline,
                        "reader {reader_id} timed out (possible deadlock)"
                    );
                    let snap = read_transcript_files(dir).unwrap();
                    assert!(
                        snap == *snap_a || snap == *snap_b,
                        "reader {reader_id} observed torn transcript snapshot: {snap:?}"
                    );
                    reads += 1;
                }
            }));
        }

        for w in writers {
            w.join().unwrap();
        }
        done.store(true, Ordering::Release);
        for r in readers {
            r.join().unwrap();
        }
    });

    // Verify no stale backup or staging directories remain and link counts are 1.
    let entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        entries.len(),
        5,
        "unexpected leftover entries in work_dir: {entries:?}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        for name in [
            "transcript.words.json",
            "captions.srt",
            "captions.ass",
            "captions.vtt",
            "captions.remotion.json",
        ] {
            let nlink = fs::metadata(dir.join(name)).unwrap().nlink();
            assert_eq!(nlink, 1, "stale backup hard link left for {name} (nlink={nlink})");
        }
    }
}

#[test]
fn gap_attack_failed_publish_leaves_no_stale_backup_hardlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let initial = doc_for("original");
    let replacement = doc_for("replacement");
    write_transcript_files(dir, &initial).unwrap();

    // Case 1: obstacle directory replaces captions.vtt.
    fs::remove_file(dir.join("captions.vtt")).unwrap();
    fs::create_dir(dir.join("captions.vtt")).unwrap();
    assert!(write_transcript_files(dir, &replacement).is_err());

    let leftover: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".vh-"))
        .collect();
    assert!(
        leftover.is_empty(),
        "failed publish left stale staging/backup entries: {leftover:?}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        for name in [
            "transcript.words.json",
            "captions.srt",
            "captions.ass",
            "captions.remotion.json",
        ] {
            let nlink = fs::metadata(dir.join(name)).unwrap().nlink();
            assert_eq!(nlink, 1, "stale backup hard link left for {name} (nlink={nlink})");
        }
    }
}
