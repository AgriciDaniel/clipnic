use std::fs;
use std::path::Path;
use std::process::Command;

use vh_core::ConfinedPath;
use vh_edl::{
    EditDecisionList, EdlError, EdlTransitionKind, ExportPresetKind, export_fcpxml_1_10,
    export_kdenlive_mlt, export_otio_json, export_ready_ones_and_handoff,
    export_timeline_interchange,
};
use vh_media::{MediaError, sha256_file};
use vh_timeline::ProjectTimeline;

fn empty_edl() -> EditDecisionList {
    EditDecisionList {
        schema_version: 1,
        clips: vec![],
        music_bed: None,
        music_duck_db: -22.0,
        overlays: vec![],
        crossfade_sec: 0.0,
        transition: EdlTransitionKind::Cut,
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
fn gap_attack_interchange_writers_noclobber_all_types() {
    let tmp = tempfile::tempdir().unwrap();
    let sentinel = tmp.path().join("sentinel.txt");
    fs::write(&sentinel, b"do-not-clobber").unwrap();
    let edl = empty_edl();
    let tl = ProjectTimeline::default();

    for kind in ["file", "symlink", "dangling_symlink", "dir"] {
        for format in ["fcpxml", "otio", "mlt", "timeline_fcpxml", "timeline_otio"] {
            let sub = tmp.path().join(format!("{kind}-{format}"));
            fs::create_dir(&sub).unwrap();
            let dest = ConfinedPath::new(&sub, Path::new("out.export")).unwrap();
            let dest_path = dest.as_path().to_path_buf();
            match kind {
                "file" => fs::write(&dest_path, b"winner").unwrap(),
                #[cfg(unix)]
                "symlink" => std::os::unix::fs::symlink(&sentinel, &dest_path).unwrap(),
                #[cfg(unix)]
                "dangling_symlink" => std::os::unix::fs::symlink("missing", &dest_path).unwrap(),
                "dir" => fs::create_dir(&dest_path).unwrap(),
                _ => continue,
            }
            let err = match format {
                "fcpxml" => export_fcpxml_1_10("demo", &edl, &[], &[], &dest).unwrap_err(),
                "otio" => export_otio_json("demo", &edl, &[], &dest).unwrap_err(),
                "mlt" => export_kdenlive_mlt("demo", &tl, &[], &dest).unwrap_err(),
                "timeline_fcpxml" => export_timeline_interchange(
                    "demo",
                    &tl,
                    &sub,
                    &[],
                    &[],
                    ExportPresetKind::ResolveFcpxml,
                    &dest,
                )
                .unwrap_err(),
                "timeline_otio" => export_timeline_interchange(
                    "demo",
                    &tl,
                    &sub,
                    &[],
                    &[],
                    ExportPresetKind::OtioJson,
                    &dest,
                )
                .unwrap_err(),
                _ => unreachable!(),
            };
            assert!(
                matches!(err, EdlError::Media(MediaError::TargetExists(_))),
                "kind={kind} format={format}: expected TargetExists, got {err:?}"
            );
            match kind {
                "file" => assert_eq!(fs::read(&dest_path).unwrap(), b"winner"),
                "symlink" => {
                    assert_eq!(fs::read_link(&dest_path).unwrap(), sentinel);
                    assert_eq!(fs::read(&sentinel).unwrap(), b"do-not-clobber");
                }
                "dangling_symlink" => {
                    assert_eq!(fs::read_link(&dest_path).unwrap(), Path::new("missing"));
                }
                "dir" => assert!(dest_path.is_dir()),
                _ => {}
            }
            let entries: Vec<_> = fs::read_dir(&sub)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(
                entries.len(),
                1,
                "kind={kind} format={format}: left temp files behind: {entries:?}"
            );
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn gap_attack_interchange_no_hardlinks_filesystem() {
    const CHILD: &str = "CLIPNIC_GAP_INTERCHANGE_NO_HARDLINK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "gap_attack_interchange_no_hardlinks_filesystem",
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
    let edl = empty_edl();
    let tl = ProjectTimeline::default();

    deny_hardlinks_with_eperm();

    let fcpxml = ConfinedPath::new(tmp.path(), Path::new("a.fcpxml")).unwrap();
    let otio = ConfinedPath::new(tmp.path(), Path::new("a.otio")).unwrap();
    let mlt = ConfinedPath::new(tmp.path(), Path::new("a.kdenlive")).unwrap();

    export_fcpxml_1_10("demo", &edl, &[], &[], &fcpxml).expect("fcpxml without hard links");
    export_otio_json("demo", &edl, &[], &otio).expect("otio without hard links");
    let kden = export_kdenlive_mlt("demo", &tl, &[], &mlt).expect("mlt without hard links");
    assert!(
        kden.warning.is_none(),
        "unexpected kdenlive capability warning without hard links: {:?}",
        kden.warning
    );

    // Collisions must still refuse overwrite without hard links.
    let err = export_otio_json("demo", &edl, &[], &otio).unwrap_err();
    assert!(matches!(err, EdlError::Media(MediaError::TargetExists(_))));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn gap_attack_staged_delivery_no_hardlinks_filesystem() {
    const CHILD: &str = "CLIPNIC_GAP_DELIVERY_NO_HARDLINK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "gap_attack_staged_delivery_no_hardlinks_filesystem",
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
    let src = tmp.path().join("deliverables/final.mp4");
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    fs::write(&src, b"final-mp4-bytes").unwrap();
    let sha = sha256_file(&src).unwrap();

    deny_hardlinks_with_eperm();

    let result = export_ready_ones_and_handoff(tmp.path(), "Demo", &[(src, sha)], "none", |_| {
        Some(-14.0)
    });
    assert!(
        result.is_ok(),
        "export_ready_ones_and_handoff failed on filesystem without hard links: {result:?}"
    );
}
