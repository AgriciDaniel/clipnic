use std::path::Path;
use vh_core::{
    ActionClass, ApprovalDecision, ArtifactHash, ClientRequestId, ConfinedPath, DecisionChannel,
    HerdrPaneId, ProjectKind, ProjectSlug,
};
use vh_ledger::Ledger;

#[test]
fn single_writer_wal_handles_concurrent_idempotent_writes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("ledger.sqlite3");
    let slug = ProjectSlug::parse("wal-race").expect("slug");

    {
        let mut ledger = Ledger::open(&db_path).expect("open");
        ledger
            .create_project(
                &slug,
                "WAL Concurrency",
                ProjectKind::Recorded,
                "Projects/Active/wal-race",
                &ClientRequestId::generate(),
            )
            .expect("create");
    }

    let handles: Vec<_> = (0..5)
        .map(|i| {
            let db = db_path.clone();
            let s = slug.clone();
            std::thread::spawn(move || {
                let mut ledger = Ledger::open(&db).expect("open worker");
                let sha = ArtifactHash::of_slice(format!("artifact-{i}").as_bytes());
                let req = ClientRequestId::parse(&format!("worker-req-{i}")).expect("req");
                // Call twice with the same client_request_id to prove idempotency.
                let seq1 = ledger
                    .record_promoted_artifact(
                        &s,
                        sha,
                        &format!("deliverables/v{i}.mp4"),
                        "cut",
                        "{}",
                        "Rune",
                        &req,
                    )
                    .expect("promote 1");
                let seq2 = ledger
                    .record_promoted_artifact(
                        &s,
                        sha,
                        &format!("deliverables/v{i}.mp4"),
                        "cut",
                        "{}",
                        "Rune",
                        &req,
                    )
                    .expect("promote 2 idempotent");
                assert_eq!(seq1, seq2);
            })
        })
        .collect();

    for h in handles {
        h.join().expect("thread join");
    }

    let ledger = Ledger::open(&db_path).expect("reopen");
    let events = ledger.list_events(&slug).expect("events");
    // 1 create + 5 unique promoted artifacts = 6 strictly monotonic events.
    assert_eq!(events.len(), 6);
    for pair in events.windows(2) {
        assert!(pair[0].ledger_seq < pair[1].ledger_seq);
    }
}

#[test]
fn security_boundaries_zero_percent_asr() {
    let tmp = tempfile::tempdir().expect("tempdir");

    // 1. Symlink escape refused by ConfinedPath.
    let outside = tmp.path().join("outside.txt");
    std::fs::write(&outside, b"secret").expect("write");
    let vault_dir = tmp.path().join("vault");
    std::fs::create_dir_all(&vault_dir).expect("mkdir");
    let link = vault_dir.join("evil-link.mp4");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).expect("symlink");
    #[cfg(unix)]
    assert!(ConfinedPath::new(&vault_dir, &link).is_err());

    // 2. Path traversal refused.
    assert!(ConfinedPath::new(&vault_dir, Path::new("../outside.txt")).is_err());

    // 3. Shell injection in Herdr pane ID refused.
    for payload in ["w1;id", "w1$(whoami)", "w1|cat /etc/passwd", "../pane"] {
        assert!(HerdrPaneId::parse(payload).is_err(), "payload must fail: {payload}");
    }

    // 4. Policy Kernel blocks unapproved Spend/Publish and rejects parameter tampering.
    let mut ledger = Ledger::open_in_memory().expect("ledger");
    let slug = ProjectSlug::parse("sec-test").expect("slug");
    ledger
        .create_project(
            &slug,
            "Sec Test",
            ProjectKind::Hybrid,
            "Projects/Active/sec-test",
            &ClientRequestId::generate(),
        )
        .expect("create");

    let hash_a = ArtifactHash::of_slice(b"spend:10usd");
    let hash_b = ArtifactHash::of_slice(b"spend:999usd");

    assert!(
        ledger
            .authorize_and_consume(ActionClass::Spend, hash_a, "api", None)
            .is_err()
    );

    let apr = ledger
        .request_approval(
            &slug,
            ActionClass::Spend,
            hash_a,
            "api",
            "$10",
            "one render batch",
            "cancel job",
            600,
            &ClientRequestId::generate(),
        )
        .expect("request");
    ledger
        .decide_approval(
            &apr.approval_id,
            ApprovalDecision::Approved,
            DecisionChannel::StudioUi,
            &ClientRequestId::generate(),
        )
        .expect("approve");

    // Tampered action_hash must fail even with an approved ID.
    assert!(
        ledger
            .authorize_and_consume(ActionClass::Spend, hash_b, "api", Some(&apr.approval_id))
            .is_err()
    );

    // Exact match succeeds once, replay fails.
    assert!(
        ledger
            .authorize_and_consume(ActionClass::Spend, hash_a, "api", Some(&apr.approval_id))
            .is_ok()
    );
    assert!(
        ledger
            .authorize_and_consume(ActionClass::Spend, hash_a, "api", Some(&apr.approval_id))
            .is_err()
    );
}

#[test]
fn hub_ask_and_answer_roundtrip_in_sqlite_wal() {
    let mut ledger = Ledger::open_in_memory().expect("ledger");
    let slug = ProjectSlug::parse("ask-test").expect("slug");
    ledger
        .create_project(
            &slug,
            "Ask Test",
            ProjectKind::Hybrid,
            "Projects/Active/ask-test",
            &ClientRequestId::generate(),
        )
        .expect("create");

    let q = ledger
        .ask_question(
            &slug,
            "Keep the 0.3s lead pad on Scene 1?",
            &["Yes (0.3s pad)".into(), "Tighter (0.1s)".into()],
            &ClientRequestId::generate(),
        )
        .expect("ask");
    assert_eq!(q.status, "open");
    assert_eq!(ledger.list_questions(&slug).expect("list").len(), 1);

    ledger
        .answer_question(
            &slug,
            &q.question_id,
            "Yes (0.3s pad)",
            &ClientRequestId::generate(),
        )
        .expect("answer");
    let list = ledger.list_questions(&slug).expect("list after");
    assert_eq!(list[0].status, "answered");
    assert_eq!(list[0].answer.as_deref(), Some("Yes (0.3s pad)"));
}
