use std::{fs, path::Path};
use vh_edl::export_ready_ones_and_handoff;

fn deliver(root: &Path, src: &Path, value: f64) -> Result<(), vh_edl::EdlError> {
    let sha = vh_media::sha256_file(src)?;
    export_ready_ones_and_handoff(root, "Test", &[(src.to_owned(), sha)], "", |_| Some(value))?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn round2_ancestor() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("video.mp4"), b"private").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
    assert!(deliver(root.path(), &root.path().join("link/video.mp4"), -12.).is_err());
    assert!(!root.path().join("ready ones/video.mp4").exists());
}

#[cfg(unix)]
#[test]
fn round2_handoff_link() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("video.mp4");
    fs::write(&src, b"video").unwrap();
    let md = root.path().join("HANDOFF.md");
    std::os::unix::fs::symlink("missing", &md).unwrap();
    assert!(deliver(root.path(), &src, -12.).is_err());
    assert!(md.is_symlink());
    assert!(!root.path().join("ready ones/video.mp4").exists());
}

#[test]
fn round2_rollback() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("video.mp4");
    fs::write(&src, b"video").unwrap();
    fs::create_dir(root.path().join("HANDOFF.md")).unwrap();
    assert!(deliver(root.path(), &src, -12.).is_err());
    assert!(!root.path().join("ready ones/video.mp4").exists());
}

#[test]
fn round2_batch() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("first.mp4");
    let b = root.path().join("second.mp4");
    fs::write(&a, b"a").unwrap();
    fs::write(&b, b"b").unwrap();
    let sha = vh_media::sha256_file(&a).unwrap();
    fs::write(root.path().join("HANDOFF.md"), "prior").unwrap();
    assert!(
        export_ready_ones_and_handoff(root.path(), "Test", &[(a, sha), (b, sha)], "", |_| None)
            .is_err()
    );
    assert!(!root.path().join("ready ones/first.mp4").exists());
    assert_eq!(
        fs::read_to_string(root.path().join("HANDOFF.md")).unwrap(),
        "prior"
    );
}

#[test]
fn round2_nonfinite() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("video.mp4");
    fs::write(&src, b"video").unwrap();
    for value in [f64::NEG_INFINITY, f64::NAN, f64::INFINITY] {
        deliver(root.path(), &src, value).unwrap();
        assert!(
            fs::read_to_string(root.path().join("HANDOFF.md"))
                .unwrap()
                .contains("not measured")
        );
    }
}

#[test]
fn round2_measure_copy() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("video.mp4");
    fs::write(&src, b"video").unwrap();
    let measure = |path: &Path| {
        if path == src {
            return -8.;
        }
        fs::write(&src, b"changed").unwrap();
        assert_eq!(fs::read(path).unwrap(), b"video");
        -18.
    };
    let sha = vh_media::sha256_file(&src).unwrap();
    export_ready_ones_and_handoff(root.path(), "Test", &[(src.clone(), sha)], "", |path| {
        Some(measure(path))
    })
    .unwrap();
    assert_eq!(
        fs::read(root.path().join("ready ones/video.mp4")).unwrap(),
        b"video"
    );
    assert!(
        fs::read_to_string(root.path().join("HANDOFF.md"))
            .unwrap()
            .contains("-18.0 LUFS")
    );
}

#[test]
fn round2_duplicate_name_preserves_previous_delivery() {
    let root = tempfile::tempdir().unwrap();
    let previous = root.path().join("previous.mp4");
    fs::write(&previous, b"original").unwrap();
    deliver(root.path(), &previous, -14.).unwrap();
    let md = root.path().join("HANDOFF.md");
    let before = fs::read(&md).unwrap();
    let files = ["v1", "v2"].map(|version| {
        let dir = root.path().join(version);
        fs::create_dir(&dir).unwrap();
        let src = dir.join("final.mp4");
        fs::write(&src, version).unwrap();
        let hash = vh_media::sha256_file(&src).unwrap();
        (src, hash)
    });
    assert!(matches!(
        export_ready_ones_and_handoff(root.path(), "Test", &files, "", |_| None),
        Err(vh_edl::EdlError::DeliveryConflict(_))
    ));
    assert!(!root.path().join("ready ones/final.mp4").exists());
    assert_eq!(fs::read(md).unwrap(), before);
    assert_eq!(
        fs::read(root.path().join("ready ones/previous.mp4")).unwrap(),
        b"original"
    );
}
