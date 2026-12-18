use std::fs;
use std::path::Path;
use std::process::Command;

use vh_core::{ConfinedPath, DecodedArtifact};
use vh_media::{GuardConfig, MediaError, guarded_trim_and_promote, promote_atomic, sha256_file};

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
fn gap_attack_promote_atomic_leaks_stage_on_collision() {
    let dir = tempfile::tempdir().unwrap();
    let sentinel = dir.path().join("sentinel.bin");
    fs::write(&sentinel, b"sentinel").unwrap();

    for case in ["file", "symlink", "dangling_symlink", "dir"] {
        let sub = dir.path().join(case);
        fs::create_dir(&sub).unwrap();
        let stage = sub.join(".vh-stage-test.mp4");
        fs::write(&stage, b"rendered").unwrap();
        let dest = ConfinedPath::new(&sub, Path::new("out.mp4")).unwrap();
        let dest_path = dest.as_path().to_path_buf();
        match case {
            "file" => fs::write(&dest_path, b"winner").unwrap(),
            #[cfg(unix)]
            "symlink" => std::os::unix::fs::symlink(&sentinel, &dest_path).unwrap(),
            #[cfg(unix)]
            "dangling_symlink" => std::os::unix::fs::symlink("missing", &dest_path).unwrap(),
            "dir" => fs::create_dir(&dest_path).unwrap(),
            _ => continue,
        }
        let decoded = DecodedArtifact::from_verified_decode(
            stage.clone(),
            sha256_file(&stage).unwrap(),
            String::new(),
        );
        let result = promote_atomic(decoded, &dest);
        assert!(
            matches!(result, Err(MediaError::TargetExists(_))),
            "case={case} expected TargetExists, got {result:?}"
        );
        assert!(
            !stage.exists(),
            "case={case}: promote_atomic consumed DecodedArtifact and left staging temp file behind at {}",
            stage.display()
        );
    }
}

#[cfg(unix)]
#[test]
fn gap_attack_guarded_trim_dangling_symlink_leaks_stage() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=10:duration=0.4",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.4",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(&input)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg fixture failed");

    let out_dir = dir.path().join("out");
    fs::create_dir(&out_dir).unwrap();
    let dest = ConfinedPath::new(&out_dir, Path::new("clip.mp4")).unwrap();
    let dest_path = dest.as_path().to_path_buf();
    std::os::unix::fs::symlink("missing-target", &dest_path).unwrap();

    let result = guarded_trim_and_promote(&input, &dest, 0.0, Some(0.2), &GuardConfig::default());
    assert!(
        matches!(result, Err(MediaError::TargetExists(_))),
        "expected TargetExists for dangling symlink, got {result:?}"
    );
    assert_eq!(
        fs::read_link(&dest_path).unwrap(),
        Path::new("missing-target")
    );
    let entries: Vec<_> = fs::read_dir(&out_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "guarded_trim_and_promote leaked staging temp files on collision: {entries:?}"
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn gap_attack_promote_atomic_no_hardlinks_filesystem() {
    const CHILD: &str = "CLIPNIC_GAP_PROMOTE_NO_HARDLINK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "gap_attack_promote_atomic_no_hardlinks_filesystem",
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

    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join(".vh-stage-render.mp4");
    fs::write(&stage, b"rendered-video").unwrap();
    let dest = ConfinedPath::new(dir.path(), Path::new("final.mp4")).unwrap();
    let decoded = DecodedArtifact::from_verified_decode(
        stage.clone(),
        sha256_file(&stage).unwrap(),
        String::new(),
    );

    deny_hardlinks_with_eperm();

    let result = promote_atomic(decoded, &dest);
    assert!(
        result.is_ok(),
        "promote_atomic failed on a filesystem without hard links (renameat2 RENAME_NOREPLACE available): {result:?}"
    );
    assert_eq!(fs::read(dest.as_path()).unwrap(), b"rendered-video");
    assert!(!stage.exists(), "staging file left behind after promotion");
}
