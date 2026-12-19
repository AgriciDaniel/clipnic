//! Best effort diagnostics. Codex RPC failures additionally include a redacted response.
use crate::fs::FileLock;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

const LIMIT: u64 = 256 * 1024;

// These binaries each serve one vault for the lifetime of the process.
// CLI commands already log their result at dispatch.
static SAVE_LOG: OnceLock<(PathBuf, &'static str)> = OnceLock::new();

pub fn log_atomic_saves_to(root: &Path, source: &'static str) {
    let _ = SAVE_LOG.set((root.to_owned(), source));
}

pub(crate) fn save_failed(error: &io::Error) {
    if let Some((root, source)) = SAVE_LOG.get() {
        record(root, source, "save", error.raw_os_error());
    }
}

pub(crate) fn directory_sync_warning(fallback: &Path, error: &io::Error) {
    let (root, source) = SAVE_LOG
        .get()
        .map_or((fallback, "vh-core"), |(root, source)| {
            (root.as_path(), *source)
        });
    record(root, source, "directory_sync_warning", error.raw_os_error());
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
}
