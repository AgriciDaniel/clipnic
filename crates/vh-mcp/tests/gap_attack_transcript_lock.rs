use std::fs::{self, File};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use vh_mcp::mcp2::tools::load_transcript_words;
use vh_transcript::{
    TranscriptDoc, build_cues_2x42, parse_parakeet_words, write_transcript_files,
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

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn deny_hardlinks_with_eperm() {
    #[repr(C)]
    struct SockFilter {
        code: u16,
        jt: u8,
        jf: u8,
        k: u32,
    }
    #[repr(C)]
    struct SockFprog {
        len: u16,
        filter: *const SockFilter,
    }

    const BPF_LD: u16 = 0x00;
    const BPF_W: u16 = 0x00;
    const BPF_ABS: u16 = 0x20;
    const BPF_JMP: u16 = 0x05;
    const BPF_JEQ: u16 = 0x10;
    const BPF_K: u16 = 0x00;
    const BPF_RET: u16 = 0x06;
    const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
    const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;

    let filter = [
        SockFilter {
            code: BPF_LD | BPF_W | BPF_ABS,
            jt: 0,
            jf: 0,
            k: 0,
        },
        SockFilter {
            code: BPF_JMP | BPF_JEQ | BPF_K,
            jt: 1,
            jf: 0,
            k: libc::SYS_link as u32,
        },
        SockFilter {
            code: BPF_JMP | BPF_JEQ | BPF_K,
            jt: 0,
            jf: 1,
            k: libc::SYS_linkat as u32,
        },
        SockFilter {
            code: BPF_RET | BPF_K,
            jt: 0,
            jf: 0,
            k: SECCOMP_RET_ERRNO | (libc::EPERM as u32 & 0xffff),
        },
        SockFilter {
            code: BPF_RET | BPF_K,
            jt: 0,
            jf: 0,
            k: SECCOMP_RET_ALLOW,
        },
    ];
    let prog = SockFprog {
        len: filter.len() as u16,
        filter: filter.as_ptr(),
    };
    // SAFETY: valid PR_SET_NO_NEW_PRIVS and seccomp BPF program scoped to this test child.
    unsafe {
        assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
        assert_eq!(
            libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &raw const prog,
                0,
                0,
            ),
            0
        );
    }
}

#[test]
fn gap_attack_mcp_reader_skips_directory_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let work_dir = tmp.path().join("work");
    write_transcript_files(&work_dir, &doc_for("first")).unwrap();

    // Hold the exclusive transcript publication lock on work_dir as a writer does mid-swap.
    let writer_lock = File::open(&work_dir).unwrap();
    writer_lock.lock().unwrap();

    let words_path = work_dir.join("transcript.words.json");
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let words = load_transcript_words(&words_path).unwrap();
        let _ = tx.send(words);
    });

    // If MCP respects the shared directory lock, it must wait while LOCK_EX is held.
    let bypassed = rx.recv_timeout(Duration::from_millis(150)).is_ok();
    drop(writer_lock);
    handle.join().unwrap();

    assert!(
        !bypassed,
        "vh_mcp::mcp2::tools::load_transcript_words read transcript.words.json without waiting for the exclusive work_dir lock"
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn gap_attack_write_transcript_replace_fails_without_hardlinks() {
    const CHILD: &str = "CLIPNIC_GAP_TRANSCRIPT_NO_HARDLINK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "gap_attack_write_transcript_replace_fails_without_hardlinks",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let work_dir = tmp.path().join("work");
    fs::create_dir_all(&work_dir).unwrap();

    deny_hardlinks_with_eperm();

    // First write has no existing files to back up.
    write_transcript_files(&work_dir, &doc_for("first")).expect("initial publish");
    // Second write replaces existing files via fs::hard_link backup.
    let second = write_transcript_files(&work_dir, &doc_for("second"));
    assert!(
        second.is_ok(),
        "replacing an existing transcript failed on a filesystem without hard links: {second:?}"
    );
}
