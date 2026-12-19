//! Durable MCP task ledger and SEP-2567 signed MRTR `RequestState` tokens.
//!
//! Stores long-running task lifecycles with idempotent creation, append-only
//! step trouble logs, TTL reaping, and single-use JTI replay protection for
//! HMAC-SHA256 signed MRTR (`v2.<payload>.<hmac>`) tokens.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{Ledger, LedgerError};

const CREATE_TASKS_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS mcp_tasks (
    task_id TEXT PRIMARY KEY,
    idempotency_key TEXT UNIQUE NOT NULL,
    workspace_slug TEXT NOT NULL,
    kind TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('working', 'input_required', 'completed', 'failed', 'cancelled')),
    progress_pct INTEGER NOT NULL DEFAULT 0,
    current_step TEXT NOT NULL DEFAULT '',
    step_troubles_json TEXT NOT NULL DEFAULT '[]',
    result_json TEXT,
    error_text TEXT,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    expires_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS mrtr_used_jti (
    jti TEXT PRIMARY KEY,
    expires_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_mcp_tasks_workspace_status_updated
    ON mcp_tasks(workspace_slug, status, updated_ms);

CREATE INDEX IF NOT EXISTS idx_mcp_tasks_expires
    ON mcp_tasks(expires_ms);

CREATE INDEX IF NOT EXISTS idx_mrtr_used_jti_expires
    ON mrtr_used_jti(expires_ms);
";

const MRTR_TOKEN_VERSION: &str = "v2";
const MRTR_KEY_LEN: usize = 32;

static EPHEMERAL_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Lifecycle status of a durable MCP task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Working,
    InputRequired,
    Completed,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::InputRequired => "input_required",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "working" => Some(Self::Working),
            "input_required" => Some(Self::InputRequired),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

/// Append-only trouble or degradation entry recorded during a task step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepTrouble {
    pub step: String,
    pub message: String,
    pub degraded: bool,
    pub recorded_ms: i64,
}

/// Persisted MCP task record from `mcp_tasks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpTaskRecord {
    pub task_id: String,
    pub idempotency_key: String,
    pub workspace_slug: String,
    pub kind: String,
    pub status: TaskStatus,
    pub progress_pct: u8,
    pub current_step: String,
    pub step_troubles: Vec<StepTrouble>,
    pub result_json: Option<String>,
    pub error_text: Option<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub expires_ms: i64,
}

/// Parameters for creating (or idempotently retrieving) an MCP task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTaskParams {
    pub idempotency_key: String,
    pub workspace_slug: String,
    pub kind: String,
    pub current_step: String,
    pub ttl_ms: i64,
}

/// Ensures the durable task and MRTR JTI tables and indexes exist on `conn`.
pub(crate) fn ensure_tasks_schema_conn(conn: &Connection) -> Result<(), LedgerError> {
    conn.execute_batch(CREATE_TASKS_SCHEMA_SQL)?;
    Ok(())
}

fn now_epoch_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

struct RawTaskRow {
    task_id: String,
    idempotency_key: String,
    workspace_slug: String,
    kind: String,
    status: String,
    progress_pct: i64,
    current_step: String,
    step_troubles_json: String,
    result_json: Option<String>,
    error_text: Option<String>,
    created_ms: i64,
    updated_ms: i64,
    expires_ms: i64,
}

impl RawTaskRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            task_id: row.get(0)?,
            idempotency_key: row.get(1)?,
            workspace_slug: row.get(2)?,
            kind: row.get(3)?,
            status: row.get(4)?,
            progress_pct: row.get(5)?,
            current_step: row.get(6)?,
            step_troubles_json: row.get(7)?,
            result_json: row.get(8)?,
            error_text: row.get(9)?,
            created_ms: row.get(10)?,
            updated_ms: row.get(11)?,
            expires_ms: row.get(12)?,
        })
    }

    fn into_record(self) -> Result<McpTaskRecord, LedgerError> {
        let status = TaskStatus::parse(&self.status).ok_or_else(|| LedgerError::PolicyDenied {
            action_class: "mcp_task.parse".to_owned(),
            reason: format!("unknown task status '{}'", self.status),
        })?;
        let step_troubles: Vec<StepTrouble> = serde_json::from_str(&self.step_troubles_json)?;
        let clamped_pct = self.progress_pct.clamp(0, 100) as u8;
        Ok(McpTaskRecord {
            task_id: self.task_id,
            idempotency_key: self.idempotency_key,
            workspace_slug: self.workspace_slug,
            kind: self.kind,
            status,
            progress_pct: clamped_pct,
            current_step: self.current_step,
            step_troubles,
            result_json: self.result_json,
            error_text: self.error_text,
            created_ms: self.created_ms,
            updated_ms: self.updated_ms,
            expires_ms: self.expires_ms,
        })
    }
}

const SELECT_TASK_COLUMNS: &str = "
    task_id, idempotency_key, workspace_slug, kind, status, progress_pct,
    current_step, step_troubles_json, result_json, error_text,
    created_ms, updated_ms, expires_ms
";

impl Ledger {
    /// Ensures the durable `mcp_tasks` and `mrtr_used_jti` tables and indexes exist.
    pub fn ensure_tasks_schema(&self) -> Result<(), LedgerError> {
        ensure_tasks_schema_conn(&self.conn)
    }

    /// Creates a new durable task or returns the existing task matching `params.idempotency_key`.
    ///
    /// Returns `(record, true)` when newly created and `(record, false)` when an existing
    /// task with the same `idempotency_key` was returned.
    pub fn create_or_get_task(
        &mut self,
        params: &CreateTaskParams,
    ) -> Result<(McpTaskRecord, bool), LedgerError> {
        if params.idempotency_key.trim().is_empty() {
            return Err(LedgerError::PolicyDenied {
                action_class: "mcp_task.create".to_owned(),
                reason: "idempotency_key must not be empty".to_owned(),
            });
        }
        if params.workspace_slug.trim().is_empty() {
            return Err(LedgerError::PolicyDenied {
                action_class: "mcp_task.create".to_owned(),
                reason: "workspace_slug must not be empty".to_owned(),
            });
        }
        if params.kind.trim().is_empty() {
            return Err(LedgerError::PolicyDenied {
                action_class: "mcp_task.create".to_owned(),
                reason: "kind must not be empty".to_owned(),
            });
        }

        let now_ms = now_epoch_ms();
        let expires_ms = now_ms.saturating_add(params.ttl_ms);
        let task_id = format!("task-{}", ulid::Ulid::new());

        let tx = self.write_transaction()?;
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO mcp_tasks (
                task_id, idempotency_key, workspace_slug, kind, status,
                progress_pct, current_step, step_troubles_json,
                result_json, error_text, created_ms, updated_ms, expires_ms
             ) VALUES (?1, ?2, ?3, ?4, 'working', 0, ?5, '[]', NULL, NULL, ?6, ?6, ?7)",
            params![
                &task_id,
                &params.idempotency_key,
                &params.workspace_slug,
                &params.kind,
                &params.current_step,
                now_ms,
                expires_ms,
            ],
        )?;

        if inserted == 1 {
            tx.commit()?;
            return Ok((
                McpTaskRecord {
                    task_id,
                    idempotency_key: params.idempotency_key.clone(),
                    workspace_slug: params.workspace_slug.clone(),
                    kind: params.kind.clone(),
                    status: TaskStatus::Working,
                    progress_pct: 0,
                    current_step: params.current_step.clone(),
                    step_troubles: Vec::new(),
                    result_json: None,
                    error_text: None,
                    created_ms: now_ms,
                    updated_ms: now_ms,
                    expires_ms,
                },
                true,
            ));
        }

        let sql = format!(
            "SELECT {SELECT_TASK_COLUMNS} FROM mcp_tasks WHERE idempotency_key = ?1"
        );
        let existing = tx
            .query_row(&sql, params![&params.idempotency_key], RawTaskRow::from_row)
            .optional()?
            .ok_or_else(|| LedgerError::TaskNotFound(params.idempotency_key.clone()))?
            .into_record()?;
        tx.commit()?;
        Ok((existing, false))
    }

    /// Loads a single task by `idempotency_key`, returning `Ok(None)` if it does not exist.
    pub fn get_task_by_idempotency_key(
        &self,
        idempotency_key: &str,
    ) -> Result<Option<McpTaskRecord>, LedgerError> {
        let sql = format!("SELECT {SELECT_TASK_COLUMNS} FROM mcp_tasks WHERE idempotency_key = ?1");
        let raw = self
            .conn
            .query_row(&sql, params![idempotency_key], RawTaskRow::from_row)
            .optional()?;
        raw.map(RawTaskRow::into_record).transpose()
    }

    /// Loads a single task by `task_id`, returning `Ok(None)` if it does not exist.
    pub fn get_task(&self, task_id: &str) -> Result<Option<McpTaskRecord>, LedgerError> {
        let sql = format!("SELECT {SELECT_TASK_COLUMNS} FROM mcp_tasks WHERE task_id = ?1");
        let raw = self
            .conn
            .query_row(&sql, params![task_id], RawTaskRow::from_row)
            .optional()?;
        raw.map(RawTaskRow::into_record).transpose()
    }

    /// Lists tasks optionally filtered by `workspace_slug` and/or `status`, ordered by most
    /// recently updated first, capped at `limit`.
    pub fn list_tasks(
        &self,
        workspace_slug: Option<&str>,
        status: Option<TaskStatus>,
        limit: usize,
    ) -> Result<Vec<McpTaskRecord>, LedgerError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let status_str = status.map(TaskStatus::as_str);
        let sql = format!(
            "SELECT {SELECT_TASK_COLUMNS}
             FROM mcp_tasks
             WHERE (?1 IS NULL OR workspace_slug = ?1)
               AND (?2 IS NULL OR status = ?2)
             ORDER BY updated_ms DESC, task_id DESC
             LIMIT ?3"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![workspace_slug, status_str, limit_i64], RawTaskRow::from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?.into_record()?);
        }
        Ok(out)
    }

    /// Updates a non-terminal task's status, progress percentage (clamped to `0..=100`),
    /// current step, optional result/error fields, and appends `trouble` to `step_troubles_json`
    /// without overwriting prior troubles.
    #[allow(clippy::too_many_arguments)]
    pub fn update_task_progress(
        &mut self,
        task_id: &str,
        status: TaskStatus,
        progress_pct: u8,
        current_step: &str,
        trouble: Option<&StepTrouble>,
        result_json: Option<&str>,
        error_text: Option<&str>,
    ) -> Result<McpTaskRecord, LedgerError> {
        let now_ms = now_epoch_ms();
        let tx = self.write_transaction()?;
        let sql = format!("SELECT {SELECT_TASK_COLUMNS} FROM mcp_tasks WHERE task_id = ?1");
        let mut record = tx
            .query_row(&sql, params![task_id], RawTaskRow::from_row)
            .optional()?
            .ok_or_else(|| LedgerError::TaskNotFound(task_id.to_owned()))?
            .into_record()?;

        if record.status.is_terminal() {
            return Err(LedgerError::PolicyDenied {
                action_class: "mcp_task.update".to_owned(),
                reason: format!(
                    "task '{task_id}' is already in terminal state '{}'",
                    record.status.as_str()
                ),
            });
        }

        let clamped_pct = progress_pct.min(100);
        if let Some(entry) = trouble {
            record.step_troubles.push(entry.clone());
        }
        let troubles_json = serde_json::to_string(&record.step_troubles)?;

        if let Some(res) = result_json {
            record.result_json = Some(res.to_owned());
        }
        if let Some(err) = error_text {
            record.error_text = Some(err.to_owned());
        }
        record.status = status;
        record.progress_pct = clamped_pct;
        current_step.clone_into(&mut record.current_step);
        record.updated_ms = now_ms;

        tx.execute(
            "UPDATE mcp_tasks
             SET status = ?1,
                 progress_pct = ?2,
                 current_step = ?3,
                 step_troubles_json = ?4,
                 result_json = ?5,
                 error_text = ?6,
                 updated_ms = ?7
             WHERE task_id = ?8",
            params![
                record.status.as_str(),
                i64::from(record.progress_pct),
                &record.current_step,
                &troubles_json,
                &record.result_json,
                &record.error_text,
                record.updated_ms,
                task_id,
            ],
        )?;
        tx.commit()?;
        if status == TaskStatus::Failed
            && let Some(path) = self.conn.path().map(Path::new)
            && path.ends_with("_system/ledger.sqlite3")
            && let Some(root) = path.parent().and_then(Path::parent)
        {
            let operation = match record.kind.as_str() {
                "media.transcribe" | "transcribe" => "transcribe",
                "media.import" | "import" => "import",
                "media.export" | "export" | "render_master" => "export",
                _ => "job",
            };
            vh_core::failure::record(root, "mcp", operation, None);
        }
        Ok(record)
    }

    /// Transitions a non-terminal task to `Cancelled`. Rejects and preserves tasks that are
    /// already in a terminal state (`Completed`, `Failed`, `Cancelled`).
    pub fn cancel_task(
        &mut self,
        task_id: &str,
        reason: Option<&str>,
    ) -> Result<McpTaskRecord, LedgerError> {
        let now_ms = now_epoch_ms();
        let tx = self.write_transaction()?;
        let sql = format!("SELECT {SELECT_TASK_COLUMNS} FROM mcp_tasks WHERE task_id = ?1");
        let mut record = tx
            .query_row(&sql, params![task_id], RawTaskRow::from_row)
            .optional()?
            .ok_or_else(|| LedgerError::TaskNotFound(task_id.to_owned()))?
            .into_record()?;

        if record.status.is_terminal() {
            return Err(LedgerError::PolicyDenied {
                action_class: "mcp_task.cancel".to_owned(),
                reason: format!(
                    "cannot cancel task '{task_id}' in terminal state '{}'",
                    record.status.as_str()
                ),
            });
        }

        record.status = TaskStatus::Cancelled;
        if let Some(r) = reason {
            record.error_text = Some(r.to_owned());
        }
        record.updated_ms = now_ms;

        tx.execute(
            "UPDATE mcp_tasks
             SET status = 'cancelled',
                 error_text = ?1,
                 updated_ms = ?2
             WHERE task_id = ?3",
            params![&record.error_text, record.updated_ms, task_id],
        )?;
        tx.commit()?;
        Ok(record)
    }

    /// Transitions an `InputRequired` or `Working` task back to `Working` with an updated step.
    /// Refuses terminal states (`Completed`, `Failed`, `Cancelled`).
    pub fn resume_task(
        &mut self,
        task_id: &str,
        next_step: &str,
    ) -> Result<McpTaskRecord, LedgerError> {
        let now_ms = now_epoch_ms();
        let tx = self.write_transaction()?;
        let sql = format!("SELECT {SELECT_TASK_COLUMNS} FROM mcp_tasks WHERE task_id = ?1");
        let mut record = tx
            .query_row(&sql, params![task_id], RawTaskRow::from_row)
            .optional()?
            .ok_or_else(|| LedgerError::TaskNotFound(task_id.to_owned()))?
            .into_record()?;

        if record.status.is_terminal() {
            return Err(LedgerError::PolicyDenied {
                action_class: "mcp_task.resume".to_owned(),
                reason: format!(
                    "cannot resume task '{task_id}' in terminal state '{}'",
                    record.status.as_str()
                ),
            });
        }

        record.status = TaskStatus::Working;
        next_step.clone_into(&mut record.current_step);
        record.updated_ms = now_ms;

        tx.execute(
            "UPDATE mcp_tasks
             SET status = 'working',
                 current_step = ?1,
                 updated_ms = ?2
             WHERE task_id = ?3",
            params![&record.current_step, record.updated_ms, task_id],
        )?;
        tx.commit()?;
        Ok(record)
    }

    /// Atomically consumes a single-use MRTR `jti` in `mrtr_used_jti`.
    ///
    /// Returns `Ok(true)` if freshly consumed and `Ok(false)` on replay.
    pub fn consume_mrtr_jti(&mut self, jti: &str, expires_ms: i64) -> Result<bool, LedgerError> {
        if jti.trim().is_empty() {
            return Err(LedgerError::PolicyDenied {
                action_class: "mrtr.jti".to_owned(),
                reason: "mrtr jti must not be empty".to_owned(),
            });
        }
        let inserted = self.conn.execute(
            "INSERT OR IGNORE INTO mrtr_used_jti (jti, expires_ms) VALUES (?1, ?2)",
            params![jti, expires_ms],
        )?;
        Ok(inserted == 1)
    }

    /// Deletes rows whose `expires_ms < now_ms` from `mcp_tasks` and `mrtr_used_jti`.
    ///
    /// Returns `(reaped_tasks, reaped_jtis)`.
    pub fn reap_expired_tasks_and_jtis(
        &mut self,
        now_ms: i64,
    ) -> Result<(usize, usize), LedgerError> {
        let tx = self.write_transaction()?;
        let reaped_tasks = tx.execute(
            "DELETE FROM mcp_tasks WHERE expires_ms < ?1",
            params![now_ms],
        )?;
        let reaped_jtis = tx.execute(
            "DELETE FROM mrtr_used_jti WHERE expires_ms < ?1",
            params![now_ms],
        )?;
        tx.commit()?;
        Ok((reaped_tasks, reaped_jtis))
    }
}

/// SEP-2567 MRTR `RequestState` token payload.
///
/// Holds compact structured state bound to a workspace, operation, TTL window,
/// and unique `jti`. Never store secrets inside `state`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MrtrPayload {
    pub jti: String,
    pub workspace: String,
    pub op: String,
    pub mutating: bool,
    pub iat_ms: i64,
    pub exp_ms: i64,
    pub state: serde_json::Value,
}

/// HMAC-SHA256 signer and verifier for SEP-2567 MRTR `RequestState` tokens.
pub struct MrtrSigner {
    key: [u8; MRTR_KEY_LEN],
}

impl fmt::Debug for MrtrSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MrtrSigner")
            .field("key", &"[redacted]")
            .finish()
    }
}

impl Drop for MrtrSigner {
    fn drop(&mut self) {
        self.key.fill(0);
        std::hint::black_box(&self.key);
    }
}

impl MrtrSigner {
    /// Loads or creates a per-vault 32-byte random HMAC key at
    /// `<vault_root>/_system/mrtr_hmac.key` with strict `0600` permissions on Unix.
    pub fn load_or_create_for_vault(vault_root: &Path) -> Result<Self, LedgerError> {
        if let Ok(meta) = fs::symlink_metadata(vault_root)
            && meta.file_type().is_symlink()
        {
            return Err(LedgerError::PolicyDenied {
                action_class: "mrtr.key".to_owned(),
                reason: "vault root must not be a symlink".to_owned(),
            });
        }

        let system_dir = vault_root.join("_system");
        if let Ok(meta) = fs::symlink_metadata(&system_dir) {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(LedgerError::PolicyDenied {
                    action_class: "mrtr.key".to_owned(),
                    reason: "_system path must be a regular directory".to_owned(),
                });
            }
        } else {
            fs::create_dir_all(&system_dir).map_err(vh_core::CoreError::Io)?;
        }

        let key_path = system_dir.join("mrtr_hmac.key");
        if fs::symlink_metadata(&key_path).is_ok() {
            return Self::load_existing_key(&key_path);
        }

        let key = generate_random_key_strict()?;
        match write_new_key_file(&key_path, &key) {
            Ok(()) => Ok(Self { key }),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                Self::load_existing_key(&key_path)
            }
            Err(err) => Err(LedgerError::Core(vh_core::CoreError::Io(err))),
        }
    }

    fn load_existing_key(key_path: &Path) -> Result<Self, LedgerError> {
        let meta = fs::symlink_metadata(key_path).map_err(vh_core::CoreError::Io)?;
        let ft = meta.file_type();
        if ft.is_symlink() || !ft.is_file() {
            return Err(LedgerError::PolicyDenied {
                action_class: "mrtr.key".to_owned(),
                reason: "mrtr key path must be a regular non-symlink file".to_owned(),
            });
        }

        enforce_strict_key_permissions(key_path)?;

        let file = fs::File::open(key_path).map_err(vh_core::CoreError::Io)?;
        let mut buf = Vec::with_capacity(MRTR_KEY_LEN + 1);
        file.take((MRTR_KEY_LEN + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(vh_core::CoreError::Io)?;
        if buf.len() != MRTR_KEY_LEN {
            return Err(LedgerError::PolicyDenied {
                action_class: "mrtr.key".to_owned(),
                reason: format!("mrtr key must be exactly {MRTR_KEY_LEN} bytes"),
            });
        }
        let mut key = [0_u8; MRTR_KEY_LEN];
        key.copy_from_slice(&buf);
        Ok(Self { key })
    }

    /// Creates an ephemeral in-memory signer with a fresh 32-byte random key (intended for tests).
    pub fn ephemeral() -> Self {
        let key = generate_random_key_strict().unwrap_or_else(|_| fallback_mixed_entropy_key());
        Self { key }
    }

    /// Signs `payload` into the canonical `v2.<base64url(json)>.<base64url(hmac)>` wire format.
    pub fn sign(&self, payload: &MrtrPayload) -> Result<String, LedgerError> {
        let payload_json = serde_json::to_vec(payload)?;
        let payload_b64 = base64url_encode(&payload_json);
        let signing_input = format!("{MRTR_TOKEN_VERSION}.{payload_b64}");
        let tag = hmac_sha256(&self.key, signing_input.as_bytes());
        let tag_b64 = base64url_encode(&tag);
        Ok(format!("{signing_input}.{tag_b64}"))
    }

    /// Verifies token format, HMAC-SHA256 tag (constant-time), JSON payload,
    /// non-empty `jti`, TTL (`now_ms <= exp_ms`), and workspace binding.
    pub fn verify(
        &self,
        token: &str,
        expected_workspace: &str,
        now_ms: i64,
    ) -> Result<MrtrPayload, LedgerError> {
        let mut parts = token.split('.');
        let Some(version) = parts.next() else {
            return Err(mrtr_denied("malformed mrtr token"));
        };
        let Some(payload_b64) = parts.next() else {
            return Err(mrtr_denied("malformed mrtr token"));
        };
        let Some(tag_b64) = parts.next() else {
            return Err(mrtr_denied("malformed mrtr token"));
        };
        if parts.next().is_some() {
            return Err(mrtr_denied("mrtr token must have exactly 3 segments"));
        }
        if version != MRTR_TOKEN_VERSION || payload_b64.is_empty() || tag_b64.is_empty() {
            return Err(mrtr_denied("unsupported or empty mrtr token segment"));
        }

        let provided_tag = base64url_decode(tag_b64)
            .ok_or_else(|| mrtr_denied("invalid base64url encoding in mrtr signature"))?;
        if provided_tag.len() != 32 {
            return Err(mrtr_denied("invalid mrtr signature length"));
        }

        let signing_input = format!("{version}.{payload_b64}");
        let expected_tag = hmac_sha256(&self.key, signing_input.as_bytes());
        if !constant_time_eq(&provided_tag, &expected_tag) {
            return Err(mrtr_denied("invalid mrtr signature"));
        }

        let payload_bytes = base64url_decode(payload_b64)
            .ok_or_else(|| mrtr_denied("invalid base64url encoding in mrtr payload"))?;
        let payload: MrtrPayload = serde_json::from_slice(&payload_bytes)
            .map_err(|_| mrtr_denied("invalid json in mrtr payload"))?;

        if payload.jti.trim().is_empty() {
            return Err(mrtr_denied("mrtr payload jti must not be empty"));
        }
        if now_ms > payload.exp_ms {
            return Err(mrtr_denied("mrtr token has expired"));
        }
        if payload.workspace != expected_workspace {
            return Err(mrtr_denied("mrtr token workspace mismatch"));
        }

        Ok(payload)
    }

    /// Verifies `token` against workspace, TTL, expected `op`, and optional `mutating` requirement
    /// without consuming `jti`.
    pub fn verify_for_op(
        &self,
        token: &str,
        expected_workspace: &str,
        expected_op: &str,
        require_mutating: bool,
        now_ms: i64,
    ) -> Result<MrtrPayload, LedgerError> {
        let payload = self.verify(token, expected_workspace, now_ms)?;
        if payload.op != expected_op {
            return Err(mrtr_denied("mrtr token op mismatch"));
        }
        if require_mutating && !payload.mutating {
            return Err(mrtr_denied("mrtr token must be mutating"));
        }
        Ok(payload)
    }

    /// Verifies `token` and, if `payload.mutating` is true, atomically consumes `payload.jti`
    /// in `ledger`, rejecting any replay with `LedgerError::PolicyDenied`.
    pub fn verify_and_consume(
        &self,
        ledger: &mut Ledger,
        token: &str,
        expected_workspace: &str,
        now_ms: i64,
    ) -> Result<MrtrPayload, LedgerError> {
        let payload = self.verify(token, expected_workspace, now_ms)?;
        if payload.mutating {
            let freshly_consumed = ledger.consume_mrtr_jti(&payload.jti, payload.exp_ms)?;
            if !freshly_consumed {
                return Err(LedgerError::PolicyDenied {
                    action_class: "mrtr.replay".to_owned(),
                    reason: format!("mrtr jti '{}' already consumed", payload.jti),
                });
            }
        }
        Ok(payload)
    }

    /// Verifies `token` against workspace, TTL, expected `op`, and optional `mutating` requirement
    /// before consuming `payload.jti` in `ledger` (if `payload.mutating` is true).
    pub fn verify_and_consume_for_op(
        &self,
        ledger: &mut Ledger,
        token: &str,
        expected_workspace: &str,
        expected_op: &str,
        require_mutating: bool,
        now_ms: i64,
    ) -> Result<MrtrPayload, LedgerError> {
        let payload =
            self.verify_for_op(token, expected_workspace, expected_op, require_mutating, now_ms)?;
        if payload.mutating {
            let freshly_consumed = ledger.consume_mrtr_jti(&payload.jti, payload.exp_ms)?;
            if !freshly_consumed {
                return Err(LedgerError::PolicyDenied {
                    action_class: "mrtr.replay".to_owned(),
                    reason: format!("mrtr jti '{}' already consumed", payload.jti),
                });
            }
        }
        Ok(payload)
    }
}

fn mrtr_denied(reason: &str) -> LedgerError {
    LedgerError::PolicyDenied {
        action_class: "mrtr.verify".to_owned(),
        reason: reason.to_owned(),
    }
}

fn write_new_key_file(key_path: &Path, key: &[u8; MRTR_KEY_LEN]) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(key_path)?;
    file.write_all(key)?;
    file.sync_all()?;
    drop(file);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(key_path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn enforce_strict_key_permissions(key_path: &Path) -> Result<(), LedgerError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::symlink_metadata(key_path).map_err(vh_core::CoreError::Io)?;
        let mode = meta.permissions().mode() & 0o777;
        if mode != 0o600 {
            fs::set_permissions(key_path, fs::Permissions::from_mode(0o600))
                .map_err(vh_core::CoreError::Io)?;
            let updated_mode = fs::symlink_metadata(key_path)
                .map_err(vh_core::CoreError::Io)?
                .permissions()
                .mode()
                & 0o777;
            if updated_mode != 0o600 {
                return Err(LedgerError::PolicyDenied {
                    action_class: "mrtr.key".to_owned(),
                    reason: format!(
                        "failed to enforce 0600 permissions on mrtr key (got {updated_mode:04o})"
                    ),
                });
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = key_path;
    }
    Ok(())
}

fn generate_random_key_strict() -> Result<[u8; MRTR_KEY_LEN], LedgerError> {
    #[cfg(unix)]
    {
        let mut buf = [0_u8; MRTR_KEY_LEN];
        let mut urandom = fs::File::open("/dev/urandom").map_err(vh_core::CoreError::Io)?;
        urandom.read_exact(&mut buf).map_err(vh_core::CoreError::Io)?;
        Ok(buf)
    }
    #[cfg(not(unix))]
    {
        Ok(fallback_mixed_entropy_key())
    }
}

fn fallback_mixed_entropy_key() -> [u8; MRTR_KEY_LEN] {
    let mut material = Vec::with_capacity(96);
    material.extend_from_slice(&ulid::Ulid::new().to_bytes());
    material.extend_from_slice(&ulid::Ulid::new().to_bytes());
    material.extend_from_slice(&now_epoch_ms().to_be_bytes());
    material.extend_from_slice(&std::process::id().to_be_bytes());
    let seq = EPHEMERAL_COUNTER.fetch_add(1, Ordering::Relaxed);
    material.extend_from_slice(&seq.to_be_bytes());
    sha256(&material)
}

// ---------------------------------------------------------------------------
// Pure Rust FIPS 180-4 SHA-256, RFC 2104 HMAC-SHA256, RFC 4648 base64url,
// and constant-time equality (no extra Cargo dependencies).
// ---------------------------------------------------------------------------

const SHA256_H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
    0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[allow(clippy::many_single_char_names)]
fn sha256_compress(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0_u32; 64];
    for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
        w[i] = u32::from_be_bytes(*chunk);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;

    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(SHA256_K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state = SHA256_H0;
    let bit_len = (data.len() as u64).wrapping_mul(8);

    let (blocks, rem) = data.as_chunks::<64>();
    for block in blocks {
        sha256_compress(&mut state, block);
    }

    let mut pad = [0_u8; 64];
    pad[..rem.len()].copy_from_slice(rem);
    pad[rem.len()] = 0x80;

    if rem.len() >= 56 {
        sha256_compress(&mut state, &pad);
        pad = [0_u8; 64];
    }
    pad[56..64].copy_from_slice(&bit_len.to_be_bytes());
    sha256_compress(&mut state, &pad);

    let mut digest = [0_u8; 32];
    for (i, word) in state.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key_block = [0_u8; 64];
    if key.len() > 64 {
        let hashed = sha256(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0_u8; 64];
    let mut opad = [0_u8; 64];
    for i in 0..64 {
        ipad[i] = key_block[i] ^ 0x36;
        opad[i] = key_block[i] ^ 0x5c;
    }

    let mut inner_input = Vec::with_capacity(64 + message.len());
    inner_input.extend_from_slice(&ipad);
    inner_input.extend_from_slice(message);
    let inner_digest = sha256(&inner_input);

    let mut outer_input = [0_u8; 96];
    outer_input[..64].copy_from_slice(&opad);
    outer_input[64..96].copy_from_slice(&inner_digest);
    sha256(&outer_input)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

const B64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let (chunks, rem) = input.as_chunks::<3>();
    for chunk in chunks {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        out.push(char::from(B64URL_ALPHABET[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(B64URL_ALPHABET[((n >> 12) & 0x3f) as usize]));
        out.push(char::from(B64URL_ALPHABET[((n >> 6) & 0x3f) as usize]));
        out.push(char::from(B64URL_ALPHABET[(n & 0x3f) as usize]));
    }
    match rem {
        [a] => {
            let n = u32::from(*a) << 16;
            out.push(char::from(B64URL_ALPHABET[((n >> 18) & 0x3f) as usize]));
            out.push(char::from(B64URL_ALPHABET[((n >> 12) & 0x3f) as usize]));
        }
        [a, b] => {
            let n = (u32::from(*a) << 16) | (u32::from(*b) << 8);
            out.push(char::from(B64URL_ALPHABET[((n >> 18) & 0x3f) as usize]));
            out.push(char::from(B64URL_ALPHABET[((n >> 12) & 0x3f) as usize]));
            out.push(char::from(B64URL_ALPHABET[((n >> 6) & 0x3f) as usize]));
        }
        _ => {}
    }
    out
}

fn base64url_decode_val(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let (chunks, rem) = bytes.as_chunks::<4>();
    for chunk in chunks {
        let v0 = u32::from(base64url_decode_val(chunk[0])?);
        let v1 = u32::from(base64url_decode_val(chunk[1])?);
        let v2 = u32::from(base64url_decode_val(chunk[2])?);
        let v3 = u32::from(base64url_decode_val(chunk[3])?);
        let bits = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((bits >> 16) & 0xff) as u8);
        out.push(((bits >> 8) & 0xff) as u8);
        out.push((bits & 0xff) as u8);
    }
    match rem {
        [] => {}
        [c0, c1] => {
            let a = u32::from(base64url_decode_val(*c0)?);
            let b = u32::from(base64url_decode_val(*c1)?);
            if (b & 0x0f) != 0 {
                return None;
            }
            let n = (a << 18) | (b << 12);
            out.push(((n >> 16) & 0xff) as u8);
        }
        [c0, c1, c2] => {
            let a = u32::from(base64url_decode_val(*c0)?);
            let b = u32::from(base64url_decode_val(*c1)?);
            let c = u32::from(base64url_decode_val(*c2)?);
            if (c & 0x03) != 0 {
                return None;
            }
            let n = (a << 18) | (b << 12) | (c << 6);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
        }
        _ => return None,
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_core::ArtifactHash;

    fn hex_lower(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write;
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }

    #[test]
    fn sha256_matches_vh_core_artifact_hash_across_boundaries() {
        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"abc".to_vec(),
            b"clipnic".to_vec(),
            vec![b'a'; 55],
            vec![b'b'; 56],
            vec![b'c'; 63],
            vec![b'd'; 64],
            vec![b'e'; 65],
            vec![0x5a; 128],
            (0_u8..=255).collect(),
        ];

        for input in cases {
            let got = hex_lower(&sha256(&input));
            let expected = ArtifactHash::of_slice(&input).to_hex();
            assert_eq!(got, expected, "mismatch for input len {}", input.len());
        }
    }

    #[test]
    fn hmac_sha256_matches_rfc4231_test_vectors() {
        // RFC 4231 Test Case 1
        let key1 = [0x0b_u8; 20];
        let data1 = b"Hi There";
        assert_eq!(
            hex_lower(&hmac_sha256(&key1, data1)),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );

        // RFC 4231 Test Case 2
        let key2 = b"Jefe";
        let data2 = b"what do ya want for nothing?";
        assert_eq!(
            hex_lower(&hmac_sha256(key2, data2)),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        // RFC 4231 Test Case 3
        let key3 = [0xaa_u8; 20];
        let data3 = [0xdd_u8; 50];
        assert_eq!(
            hex_lower(&hmac_sha256(&key3, &data3)),
            "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe"
        );

        // RFC 4231 Test Case 4
        let key4: [u8; 25] = [
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
            0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19,
        ];
        let data4 = [0xcd_u8; 50];
        assert_eq!(
            hex_lower(&hmac_sha256(&key4, &data4)),
            "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b"
        );

        // RFC 4231 Test Case 6 (key larger than 64-byte block size)
        let key6 = [0xaa_u8; 131];
        let data6 = b"Test Using Larger Than Block-Size Key - Hash Key First";
        assert_eq!(
            hex_lower(&hmac_sha256(&key6, data6)),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );

        // RFC 4231 Test Case 7 (both key and data larger than 64 bytes)
        let key7 = [0xaa_u8; 131];
        let data7 =
            b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.";
        assert_eq!(
            hex_lower(&hmac_sha256(&key7, data7)),
            "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2"
        );
    }

    #[test]
    fn base64url_round_trip_and_canonical_rejection() {
        for len in 0..=36 {
            let data: Vec<u8> = (0..len).map(|i| ((i * 37 + 11) & 0xff) as u8).collect();
            let encoded = base64url_encode(&data);
            assert!(!encoded.contains('='));
            assert!(!encoded.contains('+'));
            assert!(!encoded.contains('/'));
            let decoded = base64url_decode(&encoded).expect("decode valid base64url");
            assert_eq!(decoded, data);
        }
        // Invalid length mod 4 == 1
        assert!(base64url_decode("A").is_none());
        // Non-canonical trailing bits in 2-char tail (0x01 has lower 4 bits nonzero)
        assert!(base64url_decode("AB").is_none());
        // Padding rejected
        assert!(base64url_decode("YWJj=").is_none());
    }

    #[test]
    fn task_lifecycle_idempotency_troubles_resume_complete_and_cancel() {
        let mut ledger = Ledger::open_in_memory().expect("in-memory ledger");
        ledger.ensure_tasks_schema().expect("schema idempotent");

        let params = CreateTaskParams {
            idempotency_key: "req-export-001".to_owned(),
            workspace_slug: "demo-cut".to_owned(),
            kind: "render_master".to_owned(),
            current_step: "queued".to_owned(),
            ttl_ms: 60_000,
        };

        let (task1, created1) = ledger.create_or_get_task(&params).expect("create task");
        assert!(created1);
        assert_eq!(task1.status, TaskStatus::Working);
        assert_eq!(task1.progress_pct, 0);
        assert_eq!(task1.current_step, "queued");
        assert_eq!(task1.step_troubles, Vec::<StepTrouble>::new());

        // Idempotent replay returns same record with created_new = false.
        let (task2, created2) = ledger.create_or_get_task(&params).expect("replay task");
        assert!(!created2);
        assert_eq!(task2.task_id, task1.task_id);
        assert_eq!(task2, task1);

        // Append first trouble and clamp progress > 100.
        let trouble1 = StepTrouble {
            step: "audio_norm".to_owned(),
            message: "loudnorm first pass clipped, retrying".to_owned(),
            degraded: true,
            recorded_ms: 1_700_000_001_000,
        };
        let paused = ledger
            .update_task_progress(
                &task1.task_id,
                TaskStatus::InputRequired,
                45,
                "await_approval",
                Some(&trouble1),
                None,
                None,
            )
            .expect("pause for input");
        assert_eq!(paused.status, TaskStatus::InputRequired);
        assert_eq!(paused.progress_pct, 45);
        assert_eq!(paused.step_troubles, vec![trouble1.clone()]);

        // Resume from InputRequired -> Working.
        let resumed = ledger
            .resume_task(&task1.task_id, "mux_final")
            .expect("resume task");
        assert_eq!(resumed.status, TaskStatus::Working);
        assert_eq!(resumed.current_step, "mux_final");
        assert_eq!(resumed.step_troubles, vec![trouble1.clone()]);

        // Append second trouble and complete; prior trouble must remain intact and progress clamped.
        let trouble2 = StepTrouble {
            step: "mux_final".to_owned(),
            message: "fallback software x264 used".to_owned(),
            degraded: true,
            recorded_ms: 1_700_000_002_000,
        };
        let completed = ledger
            .update_task_progress(
                &task1.task_id,
                TaskStatus::Completed,
                142,
                "done",
                Some(&trouble2),
                Some(r#"{"artifact":"deliverables/master.mp4"}"#),
                None,
            )
            .expect("complete task");
        assert_eq!(completed.status, TaskStatus::Completed);
        assert_eq!(completed.progress_pct, 100);
        assert_eq!(completed.step_troubles, vec![trouble1, trouble2]);
        assert_eq!(
            completed.result_json.as_deref(),
            Some(r#"{"artifact":"deliverables/master.mp4"}"#)
        );

        // Terminal task rejects resume, cancel, and further progress updates while preserving state.
        assert!(matches!(
            ledger.resume_task(&task1.task_id, "again"),
            Err(LedgerError::PolicyDenied { .. })
        ));
        assert!(matches!(
            ledger.cancel_task(&task1.task_id, Some("too late")),
            Err(LedgerError::PolicyDenied { .. })
        ));
        let fetched = ledger
            .get_task(&task1.task_id)
            .expect("get task")
            .expect("task present");
        assert_eq!(fetched.status, TaskStatus::Completed);

        // Second task tests cancellation from non-terminal state.
        let (cancellable, created) = ledger
            .create_or_get_task(&CreateTaskParams {
                idempotency_key: "req-cancel-002".to_owned(),
                workspace_slug: "demo-cut".to_owned(),
                kind: "transcribe".to_owned(),
                current_step: "extract_wav".to_owned(),
                ttl_ms: 60_000,
            })
            .expect("create cancellable");
        assert!(created);

        let cancelled = ledger
            .cancel_task(&cancellable.task_id, Some("user aborted"))
            .expect("cancel task");
        assert_eq!(cancelled.status, TaskStatus::Cancelled);
        assert_eq!(cancelled.error_text.as_deref(), Some("user aborted"));

        // List filtering by workspace and status.
        let completed_list = ledger
            .list_tasks(Some("demo-cut"), Some(TaskStatus::Completed), 10)
            .expect("list completed");
        assert_eq!(completed_list.len(), 1);
        assert_eq!(completed_list[0].task_id, task1.task_id);

        let all_list = ledger
            .list_tasks(Some("demo-cut"), None, 10)
            .expect("list all");
        assert_eq!(all_list.len(), 2);
    }

    #[test]
    fn mrtr_sign_verify_tamper_workspace_ttl_and_single_use_replay() {
        let mut ledger = Ledger::open_in_memory().expect("in-memory ledger");
        let signer = MrtrSigner::ephemeral();

        let mutating_payload = MrtrPayload {
            jti: ulid::Ulid::new().to_string(),
            workspace: "studio-alpha".to_owned(),
            op: "publish_video".to_owned(),
            mutating: true,
            iat_ms: 1_000,
            exp_ms: 5_000,
            state: serde_json::json!({ "stage": "confirm", "target": "youtube" }),
        };

        let token = signer.sign(&mutating_payload).expect("sign mutating");
        assert!(token.starts_with("v2."));
        assert_eq!(token.split('.').count(), 3);

        // Valid verify within TTL and matching workspace.
        let verified = signer
            .verify(&token, "studio-alpha", 5_000)
            .expect("verify at exact exp_ms");
        assert_eq!(verified, mutating_payload);

        // Tampered signature rejected.
        let mut tampered_sig = token.clone();
        let last = tampered_sig.pop().expect("non-empty");
        tampered_sig.push(if last == 'A' { 'B' } else { 'A' });
        assert!(matches!(
            signer.verify(&tampered_sig, "studio-alpha", 2_000),
            Err(LedgerError::PolicyDenied { .. })
        ));

        // Wrong workspace rejected.
        assert!(matches!(
            signer.verify(&token, "other-studio", 2_000),
            Err(LedgerError::PolicyDenied { .. })
        ));

        // Expired TTL rejected.
        assert!(matches!(
            signer.verify(&token, "studio-alpha", 5_001),
            Err(LedgerError::PolicyDenied { .. })
        ));

        // Mutating token succeeds once on verify_and_consume, then replay is rejected.
        let consumed = signer
            .verify_and_consume(&mut ledger, &token, "studio-alpha", 2_000)
            .expect("consume once");
        assert_eq!(consumed, mutating_payload);

        let replay = signer.verify_and_consume(&mut ledger, &token, "studio-alpha", 2_001);
        assert!(matches!(replay, Err(LedgerError::PolicyDenied { .. })));

        // Non-mutating token may be verified repeatedly without burning jti.
        let readonly_payload = MrtrPayload {
            jti: ulid::Ulid::new().to_string(),
            workspace: "studio-alpha".to_owned(),
            op: "inspect_timeline".to_owned(),
            mutating: false,
            iat_ms: 1_000,
            exp_ms: 5_000,
            state: serde_json::json!({ "cursor": 42 }),
        };
        let readonly_token = signer.sign(&readonly_payload).expect("sign readonly");
        for ts in [2_000, 2_500, 3_000] {
            let ok = signer
                .verify_and_consume(&mut ledger, &readonly_token, "studio-alpha", ts)
                .expect("non-mutating reusable");
            assert_eq!(ok, readonly_payload);
        }
    }

    #[test]
    fn vault_key_file_created_with_0600_and_reloaded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vault_root = dir.path();

        let signer1 = MrtrSigner::load_or_create_for_vault(vault_root).expect("create vault key");
        let key_path = vault_root.join("_system/mrtr_hmac.key");
        assert!(key_path.is_file());
        assert_eq!(
            fs::metadata(&key_path).expect("meta").len(),
            MRTR_KEY_LEN as u64
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&key_path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "mrtr key must have 0600 permissions");
        }

        let payload = MrtrPayload {
            jti: ulid::Ulid::new().to_string(),
            workspace: "vault-ws".to_owned(),
            op: "resume_cut".to_owned(),
            mutating: false,
            iat_ms: 100,
            exp_ms: 900,
            state: serde_json::json!({ "step": 2 }),
        };
        let token = signer1.sign(&payload).expect("sign with signer1");

        // Reloading from the same vault verifies tokens signed by the first instance.
        let signer2 = MrtrSigner::load_or_create_for_vault(vault_root).expect("reload vault key");
        let verified = signer2
            .verify(&token, "vault-ws", 500)
            .expect("signer2 verifies signer1 token");
        assert_eq!(verified, payload);

        // Symlinked key file must be refused on Unix.
        #[cfg(unix)]
        {
            let sym_dir = tempfile::tempdir().expect("tempdir");
            let sym_sys = sym_dir.path().join("_system");
            fs::create_dir_all(&sym_sys).expect("mkdir _system");
            std::os::unix::fs::symlink(&key_path, sym_sys.join("mrtr_hmac.key"))
                .expect("create symlink");
            assert!(matches!(
                MrtrSigner::load_or_create_for_vault(sym_dir.path()),
                Err(LedgerError::PolicyDenied { .. })
            ));
        }
    }

    #[test]
    fn ttl_reaper_cleans_expired_tasks_and_jtis_while_keeping_live_rows() {
        let mut ledger = Ledger::open_in_memory().expect("in-memory ledger");

        let (expired_task, _) = ledger
            .create_or_get_task(&CreateTaskParams {
                idempotency_key: "exp-1".to_owned(),
                workspace_slug: "ws".to_owned(),
                kind: "polish".to_owned(),
                current_step: "init".to_owned(),
                ttl_ms: -5_000,
            })
            .expect("create expired task");

        let (live_task, _) = ledger
            .create_or_get_task(&CreateTaskParams {
                idempotency_key: "live-1".to_owned(),
                workspace_slug: "ws".to_owned(),
                kind: "polish".to_owned(),
                current_step: "init".to_owned(),
                ttl_ms: 300_000,
            })
            .expect("create live task");

        let now = now_epoch_ms();
        assert!(ledger.consume_mrtr_jti("jti-expired", now - 1_000).expect("jti1"));
        assert!(ledger.consume_mrtr_jti("jti-live", now + 300_000).expect("jti2"));

        let (reaped_tasks, reaped_jtis) = ledger
            .reap_expired_tasks_and_jtis(now)
            .expect("reap expired");
        assert_eq!(reaped_tasks, 1);
        assert_eq!(reaped_jtis, 1);

        assert!(ledger.get_task(&expired_task.task_id).expect("get").is_none());
        assert!(ledger.get_task(&live_task.task_id).expect("get").is_some());

        // Expired JTI was reaped (so re-insert returns true), live JTI remains blocked.
        assert!(
            ledger
                .consume_mrtr_jti("jti-expired", now + 10_000)
                .expect("re-insert reaped jti")
        );
        assert!(
            !ledger
                .consume_mrtr_jti("jti-live", now + 300_000)
                .expect("live jti still blocked")
        );
    }

    #[test]
    fn mrtr_verify_for_op_blocks_cross_op_and_non_mutating_before_burning_jti() {
        let mut ledger = Ledger::open_in_memory().expect("in-memory ledger");
        let signer = MrtrSigner::ephemeral();

        let mutating_payload = MrtrPayload {
            jti: ulid::Ulid::new().to_string(),
            workspace: "studio-alpha".to_owned(),
            op: "studio_approval.decide".to_owned(),
            mutating: true,
            iat_ms: 1_000,
            exp_ms: 5_000,
            state: serde_json::json!({ "approval_id": "apr-1" }),
        };
        let token = signer.sign(&mutating_payload).expect("sign mutating");

        // Wrong op MUST be rejected without burning the JTI.
        assert!(matches!(
            signer.verify_and_consume_for_op(
                &mut ledger,
                &token,
                "studio-alpha",
                "other.op",
                true,
                2_000,
            ),
            Err(LedgerError::PolicyDenied { .. })
        ));

        // Now verifying with the real op still succeeds once (JTI was not burned).
        let ok = signer
            .verify_and_consume_for_op(
                &mut ledger,
                &token,
                "studio-alpha",
                "studio_approval.decide",
                true,
                2_001,
            )
            .expect("real op succeeds once");
        assert_eq!(ok, mutating_payload);

        // Second use with real op is rejected as replay.
        assert!(matches!(
            signer.verify_and_consume_for_op(
                &mut ledger,
                &token,
                "studio-alpha",
                "studio_approval.decide",
                true,
                2_002,
            ),
            Err(LedgerError::PolicyDenied { .. })
        ));

        // Non-mutating token MUST be rejected when require_mutating is true.
        let readonly_payload = MrtrPayload {
            jti: ulid::Ulid::new().to_string(),
            workspace: "studio-alpha".to_owned(),
            op: "studio_approval.decide".to_owned(),
            mutating: false,
            iat_ms: 1_000,
            exp_ms: 5_000,
            state: serde_json::json!({ "approval_id": "apr-2" }),
        };
        let readonly_token = signer.sign(&readonly_payload).expect("sign readonly");
        assert!(matches!(
            signer.verify_for_op(
                &readonly_token,
                "studio-alpha",
                "studio_approval.decide",
                true,
                2_000,
            ),
            Err(LedgerError::PolicyDenied { .. })
        ));
        assert!(matches!(
            signer.verify_and_consume_for_op(
                &mut ledger,
                &readonly_token,
                "studio-alpha",
                "studio_approval.decide",
                true,
                2_000,
            ),
            Err(LedgerError::PolicyDenied { .. })
        ));
    }
}
