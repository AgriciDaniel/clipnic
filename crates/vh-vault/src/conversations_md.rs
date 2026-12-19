use crate::VaultError;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader, Read as _};
use std::path::{Path, PathBuf};
use vh_core::{ConfinedPath, CoreError};

const MAX_SLUG_LEN: usize = 48;
const MAX_FRONTMATTER_SCAN_LINES: usize = 64;
const MAX_FRONTMATTER_BYTES: u64 = 16 * 1024;

/// A single turn in a conversation Markdown mirror.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationMarkdownTurn {
    pub role: String,
    pub agent_id: Option<String>,
    pub body: String,
    pub attachments: Vec<String>,
    pub thinking: Vec<String>,
    pub tool_steps: Vec<String>,
    pub tokens: u64,
    pub duration_ms: u64,
    pub status: String,
    pub created_at: String,
}

/// Complete snapshot of a conversation ready to render and persist as Markdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationMarkdownSnapshot {
    pub id: String,
    pub title: String,
    pub project_slug: Option<String>,
    pub lead_agent: String,
    pub engine: String,
    pub model: Option<String>,
    pub session_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub status: String,
    pub messages: Vec<ConversationMarkdownTurn>,
}

/// Replaces any `U+2014` (em dash) and `U+2013` (en dash) with plain ASCII `-`.
pub fn sanitize_no_dashes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, '\u{2013}' | '\u{2014}') {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Derives a deterministic lowercase ASCII alphanumeric short ID from `id`.
///
/// Strips non-alphanumeric characters, takes the trailing 8 characters when the
/// cleaned length exceeds 8 (matching ULID suffixes), keeps the full cleaned ID
/// for lengths `1..=8`, or returns `"00000000"` when empty.
pub fn conversation_short_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if cleaned.is_empty() {
        return "00000000".to_owned();
    }
    if cleaned.len() > 8 {
        cleaned[cleaned.len() - 8..].to_owned()
    } else {
        cleaned
    }
}

/// Derives a deterministic kebab-case ASCII slug from `title`.
///
/// Joins lowercase ASCII alphanumeric runs with `-`, caps length at 48 bytes
/// without leaving a trailing `-`, and falls back to `"untitled"` when blank.
pub fn conversation_slug(title: &str) -> String {
    let mut slug = String::new();
    let mut pending_hyphen = false;

    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_hyphen {
                if slug.len() + 2 > MAX_SLUG_LEN {
                    break;
                }
                slug.push('-');
                pending_hyphen = false;
            } else if slug.len() >= MAX_SLUG_LEN {
                break;
            }
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.is_empty() {
            pending_hyphen = true;
        }
    }

    if slug.is_empty() {
        "untitled".to_owned()
    } else {
        slug
    }
}

/// Extracts a validated `YYYY-MM-DD` date prefix from an ISO-8601 `created_at`
/// string, falling back to `"1970-01-01"` when malformed.
pub fn conversation_date_prefix(created_at: &str) -> String {
    let trimmed = created_at.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 10 {
        return "1970-01-01".to_owned();
    }
    let valid_shape = bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5].is_ascii_digit()
        && bytes[6].is_ascii_digit()
        && bytes[7] == b'-'
        && bytes[8].is_ascii_digit()
        && bytes[9].is_ascii_digit()
        && bytes.get(10).is_none_or(|b| !b.is_ascii_digit());
    if !valid_shape {
        return "1970-01-01".to_owned();
    }

    let year = u16::from(bytes[0] - b'0') * 1000
        + u16::from(bytes[1] - b'0') * 100
        + u16::from(bytes[2] - b'0') * 10
        + u16::from(bytes[3] - b'0');
    let month = (bytes[5] - b'0') * 10 + (bytes[6] - b'0');
    let day = (bytes[8] - b'0') * 10 + (bytes[9] - b'0');
    if let Some(max_day) = days_in_month(year, month)
        && (1..=max_day).contains(&day)
    {
        trimmed[..10].to_owned()
    } else {
        "1970-01-01".to_owned()
    }
}

fn days_in_month(year: u16, month: u8) -> Option<u8> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => {
            let is_leap =
                (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
            Some(if is_leap { 29 } else { 28 })
        }
        _ => None,
    }
}

/// Computes the canonical Markdown mirror path for a conversation snapshot:
/// `<vault_root>/Conversations/<YYYY-MM-DD>-<slug>-<short_id>.md`.
pub fn conversation_markdown_path(
    vault_root: &Path,
    snapshot: &ConversationMarkdownSnapshot,
) -> PathBuf {
    let date = conversation_date_prefix(&snapshot.created_at);
    let slug = conversation_slug(&snapshot.title);
    let short_id = conversation_short_id(&snapshot.id);
    vault_root
        .join("Conversations")
        .join(format!("{date}-{slug}-{short_id}.md"))
}

/// Renders a conversation snapshot as Obsidian, Brainstein, and `iwe-org/iwe`
/// compatible Markdown with YAML frontmatter and zero `U+2013`/`U+2014` dashes.
pub fn render_conversation_markdown(snapshot: &ConversationMarkdownSnapshot) -> String {
    let mut out = String::new();

    out.push_str("---\n");
    out.push_str("type: \"conversation\"\n");
    let _ = writeln!(out, "id: {}", yaml_quote(&snapshot.id));
    let _ = writeln!(out, "title: {}", yaml_quote(&snapshot.title));
    if let Some(project_slug) = snapshot.project_slug.as_deref()
        && !project_slug.trim().is_empty()
    {
        let _ = writeln!(out, "project_slug: {}", yaml_quote(project_slug));
    }
    let _ = writeln!(out, "lead_agent: {}", yaml_quote(&snapshot.lead_agent));
    let _ = writeln!(out, "engine: {}", yaml_quote(&snapshot.engine));
    if let Some(model) = snapshot.model.as_deref()
        && !model.trim().is_empty()
    {
        let _ = writeln!(out, "model: {}", yaml_quote(model));
    }
    if let Some(session_id) = snapshot.session_id.as_deref()
        && !session_id.trim().is_empty()
    {
        let _ = writeln!(out, "session_id: {}", yaml_quote(session_id));
    }
    let _ = writeln!(out, "status: {}", yaml_quote(&snapshot.status));
    let _ = writeln!(out, "created_at: {}", yaml_quote(&snapshot.created_at));
    let _ = writeln!(out, "updated_at: {}", yaml_quote(&snapshot.updated_at));
    let _ = writeln!(out, "turn_count: {}", snapshot.messages.len());
    out.push_str("tags: [\"conversation\", \"studio-chat\"]\n");
    out.push_str("---\n\n");

    let heading_title = sanitize_inline(&snapshot.title);
    let display_title = if heading_title.is_empty() {
        "Untitled Conversation"
    } else {
        heading_title.as_str()
    };
    let _ = writeln!(out, "# {display_title}\n");

    let id_inline = sanitize_code_span(&snapshot.id);
    let lead_agent_inline = sanitize_code_span(&snapshot.lead_agent);
    let engine_inline = sanitize_code_span(&snapshot.engine);
    let status_inline = sanitize_code_span(&snapshot.status);
    let created_inline = sanitize_code_span(&snapshot.created_at);
    let updated_inline = sanitize_code_span(&snapshot.updated_at);

    let _ = writeln!(out, "- **Conversation ID:** `{id_inline}`");
    if let Some(project_slug) = snapshot.project_slug.as_deref()
        && let Some(safe_slug) = sanitize_wikilink_slug(project_slug)
    {
        let _ = writeln!(
            out,
            "- **Project:** [[Projects/Active/{safe_slug}/PROJECT]]"
        );
    }
    let _ = writeln!(out, "- **Lead Agent:** `{lead_agent_inline}`");
    let _ = writeln!(out, "- **Engine:** `{engine_inline}`");
    if let Some(model) = snapshot.model.as_deref()
        && !model.trim().is_empty()
    {
        let model_inline = sanitize_code_span(model);
        let _ = writeln!(out, "- **Model:** `{model_inline}`");
    }
    if let Some(session_id) = snapshot.session_id.as_deref()
        && !session_id.trim().is_empty()
    {
        let session_inline = sanitize_code_span(session_id);
        let _ = writeln!(out, "- **Session:** `{session_inline}`");
    }
    let _ = writeln!(out, "- **Status:** `{status_inline}`");
    let _ = writeln!(out, "- **Created:** `{created_inline}`");
    let _ = writeln!(out, "- **Updated:** `{updated_inline}`");
    let _ = writeln!(out, "- **Turns:** {}", snapshot.messages.len());

    for (idx, turn) in snapshot.messages.iter().enumerate() {
        let turn_number = idx + 1;
        let role_label = format_role_label(&turn.role);
        out.push('\n');
        if let Some(agent_id) = turn.agent_id.as_deref()
            && !agent_id.trim().is_empty()
        {
            let clean_agent = sanitize_inline(agent_id);
            let _ = writeln!(out, "## Turn {turn_number}: {role_label} ({clean_agent})");
        } else {
            let _ = writeln!(out, "## Turn {turn_number}: {role_label}");
        }

        let turn_created = sanitize_inline(&turn.created_at);
        let turn_status = sanitize_inline(&turn.status);
        let _ = writeln!(
            out,
            "\n*Created: {turn_created} | Status: {turn_status} | Tokens: {} | Duration: {} ms*",
            turn.tokens, turn.duration_ms
        );

        if !turn.attachments.is_empty() {
            out.push_str("\n### Attachments\n\n");
            for attachment in &turn.attachments {
                let clean = sanitize_inline(attachment);
                let _ = writeln!(out, "- {clean}");
            }
        }

        if !turn.thinking.is_empty() {
            out.push_str("\n<details>\n<summary>Thinking</summary>\n\n");
            for (t_idx, thought) in turn.thinking.iter().enumerate() {
                if t_idx > 0 {
                    out.push('\n');
                }
                let clean = sanitize_thinking_block(thought);
                let _ = writeln!(out, "{}", clean.trim_end());
            }
            out.push_str("\n</details>\n");
        }

        if !turn.tool_steps.is_empty() {
            out.push_str("\n### Tool Steps\n\n");
            for step in &turn.tool_steps {
                let clean = sanitize_inline(step);
                let _ = writeln!(out, "- {clean}");
            }
        }

        let body = sanitize_no_dashes(&turn.body);
        let trimmed_body = body.trim_end();
        if !trimmed_body.is_empty() {
            out.push('\n');
            out.push_str(trimmed_body);
            out.push('\n');
        }
    }

    sanitize_no_dashes(&out)
}

/// Atomically writes a conversation Markdown mirror into `<vault_root>/Conversations/`
/// and removes any superseded title-renamed files matching the exact conversation `id`.
pub fn write_conversation_markdown_atomic(
    vault_root: &Path,
    snapshot: &ConversationMarkdownSnapshot,
) -> Result<PathBuf, VaultError> {
    let root_meta = std::fs::symlink_metadata(vault_root)?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(VaultError::Core(CoreError::PathConfined(
            vault_root.to_path_buf(),
        )));
    }

    let conversations_dir = vault_root.join("Conversations");
    match std::fs::symlink_metadata(&conversations_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(VaultError::Core(CoreError::PathConfined(conversations_dir)));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(&conversations_dir)?;
        }
        Err(err) => return Err(VaultError::Io(err)),
    }

    let target_path = conversation_markdown_path(vault_root, snapshot);
    if let Ok(meta) = std::fs::symlink_metadata(&target_path)
        && (meta.file_type().is_symlink() || meta.is_dir())
    {
        return Err(VaultError::Core(CoreError::PathConfined(target_path)));
    }

    let confined = ConfinedPath::new(vault_root, &target_path)?;
    let confined_dir = confined
        .as_path()
        .parent()
        .ok_or_else(|| VaultError::Core(CoreError::PathConfined(target_path.clone())))?;

    let rendered = render_conversation_markdown(snapshot);
    let short_id = conversation_short_id(&snapshot.id);
    vh_core::fs::write_atomic(confined.as_path(), rendered.as_bytes())?;

    deduplicate_renamed_files(
        vault_root,
        confined_dir,
        confined.as_path(),
        &short_id,
        &snapshot.id,
    )?;

    Ok(target_path)
}

fn deduplicate_renamed_files(
    vault_root: &Path,
    conversations_dir: &Path,
    target_path: &Path,
    short_id: &str,
    conversation_id: &str,
) -> Result<(), VaultError> {
    let suffix = format!("-{short_id}.md");
    let target_name = target_path.file_name();
    let expected_id_line = format!("id: {}", yaml_quote(conversation_id));

    for entry in std::fs::read_dir(conversations_dir)? {
        let entry = entry?;
        let file_name = entry.file_name();
        if Some(file_name.as_os_str()) == target_name {
            continue;
        }
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        if !name_str.ends_with(&suffix) {
            continue;
        }

        let candidate = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if !frontmatter_has_exact_id(&candidate, &expected_id_line) {
            continue;
        }
        if ConfinedPath::new(vault_root, &candidate).is_ok()
            && let Err(err) = std::fs::remove_file(&candidate)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(VaultError::Io(err));
        }
    }
    Ok(())
}

fn frontmatter_has_exact_id(path: &Path, expected_id_line: &str) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    let Ok(file) = File::open(path) else {
        return false;
    };
    let Ok(open_meta) = file.metadata() else {
        return false;
    };
    if !open_meta.is_file() {
        return false;
    }

    let mut reader = BufReader::new(file.take(MAX_FRONTMATTER_BYTES));
    let mut line = String::new();

    let Ok(first_bytes) = reader.read_line(&mut line) else {
        return false;
    };
    if first_bytes == 0 || line.trim_end_matches(['\r', '\n']) != "---" {
        return false;
    }

    let mut has_conversation_type = false;
    let mut has_exact_id = false;
    for _ in 0..MAX_FRONTMATTER_SCAN_LINES {
        line.clear();
        let Ok(read_bytes) = reader.read_line(&mut line) else {
            return false;
        };
        if read_bytes == 0 {
            return false;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" || trimmed == "..." {
            return false;
        }
        if trimmed == "type: \"conversation\"" {
            has_conversation_type = true;
        } else if trimmed == expected_id_line {
            has_exact_id = true;
        }
        if has_conversation_type && has_exact_id {
            return true;
        }
    }
    false
}

fn yaml_quote(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2013}' | '\u{2014}' => out.push('-'),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '\u{FEFF}' => out.push_str("\\uFEFF"),
            c if c.is_control() => {
                let code = u32::from(c);
                let _ = write!(out, "\\u{code:04X}");
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn sanitize_inline(input: &str) -> String {
    let no_dashes = sanitize_no_dashes(input);
    let mut out = String::with_capacity(no_dashes.len());
    for ch in no_dashes.chars() {
        if ch == '\u{FEFF}' {
            continue;
        }
        if matches!(ch, '\r' | '\n' | '\t' | '\u{2028}' | '\u{2029}') || ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out.trim().to_owned()
}

fn sanitize_thinking_block(input: &str) -> String {
    let no_dashes = sanitize_no_dashes(input);
    let bytes = no_dashes.as_bytes();
    let needle_len = b"</details".len();
    if bytes.len() < needle_len {
        return no_dashes;
    }

    let mut out = String::with_capacity(no_dashes.len());
    let mut last = 0;
    let mut i = 0;
    let limit = bytes.len() - needle_len;
    while i <= limit {
        if bytes[i..i + needle_len].eq_ignore_ascii_case(b"</details") {
            out.push_str(&no_dashes[last..i]);
            out.push_str("&lt;");
            last = i + 1;
            i += needle_len;
        } else {
            i += 1;
        }
    }
    out.push_str(&no_dashes[last..]);
    out
}

fn sanitize_code_span(input: &str) -> String {
    sanitize_inline(input).replace('`', "'")
}

fn sanitize_wikilink_slug(raw: &str) -> Option<String> {
    let cleaned: String = sanitize_no_dashes(raw)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn format_role_label(role: &str) -> String {
    let cleaned = sanitize_inline(role);
    let mut chars = cleaned.chars();
    if let Some(first) = chars.next() {
        let mut out = String::new();
        out.extend(first.to_uppercase());
        out.push_str(&chars.as_str().to_lowercase());
        out
    } else {
        "Unknown".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot(id: &str, title: &str) -> ConversationMarkdownSnapshot {
        ConversationMarkdownSnapshot {
            id: id.to_owned(),
            title: title.to_owned(),
            project_slug: Some("launch-reel".to_owned()),
            lead_agent: "director".to_owned(),
            engine: "claude".to_owned(),
            model: Some("claude-sonnet-4".to_owned()),
            session_id: Some("sess-01".to_owned()),
            created_at: "2026-12-14T14:43:22Z".to_owned(),
            updated_at: "2026-12-14T14:45:00Z".to_owned(),
            status: "completed".to_owned(),
            messages: vec![
                ConversationMarkdownTurn {
                    role: "user".to_owned(),
                    agent_id: None,
                    body: "Cut the hero intro tightly.".to_owned(),
                    attachments: vec!["inputs/raw-cam.mp4".to_owned()],
                    thinking: Vec::new(),
                    tool_steps: Vec::new(),
                    tokens: 24,
                    duration_ms: 0,
                    status: "completed".to_owned(),
                    created_at: "2026-12-14T14:43:22Z".to_owned(),
                },
                ConversationMarkdownTurn {
                    role: "assistant".to_owned(),
                    agent_id: Some("director".to_owned()),
                    body: "Trimmed opening silence and tightened pacing.".to_owned(),
                    attachments: Vec::new(),
                    thinking: vec!["Check waveform gaps before trimming.".to_owned()],
                    tool_steps: vec!["inspect_timeline(project=launch-reel)".to_owned()],
                    tokens: 180,
                    duration_ms: 940,
                    status: "completed".to_owned(),
                    created_at: "2026-12-14T14:45:00Z".to_owned(),
                },
            ],
        }
    }

    #[test]
    fn deterministic_slugging_and_ids() {
        assert_eq!(
            conversation_slug("Launch Reel: v10! / Hero Cut?"),
            "launch-reel-v10-hero-cut"
        );
        assert_eq!(conversation_slug(""), "untitled");
        assert_eq!(conversation_slug("   !!! ///   "), "untitled");

        let long_title = format!("{} extra words after cap", "a".repeat(47));
        let capped = conversation_slug(&long_title);
        assert!(capped.len() <= 48);
        assert!(!capped.ends_with('-'));
        assert_eq!(capped, "a".repeat(47));

        let hyphen_heavy =
            "one-two-three-four-five-six-seven-eight-nine-ten-eleven-twelve-thirteen";
        let capped_hyphen = conversation_slug(hyphen_heavy);
        assert!(capped_hyphen.len() <= 48);
        assert!(!capped_hyphen.ends_with('-'));

        assert_eq!(conversation_short_id("conv_01JFV3K8X9ABCDEF"), "x9abcdef");
        assert_eq!(conversation_short_id("AbC-123"), "abc123");
        assert_eq!(conversation_short_id("///---..."), "00000000");

        assert_eq!(
            conversation_date_prefix("2026-12-14T14:43:22Z"),
            "2026-12-14"
        );
        assert_eq!(conversation_date_prefix("2026-13-01"), "1970-01-01");
        assert_eq!(conversation_date_prefix("2026-00-10"), "1970-01-01");
        assert_eq!(conversation_date_prefix("2026-12-32"), "1970-01-01");
        assert_eq!(conversation_date_prefix("not-a-date"), "1970-01-01");
    }

    #[test]
    fn path_format_matches_convention() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let snap = sample_snapshot("01JFV3K8X9ABCDEF", "Launch Reel");
        let path = conversation_markdown_path(tmp.path(), &snap);
        assert_eq!(
            path,
            tmp.path()
                .join("Conversations")
                .join("2026-12-14-launch-reel-x9abcdef.md")
        );
    }

    #[test]
    fn atomic_write_and_title_rename_deduplication() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let conv_dir = tmp.path().join("Conversations");

        let draft = sample_snapshot("conv_01JFV3K8X9ABCDEF", "Draft 1");
        let draft_path =
            write_conversation_markdown_atomic(tmp.path(), &draft).expect("write draft");
        assert!(draft_path.is_file());
        assert_eq!(
            draft_path.file_name().and_then(std::ffi::OsStr::to_str),
            Some("2026-12-14-draft-1-x9abcdef.md")
        );

        let mut final_cut = draft;
        final_cut.title = "Final Cut".to_owned();
        final_cut.updated_at = "2026-12-14T15:00:00Z".to_owned();
        let final_path =
            write_conversation_markdown_atomic(tmp.path(), &final_cut).expect("write final");
        assert!(final_path.is_file());
        assert!(!draft_path.exists());
        assert_eq!(
            final_path.file_name().and_then(std::ffi::OsStr::to_str),
            Some("2026-12-14-final-cut-x9abcdef.md")
        );

        let entries: Vec<PathBuf> = std::fs::read_dir(&conv_dir)
            .expect("read_dir")
            .map(|e| e.expect("entry").path())
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0], final_path);

        let content = std::fs::read_to_string(&final_path).expect("read final");
        assert!(content.contains("title: \"Final Cut\""));
        assert!(content.contains("# Final Cut"));
    }

    #[test]
    fn collision_safety_preserves_distinct_ids_with_same_suffix() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let conv_dir = tmp.path().join("Conversations");

        let first = sample_snapshot("conv_alpha_1234abcd", "Alpha Draft");
        let second = sample_snapshot("conv_beta_1234abcd", "Beta Draft");

        let first_old =
            write_conversation_markdown_atomic(tmp.path(), &first).expect("write first");
        let second_path =
            write_conversation_markdown_atomic(tmp.path(), &second).expect("write second");

        let mut first_renamed = first;
        first_renamed.title = "Alpha Final".to_owned();
        let first_new =
            write_conversation_markdown_atomic(tmp.path(), &first_renamed).expect("rename first");

        assert!(!first_old.exists());
        assert!(first_new.is_file());
        assert!(second_path.is_file());

        let entries: Vec<PathBuf> = std::fs::read_dir(&conv_dir)
            .expect("read_dir")
            .map(|e| e.expect("entry").path())
            .collect();
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn frontmatter_escaping_wikilink_and_zero_dashes() {
        let mut snap = sample_snapshot(
            "conv_01DASH9999",
            "Hero \"Cut\" \\ v2\nLine 2 \u{2014} Final \u{2013} Pass",
        );
        snap.project_slug = Some("../launch-reel/bad]\nproj".to_owned());
        snap.messages[0].body = "Left \u{2014} right \u{2013} range".to_owned();
        snap.messages[1].thinking = vec!["Thought \u{2014} with en\u{2013}dash".to_owned()];
        snap.messages[1].tool_steps = vec!["step \u{2014} one".to_owned()];

        let rendered = render_conversation_markdown(&snap);
        assert!(!rendered.contains('\u{2014}'));
        assert!(!rendered.contains('\u{2013}'));
        assert!(rendered.contains("type: \"conversation\""));
        assert!(rendered.contains("title: \"Hero \\\"Cut\\\" \\\\ v2\\nLine 2 - Final - Pass\""));
        assert!(rendered.contains("tags: [\"conversation\", \"studio-chat\"]"));
        assert!(rendered.contains("[[Projects/Active/launch-reelbadproj/PROJECT]]"));
        assert!(!rendered.contains("[[Projects/Active/.."));
        assert!(rendered.contains("## Turn 1: User"));
        assert!(rendered.contains("## Turn 2: Assistant (director)"));
        assert!(rendered.contains("### Attachments"));
        assert!(rendered.contains("<summary>Thinking</summary>"));
        assert!(rendered.contains("### Tool Steps"));

        // Verify valid clean project slug produces exact wikilink.
        let clean = sample_snapshot("conv_01CLEAN999", "Clean Title");
        let clean_md = render_conversation_markdown(&clean);
        assert!(clean_md.contains("[[Projects/Active/launch-reel/PROJECT]]"));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_conversations_dir_and_target_file() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().expect("tempdir");
        let outside = tempfile::tempdir().expect("outside");
        let snap = sample_snapshot("conv_01SYMLINK1", "Symlink Check");

        // Pre-existing symlink Conversations directory must be refused.
        let conv_link = tmp.path().join("Conversations");
        symlink(outside.path(), &conv_link).expect("symlink dir");
        assert!(write_conversation_markdown_atomic(tmp.path(), &snap).is_err());

        // Pre-existing symlink at target .md path must be refused.
        let tmp2 = tempfile::tempdir().expect("tempdir2");
        let conv_dir = tmp2.path().join("Conversations");
        std::fs::create_dir_all(&conv_dir).expect("mkdir");
        let target_path = conversation_markdown_path(tmp2.path(), &snap);
        let outside_file = outside.path().join("escape.md");
        std::fs::write(&outside_file, "untouched").expect("write outside");
        symlink(&outside_file, &target_path).expect("symlink file");
        assert!(write_conversation_markdown_atomic(tmp2.path(), &snap).is_err());
        assert_eq!(
            std::fs::read_to_string(&outside_file).expect("read outside"),
            "untouched"
        );

        // Pre-existing symlink vault_root must be refused.
        let link_root = outside.path().join("vault-link");
        symlink(tmp2.path(), &link_root).expect("symlink root");
        assert!(write_conversation_markdown_atomic(&link_root, &snap).is_err());
    }

    #[test]
    fn unicode_line_separators_and_bom_are_escaped() {
        let snap = sample_snapshot(
            "conv_\u{2028}---\u{2029}\u{FEFF}1234abcd",
            "Intro\u{2028}---\u{2029}\u{FEFF}Outro",
        );

        let rendered = render_conversation_markdown(&snap);
        assert!(!rendered.contains('\u{2028}'));
        assert!(!rendered.contains('\u{2029}'));
        assert!(!rendered.contains('\u{FEFF}'));
        assert!(rendered.contains("id: \"conv_\\u2028---\\u2029\\uFEFF1234abcd\""));
        assert!(rendered.contains("title: \"Intro\\u2028---\\u2029\\uFEFFOutro\""));
        assert!(rendered.contains("# Intro --- Outro"));
    }

    #[test]
    fn thinking_closing_details_tag_cannot_break_out() {
        let mut snap = sample_snapshot("conv_01DETAIL01", "Details Escape");
        snap.messages[1].thinking = vec![
            "First line </details> injection".to_owned(),
            "Mixed </DeTaIlS > and </DETAILS> and <</details>".to_owned(),
        ];

        let rendered = render_conversation_markdown(&snap);
        assert!(rendered.contains("First line &lt;/details> injection"));
        assert!(rendered.contains("Mixed &lt;/DeTaIlS > and &lt;/DETAILS> and <&lt;/details>"));
        assert_eq!(
            rendered.to_ascii_lowercase().matches("</details").count(),
            1
        );
    }

    #[test]
    fn calendar_date_validation_and_leap_years() {
        assert_eq!(
            conversation_date_prefix("2026-02-31T12:00:00Z"),
            "1970-01-01"
        );
        assert_eq!(
            conversation_date_prefix("2026-02-29T12:00:00Z"),
            "1970-01-01"
        );
        assert_eq!(
            conversation_date_prefix("2024-02-29T12:00:00Z"),
            "2024-02-29"
        );
        assert_eq!(conversation_date_prefix("2000-02-29"), "2000-02-29");
        assert_eq!(conversation_date_prefix("1900-02-29"), "1970-01-01");
        assert_eq!(conversation_date_prefix("2026-04-31"), "1970-01-01");
        assert_eq!(conversation_date_prefix("2026-04-30"), "2026-04-30");
        assert_eq!(conversation_date_prefix("2026-02-28"), "2026-02-28");
    }

    #[test]
    fn dedup_preserves_non_conversation_notes_with_matching_id_and_suffix() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let conv_dir = tmp.path().join("Conversations");
        std::fs::create_dir_all(&conv_dir).expect("mkdir");

        let shared_id = "conv_01NOTE1234ABCD";
        let manual_note = conv_dir.join("2026-12-14-manual-note-1234abcd.md");
        std::fs::write(
            &manual_note,
            format!("---\ntype: \"note\"\nid: \"{shared_id}\"\ntitle: \"Manual Note\"\n---\n\nKeep me.\n"),
        )
        .expect("write manual note");

        let untyped_note = conv_dir.join("2026-12-14-untyped-note-1234abcd.md");
        std::fs::write(
            &untyped_note,
            format!("---\nid: \"{shared_id}\"\n---\n\nKeep untyped note.\n"),
        )
        .expect("write untyped note");

        let oversized_note = conv_dir.join("2026-12-14-oversized-1234abcd.md");
        let huge_line = "x".repeat(32 * 1024);
        std::fs::write(
            &oversized_note,
            format!("---\n{huge_line}\ntype: \"conversation\"\nid: \"{shared_id}\"\n---\n"),
        )
        .expect("write oversized note");

        let draft = sample_snapshot(shared_id, "Draft Chat");
        let draft_path =
            write_conversation_markdown_atomic(tmp.path(), &draft).expect("write draft");
        assert!(draft_path.is_file());

        let mut renamed = draft;
        renamed.title = "Renamed Chat".to_owned();
        let renamed_path =
            write_conversation_markdown_atomic(tmp.path(), &renamed).expect("write renamed");

        assert!(!draft_path.exists());
        assert!(renamed_path.is_file());
        assert!(manual_note.is_file());
        assert!(untyped_note.is_file());
        assert!(oversized_note.is_file());
    }
}
