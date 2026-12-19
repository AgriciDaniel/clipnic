//! Rotating structured `JSONL` diagnostics logger for Clipnic studio runs.
//!
//! Writes secret-redacted, timestamped `JSONL` entries to
//! `<vault_root>/_system/logs/studio.log` with size-based backup rotation,
//! symlink rejection, owner-only Unix file permissions (`0o600`), and both
//! in-process (`Mutex`) and cross-process (`flock`) locking.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
#[cfg(unix)]
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Default maximum size in bytes before `studio.log` rotates (`5 MiB`).
pub const DEFAULT_MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Default number of rotated backups kept (`studio.log.1`, `studio.log.2`, `studio.log.3`).
pub const DEFAULT_MAX_BACKUPS: usize = 3;

/// Minimum allowed rotation threshold so tests and callers can rotate small files.
const MIN_MAX_LOG_BYTES: u64 = 256;

/// Upper cap on rotated backup files retained alongside `studio.log`.
const MAX_ALLOWED_BACKUPS: usize = 16;

/// Maximum trailing bytes scanned when tailing a log file via `read_recent_log_lines`.
const MAX_TAIL_READ_BYTES: u64 = 16 * 1024 * 1024;

/// Replacement token inserted when secret material is redacted from diagnostic text.
const REDACTED_PLACEHOLDER: &str = "[REDACTED]";

/// Structured `JSONL` diagnostics entry written to `studio.log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticsEntry {
    /// `ISO-8601` UTC timestamp produced by `jiff::Timestamp::now().to_string()`.
    pub timestamp: String,
    /// Log severity level (`"info"`, `"warn"`, or `"error"`).
    pub level: String,
    /// Lifecycle event name (`"run.start"`, `"run.session"`, `"run.error"`,
    /// `"run.cancel"`, `"run.disconnect"`, or `"run.complete"`).
    pub event: String,
    /// Unique identifier for the studio engine run.
    pub run_id: String,
    /// Engine name (`"agy"`, `"claude"`, `"codex"`, etc.) when applicable.
    pub engine: Option<String>,
    /// Selected model identifier when applicable.
    pub model: Option<String>,
    /// Engine session or conversation identifier when applicable.
    pub session_id: Option<String>,
    /// Secret-redacted human-readable diagnostic summary.
    pub message: String,
    /// Elapsed duration in milliseconds when applicable.
    pub duration_ms: Option<u64>,
    /// Input token count when applicable.
    pub tokens_in: Option<u64>,
    /// Output token count when applicable.
    pub tokens_out: Option<u64>,
    /// Subprocess exit code when applicable.
    pub exit_code: Option<i32>,
}

/// Rotating structured `JSONL` diagnostics logger for studio engine runs.
///
/// Serializes appends with an in-process `Mutex` and a sibling cross-process
/// `flock` lockfile (`.studio.log.lock`), rejects symlinks on the log path,
/// parent directories, and rotated backups, and redacts secret material before
/// writing to disk.
#[derive(Debug, Clone)]
pub struct StudioDiagnosticsLog {
    log_path: PathBuf,
    max_bytes: u64,
    max_backups: usize,
    in_process_lock: Arc<Mutex<()>>,
}

impl StudioDiagnosticsLog {
    /// Creates a diagnostics logger rooted at `<vault_root>/_system/logs/studio.log`
    /// with `DEFAULT_MAX_LOG_BYTES` and `DEFAULT_MAX_BACKUPS`.
    pub fn for_vault(vault_root: &Path) -> Self {
        Self {
            log_path: vault_root.join("_system").join("logs").join("studio.log"),
            max_bytes: DEFAULT_MAX_LOG_BYTES,
            max_backups: DEFAULT_MAX_BACKUPS,
            in_process_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Creates a diagnostics logger targeting `log_path` with custom rotation bounds.
    ///
    /// `max_bytes` is clamped to at least `256` bytes and `max_backups` is clamped
    /// to at most `16` backup files.
    pub fn new(log_path: PathBuf, max_bytes: u64, max_backups: usize) -> Self {
        Self {
            log_path,
            max_bytes: max_bytes.max(MIN_MAX_LOG_BYTES),
            max_backups: max_backups.min(MAX_ALLOWED_BACKUPS),
            in_process_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Returns the active `studio.log` file path.
    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    /// Redacts sensitive fields on `entry`, rotates `studio.log` when needed,
    /// and atomically appends a single `JSONL` line under lock.
    pub fn append_entry(&self, entry: &DiagnosticsEntry) -> io::Result<()> {
        let sanitized = DiagnosticsEntry {
            timestamp: redact_secrets(&entry.timestamp),
            level: redact_secrets(&entry.level),
            event: redact_secrets(&entry.event),
            run_id: redact_secrets(&entry.run_id),
            engine: entry.engine.as_deref().map(redact_secrets),
            model: entry.model.as_deref().map(redact_secrets),
            session_id: entry.session_id.as_deref().map(redact_secrets),
            message: redact_secrets(&entry.message),
            duration_ms: entry.duration_ms,
            tokens_in: entry.tokens_in,
            tokens_out: entry.tokens_out,
            exit_code: entry.exit_code,
        };

        let mut payload = serde_json::to_string(&sanitized)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        payload.push('\n');

        let _mem_guard = self
            .in_process_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        self.ensure_safe_parent_dir()?;

        #[cfg(unix)]
        let _file_guard = FileLockGuard::lock_exclusive(&lock_path_for(&self.log_path))?;

        reject_if_symlink(&self.log_path)?;
        let existing_size = match fs::symlink_metadata(&self.log_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(symlink_denied(&self.log_path));
                }
                meta.len()
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => 0,
            Err(err) => return Err(err),
        };

        if existing_size > 0
            && existing_size.saturating_add(payload.len() as u64) > self.max_bytes
        {
            self.rotate_locked()?;
        }

        let mut file = open_log_for_append(&self.log_path)?;
        file.write_all(payload.as_bytes())?;
        file.flush()?;
        Ok(())
    }

    /// Logs a `"run.start"` entry when a studio engine invocation begins.
    pub fn log_run_start(
        &self,
        run_id: &str,
        engine: &str,
        model: Option<&str>,
        summary: &str,
    ) -> io::Result<()> {
        self.append_entry(&DiagnosticsEntry {
            timestamp: Timestamp::now().to_string(),
            level: "info".to_owned(),
            event: "run.start".to_owned(),
            run_id: run_id.to_owned(),
            engine: Some(engine.to_owned()),
            model: model.map(str::to_owned),
            session_id: None,
            message: summary.to_owned(),
            duration_ms: None,
            tokens_in: None,
            tokens_out: None,
            exit_code: None,
        })
    }

    /// Logs a `"run.session"` entry when an engine reports a session identifier.
    pub fn log_run_session(
        &self,
        run_id: &str,
        engine: &str,
        model: Option<&str>,
        session_id: &str,
    ) -> io::Result<()> {
        self.append_entry(&DiagnosticsEntry {
            timestamp: Timestamp::now().to_string(),
            level: "info".to_owned(),
            event: "run.session".to_owned(),
            run_id: run_id.to_owned(),
            engine: Some(engine.to_owned()),
            model: model.map(str::to_owned),
            session_id: Some(session_id.to_owned()),
            message: "session established".to_owned(),
            duration_ms: None,
            tokens_in: None,
            tokens_out: None,
            exit_code: None,
        })
    }

    /// Logs a `"run.error"` entry when an engine invocation fails.
    pub fn log_run_error(
        &self,
        run_id: &str,
        engine: &str,
        model: Option<&str>,
        session_id: Option<&str>,
        error_msg: &str,
        exit_code: Option<i32>,
    ) -> io::Result<()> {
        self.append_entry(&DiagnosticsEntry {
            timestamp: Timestamp::now().to_string(),
            level: "error".to_owned(),
            event: "run.error".to_owned(),
            run_id: run_id.to_owned(),
            engine: Some(engine.to_owned()),
            model: model.map(str::to_owned),
            session_id: session_id.map(str::to_owned),
            message: error_msg.to_owned(),
            duration_ms: None,
            tokens_in: None,
            tokens_out: None,
            exit_code,
        })
    }

    /// Logs a `"run.cancel"` entry when an active studio run is cancelled.
    pub fn log_run_cancel(
        &self,
        run_id: &str,
        engine: &str,
        model: Option<&str>,
        session_id: Option<&str>,
        reason: &str,
    ) -> io::Result<()> {
        self.append_entry(&DiagnosticsEntry {
            timestamp: Timestamp::now().to_string(),
            level: "warn".to_owned(),
            event: "run.cancel".to_owned(),
            run_id: run_id.to_owned(),
            engine: Some(engine.to_owned()),
            model: model.map(str::to_owned),
            session_id: session_id.map(str::to_owned),
            message: reason.to_owned(),
            duration_ms: None,
            tokens_in: None,
            tokens_out: None,
            exit_code: None,
        })
    }

    /// Logs a `"run.disconnect"` entry when an engine stream disconnects unexpectedly.
    pub fn log_run_disconnect(
        &self,
        run_id: &str,
        engine: &str,
        model: Option<&str>,
        session_id: Option<&str>,
        detail: &str,
    ) -> io::Result<()> {
        self.append_entry(&DiagnosticsEntry {
            timestamp: Timestamp::now().to_string(),
            level: "warn".to_owned(),
            event: "run.disconnect".to_owned(),
            run_id: run_id.to_owned(),
            engine: Some(engine.to_owned()),
            model: model.map(str::to_owned),
            session_id: session_id.map(str::to_owned),
            message: detail.to_owned(),
            duration_ms: None,
            tokens_in: None,
            tokens_out: None,
            exit_code: None,
        })
    }

    /// Logs a `"run.complete"` entry with elapsed duration and token totals.
    #[allow(clippy::too_many_arguments)]
    pub fn log_run_complete(
        &self,
        run_id: &str,
        engine: &str,
        model: Option<&str>,
        session_id: Option<&str>,
        duration_ms: u64,
        tokens_in: u64,
        tokens_out: u64,
    ) -> io::Result<()> {
        self.append_entry(&DiagnosticsEntry {
            timestamp: Timestamp::now().to_string(),
            level: "info".to_owned(),
            event: "run.complete".to_owned(),
            run_id: run_id.to_owned(),
            engine: Some(engine.to_owned()),
            model: model.map(str::to_owned),
            session_id: session_id.map(str::to_owned),
            message: format!(
                "run completed in {duration_ms}ms (tokens_in={tokens_in}, tokens_out={tokens_out})"
            ),
            duration_ms: Some(duration_ms),
            tokens_in: Some(tokens_in),
            tokens_out: Some(tokens_out),
            exit_code: None,
        })
    }

    fn ensure_safe_parent_dir(&self) -> io::Result<()> {
        if let Some(parent) = self.log_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let mut cursor = PathBuf::new();
            for comp in parent.components() {
                cursor.push(comp.as_os_str());
                if matches!(comp, Component::Normal(_)) {
                    create_dir_if_missing_no_symlink(&cursor)?;
                }
            }
        }
        reject_if_symlink(&self.log_path)
    }

    fn rotate_locked(&self) -> io::Result<()> {
        reject_if_symlink(&self.log_path)?;

        if self.max_backups == 0 {
            return truncate_log_in_place(&self.log_path);
        }

        for idx in 1..=self.max_backups {
            let candidate = backup_path(&self.log_path, idx);
            reject_if_symlink(&candidate)?;
        }

        let oldest = backup_path(&self.log_path, self.max_backups);
        if path_exists_no_follow(&oldest)? {
            fs::remove_file(&oldest)?;
        }

        for idx in (1..self.max_backups).rev() {
            let src = backup_path(&self.log_path, idx);
            let dst = backup_path(&self.log_path, idx + 1);
            if path_exists_no_follow(&src)? {
                fs::rename(&src, &dst)?;
            }
        }

        if path_exists_no_follow(&self.log_path)? {
            let first_backup = backup_path(&self.log_path, 1);
            fs::rename(&self.log_path, &first_backup)?;
        }

        Ok(())
    }
}

/// Redacts secrets, API keys, authorization tokens, `URL` userinfo credentials,
/// and sensitive key-value assignments from `input` while preserving ordinary
/// diagnostic text.
///
/// Also normalizes Unicode en/em dashes (`U+2013`, `U+2014`) to `ASCII` `'-'`.
pub fn redact_secrets(input: &str) -> String {
    let normalized = strip_fancy_dashes(input);
    let after_url = redact_url_userinfo(&normalized);
    let after_kv = redact_key_value_pairs(&after_url);
    let after_auth = redact_auth_schemes(&after_kv);
    redact_prefixed_tokens(&after_auth)
}

/// Reads up to `limit` most recent non-empty lines from `path` in chronological
/// order (oldest-to-newest of the returned tail).
///
/// Returns an empty `Vec` when `limit == 0`, the file does not exist, any
/// ancestor directory is a symlink, or `path` is a symlink or non-regular file.
pub fn read_recent_log_lines(path: &Path, limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }

    if reject_ancestor_symlinks(path).is_err() {
        return Vec::new();
    }

    let Ok(meta) = fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Vec::new();
    }

    let Ok(mut file) = open_readonly_no_follow(path) else {
        return Vec::new();
    };

    let Ok(opened_meta) = file.metadata() else {
        return Vec::new();
    };
    if !opened_meta.file_type().is_file() {
        return Vec::new();
    }

    let file_len = opened_meta.len();
    let offset = if file_len > MAX_TAIL_READ_BYTES {
        let raw_offset = file_len.saturating_sub(MAX_TAIL_READ_BYTES);
        let seek_pos = raw_offset.saturating_sub(1);
        if file.seek(SeekFrom::Start(seek_pos)).is_err() {
            return Vec::new();
        }
        raw_offset
    } else {
        0
    };

    let read_cap = if offset > 0 {
        MAX_TAIL_READ_BYTES.saturating_add(1)
    } else {
        MAX_TAIL_READ_BYTES
    };
    let mut reader = BufReader::new(file.take(read_cap));
    let mut raw_buf = Vec::new();

    // Discard any partial leading line created by seeking into the middle of the file.
    // Seeking to `offset - 1` ensures that if a line starts exactly at `offset`,
    // the byte at `offset - 1` is `\n` and only that delimiter is discarded.
    if offset > 0 && reader.read_until(b'\n', &mut raw_buf).is_err() {
        return Vec::new();
    }

    let mut ring: VecDeque<String> = VecDeque::with_capacity(limit.min(1024));
    loop {
        raw_buf.clear();
        let Ok(bytes_read) = reader.read_until(b'\n', &mut raw_buf) else {
            break;
        };
        if bytes_read == 0 {
            break;
        }
        let decoded = String::from_utf8_lossy(&raw_buf);
        let line = decoded.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() {
            continue;
        }
        if ring.len() == limit {
            ring.pop_front();
        }
        ring.push_back(line.to_owned());
    }

    ring.into_iter().collect()
}

#[cfg(unix)]
struct FileLockGuard {
    file: File,
}

#[cfg(unix)]
impl FileLockGuard {
    fn lock_exclusive(lock_path: &Path) -> io::Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::io::AsRawFd;

        reject_if_symlink(lock_path)?;
        let mut opts = OpenOptions::new();
        opts.create(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW);

        let file = opts
            .open(lock_path)
            .map_err(|err| map_symlink_open_err(lock_path, err))?;
        let fd = file.as_raw_fd();
        loop {
            // SAFETY: `fd` is a valid open descriptor owned by `file`, and
            // `LOCK_EX` is a valid `flock(2)` operation.
            let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
            if rc == 0 {
                return Ok(Self { file });
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }
}

#[cfg(unix)]
impl Drop for FileLockGuard {
    fn drop(&mut self) {
        use std::os::unix::io::AsRawFd;

        let fd = self.file.as_raw_fd();
        // SAFETY: `fd` remains open until `self.file` drops after this `Drop` body.
        let _ = unsafe { libc::flock(fd, libc::LOCK_UN) };
    }
}

#[cfg(unix)]
fn lock_path_for(log_path: &Path) -> PathBuf {
    let mut lock_name = OsString::from(".");
    if let Some(name) = log_path.file_name() {
        lock_name.push(name);
    } else {
        lock_name.push("studio.log");
    }
    lock_name.push(".lock");

    if let Some(parent) = log_path.parent()
        && !parent.as_os_str().is_empty()
    {
        parent.join(lock_name)
    } else {
        PathBuf::from(lock_name)
    }
}

fn backup_path(log_path: &Path, index: usize) -> PathBuf {
    let mut os = log_path.as_os_str().to_os_string();
    os.push(format!(".{index}"));
    PathBuf::from(os)
}

fn is_os_root_symlink(path: &Path) -> bool {
    matches!(
        path.to_str(),
        Some("/home" | "/var/run" | "/tmp" | "/var/tmp" | "/var/lock")
    )
}

fn symlink_denied(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("refusing symlink diagnostics path: {}", path.display()),
    )
}

fn reject_if_symlink(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                Err(symlink_denied(path))
            } else {
                Ok(())
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn path_exists_no_follow(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn reject_ancestor_symlinks(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let mut cursor = PathBuf::new();
        for comp in parent.components() {
            cursor.push(comp.as_os_str());
            if matches!(comp, Component::Normal(_)) && !is_os_root_symlink(&cursor) {
                reject_if_symlink(&cursor)?;
            }
        }
    }
    Ok(())
}

fn create_dir_if_missing_no_symlink(dir: &Path) -> io::Result<()> {
    if is_os_root_symlink(dir) {
        let meta = fs::metadata(dir)?;
        if meta.is_dir() {
            return Ok(());
        }
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("expected directory at {}", dir.display()),
        ));
    }

    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(symlink_denied(dir));
            }
            if !meta.file_type().is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("expected directory at {}", dir.display()),
                ));
            }
            return Ok(());
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    match fs::create_dir(dir) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(dir)?;
            if meta.file_type().is_symlink() {
                return Err(symlink_denied(dir));
            }
            if !meta.file_type().is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("expected directory at {}", dir.display()),
                ));
            }
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn map_symlink_open_err(path: &Path, err: io::Error) -> io::Error {
    #[cfg(unix)]
    if err.raw_os_error() == Some(libc::ELOOP) {
        return symlink_denied(path);
    }
    let _ = path;
    err
}

fn open_log_for_append(path: &Path) -> io::Result<File> {
    reject_if_symlink(path)?;
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path)
        .map_err(|err| map_symlink_open_err(path, err))
}

fn truncate_log_in_place(path: &Path) -> io::Result<()> {
    reject_if_symlink(path)?;
    if !path_exists_no_follow(path)? {
        return Ok(());
    }
    let mut opts = OpenOptions::new();
    opts.write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let _file = opts
        .open(path)
        .map_err(|err| map_symlink_open_err(path, err))?;
    Ok(())
}

fn open_readonly_no_follow(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path)
        .map_err(|err| map_symlink_open_err(path, err))
}

fn strip_fancy_dashes(input: &str) -> String {
    if !input.contains(['\u{2013}', '\u{2014}']) {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch == '\u{2013}' || ch == '\u{2014}' {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out
}

fn advance_one_char(s: &str, idx: usize) -> usize {
    s[idx..]
        .chars()
        .next()
        .map_or(s.len(), |ch| idx + ch.len_utf8())
}

fn is_key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_unquoted_value_stop(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(b, b',' | b';' | b'&' | b')' | b']' | b'}' | b'"' | b'\'')
}

fn is_url_authority_stop(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'/' | b'?' | b'#' | b'"' | b'\'' | b'<' | b'>' | b',' | b';' | b')' | b'}' | b'\\'
        )
}

fn redact_url_userinfo(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last_copied = 0usize;
    let mut i = 0usize;

    while let Some(rel) = input[i..].find("://") {
        let auth_start = i + rel + 3;
        let mut auth_end = auth_start;
        while auth_end < bytes.len() && !is_url_authority_stop(bytes[auth_end]) {
            auth_end = advance_one_char(input, auth_end);
        }

        let authority = &input[auth_start..auth_end];
        if let Some(at_rel) = authority.rfind('@')
            && at_rel + 1 < authority.len()
        {
            let userinfo = &authority[..at_rel];
            if let Some(colon_rel) = userinfo.find(':')
                && colon_rel > 0
                && colon_rel + 1 < userinfo.len()
            {
                let pass_start = auth_start + colon_rel + 1;
                let pass_end = auth_start + at_rel;
                if &input[pass_start..pass_end] != REDACTED_PLACEHOLDER {
                    out.push_str(&input[last_copied..pass_start]);
                    out.push_str(REDACTED_PLACEHOLDER);
                    last_copied = pass_end;
                }
            }
        }

        i = auth_end;
    }

    if last_copied == 0 {
        return input.to_owned();
    }
    out.push_str(&input[last_copied..]);
    out
}

fn normalize_key(key: &str) -> String {
    key.bytes()
        .map(|b| {
            if b == b'-' {
                '_'
            } else {
                char::from(b.to_ascii_lowercase())
            }
        })
        .collect()
}

fn is_auth_header_key(normalized: &str) -> bool {
    matches!(normalized, "authorization" | "proxy_authorization")
}

fn is_sensitive_key(normalized: &str) -> bool {
    if normalized.contains("api_key")
        || normalized.contains("apikey")
        || normalized.contains("private_key")
        || normalized.contains("access_key")
        || normalized.contains("signing_key")
        || normalized.contains("client_secret")
        || normalized.contains("secret")
        || normalized.contains("password")
        || normalized.contains("passwd")
        || normalized.contains("authorization")
        || normalized.contains("cookie")
        || normalized.contains("credential")
    {
        return true;
    }

    let has_token_segment = normalized.split('_').any(|seg| seg.ends_with("token"));
    if !has_token_segment {
        return false;
    }

    let is_metric_key = normalized.split('_').any(|seg| {
        matches!(
            seg,
            "count" | "limit" | "usage" | "budget" | "rate" | "in" | "out" | "total" | "max" | "min"
        )
    });
    !is_metric_key
}

fn starts_with_ascii_ci(haystack: &str, needle: &str) -> bool {
    haystack
        .get(..needle.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle))
}

fn is_parameterized_auth_scheme(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case("digest")
        || scheme.eq_ignore_ascii_case("oauth")
        || scheme.eq_ignore_ascii_case("hawk")
        || scheme.eq_ignore_ascii_case("hoba")
        || scheme.eq_ignore_ascii_case("mutual")
        || scheme.eq_ignore_ascii_case("vapid")
        || starts_with_ascii_ci(scheme, "aws4-")
        || starts_with_ascii_ci(scheme, "scram-")
}

fn is_known_auth_scheme(scheme: &str) -> bool {
    is_parameterized_auth_scheme(scheme)
        || scheme.eq_ignore_ascii_case("bearer")
        || scheme.eq_ignore_ascii_case("basic")
        || scheme.eq_ignore_ascii_case("token")
        || scheme.eq_ignore_ascii_case("apikey")
        || scheme.eq_ignore_ascii_case("api-key")
        || scheme.eq_ignore_ascii_case("api_key")
        || scheme.eq_ignore_ascii_case("bot")
        || scheme.eq_ignore_ascii_case("negotiate")
        || scheme.eq_ignore_ascii_case("ntlm")
        || scheme.eq_ignore_ascii_case("dpop")
        || scheme.eq_ignore_ascii_case("hmac")
        || scheme.eq_ignore_ascii_case("mac")
        || scheme.eq_ignore_ascii_case("jwt")
        || scheme.eq_ignore_ascii_case("session")
        || scheme.eq_ignore_ascii_case("key")
}

fn looks_like_key_value_assignment(token: &str) -> bool {
    let Some((lhs, rhs)) = token.split_once('=') else {
        return false;
    };
    !lhs.is_empty()
        && !rhs.is_empty()
        && lhs.bytes().all(is_key_char)
        && rhs.bytes().any(|b| b != b'=')
}

fn consume_parameterized_auth_params(input: &str, start: usize) -> usize {
    let bytes = input.as_bytes();
    let mut pos = start;

    loop {
        let item_start = pos;
        while pos < bytes.len() {
            let cur = bytes[pos];
            if matches!(cur, b'"' | b'\'') {
                let quote = cur;
                pos += 1;
                while pos < bytes.len() {
                    let qcur = bytes[pos];
                    if qcur == b'\\' && pos + 1 < bytes.len() {
                        pos = advance_one_char(input, pos + 1);
                        continue;
                    }
                    if qcur == quote {
                        pos += 1;
                        break;
                    }
                    if matches!(qcur, b'\n' | b'\r') {
                        break;
                    }
                    pos = advance_one_char(input, pos);
                }
                continue;
            }
            if cur.is_ascii_whitespace() || matches!(cur, b',' | b';' | b')' | b']' | b'}') {
                break;
            }
            pos = advance_one_char(input, pos);
        }

        if pos == item_start {
            return pos;
        }

        let after_item = pos;
        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
            pos += 1;
        }
        if pos < bytes.len() && bytes[pos] == b',' {
            pos += 1;
            while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
                pos += 1;
            }
            if pos < bytes.len()
                && !matches!(bytes[pos], b'\n' | b'\r' | b';' | b')' | b']' | b'}')
            {
                continue;
            }
        }
        return after_item;
    }
}

fn consume_auth_header_value(input: &str, val_start: usize) -> usize {
    let bytes = input.as_bytes();
    let mut first_end = val_start;
    while first_end < bytes.len() && !is_unquoted_value_stop(bytes[first_end]) {
        first_end = advance_one_char(input, first_end);
    }
    if first_end == val_start {
        return val_start;
    }

    let first_tok = &input[val_start..first_end];
    let is_scheme_shape = first_tok.len() <= 32
        && first_tok.as_bytes()[0].is_ascii_alphabetic()
        && first_tok
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if !is_scheme_shape {
        return first_end;
    }

    let mut after_scheme = first_end;
    while after_scheme < bytes.len() && matches!(bytes[after_scheme], b' ' | b'\t') {
        after_scheme += 1;
    }
    if after_scheme == first_end || after_scheme >= bytes.len() {
        return first_end;
    }

    if is_parameterized_auth_scheme(first_tok) {
        let params_end = consume_parameterized_auth_params(input, after_scheme);
        return if params_end > after_scheme {
            params_end
        } else {
            first_end
        };
    }

    if matches!(bytes[after_scheme], b'"' | b'\'') {
        let quote = bytes[after_scheme];
        let mut scan = after_scheme + 1;
        while scan < bytes.len() {
            let cur = bytes[scan];
            if cur == b'\\' && scan + 1 < bytes.len() {
                scan = advance_one_char(input, scan + 1);
                continue;
            }
            if cur == quote {
                return scan + 1;
            }
            if matches!(cur, b'\n' | b'\r') {
                return scan;
            }
            scan = advance_one_char(input, scan);
        }
        return scan;
    }

    let mut tok_end = after_scheme;
    while tok_end < bytes.len() && !is_unquoted_value_stop(bytes[tok_end]) {
        tok_end = advance_one_char(input, tok_end);
    }
    if tok_end == after_scheme {
        return first_end;
    }

    let next_tok = &input[after_scheme..tok_end];
    if is_known_auth_scheme(first_tok) || !looks_like_key_value_assignment(next_tok) {
        tok_end
    } else {
        first_end
    }
}

fn redact_key_value_pairs(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last_copied = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if !b.is_ascii_alphabetic() {
            i = advance_one_char(input, i);
            continue;
        }
        if i > 0 && is_key_char(bytes[i - 1]) {
            i += 1;
            continue;
        }

        let key_start = i;
        let mut key_end = i;
        while key_end < bytes.len() && is_key_char(bytes[key_end]) {
            key_end += 1;
        }
        let key = &input[key_start..key_end];
        let is_query_key = key.eq_ignore_ascii_case("key")
            && key_start > 0
            && matches!(bytes[key_start - 1], b'?' | b'&');
        let normalized = if is_query_key {
            String::new()
        } else {
            let norm = normalize_key(key);
            if !is_sensitive_key(&norm) {
                i = key_end;
                continue;
            }
            norm
        };

        let opened_quote = key_start
            .checked_sub(1)
            .map(|idx| bytes[idx])
            .filter(|b| matches!(b, b'"' | b'\''));

        let mut pos = key_end;
        if let Some(quote) = opened_quote {
            if pos + 1 < bytes.len() && bytes[pos] == b'\\' && bytes[pos + 1] == quote {
                pos += 2;
            } else if pos < bytes.len() && bytes[pos] == quote {
                pos += 1;
            }
        }

        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
            pos += 1;
        }
        let Some(&sep) = bytes.get(pos) else {
            i = key_end;
            continue;
        };
        let valid_sep = if is_query_key {
            sep == b'='
        } else {
            matches!(sep, b'=' | b':')
        };
        if !valid_sep {
            i = key_end;
            continue;
        }
        pos += 1;

        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }

        let val_start = pos;
        if val_start + 1 < bytes.len()
            && bytes[val_start] == b'\\'
            && matches!(bytes[val_start + 1], b'"' | b'\'')
        {
            let quote = bytes[val_start + 1];
            let content_start = val_start + 2;
            let mut scan = content_start;
            let mut close_start = bytes.len();
            let mut closing_len = 0usize;

            while scan < bytes.len() {
                let cur = bytes[scan];
                if matches!(cur, b'\n' | b'\r') {
                    close_start = scan;
                    break;
                }
                if cur == b'\\' {
                    let mut bs_count = 0usize;
                    while scan + bs_count < bytes.len() && bytes[scan + bs_count] == b'\\' {
                        bs_count += 1;
                    }
                    if scan + bs_count < bytes.len() && bytes[scan + bs_count] == quote {
                        match bs_count % 4 {
                            1 => {
                                close_start = scan + bs_count - 1;
                                closing_len = 2;
                                break;
                            }
                            3 => {
                                scan += bs_count + 1;
                                continue;
                            }
                            _ => {
                                close_start = scan + bs_count;
                                break;
                            }
                        }
                    }
                    scan += bs_count;
                    continue;
                }
                if cur == quote {
                    close_start = scan;
                    break;
                }
                scan = advance_one_char(input, scan);
            }

            let inner = &input[content_start..close_start];
            if !inner.is_empty() && inner != REDACTED_PLACEHOLDER {
                out.push_str(&input[last_copied..content_start]);
                out.push_str(REDACTED_PLACEHOLDER);
                if closing_len == 2 {
                    out.push('\\');
                    out.push(char::from(quote));
                    last_copied = close_start + 2;
                    i = last_copied;
                } else {
                    last_copied = close_start;
                    i = close_start;
                }
            } else {
                i = close_start + closing_len;
            }
            continue;
        }

        if matches!(bytes[val_start], b'"' | b'\'') {
            let quote = bytes[val_start];
            let mut scan = val_start + 1;
            while scan < bytes.len() {
                let cur = bytes[scan];
                if cur == b'\\' && scan + 1 < bytes.len() {
                    scan = advance_one_char(input, scan + 1);
                    continue;
                }
                if cur == quote || cur == b'\n' || cur == b'\r' {
                    break;
                }
                scan = advance_one_char(input, scan);
            }
            let inner = &input[val_start + 1..scan];
            if !inner.is_empty() && inner != REDACTED_PLACEHOLDER {
                out.push_str(&input[last_copied..=val_start]);
                out.push_str(REDACTED_PLACEHOLDER);
                if scan < bytes.len() && bytes[scan] == quote {
                    out.push(char::from(quote));
                    last_copied = scan + 1;
                    i = scan + 1;
                } else {
                    last_copied = scan;
                    i = scan;
                }
            } else {
                i = if scan < bytes.len() && bytes[scan] == quote {
                    scan + 1
                } else {
                    scan
                };
            }
            continue;
        }

        if input[val_start..].starts_with(REDACTED_PLACEHOLDER) {
            i = val_start + REDACTED_PLACEHOLDER.len();
            continue;
        }

        let val_end = if is_auth_header_key(&normalized) {
            consume_auth_header_value(input, val_start)
        } else if let Some(scheme_len) = match_auth_scheme_prefix(&input[val_start..]) {
            let mut after_scheme = val_start + scheme_len;
            while after_scheme < bytes.len() && matches!(bytes[after_scheme], b' ' | b'\t') {
                after_scheme += 1;
            }
            let mut tok_end = after_scheme;
            while tok_end < bytes.len() && !is_unquoted_value_stop(bytes[tok_end]) {
                tok_end = advance_one_char(input, tok_end);
            }
            if tok_end > after_scheme {
                tok_end
            } else {
                val_start + scheme_len
            }
        } else {
            let mut end = val_start;
            while end < bytes.len() && !is_unquoted_value_stop(bytes[end]) {
                end = advance_one_char(input, end);
            }
            end
        };

        if val_end > val_start {
            out.push_str(&input[last_copied..val_start]);
            out.push_str(REDACTED_PLACEHOLDER);
            last_copied = val_end;
            i = val_end;
        } else {
            i = val_start;
        }
    }

    if last_copied == 0 {
        return input.to_owned();
    }
    out.push_str(&input[last_copied..]);
    out
}

fn match_auth_scheme_prefix(tail: &str) -> Option<usize> {
    for scheme in ["Bearer", "Basic"] {
        if starts_with_ascii_ci(tail, scheme) {
            let rest = &tail[scheme.len()..];
            if rest.starts_with(' ') || rest.starts_with('\t') {
                return Some(scheme.len());
            }
        }
    }
    None
}

fn is_bearer_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+' | b'/' | b'=' | b'~')
}

fn is_basic_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-')
}

fn redact_auth_schemes(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last_copied = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let at_boundary = i == 0 || !is_word_char(bytes[i - 1]);
        if at_boundary && let Some(scheme_len) = match_auth_scheme_prefix(&input[i..]) {
            let is_bearer = scheme_len == "Bearer".len();
            let mut tok_start = i + scheme_len;
            while tok_start < bytes.len() && matches!(bytes[tok_start], b' ' | b'\t') {
                tok_start += 1;
            }

            if input[tok_start..].starts_with(REDACTED_PLACEHOLDER) {
                i = tok_start + REDACTED_PLACEHOLDER.len();
                continue;
            }

            let tok_len = if is_bearer {
                count_matching(&bytes[tok_start..], is_bearer_token_char)
            } else {
                count_matching(&bytes[tok_start..], is_basic_token_char)
            };
            let tok_bytes = &bytes[tok_start..tok_start + tok_len];

            let should_redact = if is_bearer {
                tok_len >= 4
            } else {
                tok_len >= 4
                    && tok_bytes.iter().any(|b| {
                        b.is_ascii_uppercase()
                            || b.is_ascii_digit()
                            || matches!(b, b'+' | b'/' | b'=')
                    })
            };

            if should_redact {
                out.push_str(&input[last_copied..tok_start]);
                out.push_str(REDACTED_PLACEHOLDER);
                last_copied = tok_start + tok_len;
                i = last_copied;
                continue;
            }
        }

        i = advance_one_char(input, i);
    }

    if last_copied == 0 {
        return input.to_owned();
    }
    out.push_str(&input[last_copied..]);
    out
}

fn count_matching(bytes: &[u8], pred: impl Fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|&&b| pred(b)).count()
}

fn match_jwt(tail: &str) -> Option<usize> {
    let rest = tail.strip_prefix("eyJ")?;
    let bytes = rest.as_bytes();

    let header_len = count_matching(bytes, is_key_char);
    if header_len < 10 || bytes.get(header_len) != Some(&b'.') {
        return None;
    }

    let after_first_dot = header_len + 1;
    let payload_len = count_matching(&bytes[after_first_dot..], is_key_char);
    if payload_len < 10 || bytes.get(after_first_dot + payload_len) != Some(&b'.') {
        return None;
    }

    let after_second_dot = after_first_dot + payload_len + 1;
    let sig_len = count_matching(&bytes[after_second_dot..], is_key_char);
    if sig_len < 10 {
        return None;
    }

    Some(3 + after_second_dot + sig_len)
}

fn match_prefixed_secret(tail: &str) -> Option<usize> {
    if let Some(rest) = tail.strip_prefix("sk-ant-") {
        let suffix = count_matching(rest.as_bytes(), is_key_char);
        if suffix >= 8 {
            return Some("sk-ant-".len() + suffix);
        }
    }

    if let Some(rest) = tail.strip_prefix("sk-") {
        let suffix = count_matching(rest.as_bytes(), is_key_char);
        if suffix >= 8 {
            return Some("sk-".len() + suffix);
        }
    }

    if let Some(rest) = tail.strip_prefix("AIza") {
        let suffix = count_matching(rest.as_bytes(), is_key_char);
        if suffix >= 16 {
            return Some("AIza".len() + suffix);
        }
    }

    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
        if let Some(rest) = tail.strip_prefix(prefix) {
            let suffix = count_matching(rest.as_bytes(), |b| b.is_ascii_alphanumeric());
            if suffix >= 16 {
                return Some(prefix.len() + suffix);
            }
        }
    }

    if let Some(rest) = tail.strip_prefix("github_pat_") {
        let suffix = count_matching(rest.as_bytes(), |b| b.is_ascii_alphanumeric() || b == b'_');
        if suffix >= 16 {
            return Some("github_pat_".len() + suffix);
        }
    }

    if let Some(rest) = tail.strip_prefix("xox") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 12
            && matches!(bytes[0], b'b' | b'a' | b'p' | b'r' | b's')
            && bytes[1] == b'-'
        {
            let suffix =
                count_matching(&bytes[2..], |b| b.is_ascii_alphanumeric() || b == b'-');
            if suffix >= 10 {
                return Some(5 + suffix);
            }
        }
    }

    if let Some(rest) = tail.strip_prefix("nvapi-") {
        let suffix = count_matching(rest.as_bytes(), is_key_char);
        if suffix >= 12 {
            return Some("nvapi-".len() + suffix);
        }
    }

    if let Some(rest) = tail.strip_prefix("ya29.") {
        let suffix = count_matching(rest.as_bytes(), |b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
        });
        if suffix >= 16 {
            return Some("ya29.".len() + suffix);
        }
    }

    if tail.starts_with("eyJ") {
        return match_jwt(tail);
    }

    None
}

fn redact_prefixed_tokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last_copied = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let at_boundary = i == 0 || !is_word_char(bytes[i - 1]);
        if at_boundary && let Some(match_len) = match_prefixed_secret(&input[i..]) {
            out.push_str(&input[last_copied..i]);
            out.push_str(REDACTED_PLACEHOLDER);
            last_copied = i + match_len;
            i = last_copied;
            continue;
        }
        i = advance_one_char(input, i);
    }

    if last_copied == 0 {
        return input.to_owned();
    }
    out.push_str(&input[last_copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn vault_path_and_all_six_typed_helpers_produce_valid_jsonl() {
        let dir = tempdir().expect("tempdir");
        let log = StudioDiagnosticsLog::for_vault(dir.path());
        assert_eq!(
            log.log_path(),
            dir.path().join("_system").join("logs").join("studio.log")
        );

        log.log_run_start(
            "run-1",
            "agy",
            Some("gemini-4-neon-high"),
            "Render title intro",
        )
        .expect("log_run_start");
        log.log_run_session("run-1", "agy", Some("gemini-4-neon-high"), "conv-abc-123")
            .expect("log_run_session");
        log.log_run_error(
            "run-1",
            "claude",
            Some("gemini-4-neon-high"),
            Some("conv-abc-123"),
            "process failed",
            Some(2),
        )
        .expect("log_run_error");
        log.log_run_cancel(
            "run-1",
            "codex",
            Some("gemini-4-neon-high"),
            Some("conv-abc-123"),
            "user cancelled run",
        )
        .expect("log_run_cancel");
        log.log_run_disconnect(
            "run-1",
            "agy",
            Some("gemini-4-neon-high"),
            Some("conv-abc-123"),
            "stdout pipe closed early",
        )
        .expect("log_run_disconnect");
        log.log_run_complete(
            "run-1",
            "agy",
            Some("gemini-4-neon-high"),
            Some("conv-abc-123"),
            4250,
            1200,
            340,
        )
        .expect("log_run_complete");

        let lines = read_recent_log_lines(log.log_path(), 20);
        assert_eq!(lines.len(), 6);

        let entries: Vec<DiagnosticsEntry> = lines
            .iter()
            .map(|line| serde_json::from_str(line).expect("valid DiagnosticsEntry JSON"))
            .collect();

        assert_eq!(entries[0].event, "run.start");
        assert_eq!(entries[0].level, "info");
        assert_eq!(entries[0].run_id, "run-1");
        assert_eq!(entries[0].engine.as_deref(), Some("agy"));
        assert_eq!(entries[0].model.as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(entries[0].message, "Render title intro");
        assert_ne!(entries[0].timestamp.len(), 0);

        assert_eq!(entries[1].event, "run.session");
        assert_eq!(entries[1].session_id.as_deref(), Some("conv-abc-123"));

        for entry in &entries[1..] {
            assert_eq!(entry.model.as_deref(), Some("gemini-4-neon-high"));
            assert_eq!(entry.session_id.as_deref(), Some("conv-abc-123"));
        }
        assert_eq!(entries[2].event, "run.error");
        assert_eq!(entries[2].level, "error");
        assert_eq!(entries[2].exit_code, Some(2));

        assert_eq!(entries[3].event, "run.cancel");
        assert_eq!(entries[3].level, "warn");
        assert_eq!(entries[3].message, "user cancelled run");

        assert_eq!(entries[4].event, "run.disconnect");
        assert_eq!(entries[4].level, "warn");
        assert_eq!(entries[4].message, "stdout pipe closed early");

        assert_eq!(entries[5].event, "run.complete");
        assert_eq!(entries[5].level, "info");
        assert_eq!(entries[5].duration_ms, Some(4250));
        assert_eq!(entries[5].tokens_in, Some(1200));
        assert_eq!(entries[5].tokens_out, Some(340));
    }

    #[test]
    fn rotation_caps_active_log_and_keeps_at_most_max_backups() {
        let dir = tempdir().expect("tempdir");
        let log_path = dir.path().join("studio.log");
        let log = StudioDiagnosticsLog::new(log_path.clone(), 512, 3);

        for idx in 0..25 {
            log.log_run_start(
                &format!("run-{idx:02}"),
                "agy",
                Some("gemini-4-neon-high"),
                &format!("Rotating diagnostics entry payload number {idx:02} for size bound test"),
            )
            .expect("append rotating entry");
        }

        let active_meta = fs::metadata(&log_path).expect("active log exists");
        assert!(active_meta.len() <= 512);
        assert!(backup_path(&log_path, 1).exists());
        assert!(backup_path(&log_path, 2).exists());
        assert!(backup_path(&log_path, 3).exists());
        assert!(!backup_path(&log_path, 4).exists());

        let tail = read_recent_log_lines(&log_path, 10);
        assert_ne!(tail.len(), 0);
        let last: DiagnosticsEntry =
            serde_json::from_str(tail.last().expect("at least one line")).expect("valid JSON");
        assert_eq!(last.run_id, "run-24");
    }

    #[test]
    fn rotation_with_zero_backups_truncates_active_log() {
        let dir = tempdir().expect("tempdir");
        let log_path = dir.path().join("studio.log");
        let log = StudioDiagnosticsLog::new(log_path.clone(), 400, 0);

        for idx in 0..8 {
            log.log_run_start(
                &format!("run-{idx}"),
                "codex",
                None,
                "Truncating log entry when zero backups are configured",
            )
            .expect("append entry");
        }

        assert!(log_path.exists());
        assert!(!backup_path(&log_path, 1).exists());
        let active_meta = fs::metadata(&log_path).expect("active metadata");
        assert!(active_meta.len() <= 400);
    }

    #[test]
    fn redact_secrets_masks_tokens_and_kv_while_preserving_ordinary_log_text() {
        let openai_tok = concat!("sk", "-proj-", "AbCdEf1234567890");
        let anthropic_tok = concat!("sk", "-ant-", "api03-XyZ987654321");
        let google_tok = concat!("AI", "za", "SyA1234567890abcdefGH");
        let github_personal_tok = concat!("gh", "p_", "0123456789abcdefGH");
        let github_oauth_tok = concat!("gh", "o_", "0123456789abcdefGH");
        let pat_tok = concat!("github", "_pat_", "0123456789abcdef_XYZ");
        let slack_tok = concat!("xo", "xb-", "1234567890-abcdef");
        let nv_tok = concat!("nv", "api-", "1234567890abcdef");
        let oauth_tok = concat!("ya", "29.", "a0AfH6SMC1234567890abcdef");
        let jwt = concat!(
            "ey",
            "JhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.",
            "ey",
            "JzdWIiOiIxMjM0NTY3ODkwIn0.",
            "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
        );
        let short_jwt_prefix = concat!("ey", "JhbGciOi");
        let short_jwt = concat!(
            "ey",
            "JhbGciOiJIUzI1NiJ9.",
            "ey",
            "JzdWIiOiIxMjM0NTY3OCJ9.",
            "abcdefghijklmno"
        );
        let sample = format!(
            "openai={openai_tok} anthropic={anthropic_tok} \
             google={google_tok} \
             gh={github_personal_tok} \
             gho={github_oauth_tok} \
             pat={pat_tok} \
             slack={slack_tok} \
             nv={nv_tok} \
             oauth={oauth_tok} \
             hdr=Bearer {jwt} \
             basic=Basic dXNlcjpwYXNz \
             API_KEY=supersecret123 \
             password: mypass \
             tokens=42 engine=agy task-1234567890 \
             dash\u{2014}check\u{2013}ok"
        );

        let redacted = redact_secrets(&sample);

        for secret in [
            openai_tok,
            anthropic_tok,
            google_tok,
            github_personal_tok,
            github_oauth_tok,
            pat_tok,
            slack_tok,
            nv_tok,
            oauth_tok,
            jwt,
            "dXNlcjpwYXNz",
            "supersecret123",
            "mypass",
        ] {
            assert!(
                !redacted.contains(secret),
                "secret leaked in redacted output: {secret} -> {redacted}"
            );
        }

        assert!(redacted.contains("[REDACTED]"));
        assert!(redacted.contains("tokens=42"));
        assert!(redacted.contains("engine=agy"));
        assert!(redacted.contains("task-1234567890"));
        assert!(redacted.contains("dash-check-ok"));
        assert!(!redacted.contains('\u{2013}'));
        assert!(!redacted.contains('\u{2014}'));

        // Redaction must be idempotent.
        assert_eq!(redact_secrets(&redacted), redacted);

        // Logged entries on disk must never contain raw secrets.
        let dir = tempdir().expect("tempdir");
        let log = StudioDiagnosticsLog::for_vault(dir.path());
        let err_payload = format!("auth failed: API_KEY=supersecret123 Bearer {short_jwt}");
        log.log_run_error("run-sec", "claude", None, None, &err_payload, Some(1))
            .expect("log redacted error");
        let raw_on_disk = fs::read_to_string(log.log_path()).expect("read log");
        assert!(!raw_on_disk.contains("supersecret123"));
        assert!(!raw_on_disk.contains(short_jwt_prefix));
        assert!(raw_on_disk.contains("[REDACTED]"));
    }

    #[test]
    fn read_recent_log_lines_returns_chronological_tail_and_handles_edge_cases() {
        let dir = tempdir().expect("tempdir");
        let missing = dir.path().join("does-not-exist.log");
        assert_eq!(read_recent_log_lines(&missing, 5).len(), 0);

        let log_path = dir.path().join("tail.log");
        fs::write(
            &log_path,
            "line-1\n\nline-2\r\n   \nline-3\nline-4\nline-5\n",
        )
        .expect("write tail log");

        assert_eq!(read_recent_log_lines(&log_path, 0).len(), 0);
        assert_eq!(
            read_recent_log_lines(&log_path, 3),
            vec![
                "line-3".to_owned(),
                "line-4".to_owned(),
                "line-5".to_owned()
            ]
        );
        assert_eq!(
            read_recent_log_lines(&log_path, 10),
            vec![
                "line-1".to_owned(),
                "line-2".to_owned(),
                "line-3".to_owned(),
                "line-4".to_owned(),
                "line-5".to_owned()
            ]
        );

        #[cfg(unix)]
        {
            let link_path = dir.path().join("tail-link.log");
            std::os::unix::fs::symlink(&log_path, &link_path).expect("create symlink");
            assert_eq!(read_recent_log_lines(&link_path, 5).len(), 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_log_path_and_sets_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().expect("tempdir");
        let external_target = dir.path().join("protected.txt");
        fs::write(&external_target, "do-not-overwrite").expect("write target");

        let symlink_log = dir.path().join("studio.log");
        std::os::unix::fs::symlink(&external_target, &symlink_log).expect("create symlink");

        let log = StudioDiagnosticsLog::new(symlink_log, 4096, 2);
        let err = log
            .log_run_start("run-sym", "agy", None, "attempt symlink write")
            .expect_err("symlink log path must be rejected");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            fs::read_to_string(&external_target).expect("read target"),
            "do-not-overwrite"
        );

        // Verify symlinked ancestor dir under vault_root is also refused.
        let hostile_vault = dir.path().join("hostile-vault");
        let outside_dir = dir.path().join("outside-dir");
        fs::create_dir_all(&hostile_vault).expect("create hostile vault");
        fs::create_dir_all(&outside_dir).expect("create outside dir");
        std::os::unix::fs::symlink(&outside_dir, hostile_vault.join("_system"))
            .expect("create symlinked _system");
        let hostile_log = StudioDiagnosticsLog::for_vault(&hostile_vault);
        let dir_err = hostile_log
            .log_run_start("run-sym-dir", "agy", None, "attempt symlink dir write")
            .expect_err("symlink parent under vault_root must be rejected");
        assert_eq!(dir_err.kind(), io::ErrorKind::PermissionDenied);
        assert!(!outside_dir.join("logs").exists());

        // Verify normal vault log gets owner-only 0o600 permissions.
        let vault_dir = dir.path().join("vault");
        let vault_log = StudioDiagnosticsLog::for_vault(&vault_dir);
        vault_log
            .log_run_start("run-perm", "agy", None, "check file mode")
            .expect("write vault log");
        let mode = fs::metadata(vault_log.log_path())
            .expect("log metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn redact_secrets_covers_auth_schemes_escaped_json_urls_and_extra_keys() {
        let github_user_tok = concat!("gh", "u_", "1234567890abcdef1234");
        let github_server_tok = concat!("gh", "s_", "1234567890abcdef1234");
        let github_refresh_tok = concat!("gh", "r_", "1234567890abcdef1234");
        let sample = format!(
            concat!(
                "Authorization: Token mysecret123 ",
                "Authorization: ApiKey key987 ",
                "Authorization: Bot botsecret456 ",
                "Authorization: Digest username=\"Mufasa\", realm=\"test\", response=\"6629fae49393\" ",
                "Proxy-Authorization: Token proxysecret789, status=407 ",
                r#"\"api_key\":\"supersecret123\" "#,
                r#"\"access_token\": \"esctok999\" "#,
                "https://user:supersecret@api.example.com/v1?key=abc12345&model=gemini ",
                "https://api.example.com/v2?api_key=qsecret77&model=gemini ",
                "https://host:443/path?model=gemini&key=querysecret555&lang=en ",
                "{} {} {} ",
                "private_key=pemdata access_key=awsaccess123 signing_key=signkey987 client_secret=csec555"
            ),
            github_user_tok, github_server_tok, github_refresh_tok
        );

        let redacted = redact_secrets(&sample);

        for secret in [
            "mysecret123",
            "key987",
            "botsecret456",
            "Mufasa",
            "6629fae49393",
            "proxysecret789",
            "supersecret123",
            "esctok999",
            "supersecret",
            "abc12345",
            "qsecret77",
            "querysecret555",
            github_user_tok,
            github_server_tok,
            github_refresh_tok,
            "pemdata",
            "awsaccess123",
            "signkey987",
            "csec555",
        ] {
            assert!(
                !redacted.contains(secret),
                "secret leaked in redacted output: {secret} -> {redacted}"
            );
        }

        assert!(redacted.contains("https://user:[REDACTED]@api.example.com/v1?key=[REDACTED]&model=gemini"));
        assert!(redacted.contains("https://api.example.com/v2?api_key=[REDACTED]&model=gemini"));
        assert!(redacted.contains("https://host:443/path?model=gemini&key=[REDACTED]&lang=en"));
        assert!(redacted.contains("status=407"));
        assert!(redacted.contains(r#"\"api_key\":\"[REDACTED]\""#));
        assert!(redacted.contains(r#"\"access_token\": \"[REDACTED]\""#));

        // Redaction must remain idempotent across all newly covered forms.
        assert_eq!(redact_secrets(&redacted), redacted);

        // Defense in depth: timestamp, level, and event fields are also redacted.
        let dir = tempdir().expect("tempdir");
        let log = StudioDiagnosticsLog::for_vault(dir.path());
        log.append_entry(&DiagnosticsEntry {
            timestamp: "2026-12-14T15:00:00Z?key=tssecret11".to_owned(),
            level: format!("info {github_user_tok}"),
            event: "run.error private_key=evsecret22".to_owned(),
            run_id: "run-def".to_owned(),
            engine: Some("agy".to_owned()),
            model: None,
            session_id: None,
            message: "ok".to_owned(),
            duration_ms: None,
            tokens_in: None,
            tokens_out: None,
            exit_code: None,
        })
        .expect("append entry with secret metadata fields");
        let raw_on_disk = fs::read_to_string(log.log_path()).expect("read log");
        assert!(!raw_on_disk.contains("tssecret11"));
        assert!(!raw_on_disk.contains(github_user_tok));
        assert!(!raw_on_disk.contains("evsecret22"));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_intermediate_ancestor_for_new_and_reader() {
        let dir = tempdir().expect("tempdir");
        let outside_dir = dir.path().join("outside-target");
        fs::create_dir_all(&outside_dir).expect("create outside target");

        let evil_link = dir.path().join("evil_link");
        std::os::unix::fs::symlink(&outside_dir, &evil_link).expect("create evil_link symlink");

        let nested_via_symlink = evil_link.join("sub").join("studio.log");
        let log = StudioDiagnosticsLog::new(nested_via_symlink.clone(), 4096, 2);
        let err = log
            .log_run_start("run-anc", "agy", None, "attempt write via symlink ancestor")
            .expect_err("symlinked intermediate ancestor must be rejected");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(!outside_dir.join("sub").exists());

        // Even when a regular file exists behind the symlinked ancestor, reading must refuse it.
        let real_sub = outside_dir.join("sub");
        fs::create_dir_all(&real_sub).expect("create real sub");
        let real_file = real_sub.join("studio.log");
        fs::write(&real_file, "secret-line-1\nsecret-line-2\n").expect("write real log");

        assert_eq!(read_recent_log_lines(&nested_via_symlink, 10).len(), 0);
        assert_eq!(read_recent_log_lines(&real_file, 10).len(), 2);
    }
}
