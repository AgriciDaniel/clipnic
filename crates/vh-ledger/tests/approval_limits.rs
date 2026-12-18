use rusqlite::{Connection, params};

use vh_core::{
    ActionClass, ApprovalDecision, ArtifactHash, ClientRequestId, DecisionChannel, ProjectKind,
    ProjectSlug,
};
use vh_ledger::{Ledger, LedgerError};

fn setup_ledger() -> (tempfile::TempDir, std::path::PathBuf, Ledger, ProjectSlug) {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("ledger.sqlite");
    let mut ledger = Ledger::open(&db_path).unwrap();
    let slug = ProjectSlug::parse("attack-h1").unwrap();
    ledger
        .create_project(
            &slug,
            "Attack H1",
            ProjectKind::Recorded,
            "attack-h1",
            &ClientRequestId::generate(),
        )
        .unwrap();
    (tmp, db_path, ledger, slug)
}

#[test]
fn ttl_boundary() {
    let (_tmp, _, mut ledger, slug) = setup_ledger();
    let mut request = |ttl| {
        ledger.request_approval(
            &slug,
            ActionClass::Publish,
            ArtifactHash::of_slice(b"a"),
            "youtube",
            "$0",
            "public",
            "undo",
            ttl,
            &ClientRequestId::generate(),
        )
    };
    assert!(request(86400).is_ok());
    for ttl in [i64::MAX, 86401] {
        assert!(matches!(
            request(ttl),
            Err(LedgerError::PolicyDenied { .. })
        ));
    }
    assert_eq!(ledger.list_approvals(&slug).unwrap().len(), 1);
}

fn check_expiry(expiry: &str) {
    let (_tmp, path, mut ledger, slug) = setup_ledger();
    let apr = ledger
        .request_approval(
            &slug,
            ActionClass::Publish,
            ArtifactHash::of_slice(b"a"),
            "youtube",
            "$0",
            "public",
            "undo",
            300,
            &ClientRequestId::generate(),
        )
        .unwrap();
    Connection::open(path)
        .unwrap()
        .execute(
            "UPDATE approvals SET expires_at=?1 WHERE approval_id=?2",
            params![expiry, &apr.approval_id],
        )
        .unwrap();
    assert!(matches!(
        ledger.decide_approval(
            &apr.approval_id,
            ApprovalDecision::Approved,
            DecisionChannel::StudioUi,
            &ClientRequestId::generate()
        ),
        Err(LedgerError::PolicyDenied { .. })
    ));
    let row = &ledger.list_approvals(&slug).unwrap()[0];
    assert_eq!(row.human_decision, ApprovalDecision::Pending);
    assert!(row.decided_at.is_none());
}

#[test]
fn expired_decision() {
    check_expiry("2000-01-01T00:00:00Z");
}

#[test]
fn malformed_decision() {
    check_expiry("invalid");
}
