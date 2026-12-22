//! H1: approvals for paid or destructive actions can only be granted by a human in the
//! Clipnic UI. Agents (MCP, CLI, scripts) may request or deny, never grant.

use rusqlite::{Connection, params};

use vh_core::{
    ActionClass, ApprovalDecision, ClientRequestId, DecisionChannel, ProjectKind, ProjectSlug,
};
use vh_ledger::{Ledger, LedgerError};

fn setup() -> (tempfile::TempDir, std::path::PathBuf, Ledger, ProjectSlug) {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("ledger.sqlite");
    let mut ledger = Ledger::open(&db_path).unwrap();
    let slug = ProjectSlug::parse("human-gate").unwrap();
    ledger
        .create_project(
            &slug,
            "Human gate",
            ProjectKind::Recorded,
            "human-gate",
            &ClientRequestId::generate(),
        )
        .unwrap();
    (tmp, db_path, ledger, slug)
}

fn request(ledger: &mut Ledger, slug: &ProjectSlug, class: ActionClass, target: &str) -> String {
    ledger
        .request_approval(
            slug,
            class,
            vh_core::action_hash_for(class, slug, target),
            target,
            "$1",
            "one clip",
            "delete file",
            600,
            &ClientRequestId::generate(),
        )
        .unwrap()
        .approval_id
}

#[test]
fn agent_channel_cannot_grant_approval() {
    let (_tmp, _, mut ledger, slug) = setup();
    let id = request(&mut ledger, &slug, ActionClass::Spend, "flow:human-gate:s1");
    let err = ledger
        .decide_approval(
            &id,
            ApprovalDecision::Approved,
            DecisionChannel::Agent,
            &ClientRequestId::generate(),
        )
        .expect_err("an agent must not be able to grant an approval");
    assert!(matches!(err, LedgerError::PolicyDenied { .. }), "{err:?}");
    let apr = ledger.get_approval(&id).unwrap().unwrap();
    assert_eq!(apr.human_decision, ApprovalDecision::Pending);
}

#[test]
fn agent_channel_can_deny_approval() {
    let (_tmp, _, mut ledger, slug) = setup();
    let id = request(&mut ledger, &slug, ActionClass::Publish, "youtube");
    ledger
        .decide_approval(
            &id,
            ApprovalDecision::Denied,
            DecisionChannel::Agent,
            &ClientRequestId::generate(),
        )
        .expect("denying is always allowed");
    let apr = ledger.get_approval(&id).unwrap().unwrap();
    assert_eq!(apr.human_decision, ApprovalDecision::Denied);
    assert_eq!(apr.decided_by, Some(DecisionChannel::Agent));
}

#[test]
fn only_ui_granted_approval_is_consumable() {
    let (_tmp, _, mut ledger, slug) = setup();
    let target = "flow:human-gate:s1";
    let id = request(&mut ledger, &slug, ActionClass::Spend, target);
    ledger
        .decide_approval(
            &id,
            ApprovalDecision::Approved,
            DecisionChannel::StudioUi,
            &ClientRequestId::generate(),
        )
        .unwrap();
    let apr = ledger.get_approval(&id).unwrap().unwrap();
    assert_eq!(apr.decided_by, Some(DecisionChannel::StudioUi));
    ledger
        .authorize_and_consume(
            ActionClass::Spend,
            vh_core::action_hash_for(ActionClass::Spend, &slug, target),
            target,
            Some(&id),
        )
        .expect("a UI-granted approval is consumable once");
}

#[test]
fn approval_marked_approved_outside_the_ui_is_not_consumable() {
    // Models a forged or legacy row: approved, but not by the Studio UI.
    let (_tmp, path, mut ledger, slug) = setup();
    let target = "flow:human-gate:s2";
    let id = request(&mut ledger, &slug, ActionClass::Spend, target);
    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE approvals SET human_decision='approved', decided_at='2026-12-18T00:00:00Z' WHERE approval_id=?1",
            params![&id],
        )
        .unwrap();
    let err = ledger
        .authorize_and_consume(
            ActionClass::Spend,
            vh_core::action_hash_for(ActionClass::Spend, &slug, target),
            target,
            Some(&id),
        )
        .expect_err("approval not granted in the UI must not authorize anything");
    assert!(matches!(err, LedgerError::PolicyDenied { .. }), "{err:?}");
}

#[test]
fn run_code_class_round_trips_and_old_ledgers_migrate() {
    let (_tmp, path, ledger, slug) = setup();
    drop(ledger);
    // Rewind the approvals table to the shape shipped before this change: the CHECK list
    // lacks run-code and there is no decided_by column. Keep one approved legacy row.
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "DROP TABLE approvals;
             CREATE TABLE approvals (
                approval_id TEXT PRIMARY KEY,
                project_slug TEXT NOT NULL REFERENCES projects(slug),
                action_class TEXT NOT NULL CHECK(action_class IN (
                    'spend', 'cloud-upload', 'publish',
                    'external-message', 'destructive-delete', 'git-push'
                )),
                action_hash TEXT NOT NULL,
                target TEXT NOT NULL,
                cost_ceiling TEXT NOT NULL,
                blast_radius TEXT NOT NULL,
                rollback_plan TEXT NOT NULL,
                human_decision TEXT NOT NULL CHECK(human_decision IN ('pending', 'approved', 'denied')),
                decided_at TEXT,
                expires_at TEXT NOT NULL,
                consumed_at TEXT
             );
             INSERT INTO approvals VALUES ('apr-old', 'human-gate', 'publish', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 't', '$0', 'b',
                'r', 'approved', '2026-01-01T00:00:00Z', '2999-01-01T00:00:00Z', NULL);",
        )
        .unwrap();
    let mut ledger = Ledger::open(&path).expect("old ledger opens and migrates");
    let old = ledger.get_approval("apr-old").unwrap().unwrap();
    assert_eq!(old.human_decision, ApprovalDecision::Approved);
    assert_eq!(old.decided_by, None, "legacy approvals were not granted in the UI");
    let id = request(&mut ledger, &slug, ActionClass::RunCode, "remotion:render:sandboxes/r");
    let apr = ledger.get_approval(&id).unwrap().unwrap();
    assert_eq!(apr.action_class, ActionClass::RunCode);
    assert_eq!(ActionClass::parse("run-code"), Some(ActionClass::RunCode));
    // Opening again is a no-op.
    drop(ledger);
    Ledger::open(&path).expect("second open after migration");
}

#[test]
fn a_repeat_request_explains_itself_only_when_the_approved_content_changed() {
    let (_tmp, _, mut ledger, slug) = setup();
    let target = "flow:human-gate:s1";
    let mut ask = |content: Option<&[u8]>, approve: bool| {
        let hash = content.map_or_else(
            || vh_core::action_hash_for(ActionClass::Spend, &slug, target),
            vh_core::ArtifactHash::of_slice,
        );
        let id = ledger
            .request_approval(
                &slug,
                ActionClass::Spend,
                hash,
                target,
                "$1",
                "one clip",
                "delete file",
                600,
                &ClientRequestId::generate(),
            )
            .unwrap()
            .approval_id;
        let all = ledger.list_approvals(&slug).unwrap();
        let reason = all[0].asks_again_because(&all);
        assert_eq!(all[0].approval_id, id);
        if approve {
            ledger
                .decide_approval(
                    &id,
                    ApprovalDecision::Approved,
                    DecisionChannel::StudioUi,
                    &ClientRequestId::generate(),
                )
                .unwrap();
        }
        reason
    };
    assert_eq!(ask(None, true), None, "first request");
    assert_eq!(ask(Some(b"v1"), false), None, "an old name-only approval proves no edit");
    assert_eq!(ask(Some(b"v1"), true), None, "nothing bound to content was approved yet");
    assert_eq!(ask(Some(b"v1"), false), None, "same content");
    assert!(ask(Some(b"v2"), false).unwrap().contains("edited"));
    assert!(ask(Some(b"v2"), true).unwrap().contains("edited"), "still not approved");
    assert_eq!(ask(Some(b"v2"), false), None, "the edit is approved now");
}
