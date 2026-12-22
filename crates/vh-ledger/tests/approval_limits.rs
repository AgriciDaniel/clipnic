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

#[test]
fn card_text_cannot_hide_or_reorder_itself() {
    let (_tmp, _, mut ledger, slug) = setup_ledger();
    let mut request = |target: &str, cost: &str, blast: &str| {
        ledger
            .request_approval(
                &slug,
                ActionClass::Spend,
                ArtifactHash::of_slice(b"a"),
                target,
                cost,
                blast,
                "undo",
                600,
                &ClientRequestId::generate(),
            )
            .is_ok()
    };
    // Ordinary text, including other scripts and joined emoji in the free text.
    assert!(request("flow:attack-h1:s1", "€12,50", "un clip, une fois"));
    assert!(request("обложка-1", "up to $3", "👩\u{200d}💻 \u{645}\u{6cc}\u{200c}\u{634}\u{648}\u{62f}\nline two"));
    // Names that need joiners or variation marks, and spaces inside a number.
    assert!(request("\u{645}\u{6cc}\u{200c}\u{634}\u{648}\u{62f}", "1\u{a0}000 \u{20ac}", "one clip"));
    assert!(request("\u{2764}\u{fe0f}\u{200d}\u{1f525}-shot", "$1", "one clip"));
    assert!(!request("s1", "$1          $900", "one clip"), "a gap pushes the cost out of view");
    for bad in [
        "a\u{ad}b", "a\u{34f}b", "a\u{2800}b", "a\u{3164}b", "a\u{fe01}b", "a\u{200d}b",
        "\u{645}\u{200c}\u{200c}\u{645}", "a\u{e0101}b",
        "a\nb", "a\tb", "a\0b", "a\u{1b}[2Kb", "a\u{200b}b", "a\u{202e}b", "a\u{2066}b",
        "a\u{feff}b", "a\u{e0041}b", "a\u{85}b",
    ] {
        assert!(!request(bad, "$1", "one clip"), "target {bad:?}");
        assert!(!request("s1", bad, "one clip"), "cost {bad:?}");
    }
    assert!(!request("s1", "$1", "one clip \u{202e}001$ ylno"));
    assert!(!request("s1", " ", "one clip"), "spend without a cost");
}
