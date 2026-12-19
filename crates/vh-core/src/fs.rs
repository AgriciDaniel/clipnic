use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

/// Open a persistent Windows lock file without following reparse points.
#[cfg(windows)]
pub fn open_windows_lock(path: &Path, options: &mut fs::OpenOptions) -> io::Result<File> {
    use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let file = options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("Refusing reparse point for lock file"));
    }
    Ok(file)
}

/// Publish a staged file without replacing a competing destination.
#[cfg(windows)]
pub fn publish_noreplace(stage: &Path, dest: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        units.push(0);
        Ok(units)
    }

    let from = wide(stage)?;
    let to = wide(dest)?;
    // SAFETY: both strings are terminated and live through the call. Neither
    // replacement nor a cross-volume copy is enabled.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Publish a staged file without replacing a competing destination.
#[cfg(target_os = "macos")]
pub fn publish_noreplace(stage: &Path, dest: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;
    let from = CString::new(stage.as_os_str().as_bytes())?;
    let to = CString::new(dest.as_os_str().as_bytes())?;
    // SAFETY: both C strings live through the exclusive rename.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Publish a staged file without replacing a competing destination.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn publish_noreplace(stage: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let from = CString::new(stage.as_os_str().as_bytes())?;
        let to = CString::new(dest.as_os_str().as_bytes())?;
        // SAFETY: both C strings live through the call.
        if unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } == 0
        {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) {
            return Err(error);
        }
    }
    fs::hard_link(stage, dest)?;
    // Publication already succeeded. A cleanup failure must not trigger a retry.
    let _ = fs::remove_file(stage);
    Ok(())
}

/// Sync a complete replacement before publishing it, then sync the directory.
/// Once visible, a directory sync failure is a durability warning.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_checked(path, bytes, |_| Ok(())).inspect_err(crate::failure::save_failed)
}

/// Recheck the destination after syncing the stage and immediately before rename.
pub fn write_atomic_checked<E: From<io::Error>>(
    path: &Path,
    bytes: &[u8],
    check: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<(), E> {
    publish(path, |file| file.write_all(bytes), check)
}

/// Stage large media using the same cleanup and sync policy as small saves.
pub fn copy_atomic(source: &Path, path: &Path) -> io::Result<()> {
    let mut input = File::open(source)?;
    publish(
        path,
        |file| {
            io::copy(&mut input, file)?;
            file.set_permissions(input.metadata()?.permissions())
        },
        |_| Ok(()),
    )
}

fn publish<E: From<io::Error>>(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    check: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<(), E> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent"))?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    #[cfg(not(windows))]
    let directory = File::open(parent)?;
    #[cfg(windows)]
    let directory = {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
        File::options()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(parent)?
    };
    let tmp = parent.join(format!(".vh-{}.tmp", ulid::Ulid::new()));
    finish(
        &directory,
        File::create_new(&tmp)?,
        write,
        || {
            check(path)?;
            Ok(fs::rename(&tmp, path)?)
        },
        || {
            let _ = fs::remove_file(&tmp);
        },
    )
}

fn finish<E: From<io::Error>>(
    directory: &File,
    mut file: File,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    rename: impl FnOnce() -> Result<(), E>,
    cleanup: impl FnOnce(),
) -> Result<(), E> {
    let result = write(&mut file).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = result.map_err(E::from).and_then(|()| rename()) {
        cleanup();
        return Err(error);
    }
    if let Err(error) = sync_directory(directory) {
        // Keep the pinned directory as fallback when there is no configured vault.
        #[cfg(unix)]
        let root = {
            use std::os::fd::AsRawFd as _;
            let base = if cfg!(target_os = "linux") {
                "/proc/self/fd"
            } else {
                "/dev/fd"
            };
            Path::new(base).join(directory.as_raw_fd().to_string())
        };
        #[cfg(not(unix))]
        let root = Path::new(".");
        crate::failure::directory_sync_warning(&root, &error);
    }
    Ok(())
}

fn sync_directory(directory: &File) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_SYNC.replace(false) {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    // Windows cannot flush a read-only directory handle. The stage was synced.
    #[cfg(windows)]
    {
        let _ = directory;
        Ok(())
    }
    #[cfg(not(windows))]
    directory.sync_all()
}

/// Publish a mode 0600 file relative to a pinned directory. Callers validate
/// existing destinations before calling. No parent path is resolved again.
#[cfg(unix)]
pub fn write_private_atomic_at(directory: &File, name: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd as _, FromRawFd as _};
    use std::os::unix::ffi::OsStrExt as _;

    if name.file_name() != Some(name.as_os_str()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let dest = CString::new(name.as_os_str().as_bytes())?;
    let dir = directory.as_raw_fd();
    for _ in 0..16 {
        let tmp = CString::new(format!(".vh-{}.tmp", ulid::Ulid::new()))?;
        // SAFETY: directory and NUL-terminated names live through finish.
        let fd = unsafe {
            libc::openat(
                dir,
                tmp.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if fd < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::AlreadyExists {
                continue;
            }
            return Err(err);
        }
        // SAFETY: openat succeeded and ownership transfers exactly once.
        let file = unsafe { File::from_raw_fd(fd) };
        return finish(
            directory,
            file,
            |file| file.write_all(bytes),
            || {
                // SAFETY: both names are live C strings under the same open directory.
                if unsafe { libc::renameat(dir, tmp.as_ptr(), dir, dest.as_ptr()) } < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            },
            || {
                // SAFETY: remove only the stage created above in the pinned directory.
                unsafe {
                    libc::unlinkat(dir, tmp.as_ptr(), 0);
                }
            },
        );
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_publication_preserves_competing_file_and_stage() -> io::Result<()> {
        let dir = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        fs::create_dir(&dir)?;
        let stage = dir.join("stage");
        let dest = dir.join("dest");
        fs::write(&stage, b"new")?;
        fs::write(&dest, b"existing")?;
        assert!(publish_noreplace(&stage, &dest).is_err());
        assert_eq!(fs::read(&dest)?, b"existing");
        assert_eq!(fs::read(&stage)?, b"new");
        fs::remove_file(&dest)?;
        publish_noreplace(&stage, &dest)?;
        assert!(!stage.exists());
        assert_eq!(fs::read(&dest)?, b"new");
        fs::remove_dir_all(dir)
    }

    #[test]
    fn replaces_an_existing_file_without_truncating_it() -> io::Result<()> {
        let path = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        write_atomic(&path, b"original")?;
        let original = File::open(&path)?;
        write_atomic(&path, b"new")?;
        assert_eq!(fs::read(&path)?, b"new");
        assert_eq!(io::read_to_string(original)?, "original");
        fs::remove_file(path)
    }

    #[test]
    fn failed_rename_leaves_no_temp_file() -> io::Result<()> {
        let dir = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        let target = dir.join("directory");
        fs::create_dir_all(&target)?;
        assert!(write_atomic(&target, b"cannot replace a directory").is_err());
        assert!(target.is_dir());
        let blocked = dir.join("blocked");
        let rejected: io::Result<()> = write_atomic_checked(&blocked, b"blocked", |path| {
            assert_eq!(path, blocked);
            assert_eq!(fs::read_dir(&dir)?.count(), 2);
            Err(io::ErrorKind::PermissionDenied.into())
        });
        assert_eq!(
            rejected.unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(!blocked.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt as _, symlink};

            let pinned = File::open(&target)?;
            let moved = dir.join("moved");
            fs::rename(&target, &moved)?;
            symlink(&dir, &target)?;
            let name = Path::new("brief");
            write_private_atomic_at(&pinned, name, b"private")?;
            assert!(!dir.join(name).exists());
            let saved = moved.join(name);
            assert_eq!(fs::read(&saved)?, b"private");
            assert_eq!(saved.metadata()?.permissions().mode() & 0o777, 0o600);
            assert!(write_private_atomic_at(&pinned, Path::new("../brief"), b"bad").is_err());
            fs::create_dir(moved.join("directory"))?;
            assert!(write_private_atomic_at(&pinned, Path::new("directory"), b"bad").is_err());
            assert_eq!(fs::read_dir(&moved)?.count(), 2);
            fs::remove_file(&target)?;
        }
        let count = fs::read_dir(&dir)?.count();
        fs::remove_dir_all(dir)?;
        assert_eq!(count, 1);
        Ok(())
    }
}

/// Report file size limits through normal I/O errors instead of terminating.
pub fn ignore_file_size_signal() {
    #[cfg(unix)]
    // SAFETY: SIG_IGN is a valid disposition. Called before spawning workers.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
    }
}

#[cfg(all(test, unix))]
#[test]
fn limited_write_cleans_stage() {
    const CHILD: &str = "CLIPNIC_TEST_LIMIT_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "fs::limited_write_cleans_stage"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        return;
    }
    let dir = std::env::temp_dir().join(ulid::Ulid::new().to_string());
    fs::create_dir(&dir).unwrap();
    let source = dir.join("source");
    fs::write(&source, [0; 2048]).unwrap();
    let limit = libc::rlimit {
        rlim_cur: 1024,
        rlim_max: 1024,
    };
    // SAFETY: valid resource and limit, confined to this child process.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_DFL);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit), 0);
    }
    ignore_file_size_signal();
    let vault = dir.join("vault");
    fs::create_dir(&vault).unwrap();
    crate::failure::log_atomic_saves_to(&vault, "app");
    let path = dir.join("original");
    fs::write(&path, "original").unwrap();
    let error = write_atomic(&path, &[0; 2048]).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EFBIG));
    let error = copy_atomic(&source, &path).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EFBIG));
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    let line = fs::read(vault.join("_system/logs/failures.jsonl")).unwrap();
    let entry: serde_json::Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(entry["source"], "app");
    assert_eq!(entry["operation"], "save");
    assert_eq!(entry["errno"], libc::EFBIG);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(test)]
thread_local! { static FAIL_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[test]
fn gap_directory_sync_warning() -> io::Result<()> {
    let dir = std::env::temp_dir().join(ulid::Ulid::new().to_string());
    fs::create_dir(&dir)?;
    FAIL_SYNC.set(true);
    write_atomic(&dir.join("save"), b"new")?;
    assert_eq!(fs::read(dir.join("save"))?, b"new");
    #[cfg(unix)]
    {
        FAIL_SYNC.set(true);
        write_private_atomic_at(&File::open(&dir)?, Path::new("private"), b"secret")?;
        assert_eq!(fs::read(dir.join("private"))?, b"secret");
    }
    let log = fs::read_to_string(dir.join("_system/logs/failures.jsonl"))?;
    assert_eq!(
        log.matches("directory_sync_warning").count(),
        if cfg!(unix) { 2 } else { 1 }
    );
    fs::remove_dir_all(dir)
}

#[cfg(test)]
#[path = "gap_attack_dir_sync.rs"]
mod gap_attack_dir_sync;

/// Exclusive lock released even when another descriptor survives a fork.
pub struct FileLock(File);
impl FileLock {
    pub fn try_acquire(file: File) -> io::Result<Self> {
        file.try_lock()?;
        Ok(Self(file))
    }
}
impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(unix)]
#[test]
fn council_duplicate_descriptor() {
    let dir = std::env::temp_dir();
    let path = dir.join(ulid::Ulid::new().to_string());
    fs::create_dir(&path).unwrap();
    let file = File::open(&path).unwrap();
    let _dup = file.try_clone().unwrap();
    let lock = FileLock::try_acquire(file).unwrap();
    drop(lock);
    let next = File::open(&path).unwrap();
    let result = next.try_lock();
    fs::remove_dir(path).unwrap();
    result.unwrap();
}
