pub mod capability_routing;
pub use capability_routing::{
    CapabilityRouteRecord, CapabilitySyncSummary, match_capability_routes_from_vault_read_only,
};

pub mod chat;
pub mod sidebar;
pub use chat::{
    ConversationRecord, ConversationSnapshot, CriticVerdictRecord, MessageRecord, MessageStatus,
    NewConversationParams, NewMessageParams, RenderJobRecord,
};

pub mod tasks;
pub use tasks::{
    CreateTaskParams, McpTaskRecord, MrtrPayload, MrtrSigner, StepTrouble, TaskStatus,
};

use std::path::Path;
use jiff::Timestamp;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use vh_core::{
    ActionClass, AnnotationStatus, ApprovalDecision, ArtifactHash, ClientRequestId,
    DecisionChannel, FrameAnnotation, LifecycleStage, ProjectKind, ProjectSlug, ProjectSummary, ReviewVerdict,
    SceneCard, SceneStatus,
};

pub const LEDGER_SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Error)]
pub enum LedgerError {
    #[error(
        "Found a zero-byte ledger.sqlite3 with existing projects. Restore the ledger from backup before reopening the vault."
    )]
    EmptyLedger,

    #[error("sqlite error: {0}")]
    Sql(#[from] rusqlite::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("core validation error: {0}")]
    Core(#[from] vh_core::CoreError),

    #[error("project not found: {0}")]
    ProjectNotFound(String),

    #[error("project already exists: {0}")]
    ProjectExists(String),

    #[error("invalid stage transition from {from} to {to}: {reason}")]
    StageGateFailed {
        from: LifecycleStage,
        to: LifecycleStage,
        reason: String,
    },

    #[error("policy denied ({action_class}): {reason}")]
    PolicyDenied {
        action_class: String,
        reason: String,
    },

    #[error("scene not found: {0}")]
    SceneNotFound(String),

    #[error("approval not found: {0}")]
    ApprovalNotFound(String),

    #[error("conversation not found: {0}")]
    ConversationNotFound(String),

    #[error("message not found: {0}")]
    MessageNotFound(String),

    #[error("task not found: {0}")]
    TaskNotFound(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub slug: ProjectSlug,
    pub title: String,
    pub kind: ProjectKind,
    pub vault_path: String,
    pub stage: LifecycleStage,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactRecord {
    pub sha256: ArtifactHash,
    pub project_slug: ProjectSlug,
    pub rel_path: String,
    pub artifact_type: String,
    pub decoded_ok: bool,
    pub ffprobe_json: String,
    pub produced_by_role: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub approval_id: String,
    pub project_slug: ProjectSlug,
    pub action_class: ActionClass,
    pub action_hash: ArtifactHash,
    pub target: String,
    pub cost_ceiling: String,
    pub blast_radius: String,
    pub rollback_plan: String,
    pub human_decision: ApprovalDecision,
    pub decided_at: Option<String>,
    pub expires_at: String,
    pub consumed_at: Option<String>,
    /// Who decided. Only `StudioUi` approvals can authorize an action.
    #[serde(default)]
    pub decided_by: Option<DecisionChannel>,
}

impl ApprovalRecord {
    /// Why the person is asked for something they already approved, in words for the card.
    ///
    /// Contract: `Some` exactly when the last approval a person granted for this action class
    /// and target covered other content than this request does. `newest_first` is the project's
    /// list as [`Ledger::list_approvals`] returns it.
    pub fn asks_again_because(&self, newest_first: &[Self]) -> Option<&'static str> {
        let last = newest_first
            .iter()
            .skip_while(|a| a.approval_id != self.approval_id)
            .skip(1)
            .find(|a| {
                a.human_decision == ApprovalDecision::Approved
                    && a.project_slug == self.project_slug
                    && a.action_class == self.action_class
                    && a.target == self.target
            })?;
        // Approvals from 0.2.2 and earlier covered the target name only, so they say nothing about
        // whether the content changed.
        let name_only =
            vh_core::action_hash_for(last.action_class, &last.project_slug, &last.target);
        (last.action_hash != self.action_hash && last.action_hash != name_only)
            .then_some("Asking again because this was edited after you approved it.")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewRecord {
    pub review_id: String,
    pub project_slug: ProjectSlug,
    pub artifact_sha256: ArtifactHash,
    pub reviewer_role: String,
    pub verdict: ReviewVerdict,
    pub criteria_json: String,
    pub notes: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedgerEvent {
    pub ledger_seq: i64,
    pub schema_version: i64,
    pub client_request_id: String,
    pub project_slug: ProjectSlug,
    pub event_type: String,
    pub actor_role: String,
    pub artifact_sha256: Option<ArtifactHash>,
    pub payload_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentQuestionRecord {
    pub question_id: String,
    pub project_slug: ProjectSlug,
    pub question: String,
    pub options: Vec<String>,
    pub answer: Option<String>,
    pub status: String,
    pub created_at: String,
    pub answered_at: Option<String>,
}

/// Proof of a successful [`Ledger::authorize_and_consume`] call.
///
/// ```compile_fail,E0451
/// use vh_core::{ActionClass, ArtifactHash};
/// use vh_ledger::ConsumedApprovalToken;
/// let forged = ConsumedApprovalToken {
///     approval_id: "forged".into(),
///     action_class: ActionClass::Publish,
///     action_hash: ArtifactHash::of_slice(b"anything"),
///     target: "youtube".into(),
/// };
/// ```
#[derive(Debug, Clone)]
pub struct ConsumedApprovalToken {
    approval_id: String,
    action_class: ActionClass,
    action_hash: ArtifactHash,
    target: String,
}

impl ConsumedApprovalToken {
    pub fn approval_id(&self) -> &str {
        &self.approval_id
    }
    pub fn action_class(&self) -> ActionClass {
        self.action_class
    }
    pub fn action_hash(&self) -> ArtifactHash {
        self.action_hash
    }
    pub fn target(&self) -> &str {
        &self.target
    }
}

fn check_approval_expiry(
    expiry: &str,
    now_ts: Timestamp,
    action_class: &str,
) -> Result<(), LedgerError> {
    let exp_ts: Timestamp = expiry.parse().map_err(|_| LedgerError::PolicyDenied {
        action_class: action_class.to_owned(),
        reason: "invalid approval expires_at".to_owned(),
    })?;
    if now_ts >= exp_ts {
        return Err(LedgerError::PolicyDenied {
            action_class: action_class.to_owned(),
            reason: "approval token has expired".to_owned(),
        });
    }

    Ok(())
}

pub struct Ledger {
    conn: Connection,
    read_only: bool,
}

fn encode_sqlite_uri_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    // Collapse redundant leading slashes so `//tmp/db` does not become `file://tmp/db`
    // (which SQLite rejects as a non-localhost URI authority).
    let normalized = if raw.starts_with("//") {
        let trimmed = raw.trim_start_matches('/');
        format!("/{trimmed}")
    } else {
        raw.into_owned()
    };
    let mut encoded = String::with_capacity(normalized.len());
    for ch in normalized.chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            ' ' => encoded.push_str("%20"),
            _ => encoded.push(ch),
        }
    }
    encoded
}

fn verify_read_only_connection(conn: &Connection) -> Result<(), LedgerError> {
    let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
    let _ = conn.pragma_update(None, "query_only", "ON");
    // Query sqlite_master to force SQLite to read page 1 and detect WAL/SHM creation
    // failures immediately on read-only mounts or 0o555 directories.
    let _: i64 = conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get(0))?;
    Ok(())
}

fn ensure_project_keys(conn: &Connection) -> rusqlite::Result<()> {
    const SCHEMA: &str = include_str!("schema.sql");
    // Recheck under the writer lock if another opener could be migrating too.
    let legacy = |db: &Connection, table: &str| {
        db.query_row(
            "SELECT count(*) = 1 FROM pragma_table_info(?1) WHERE pk > 0",
            [table],
            |row| row.get::<_, bool>(0),
        )
    };
    if !legacy(conn, "artifacts")? && !legacy(conn, "scene_cards")? {
        return conn.execute_batch(SCHEMA);
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let artifacts = legacy(&tx, "artifacts")?;
    let scenes = legacy(&tx, "scene_cards")?;
    if artifacts {
        // Complete partially initialized legacy schemas before renaming the pair.
        tx.execute_batch(SCHEMA)?;
        tx.execute_batch(
            "DROP INDEX IF EXISTS idx_artifacts_project;
            DROP INDEX IF EXISTS idx_reviews_artifact;
            ALTER TABLE artifacts RENAME TO legacy_artifacts;
            ALTER TABLE reviews RENAME TO legacy_reviews;",
        )?;
    }
    if scenes {
        tx.execute_batch("ALTER TABLE scene_cards RENAME TO legacy_scene_cards;")?;
    }
    tx.execute_batch(SCHEMA)?;
    if artifacts {
        // A promotion event survived even when the old global key dropped the row.
        // Recover that project's path and role, sharing only hash-specific probe data.
        tx.execute_batch("INSERT INTO artifacts SELECT * FROM legacy_artifacts;
            INSERT INTO artifacts
            SELECT a.sha256,e.project_slug,json_extract(e.payload_json,'$.rel_path'),
                   json_extract(e.payload_json,'$.artifact_type'),a.decoded_ok,a.ffprobe_json,e.actor_role,e.created_at
            FROM ledger_events e JOIN legacy_artifacts a ON a.sha256=e.artifact_sha256
            WHERE e.event_type='artifact.promoted' AND json_valid(e.payload_json)
              AND json_type(e.payload_json,'$.rel_path')='text'
              AND json_type(e.payload_json,'$.artifact_type')='text'
            ORDER BY e.ledger_seq
            ON CONFLICT(project_slug,sha256) DO NOTHING;")?;
        // A review alone cannot establish a local path or a verified promotion.
        tx.execute_batch(
            "INSERT INTO artifacts
            SELECT artifact_sha256,project_slug,'','unknown',0,'{}','unknown',min(created_at)
            FROM legacy_reviews GROUP BY project_slug,artifact_sha256
            ON CONFLICT(project_slug,sha256) DO NOTHING;
            INSERT INTO reviews SELECT * FROM legacy_reviews;
            DROP TABLE legacy_reviews;
            DROP TABLE legacy_artifacts;",
        )?;
    }
    if scenes {
        tx.execute_batch(
            "INSERT INTO scene_cards SELECT * FROM legacy_scene_cards;
            DROP TABLE legacy_scene_cards;",
        )?;
    }
    tx.commit()
}

fn init_connection(conn: &Connection) -> Result<(), LedgerError> {
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;",
    )?;
    ensure_project_keys(conn)?;
    ensure_approvals_schema(conn)?;
    ensure_chat_schema_migrations(conn)?;
    tasks::ensure_tasks_schema_conn(conn)?;
    Ok(())
}

/// Refusal text for any approval not granted by a person in the Clipnic window.
pub const HUMAN_ONLY_APPROVAL: &str =
    "approvals can only be granted by a person in the Clipnic window (Final check or Approvals)";

/// Refusal text for a spend request that does not say what it may cost.
pub const COST_REQUIRED: &str =
    "a spend request must state its cost ceiling, so the person can see what they approve";

/// Each character of `text`, and whether a person cannot see it or it changes how the text around
/// it is shown: controls, invisible characters and text-direction marks. Joiners and variation
/// marks are fine after a letter or sign that is not ASCII, where Persian, Hindi and emoji need
/// them.
fn mark_hidden(text: &str) -> impl Iterator<Item = (char, bool)> {
    let mut prev = ' ';
    text.chars().map(move |c| {
        let joiner = |c| matches!(c, '\u{200c}' | '\u{200d}');
        let needed = (joiner(c) || matches!(c, '\u{fe00}'..='\u{fe0f}'))
            && !prev.is_ascii()
            && prev != c
            && !joiner(prev);
        prev = c;
        let hidden = c.is_control()
            || matches!(c,
                '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}'
                | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}'
                | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}');
        (c, hidden && !needed)
    })
}

fn hides_text(text: &str) -> bool {
    mark_hidden(text).any(|(_, hidden)| hidden)
}

/// `text` on one line, with `\u{fffd}` in place of every character that would be hidden. For text
/// that must be shown and cannot be refused, such as a prompt.
pub fn show_hidden(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    mark_hidden(&line)
        .map(|(c, hidden)| if hidden { '\u{fffd}' } else { c })
        .collect()
}

/// Whether `text` holds three or more spaces in a row, enough to push the rest out of view.
fn has_wide_gap(text: &str) -> bool {
    let mut run = 0;
    text.chars().any(|c| {
        run = if c.is_whitespace() { run + 1 } else { 0 };
        run > 2
    })
}

/// Checks the text an approval card shows.
///
/// Contract: when this passes, a spend request states a cost, and the target and cost hold no
/// known invisible or reordering character. Look-alike letters are not noticed.
fn check_card_text(
    action_class: ActionClass,
    target: &str,
    cost_ceiling: &str,
    blast_radius: &str,
) -> Result<(), LedgerError> {
    let refuse = |reason: &str| {
        Err(LedgerError::PolicyDenied {
            action_class: action_class.as_str().to_owned(),
            reason: reason.to_owned(),
        })
    };
    if action_class == ActionClass::Spend && cost_ceiling.trim().is_empty() {
        return refuse(COST_REQUIRED);
    }
    // The blast radius is free text in any language, so only marks that override the direction of
    // the text beside it are refused there.
    if hides_text(target)
        || hides_text(cost_ceiling)
        || has_wide_gap(cost_ceiling)
        || blast_radius
            .chars()
            .any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return refuse("approval text must not contain control, invisible or text-direction characters, or wide gaps");
    }
    Ok(())
}

const APPROVAL_COLUMNS: &str = "approval_id, project_slug, action_class, action_hash, target,
    cost_ceiling, blast_radius, rollback_plan, human_decision, decided_at, expires_at,
    consumed_at, decided_by";

type ApprovalRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
);

fn approval_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ApprovalRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
        r.get(9)?,
        r.get(10)?,
        r.get(11)?,
        r.get(12)?,
    ))
}

fn approval_from_row(row: ApprovalRow) -> Result<ApprovalRecord, LedgerError> {
    let (id, slug_s, cls_s, hash_s, target, cost, blast, roll, dec_s, dec_at, exp, cons, by) = row;
    Ok(ApprovalRecord {
        approval_id: id,
        project_slug: ProjectSlug::parse(&slug_s)?,
        action_class: ActionClass::parse(&cls_s).unwrap_or(ActionClass::Spend),
        action_hash: hash_s.parse()?,
        target,
        cost_ceiling: cost,
        blast_radius: blast,
        rollback_plan: roll,
        human_decision: ApprovalDecision::parse(&dec_s).unwrap_or(ApprovalDecision::Pending),
        decided_at: dec_at,
        expires_at: exp,
        consumed_at: cons,
        decided_by: by.as_deref().and_then(DecisionChannel::parse),
    })
}

const APPROVALS_V2_TABLE: &str = "CREATE TABLE approvals_v2 (
    approval_id TEXT PRIMARY KEY,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    action_class TEXT NOT NULL CHECK(action_class IN (
        'spend', 'cloud-upload', 'publish',
        'external-message', 'destructive-delete', 'git-push', 'run-code'
    )),
    action_hash TEXT NOT NULL,
    target TEXT NOT NULL,
    cost_ceiling TEXT NOT NULL,
    blast_radius TEXT NOT NULL,
    rollback_plan TEXT NOT NULL,
    human_decision TEXT NOT NULL CHECK(human_decision IN ('pending', 'approved', 'denied')),
    decided_at TEXT,
    expires_at TEXT NOT NULL,
    consumed_at TEXT,
    decided_by TEXT CHECK(decided_by IS NULL OR decided_by IN ('studio-ui', 'agent'))
)";

fn approvals_table_is_current(conn: &Connection) -> Result<bool, LedgerError> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'approvals'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(sql.is_some_and(|sql| sql.contains("'run-code'") && sql.contains("decided_by")))
}

/// Ledgers created before the human approval gate lack the `run-code` class and the
/// `decided_by` column. SQLite cannot change a CHECK constraint in place, so rebuild the
/// table in one transaction. Existing rows keep `decided_by = NULL`, which never authorizes.
fn ensure_approvals_schema(conn: &Connection) -> Result<(), LedgerError> {
    if approvals_table_is_current(conn)? {
        return Ok(());
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| -> Result<(), LedgerError> {
        // Another process may have migrated between the check and the lock.
        if approvals_table_is_current(conn)? {
            return Ok(());
        }
        conn.execute_batch(APPROVALS_V2_TABLE)?;
        conn.execute_batch(
            "INSERT INTO approvals_v2 (approval_id, project_slug, action_class, action_hash,
                target, cost_ceiling, blast_radius, rollback_plan, human_decision, decided_at,
                expires_at, consumed_at, decided_by)
             SELECT approval_id, project_slug, action_class, action_hash, target, cost_ceiling,
                blast_radius, rollback_plan, human_decision, decided_at, expires_at,
                consumed_at, NULL
             FROM approvals;
             DROP TABLE approvals;
             ALTER TABLE approvals_v2 RENAME TO approvals;
             CREATE INDEX IF NOT EXISTS idx_approvals_project
                ON approvals(project_slug, human_decision);",
        )?;
        Ok(())
    })();
    match result {
        Ok(()) => conn.execute_batch("COMMIT")?,
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(err);
        }
    }
    Ok(())
}

fn message_columns(conn: &Connection) -> Result<Vec<String>, LedgerError> {
    let mut stmt = conn.prepare("PRAGMA table_info(messages)")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn ensure_chat_schema_migrations(conn: &Connection) -> Result<(), LedgerError> {
    let existing_columns = message_columns(conn)?;
    if !existing_columns.iter().any(|col| col == "status") {
        conn.execute(
            "ALTER TABLE messages ADD COLUMN status TEXT NOT NULL DEFAULT 'completed'",
            [],
        )?;
    }
    if !existing_columns.iter().any(|col| col == "attachments_json") {
        conn.execute(
            "ALTER TABLE messages ADD COLUMN attachments_json TEXT NOT NULL DEFAULT '[]'",
            [],
        )?;
    }
    Ok(())
}

fn check_empty_ledger(path: &Path) -> Result<(), LedgerError> {
    use std::io::ErrorKind;
    let Some(system) = path.parent().filter(|p| p.ends_with("_system")) else {
        return Ok(());
    };
    if !path.ends_with("ledger.sqlite3") || !path.metadata().is_ok_and(|m| m.len() == 0) {
        return Ok(());
    }
    let active = system.with_file_name("Projects").join("Active");
    match std::fs::read_dir(active) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                Err(LedgerError::EmptyLedger)
            } else {
                Ok(())
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(vh_core::CoreError::Io(e).into()),
    }
}

impl Ledger {
    pub fn open(path: &Path) -> Result<Self, LedgerError> {
        check_empty_ledger(path)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(vh_core::CoreError::Io)?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        init_connection(&conn)?;
        Ok(Self {
            conn,
            read_only: false,
        })
    }

    /// Opens an existing SQLite ledger strictly read-only without running DDL migrations
    /// or write PRAGMAs.
    ///
    /// First attempts standard `SQLITE_OPEN_READ_ONLY` and verifies a real schema read.
    /// If WAL/SHM creation fails (such as on a read-only mount or `0o555` directory),
    /// falls back to SQLite URI mode with `?mode=ro&immutable=1`.
    pub fn open_read_only(path: &Path) -> Result<Self, LedgerError> {
        check_empty_ledger(path)?;
        let ro_flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if let Ok(conn) = Connection::open_with_flags(path, ro_flags)
            && verify_read_only_connection(&conn).is_ok()
        {
            return Ok(Self {
                conn,
                read_only: true,
            });
        }

        let uri = format!("file:{}?mode=ro&immutable=1", encode_sqlite_uri_path(path));
        let uri_flags = ro_flags | OpenFlags::SQLITE_OPEN_URI;
        let conn = Connection::open_with_flags(&uri, uri_flags)?;
        verify_read_only_connection(&conn)?;
        Ok(Self {
            conn,
            read_only: true,
        })
    }

    pub fn open_in_memory() -> Result<Self, LedgerError> {
        let conn = Connection::open_in_memory()?;
        init_connection(&conn)?;
        Ok(Self {
            conn,
            read_only: false,
        })
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub(crate) fn table_exists(&self, table_name: &str) -> Result<bool, LedgerError> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
                params![table_name],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    fn now_iso() -> String {
        Timestamp::now().to_string()
    }

    // Reserve the WAL writer before reading so contention uses the busy timeout.
    fn write_transaction(&mut self) -> rusqlite::Result<rusqlite::Transaction<'_>> {
        self.conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
    }

    pub fn create_project(
        &mut self,
        slug: &ProjectSlug,
        title: &str,
        kind: ProjectKind,
        vault_path: &str,
        req_id: &ClientRequestId,
    ) -> Result<ProjectRecord, LedgerError> {
        let now = Self::now_iso();
        let tx = self.write_transaction()?;
        let exists: Option<String> = tx
            .query_row(
                "SELECT slug FROM projects WHERE slug = ?1",
                params![slug.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Err(LedgerError::ProjectExists(slug.to_string()));
        }

        tx.execute(
            "INSERT INTO projects (slug, title, kind, vault_path, stage, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'draft', ?5, ?5)",
            params![slug.as_str(), title, kind.as_str(), vault_path, &now],
        )?;

        Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "project.created",
            "Nova (Secretary)",
            None,
            &serde_json::json!({ "title": title, "kind": kind.as_str() }),
            &now,
        )?;
        tx.commit()?;

        Ok(ProjectRecord {
            slug: slug.clone(),
            title: title.to_owned(),
            kind,
            vault_path: vault_path.to_owned(),
            stage: LifecycleStage::Draft,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_project(&self, slug: &ProjectSlug) -> Result<ProjectRecord, LedgerError> {
        self.conn
            .query_row(
                "SELECT slug, title, kind, vault_path, stage, created_at, updated_at
                 FROM projects WHERE slug = ?1",
                params![slug.as_str()],
                |r| {
                    let slug_s: String = r.get(0)?;
                    let kind_s: String = r.get(2)?;
                    let stage_s: String = r.get(4)?;
                    Ok((
                        slug_s,
                        r.get::<_, String>(1)?,
                        kind_s,
                        r.get::<_, String>(3)?,
                        stage_s,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| LedgerError::ProjectNotFound(slug.to_string()))
            .and_then(|(slug_s, title, kind_s, vault_path, stage_s, created_at, updated_at)| {
                Ok(ProjectRecord {
                    slug: ProjectSlug::parse(&slug_s)?,
                    title,
                    kind: ProjectKind::parse(&kind_s).unwrap_or(ProjectKind::Recorded),
                    vault_path,
                    stage: LifecycleStage::parse(&stage_s).unwrap_or(LifecycleStage::Draft),
                    created_at,
                    updated_at,
                })
            })
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectSummary>, LedgerError> {
        Ok(self
            .sidebar_projects()?
            .into_iter()
            .filter(|(_, info)| !info.archived)
            .map(|(project, _)| project)
            .collect())
    }

    // Read-only clients can open vaults before the desktop has migrated them.
    fn sidebar_source(&self) -> Result<&'static str, LedgerError> {
        if self.read_only && !self.table_exists("project_sidebar")? {
            return Ok(
                "(SELECT NULL AS slug, NULL AS pin, 0 AS archived, NULL AS trashed WHERE 0)",
            );
        }
        Ok("project_sidebar")
    }

    pub fn sidebar_projects(&self) -> Result<Vec<(ProjectSummary, sidebar::Info)>, LedgerError> {
        let sidebar = self.sidebar_source()?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT p.slug, p.title, p.kind, p.stage,
                    (SELECT a.sha256 FROM artifacts a WHERE a.project_slug = p.slug ORDER BY a.created_at DESC LIMIT 1),
                    (SELECT COUNT(*) FROM frame_annotations f WHERE f.project_slug = p.slug AND f.status IN ('open', 'dispatched')),
                    (SELECT COUNT(*) FROM approvals ap WHERE ap.project_slug = p.slug AND ap.human_decision = 'pending'),
                    s.pin, coalesce(s.archived,0),
                    max(p.created_at,p.updated_at,
                        coalesce((SELECT max(m.created_at) FROM conversations c JOIN messages m ON c.id=m.conversation_id WHERE c.project_slug=p.slug AND m.role IN ('user','assistant')),''),
                        coalesce((SELECT max(a.created_at) FROM artifacts a WHERE a.project_slug=p.slug),''),
                        coalesce((SELECT max(r.finished_at) FROM render_jobs r WHERE r.project_slug=p.slug),''))
             FROM projects p LEFT JOIN {sidebar} s ON s.slug=p.slug
             WHERE s.trashed IS NULL
             ORDER BY s.pin IS NULL, s.pin, 10 DESC, p.rowid DESC",
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                sidebar::Info {
                    pin: r.get(7)?,
                    archived: r.get(8)?,
                    activity: r
                        .get::<_, String>(9)?
                        .parse::<Timestamp>()
                        .map_or(std::time::UNIX_EPOCH, Into::into),
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (slug_s, title, kind_s, stage_s, sha_opt, open_ann, pend_app, info) = row?;
            let latest_sha256 = sha_opt.and_then(|s| s.parse().ok());
            out.push((
                ProjectSummary {
                    slug: ProjectSlug::parse(&slug_s)?,
                    title,
                    kind: ProjectKind::parse(&kind_s).unwrap_or(ProjectKind::Recorded),
                    stage: LifecycleStage::parse(&stage_s).unwrap_or(LifecycleStage::Draft),
                    latest_sha256,
                    open_annotations: open_ann.max(0) as usize,
                    pending_approvals: pend_app.max(0) as usize,
                },
                info,
            ));
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_promoted_artifact(
        &mut self,
        slug: &ProjectSlug,
        sha256: ArtifactHash,
        rel_path: &str,
        artifact_type: &str,
        ffprobe_json: &str,
        produced_by_role: &str,
        req_id: &ClientRequestId,
    ) -> Result<i64, LedgerError> {
        let now = Self::now_iso();
        let tx = self.write_transaction()?;
        tx.execute(
            "INSERT INTO artifacts
             (sha256, project_slug, rel_path, artifact_type, decoded_ok, ffprobe_json, produced_by_role, created_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7)
             ON CONFLICT(project_slug,sha256) DO UPDATE SET
               rel_path=excluded.rel_path, artifact_type=excluded.artifact_type,
               decoded_ok=1, ffprobe_json=excluded.ffprobe_json,
               produced_by_role=excluded.produced_by_role, created_at=excluded.created_at
             WHERE artifacts.decoded_ok=0",
            params![
                sha256.to_hex(),
                slug.as_str(),
                rel_path,
                artifact_type,
                ffprobe_json,
                produced_by_role,
                &now
            ],
        )?;
        tx.execute(
            "UPDATE projects SET updated_at = ?1 WHERE slug = ?2",
            params![&now, slug.as_str()],
        )?;
        let seq = Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "artifact.promoted",
            produced_by_role,
            Some(sha256),
            &serde_json::json!({ "rel_path": rel_path, "artifact_type": artifact_type }),
            &now,
        )?;
        tx.commit()?;
        Ok(seq)
    }

    pub fn list_artifacts(&self, slug: &ProjectSlug) -> Result<Vec<ArtifactRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT sha256, project_slug, rel_path, artifact_type, decoded_ok, ffprobe_json, produced_by_role, created_at
             FROM artifacts WHERE project_slug = ?1 ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![slug.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (sha_s, slug_s, rel_path, artifact_type, dec, ffprobe_json, role, created_at) =
                row?;
            out.push(ArtifactRecord {
                sha256: sha_s.parse()?,
                project_slug: ProjectSlug::parse(&slug_s)?,
                rel_path,
                artifact_type,
                decoded_ok: dec != 0,
                ffprobe_json,
                produced_by_role: role,
                created_at,
            });
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_review(
        &mut self,
        slug: &ProjectSlug,
        artifact_sha256: ArtifactHash,
        reviewer_role: &str,
        verdict: ReviewVerdict,
        criteria_json: &str,
        notes: &str,
        req_id: &ClientRequestId,
    ) -> Result<ReviewRecord, LedgerError> {
        let now = Self::now_iso();
        let review_id = format!("rev-{}", ulid::Ulid::new());
        let tx = self.write_transaction()?;
        tx.execute(
            "INSERT INTO reviews (review_id, project_slug, artifact_sha256, reviewer_role, verdict, criteria_json, notes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                &review_id,
                slug.as_str(),
                artifact_sha256.to_hex(),
                reviewer_role,
                verdict.as_str(),
                criteria_json,
                notes,
                &now
            ],
        )?;
        Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "review.recorded",
            reviewer_role,
            Some(artifact_sha256),
            &serde_json::json!({ "review_id": &review_id, "verdict": verdict.as_str(), "notes": notes }),
            &now,
        )?;
        tx.commit()?;
        Ok(ReviewRecord {
            review_id,
            project_slug: slug.clone(),
            artifact_sha256,
            reviewer_role: reviewer_role.to_owned(),
            verdict,
            criteria_json: criteria_json.to_owned(),
            notes: notes.to_owned(),
            created_at: now,
        })
    }

    pub fn list_reviews(&self, slug: &ProjectSlug) -> Result<Vec<ReviewRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT review_id, project_slug, artifact_sha256, reviewer_role, verdict, criteria_json, notes, created_at
             FROM reviews WHERE project_slug = ?1 ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![slug.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, slug_s, sha_s, role, verdict_s, criteria_json, notes, created_at) = row?;
            out.push(ReviewRecord {
                review_id: id,
                project_slug: ProjectSlug::parse(&slug_s)?,
                artifact_sha256: sha_s.parse()?,
                reviewer_role: role,
                verdict: ReviewVerdict::parse(&verdict_s).unwrap_or(ReviewVerdict::Dissent),
                criteria_json,
                notes,
                created_at,
            });
        }
        Ok(out)
    }

    /// Enforces the 6-stage evidence lifecycle gate (`draft` -> `live`).
    pub fn advance_stage(
        &mut self,
        slug: &ProjectSlug,
        target: LifecycleStage,
        artifact_sha256: Option<ArtifactHash>,
        actor_role: &str,
        req_id: &ClientRequestId,
    ) -> Result<i64, LedgerError> {
        let current = self.get_project(slug)?.stage;
        if target.rank() != current.rank().saturating_add(1) {
            return Err(LedgerError::StageGateFailed {
                from: current,
                to: target,
                reason: "stages must advance one step at a time".to_owned(),
            });
        }

        // Gate 1: Draft -> TechnicalCheck requires a decoded, hashed artifact.
        if matches!(target, LifecycleStage::TechnicalCheck | LifecycleStage::HumanAccepted) {
            let Some(sha) = artifact_sha256 else {
                return Err(LedgerError::StageGateFailed {
                    from: current,
                    to: target,
                    reason: "exact artifact_sha256 is required".to_owned(),
                });
            };
            let decoded: Option<i64> = self
                .conn
                .query_row(
                    "SELECT decoded_ok FROM artifacts WHERE sha256 = ?1 AND project_slug = ?2",
                    params![sha.to_hex(), slug.as_str()],
                    |r| r.get(0),
                )
                .optional()?;
            if decoded != Some(1) {
                return Err(LedgerError::StageGateFailed {
                    from: current,
                    to: target,
                    reason: "artifact has not passed full decode verification".to_owned(),
                });
            }

            // Gate 2: EditorialReview -> HumanAccepted requires a Pass review on that exact SHA-256
            // and zero unresolved Fail verdicts on that exact SHA-256.
            if target == LifecycleStage::HumanAccepted {
                let pass_count: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM reviews WHERE artifact_sha256 = ?1 AND project_slug = ?2 AND verdict = 'pass'",
                    params![sha.to_hex(),slug.as_str()],
                    |r| r.get(0),
                )?;
                let fail_count: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM reviews WHERE artifact_sha256 = ?1 AND project_slug = ?2 AND verdict = 'fail'",
                    params![sha.to_hex(),slug.as_str()],
                    |r| r.get(0),
                )?;
                if pass_count == 0 || fail_count > 0 {
                    return Err(LedgerError::StageGateFailed {
                        from: current,
                        to: target,
                        reason: format!(
                            "requires >=1 pass review and 0 fail reviews on exact hash (pass={pass_count}, fail={fail_count})"
                        ),
                    });
                }
            }
        }

        let now = Self::now_iso();
        let tx = self.write_transaction()?;
        tx.execute(
            "UPDATE projects SET stage = ?1, updated_at = ?2 WHERE slug = ?3",
            params![target.as_str(), &now, slug.as_str()],
        )?;
        let seq = Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "stage.advanced",
            actor_role,
            artifact_sha256,
            &serde_json::json!({ "from": current.as_str(), "to": target.as_str() }),
            &now,
        )?;
        tx.commit()?;
        Ok(seq)
    }

    pub fn upsert_scene_cards(
        &mut self,
        slug: &ProjectSlug,
        scenes: &[SceneCard],
        req_id: &ClientRequestId,
    ) -> Result<i64, LedgerError> {
        let now = Self::now_iso();
        let tx = self.write_transaction()?;
        for s in scenes {
            let criteria = serde_json::to_string(&s.acceptance_criteria)?;
            let status_s = serde_json::to_string(&s.status)?;
            tx.execute(
                "INSERT INTO scene_cards (scene_id, project_slug, title, summary, criteria_json, start_ms, duration_ms, status, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(project_slug, scene_id) DO UPDATE SET
                   title = excluded.title,
                   summary = excluded.summary,
                   criteria_json = excluded.criteria_json,
                   start_ms = excluded.start_ms,
                   duration_ms = excluded.duration_ms,
                   status = excluded.status,
                   updated_at = excluded.updated_at",
                params![
                    &s.scene_id,
                    slug.as_str(),
                    &s.title,
                    &s.summary,
                    &criteria,
                    s.start_ms.cast_signed(),
                    s.duration_ms.cast_signed(),
                    status_s.trim_matches('"'),
                    &now
                ],
            )?;
        }
        let seq = Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "plan.updated",
            "Atlas (Orchestrator)",
            None,
            &serde_json::json!({ "scene_count": scenes.len() }),
            &now,
        )?;
        tx.commit()?;
        Ok(seq)
    }

    pub fn delete_scene_card(
        &mut self,
        slug: &ProjectSlug,
        scene_id: &str,
        req_id: &ClientRequestId,
    ) -> Result<i64, LedgerError> {
        let tx = self.write_transaction()?;
        let deleted = tx.execute(
            "DELETE FROM scene_cards WHERE project_slug = ?1 AND scene_id = ?2",
            params![slug.as_str(), scene_id],
        )?;
        if deleted == 0 {
            return Err(LedgerError::SceneNotFound(scene_id.to_owned()));
        }
        let seq = Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "scene.deleted",
            "Human",
            None,
            &serde_json::json!({ "scene_id": scene_id }),
            &Self::now_iso(),
        )?;
        tx.commit()?;
        Ok(seq)
    }

    pub fn list_scene_cards(&self, slug: &ProjectSlug) -> Result<Vec<SceneCard>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT scene_id, title, summary, criteria_json, start_ms, duration_ms, status
             FROM scene_cards WHERE project_slug = ?1 ORDER BY start_ms ASC",
        )?;
        let rows = stmt.query_map(params![slug.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (scene_id, title, summary, crit_s, start_ms, dur_ms, status_s) = row?;
            let acceptance_criteria: Vec<String> =
                serde_json::from_str(&crit_s).unwrap_or_default();
            let status: SceneStatus =
                serde_json::from_str(&format!("\"{status_s}\"")).unwrap_or(SceneStatus::Planned);
            out.push(SceneCard {
                scene_id,
                project_slug: slug.clone(),
                title,
                summary,
                acceptance_criteria,
                start_ms: start_ms.max(0) as u64,
                duration_ms: dur_ms.max(0) as u64,
                status,
            });
        }
        Ok(out)
    }

    pub fn update_scene_status(
        &mut self,
        slug: &ProjectSlug,
        scene_id: &str,
        status: SceneStatus,
        req_id: &ClientRequestId,
    ) -> Result<i64, LedgerError> {
        let now = Self::now_iso();
        let status_s = serde_json::to_string(&status)?;
        let tx = self.write_transaction()?;
        tx.execute(
            "UPDATE scene_cards SET status = ?1, updated_at = ?2 WHERE scene_id = ?3 AND project_slug = ?4",
            params![status_s.trim_matches('"'), &now, scene_id, slug.as_str()],
        )?;
        let seq = Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "scene.status_updated",
            "Human",
            None,
            &serde_json::json!({ "scene_id": scene_id, "status": status }),
            &now,
        )?;
        tx.commit()?;
        Ok(seq)
    }

    pub fn update_annotation_status(
        &mut self,
        slug: &ProjectSlug,
        annotation_id: &str,
        status: AnnotationStatus,
        req_id: &ClientRequestId,
    ) -> Result<i64, LedgerError> {
        let now = Self::now_iso();
        let status_s = serde_json::to_string(&status)?;
        let tx = self.write_transaction()?;
        tx.execute(
            "UPDATE frame_annotations SET status = ?1 WHERE annotation_id = ?2 AND project_slug = ?3",
            params![status_s.trim_matches('"'), annotation_id, slug.as_str()],
        )?;
        let seq = Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "annotation.status_updated",
            "Human",
            None,
            &serde_json::json!({ "annotation_id": annotation_id, "status": status }),
            &now,
        )?;
        tx.commit()?;
        Ok(seq)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_scorecard(
        &mut self,
        slug: &ProjectSlug,
        artifact_sha256: Option<ArtifactHash>,
        total_score: u8,
        grade: &str,
        ready_for_human_accept: bool,
        payload_json: &str,
        req_id: &ClientRequestId,
    ) -> Result<i64, LedgerError> {
        let now = Self::now_iso();
        let id = format!("sc-{}", ulid::Ulid::new());
        let tx = self.write_transaction()?;
        tx.execute(
            "INSERT INTO scorecards (scorecard_id, project_slug, artifact_sha256, total_score, grade, ready_for_human_accept, payload_json, evaluated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                &id,
                slug.as_str(),
                artifact_sha256.map(ArtifactHash::to_hex),
                i64::from(total_score),
                grade,
                i64::from(ready_for_human_accept),
                payload_json,
                &now
            ],
        )?;
        let seq = Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "scorecard.recorded",
            "Scout (Verifier)",
            artifact_sha256,
            &serde_json::json!({ "score": total_score, "grade": grade, "ready": ready_for_human_accept }),
            &now,
        )?;
        tx.commit()?;
        Ok(seq)
    }

    pub fn latest_scorecard_json(&self, slug: &ProjectSlug) -> Result<Option<String>, LedgerError> {
        self.conn
            .query_row(
                "SELECT payload_json FROM scorecards WHERE project_slug = ?1 ORDER BY evaluated_at DESC LIMIT 1",
                params![slug.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(LedgerError::from)
    }

    pub fn ask_question(
        &mut self,
        slug: &ProjectSlug,
        question: &str,
        options: &[String],
        req_id: &ClientRequestId,
    ) -> Result<AgentQuestionRecord, LedgerError> {
        let now = Self::now_iso();
        let qid = format!("q-{}", ulid::Ulid::new());
        let opts_json = serde_json::to_string(options)?;
        let tx = self.write_transaction()?;
        tx.execute(
            "INSERT INTO agent_questions (question_id, project_slug, question, options_json, status, created_at)
             VALUES (?1, ?2, ?3, ?4, 'open', ?5)",
            params![&qid, slug.as_str(), question, &opts_json, &now],
        )?;
        Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "agent.question_asked",
            "Nova (Secretary)",
            None,
            &serde_json::json!({ "question_id": &qid, "question": question }),
            &now,
        )?;
        tx.commit()?;
        Ok(AgentQuestionRecord {
            question_id: qid,
            project_slug: slug.clone(),
            question: question.to_owned(),
            options: options.to_vec(),
            answer: None,
            status: "open".to_owned(),
            created_at: now,
            answered_at: None,
        })
    }

    pub fn answer_question(
        &mut self,
        slug: &ProjectSlug,
        question_id: &str,
        answer: &str,
        req_id: &ClientRequestId,
    ) -> Result<(), LedgerError> {
        let now = Self::now_iso();
        let tx = self.write_transaction()?;
        tx.execute(
            "UPDATE agent_questions SET answer = ?1, status = 'answered', answered_at = ?2
             WHERE question_id = ?3 AND project_slug = ?4",
            params![answer, &now, question_id, slug.as_str()],
        )?;
        Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "agent.question_answered",
            "Human",
            None,
            &serde_json::json!({ "question_id": question_id, "answer": answer }),
            &now,
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_questions(&self, slug: &ProjectSlug) -> Result<Vec<AgentQuestionRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT question_id, project_slug, question, options_json, answer, status, created_at, answered_at
             FROM agent_questions WHERE project_slug = ?1 ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![slug.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (qid, slug_s, question, opts_s, answer, status, created_at, answered_at) = row?;
            let options: Vec<String> = serde_json::from_str(&opts_s).unwrap_or_default();
            out.push(AgentQuestionRecord {
                question_id: qid,
                project_slug: ProjectSlug::parse(&slug_s)?,
                question,
                options,
                answer,
                status,
                created_at,
                answered_at,
            });
        }
        Ok(out)
    }

    pub fn add_annotation(
        &mut self,
        ann: &FrameAnnotation,
        req_id: &ClientRequestId,
    ) -> Result<i64, LedgerError> {
        let now = Self::now_iso();
        let tx = self.write_transaction()?;
        let status_s = serde_json::to_string(&ann.status)?;
        tx.execute(
            "INSERT INTO frame_annotations
             (annotation_id, project_slug, artifact_sha256, frame_ms, x_norm, y_norm, note, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                &ann.annotation_id,
                ann.project_slug.as_str(),
                ann.artifact_sha256.map(ArtifactHash::to_hex),
                ann.frame_ms.cast_signed(),
                f64::from(ann.x_norm),
                f64::from(ann.y_norm),
                &ann.note,
                status_s.trim_matches('"'),
                &now
            ],
        )?;
        let seq = Self::append_event_tx(
            &tx,
            req_id,
            &ann.project_slug,
            "annotation.added",
            "Human",
            ann.artifact_sha256,
            &serde_json::json!({ "annotation_id": &ann.annotation_id, "frame_ms": ann.frame_ms }),
            &now,
        )?;
        tx.commit()?;
        Ok(seq)
    }

    pub fn list_annotations(
        &self,
        slug: &ProjectSlug,
    ) -> Result<Vec<FrameAnnotation>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT annotation_id, artifact_sha256, frame_ms, x_norm, y_norm, note, status, created_at
             FROM frame_annotations WHERE project_slug = ?1 ORDER BY frame_ms ASC",
        )?;
        let rows = stmt.query_map(params![slug.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, sha_opt, frame_ms, x, y, note, status_s, created_at) = row?;
            let status: AnnotationStatus = serde_json::from_str(&format!("\"{status_s}\""))
                .unwrap_or(AnnotationStatus::Open);
            out.push(FrameAnnotation {
                annotation_id: id,
                project_slug: slug.clone(),
                artifact_sha256: sha_opt.and_then(|s| s.parse().ok()),
                frame_ms: frame_ms.max(0) as u64,
                x_norm: x as f32,
                y_norm: y as f32,
                note,
                status,
                created_at,
            });
        }
        Ok(out)
    }

    /// Records a request for a person to decide. The card text is checked first, see
    /// [`check_card_text`].
    #[allow(clippy::too_many_arguments)]
    pub fn request_approval(
        &mut self,
        slug: &ProjectSlug,
        action_class: ActionClass,
        action_hash: ArtifactHash,
        target: &str,
        cost_ceiling: &str,
        blast_radius: &str,
        rollback_plan: &str,
        ttl_seconds: i64,
        req_id: &ClientRequestId,
    ) -> Result<ApprovalRecord, LedgerError> {
        check_card_text(action_class, target, cost_ceiling, blast_radius)?;
        if ttl_seconds > 86_400 {
            return Err(LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: "approval TTL cannot exceed 86400 seconds".to_owned(),
            });
        }
        let now_ts = Timestamp::now();
        let expires_ts = now_ts
            .checked_add(jiff::Span::new().seconds(ttl_seconds.max(60)))
            .map_err(|_| LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: "approval expiry out of range".to_owned(),
            })?;
        let now = now_ts.to_string();
        let expires_at = expires_ts.to_string();
        let approval_id = format!("apr-{}", ulid::Ulid::new());

        let tx = self.write_transaction()?;
        tx.execute(
            "INSERT INTO approvals
             (approval_id, project_slug, action_class, action_hash, target, cost_ceiling, blast_radius, rollback_plan, human_decision, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9)",
            params![
                &approval_id,
                slug.as_str(),
                action_class.as_str(),
                action_hash.to_hex(),
                target,
                cost_ceiling,
                blast_radius,
                rollback_plan,
                &expires_at
            ],
        )?;
        Self::append_event_tx(
            &tx,
            req_id,
            slug,
            "approval.requested",
            "PolicyKernel",
            Some(action_hash),
            &serde_json::json!({ "approval_id": &approval_id, "action_class": action_class.as_str(), "target": target }),
            &now,
        )?;
        tx.commit()?;

        Ok(ApprovalRecord {
            approval_id,
            project_slug: slug.clone(),
            action_class,
            action_hash,
            target: target.to_owned(),
            cost_ceiling: cost_ceiling.to_owned(),
            blast_radius: blast_radius.to_owned(),
            rollback_plan: rollback_plan.to_owned(),
            human_decision: ApprovalDecision::Pending,
            decided_at: None,
            expires_at,
            consumed_at: None,
            decided_by: None,
        })
    }

    /// Records a decision. Only `DecisionChannel::StudioUi` (a person in the Clipnic window)
    /// may approve; every other channel may only deny.
    pub fn decide_approval(
        &mut self,
        approval_id: &str,
        decision: ApprovalDecision,
        channel: DecisionChannel,
        req_id: &ClientRequestId,
    ) -> Result<(), LedgerError> {
        if decision == ApprovalDecision::Pending {
            return Err(LedgerError::PolicyDenied {
                action_class: "decision".to_owned(),
                reason: "decision must be approved or denied".to_owned(),
            });
        }
        if decision == ApprovalDecision::Approved && channel != DecisionChannel::StudioUi {
            return Err(LedgerError::PolicyDenied {
                action_class: "decision".to_owned(),
                reason: HUMAN_ONLY_APPROVAL.to_owned(),
            });
        }
        let tx = self.write_transaction()?;
        let (slug_s, expiry): (String, String) = tx
            .query_row(
                "SELECT project_slug, expires_at FROM approvals WHERE approval_id = ?1",
                params![approval_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| LedgerError::ApprovalNotFound(approval_id.to_owned()))?;
        let now_ts = Timestamp::now();
        check_approval_expiry(&expiry, now_ts, "decision")?;
        let now = now_ts.to_string();
        let slug = ProjectSlug::parse(&slug_s)?;

        let updated = tx.execute(
            "UPDATE approvals SET human_decision = ?1, decided_at = ?2, decided_by = ?3 WHERE approval_id = ?4 AND human_decision = 'pending' AND consumed_at IS NULL",
            params![decision.as_str(), &now, channel.as_str(), approval_id],
        )?;
        if updated != 1 {
            return Err(LedgerError::PolicyDenied {
                action_class: "decision".to_owned(),
                reason: "approval already decided or consumed".to_owned(),
            });
        }
        Self::append_event_tx(
            &tx,
            req_id,
            &slug,
            "approval.decided",
            if channel == DecisionChannel::StudioUi { "Human" } else { "Agent" },
            None,
            &serde_json::json!({
                "approval_id": approval_id,
                "decision": decision.as_str(),
                "decided_by": channel.as_str(),
            }),
            &now,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Deterministic zero-standing-authority Policy Kernel gate.
    /// Verifies approval exists, matches exact `action_class` + `action_hash` + `target`,
    /// is human-approved, unexpired, and unconsumed, then atomically consumes it (single-use).
    pub fn authorize_and_consume(
        &mut self,
        action_class: ActionClass,
        action_hash: ArtifactHash,
        target: &str,
        approval_id: Option<&str>,
    ) -> Result<ConsumedApprovalToken, LedgerError> {
        self.authorize_and_consume_at(
            action_class,
            action_hash,
            target,
            approval_id,
            Timestamp::now(),
        )
    }

    fn authorize_and_consume_at(
        &mut self,
        action_class: ActionClass,
        action_hash: ArtifactHash,
        target: &str,
        approval_id: Option<&str>,
        now_ts: Timestamp,
    ) -> Result<ConsumedApprovalToken, LedgerError> {
        let Some(apr_id) = approval_id else {
            return Err(LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: "zero standing authority: explicit human approval_id required".to_owned(),
            });
        };

        let now = now_ts.to_string();
        let tx = self.write_transaction()?;
        #[allow(clippy::type_complexity)]
        let row: Option<(String, String, String, String, String, Option<String>, Option<String>)> =
            tx.query_row(
                "SELECT action_class, action_hash, target, human_decision, expires_at, consumed_at,
                        decided_by
                 FROM approvals WHERE approval_id = ?1",
                params![apr_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()?;

        let Some((db_class, db_hash, db_target, db_dec, db_exp, db_consumed, db_by)) = row else {
            return Err(LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: format!("unknown approval_id '{apr_id}'"),
            });
        };

        if db_class != action_class.as_str()
            || db_hash != action_hash.to_hex()
            || db_target != target
        {
            return Err(LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: "approval parameters do not match action_class/action_hash/target"
                    .to_owned(),
            });
        }
        if db_dec != "approved" {
            return Err(LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: format!("approval decision is '{db_dec}', not 'approved'"),
            });
        }
        if db_by.as_deref() != Some(DecisionChannel::StudioUi.as_str()) {
            return Err(LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: HUMAN_ONLY_APPROVAL.to_owned(),
            });
        }
        if db_consumed.is_some() {
            return Err(LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: "approval token already consumed (single-use)".to_owned(),
            });
        }
        check_approval_expiry(&db_exp, now_ts, action_class.as_str())?;

        let updated = tx.execute(
            "UPDATE approvals SET consumed_at = ?1 WHERE approval_id = ?2 AND consumed_at IS NULL",
            params![&now, apr_id],
        )?;
        if updated != 1 {
            return Err(LedgerError::PolicyDenied {
                action_class: action_class.as_str().to_owned(),
                reason: "concurrent approval consumption rejected".to_owned(),
            });
        }
        tx.commit()?;

        Ok(ConsumedApprovalToken {
            approval_id: apr_id.to_owned(),
            action_class,
            action_hash,
            target: target.to_owned(),
        })
    }

    pub fn list_approvals(&self, slug: &ProjectSlug) -> Result<Vec<ApprovalRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {APPROVAL_COLUMNS} FROM approvals WHERE project_slug = ?1 ORDER BY rowid DESC"
        ))?;
        let rows = stmt.query_map(params![slug.as_str()], approval_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(approval_from_row(row?)?);
        }
        Ok(out)
    }

    /// Looks up one approval by id.
    pub fn get_approval(&self, approval_id: &str) -> Result<Option<ApprovalRecord>, LedgerError> {
        let row = self
            .conn
            .query_row(
                &format!("SELECT {APPROVAL_COLUMNS} FROM approvals WHERE approval_id = ?1"),
                params![approval_id],
                approval_row,
            )
            .optional()?;
        row.map(approval_from_row).transpose()
    }

    pub fn list_events(&self, slug: &ProjectSlug) -> Result<Vec<LedgerEvent>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT ledger_seq, schema_version, client_request_id, project_slug, event_type,
                    actor_role, artifact_sha256, payload_json, created_at
             FROM ledger_events WHERE project_slug = ?1 ORDER BY ledger_seq ASC",
        )?;
        let rows = stmt.query_map(params![slug.as_str()], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, ver, req_id, slug_s, ev, actor, sha_opt, payload, created_at) = row?;
            out.push(LedgerEvent {
                ledger_seq: seq,
                schema_version: ver,
                client_request_id: req_id,
                project_slug: ProjectSlug::parse(&slug_s)?,
                event_type: ev,
                actor_role: actor,
                artifact_sha256: sha_opt.and_then(|s| s.parse().ok()),
                payload_json: payload,
                created_at,
            });
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn append_event_tx(
        tx: &rusqlite::Transaction<'_>,
        req_id: &ClientRequestId,
        slug: &ProjectSlug,
        event_type: &str,
        actor_role: &str,
        artifact_sha256: Option<ArtifactHash>,
        payload: &serde_json::Value,
        now: &str,
    ) -> Result<i64, LedgerError> {
        // Idempotent replay: if client_request_id already exists, return its original ledger_seq.
        if let Some(existing_seq) = tx
            .query_row(
                "SELECT ledger_seq FROM ledger_events WHERE client_request_id = ?1",
                params![req_id.as_str()],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(existing_seq);
        }

        tx.execute(
            "INSERT INTO ledger_events
             (schema_version, client_request_id, project_slug, event_type, actor_role, artifact_sha256, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                LEDGER_SCHEMA_VERSION,
                req_id.as_str(),
                slug.as_str(),
                event_type,
                actor_role,
                artifact_sha256.map(ArtifactHash::to_hex),
                serde_json::to_string(payload)?,
                now
            ],
        )?;
        Ok(tx.last_insert_rowid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_writers_create_eight_projects() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("ledger.sqlite3");
        let reader = Ledger::open(&path).expect("initialize");
        let writers: Vec<_> = (0..8)
            .map(|_| Ledger::open(&path).expect("open writer"))
            .collect();
        let start = &std::sync::Barrier::new(writers.len());
        std::thread::scope(|scope| {
            for (i, mut ledger) in writers.into_iter().enumerate() {
                scope.spawn(move || {
                    let name = format!("project-{i}");
                    let slug = ProjectSlug::parse(&name).expect("slug");
                    let request = ClientRequestId::generate();
                    start.wait();
                    ledger
                        .create_project(
                            &slug,
                            &name,
                            ProjectKind::Hybrid,
                            &format!("Projects/Active/{name}"),
                            &request,
                        )
                        .expect("create project");
                });
            }
        });
        assert_eq!(reader.list_projects().expect("projects").len(), 8);
    }

    fn demo_project() -> (Ledger, ProjectSlug) {
        let mut ledger = Ledger::open_in_memory().expect("in-memory WAL");
        let slug = ProjectSlug::parse("demo-cut").expect("slug");
        ledger
            .create_project(
                &slug,
                "Demo Cut",
                ProjectKind::Recorded,
                "Projects/Active/demo-cut",
                &ClientRequestId::generate(),
            )
            .expect("create project");

        (ledger, slug)
    }

    fn pair(ledger: &mut Ledger) -> Result<[ProjectSlug; 2], LedgerError> {
        let slugs = [ProjectSlug::parse("alpha")?, ProjectSlug::parse("beta")?];
        for slug in &slugs {
            ledger.create_project(
                slug,
                slug.as_str(),
                ProjectKind::Recorded,
                &format!("Projects/Active/{slug}"),
                &ClientRequestId::generate(),
            )?;
        }
        Ok(slugs)
    }

    #[test]
    fn shared_hash_has_independent_stage_gates() -> Result<(), LedgerError> {
        use LifecycleStage::{EditorialReview, HumanAccepted, TechnicalCheck};
        let mut ledger = Ledger::open_in_memory()?;
        let [a, b] = pair(&mut ledger)?;
        let sha = ArtifactHash::of_slice(b"shared");
        for slug in [&a, &b] {
            ledger.record_promoted_artifact(
                slug,
                sha,
                "master.mp4",
                "master",
                "{}",
                "Rune",
                &ClientRequestId::generate(),
            )?;
            for stage in [TechnicalCheck, EditorialReview] {
                ledger.advance_stage(
                    slug,
                    stage,
                    Some(sha),
                    "Scout",
                    &ClientRequestId::generate(),
                )?;
            }
        }
        ledger.record_review(
            &a,
            sha,
            "Scout",
            ReviewVerdict::Pass,
            "{}",
            "ok",
            &ClientRequestId::generate(),
        )?;
        assert!(
            ledger
                .advance_stage(
                    &b,
                    HumanAccepted,
                    Some(sha),
                    "Scout",
                    &ClientRequestId::generate()
                )
                .is_err()
        );
        ledger.record_review(
            &a,
            sha,
            "Scout",
            ReviewVerdict::Fail,
            "{}",
            "bad",
            &ClientRequestId::generate(),
        )?;
        ledger.record_review(
            &b,
            sha,
            "Scout",
            ReviewVerdict::Pass,
            "{}",
            "ok",
            &ClientRequestId::generate(),
        )?;
        ledger.advance_stage(
            &b,
            HumanAccepted,
            Some(sha),
            "Scout",
            &ClientRequestId::generate(),
        )?;
        Ok(())
    }

    #[test]
    fn purge_keeps_other_projects_review() -> Result<(), LedgerError> {
        let tmp = tempfile::tempdir().unwrap();
        let mut ledger = Ledger::open_in_memory()?;
        let [a, b] = pair(&mut ledger)?;
        let sha = ArtifactHash::of_slice(b"shared");
        for slug in [&a, &b] {
            ledger.record_promoted_artifact(
                slug,
                sha,
                "master.mp4",
                "master",
                "{}",
                "Rune",
                &ClientRequestId::generate(),
            )?;
        }
        ledger.record_review(
            &b,
            sha,
            "Scout",
            ReviewVerdict::Pass,
            "{}",
            "ok",
            &ClientRequestId::generate(),
        )?;
        std::fs::create_dir_all(tmp.path().join("Projects/Active/alpha")).unwrap();
        ledger.move_project(tmp.path(), &a, false)?;
        ledger.purge_trash(tmp.path(), i64::MAX)?;
        assert!(ledger.get_project(&a).is_err());
        assert_eq!(ledger.list_artifacts(&b)?.len(), 1);
        assert_eq!(ledger.list_reviews(&b)?.len(), 1);
        Ok(())
    }

    #[test]
    fn same_scene_id_keeps_both_titles() -> Result<(), LedgerError> {
        let mut ledger = Ledger::open_in_memory()?;
        let slugs = pair(&mut ledger)?;
        for slug in &slugs {
            let scene = SceneCard {
                scene_id: "shot".into(),
                project_slug: slug.clone(),
                title: slug.as_str().into(),
                summary: String::new(),
                acceptance_criteria: vec![],
                start_ms: 0,
                duration_ms: 1000,
                status: SceneStatus::Planned,
            };

            ledger.upsert_scene_cards(slug, &[scene], &ClientRequestId::generate())?;
        }
        for slug in &slugs {
            assert_eq!(ledger.list_scene_cards(slug)?[0].title, slug.as_str());
        }
        Ok(())
    }

    #[test]
    fn legacy_keys_migrate_once_with_cross_project_review() -> Result<(), LedgerError> {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("legacy.db");
        let conn = Connection::open(&path)?;
        conn.execute_batch("CREATE TABLE artifacts(sha256 TEXT PRIMARY KEY,project_slug TEXT,rel_path TEXT,artifact_type TEXT,decoded_ok INTEGER,ffprobe_json TEXT,produced_by_role TEXT,created_at TEXT);
        CREATE TABLE reviews(review_id TEXT PRIMARY KEY,project_slug TEXT,artifact_sha256 TEXT REFERENCES artifacts(sha256),reviewer_role TEXT,verdict TEXT,criteria_json TEXT,notes TEXT,created_at TEXT);
        CREATE TABLE scene_cards(scene_id TEXT PRIMARY KEY,project_slug TEXT,title TEXT,summary TEXT,criteria_json TEXT,start_ms INTEGER,duration_ms INTEGER,status TEXT,updated_at TEXT);
        INSERT INTO scene_cards VALUES ('intro','alpha','Opening','','[]',0,1000,'planned','now');")?;
        let mut old = Ledger {
            conn,
            read_only: false,
        };
        old.conn.execute_batch(include_str!("schema.sql"))?;
        let [a, b] = pair(&mut old)?;
        let sha = ArtifactHash::of_slice(b"shared");
        old.conn.execute(
            "INSERT INTO artifacts VALUES (?1,'alpha','alpha.mp4','master',1,'{}','Rune','now')",
            [sha.to_hex()],
        )?;
        old.conn.execute(
            "INSERT INTO ledger_events(client_request_id,project_slug,event_type,actor_role,
                artifact_sha256,payload_json,created_at)
             VALUES ('promo','beta','artifact.promoted','Rune',?1,?2,'now')",
            params![sha.to_hex(),r#"{"rel_path":"beta.mp4","artifact_type":"master"}"#],
        )?;
        old.record_review(
            &b,
            sha,
            "Scout",
            ReviewVerdict::Pass,
            "{}",
            "ok",
            &ClientRequestId::generate(),
        )?;
        let orphan = ArtifactHash::of_slice(b"review without promotion");
        old.conn.execute(
            "INSERT INTO artifacts VALUES (?1,'alpha','other.mp4','master',1,'{}','Rune','now')",
            [orphan.to_hex()],
        )?;
        old.record_review(
            &b, orphan, "Scout", ReviewVerdict::Pass, "{}", "ok", &ClientRequestId::generate(),
        )?;
        drop(old);
        for _ in 0..2 {
            let db = Ledger::open(&path)?;
            let files = db.list_artifacts(&b)?;
            assert_eq!(files.len(), 2);
            assert!(files.iter().any(|f| f.sha256 == sha && f.rel_path == "beta.mp4" && f.decoded_ok));
            assert!(files.iter().any(|f| f.sha256 == orphan && !f.decoded_ok));
            assert_eq!(db.list_reviews(&b)?.len(), 2);
            assert_eq!(db.list_scene_cards(&a)?[0].title, "Opening");
            let violations: i64 = db.conn.query_row(
                "SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0),
            )?;
            assert_eq!(violations, 0);
            assert_eq!(
                db.conn.query_row(
                    "SELECT count(*) FROM pragma_table_info('scene_cards') WHERE pk>0",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                2
            );
        }
        let mut db = Ledger::open(&path)?;
        db.record_promoted_artifact(
            &b, orphan, "recovered.mp4", "master", "{}", "Rune", &ClientRequestId::generate(),
        )?;
        assert!(db.list_artifacts(&b)?.iter().all(|f| f.decoded_ok));
        Ok(())
    }

    #[test]
    fn delete_scene_is_project_scoped_and_atomic() -> Result<(), LedgerError> {
        let (mut ledger, slug) = demo_project();
        let scene = SceneCard {
            scene_id: "shot".into(),
            project_slug: slug.clone(),
            title: "Opening".into(),
            summary: String::new(),
            acceptance_criteria: vec![],
            start_ms: 0,
            duration_ms: 1000,
            status: SceneStatus::Planned,
        };
        ledger.upsert_scene_cards(&slug, &[scene], &ClientRequestId::generate())?;
        let other = ProjectSlug::parse("other").unwrap();
        assert!(matches!(
            ledger.delete_scene_card(&other, "shot", &ClientRequestId::generate()),
            Err(LedgerError::SceneNotFound(_))
        ));
        ledger.conn.execute_batch(
            "CREATE TEMP TRIGGER reject_event BEFORE INSERT ON ledger_events
             BEGIN SELECT RAISE(ABORT, 'event failed'); END;",
        )?;
        assert!(
            ledger
                .delete_scene_card(&slug, "shot", &ClientRequestId::generate())
                .is_err()
        );
        assert_eq!(ledger.list_scene_cards(&slug)?.len(), 1);
        ledger.conn.execute_batch("DROP TRIGGER reject_event")?;
        let seq = ledger.delete_scene_card(&slug, "shot", &ClientRequestId::generate())?;
        assert!(ledger.list_scene_cards(&slug)?.is_empty());
        assert_eq!(ledger.list_events(&slug)?.last().unwrap().ledger_seq, seq);
        Ok(())
    }

    #[test]
    fn human_acceptance_is_blocked_only_by_failures_on_the_reviewed_hash() -> Result<(), LedgerError>
    {
        use LifecycleStage::{EditorialReview, HumanAccepted, TechnicalCheck};
        let (mut ledger, slug) = demo_project();
        let rejected = ArtifactHash::of_slice(b"first cut");
        let eligible = ArtifactHash::of_slice(b"second cut");
        for (sha, path) in [
            (rejected, "deliverables/v1.mp4"),
            (eligible, "deliverables/v2.mp4"),
        ] {
            ledger.record_promoted_artifact(
                &slug,
                sha,
                path,
                "master",
                "{}",
                "Rune",
                &ClientRequestId::generate(),
            )?;
        }
        for stage in [TechnicalCheck, EditorialReview] {
            ledger.advance_stage(
                &slug,
                stage,
                Some(rejected),
                "Scout",
                &ClientRequestId::generate(),
            )?;
        }
        for sha in [rejected, eligible] {
            ledger.record_review(
                &slug,
                sha,
                "Scout",
                ReviewVerdict::Pass,
                "{}",
                "Decoded",
                &ClientRequestId::generate(),
            )?;
        }
        ledger.record_review(
            &slug,
            rejected,
            "Vega",
            ReviewVerdict::Fail,
            "{}",
            "Bad cut",
            &ClientRequestId::generate(),
        )?;

        assert!(matches!(
            ledger.advance_stage(&slug, HumanAccepted, Some(rejected), "Human", &ClientRequestId::generate()),
            Err(LedgerError::StageGateFailed { from: EditorialReview, to: HumanAccepted, reason })
                if reason == "requires >=1 pass review and 0 fail reviews on exact hash (pass=1, fail=1)"
        ));
        assert_eq!(ledger.get_project(&slug)?.stage, EditorialReview);
        ledger.advance_stage(
            &slug,
            HumanAccepted,
            Some(eligible),
            "Human",
            &ClientRequestId::generate(),
        )?;
        assert_eq!(ledger.get_project(&slug)?.stage, HumanAccepted);
        Ok(())
    }

    fn assert_expiry_denied(expires_at: &str, now: Timestamp) -> Result<(), LedgerError> {
        let (mut ledger, slug) = demo_project();
        let hash = ArtifactHash::of_slice(b"publish:demo-cut:youtube");
        let id = ledger
            .request_approval(
                &slug,
                ActionClass::Publish,
                hash,
                "youtube",
                "$0",
                "upload",
                "make private",
                600,
                &ClientRequestId::generate(),
            )?
            .approval_id;
        ledger.decide_approval(
            &id,
            ApprovalDecision::Approved,
            DecisionChannel::StudioUi,
            &ClientRequestId::generate(),
        )?;
        assert_eq!(
            ledger.conn.execute(
                "UPDATE approvals SET expires_at = ?1 WHERE approval_id = ?2",
                params![expires_at, id]
            )?,
            1
        );

        let result =
            ledger.authorize_and_consume_at(ActionClass::Publish, hash, "youtube", Some(&id), now);
        assert!(
            matches!(result, Err(LedgerError::PolicyDenied { ref action_class, .. }) if action_class == ActionClass::Publish.as_str()),
            "{result:?}"
        );
        assert_eq!(ledger.list_approvals(&slug)?[0].consumed_at, None);
        Ok(())
    }

    #[test]
    fn expired_approval_is_denied_without_consumption() -> Result<(), LedgerError> {
        assert_expiry_denied("1970-01-01T00:00:00Z", Timestamp::now())
    }

    #[test]
    fn malformed_expiry_is_denied_without_consumption() -> Result<(), LedgerError> {
        assert_expiry_denied("not-a-timestamp", Timestamp::now())
    }

    #[test]
    fn exact_expiry_is_denied_without_consumption() -> Result<(), LedgerError> {
        let now = Timestamp::now();
        assert_expiry_denied(&now.to_string(), now)
    }

    #[test]
    fn lifecycle_and_zero_standing_authority_policy() {
        let (mut ledger, slug) = demo_project();

        // Cannot advance to TechnicalCheck without a decoded artifact hash.
        assert!(
            ledger
                .advance_stage(
                    &slug,
                    LifecycleStage::TechnicalCheck,
                    None,
                    "Scout",
                    &ClientRequestId::generate(),
                )
                .is_err()
        );

        let sha = ArtifactHash::of_slice(b"mp4-bytes");
        ledger
            .record_promoted_artifact(
                &slug,
                sha,
                "deliverables/v1.mp4",
                "master",
                "{}",
                "Rune (Media Engineer)",
                &ClientRequestId::generate(),
            )
            .expect("record artifact");

        ledger
            .advance_stage(
                &slug,
                LifecycleStage::TechnicalCheck,
                Some(sha),
                "Scout (Verifier)",
                &ClientRequestId::generate(),
            )
            .expect("advance to technical-check");

        ledger
            .advance_stage(
                &slug,
                LifecycleStage::EditorialReview,
                Some(sha),
                "Vega (Story Editor)",
                &ClientRequestId::generate(),
            )
            .expect("advance to editorial-review");

        // Cannot advance to HumanAccepted without Pass review.
        assert!(
            ledger
                .advance_stage(
                    &slug,
                    LifecycleStage::HumanAccepted,
                    Some(sha),
                    "Human",
                    &ClientRequestId::generate(),
                )
                .is_err()
        );

        ledger
            .record_review(
                &slug,
                sha,
                "Scout (Verifier)",
                ReviewVerdict::Pass,
                r#"{"lufs":-14.1}"#,
                "Full decode and loudness verified",
                &ClientRequestId::generate(),
            )
            .expect("record pass");

        ledger
            .advance_stage(
                &slug,
                LifecycleStage::HumanAccepted,
                Some(sha),
                "Human",
                &ClientRequestId::generate(),
            )
            .expect("advance to human-accepted");

        // Zero standing authority: publish fails without approval_id.
        let action_hash = ArtifactHash::of_slice(b"publish:demo-cut:youtube");
        assert!(
            ledger
                .authorize_and_consume(ActionClass::Publish, action_hash, "youtube", None)
                .is_err()
        );

        let apr = ledger
            .request_approval(
                &slug,
                ActionClass::Publish,
                action_hash,
                "youtube",
                "$0",
                "public video upload",
                "set video private",
                600,
                &ClientRequestId::generate(),
            )
            .expect("request approval");

        // Still denied while pending.
        assert!(
            ledger
                .authorize_and_consume(
                    ActionClass::Publish,
                    action_hash,
                    "youtube",
                    Some(&apr.approval_id),
                )
                .is_err()
        );

        ledger
            .decide_approval(
                &apr.approval_id,
                ApprovalDecision::Approved,
                DecisionChannel::StudioUi,
                &ClientRequestId::generate(),
            )
            .expect("approve");

        // Succeeds exactly once, then replay is rejected.
        let tok = ledger
            .authorize_and_consume(
                ActionClass::Publish,
                action_hash,
                "youtube",
                Some(&apr.approval_id),
            )
            .expect("consume once");
        assert_eq!(tok.approval_id, apr.approval_id);
        assert!(
            ledger
                .authorize_and_consume(
                    ActionClass::Publish,
                    action_hash,
                    "youtube",
                    Some(&apr.approval_id),
                )
                .is_err()
        );

        // Re-deciding an already-approved or consumed approval MUST fail.
        assert!(matches!(
            ledger.decide_approval(
                &apr.approval_id,
                ApprovalDecision::Denied,
                DecisionChannel::StudioUi,
                &ClientRequestId::generate(),
            ),
            Err(LedgerError::PolicyDenied { .. })
        ));

        // Re-deciding an already-denied approval MUST also fail.
        let apr_denied = ledger
            .request_approval(
                &slug,
                ActionClass::Spend,
                ArtifactHash::of_slice(b"spend:demo-cut:10"),
                "render-gpu",
                "$10",
                "cloud gpu",
                "cancel job",
                600,
                &ClientRequestId::generate(),
            )
            .expect("request approval for deny test");
        ledger
            .decide_approval(
                &apr_denied.approval_id,
                ApprovalDecision::Denied,
                DecisionChannel::StudioUi,
                &ClientRequestId::generate(),
            )
            .expect("deny once");
        assert!(matches!(
            ledger.decide_approval(
                &apr_denied.approval_id,
                ApprovalDecision::Approved,
                DecisionChannel::StudioUi,
                &ClientRequestId::generate(),
            ),
            Err(LedgerError::PolicyDenied { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn open_read_only_succeeds_on_wal_db_in_readonly_dir() {
        use std::os::unix::fs::PermissionsExt;

        struct RestorePermsGuard {
            dir: std::path::PathBuf,
            file: std::path::PathBuf,
        }

        impl Drop for RestorePermsGuard {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o755));
                let _ =
                    std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o644));
            }
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        // Include a space in the directory name to exercise SQLite URI percent-encoding.
        let ro_dir = tmp.path().join("ro vault dir");
        std::fs::create_dir_all(&ro_dir).expect("mkdir");
        let db_path = ro_dir.join("ledger.sqlite3");

        {
            let mut ledger = Ledger::open(&db_path).expect("open rw");
            let slug = ProjectSlug::parse("readonly-demo").expect("slug");
            ledger
                .create_project(
                    &slug,
                    "Read Only Demo",
                    ProjectKind::Hybrid,
                    "Projects/Active/readonly-demo",
                    &ClientRequestId::generate(),
                )
                .expect("create project");
            ledger
                .sync_capability_routes_from_vault(tmp.path())
                .expect("sync routes");
        }

        let _guard = RestorePermsGuard {
            dir: ro_dir.clone(),
            file: db_path.clone(),
        };
        std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o444))
            .expect("chmod 444 db");
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555))
            .expect("chmod 555 dir");

        // Standard read-write open fails on 0o444 DB inside 0o555 dir.
        assert!(Ledger::open(&db_path).is_err());

        // Read-only open falls back cleanly to immutable URI mode and reads persisted rows.
        let ro = Ledger::open_read_only(&db_path).expect("open_read_only");
        assert!(ro.is_read_only());

        let projects = ro.list_projects().expect("list projects ro");
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].slug.as_str(), "readonly-demo");

        let slug = ProjectSlug::parse("readonly-demo").expect("slug");
        let proj = ro.get_project(&slug).expect("get project ro");
        assert_eq!(proj.title, "Read Only Demo");

        let routes = ro
            .match_capability_routes("fframes rust video", 5)
            .expect("match routes ro");
        assert_eq!(
            routes.first().map(|r| r.capability_id.as_str()),
            Some("engine:fframes")
        );
    }
}

#[test]
fn sidebar_message_reorders_live() {
    let mut db = Ledger::open_in_memory().unwrap();
    for name in ["older", "newer"] {
        db.create_project(
            &ProjectSlug::parse(name).unwrap(),
            name,
            ProjectKind::Hybrid,
            name,
            &ClientRequestId::generate(),
        )
        .unwrap();
    }
    assert_eq!(db.list_projects().unwrap()[0].title, "newer");
    db.conn.execute_batch("INSERT INTO conversations(id,title,project_slug,lead_agent_id,created_at,updated_at) VALUES ('c','chat','older','a','2020','2020');
    INSERT INTO messages(id,conversation_id,role,body,created_at) VALUES ('m','c','assistant','edit','2099-01-01T00:00:00Z');").unwrap();
    assert_eq!(db.list_projects().unwrap()[0].title, "older");
    db.conn.execute_batch(
        "INSERT INTO conversations(id,title,project_slug,lead_agent_id,created_at,updated_at)
         VALUES ('other','chat','newer','a','2020','2020');
         INSERT INTO messages(id,conversation_id,role,body,created_at)
         VALUES ('reply','other','user','edit','2099-01-02T00:00:00Z');"
    ).unwrap();
    assert_eq!(db.list_projects().unwrap()[0].title, "newer");
}

#[test]
fn sidebar_legacy_read_only_listing() {
    let tmp=tempfile::tempdir().unwrap();
    let path=tmp.path().join("ledger.sqlite3");
    let db=Ledger::open(&path).unwrap();
    db.conn.execute("DROP TABLE project_sidebar", []).unwrap();
    drop(db);
    let db=Ledger::open_read_only(&path).unwrap();
    assert!(db.list_projects().unwrap().is_empty());
    assert!(db.list_conversations().unwrap().is_empty());
    assert!(!db.table_exists("project_sidebar").unwrap());
}
