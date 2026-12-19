use crate::{Ledger, LedgerError};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use vh_core::{
    AgentId, ArtifactHash, ConversationId, CriticStatus, CriticVerdict, EngineKind, ExecutionMode,
    MessageId, MessageRole, ProjectSlug, ReasoningEffort, RenderJobId, StudioArtifactCard,
    ToolStepRecord, VideoEngineKind,
};

/// Opaque, lossless undo data. Keep serialized fields and timestamps verbatim.
#[derive(Debug, Clone)]
pub struct ConversationSnapshot {
    conversation: SnapshotRow,
    messages: Vec<SnapshotRow>,
    contexts: Vec<SnapshotRow>,
    sessions: Vec<SnapshotRow>,
}

type SnapshotRow = Vec<rusqlite::types::Value>;

fn snapshot_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnapshotRow> {
    (0..row.as_ref().column_count())
        .map(|i| row.get(i))
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationRecord {
    pub id: ConversationId,
    pub title: String,
    pub project_slug: Option<ProjectSlug>,
    pub lead_agent_id: AgentId,
    pub participants: Vec<AgentId>,
    pub engine: EngineKind,
    pub model: Option<String>,
    pub reasoning_effort: ReasoningEffort,
    pub execution_mode: ExecutionMode,
    pub pinned: bool,
    pub unread: bool,
    pub archived: bool,
    pub parent_conversation_id: Option<ConversationId>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MessageStatus {
    Streaming,
    #[default]
    Completed,
    Interrupted,
    Failed,
}

impl MessageStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::Completed => "completed",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "streaming" => Self::Streaming,
            "interrupted" => Self::Interrupted,
            "failed" => Self::Failed,
            _ => Self::Completed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageRecord {
    pub id: MessageId,
    pub conversation_id: ConversationId,
    pub role: MessageRole,
    pub agent_id: Option<AgentId>,
    pub body: String,
    pub thinking: Vec<String>,
    pub tool_steps: Vec<ToolStepRecord>,
    pub changed_files: Vec<String>,
    pub artifact_cards: Vec<StudioArtifactCard>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub duration_ms: u64,
    pub session_id: Option<String>,
    #[serde(default)]
    pub status: MessageStatus,
    #[serde(default)]
    pub attachments: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderJobRecord {
    pub id: RenderJobId,
    pub project_slug: ProjectSlug,
    pub engine_kind: VideoEngineKind,
    pub status: String,
    pub spec_sha256: Option<ArtifactHash>,
    pub output_artifact_sha256: Option<ArtifactHash>,
    pub contact_sheet_path: Option<String>,
    pub critic_verdict: Option<CriticVerdict>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CriticVerdictRecord {
    pub verdict_id: String,
    pub project_slug: ProjectSlug,
    pub artifact_sha256: Option<ArtifactHash>,
    pub verdict: CriticVerdict,
}

#[derive(Debug, Clone)]
pub struct NewConversationParams {
    pub title: String,
    pub project_slug: Option<ProjectSlug>,
    pub lead_agent_id: AgentId,
    pub participants: Vec<AgentId>,
    pub engine: EngineKind,
    pub model: Option<String>,
    pub reasoning_effort: ReasoningEffort,
    pub execution_mode: ExecutionMode,
    pub parent_conversation_id: Option<ConversationId>,
}

#[derive(Debug, Clone)]
pub struct NewMessageParams {
    pub conversation_id: ConversationId,
    pub role: MessageRole,
    pub agent_id: Option<AgentId>,
    pub body: String,
    pub thinking: Vec<String>,
    pub tool_steps: Vec<ToolStepRecord>,
    pub changed_files: Vec<String>,
    pub artifact_cards: Vec<StudioArtifactCard>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub duration_ms: u64,
    pub session_id: Option<String>,
    pub status: MessageStatus,
    pub attachments: Vec<String>,
}

struct RawConversationRow {
    id: String,
    title: String,
    project_slug: Option<String>,
    lead_agent_id: String,
    participants_json: String,
    engine: String,
    model: Option<String>,
    reasoning_effort: String,
    execution_mode: String,
    pinned: i64,
    unread: i64,
    archived: i64,
    parent_conversation_id: Option<String>,
    created_at: String,
    updated_at: String,
}

impl RawConversationRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            title: row.get(1)?,
            project_slug: row.get(2)?,
            lead_agent_id: row.get(3)?,
            participants_json: row.get(4)?,
            engine: row.get(5)?,
            model: row.get(6)?,
            reasoning_effort: row.get(7)?,
            execution_mode: row.get(8)?,
            pinned: row.get(9)?,
            unread: row.get(10)?,
            archived: row.get(11)?,
            parent_conversation_id: row.get(12)?,
            created_at: row.get(13)?,
            updated_at: row.get(14)?,
        })
    }

    fn into_record(self) -> Result<ConversationRecord, LedgerError> {
        let id = ConversationId::parse(&self.id)?;
        let project_slug = self
            .project_slug
            .as_deref()
            .and_then(|s| ProjectSlug::parse(s).ok());
        let participants: Vec<AgentId> =
            serde_json::from_str(&self.participants_json).unwrap_or_default();
        let parent_conversation_id = self
            .parent_conversation_id
            .as_deref()
            .and_then(|s| ConversationId::parse(s).ok());
        Ok(ConversationRecord {
            id,
            title: self.title,
            project_slug,
            lead_agent_id: AgentId::new(self.lead_agent_id),
            participants,
            engine: EngineKind::parse(&self.engine).unwrap_or(EngineKind::Agy),
            model: self.model,
            reasoning_effort: ReasoningEffort::parse(&self.reasoning_effort)
                .unwrap_or(ReasoningEffort::High),
            execution_mode: ExecutionMode::parse(&self.execution_mode)
                .unwrap_or(ExecutionMode::Auto),
            pinned: self.pinned != 0,
            unread: self.unread != 0,
            archived: self.archived != 0,
            parent_conversation_id,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

struct RawMessageRow {
    id: String,
    conversation_id: String,
    role: String,
    agent_id: Option<String>,
    body: String,
    thinking_json: String,
    tool_steps_json: String,
    changed_files_json: String,
    artifact_cards_json: String,
    input_tokens: i64,
    output_tokens: i64,
    duration_ms: i64,
    session_id: Option<String>,
    status: String,
    attachments_json: String,
    created_at: String,
}

impl RawMessageRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            conversation_id: row.get(1)?,
            role: row.get(2)?,
            agent_id: row.get(3)?,
            body: row.get(4)?,
            thinking_json: row.get(5)?,
            tool_steps_json: row.get(6)?,
            changed_files_json: row.get(7)?,
            artifact_cards_json: row.get(8)?,
            input_tokens: row.get(9)?,
            output_tokens: row.get(10)?,
            duration_ms: row.get(11)?,
            session_id: row.get(12)?,
            status: row.get(13)?,
            attachments_json: row.get(14)?,
            created_at: row.get(15)?,
        })
    }

    fn into_record(self) -> Result<MessageRecord, LedgerError> {
        Ok(MessageRecord {
            id: MessageId::parse(&self.id)?,
            conversation_id: ConversationId::parse(&self.conversation_id)?,
            role: MessageRole::parse(&self.role).unwrap_or(MessageRole::Assistant),
            agent_id: self.agent_id.map(AgentId::new),
            body: self.body,
            thinking: serde_json::from_str(&self.thinking_json).unwrap_or_default(),
            tool_steps: serde_json::from_str(&self.tool_steps_json).unwrap_or_default(),
            changed_files: serde_json::from_str(&self.changed_files_json).unwrap_or_default(),
            artifact_cards: serde_json::from_str(&self.artifact_cards_json).unwrap_or_default(),
            input_tokens: self.input_tokens.max(0) as u64,
            output_tokens: self.output_tokens.max(0) as u64,
            duration_ms: self.duration_ms.max(0) as u64,
            session_id: self.session_id,
            status: MessageStatus::parse(&self.status),
            attachments: serde_json::from_str(&self.attachments_json).unwrap_or_default(),
            created_at: self.created_at,
        })
    }
}

impl Ledger {
    pub fn create_conversation(
        &mut self,
        params_in: NewConversationParams,
    ) -> Result<ConversationRecord, LedgerError> {
        let now = Timestamp::now().to_string();
        let id = ConversationId::generate();
        let participants_json = serde_json::to_string(&params_in.participants)?;
        self.conn.execute(
            "INSERT INTO conversations (
                id, title, project_slug, lead_agent_id, participants_json,
                engine, model, reasoning_effort, execution_mode,
                pinned, unread, archived, parent_conversation_id, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, 0, ?10, ?11, ?11)",
            params![
                id.as_str(),
                params_in.title,
                params_in.project_slug.as_ref().map(ProjectSlug::as_str),
                params_in.lead_agent_id.as_str(),
                participants_json,
                params_in.engine.as_str(),
                params_in.model,
                params_in.reasoning_effort.as_str(),
                params_in.execution_mode.as_str(),
                params_in
                    .parent_conversation_id
                    .as_ref()
                    .map(ConversationId::as_str),
                now,
            ],
        )?;
        Ok(ConversationRecord {
            id,
            title: params_in.title,
            project_slug: params_in.project_slug,
            lead_agent_id: params_in.lead_agent_id,
            participants: params_in.participants,
            engine: params_in.engine,
            model: params_in.model,
            reasoning_effort: params_in.reasoning_effort,
            execution_mode: params_in.execution_mode,
            pinned: false,
            unread: false,
            archived: false,
            parent_conversation_id: params_in.parent_conversation_id,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn list_conversations(&self) -> Result<Vec<ConversationRecord>, LedgerError> {
        let sidebar = self.sidebar_source()?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, title, project_slug, lead_agent_id, participants_json,
                    engine, model, reasoning_effort, execution_mode,
                    pinned, unread, archived, parent_conversation_id, created_at, updated_at
             FROM conversations
             WHERE NOT EXISTS (SELECT 1 FROM {sidebar} s WHERE s.slug=conversations.project_slug AND s.trashed IS NOT NULL)
             ORDER BY pinned DESC, updated_at DESC",
        ))?;
        let rows = stmt.query_map([], RawConversationRow::from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?.into_record()?);
        }
        Ok(out)
    }

    pub fn update_conversation_flags(
        &mut self,
        conv_id: &ConversationId,
        title: Option<&str>,
        pinned: Option<bool>,
        unread: Option<bool>,
        archived: Option<bool>,
    ) -> Result<(), LedgerError> {
        let now = Timestamp::now().to_string();
        if let Some(t) = title {
            self.conn.execute(
                "UPDATE conversations SET title = ?1, updated_at = ?2 WHERE id = ?3",
                params![t, now, conv_id.as_str()],
            )?;
        }
        if let Some(p) = pinned {
            self.conn.execute(
                "UPDATE conversations SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
                params![i64::from(p), now, conv_id.as_str()],
            )?;
        }
        if let Some(u) = unread {
            self.conn.execute(
                "UPDATE conversations SET unread = ?1, updated_at = ?2 WHERE id = ?3",
                params![i64::from(u), now, conv_id.as_str()],
            )?;
        }
        if let Some(a) = archived {
            self.conn.execute(
                "UPDATE conversations SET archived = ?1, updated_at = ?2 WHERE id = ?3",
                params![i64::from(a), now, conv_id.as_str()],
            )?;
        }
        Ok(())
    }

    pub fn delete_conversation(&mut self, conv_id: &ConversationId) -> Result<(), LedgerError> {
        self.conn.execute(
            "DELETE FROM conversations WHERE id = ?1",
            params![conv_id.as_str()],
        )?;
        Ok(())
    }

    /// Read the conversation and all rows that cascade on delete in one transaction.
    pub fn snapshot_conversation(
        &self,
        conv_id: &ConversationId,
    ) -> Result<ConversationSnapshot, LedgerError> {
        let tx = self.conn.unchecked_transaction()?;
        let id = conv_id.as_str();
        let conversation = tx.query_row(
            "SELECT * FROM conversations WHERE id = ?1",
            [id],
            snapshot_row,
        )?;
        let read = |sql: &str| -> rusqlite::Result<Vec<SnapshotRow>> {
            tx.prepare(sql)?.query_map([id], snapshot_row)?.collect()
        };
        let snapshot = ConversationSnapshot {
            conversation,
            messages: read("SELECT * FROM messages WHERE conversation_id = ?1 ORDER BY rowid")?,
            contexts: read(
                "SELECT * FROM message_contexts WHERE message_id IN
                (SELECT id FROM messages WHERE conversation_id = ?1)",
            )?,
            sessions: read("SELECT * FROM conversation_sessions WHERE conversation_id = ?1")?,
        };
        tx.commit()?;
        Ok(snapshot)
    }

    /// Restore a deleted conversation atomically. Conflicts abort the entire undo.
    pub fn restore_conversation_snapshot(
        &mut self,
        snapshot: &ConversationSnapshot,
    ) -> Result<(), LedgerError> {
        let tx = self.write_transaction()?;
        for (table, rows) in [
            (
                "conversations",
                std::slice::from_ref(&snapshot.conversation),
            ),
            ("messages", snapshot.messages.as_slice()),
            ("message_contexts", snapshot.contexts.as_slice()),
            ("conversation_sessions", snapshot.sessions.as_slice()),
        ] {
            let Some(first) = rows.first() else { continue };
            let placeholders = vec!["?"; first.len()].join(",");
            let mut insert = tx.prepare(&format!("INSERT INTO {table} VALUES ({placeholders})"))?;
            for row in rows {
                insert.execute(rusqlite::params_from_iter(row))?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn restore_conversation(
        &mut self,
        conv: &ConversationRecord,
        messages: &[MessageRecord],
    ) -> Result<(), LedgerError> {
        let tx = self.write_transaction()?;
        let participants_json = serde_json::to_string(&conv.participants)?;
        tx.execute(
            "INSERT INTO conversations (
                id, title, project_slug, lead_agent_id, participants_json,
                engine, model, reasoning_effort, execution_mode,
                pinned, unread, archived, parent_conversation_id, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(id) DO UPDATE SET
                title=excluded.title,
                project_slug=excluded.project_slug,
                lead_agent_id=excluded.lead_agent_id,
                participants_json=excluded.participants_json,
                engine=excluded.engine,
                model=excluded.model,
                reasoning_effort=excluded.reasoning_effort,
                execution_mode=excluded.execution_mode,
                pinned=excluded.pinned,
                unread=excluded.unread,
                archived=excluded.archived,
                parent_conversation_id=excluded.parent_conversation_id,
                created_at=excluded.created_at,
                updated_at=excluded.updated_at",
            params![
                conv.id.as_str(),
                conv.title,
                conv.project_slug.as_ref().map(ProjectSlug::as_str),
                conv.lead_agent_id.as_str(),
                participants_json,
                conv.engine.as_str(),
                conv.model,
                conv.reasoning_effort.as_str(),
                conv.execution_mode.as_str(),
                i64::from(conv.pinned),
                i64::from(conv.unread),
                i64::from(conv.archived),
                conv.parent_conversation_id
                    .as_ref()
                    .map(ConversationId::as_str),
                conv.created_at,
                conv.updated_at,
            ],
        )?;
        for m in messages {
            tx.execute(
                "INSERT INTO messages (
                    id, conversation_id, role, agent_id, body,
                    thinking_json, tool_steps_json, changed_files_json, artifact_cards_json,
                    input_tokens, output_tokens, duration_ms, session_id, status, attachments_json,
                    created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(id) DO UPDATE SET
                conversation_id=excluded.conversation_id,
                role=excluded.role,
                agent_id=excluded.agent_id,
                body=excluded.body,
                thinking_json=excluded.thinking_json,
                tool_steps_json=excluded.tool_steps_json,
                changed_files_json=excluded.changed_files_json,
                artifact_cards_json=excluded.artifact_cards_json,
                input_tokens=excluded.input_tokens,
                output_tokens=excluded.output_tokens,
                duration_ms=excluded.duration_ms,
                session_id=excluded.session_id,
                status=excluded.status,
                attachments_json=excluded.attachments_json,
                created_at=excluded.created_at",
                params![
                    m.id.as_str(),
                    m.conversation_id.as_str(),
                    m.role.as_str(),
                    m.agent_id.as_ref().map(AgentId::as_str),
                    m.body,
                    serde_json::to_string(&m.thinking)?,
                    serde_json::to_string(&m.tool_steps)?,
                    serde_json::to_string(&m.changed_files)?,
                    serde_json::to_string(&m.artifact_cards)?,
                    m.input_tokens.cast_signed(),
                    m.output_tokens.cast_signed(),
                    m.duration_ms.cast_signed(),
                    m.session_id,
                    m.status.as_str(),
                    serde_json::to_string(&m.attachments)?,
                    m.created_at,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn append_message(
        &mut self,
        msg_in: NewMessageParams,
    ) -> Result<MessageRecord, LedgerError> {
        self.append_message_with_context(msg_in, None::<&()>)
    }

    pub fn message_context<T: serde::de::DeserializeOwned>(
        &self,
        id: &MessageId,
    ) -> Result<Option<T>, LedgerError> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT context_json FROM message_contexts WHERE message_id = ?1",
                [id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(json.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    pub fn append_message_with_context<T: Serialize>(
        &mut self,
        msg_in: NewMessageParams,
        context: Option<&T>,
    ) -> Result<MessageRecord, LedgerError> {
        let now = Timestamp::now().to_string();
        let id = MessageId::generate();
        let tx = self.write_transaction()?;
        tx.execute(
            "INSERT INTO messages (
                id, conversation_id, role, agent_id, body,
                thinking_json, tool_steps_json, changed_files_json, artifact_cards_json,
                input_tokens, output_tokens, duration_ms, session_id, status, attachments_json,
                created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                id.as_str(),
                msg_in.conversation_id.as_str(),
                msg_in.role.as_str(),
                msg_in.agent_id.as_ref().map(AgentId::as_str),
                msg_in.body,
                serde_json::to_string(&msg_in.thinking)?,
                serde_json::to_string(&msg_in.tool_steps)?,
                serde_json::to_string(&msg_in.changed_files)?,
                serde_json::to_string(&msg_in.artifact_cards)?,
                msg_in.input_tokens.cast_signed(),
                msg_in.output_tokens.cast_signed(),
                msg_in.duration_ms.cast_signed(),
                msg_in.session_id,
                msg_in.status.as_str(),
                serde_json::to_string(&msg_in.attachments)?,
                now,
            ],
        )?;
        if let Some(context) = context {
            tx.execute(
                "INSERT INTO message_contexts (message_id, context_json) VALUES (?1, ?2)",
                params![id.as_str(), serde_json::to_string(context)?],
            )?;
        }
        tx.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now, msg_in.conversation_id.as_str()],
        )?;
        tx.commit()?;
        Ok(MessageRecord {
            id,
            conversation_id: msg_in.conversation_id,
            role: msg_in.role,
            agent_id: msg_in.agent_id,
            body: msg_in.body,
            thinking: msg_in.thinking,
            tool_steps: msg_in.tool_steps,
            changed_files: msg_in.changed_files,
            artifact_cards: msg_in.artifact_cards,
            input_tokens: msg_in.input_tokens,
            output_tokens: msg_in.output_tokens,
            duration_ms: msg_in.duration_ms,
            session_id: msg_in.session_id,
            status: msg_in.status,
            attachments: msg_in.attachments,
            created_at: now,
        })
    }

    pub fn list_messages(
        &self,
        conv_id: &ConversationId,
    ) -> Result<Vec<MessageRecord>, LedgerError> {
        let mut status = "status";
        let mut attachments = "attachments_json";
        if self.read_only {
            let columns = super::message_columns(&self.conn)?;
            if !columns.iter().any(|column| column == status) {
                status = "'completed'";
            }
            if !columns.iter().any(|column| column == attachments) {
                attachments = "'[]'";
            }
        }
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, conversation_id, role, agent_id, body,
                    thinking_json, tool_steps_json, changed_files_json, artifact_cards_json,
                    input_tokens, output_tokens, duration_ms, session_id, {status}, {attachments},
                    created_at
             FROM messages
             WHERE conversation_id = ?1
             ORDER BY created_at ASC, rowid ASC",
        ))?;
        let rows = stmt.query_map(params![conv_id.as_str()], RawMessageRow::from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?.into_record()?);
        }
        Ok(out)
    }

    pub fn upsert_conversation_session(
        &mut self,
        conv_id: &ConversationId,
        agent_id: &AgentId,
        engine: EngineKind,
        session_id: &str,
    ) -> Result<(), LedgerError> {
        let now = Timestamp::now().to_string();
        self.conn.execute(
            "INSERT INTO conversation_sessions (
                conversation_id, agent_id, engine, session_id, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(conversation_id, agent_id, engine) DO UPDATE SET
                session_id = excluded.session_id,
                updated_at = excluded.updated_at",
            params![
                conv_id.as_str(),
                agent_id.as_str(),
                engine.as_str(),
                session_id,
                now,
            ],
        )?;
        Ok(())
    }

    pub fn get_conversation_session(
        &self,
        conv_id: &ConversationId,
        agent_id: &AgentId,
        engine: EngineKind,
    ) -> Result<Option<String>, LedgerError> {
        let session = self
            .conn
            .query_row(
                "SELECT session_id
                 FROM conversation_sessions
                 WHERE conversation_id = ?1 AND agent_id = ?2 AND engine = ?3",
                params![conv_id.as_str(), agent_id.as_str(), engine.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(session)
    }

    pub fn clear_conversation_sessions(
        &mut self,
        conv_id: &ConversationId,
        engine_filter: Option<EngineKind>,
    ) -> Result<usize, LedgerError> {
        let affected = match engine_filter {
            Some(engine) => self.conn.execute(
                "DELETE FROM conversation_sessions WHERE conversation_id = ?1 AND engine = ?2",
                params![conv_id.as_str(), engine.as_str()],
            )?,
            None => self.conn.execute(
                "DELETE FROM conversation_sessions WHERE conversation_id = ?1",
                params![conv_id.as_str()],
            )?,
        };
        Ok(affected)
    }

    pub fn update_conversation_runtime(
        &mut self,
        conv_id: &ConversationId,
        engine: EngineKind,
        model: Option<&str>,
        effort: ReasoningEffort,
        mode: ExecutionMode,
    ) -> Result<(), LedgerError> {
        let now = Timestamp::now().to_string();
        self.conn.execute(
            "UPDATE conversations
             SET engine = ?1, model = ?2, reasoning_effort = ?3, execution_mode = ?4, updated_at = ?5
             WHERE id = ?6",
            params![
                engine.as_str(),
                model,
                effort.as_str(),
                mode.as_str(),
                now,
                conv_id.as_str(),
            ],
        )?;
        Ok(())
    }

    pub fn upsert_streaming_message(
        &mut self,
        id: &MessageId,
        params_in: NewMessageParams,
    ) -> Result<MessageRecord, LedgerError> {
        let now = Timestamp::now().to_string();
        let thinking_json = serde_json::to_string(&params_in.thinking)?;
        let tool_steps_json = serde_json::to_string(&params_in.tool_steps)?;
        let changed_files_json = serde_json::to_string(&params_in.changed_files)?;
        let artifact_cards_json = serde_json::to_string(&params_in.artifact_cards)?;
        let attachments_json = serde_json::to_string(&params_in.attachments)?;

        let tx = self.write_transaction()?;
        tx.execute(
            "INSERT INTO messages (
                id, conversation_id, role, agent_id, body,
                thinking_json, tool_steps_json, changed_files_json, artifact_cards_json,
                input_tokens, output_tokens, duration_ms, session_id, status, attachments_json,
                created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(id) DO UPDATE SET
                body = excluded.body,
                thinking_json = excluded.thinking_json,
                tool_steps_json = excluded.tool_steps_json,
                changed_files_json = excluded.changed_files_json,
                artifact_cards_json = excluded.artifact_cards_json,
                input_tokens = excluded.input_tokens,
                output_tokens = excluded.output_tokens,
                duration_ms = excluded.duration_ms,
                session_id = excluded.session_id,
                status = excluded.status,
                attachments_json = excluded.attachments_json",
            params![
                id.as_str(),
                params_in.conversation_id.as_str(),
                params_in.role.as_str(),
                params_in.agent_id.as_ref().map(AgentId::as_str),
                params_in.body,
                thinking_json,
                tool_steps_json,
                changed_files_json,
                artifact_cards_json,
                params_in.input_tokens.cast_signed(),
                params_in.output_tokens.cast_signed(),
                params_in.duration_ms.cast_signed(),
                params_in.session_id,
                params_in.status.as_str(),
                attachments_json,
                now,
            ],
        )?;
        let created_at: String = tx.query_row(
            "SELECT created_at FROM messages WHERE id = ?1",
            params![id.as_str()],
            |row| row.get(0),
        )?;
        tx.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now, params_in.conversation_id.as_str()],
        )?;
        tx.commit()?;

        Ok(MessageRecord {
            id: id.clone(),
            conversation_id: params_in.conversation_id,
            role: params_in.role,
            agent_id: params_in.agent_id,
            body: params_in.body,
            thinking: params_in.thinking,
            tool_steps: params_in.tool_steps,
            changed_files: params_in.changed_files,
            artifact_cards: params_in.artifact_cards,
            input_tokens: params_in.input_tokens,
            output_tokens: params_in.output_tokens,
            duration_ms: params_in.duration_ms,
            session_id: params_in.session_id,
            status: params_in.status,
            attachments: params_in.attachments,
            created_at,
        })
    }

    pub fn mark_orphaned_streaming_interrupted(&mut self) -> Result<usize, LedgerError> {
        let affected = self.conn.execute(
            "UPDATE messages SET status = 'interrupted' WHERE status = 'streaming'",
            [],
        )?;
        Ok(affected)
    }

    pub fn truncate_messages_from(
        &mut self,
        conv_id: &ConversationId,
        message_id: &MessageId,
    ) -> Result<usize, LedgerError> {
        let tx = self.write_transaction()?;
        let target_rowid: Option<i64> = tx
            .query_row(
                "SELECT rowid FROM messages WHERE conversation_id = ?1 AND id = ?2",
                params![conv_id.as_str(), message_id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(rowid) = target_rowid else {
            return Ok(0);
        };
        let deleted = tx.execute(
            "DELETE FROM messages WHERE conversation_id = ?1 AND rowid >= ?2",
            params![conv_id.as_str(), rowid],
        )?;
        let now = Timestamp::now().to_string();
        tx.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now, conv_id.as_str()],
        )?;
        tx.commit()?;
        Ok(deleted)
    }

    pub fn fork_conversation_up_to(
        &mut self,
        source_conv_id: &ConversationId,
        up_to_message_id: &MessageId,
        new_title: Option<String>,
    ) -> Result<ConversationRecord, LedgerError> {
        let tx = self.write_transaction()?;
        let source_row = tx
            .query_row(
                "SELECT id, title, project_slug, lead_agent_id, participants_json,
                        engine, model, reasoning_effort, execution_mode,
                        pinned, unread, archived, parent_conversation_id, created_at, updated_at
                 FROM conversations
                 WHERE id = ?1",
                params![source_conv_id.as_str()],
                RawConversationRow::from_row,
            )
            .optional()?
            .ok_or_else(|| LedgerError::ConversationNotFound(source_conv_id.to_string()))?;
        let source = source_row.into_record()?;

        let target_rowid: i64 = tx
            .query_row(
                "SELECT rowid FROM messages WHERE conversation_id = ?1 AND id = ?2",
                params![source_conv_id.as_str(), up_to_message_id.as_str()],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| LedgerError::MessageNotFound(up_to_message_id.to_string()))?;

        let prefix_rows: Vec<RawMessageRow> = {
            let mut stmt = tx.prepare(
                "SELECT id, conversation_id, role, agent_id, body,
                        thinking_json, tool_steps_json, changed_files_json, artifact_cards_json,
                        input_tokens, output_tokens, duration_ms, session_id, status,
                        attachments_json, created_at
                 FROM messages
                 WHERE conversation_id = ?1 AND rowid <= ?2
                 ORDER BY rowid ASC",
            )?;
            let mapped = stmt.query_map(
                params![source_conv_id.as_str(), target_rowid],
                RawMessageRow::from_row,
            )?;
            let mut rows = Vec::new();
            for row in mapped {
                rows.push(row?);
            }
            rows
        };

        let now = Timestamp::now().to_string();
        let new_id = ConversationId::generate();
        let title = new_title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| format!("{} (Fork)", source.title));
        let participants_json = serde_json::to_string(&source.participants)?;
        let parent_conversation_id = Some(source_conv_id.clone());

        tx.execute(
            "INSERT INTO conversations (
                id, title, project_slug, lead_agent_id, participants_json,
                engine, model, reasoning_effort, execution_mode,
                pinned, unread, archived, parent_conversation_id, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, 0, ?10, ?11, ?11)",
            params![
                new_id.as_str(),
                title,
                source.project_slug.as_ref().map(ProjectSlug::as_str),
                source.lead_agent_id.as_str(),
                participants_json,
                source.engine.as_str(),
                source.model,
                source.reasoning_effort.as_str(),
                source.execution_mode.as_str(),
                source_conv_id.as_str(),
                now,
            ],
        )?;

        for raw_msg in prefix_rows {
            let fresh_msg_id = MessageId::generate();
            let forked_status = if MessageStatus::parse(&raw_msg.status) == MessageStatus::Streaming
            {
                MessageStatus::Interrupted.as_str()
            } else {
                raw_msg.status.as_str()
            };
            tx.execute(
                "INSERT INTO messages (
                    id, conversation_id, role, agent_id, body,
                    thinking_json, tool_steps_json, changed_files_json, artifact_cards_json,
                    input_tokens, output_tokens, duration_ms, session_id, status, attachments_json,
                    created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, ?13, ?14, ?15)",
                params![
                    fresh_msg_id.as_str(),
                    new_id.as_str(),
                    raw_msg.role,
                    raw_msg.agent_id,
                    raw_msg.body,
                    raw_msg.thinking_json,
                    raw_msg.tool_steps_json,
                    raw_msg.changed_files_json,
                    raw_msg.artifact_cards_json,
                    raw_msg.input_tokens,
                    raw_msg.output_tokens,
                    raw_msg.duration_ms,
                    forked_status,
                    raw_msg.attachments_json,
                    raw_msg.created_at,
                ],
            )?;
        }

        tx.commit()?;

        Ok(ConversationRecord {
            id: new_id,
            title,
            project_slug: source.project_slug,
            lead_agent_id: source.lead_agent_id,
            participants: source.participants,
            engine: source.engine,
            model: source.model,
            reasoning_effort: source.reasoning_effort,
            execution_mode: source.execution_mode,
            pinned: false,
            unread: false,
            archived: false,
            parent_conversation_id,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn record_render_job(
        &mut self,
        project_slug: &ProjectSlug,
        engine_kind: VideoEngineKind,
        status: &str,
        spec_sha256: Option<ArtifactHash>,
        output_artifact_sha256: Option<ArtifactHash>,
        contact_sheet_path: Option<&str>,
    ) -> Result<RenderJobRecord, LedgerError> {
        let id = RenderJobId::generate();
        let now = Timestamp::now().to_string();
        let finished = if matches!(status, "done" | "failed" | "promoted") {
            Some(now.clone())
        } else {
            None
        };
        self.conn.execute(
            "INSERT INTO render_jobs (
                id, project_slug, engine_kind, status, spec_sha256,
                output_artifact_sha256, contact_sheet_path, critic_verdict_json,
                created_at, finished_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)",
            params![
                id.as_str(),
                project_slug.as_str(),
                engine_kind.as_str(),
                status,
                spec_sha256.map(ArtifactHash::to_hex),
                output_artifact_sha256.map(ArtifactHash::to_hex),
                contact_sheet_path,
                now,
                finished,
            ],
        )?;
        Ok(RenderJobRecord {
            id,
            project_slug: project_slug.clone(),
            engine_kind,
            status: status.to_owned(),
            spec_sha256,
            output_artifact_sha256,
            contact_sheet_path: contact_sheet_path.map(ToOwned::to_owned),
            critic_verdict: None,
            created_at: now,
            finished_at: finished,
        })
    }

    pub fn list_render_jobs(
        &self,
        project_slug: &ProjectSlug,
    ) -> Result<Vec<RenderJobRecord>, LedgerError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project_slug, engine_kind, status, spec_sha256,
                    output_artifact_sha256, contact_sheet_path, critic_verdict_json,
                    created_at, finished_at
             FROM render_jobs
             WHERE project_slug = ?1
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![project_slug.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, Option<String>>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (
                id_s,
                slug_s,
                eng_s,
                status,
                spec_opt,
                out_opt,
                cs_opt,
                verdict_opt,
                created_at,
                finished_at,
            ) = row?;
            out.push(RenderJobRecord {
                id: RenderJobId::parse(&id_s)?,
                project_slug: ProjectSlug::parse(&slug_s)?,
                engine_kind: VideoEngineKind::parse(&eng_s).unwrap_or(VideoEngineKind::TalkingHead),
                status,
                spec_sha256: spec_opt.as_deref().and_then(|s| s.parse().ok()),
                output_artifact_sha256: out_opt.as_deref().and_then(|s| s.parse().ok()),
                contact_sheet_path: cs_opt,
                critic_verdict: verdict_opt
                    .as_deref()
                    .and_then(|j| serde_json::from_str(j).ok()),
                created_at,
                finished_at,
            });
        }
        Ok(out)
    }

    pub fn record_critic_verdict(
        &mut self,
        project_slug: &ProjectSlug,
        artifact_sha256: Option<ArtifactHash>,
        verdict: &CriticVerdict,
    ) -> Result<CriticVerdictRecord, LedgerError> {
        let verdict_id = format!("crit-{}", ulid::Ulid::new());
        let payload_json = serde_json::to_string(verdict)?;
        self.conn.execute(
            "INSERT INTO critic_verdicts (
                verdict_id, project_slug, artifact_sha256, reviewer_role, status, payload_json, evaluated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                verdict_id,
                project_slug.as_str(),
                artifact_sha256.map(ArtifactHash::to_hex),
                verdict.reviewer_role,
                verdict.status.as_str(),
                payload_json,
                verdict.evaluated_at,
            ],
        )?;
        Ok(CriticVerdictRecord {
            verdict_id,
            project_slug: project_slug.clone(),
            artifact_sha256,
            verdict: verdict.clone(),
        })
    }

    pub fn latest_critic_verdict(
        &self,
        project_slug: &ProjectSlug,
    ) -> Result<Option<CriticVerdictRecord>, LedgerError> {
        let row = self
            .conn
            .query_row(
                "SELECT verdict_id, project_slug, artifact_sha256, payload_json
                 FROM critic_verdicts
                 WHERE project_slug = ?1
                 ORDER BY evaluated_at DESC, rowid DESC
                 LIMIT 1",
                params![project_slug.as_str()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        match row {
            Some((verdict_id, slug_s, sha_opt, payload_json)) => {
                let verdict: CriticVerdict = serde_json::from_str(&payload_json)?;
                Ok(Some(CriticVerdictRecord {
                    verdict_id,
                    project_slug: ProjectSlug::parse(&slug_s)?,
                    artifact_sha256: sha_opt.as_deref().and_then(|s| s.parse().ok()),
                    verdict,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn has_shipping_critic_verdict(
        &self,
        project_slug: &ProjectSlug,
    ) -> Result<bool, LedgerError> {
        Ok(self
            .latest_critic_verdict(project_slug)?
            .is_some_and(|v| v.verdict.status == CriticStatus::Ship))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_core::{ClientRequestId, ProjectKind};

    #[test]
    fn conversation_and_messages_roundtrip_and_restore() {
        let mut ledger = Ledger::open_in_memory().expect("mem ledger");
        let conv = ledger
            .create_conversation(NewConversationParams {
                title: "Launch Reel Polish".to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![AgentId::new("nova"), AgentId::new("forge")],
                engine: EngineKind::Agy,
                model: Some("gemini-4-neon-high".to_owned()),
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .expect("create conv");

        let msg = ledger
            .append_message_with_context(
                NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::User,
                    agent_id: None,
                    body: "Polish my talking head and add FFrames lower thirds.".to_owned(),
                    thinking: Vec::new(),
                    tool_steps: Vec::new(),
                    changed_files: Vec::new(),
                    artifact_cards: Vec::new(),
                    input_tokens: 120,
                    output_tokens: 0,
                    duration_ms: 0,
                    session_id: None,
                    status: MessageStatus::Completed,
                    attachments: vec!["raw/take01.mp4".to_owned()],
                },
                Some(&42),
            )
            .expect("append user msg");

        ledger
            .update_conversation_flags(&conv.id, Some("Launch Reel v6"), Some(true), Some(true), None)
            .expect("update flags");

        let listed = ledger.list_conversations().expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Launch Reel v6");
        assert!(listed[0].pinned);
        assert!(listed[0].unread);

        let msgs = ledger.list_messages(&conv.id).expect("msgs");
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].id, msg.id);
        assert_eq!(msgs[0].status, MessageStatus::Completed);
        assert_eq!(msgs[0].attachments, vec!["raw/take01.mp4".to_owned()]);

        ledger
            .upsert_conversation_session(&conv.id, &conv.lead_agent_id, conv.engine, "saved")
            .unwrap();
        ledger.restore_conversation(&listed[0], &msgs).unwrap();
        assert_eq!(
            ledger
                .get_conversation_session(&conv.id, &conv.lead_agent_id, conv.engine)
                .unwrap()
                .as_deref(),
            Some("saved")
        );
        assert_eq!(ledger.message_context::<i32>(&msg.id).unwrap(), Some(42));
        let rows = |ledger: &Ledger| {
            [
                "conversations",
                "messages",
                "message_contexts",
                "conversation_sessions",
            ]
            .map(|table| {
                ledger
                    .conn
                    .query_row(&format!("SELECT * FROM {table}"), [], |row| {
                        (0..row.as_ref().column_count())
                            .map(|i| row.get::<_, rusqlite::types::Value>(i))
                            .collect::<rusqlite::Result<Vec<_>>>()
                    })
                    .optional()
                    .unwrap()
            })
        };
        let snapshot = ledger.snapshot_conversation(&conv.id).unwrap();
        let before = rows(&ledger);
        assert!(before.iter().all(Option::is_some));
        ledger.delete_conversation(&conv.id).expect("delete");
        assert!(rows(&ledger).iter().all(Option::is_none));
        assert!(ledger.list_conversations().expect("empty").is_empty());

        ledger
            .restore_conversation(&listed[0], &msgs)
            .expect("restore");
        assert_eq!(ledger.list_conversations().expect("restored").len(), 1);
        let restored_msgs = ledger.list_messages(&conv.id).expect("restored msgs");
        assert_eq!(restored_msgs.len(), 1);
        assert_eq!(restored_msgs[0].status, MessageStatus::Completed);
        assert_eq!(
            restored_msgs[0].attachments,
            vec!["raw/take01.mp4".to_owned()]
        );

        ledger.delete_conversation(&conv.id).unwrap();
        let mut duplicate = snapshot.clone();
        duplicate.sessions.extend_from_within(..);
        assert!(ledger.restore_conversation_snapshot(&duplicate).is_err());
        assert!(rows(&ledger).iter().all(Option::is_none));
        ledger.restore_conversation_snapshot(&snapshot).unwrap();
        assert_eq!(rows(&ledger), before);
    }

    #[test]
    fn restore_rolls_back_on_message_error() {
        let mut ledger = Ledger::open_in_memory().unwrap();
        let conv = ledger
            .create_conversation(NewConversationParams {
                title: "Before".into(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![],
                engine: EngineKind::Agy,
                model: None,
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .unwrap();
        let mut changed = conv.clone();
        changed.title = "After".into();
        ledger.conn.execute_batch("CREATE TEMP TRIGGER abort_restore BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT,'failed'); END;").unwrap();
        let msg = MessageRecord {
            id: MessageId::generate(),
            conversation_id: conv.id.clone(),
            role: MessageRole::User,
            agent_id: None,
            body: "text".into(),
            thinking: vec![],
            tool_steps: vec![],
            changed_files: vec![],
            artifact_cards: vec![],
            input_tokens: 0,
            output_tokens: 0,
            duration_ms: 0,
            session_id: None,
            status: MessageStatus::Completed,
            attachments: vec![],
            created_at: conv.created_at.clone(),
        };
        assert!(ledger.restore_conversation(&changed, &[msg]).is_err());
        assert_eq!(ledger.list_conversations().unwrap()[0].title, conv.title);
    }
    #[test]
    fn conversation_sessions_upsert_get_clear_and_isolation() {
        let mut ledger = Ledger::open_in_memory().expect("mem ledger");
        let conv_a = ledger
            .create_conversation(NewConversationParams {
                title: "Conv A".to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![AgentId::new("nova"), AgentId::new("forge")],
                engine: EngineKind::Agy,
                model: None,
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .expect("conv a");
        let conv_b = ledger
            .create_conversation(NewConversationParams {
                title: "Conv B".to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![AgentId::new("nova")],
                engine: EngineKind::Claude,
                model: None,
                reasoning_effort: ReasoningEffort::Medium,
                execution_mode: ExecutionMode::ReadOnly,
                parent_conversation_id: None,
            })
            .expect("conv b");

        let nova = AgentId::new("nova");
        let forge = AgentId::new("forge");

        assert_eq!(
            ledger
                .get_conversation_session(&conv_a.id, &nova, EngineKind::Agy)
                .expect("missing session"),
            None
        );

        ledger
            .upsert_conversation_session(&conv_a.id, &nova, EngineKind::Agy, "sess-agy-1")
            .expect("upsert a nova agy");
        ledger
            .upsert_conversation_session(&conv_a.id, &nova, EngineKind::Claude, "sess-claude-1")
            .expect("upsert a nova claude");
        ledger
            .upsert_conversation_session(&conv_a.id, &forge, EngineKind::Agy, "sess-forge-agy-1")
            .expect("upsert a forge agy");
        ledger
            .upsert_conversation_session(&conv_b.id, &nova, EngineKind::Agy, "sess-b-agy-1")
            .expect("upsert b nova agy");

        // Update existing session in place.
        ledger
            .upsert_conversation_session(&conv_a.id, &nova, EngineKind::Agy, "sess-agy-2")
            .expect("update a nova agy");

        assert_eq!(
            ledger
                .get_conversation_session(&conv_a.id, &nova, EngineKind::Agy)
                .expect("get updated"),
            Some("sess-agy-2".to_owned())
        );
        assert_eq!(
            ledger
                .get_conversation_session(&conv_a.id, &nova, EngineKind::Claude)
                .expect("get claude"),
            Some("sess-claude-1".to_owned())
        );
        assert_eq!(
            ledger
                .get_conversation_session(&conv_a.id, &forge, EngineKind::Agy)
                .expect("get forge"),
            Some("sess-forge-agy-1".to_owned())
        );
        assert_eq!(
            ledger
                .get_conversation_session(&conv_b.id, &nova, EngineKind::Agy)
                .expect("get conv b"),
            Some("sess-b-agy-1".to_owned())
        );

        // Clear only Agy sessions for conv_a.
        let cleared_agy = ledger
            .clear_conversation_sessions(&conv_a.id, Some(EngineKind::Agy))
            .expect("clear agy");
        assert_eq!(cleared_agy, 2);
        assert_eq!(
            ledger
                .get_conversation_session(&conv_a.id, &nova, EngineKind::Agy)
                .expect("cleared nova agy"),
            None
        );
        assert_eq!(
            ledger
                .get_conversation_session(&conv_a.id, &forge, EngineKind::Agy)
                .expect("cleared forge agy"),
            None
        );
        // Claude session in conv_a and Agy session in conv_b remain intact.
        assert_eq!(
            ledger
                .get_conversation_session(&conv_a.id, &nova, EngineKind::Claude)
                .expect("still claude"),
            Some("sess-claude-1".to_owned())
        );
        assert_eq!(
            ledger
                .get_conversation_session(&conv_b.id, &nova, EngineKind::Agy)
                .expect("still conv b"),
            Some("sess-b-agy-1".to_owned())
        );

        // Clear all sessions for conv_a.
        let cleared_all = ledger
            .clear_conversation_sessions(&conv_a.id, None)
            .expect("clear all a");
        assert_eq!(cleared_all, 1);
        assert_eq!(
            ledger
                .get_conversation_session(&conv_a.id, &nova, EngineKind::Claude)
                .expect("cleared claude"),
            None
        );
        assert_eq!(
            ledger
                .get_conversation_session(&conv_b.id, &nova, EngineKind::Agy)
                .expect("conv b unaffected"),
            Some("sess-b-agy-1".to_owned())
        );
    }

    #[test]
    fn update_conversation_runtime_persists_fields() {
        let mut ledger = Ledger::open_in_memory().expect("mem ledger");
        let conv = ledger
            .create_conversation(NewConversationParams {
                title: "Runtime Switch".to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![AgentId::new("nova")],
                engine: EngineKind::Agy,
                model: Some("gemini-3".to_owned()),
                reasoning_effort: ReasoningEffort::Low,
                execution_mode: ExecutionMode::ReadOnly,
                parent_conversation_id: None,
            })
            .expect("create conv");

        ledger
            .update_conversation_runtime(
                &conv.id,
                EngineKind::Codex,
                Some("gpt-5.4"),
                ReasoningEffort::XHigh,
                ExecutionMode::FullAccess,
            )
            .expect("update runtime");

        let listed = ledger.list_conversations().expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].engine, EngineKind::Codex);
        assert_eq!(listed[0].model.as_deref(), Some("gpt-5.4"));
        assert_eq!(listed[0].reasoning_effort, ReasoningEffort::XHigh);
        assert_eq!(listed[0].execution_mode, ExecutionMode::FullAccess);

        ledger
            .update_conversation_runtime(
                &conv.id,
                EngineKind::Claude,
                None,
                ReasoningEffort::Medium,
                ExecutionMode::Edit,
            )
            .expect("update runtime none model");

        let listed_again = ledger.list_conversations().expect("list again");
        assert_eq!(listed_again[0].engine, EngineKind::Claude);
        assert_eq!(listed_again[0].model, None);
        assert_eq!(listed_again[0].reasoning_effort, ReasoningEffort::Medium);
        assert_eq!(listed_again[0].execution_mode, ExecutionMode::Edit);
    }

    #[test]
    fn upsert_streaming_message_lifecycle_preserves_created_at_and_attachments() {
        let mut ledger = Ledger::open_in_memory().expect("mem ledger");
        let conv = ledger
            .create_conversation(NewConversationParams {
                title: "Stream Lifecycle".to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![AgentId::new("nova")],
                engine: EngineKind::Agy,
                model: None,
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .expect("create conv");

        let msg_id = MessageId::generate();
        let streaming = ledger
            .upsert_streaming_message(
                &msg_id,
                NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::Assistant,
                    agent_id: Some(AgentId::new("nova")),
                    body: "Working on cut...".to_owned(),
                    thinking: vec!["Checking timeline".to_owned()],
                    tool_steps: Vec::new(),
                    changed_files: Vec::new(),
                    artifact_cards: Vec::new(),
                    input_tokens: 100,
                    output_tokens: 12,
                    duration_ms: 400,
                    session_id: Some("sess-1".to_owned()),
                    status: MessageStatus::Streaming,
                    attachments: vec!["clips/a.mp4".to_owned()],
                },
            )
            .expect("insert streaming");
        assert_eq!(streaming.status, MessageStatus::Streaming);
        assert_eq!(streaming.attachments, vec!["clips/a.mp4".to_owned()]);
        let initial_created_at = streaming.created_at.clone();

        let interrupted = ledger
            .upsert_streaming_message(
                &msg_id,
                NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::Assistant,
                    agent_id: Some(AgentId::new("nova")),
                    body: "Working on cut... [stopped]".to_owned(),
                    thinking: vec!["Checking timeline".to_owned()],
                    tool_steps: Vec::new(),
                    changed_files: vec!["edl.json".to_owned()],
                    artifact_cards: Vec::new(),
                    input_tokens: 100,
                    output_tokens: 25,
                    duration_ms: 900,
                    session_id: Some("sess-1".to_owned()),
                    status: MessageStatus::Interrupted,
                    attachments: vec!["clips/a.mp4".to_owned(), "clips/b.mp4".to_owned()],
                },
            )
            .expect("update interrupted");
        assert_eq!(interrupted.status, MessageStatus::Interrupted);
        assert_eq!(interrupted.created_at, initial_created_at);

        let completed = ledger
            .upsert_streaming_message(
                &msg_id,
                NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::Assistant,
                    agent_id: Some(AgentId::new("nova")),
                    body: "Cut finished cleanly.".to_owned(),
                    thinking: vec!["Checking timeline".to_owned(), "Rendered final".to_owned()],
                    tool_steps: Vec::new(),
                    changed_files: vec!["edl.json".to_owned(), "out.mp4".to_owned()],
                    artifact_cards: Vec::new(),
                    input_tokens: 100,
                    output_tokens: 64,
                    duration_ms: 1850,
                    session_id: Some("sess-2".to_owned()),
                    status: MessageStatus::Completed,
                    attachments: vec!["clips/a.mp4".to_owned(), "clips/b.mp4".to_owned()],
                },
            )
            .expect("update completed");
        assert_eq!(completed.status, MessageStatus::Completed);
        assert_eq!(completed.created_at, initial_created_at);

        let msgs = ledger.list_messages(&conv.id).expect("list");
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].id, msg_id);
        assert_eq!(msgs[0].body, "Cut finished cleanly.");
        assert_eq!(msgs[0].status, MessageStatus::Completed);
        assert_eq!(msgs[0].created_at, initial_created_at);
        assert_eq!(msgs[0].output_tokens, 64);
        assert_eq!(msgs[0].session_id.as_deref(), Some("sess-2"));
        assert_eq!(
            msgs[0].attachments,
            vec!["clips/a.mp4".to_owned(), "clips/b.mp4".to_owned()]
        );
    }

    #[test]
    fn truncate_messages_from_deletes_target_and_subsequent_turns() {
        let mut ledger = Ledger::open_in_memory().expect("mem ledger");
        let conv = ledger
            .create_conversation(NewConversationParams {
                title: "Truncate Test".to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![AgentId::new("nova")],
                engine: EngineKind::Agy,
                model: None,
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .expect("create conv");

        let mk = |role: MessageRole, body: &str| NewMessageParams {
            conversation_id: conv.id.clone(),
            role,
            agent_id: (role == MessageRole::Assistant).then(|| AgentId::new("nova")),
            body: body.to_owned(),
            thinking: Vec::new(),
            tool_steps: Vec::new(),
            changed_files: Vec::new(),
            artifact_cards: Vec::new(),
            input_tokens: 10,
            output_tokens: 10,
            duration_ms: 50,
            session_id: None,
            status: MessageStatus::Completed,
            attachments: Vec::new(),
        };

        let m1 = ledger
            .append_message(mk(MessageRole::User, "Turn 1 user"))
            .expect("m1");
        let m2 = ledger
            .append_message(mk(MessageRole::Assistant, "Turn 1 assistant"))
            .expect("m2");
        let m3 = ledger
            .append_message(mk(MessageRole::User, "Turn 2 user"))
            .expect("m3");
        let _m4 = ledger
            .append_message(mk(MessageRole::Assistant, "Turn 2 assistant"))
            .expect("m4");

        // Missing message id returns 0 deleted.
        let missing = MessageId::generate();
        assert_eq!(
            ledger
                .truncate_messages_from(&conv.id, &missing)
                .expect("truncate missing"),
            0
        );

        let deleted = ledger
            .truncate_messages_from(&conv.id, &m3.id)
            .expect("truncate from m3");
        assert_eq!(deleted, 2);

        let remaining = ledger.list_messages(&conv.id).expect("remaining");
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].id, m1.id);
        assert_eq!(remaining[1].id, m2.id);
    }

    #[test]
    fn fork_conversation_up_to_copies_prefix_without_sessions() {
        let mut ledger = Ledger::open_in_memory().expect("mem ledger");
        let source = ledger
            .create_conversation(NewConversationParams {
                title: "Original Thread".to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![AgentId::new("nova"), AgentId::new("forge")],
                engine: EngineKind::Claude,
                model: Some("claude-opus-4-6".to_owned()),
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .expect("source conv");

        let nova = AgentId::new("nova");
        ledger
            .upsert_conversation_session(&source.id, &nova, EngineKind::Claude, "sess-parent-99")
            .expect("parent session");

        let mk = |role: MessageRole, body: &str, sess: Option<&str>| NewMessageParams {
            conversation_id: source.id.clone(),
            role,
            agent_id: (role == MessageRole::Assistant).then(|| nova.clone()),
            body: body.to_owned(),
            thinking: Vec::new(),
            tool_steps: Vec::new(),
            changed_files: Vec::new(),
            artifact_cards: Vec::new(),
            input_tokens: 15,
            output_tokens: 20,
            duration_ms: 120,
            session_id: sess.map(str::to_owned),
            status: MessageStatus::Completed,
            attachments: vec!["ref.png".to_owned()],
        };

        let m1 = ledger
            .append_message(mk(MessageRole::User, "First prompt", None))
            .expect("m1");
        let m2 = ledger
            .append_message(mk(
                MessageRole::Assistant,
                "First answer",
                Some("sess-parent-99"),
            ))
            .expect("m2");
        let _m3 = ledger
            .append_message(mk(MessageRole::User, "Later branch", None))
            .expect("m3");

        let forked = ledger
            .fork_conversation_up_to(&source.id, &m2.id, Some("Alternate Cut".to_owned()))
            .expect("fork");

        assert_ne!(forked.id, source.id);
        assert_eq!(forked.title, "Alternate Cut");
        assert_eq!(forked.parent_conversation_id, Some(source.id.clone()));
        assert_eq!(forked.engine, EngineKind::Claude);
        assert_eq!(forked.model.as_deref(), Some("claude-opus-4-6"));

        let forked_msgs = ledger.list_messages(&forked.id).expect("forked msgs");
        assert_eq!(forked_msgs.len(), 2);
        assert_ne!(forked_msgs[0].id, m1.id);
        assert_ne!(forked_msgs[1].id, m2.id);
        assert_eq!(forked_msgs[0].body, "First prompt");
        assert_eq!(forked_msgs[1].body, "First answer");
        assert_eq!(forked_msgs[0].session_id, None);
        assert_eq!(forked_msgs[1].session_id, None);
        assert_eq!(forked_msgs[0].attachments, vec!["ref.png".to_owned()]);
        assert_eq!(forked_msgs[1].status, MessageStatus::Completed);

        // Fork does not inherit conversation_sessions.
        assert_eq!(
            ledger
                .get_conversation_session(&forked.id, &nova, EngineKind::Claude)
                .expect("fork session empty"),
            None
        );
        // Source still has its session and all 3 messages.
        assert_eq!(
            ledger
                .get_conversation_session(&source.id, &nova, EngineKind::Claude)
                .expect("source session intact"),
            Some("sess-parent-99".to_owned())
        );
        assert_eq!(ledger.list_messages(&source.id).expect("source msgs").len(), 3);

        // Missing source conversation returns error.
        let bogus_conv = ConversationId::generate();
        assert!(
            ledger
                .fork_conversation_up_to(&bogus_conv, &m2.id, None)
                .is_err()
        );
    }

    #[test]
    fn idempotent_migration_upgrades_pre_wave_05_messages_table() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("legacy-ledger.sqlite3");

        let conv_id = ConversationId::generate();
        let msg_id = MessageId::generate();

        // Create a pre-Wave-0.5 database without status / attachments_json columns
        // and without conversation_sessions table.
        {
            let conn = rusqlite::Connection::open(&db_path).expect("raw open");
            conn.execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE conversations (
                     id TEXT PRIMARY KEY,
                     title TEXT NOT NULL,
                     project_slug TEXT,
                     lead_agent_id TEXT NOT NULL,
                     participants_json TEXT NOT NULL DEFAULT '[]',
                     engine TEXT NOT NULL DEFAULT 'agy',
                     model TEXT,
                     reasoning_effort TEXT NOT NULL DEFAULT 'high',
                     execution_mode TEXT NOT NULL DEFAULT 'auto',
                     pinned INTEGER NOT NULL DEFAULT 0,
                     unread INTEGER NOT NULL DEFAULT 0,
                     archived INTEGER NOT NULL DEFAULT 0,
                     parent_conversation_id TEXT,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL
                 );
                 CREATE TABLE messages (
                     id TEXT PRIMARY KEY,
                     conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                     role TEXT NOT NULL CHECK(role IN ('user', 'assistant', 'system')),
                     agent_id TEXT,
                     body TEXT NOT NULL,
                     thinking_json TEXT NOT NULL DEFAULT '[]',
                     tool_steps_json TEXT NOT NULL DEFAULT '[]',
                     changed_files_json TEXT NOT NULL DEFAULT '[]',
                     artifact_cards_json TEXT NOT NULL DEFAULT '[]',
                     input_tokens INTEGER NOT NULL DEFAULT 0,
                     output_tokens INTEGER NOT NULL DEFAULT 0,
                     duration_ms INTEGER NOT NULL DEFAULT 0,
                     session_id TEXT,
                     created_at TEXT NOT NULL
                 );",
            )
            .expect("create legacy schema");
            conn.execute(
                "INSERT INTO conversations (
                    id, title, lead_agent_id, created_at, updated_at
                 ) VALUES (?1, 'Legacy Thread', 'nova', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                params![conv_id.as_str()],
            )
            .expect("insert legacy conv");
            conn.execute(
                "INSERT INTO messages (
                    id, conversation_id, role, agent_id, body, created_at
                 ) VALUES (?1, ?2, 'assistant', 'nova', 'Legacy reply', '2026-12-01T00:00:01Z')",
                params![msg_id.as_str(), conv_id.as_str()],
            )
            .expect("insert legacy msg");
        }

        {
            let ledger = Ledger::open_read_only(&db_path).expect("read only legacy");
            let msgs = ledger.list_messages(&conv_id).expect("legacy history");
            assert_eq!(msgs[0].body, "Legacy reply");
            assert_eq!(msgs[0].status, MessageStatus::Completed);
            assert_eq!(msgs[0].attachments, Vec::<String>::new());
        }

        // First writable open upgrades schema cleanly without data loss.
        {
            let mut ledger = Ledger::open(&db_path).expect("upgrade open");
            let msgs = ledger.list_messages(&conv_id).expect("read legacy msgs");
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0].id, msg_id);
            assert_eq!(msgs[0].body, "Legacy reply");
            assert_eq!(msgs[0].status, MessageStatus::Completed);
            assert_eq!(msgs[0].attachments, Vec::<String>::new());

            ledger
                .upsert_conversation_session(
                    &conv_id,
                    &AgentId::new("nova"),
                    EngineKind::Agy,
                    "sess-upgraded",
                )
                .expect("use new conversation_sessions table");
        }

        // Second open is strictly idempotent.
        {
            let ledger = Ledger::open(&db_path).expect("second open idempotent");
            let msgs = ledger.list_messages(&conv_id).expect("read again");
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0].status, MessageStatus::Completed);
            assert_eq!(msgs[0].attachments, Vec::<String>::new());
            assert_eq!(
                ledger
                    .get_conversation_session(&conv_id, &AgentId::new("nova"), EngineKind::Agy)
                    .expect("session persisted"),
                Some("sess-upgraded".to_owned())
            );
        }
    }

    #[test]
    fn render_job_and_critic_verdict_persist() {
        let mut ledger = Ledger::open_in_memory().expect("mem ledger");
        let slug = ProjectSlug::parse("demo-v6").expect("slug");
        ledger
            .create_project(
                &slug,
                "Demo v6",
                ProjectKind::Hybrid,
                "Projects/Active/demo-v6",
                &ClientRequestId::generate(),
            )
            .expect("project");

        let job = ledger
            .record_render_job(
                &slug,
                VideoEngineKind::FFrames,
                "done",
                None,
                None,
                Some("deliverables/checks/contact-sheet.png"),
            )
            .expect("render job");
        assert_eq!(ledger.list_render_jobs(&slug).expect("jobs").len(), 1);
        assert_eq!(job.engine_kind, VideoEngineKind::FFrames);

        assert!(!ledger.has_shipping_critic_verdict(&slug).expect("no verdict"));
        ledger
            .record_critic_verdict(
                &slug,
                None,
                &CriticVerdict {
                    reviewer_role: "Lens (Visual Design Critic)".to_owned(),
                    status: CriticStatus::Ship,
                    slop_flags: Vec::new(),
                    findings: vec!["Clean contrast, zero caption overlap.".to_owned()],
                    contact_sheet_path: Some("deliverables/checks/contact-sheet.png".to_owned()),
                    evaluated_at: Timestamp::now().to_string(),
                },
            )
            .expect("verdict");
        assert!(ledger.has_shipping_critic_verdict(&slug).expect("ship verdict"));
    }

    #[test]
    fn mark_orphaned_streaming_interrupted_only_flips_streaming_rows() {
        let mut ledger = Ledger::open_in_memory().expect("mem ledger");
        let conv = ledger
            .create_conversation(NewConversationParams {
                title: "Crash Recovery".to_owned(),
                project_slug: None,
                lead_agent_id: AgentId::new("nova"),
                participants: vec![AgentId::new("nova")],
                engine: EngineKind::Agy,
                model: None,
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .expect("create conv");

        let mk = |body: &str, status: MessageStatus| NewMessageParams {
            conversation_id: conv.id.clone(),
            role: MessageRole::Assistant,
            agent_id: Some(AgentId::new("nova")),
            body: body.to_owned(),
            thinking: Vec::new(),
            tool_steps: Vec::new(),
            changed_files: Vec::new(),
            artifact_cards: Vec::new(),
            input_tokens: 10,
            output_tokens: 10,
            duration_ms: 50,
            session_id: None,
            status,
            attachments: Vec::new(),
        };

        let completed_msg = ledger
            .append_message(mk("Completed turn", MessageStatus::Completed))
            .expect("completed");
        let failed_msg = ledger
            .append_message(mk("Failed turn", MessageStatus::Failed))
            .expect("failed");
        let streaming_msg = ledger
            .append_message(mk("Orphaned partial turn", MessageStatus::Streaming))
            .expect("streaming");

        // Forking while a message is Streaming normalizes it to Interrupted in the fork.
        let forked = ledger
            .fork_conversation_up_to(&conv.id, &streaming_msg.id, Some("Mid-stream Fork".to_owned()))
            .expect("fork mid-stream");
        let forked_msgs = ledger.list_messages(&forked.id).expect("forked msgs");
        assert_eq!(forked_msgs.len(), 3);
        assert_eq!(forked_msgs[2].status, MessageStatus::Interrupted);

        // Startup recovery flips only the Streaming row in the original conversation.
        let flipped = ledger
            .mark_orphaned_streaming_interrupted()
            .expect("mark orphaned");
        assert_eq!(flipped, 1);

        let msgs = ledger.list_messages(&conv.id).expect("list msgs");
        assert_eq!(
            msgs.iter().find(|m| m.id == completed_msg.id).map(|m| m.status),
            Some(MessageStatus::Completed)
        );
        assert_eq!(
            msgs.iter().find(|m| m.id == failed_msg.id).map(|m| m.status),
            Some(MessageStatus::Failed)
        );
        assert_eq!(
            msgs.iter().find(|m| m.id == streaming_msg.id).map(|m| m.status),
            Some(MessageStatus::Interrupted)
        );

        // Second call is a no-op.
        assert_eq!(
            ledger
                .mark_orphaned_streaming_interrupted()
                .expect("idempotent"),
            0
        );
    }
}
