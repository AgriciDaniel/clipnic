use serde::Deserialize;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const ADAPTER: &str = include_str!("../python/clipnic_words.py");
const SETUP: &str = include_str!("../python/setup.py");
const INSTALL: &str = "Run clipnic install --transcription.";
const OWNER: &str = "Clipnic transcription v1";
const PYTHON: &str = "venv/bin/python";

fn home() -> Option<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub fn directory() -> io::Result<PathBuf> {
    let home = home().ok_or_else(|| io::Error::other("Set HOME for Clipnic transcription"))?;
    std::path::absolute(vh_core::compat::data_root(&home).join("transcribe"))
}

fn executable(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            m.is_file() && m.permissions().mode() & 0o111 != 0
        }
        #[cfg(not(unix))]
        m.is_file()
    })
}

fn find(path: &Path) -> Option<PathBuf> {
    if path.components().count() > 1 {
        return executable(path).then(|| path.to_owned());
    }
    env::split_paths(&env::var_os("PATH")?)
        .map(|dir| dir.join(path))
        .find(|p| executable(p))
}

#[derive(Deserialize)]
struct Manifest {
    gpu: bool,
    files: std::collections::HashMap<PathBuf, u64>,
}

fn owned(root: &Path) -> bool {
    !root.is_symlink() && fs::read_to_string(root.join(".clipnic")).as_deref().ok() == Some(OWNER)
}

fn ready(root: &Path) -> Option<bool> {
    if !owned(root) || !executable(&root.join(PYTHON)) {
        return None;
    }
    let m: Manifest = serde_json::from_slice(&fs::read(root.join("ready.json")).ok()?).ok()?;
    (m.files
        .keys()
        .any(|p| p.extension().is_some_and(|s| s == "onnx"))
        && m.files.iter().all(|(path, size)| {
            *size > 0
                && root
                    .join(path)
                    .metadata()
                    .is_ok_and(|f| f.is_file() && f.len() == *size)
        }))
    .then_some(m.gpu)
}

enum Engine {
    Override(PathBuf),
    Legacy(PathBuf),
    Local(PathBuf, bool),
}

fn resolve() -> Result<Engine, String> {
    if let Some(cmd) = env::var_os("CLIPNIC_TRANSCRIBE_CMD").filter(|s| !s.is_empty()) {
        return find(Path::new(&cmd))
            .map(Engine::Override)
            .ok_or_else(|| format!("Fix or unset CLIPNIC_TRANSCRIBE_CMD. {INSTALL}"));
    }
    if let Ok(root) = directory()
        && let Some(gpu) = ready(&root)
    {
        if find(Path::new("ffmpeg")).is_none() {
            return Err("Install FFmpeg for Clipnic transcription.".into());
        }
        return Ok(Engine::Local(root, gpu));
    }
    if let Some(home) = home() {
        let script = home.join(".claude/skills/video-polish/scripts/polish.sh");
        if executable(&script) {
            return Ok(Engine::Legacy(script));
        }
    }
    Err(format!("No transcription engine found. {INSTALL}"))
}

pub fn doctor() -> (bool, String) {
    match resolve() {
        Ok(Engine::Override(_)) => (true, "Using CLIPNIC_TRANSCRIBE_CMD".into()),
        Ok(Engine::Legacy(_)) => (true, "Using legacy polish.sh".into()),
        Ok(Engine::Local(_, gpu)) => (
            true,
            format!("Clipnic Parakeet ({})", if gpu { "CUDA" } else { "CPU" }),
        ),
        Err(msg) => (false, msg),
    }
}

pub(super) enum Scratch {
    Local(tempfile::TempDir),
    External,
    Legacy,
}

fn script(path: PathBuf, media: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.arg("words").arg(media);
    cmd
}

pub(super) fn command(media: &Path) -> Result<(Command, Scratch), super::TranscriptError> {
    match resolve().map_err(super::TranscriptError::TranscribeFailed)? {
        Engine::Legacy(path) => Ok((script(path, media), Scratch::Legacy)),
        Engine::Override(path) => Ok((script(path, media), Scratch::External)),
        Engine::Local(root, _) => {
            let tmp = tempfile::Builder::new()
                .prefix("clipnic-words-")
                .tempdir()?;
            let mut cmd = Command::new(root.join(PYTHON));
            cmd.args(["-I", "-c", ADAPTER, "run"])
                .arg(root)
                .arg(media)
                .arg(tmp.path());
            Ok((cmd, Scratch::Local(tmp)))
        }
    }
}

pub fn install(progress: impl Fn(&str)) -> io::Result<()> {
    let root = directory()?;
    let parent = root.parent().unwrap();
    fs::create_dir_all(parent)?;
    let _lock = vh_core::fs::FileLock::try_acquire(fs::File::open(parent)?)?;
    if !root.try_exists()? {
        fs::create_dir(&root)?;
        fs::write(root.join(".clipnic"), OWNER)?;
    }
    if !owned(&root)
        || ["venv", "cache", "pip-cache", "ready.tmp"]
            .iter()
            .any(|p| root.join(p).is_symlink())
    {
        return Err(io::Error::other(
            "Refusing to modify an unmanaged transcription directory",
        ));
    }
    if find(Path::new("ffmpeg")).is_none() {
        return Err(io::Error::other("Install FFmpeg first"));
    }
    let python = [
        "python3.12",
        "python3.11",
        "python3.13",
        "python3.10",
        "python3",
    ]
    .iter()
    .find_map(|bin| find(Path::new(bin)))
    .ok_or_else(|| io::Error::other("Install Python 3.12 with venv first"))?;
    if root.join("ready.json").try_exists()? {
        fs::remove_file(root.join("ready.json"))?;
    }
    let log = tempfile::NamedTempFile::new()?;
    let mut cmd = Command::new(python);
    cmd.args(["-I", "-c", SETUP])
        .arg(&root)
        .arg(log.path())
        .arg(ADAPTER);
    let last = std::cell::Cell::new(Instant::now());
    let lines = std::cell::Cell::new(0);
    let update = || {
        let data = fs::read_to_string(log.path()).unwrap_or_default();
        for message in data.lines().skip(lines.get()) {
            progress(message);
        }
        lines.set(data.lines().count());
    };
    let out = super::run_parakeet(&mut cmd, Duration::from_secs(7200), &|| {
        if last.get().elapsed() >= Duration::from_millis(250) {
            update();
            last.set(Instant::now());
        }
        false
    })?;
    update();
    if !out.status.success() || ready(&root).is_none() {
        return Err(io::Error::other(format!(
            "Transcription install failed. Check Python venv and network, then retry. {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    progress("Transcription installed");
    Ok(())
}

pub fn uninstall() -> io::Result<()> {
    let root = directory()?;
    if !root.try_exists()? {
        return Ok(());
    }
    let _lock = vh_core::fs::FileLock::try_acquire(fs::File::open(root.parent().unwrap())?)?;
    if !owned(&root) {
        return Err(io::Error::other("Unmanaged transcription directory"));
    }
    for name in [
        "venv",
        "pip-cache",
        "cache",
        "ready.tmp",
        "ready.json",
        ".clipnic",
    ] {
        let path = root.join(name);
        if path.is_symlink() || path.is_file() {
            fs::remove_file(path)?;
        } else if path.is_dir() {
            fs::remove_dir_all(path)?;
        }
    }
    if root.read_dir()?.next().is_none() {
        fs::remove_dir(root)?;
    }
    Ok(())
}
