use std::path::Path;
use std::process::Command;

use super::fixtures;

#[test]
fn gap_attack_fixtures_generated_walk_media_is_nondeterministic() {
    // Two independent threads generate replacement.mkv with no supplied walk-vault.
    let empty_target = tempfile::tempdir().unwrap();
    let target_a = empty_target.path().to_path_buf();
    let target_b = empty_target.path().to_path_buf();

    let h1 = std::thread::spawn(move || {
        let p = fixtures::walk_media(&target_a, "replacement.mkv");
        vh_media::sha256_file(&p).unwrap()
    });
    let h2 = std::thread::spawn(move || {
        let p = fixtures::walk_media(&target_b, "replacement.mkv");
        vh_media::sha256_file(&p).unwrap()
    });

    let sha1 = h1.join().unwrap();
    let sha2 = h2.join().unwrap();
    assert_eq!(
        sha1, sha2,
        "fixtures::walk_media generated nondeterministic bytes across two runs: {sha1:?} != {sha2:?}"
    );
}

#[cfg(unix)]
#[test]
fn gap_attack_fixtures_missing_espeak_ng_handling() {
    const CHILD: &str = "CLIPNIC_GAP_MISSING_ESPEAK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let bin_dir = tempfile::tempdir().unwrap();
        // Expose ffmpeg and ffprobe, but omit espeak-ng from PATH.
        for tool in ["ffmpeg", "ffprobe"] {
            let found = Command::new("sh")
                .args(["-c", &format!("command -v {tool}")])
                .output()
                .unwrap();
            assert!(found.status.success(), "host missing {tool}");
            let real = String::from_utf8(found.stdout).unwrap();
            let real_path = Path::new(real.trim());
            std::os::unix::fs::symlink(real_path, bin_dir.path().join(tool)).unwrap();
        }
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "jobs::gap_attack_fixtures::gap_attack_fixtures_missing_espeak_ng_handling",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("PATH", bin_dir.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let panic_body = stderr
            .split_once("panicked at ")
            .and_then(|(_, rest)| rest.split_once('\n'))
            .map_or("", |(_, body)| body);
        assert!(
            !output.status.success() && panic_body.contains("sudo dnf install espeak-ng"),
            "missing espeak-ng caused an opaque panic without naming espeak-ng:\nstderr: {stderr}"
        );
        return;
    }

    let empty_target = tempfile::tempdir().unwrap();
    let path = fixtures::walk_media(empty_target.path(), "replacement.mkv");
    assert!(path.is_file());
}

#[cfg(unix)]
#[test]
fn gap_attack_fixtures_missing_ffmpeg_handling() {
    const CHILD: &str = "CLIPNIC_GAP_MISSING_FFMPEG_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let bin_dir = tempfile::tempdir().unwrap();
        // Expose espeak-ng so walk_media gets past speech generation, but omit ffmpeg.
        let found = Command::new("sh")
            .args(["-c", "command -v espeak-ng"])
            .output()
            .unwrap();
        if found.status.success() {
            let real = String::from_utf8(found.stdout).unwrap();
            std::os::unix::fs::symlink(Path::new(real.trim()), bin_dir.path().join("espeak-ng"))
                .unwrap();
        }
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "jobs::gap_attack_fixtures::gap_attack_fixtures_missing_ffmpeg_handling",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("PATH", bin_dir.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let panic_body = stderr
            .split_once("panicked at ")
            .and_then(|(_, rest)| rest.split_once('\n'))
            .map_or("", |(_, body)| body);
        assert!(
            !output.status.success() && panic_body.contains("sudo dnf install ffmpeg"),
            "missing ffmpeg caused an opaque unwrap panic without naming ffmpeg:\nstderr: {stderr}"
        );
        return;
    }

    let empty_target = tempfile::tempdir().unwrap();
    let _ = fixtures::walk_media(empty_target.path(), "replacement.mkv");
}
