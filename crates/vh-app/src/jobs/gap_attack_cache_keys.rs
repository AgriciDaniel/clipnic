use std::collections::HashMap;
use std::fs;
use std::sync::Arc;

use vh_core::ProjectSlug;

use super::{JobQueue, Strip, file_stamp};

fn setup_cached_queue(path: &std::path::Path) -> (JobQueue, ProjectSlug, Arc<super::AudioCuts>) {
    let mut queue = JobQueue::new();
    queue.worker_probe = Some(Arc::new(|| {}));
    let slug = ProjectSlug::parse("cache-key-test").unwrap();

    // Populate filmstrip ready cache directly through the real key type.
    queue.spawn_load_clip_filmstrip(
        slug.clone(),
        1,
        vec![("c1".to_owned(), path.to_path_buf(), 0.0, 1.0)],
        &HashMap::new(),
    );
    {
        let mut pool = queue.strips.lock().unwrap();
        let key: Strip = pool
            .waiting
            .pop_front()
            .or_else(|| pool.running.keys().next().cloned())
            .expect("initial strip key");
        pool.running.remove(&key);
        pool.ready.insert(key, Vec::new());
    }

    // Populate waveform cache.
    queue.spawn_stitched_waveform(slug.clone(), 1, vec![(path.to_path_buf(), 0.0, 1.0)]);
    let wave_cuts = queue
        .waves
        .lock()
        .unwrap()
        .latest
        .as_ref()
        .unwrap()
        .cuts
        .clone();
    (queue, slug, wave_cuts)
}

#[test]
fn gap_attack_plain_read_does_not_rebuild_filmstrip_or_waveform() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    fs::write(&path, b"media-bytes-v1").unwrap();

    let before_stamp = file_stamp(&path);
    let (queue, slug, first_wave) = setup_cached_queue(&path);

    // Plain read of the file must not alter stamp or trigger rebuilds.
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes, b"media-bytes-v1");
    assert_eq!(file_stamp(&path), before_stamp);

    queue.spawn_load_clip_filmstrip(
        slug.clone(),
        2,
        vec![("c1".to_owned(), path.clone(), 0.0, 1.0)],
        &HashMap::new(),
    );
    assert!(
        queue.strips.lock().unwrap().waiting.is_empty(),
        "plain read caused a needless filmstrip rebuild"
    );

    queue.spawn_stitched_waveform(slug, 2, vec![(path, 0.0, 1.0)]);
    let second_wave = queue
        .waves
        .lock()
        .unwrap()
        .latest
        .as_ref()
        .unwrap()
        .cuts
        .clone();
    assert!(
        Arc::ptr_eq(&first_wave, &second_wave),
        "plain read caused a needless waveform rebuild"
    );
}

#[cfg(unix)]
#[test]
fn gap_attack_rapid_inplace_same_size_forged_mtime_overwrite() {
    use std::io::Write as _;
    use std::os::unix::fs::MetadataExt as _;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    fs::write(&path, b"AAAAAAAA").unwrap();
    let orig = fs::metadata(&path).unwrap();

    let (queue, slug, first_wave) = setup_cached_queue(&path);

    // Immediately overwrite in-place with identical length and forged original mtime, no sleep.
    let mut f = fs::File::options()
        .write(true)
        .truncate(true)
        .open(&path)
        .unwrap();
    f.write_all(b"BBBBBBBB").unwrap();
    f.set_modified(orig.modified().unwrap()).unwrap();
    drop(f);

    let after = fs::metadata(&path).unwrap();
    assert_eq!(after.ino(), orig.ino());
    assert_eq!(after.len(), orig.len());
    assert_eq!(after.modified().unwrap(), orig.modified().unwrap());

    queue.spawn_load_clip_filmstrip(
        slug.clone(),
        2,
        vec![("c1".to_owned(), path.clone(), 0.0, 1.0)],
        &HashMap::new(),
    );
    assert!(
        !queue.strips.lock().unwrap().waiting.is_empty(),
        "rapid in-place overwrite with forged mtime reused stale filmstrip"
    );

    queue.spawn_stitched_waveform(slug, 2, vec![(path, 0.0, 1.0)]);
    let second_wave = queue
        .waves
        .lock()
        .unwrap()
        .latest
        .as_ref()
        .unwrap()
        .cuts
        .clone();
    assert!(
        !Arc::ptr_eq(&first_wave, &second_wave),
        "rapid in-place overwrite with forged mtime reused stale waveform"
    );
}
