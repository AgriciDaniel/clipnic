CREATE TABLE IF NOT EXISTS projects (
    slug TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('code-film', 'recorded', 'hybrid')),
    vault_path TEXT NOT NULL,
    stage TEXT NOT NULL CHECK(stage IN (
        'draft', 'technical-check', 'editorial-review',
        'human-accepted', 'submitted', 'live'
    )),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ledger_events (
    ledger_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    schema_version INTEGER NOT NULL DEFAULT 1,
    client_request_id TEXT UNIQUE NOT NULL,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    event_type TEXT NOT NULL,
    actor_role TEXT NOT NULL,
    artifact_sha256 TEXT,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS artifacts (
    sha256 TEXT NOT NULL,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    rel_path TEXT NOT NULL,
    artifact_type TEXT NOT NULL,
    decoded_ok INTEGER NOT NULL DEFAULT 0,
    ffprobe_json TEXT NOT NULL,
    produced_by_role TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY(project_slug, sha256)
);

CREATE TABLE IF NOT EXISTS approvals (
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
);

CREATE TABLE IF NOT EXISTS reviews (
    review_id TEXT PRIMARY KEY,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    artifact_sha256 TEXT NOT NULL,
    reviewer_role TEXT NOT NULL,
    verdict TEXT NOT NULL CHECK(verdict IN ('pass', 'fail', 'dissent')),
    criteria_json TEXT NOT NULL,
    notes TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY(project_slug, artifact_sha256) REFERENCES artifacts(project_slug, sha256)
);

CREATE TABLE IF NOT EXISTS scene_cards (
    scene_id TEXT NOT NULL,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    criteria_json TEXT NOT NULL,
    start_ms INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    status TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY(project_slug, scene_id)
);

CREATE TABLE IF NOT EXISTS frame_annotations (
    annotation_id TEXT PRIMARY KEY,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    artifact_sha256 TEXT,
    frame_ms INTEGER NOT NULL,
    x_norm REAL NOT NULL,
    y_norm REAL NOT NULL,
    note TEXT NOT NULL,
    status TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS scorecards (
    scorecard_id TEXT PRIMARY KEY,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    artifact_sha256 TEXT,
    total_score INTEGER NOT NULL,
    grade TEXT NOT NULL,
    ready_for_human_accept INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    evaluated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_questions (
    question_id TEXT PRIMARY KEY,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    question TEXT NOT NULL,
    options_json TEXT NOT NULL,
    answer TEXT,
    status TEXT NOT NULL CHECK(status IN ('open', 'answered')),
    created_at TEXT NOT NULL,
    answered_at TEXT
);

CREATE TABLE IF NOT EXISTS conversations (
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

CREATE TABLE IF NOT EXISTS messages (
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
    status TEXT NOT NULL DEFAULT 'completed',
    attachments_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS message_contexts (
    message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    context_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS conversation_sessions (
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    agent_id TEXT NOT NULL,
    engine TEXT NOT NULL,
    session_id TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (conversation_id, agent_id, engine)
);

CREATE TABLE IF NOT EXISTS render_jobs (
    id TEXT PRIMARY KEY,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    engine_kind TEXT NOT NULL,
    status TEXT NOT NULL,
    spec_sha256 TEXT,
    output_artifact_sha256 TEXT,
    contact_sheet_path TEXT,
    critic_verdict_json TEXT,
    created_at TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE IF NOT EXISTS critic_verdicts (
    verdict_id TEXT PRIMARY KEY,
    project_slug TEXT NOT NULL REFERENCES projects(slug),
    artifact_sha256 TEXT,
    reviewer_role TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('ship', 'revise', 'reject')),
    payload_json TEXT NOT NULL,
    evaluated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_events_project ON ledger_events(project_slug, ledger_seq);
CREATE INDEX IF NOT EXISTS idx_artifacts_project ON artifacts(project_slug, created_at);
CREATE INDEX IF NOT EXISTS idx_approvals_project ON approvals(project_slug, human_decision);
CREATE INDEX IF NOT EXISTS idx_reviews_artifact ON reviews(project_slug, artifact_sha256);
CREATE INDEX IF NOT EXISTS idx_scorecards_project ON scorecards(project_slug, evaluated_at);
CREATE INDEX IF NOT EXISTS idx_questions_project ON agent_questions(project_slug, status);
CREATE INDEX IF NOT EXISTS idx_conversations_updated ON conversations(archived, pinned, updated_at);
CREATE INDEX IF NOT EXISTS idx_messages_conv ON messages(conversation_id, created_at);
CREATE INDEX IF NOT EXISTS idx_conv_sessions_conv ON conversation_sessions(conversation_id);
CREATE INDEX IF NOT EXISTS idx_render_jobs_project ON render_jobs(project_slug, created_at);
CREATE INDEX IF NOT EXISTS idx_critic_verdicts_project ON critic_verdicts(project_slug, evaluated_at);

CREATE TABLE IF NOT EXISTS project_sidebar (
    slug TEXT PRIMARY KEY REFERENCES projects(slug) ON DELETE CASCADE,
    pin INTEGER,
    archived INTEGER NOT NULL DEFAULT 0,
    trashed INTEGER
);
CREATE TABLE IF NOT EXISTS sidebar_preferences (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    collapsed INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_chat_project ON conversations(project_slug);
