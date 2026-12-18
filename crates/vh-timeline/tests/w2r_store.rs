use std::fs;
use vh_timeline::{
    ProjectTimeline, TimelineError, TimelineHistory, TimelineMarker, TimelineOp, read_timeline_json,
};

#[test]
fn w2r_corrupt_sidecar_recovery() {
    check_recovery(false);
    check_recovery(true);
}

fn check_recovery(edit: bool) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    let mut h = TimelineHistory::load_or_init(root, "SidecarCorrupt", &[]).expect("init");
    if edit {
        h.apply_ops(
            "user",
            "edit",
            &[TimelineOp::SetMarker {
                marker: TimelineMarker {
                    marker_id: "m1".into(),
                    timeline_ms: 500,
                    label: "m1".into(),
                },
            }],
        )
        .expect("op");
        h.save_atomic(root).expect("save");
    }

    let doc: serde_json::Value =
        serde_json::from_str(&read_timeline_json(root).expect("read").expect("present"))
            .expect("parse");
    let slot = doc["history_slot"].as_bool().expect("slot");
    let sidecar_path = root.join("work").join(if slot {
        "timeline.history.1.json"
    } else {
        "timeline.history.0.json"
    });
    fs::write(&sidecar_path, b"{corrupt sidecar json").expect("corrupt sidecar");

    // 1. Loading fails with a JSON error (project cannot be opened).
    let load_err = TimelineHistory::load_if_exists(root).expect_err("must fail on corrupt sidecar");
    assert!(
        matches!(load_err, TimelineError::Json(_)),
        "expected Json error, got {load_err:?}"
    );

    let original = fs::read(TimelineHistory::timeline_file(root)).unwrap();
    let (_, backup) =
        TimelineHistory::recover_corrupt(root, ProjectTimeline::default()).expect("recover");
    assert_eq!(fs::read(root.join("work").join(&backup)).unwrap(), original);
    let suffix = backup.strip_prefix("timeline.json").unwrap();
    let name = sidecar_path.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        fs::read(sidecar_path.with_file_name(format!("{name}{suffix}"))).unwrap(),
        b"{corrupt sidecar json"
    );
    let fresh = TimelineHistory::load_if_exists(root).unwrap().unwrap();
    assert_eq!(fresh.current.timeline.markers.len(), 0);
    assert!(!fresh.can_undo());
    assert!(fresh.generation > h.generation);
    assert!(matches!(
        h.save_atomic(root),
        Err(TimelineError::Conflict { .. })
    ));
    let current = read_timeline_json(root).unwrap().unwrap();
    let doc: serde_json::Value = serde_json::from_str(&current).unwrap();
    let new_slot = u8::from(doc["history_slot"].as_bool().unwrap());
    assert!(
        root.join(format!("work/timeline.history.{new_slot}.json"))
            .is_file()
    );
    assert!(TimelineHistory::recover_corrupt(root, ProjectTimeline::default()).is_err());
}
