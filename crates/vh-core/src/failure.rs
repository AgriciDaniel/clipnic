//! Best effort diagnostics. Codex RPC failures additionally include a redacted response.
use crate::fs::FileLock;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

const LIMIT: u64 = 256 * 1024;
const MAX_MESSAGE_BYTES: usize = 512;

/// Structured, redacted diagnostic context appended to `failures.jsonl`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FailureContext {
    pub subcommand: Option<String>,
    pub exit_code: Option<i32>,
    pub errno: Option<i32>,
    pub project_slug: Option<String>,
    pub unit_id: Option<String>,
    pub message: Option<String>,
}

// These binaries each serve one vault for the lifetime of the process.
// CLI commands already log their result at dispatch.
static SAVE_LOG: OnceLock<(PathBuf, &'static str)> = OnceLock::new();

pub fn log_atomic_saves_to(root: &Path, source: &'static str) {
    let _ = SAVE_LOG.set((root.to_owned(), source));
}

pub(crate) fn save_failed(error: &io::Error) {
    if let Some((root, source)) = SAVE_LOG.get() {
        record_with_context(
            root,
            source,
            "save",
            &FailureContext {
                errno: error.raw_os_error(),
                message: Some(error.to_string()),
                ..FailureContext::default()
            },
        );
    }
}

pub(crate) fn directory_sync_warning(fallback: &Path, error: &io::Error) {
    let (root, source) = SAVE_LOG
        .get()
        .map_or((fallback, "vh-core"), |(root, source)| {
            (root.as_path(), *source)
        });
    record_with_context(
        root,
        source,
        "directory_sync_warning",
        &FailureContext {
            errno: error.raw_os_error(),
            message: Some(error.to_string()),
            ..FailureContext::default()
        },
    );
}

/// Extract only the numeric OS code, skipping wrappers without an errno.
pub fn raw_errno<'a>(
    mut chain: impl Iterator<Item = &'a (dyn std::error::Error + 'static)>,
) -> Option<i32> {
    chain.find_map(|cause| cause.downcast_ref::<io::Error>()?.raw_os_error())
}

pub fn record(root: &Path, source: &'static str, operation: &'static str, errno: Option<i32>) {
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let line = serde_json::json!({
        "unix_ms": time.as_millis(), "source": source, "operation": operation, "errno": errno
    });
    let line = format!("{line}\n");
    if append(root, line.as_bytes()).is_err() {
        let _ = io::stderr().write_all(line.as_bytes());
    }
}

/// Records an actionable, secret-redacted, path-scrubbed failure line in `_system/logs/failures.jsonl`.
pub fn record_with_context(
    root: &Path,
    source: &'static str,
    operation: &'static str,
    ctx: &FailureContext,
) {
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let mut obj = serde_json::Map::new();
    obj.insert("unix_ms".to_owned(), serde_json::json!(time.as_millis()));
    obj.insert("source".to_owned(), serde_json::json!(source));
    obj.insert("operation".to_owned(), serde_json::json!(operation));
    obj.insert("errno".to_owned(), serde_json::json!(ctx.errno));
    obj.insert(
        "clipnic_version".to_owned(),
        serde_json::json!(env!("CARGO_PKG_VERSION")),
    );
    if let Some(sub) = ctx.subcommand.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        obj.insert("subcommand".to_owned(), serde_json::json!(sub));
    }
    if let Some(code) = ctx.exit_code {
        obj.insert("exit_code".to_owned(), serde_json::json!(code));
    }
    if let Some(slug) = ctx.project_slug.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        obj.insert("project_slug".to_owned(), serde_json::json!(slug));
    }
    if let Some(unit) = ctx.unit_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        obj.insert("unit_id".to_owned(), serde_json::json!(unit));
    }
    if let Some(raw_msg) = ctx.message.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let sanitized = sanitize_failure_message(raw_msg, root);
        if !sanitized.is_empty() {
            obj.insert("message".to_owned(), serde_json::json!(sanitized));
        }
    }
    let line = format!("{}\n", serde_json::Value::Object(obj));
    if append(root, line.as_bytes()).is_err() {
        let _ = io::stderr().write_all(line.as_bytes());
    }
}

fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn is_sensitive_key_name(raw_key: &str) -> bool {
    let norm: String = raw_key
        .bytes()
        .map(|b| if b == b'-' { '_' } else { char::from(b.to_ascii_lowercase()) })
        .collect();
    if matches!(
        norm.as_str(),
        "fal_key"
            | "x_goog_api_key"
            | "x_api_key"
            | "api_key"
            | "apikey"
            | "token"
            | "password"
            | "passwd"
            | "secret"
            | "authorization"
            | "proxy_authorization"
    ) {
        return true;
    }
    if norm.contains("api_key")
        || norm.contains("apikey")
        || norm.contains("private_key")
        || norm.contains("access_key")
        || norm.contains("signing_key")
        || norm.contains("client_secret")
        || norm.contains("secret")
        || norm.contains("password")
        || norm.contains("passwd")
        || norm.contains("authorization")
        || norm.contains("cookie")
        || norm.contains("credential")
    {
        return true;
    }
    let has_token_seg = norm.split('_').any(|seg| seg.ends_with("token"));
    if !has_token_seg {
        return false;
    }
    !norm.split('_').any(|seg| {
        matches!(
            seg,
            "count" | "limit" | "usage" | "budget" | "rate" | "in" | "out" | "total" | "max" | "min"
        )
    })
}

fn redact_userinfo_credentials(input: &str) -> String {
    // Scrub both `scheme://user:pass@host` and bare `user:pass@host` tokens.
    input
        .split_whitespace()
        .map(|tok| {
            let Some(at_idx) = tok.rfind('@') else {
                return tok.to_owned();
            };
            if at_idx + 1 >= tok.len() {
                return tok.to_owned();
            }
            let prefix_start = tok[..at_idx].find("://").map_or(0, |p| p + 3);
            let userinfo = &tok[prefix_start..at_idx];
            let Some(colon_rel) = userinfo.find(':') else {
                return tok.to_owned();
            };
            if colon_rel == 0 || colon_rel + 1 >= userinfo.len() {
                return tok.to_owned();
            }
            let pass_start = prefix_start + colon_rel + 1;
            format!("{}[REDACTED]{}", &tok[..pass_start], &tok[at_idx..])
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn redact_auth_schemes(input: &str) -> String {
    let bytes = input.as_bytes();
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let matched = ["bearer ", "basic "]
            .into_iter()
            .find(|scheme| lower[i..].starts_with(scheme));
        if let Some(scheme) = matched {
            let boundary_ok = i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if boundary_ok {
                let val_start = i + scheme.len();
                out.push_str(&input[i..val_start]);
                let mut ws = val_start;
                while ws < bytes.len() && bytes[ws] == b' ' {
                    out.push(' ');
                    ws += 1;
                }
                let mut end = ws;
                while end < bytes.len()
                    && !bytes[end].is_ascii_whitespace()
                    && !matches!(bytes[end], b'"' | b'\'' | b',' | b';' | b')' | b'}')
                {
                    end += 1;
                }
                if end > ws {
                    out.push_str("[REDACTED]");
                    i = end;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_kv_secrets(input: &str) -> String {
    // Handle plain `key=val`, `key: val`, JSON `"key": "val"`, and CLI `--api-key val`.
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        // Detect CLI flag `--api-key <val>`, `--token <val>`, `--secret <val>`.
        if bytes[i] == b'-'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'-'
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            let mut k_end = i + 2;
            while k_end < bytes.len()
                && (bytes[k_end].is_ascii_alphanumeric() || matches!(bytes[k_end], b'-' | b'_'))
            {
                k_end += 1;
            }
            let key = &input[i + 2..k_end];
            if !key.is_empty()
                && is_sensitive_key_name(key)
                && k_end < bytes.len()
                && (bytes[k_end] == b'=' || bytes[k_end] == b' ')
            {
                let mut val_start = k_end + 1;
                while val_start < bytes.len() && bytes[val_start] == b' ' {
                    val_start += 1;
                }
                let mut val_end = val_start;
                while val_end < bytes.len()
                    && !bytes[val_end].is_ascii_whitespace()
                    && !matches!(bytes[val_end], b'"' | b'\'' | b',' | b';' | b')' | b'}')
                {
                    val_end += 1;
                }
                if val_end > val_start {
                    out.push_str(&input[i..val_start]);
                    out.push_str("[REDACTED]");
                    i = val_end;
                    continue;
                }
            }
        }

        // Detect identifier or JSON-quoted key followed by `=` or `:`.
        let is_quoted = bytes[i] == b'"' || bytes[i] == b'\'';
        let key_start = if is_quoted { i + 1 } else { i };
        let key_boundary = is_quoted
            || i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_' || bytes[i - 1] == b'-');
        if key_boundary
            && key_start < bytes.len()
            && bytes[key_start].is_ascii_alphabetic()
        {
            let mut key_end = key_start;
            while key_end < bytes.len()
                && (bytes[key_end].is_ascii_alphanumeric()
                    || matches!(bytes[key_end], b'_' | b'-'))
            {
                key_end += 1;
            }
            let after_key = if is_quoted {
                if key_end < bytes.len() && bytes[key_end] == bytes[i] {
                    key_end + 1
                } else {
                    key_end
                }
            } else {
                key_end
            };
            let key = &input[key_start..key_end];
            if is_sensitive_key_name(key) {
                let mut sep = after_key;
                while sep < bytes.len() && bytes[sep] == b' ' {
                    sep += 1;
                }
                if sep < bytes.len() && matches!(bytes[sep], b'=' | b':') {
                    let mut val_start = sep + 1;
                    while val_start < bytes.len() && bytes[val_start] == b' ' {
                        val_start += 1;
                    }
                    if val_start < bytes.len() {
                        let quote = (bytes[val_start] == b'"' || bytes[val_start] == b'\'')
                            .then_some(bytes[val_start]);
                        let inner_start = if quote.is_some() {
                            val_start + 1
                        } else {
                            val_start
                        };
                        let mut inner_end = inner_start;
                        while inner_end < bytes.len() {
                            if let Some(q) = quote {
                                if bytes[inner_end] == q {
                                    break;
                                }
                            } else if bytes[inner_end].is_ascii_whitespace()
                                || matches!(bytes[inner_end], b'"' | b'\'' | b',' | b';' | b')' | b'}')
                            {
                                break;
                            }
                            inner_end += 1;
                        }
                        if inner_end > inner_start {
                            out.push_str(&input[i..inner_start]);
                            out.push_str("[REDACTED]");
                            if let Some(q) = quote
                                && inner_end < bytes.len()
                                && bytes[inner_end] == q
                            {
                                out.push(char::from(q));
                                i = inner_end + 1;
                            } else {
                                i = inner_end;
                            }
                            continue;
                        }
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_token_prefix(input: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find(prefix) {
        let boundary_ok = idx == 0
            || !(rest.as_bytes()[idx - 1].is_ascii_alphanumeric()
                || rest.as_bytes()[idx - 1] == b'_');
        if !boundary_ok {
            out.push_str(&rest[..idx + prefix.len()]);
            rest = &rest[idx + prefix.len()..];
            continue;
        }
        out.push_str(&rest[..idx]);
        let after = &rest[idx + prefix.len()..];
        let token_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
            .count();
        if token_len >= 8 {
            out.push_str("[REDACTED]");
            rest = &after[token_len..];
        } else {
            out.push_str(prefix);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn redact_jwt_tokens(input: &str) -> String {
    input
        .split_whitespace()
        .map(|tok| {
            let trimmed = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '}'));
            let parts: Vec<&str> = trimmed.split('.').collect();
            if parts.len() >= 2
                && parts[0].starts_with("eyJ")
                && parts[0].len() >= 10
                && parts[1].starts_with("eyJ")
            {
                "[REDACTED]"
            } else {
                tok
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn scrub_path_and_filename_tokens(input: &str) -> String {
    const USER_FILE_EXTS: &[&str] = &[
        ".mov", ".mp4", ".mkv", ".webm", ".avi", ".wav", ".mp3", ".m4a", ".flac", ".ogg",
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".pdf", ".srt", ".vtt", ".ass", ".env",
        ".key", ".pem", ".age", ".sculta", ".glb",
    ];
    input
        .split_whitespace()
        .map(|tok| {
            let trimmed = tok.trim_matches(|c: char| {
                matches!(c, '\'' | '"' | ',' | ';' | ':' | '(' | ')' | '[' | ']' | '`')
            });
            let lower = trimmed.to_ascii_lowercase();
            if trimmed.contains('/') || trimmed.contains('\\') {
                "<path>"
            } else if USER_FILE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
                "<file>"
            } else {
                tok
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Scrubs vault/host paths, redacts common secret/token formats, collapses newlines, and bounds length.
pub fn sanitize_failure_message(raw: &str, vault_root: &Path) -> String {
    let mut cleaned = raw.replace(['\r', '\n'], " ");
    if let Some(root_str) = vault_root.to_str().filter(|s| !s.is_empty()) {
        cleaned = cleaned.replace(root_str, "<vault>");
    }
    if let Ok(canon) = fs::canonicalize(vault_root)
        && let Some(canon_str) = canon.to_str().filter(|s| !s.is_empty())
    {
        cleaned = cleaned.replace(canon_str, "<vault>");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        cleaned = cleaned.replace(&home, "<home>");
    }
    cleaned = redact_userinfo_credentials(&cleaned);
    cleaned = redact_auth_schemes(&cleaned);
    cleaned = redact_kv_secrets(&cleaned);
    cleaned = redact_jwt_tokens(&cleaned);
    for prefix in [
        "AIza",
        "AKIA",
        "ASIA",
        "sk-",
        "sk_",
        "r8_",
        "hf_",
        "nvapi-",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "xoxs-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "github_pat_",
        "ya29.",
    ] {
        cleaned = redact_token_prefix(&cleaned, prefix);
    }
    cleaned = scrub_path_and_filename_tokens(&cleaned);
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let bounded = truncate_utf8(&collapsed, MAX_MESSAGE_BYTES);
    bounded.to_owned()
}

/// Preserve server details locally without echoing them to stderr on log failure.
pub fn record_codex_error(root: &Path, redacted_response: &str) -> io::Result<()> {
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let line = serde_json::json!({
        "unix_ms":time.as_millis(), "source":"codex","operation":"app-server",
        "response":redacted_response
    });
    append(root, format!("{line}\n").as_bytes())
}

fn append(root: &Path, line: &[u8]) -> io::Result<()> {
    let mut dir = root.to_owned();
    for name in ["_system", "logs"] {
        dir.push(name);
        match fs::create_dir(&dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("unsafe log directory"));
        }
    }
    // Serialize rotation across processes without blocking a failing job.
    let _lock = FileLock::try_acquire(File::open(&dir)?)?;
    let path = dir.join("failures.jsonl");
    if let Ok(meta) = path.symlink_metadata() {
        if !meta.is_file() {
            return Err(io::Error::other("unsafe log file"));
        }
        if meta.len() + line.len() as u64 > LIMIT {
            fs::rename(&path, dir.join("failures.jsonl.1"))?;
        }
    }
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW).mode(0o600);
    }
    let mut file = options.append(true).create(true).open(path)?;
    let len = file.metadata()?.len();
    if let Err(error) = file.write_all(line) {
        let _ = file.set_len(len);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn releases_log_lock_even_with_an_inherited_descriptor() {
        let root = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        let dir = root.join("_system/logs");
        fs::create_dir_all(&dir).unwrap();
        let file = File::open(&dir).unwrap();
        // Like fork before exec, dup keeps the same open file description alive.
        let inherited = file.try_clone().unwrap();
        let lock = FileLock::try_acquire(file).unwrap();
        let contended = append(&root, b"{}\n").unwrap_err();
        drop(lock);
        let next = append(&root, b"{}\n");
        drop(inherited);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(contended.kind(), io::ErrorKind::WouldBlock);
        next.unwrap();
    }

    #[test]
    fn rotates_and_omits_host_paths() {
        let root = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        fs::create_dir(&root).unwrap();
        record(&root, "cli", "import", Some(27));
        let path = root.join("_system/logs/failures.jsonl");
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(LIMIT)
            .unwrap();
        record(&root, "app", "save", None);
        assert_eq!(
            path.with_extension("jsonl.1").metadata().unwrap().len(),
            LIMIT
        );
        let raw = fs::read_to_string(path).unwrap();
        assert!(!raw.contains(root.to_str().unwrap()));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&raw).unwrap()["operation"],
            "save"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn regression_p4_failure_record_includes_context_and_redacts_secrets_and_paths() {
        let root = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        fs::create_dir(&root).unwrap();
        let fake_g = concat!("AIza", "SySecretKey1234567890");
        let fake_sk = concat!("sk-", "proj-topsecret99999");
        let fake_bearer = concat!("super_", "tok_123456");
        let hostile = format!(
            "Failed at {}/secret.mp4 with {}={fake_g} and {fake_sk} and Bearer {fake_bearer} on private-clip.mov {}",
            root.display(),
            concat!("GEMINI_", "API_KEY"),
            "x".repeat(700)
        );
        record_with_context(
            &root,
            "cli",
            "director",
            &FailureContext {
                subcommand: Some("validate".to_owned()),
                exit_code: Some(1),
                errno: None,
                project_slug: Some("demo-film".to_owned()),
                unit_id: Some("_check".to_owned()),
                message: Some(hostile),
            },
        );
        let raw = fs::read_to_string(root.join("_system/logs/failures.jsonl")).unwrap();
        let entry: serde_json::Value = serde_json::from_str(raw.trim()).unwrap();
        assert_eq!(entry["operation"], "director");
        assert_eq!(entry["subcommand"], "validate");
        assert_eq!(entry["exit_code"], 1);
        assert_eq!(entry["project_slug"], "demo-film");
        assert_eq!(entry["unit_id"], "_check");
        assert_eq!(entry["clipnic_version"], env!("CARGO_PKG_VERSION"));
        let msg = entry["message"].as_str().expect("message present");
        assert!(msg.len() <= MAX_MESSAGE_BYTES, "message length {}", msg.len());
        assert!(!msg.contains(root.to_str().unwrap()));
        assert!(!msg.contains(fake_g));
        assert!(!msg.contains(fake_sk));
        assert!(!msg.contains(fake_bearer));
        assert!(!msg.contains("private-clip.mov"));
        assert!(msg.contains("[REDACTED]"), "{msg}");

        // M4: verify all 17 adversarial secret shapes are redacted cleanly.
        let samples: Vec<(String, String)> = vec![
            (
                format!("{}={}", concat!("gemini_", "api_key"), concat!("abcdef0123", "456789abcd")),
                concat!("abcdef0123", "456789abcd").to_owned(),
            ),
            (
                format!("{{\"{}\": \"{}\"}}", concat!("ELEVENLABS_", "API_KEY"), concat!("sk_", "0123456789abcdef0123")),
                concat!("sk_", "0123456789abcdef0123").to_owned(),
            ),
            (
                format!("env {{\"{}\":\"{}\"}}", concat!("PEXELS_", "API_KEY"), concat!("563492ad6f917000010", "00001abcdef")),
                concat!("563492ad6f917000010", "00001abcdef").to_owned(),
            ),
            (
                format!("{}={}", concat!("FAL_", "KEY"), concat!("0a1b2c3d-aaaa-bbbb:", "9f8e7d6c5b4a3210")),
                concat!("0a1b2c3d-aaaa-bbbb:", "9f8e7d6c5b4a3210").to_owned(),
            ),
            (
                format!("{}={}", concat!("REPLICATE_", "API_TOKEN"), concat!("r8_", "AbCdEf0123456789xyz")),
                concat!("r8_", "AbCdEf0123456789xyz").to_owned(),
            ),
            (
                format!("{}={}", concat!("AWS_SECRET_", "ACCESS_KEY"), concat!("wJalrXUtnFEMI", "K7MDENGbPxRfiCYEXAMPLEKEY")),
                concat!("wJalrXUtnFEMI", "K7MDENGbPxRfiCYEXAMPLEKEY").to_owned(),
            ),
            (
                format!("key {} rejected", concat!("AKIA", "IOSFODNN7EXAMPLE")),
                concat!("AKIA", "IOSFODNN7EXAMPLE").to_owned(),
            ),
            (
                format!("{}={}", concat!("CLIPNIC_MCP_", "HTTP_TOKEN"), concat!("4f3c2b1a0987", "654321fedcba")),
                concat!("4f3c2b1a0987", "654321fedcba").to_owned(),
            ),
            (
                format!("{}={}", concat!("HF_", "TOKEN"), concat!("hf_", "AbCdEfGhIjKlMnOpQrStUv")),
                concat!("hf_", "AbCdEfGhIjKlMnOpQrStUv").to_owned(),
            ),
            (
                format!("Authorization: Basic {}", concat!("dXNlcjpodW50", "ZXIyMTIz")),
                concat!("dXNlcjpodW50", "ZXIyMTIz").to_owned(),
            ),
            (
                format!("AUTHORIZATION: BEARER {}", concat!("abcdef0123", "456789")),
                concat!("abcdef0123", "456789").to_owned(),
            ),
            (
                format!("token {}.{}.sig", concat!("eyJhbGciOi", "JIUzI1NiJ9"), concat!("eyJzdWIiOi", "IxMjM0NTY3ODkwIn0")),
                concat!("eyJhbGciOi", "JIUzI1NiJ9").to_owned(),
            ),
            (
                format!("{}-{}", concat!("xox", "b-123456789012"), "abcdefghijklmnop"),
                format!("{}-{}", concat!("xox", "b-123456789012"), "abcdefghijklmnop"),
            ),
            (
                format!("{}{}", concat!("nv", "api-"), "0123456789abcdefghij"),
                format!("{}{}", concat!("nv", "api-"), "0123456789abcdefghij"),
            ),
            (
                format!("{}={} {}={}", concat!("pass", "word"), concat!("hunter2", "hunter2"), "token", concat!("abcdef", "123456")),
                concat!("hunter2", "hunter2").to_owned(),
            ),
            (
                format!("--{} {}", concat!("api-", "key"), concat!("0123456789", "abcdef0123")),
                concat!("0123456789", "abcdef0123").to_owned(),
            ),
            (
                format!("fetch user:{}@example.internal failed", concat!("hunter2", "pass")),
                concat!("hunter2", "pass").to_owned(),
            ),
        ];
        for (input, secret) in &samples {
            let out = sanitize_failure_message(input, &root);
            assert!(
                !out.contains(secret.as_str()),
                "secret '{secret}' leaked in sanitized message: {out}"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
}
