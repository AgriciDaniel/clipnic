use std::{fs, path::Path};
use vh_timeline::TimelineHistory as History;

fn load(root: &Path) -> History {
    History::load_if_exists(root).unwrap().unwrap()
}
fn edit(h: &mut History, title: &str) {
    let mut t = h.current.timeline.clone();
    title.clone_into(&mut t.title);
    h.commit_timeline("Studio", "edit", t);
}
fn append(root: &Path, h: &History, w: &str, n: u64) {
    History::append_journal_entry(
        root,
        w,
        n,
        h.saved_base(),
        h.generation,
        h.undo_count(),
        h.redo_count(),
        &h.current,
    )
    .unwrap();
}
const J: &str = "work/timeline.journal";

#[test]
fn ga_neon_foreign_journal() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let mut h = History::load_or_init(a.path(), "A", &[]).unwrap();
    let other = History::load_or_init(b.path(), "B", &[]).unwrap();
    assert_eq!(h.saved_base(), other.saved_base());
    edit(&mut h, "A-private");
    append(a.path(), &h, "a", 1);
    fs::copy(a.path().join(J), b.path().join(J)).unwrap();
    assert_eq!(load(b.path()).current.timeline.title, "B");
}

#[test]
fn ga_neon_second_crash_retains_recovered_undo() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let mut h = History::load_or_init(p, "initial", &[]).unwrap();
    edit(&mut h, "first");
    append(p, &h, "a", 1);
    let mut reopened = load(p);
    assert_eq!(reopened.current.timeline.title, "first");
    edit(&mut reopened, "second");
    append(p, &reopened, "b", 1);
    let mut again = load(p);
    assert_eq!(again.current.timeline.title, "second");
    again.undo().unwrap();
    assert_eq!(again.current.timeline.title, "first");
}

#[test]
fn ga_neon_idle_window_close_preserves_other_writer() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let mut a = History::load_or_init(p, "initial", &[]).unwrap();
    edit(&mut a, "saved");
    append(p, &a, "a", 1);
    a.save_atomic_checkpoint(p, "a", 1).unwrap();
    History::reset_journal(p, "a", 1, false);
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut b = load(p);
            edit(&mut b, "pending");
            append(p, &b, "b", 1);
        })
        .join()
        .unwrap();
    });
    assert_eq!(load(p).current.timeline.title, "pending");
    History::reset_journal(p, "a", 1, true);
    assert_eq!(load(p).current.timeline.title, "pending");
}

#[test]
fn ga_neon_corrupt_middle_must_not_silently_revive_undone_edit() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let mut h = History::load_or_init(p, "initial", &[]).unwrap();
    edit(&mut h, "unwanted");
    append(p, &h, "a", 1);
    edit(&mut h, "later");
    append(p, &h, "a", 2);
    for n in 3..=4 {
        h.undo().unwrap();
        append(p, &h, "a", n);
    }
    assert_eq!(load(p).current.timeline.title, "initial");
    let mut data = fs::read(p.join(J)).unwrap();
    let second = data
        .windows(4)
        .enumerate()
        .filter(|(_, v)| *v == b"VHJ1")
        .nth(1)
        .unwrap()
        .0;
    data[second + 8] ^= 1;
    fs::write(p.join(J), data).unwrap();
    if let Ok(Some(result)) = History::load_if_exists(p) {
        assert_eq!(
            result.current.timeline.title, "initial",
            "must signal damage if recovery stops early"
        );
    }
}

#[test]
fn ga_neon_growth_undo_redo_checkpoint_and_cli() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let mut h = History::load_or_init(p, "initial", &[]).unwrap();
    for n in 1..=100 {
        edit(&mut h, &format!("{n}{}", "x".repeat(6000)));
        append(p, &h, "a", n);
    }
    assert!(fs::metadata(p.join(J)).unwrap().len() > 524288);
    for n in 101..=150 {
        h.undo().unwrap();
        append(p, &h, "a", n);
    }
    for n in 151..=170 {
        h.redo().unwrap();
        append(p, &h, "a", n);
    }
    let mut r = load(p);
    assert_eq!((r.undo_count(), r.redo_count()), (20, 30));
    assert_eq!(r.current.timeline.title, h.current.timeline.title);
    r.save_atomic_checkpoint(p, "a", 170).unwrap();
    let mut cli = load(p);
    assert_eq!((cli.undo_count(), cli.redo_count()), (20, 30));
    edit(&mut cli, "external");
    cli.save_atomic(p).unwrap();
    edit(&mut r, "stale");
    append(p, &r, "a", 171);
    assert_eq!(load(p).current.timeline.title, "external");
    assert!(r.save_atomic(p).is_err());
}

#[test]
fn ga_neon_stale_window_cannot_destroy_current_journal() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let mut a = History::load_or_init(p, "initial", &[]).unwrap();
    let mut stale = load(p);
    edit(&mut a, "saved");
    a.save_atomic_checkpoint(p, "a", 1).unwrap();
    edit(&mut a, "pending");
    append(p, &a, "a", 2);
    assert_eq!(load(p).current.timeline.title, "pending");
    edit(&mut stale, "conflict");
    append(p, &stale, "b", 1);
    assert!(stale.save_atomic_checkpoint(p, "b", 1).is_err());
    assert_eq!(load(p).current.timeline.title, "pending");
}
