use vh_ledger::Ledger;

#[test]
fn empty_ledger_with_projects_needs_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("_system/ledger.sqlite3");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::create_dir_all(dir.path().join("Projects/Active/film")).unwrap();
    std::fs::write(&path, []).unwrap();
    for open in [Ledger::open, Ledger::open_read_only] {
        assert!(
            open(&path)
                .err()
                .is_some_and(|e| e.to_string().contains("zero-byte"))
        );
        assert_eq!(path.metadata().unwrap().len(), 0);
    }
    std::fs::remove_dir(dir.path().join("Projects/Active/film")).unwrap();
    Ledger::open(&path).unwrap();
}

#[test]
fn failed_mcp_task_logs_only_known_operation() {
    use vh_ledger::{CreateTaskParams, TaskStatus};
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = Ledger::open(&dir.path().join("_system/ledger.sqlite3")).unwrap();
    let (task, _) = ledger
        .create_or_get_task(&CreateTaskParams {
            idempotency_key: "private-key".into(),
            workspace_slug: "demo".into(),
            kind: "media.transcribe".into(),
            current_step: "starting".into(),
            ttl_ms: 60000,
        })
        .unwrap();
    ledger
        .update_task_progress(
            &task.task_id,
            TaskStatus::Failed,
            100,
            "failed",
            None,
            None,
            Some("private-prompt"),
        )
        .unwrap();
    let raw = std::fs::read_to_string(dir.path().join("_system/logs/failures.jsonl")).unwrap();
    assert!(!raw.contains("private"));
    let entry: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(entry["operation"], "transcribe");
    assert_eq!(entry["source"], "mcp");
}
