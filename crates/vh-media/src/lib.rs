pub mod anti_slideshow;
pub mod cache;
pub mod earshot;
pub mod open_archive;
pub mod pexels;
pub mod qc;
pub mod stream_player;

pub use anti_slideshow::{
    AntiSlideshowConfig, AntiSlideshowReport, FrozenSegment, MotionDiffReport, MotionDiffSample,
    compare_motion_clone, evaluate_anti_slideshow_report, parse_freezedetect_output,
    parse_mpdecimate_static_ratio, parse_ssim_all_values, run_anti_slideshow_gate,
    run_ffmpeg_bounded,
};
pub use earshot::{
    EARSHOT_ALLOWED_EXTENSIONS, EARSHOT_DEFAULT_THREADS, EARSHOT_LICENSE_TAG, EarshotAdapter,
    EarshotArtifact, EarshotDescription, EarshotDoctorReport, parse_describe_output,
    parse_sfx_output,
};
pub use open_archive::{
    ArchiveAssetAttribution, ArchiveRedirectPolicy, OpenArchiveItem, OpenArchiveProvider,
    download_open_archive_asset, fetch_https_checked, is_allowed_archive_host,
    parse_internet_archive_search_json, parse_nasa_search_json, parse_wikimedia_search_json,
    resolve_and_validate_redirect, search_open_archive, validate_open_archive_url,
};
pub use stream_player::{RawBgraFrame, StreamPlayer};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};
use thiserror::Error;
use vh_core::proc::{drain_pipe_bounded, kill_process_group_and_reap};
use vh_core::{ArtifactHash, ConfinedPath, DecodedArtifact};

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("core path/validation error: {0}")]
    Core(#[from] vh_core::CoreError),

    #[error("url or non-local media input refused: {0}")]
    UrlInputRefused(String),

    #[error("symlink input or output refused: {0}")]
    SymlinkRefused(PathBuf),

    #[error("destination already exists (overwrite refused): {0}")]
    TargetExists(PathBuf),

    #[error("ffmpeg/ffprobe failed ({tool}): {stderr}")]
    ToolFailed { tool: String, stderr: String },

    #[error(
        "render guard halted job: available RAM {available_mb} MiB below critical threshold {critical_mb} MiB"
    )]
    MemoryCritical { available_mb: u64, critical_mb: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardConfig {
    pub pause_mb: u64,
    pub critical_mb: u64,
    pub niceness: i32,
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            pause_mb: 2048,
            critical_mb: 1024,
            niceness: 10,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardTelemetry {
    pub available_ram_mb: u64,
    pub total_ram_mb: u64,
    pub pause_mb: u64,
    pub critical_mb: u64,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaDoctorReport {
    pub ffmpeg_ok: bool,
    pub ffprobe_ok: bool,
    pub ffmpeg_version: String,
    pub telemetry: GuardTelemetry,
}

const MAX_PREVIEW_VF_EXTRA_BYTES: usize = 1024;
const PREVIEW_FRAME_TIMEOUT: Duration = Duration::from_secs(15);
const PREVIEW_FRAME_MAX_STDOUT_BYTES: usize = 32 * 1024 * 1024;
const PREVIEW_FRAME_MAX_STDERR_BYTES: usize = 64 * 1024;
const PROBE_AUDIO_TIMEOUT: Duration = Duration::from_secs(15);
const PROBE_AUDIO_MAX_STDOUT_BYTES: usize = 4096;
const PROBE_AUDIO_MAX_STDERR_BYTES: usize = 8192;

const ALLOWED_PREVIEW_VF_FILTERS: &[&str] = &[
    "eq",
    "colorbalance",
    "hflip",
    "vflip",
    "crop",
    "rotate",
    "scale",
    "pad",
    "setsar",
    "transpose",
    "format",
    "vignette",
    "hue",
    "unsharp",
    "boxblur",
    "gblur",
];

pub(crate) fn redact_host_paths(text: &str) -> String {
    let mut out = text.to_owned();
    for env_key in ["HOME", "CLIPNIC_DATA_DIR", "XDG_DATA_HOME"] {
        if let Some(val) = vh_core::compat::var_os(env_key) {
            let raw = val.to_string_lossy();
            if !raw.is_empty() && raw != "/" {
                out = out.replace(raw.as_ref(), "<local>");
            }
            if let Ok(canon) = std::fs::canonicalize(Path::new(raw.as_ref())) {
                let c_str = canon.to_string_lossy();
                if !c_str.is_empty() && c_str != "/" && c_str != raw {
                    out = out.replace(c_str.as_ref(), "<local>");
                }
            }
        }
    }
    for prefix in ["/var/home/", "/home/", "/Users/", "C:\\Users\\"] {
        while let Some(pos) = out.find(prefix) {
            let after_prefix = pos + prefix.len();
            let user_len = out
                .get(after_prefix..)
                .and_then(|s| {
                    s.find([
                        '/', '\\', ' ', '\t', '\r', '\n', '"', '\'', '`', ')', ']', ',', ';', ':',
                    ])
                })
                .unwrap_or_else(|| out.len().saturating_sub(after_prefix));
            let end = (after_prefix + user_len).min(out.len());
            out.replace_range(pos..end, "<local>");
        }
    }
    out
}

/// Validates an optional visual preview `FFmpeg` `-vf` filter prefix against a strict character
/// and filter-name allowlist.
///
/// Returns `Ok(None)` when `vf` is empty or consists only of ASCII spaces, `Ok(Some(trimmed))`
/// when every comma-separated filter is in the safe visual-preview allowlist, or
/// `Err(MediaError::ToolFailed)` otherwise.
pub fn validate_preview_vf_extra(vf: &str) -> Result<Option<&str>, MediaError> {
    if vf.len() > MAX_PREVIEW_VF_EXTRA_BYTES {
        return Err(MediaError::ToolFailed {
            tool: "preview vf_extra".to_owned(),
            stderr: format!(
                "preview filter exceeds maximum length of {MAX_PREVIEW_VF_EXTRA_BYTES} bytes"
            ),
        });
    }
    if !vf.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                '=' | ':' | ',' | '.' | '-' | '+' | '*' | '/' | '(' | ')' | '_' | ' '
            )
    }) {
        return Err(MediaError::ToolFailed {
            tool: "preview vf_extra".to_owned(),
            stderr: "preview filter contains disallowed characters".to_owned(),
        });
    }
    let trimmed = vf.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.contains("..") || trimmed.contains("//") || trimmed.contains("://") {
        return Err(MediaError::ToolFailed {
            tool: "preview vf_extra".to_owned(),
            stderr: "preview filter contains disallowed path or URL sequence".to_owned(),
        });
    }
    for raw_segment in trimmed.split(',') {
        let segment = raw_segment.trim();
        if segment.is_empty() {
            return Err(MediaError::ToolFailed {
                tool: "preview vf_extra".to_owned(),
                stderr: "preview filter contains an empty filter segment".to_owned(),
            });
        }
        let filter_name = if let Some((name, params)) = segment.split_once('=') {
            if params.trim().is_empty() {
                return Err(MediaError::ToolFailed {
                    tool: "preview vf_extra".to_owned(),
                    stderr: "preview filter segment has empty parameter list".to_owned(),
                });
            }
            name.trim()
        } else {
            segment
        };
        if !ALLOWED_PREVIEW_VF_FILTERS.contains(&filter_name) {
            return Err(MediaError::ToolFailed {
                tool: "preview vf_extra".to_owned(),
                stderr: format!(
                    "unsupported preview filter: {}",
                    redact_host_paths(filter_name)
                ),
            });
        }
    }
    Ok(Some(trimmed))
}

pub use vh_core::proc::spawn_media_child;

fn media_output(cmd: &mut Command, tool: &str) -> Result<Output, MediaError> {
    run_tool_bounded(cmd, Duration::from_mins(30), 0, 64 * 1024, tool, &|| false)
}

fn run_tool_bounded(
    cmd: &mut Command,
    timeout: Duration,
    max_stdout_bytes: usize,
    max_stderr_bytes: usize,
    tool: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Output, MediaError> {
    let (status, stdout, stderr) = run_with_reader(
        cmd,
        timeout,
        max_stderr_bytes,
        tool,
        cancelled,
        move |pipe| Ok(drain_pipe_bounded(pipe, max_stdout_bytes)),
    )?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn run_with_reader<T: Send + 'static>(
    cmd: &mut Command,
    timeout: Duration,
    max_stderr_bytes: usize,
    tool: &str,
    cancelled: &dyn Fn() -> bool,
    read_stdout: impl FnOnce(std::process::ChildStdout) -> std::io::Result<T> + Send + 'static,
) -> Result<(std::process::ExitStatus, T, Vec<u8>), MediaError> {
    if cancelled() {
        return Err(MediaError::Io(std::io::ErrorKind::Interrupted.into()));
    }
    let effective_timeout = timeout.max(Duration::from_millis(1));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn_media_child(cmd)?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = std::thread::spawn(move || read_stdout(stdout_pipe.expect("piped stdout")));
    let stderr_handle = std::thread::spawn(move || {
        stderr_pipe.map_or_else(Vec::new, |pipe| drain_pipe_bounded(pipe, max_stderr_bytes))
    });

    let deadline = Instant::now() + effective_timeout;
    let status = loop {
        // Keep the leader unreaped until both pipes close. A descendant can
        // inherit them, and must still be killable at the deadline.
        if stdout_handle.is_finished() && stderr_handle.is_finished() {
            match child.try_wait() {
                Ok(Some(exit_status)) => break exit_status,
                Ok(None) => {}
                Err(err) => {
                    kill_process_group_and_reap(&mut child);
                    drop(stdout_handle);
                    drop(stderr_handle);
                    return Err(MediaError::Io(err));
                }
            }
        }
        let now = Instant::now();
        let stopped = cancelled();
        if stopped || now >= deadline {
            kill_process_group_and_reap(&mut child);
            drop(stdout_handle);
            drop(stderr_handle);
            if stopped {
                return Err(MediaError::Io(std::io::ErrorKind::Interrupted.into()));
            }
            return Err(MediaError::ToolFailed {
                tool: tool.to_owned(),
                stderr: format!("timed out after {}ms", effective_timeout.as_millis()),
            });
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(remaining.min(Duration::from_millis(20)));
    };

    let stdout = stdout_handle
        .join()
        .map_err(|_| std::io::Error::other("stdout reader failed"))??;
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok((status, stdout, stderr))
}

fn is_still_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp"
            )
        })
}

/// Probes whether `path` contains at least one audio stream via bounded-timeout `ffprobe`.
///
/// Returns `false` for URLs, symlinks, still-image extensions (`.png`, `.jpg`, `.jpeg`,
/// `.webp`), missing files, or audio-less media.
pub fn probe_has_audio_stream(path: &Path) -> bool {
    if reject_url_or_symlink(path).is_err() || is_still_image_extension(path) || !path.is_file() {
        return false;
    }
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-select_streams",
        "a",
        "-show_entries",
        "stream=index",
        "-of",
        "csv=p=0",
        "-i",
    ])
    .arg(path);
    match run_tool_bounded(
        &mut cmd,
        PROBE_AUDIO_TIMEOUT,
        PROBE_AUDIO_MAX_STDOUT_BYTES,
        PROBE_AUDIO_MAX_STDERR_BYTES,
        "ffprobe audio",
        &|| false,
    ) {
        Ok(out) => out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty(),
        Err(_) => false,
    }
}

pub fn reject_url_or_symlink(input: &Path) -> Result<(), MediaError> {
    let raw = input.to_string_lossy();
    if raw.chars().any(char::is_control) || raw.contains("://") {
        return Err(MediaError::UrlInputRefused(raw.into_owned()));
    }
    let trimmed = raw.trim_start();
    #[cfg(windows)]
    let first_component = trimmed.split(['/', '\\']).next().unwrap_or("");
    #[cfg(not(windows))]
    let first_component = trimmed.split('/').next().unwrap_or("");

    if first_component.contains(':') {
        #[cfg(windows)]
        let is_windows_drive = {
            let bytes = raw.as_bytes();
            bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'\\' | b'/')
        };
        #[cfg(not(windows))]
        let is_windows_drive = false;

        if !is_windows_drive {
            return Err(MediaError::UrlInputRefused(raw.into_owned()));
        }
    }
    if let Ok(meta) = std::fs::symlink_metadata(input)
        && meta.file_type().is_symlink()
    {
        return Err(MediaError::SymlinkRefused(input.to_path_buf()));
    }
    Ok(())
}

pub fn read_meminfo_mb() -> (u64, u64) {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
        return (0, 0);
    };
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    (avail_kb / 1024, total_kb / 1024)
}

pub fn guard_telemetry(cfg: &GuardConfig) -> GuardTelemetry {
    let (avail, total) = read_meminfo_mb();
    let status = if avail > 0 && avail < cfg.critical_mb {
        "critical"
    } else if avail > 0 && avail < cfg.pause_mb {
        "throttled"
    } else {
        "healthy"
    };
    GuardTelemetry {
        available_ram_mb: avail,
        total_ram_mb: total,
        pause_mb: cfg.pause_mb,
        critical_mb: cfg.critical_mb,
        status: status.to_owned(),
    }
}

fn probe_tool(tool: &str, args: &[&str]) -> Result<Output, MediaError> {
    run_tool_bounded(
        Command::new(tool).args(args),
        Duration::from_millis(850),
        256 * 1024,
        4096,
        tool,
        &|| false,
    )
}

/// Check for an actual GPU, including on hosts with only the driver utilities installed.
pub fn nvidia_gpu_available() -> bool {
    probe_tool("nvidia-smi", &["-L"]).is_ok_and(|out| {
        out.status.success()
            && String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|line| line.starts_with("GPU "))
    })
}

pub fn doctor(cfg: &GuardConfig) -> MediaDoctorReport {
    let ff = probe_tool("ffmpeg", &["-version"]);
    let (ffmpeg_ok, ffmpeg_version) = match ff {
        Ok(o) if o.status.success() => (
            true,
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .unwrap_or("ffmpeg")
                .to_owned(),
        ),
        _ => (false, "missing".to_owned()),
    };
    let ffprobe_ok = probe_tool("ffprobe", &["-version"]).is_ok_and(|o| o.status.success());

    MediaDoctorReport {
        ffmpeg_ok,
        ffprobe_ok,
        ffmpeg_version,
        telemetry: guard_telemetry(cfg),
    }
}

pub fn probe_json(input: &Path) -> Result<String, MediaError> {
    probe_json_cancelable(input, &|| false)
}

pub fn probe_json_cancelable(
    input: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, MediaError> {
    reject_url_or_symlink(input)?;
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-i",
    ])
    .arg(input);
    let out = run_tool_bounded(
        &mut cmd,
        Duration::from_secs(30),
        usize::MAX,
        64 * 1024,
        "ffprobe",
        cancelled,
    )?;
    if !out.status.success() {
        return Err(MediaError::ToolFailed {
            tool: "ffprobe".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn sha256_file(path: &Path) -> Result<ArtifactHash, MediaError> {
    sha256_file_cancelable(path, &|| false)
}

fn sha256_file_cancelable(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<ArtifactHash, MediaError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if cancelled() {
            return Err(MediaError::Io(std::io::ErrorKind::Interrupted.into()));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&digest);
    Ok(ArtifactHash::from_bytes(arr))
}

/// Runs a full `ffmpeg` decode check and SHA-256 hash on a file this suite rendered, returning
/// the `DecodedArtifact` typestate proof required for atomic promotion.
///
/// Contract: any error that ffmpeg reports while it reads and decodes the file refuses it, on
/// every ffmpeg version, and so does a file that ends early. Otherwise ffmpeg conceals the damage
/// and still reports success. Damage that ffmpeg decodes without a word is not noticed: any in a
/// WAV, and small damage in the other formats, most often in VP9.
pub fn verify_full_decode(staging_path: &Path) -> Result<DecodedArtifact, MediaError> {
    verify_full_decode_cancelable(staging_path, &|| false)
}

/// [`verify_full_decode`] that stops when `cancelled` returns true.
pub fn verify_full_decode_cancelable(
    staging_path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<DecodedArtifact, MediaError> {
    decode_and_hash(staging_path, true, cancelled)
}

/// The decode check for files that came from outside: downloads, imported clips, and files that
/// carry a stream copied from one.
///
/// Contract: ffmpeg can open and read the file to its end. Damaged packets are accepted, because
/// ordinary files from outside have them (an MP3 with an `APEv2` or Lyrics3 tag reports one) and
/// still play.
pub fn verify_outside_media(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<DecodedArtifact, MediaError> {
    decode_and_hash(path, false, cancelled)
}

/// Whether `stderr` of an ffmpeg run at `-v error` holds a message of ffmpeg itself, which looks
/// like `[h264 @ 0x55d0] error while decoding`. Other text can come from the system, such as the
/// loader, and says nothing about the file.
fn ffmpeg_reported_an_error(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr)
        .lines()
        .any(|line| line.contains('[') && line.contains(" @ "))
}

fn decode_and_hash(
    staging_path: &Path,
    refuse_damage: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<DecodedArtifact, MediaError> {
    reject_url_or_symlink(staging_path)?;
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error"]);
    if refuse_damage {
        // FFmpeg 6.1 loses the errors of damaged FLAC when it decodes sound in several threads.
        cmd.args(["-xerror", "-threads:a", "1"]);
    }
    cmd.args(["-protocol_whitelist", "file", "-i"])
        .arg(staging_path)
        .args(["-f", "null", "-"]);
    let decode = run_tool_bounded(
        &mut cmd,
        Duration::from_mins(30),
        4096,
        64 * 1024,
        "ffmpeg decode",
        cancelled,
    )?;
    // FFmpeg 6.1 prints the errors and exits with 0, even with `-xerror`. Later versions exit with
    // an error, except for a WebM or MKV that ends early.
    let damaged = refuse_damage && ffmpeg_reported_an_error(&decode.stderr);
    if !decode.status.success() || damaged {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg decode".to_owned(),
            stderr: String::from_utf8_lossy(&decode.stderr).into_owned(),
        });
    }
    let probe = probe_json_cancelable(staging_path, cancelled)?;
    let hash = sha256_file_cancelable(staging_path, cancelled)?;
    Ok(DecodedArtifact::from_verified_decode(
        staging_path.to_path_buf(),
        hash,
        probe,
    ))
}

/// Sync and publish a decoded stage without replacing an existing destination.
#[expect(
    clippy::needless_pass_by_value,
    reason = "DecodedArtifact typestate proof is intentionally consumed on promotion"
)]
pub fn promote_atomic(
    decoded: DecodedArtifact,
    dest: &ConfinedPath,
) -> Result<ArtifactHash, MediaError> {
    let stage = tempfile::TempPath::try_from_path(decoded.staging_path())?;
    if dest.as_path().symlink_metadata().is_ok() {
        return Err(MediaError::TargetExists(dest.as_path().to_path_buf()));
    }
    let staged_file = OpenOptions::new().read(true).open(decoded.staging_path())?;
    staged_file.sync_all()?;
    drop(staged_file);

    if let Err(error) = vh_core::fs::publish_noreplace(&stage, dest.as_path()) {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            return Err(MediaError::TargetExists(dest.as_path().to_owned()));
        }
        return Err(error.into());
    }

    // Best-effort fsync on parent directory.
    if let Some(parent) = dest.as_path().parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }

    let _ = stage.keep();
    Ok(decoded.sha256())
}

/// Guarded trim/transcode into a unique staging file beside `dest`, followed by full decode
/// and atomic promotion.
pub fn guarded_trim_and_promote(
    input: &Path,
    dest: &ConfinedPath,
    start_sec: f64,
    duration_sec: Option<f64>,
    cfg: &GuardConfig,
) -> Result<(ArtifactHash, String), MediaError> {
    reject_url_or_symlink(input)?;
    if dest.as_path().symlink_metadata().is_ok() {
        return Err(MediaError::TargetExists(dest.as_path().to_path_buf()));
    }

    let tel = guard_telemetry(cfg);
    if tel.available_ram_mb > 0 && tel.available_ram_mb < cfg.critical_mb {
        return Err(MediaError::MemoryCritical {
            available_mb: tel.available_ram_mb,
            critical_mb: cfg.critical_mb,
        });
    }

    let parent = dest.as_path().parent().ok_or_else(|| {
        MediaError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    let ext = dest
        .as_path()
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4");
    let staging = tempfile::Builder::new()
        .prefix(".vh-stage-")
        .suffix(&format!(".{ext}"))
        .tempfile_in(parent)?
        .into_temp_path();

    let mut cmd = Command::new("nice");
    cmd.args([
        "-n",
        &cfg.niceness.to_string(),
        "ffmpeg",
        "-y",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
    ]);
    if start_sec > 0.0 {
        cmd.args(["-ss", &format!("{start_sec:.3}")]);
    }
    cmd.arg("-i").arg(input);
    if let Some(dur) = duration_sec {
        cmd.args(["-t", &format!("{dur:.3}")]);
    }
    cmd.args([
        "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "aac",
    ])
    .arg(&staging);

    let out = media_output(&mut cmd, "ffmpeg trim")?;
    if !out.status.success() {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg trim".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }

    let decoded = verify_full_decode(&staging)?;
    staging.keep().map_err(|e| e.error)?;
    let probe = decoded.ffprobe_json().to_owned();
    let hash = promote_atomic(decoded, dest)?;
    Ok((hash, probe))
}

/// Extracts normalized audio amplitude peaks (`0.0..=1.0`) for timeline waveform rendering.
pub fn extract_audio_peaks(input: &Path, buckets: usize) -> Result<Vec<f32>, MediaError> {
    stream_peaks(input, None, buckets.clamp(16, 4096), &|| false)
}

// Only EOF determines the actual boundaries, even for truncated sources.
// Spill long streams to an anonymous file so exact binning has bounded RAM.
fn read_peaks(mut pipe: impl Read, bins: usize, trimmed: bool) -> std::io::Result<Vec<f32>> {
    use std::io::Seek as _;
    const LIMIT: u64 = 1024 * 1024;
    // Roll once explicitly. On failure the spool retains its in-memory prefix.
    let mut samples = tempfile::spooled_tempfile(usize::MAX);
    let mut bytes = std::io::copy(&mut pipe.by_ref().take(LIMIT), &mut samples)?;
    if bytes == LIMIT {
        let _ = samples.roll();
        bytes += std::io::copy(&mut pipe, &mut samples)?;
    }
    let count = usize::try_from(bytes / 4)
        .map_err(std::io::Error::other)?;
    samples.rewind()?;
    let mut peaks = vec![0_f32; bins];
    let mut buf = [0_u8; 16384];
    let mut consumed = 0;
    let mut last = 0_f32;
    for (i, peak) in peaks.iter_mut().enumerate() {
        let end = if trimmed || count >= bins {
            ((i + 1) * count / bins).max(i * count / bins + 1).min(count)
        } else {
            // Preserve zero padding for short full-track waveforms.
            (i + 1).min(count)
        };
        if trimmed && consumed == end {
            *peak = last;
        }
        while consumed < end {
            let n = (end - consumed).min(buf.len() / 4);
            let chunk = &mut buf[..n * 4];
            samples.read_exact(chunk)?;
            for &bytes in chunk.as_chunks::<4>().0 {
                // max ignores NaN, so clamp only after taking the maximum.
                *peak = peak.max(f32::from_le_bytes(bytes).abs());
            }
            consumed += n;
        }
        *peak = peak.min(1.);
        last = *peak;
    }
    Ok(peaks)
}

fn stream_peaks(
    input: &Path,
    trim: Option<(f64, f64)>,
    bins: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<f32>, MediaError> {
    reject_url_or_symlink(input)?;
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-v", "error", "-protocol_whitelist", "file"]);
    if let Some((start, end)) = trim {
        let start = start.max(0.);
        let dur = (end - start).max(0.05);
        cmd.args(["-ss", &format!("{start:.3}"), "-t", &format!("{dur:.3}")]);
    }
    cmd.arg("-i")
        .arg(input)
        .args(["-ac", "1", "-ar", "8000", "-f", "f32le", "pipe:1"]);
    let (status, peaks, stderr) = run_with_reader(
        &mut cmd,
        Duration::from_secs(60),
        PROBE_AUDIO_MAX_STDERR_BYTES,
        "ffmpeg peaks",
        cancelled,
        move |pipe| read_peaks(pipe, bins, trim.is_some()),
    )?;
    if !status.success() {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg peaks".to_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        });
    }
    Ok(peaks)
}

/// Extracts and concatenates proportional `PCM` waveform peaks across a multi-clip timeline,
/// producing exactly `total_bins` normalized amplitude buckets (`0.0..=1.0`).
pub fn extract_stitched_waveform_peaks(
    clips: &[(PathBuf, f64, f64)],
    total_bins: usize,
) -> Vec<f32> {
    extract_stitched_waveform_peaks_cancelable(clips, total_bins, &|| false)
}

/// Returns no peaks when cancelled, including during a decode.
pub fn extract_stitched_waveform_peaks_cancelable(
    clips: &[(PathBuf, f64, f64)],
    total_bins: usize,
    cancelled: &dyn Fn() -> bool,
) -> Vec<f32> {
    if total_bins == 0 {
        return Vec::new();
    }
    if clips.is_empty() {
        return vec![0.0; total_bins];
    }

    let durs: Vec<f64> = clips
        .iter()
        .map(|(_, in_sec, out_sec)| (out_sec - in_sec.max(0.0)).max(0.05))
        .collect();
    let total_dur: f64 = durs.iter().sum::<f64>().max(0.05);

    let mut stitched = Vec::with_capacity(total_bins);
    let mut cum_dur = 0.0_f64;
    let mut prev_bin = 0usize;

    for (idx, ((path, in_sec, out_sec), &dur)) in clips.iter().zip(&durs).enumerate() {
        cum_dur += dur;
        let next_bin = if idx + 1 == clips.len() {
            total_bins
        } else {
            ((cum_dur / total_dur) * (total_bins as f64))
                .round()
                .clamp(0.0, total_bins as f64) as usize
        };
        let bin_count = next_bin.saturating_sub(prev_bin);
        prev_bin = next_bin.max(prev_bin);
        if bin_count == 0 {
            continue;
        }
        let clip_peaks = stream_peaks(path, Some((*in_sec, *out_sec)), bin_count, cancelled)
            .unwrap_or_else(|_| vec![0.0; bin_count]);
        if cancelled() {
            return Vec::new();
        }
        stitched.extend(clip_peaks);
    }

    stitched.resize(total_bins, 0.0);
    stitched
}

/// Extracts a fast scaled PNG preview frame (`max_width` px wide) at `timestamp_ms`,
/// optionally applying a validated visual filter chain `vf_extra` before scaling.
pub fn extract_preview_frame_png_filtered(
    input: &Path,
    timestamp_ms: u64,
    max_width: u32,
    vf_extra: Option<&str>,
) -> Result<Vec<u8>, MediaError> {
    reject_url_or_symlink(input)?;
    let validated_vf = match vf_extra {
        Some(raw) => validate_preview_vf_extra(raw)?,
        None => None,
    };
    let effective_width = max_width.max(2);
    let secs = (timestamp_ms as f64) / 1000.0;
    let scale_vf = format!("scale='min({effective_width},iw)':-2");
    let vf = match validated_vf {
        Some(extra) => format!("{extra},{scale_vf}"),
        None => scale_vf,
    };
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-ss",
        &format!("{secs:.3}"),
        "-i",
    ])
    .arg(input)
    .args([
        "-vf",
        &vf,
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-vcodec",
        "png",
        "pipe:1",
    ]);
    let out = run_tool_bounded(
        &mut cmd,
        PREVIEW_FRAME_TIMEOUT,
        PREVIEW_FRAME_MAX_STDOUT_BYTES,
        PREVIEW_FRAME_MAX_STDERR_BYTES,
        "ffmpeg frame",
        &|| false,
    )?;
    if !out.status.success() {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg frame".to_owned(),
            stderr: redact_host_paths(String::from_utf8_lossy(&out.stderr).trim()),
        });
    }
    Ok(out.stdout)
}

/// Extracts a fast scaled PNG preview frame (`max_width` px wide) at `timestamp_ms`.
pub fn extract_preview_frame_png(
    input: &Path,
    timestamp_ms: u64,
    max_width: u32,
) -> Result<Vec<u8>, MediaError> {
    extract_preview_frame_png_filtered(input, timestamp_ms, max_width, None)
}

/// Probes media duration in milliseconds via `ffprobe`.
pub fn probe_duration_ms(input: &Path) -> Result<u64, MediaError> {
    probe_duration_ms_cancelable(input, &|| false)
}

pub fn probe_duration_ms_cancelable(
    input: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<u64, MediaError> {
    let raw = probe_json_cancelable(input, cancelled)?;
    let val: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| MediaError::ToolFailed {
            tool: "ffprobe json".to_owned(),
            stderr: e.to_string(),
        })?;
    let secs = val
        .pointer("/format/duration")
        .and_then(serde_json::Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    Ok((secs.max(0.0) * 1000.0).round() as u64)
}

/// Checks if `FFmpeg` reports `h264_nvenc` hardware encoding support (NVIDIA GPUs).
pub fn has_nvenc_encoder() -> bool {
    probe_tool("ffmpeg", &["-nostdin", "-hide_banner", "-encoders"]).is_ok_and(|o| {
        o.status.success() && String::from_utf8_lossy(&o.stdout).contains("h264_nvenc")
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FrameCacheKey {
    path: PathBuf,
    file_len: u64,
    modified_ns: u128,
    bucket_ms: u64,
    max_width: u32,
    vf_extra: Option<String>,
}

/// Bounded in-memory LRU cache for scrubbed preview frames keyed by
/// `(path, file_len, modified_ns, bucket_ms, max_width, vf_extra)`.
#[derive(Debug)]
pub struct FramePreviewCache {
    capacity: usize,
    entries: std::collections::VecDeque<(FrameCacheKey, Vec<u8>)>,
}

impl FramePreviewCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(4),
            entries: std::collections::VecDeque::new(),
        }
    }

    pub fn get_or_extract(
        &mut self,
        input: &Path,
        timestamp_ms: u64,
        max_width: u32,
    ) -> Result<Vec<u8>, MediaError> {
        self.get_or_extract_filtered(input, timestamp_ms, max_width, None)
    }

    pub fn get_or_extract_filtered(
        &mut self,
        input: &Path,
        timestamp_ms: u64,
        max_width: u32,
        vf_extra: Option<&str>,
    ) -> Result<Vec<u8>, MediaError> {
        reject_url_or_symlink(input)?;
        let normalized_vf = match vf_extra {
            Some(raw) => validate_preview_vf_extra(raw)?,
            None => None,
        };
        let meta = std::fs::metadata(input)?;
        let file_len = meta.len();
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|ts| ts.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |dur| dur.as_nanos());
        // Bucket to 16ms grid so sub-frame jitter hits memory while consecutive +1f clicks
        // decode distinct frames at the exact requested timestamp.
        let bucket_ms = (timestamp_ms / 16) * 16;
        let key = FrameCacheKey {
            path: input.to_path_buf(),
            file_len,
            modified_ns,
            bucket_ms,
            max_width,
            vf_extra: normalized_vf.map(str::to_owned),
        };
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key)
            && let Some(item) = self.entries.remove(pos)
        {
            let bytes = item.1.clone();
            self.entries.push_back(item);
            return Ok(bytes);
        }
        let bytes =
            extract_preview_frame_png_filtered(input, timestamp_ms, max_width, normalized_vf)?;
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back((key, bytes.clone()));
        Ok(bytes)
    }
}

fn filmstrip_output(cmd: &mut Command, cancelled: &dyn Fn() -> bool) -> Result<Output, MediaError> {
    run_tool_bounded(
        cmd,
        Duration::from_secs(60),
        0,
        PREVIEW_FRAME_MAX_STDERR_BYTES,
        "ffmpeg filmstrip",
        cancelled,
    )
}

/// Extracts `tile_count` evenly spaced PNG filmstrip thumbnails from `[in_sec, out_sec]`
/// scaled to `tile_height` pixels in a single fast `FFmpeg` pass.
pub fn extract_clip_filmstrip(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    tile_count: usize,
    tile_height: u32,
) -> Result<Vec<Vec<u8>>, MediaError> {
    extract_clip_filmstrip_cancelable(path, in_sec, out_sec, tile_count, tile_height, &|| false)
}

/// Cancelling stops the active `FFmpeg` process group, including the single-frame fallback.
pub fn extract_clip_filmstrip_cancelable(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    tile_count: usize,
    tile_height: u32,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Vec<u8>>, MediaError> {
    reject_url_or_symlink(path)?;
    let count = tile_count.clamp(1, 12);
    let height = tile_height.clamp(36, 180);
    let start = in_sec.max(0.0);
    let dur = (out_sec - start).max(0.1);

    let dir = tempfile::Builder::new().prefix("vh-filmstrip-").tempdir()?;
    let tmp_dir = dir.path();
    let pattern = tmp_dir.join("tile-%02d.png");

    let out = filmstrip_output(
        Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-ss",
                &format!("{start:.3}"),
                "-t",
                &format!("{dur:.3}"),
                "-i",
            ])
            .arg(path)
            .args([
                "-vf",
                &format!("fps={count}/{dur:.3},scale=-2:{height}:flags=fast_bilinear"),
                "-frames:v",
                &count.to_string(),
            ])
            .arg(&pattern),
        cancelled,
    )?;

    if !out.status.success() {

        return Err(MediaError::ToolFailed {
            tool: "ffmpeg filmstrip".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }

    let mut tile_paths: Vec<PathBuf> = std::fs::read_dir(tmp_dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("png"))
        .collect();
    tile_paths.sort();

    if tile_paths.is_empty() {
        let fallback = tmp_dir.join("tile-01.png");
        let fb_out = filmstrip_output(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-y",
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "file",
                    "-ss",
                    &format!("{start:.3}"),
                    "-i",
                ])
                .arg(path)
                .args([
                    "-vf",
                    &format!("scale=-2:{height}:flags=fast_bilinear"),
                    "-frames:v",
                    "1",
                ])
                .arg(&fallback),
            cancelled,
        )?;
        if fb_out.status.success() && fallback.is_file() {
            tile_paths.push(fallback);
        }
    }

    let mut tiles = Vec::with_capacity(tile_paths.len());
    for tile_path in tile_paths {
        if let Ok(bytes) = std::fs::read(&tile_path) {
            tiles.push(bytes);
        }
    }

    Ok(tiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_messages_of_ffmpeg_itself_count_as_damage() {
        // FFmpeg 6.1 prints this and exits with 0, also with `-xerror`.
        let said = b"[h264 @ 0x55555bfe3240] error while decoding MB 13 11, bytestream -5\n";
        assert!(ffmpeg_reported_an_error(said));
        assert!(ffmpeg_reported_an_error(b"\x1b[1;31m[aac @ 0x5]\x1b[0m Prediction is not allowed\n"));
        for noise in [
            "",
            "ERROR: ld.so: object 'libx.so' from LD_PRELOAD cannot be preloaded: ignored.\n",
        ] {
            assert!(!ffmpeg_reported_an_error(noise.as_bytes()), "{noise}");
        }
    }

    #[test]
    fn url_inputs_are_refused() {
        for blocked in [
            "https://example.com/v.mp4",
            "  https://example.com/v.mp4",
            "http://example.com/v.mp4",
            "ftp://example.com/v.mp4",
            "tcp://127.0.0.1:9000",
            "udp://239.0.0.1:1234",
            "file:///etc/passwd",
            "file:/etc/passwd",
            "  file:/etc/passwd",
            "subfile:/tmp/a.mp4",
            "  subfile:a.mp4",
            "data:video/mp4;base64,AAAA",
            "crypto:file:/tmp/a.mp4",
            "fd:0",
            "concat:a.mp4|b.mp4",
            "concatf:list.txt",
            "pipe:0",
            "video.mp4\0.jpg",
            "video.mp4\n-i",
            "video.mp4\r",
            "\tsubfile:a.mp4",
            "clip\x1b.mp4",
            "/tmp/prefix/http://evil.example/a.mp4",
        ] {
            assert!(
                matches!(
                    reject_url_or_symlink(Path::new(blocked)),
                    Err(MediaError::UrlInputRefused(_))
                ),
                "expected URL/protocol input to be refused: {blocked:?}"
            );
        }

        #[cfg(not(windows))]
        assert!(matches!(
            reject_url_or_symlink(Path::new("C:\\Users\\alice\\video.mp4")),
            Err(MediaError::UrlInputRefused(_))
        ));

        for allowed in [
            "/var/tmp/clip.mp4",
            "/var/tmp/recording 12:30:00.mp4",
            "./clip_12:30.mp4",
            "clips/clip_12:30.mp4",
            "clip.mp4",
        ] {
            assert!(
                reject_url_or_symlink(Path::new(allowed)).is_ok(),
                "expected local path to be allowed: {allowed:?}"
            );
        }
    }

    #[test]
    fn real_ffmpeg_synthetic_decode_and_atomic_promote() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("src.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1:size=320x180:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(status.success());

        let dest = ConfinedPath::new(tmp.path(), Path::new("promoted.mp4")).expect("confined");
        let (hash, _probe) =
            guarded_trim_and_promote(&src, &dest, 0.0, Some(0.5), &GuardConfig::default())
                .expect("promote");
        assert!(dest.as_path().is_file());
        assert_eq!(sha256_file(dest.as_path()).expect("rehash"), hash);

        // Overwrite attempt must be refused.
        assert!(matches!(
            guarded_trim_and_promote(&src, &dest, 0.0, Some(0.5), &GuardConfig::default()),
            Err(MediaError::TargetExists(_))
        ));

        // Audio peaks and PNG frame extraction work on promoted clip.
        let peaks = extract_audio_peaks(dest.as_path(), 32).expect("peaks");
        assert_eq!(peaks.len(), 32);
        let png = extract_preview_frame_png(dest.as_path(), 100, 1280).expect("frame");
        assert!(png.starts_with(b"\x89PNG"));
    }

    #[test]
    fn filmstrip_and_stream_player_read_frames_and_stop_cleanly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("stream_src.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=2:size=640x360:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(status.success());

        let tiles = extract_clip_filmstrip(&src, 0.0, 2.0, 4, 72).expect("filmstrip");
        assert!((1..=4).contains(&tiles.len()));
        for tile in &tiles {
            assert!(tile.starts_with(b"\x89PNG"));
        }

        let mut player = StreamPlayer::new();
        player
            .start(&src, 0, 1.0, 160, 90, 12)
            .expect("start stream player");
        let mut received = None;
        for _ in 0..40 {
            if let Some(frame) = player.latest_frame() {
                received = Some(frame);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        player.stop();
        let frame = received.expect("expected at least 1 decoded BGRA frame");
        assert_eq!(frame.width, 160);
        assert_eq!(frame.height, 90);
        assert_eq!(frame.bgra.len(), 160 * 90 * 4);

        let stitched =
            extract_stitched_waveform_peaks(&[(src.clone(), 0.0, 1.0), (src, 1.0, 2.0)], 40);
        assert_eq!(stitched.len(), 40);
        assert!(stitched.iter().any(|&v| v > 0.05));
    }

    #[test]
    fn validate_preview_vf_extra_enforces_allowlist_and_character_rules() {
        assert_eq!(validate_preview_vf_extra("").expect("empty"), None);
        assert_eq!(validate_preview_vf_extra("   ").expect("spaces"), None);
        assert_eq!(
            validate_preview_vf_extra("  eq=brightness=0.1:contrast=1.2, hflip  ")
                .expect("valid chain"),
            Some("eq=brightness=0.1:contrast=1.2, hflip")
        );

        for valid in [
            "eq=brightness=0.05:saturation=1.1",
            "colorbalance=rs=0.1:gs=-0.05:bs=0.05",
            "hflip",
            "vflip",
            "crop=iw*0.8:ih*0.8:(iw-ow)/2:(ih-oh)/2",
            "rotate=PI/2",
            "scale=640:-2",
            "pad=1280:720:(ow-iw)/2:(oh-ih)/2",
            "setsar=1",
            "transpose=1",
            "format=yuv420p",
            "vignette=PI/4",
            "hue=h=10:s=1.2",
            "unsharp=5:5:1.0:5:5:0.0",
            "boxblur=2:1",
            "gblur=sigma=1.5",
        ] {
            assert_eq!(
                validate_preview_vf_extra(valid).expect(valid),
                Some(valid),
                "expected valid preview filter: {valid}"
            );
        }

        let too_long = "hflip,".repeat(180);
        assert!(too_long.len() > MAX_PREVIEW_VF_EXTRA_BYTES);
        assert!(validate_preview_vf_extra(&too_long).is_err());

        for rejected in [
            "eq=brightness=0.1;hflip",
            "eq=brightness=0.1\nhflip",
            "eq=brightness=0.1\rhflip",
            "eq=brightness=0.1\0hflip",
            "\n",
            "eq='brightness=0.1'",
            "eq=\"brightness=0.1\"",
            "eq=`id`",
            "eq=$HOME",
            "eq=brightness=0.1\\,hflip",
            "[0:v]hflip[v]",
            "hflip|vflip",
            "hflip&vflip",
            "hflip<vflip",
            "hflip>vflip",
            "scale=100:100/..",
            "scale=100:100//2",
            "scale=http://example.com",
            "movie=evil.mp4",
            "amovie=evil.wav",
            "drawtext=text=hi",
            "lut3d=file=cube.cube",
            "subtitles=a.srt",
            "sendcmd=c=0",
            "eq=brightness=0.1,movie=evil.mp4",
            ",hflip",
            "hflip,",
            "hflip,,vflip",
            "eq=",
            "eq=   ",
        ] {
            assert!(
                validate_preview_vf_extra(rejected).is_err(),
                "expected rejected preview filter: {rejected:?}"
            );
        }
    }

    #[test]
    fn redact_host_paths_scrubs_linux_and_macos_home_prefixes() {
        let sample = "open /var/home/alice/proj/a.mp4 failed; also /home/bob: err, (/Users/carol), 'C:\\Users\\dave\\clip.mp4', `/home/eve`";
        let redacted = redact_host_paths(sample);
        assert!(!redacted.contains("/var/home/alice"));
        assert!(!redacted.contains("/home/bob"));
        assert!(!redacted.contains("/Users/carol"));
        assert!(!redacted.contains("C:\\Users\\dave"));
        assert!(!redacted.contains("/home/eve"));
        assert!(redacted.contains("<local>/proj/a.mp4"));
        assert!(redacted.contains("<local>: err,"));
        assert!(redacted.contains("(<local>),"));
        assert!(redacted.contains("'<local>\\clip.mp4',"));
        assert!(redacted.contains("`<local>`"));
    }

    #[test]
    fn probe_json_handles_leading_dash_filename() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dash_src = tmp.path().join("-leading-dash.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:duration=0.3:size=160x90:rate=24",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&dash_src)
            .status()
            .expect("ffmpeg");
        assert!(status.success());

        let json = probe_json(&dash_src).expect("probe dash-prefixed path");
        assert!(json.contains("\"streams\""));
    }

    #[test]
    fn frame_preview_cache_invalidates_on_in_place_file_replacement() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("rerendered.mp4");

        let s1 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:duration=0.5:size=160x90:rate=24",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg render v1");
        assert!(s1.success());

        let mut cache = FramePreviewCache::new(8);
        let frame_v1 = cache.get_or_extract(&src, 0, 160).expect("extract v1");
        assert!(frame_v1.starts_with(b"\x89PNG"));

        // Brief pause guarantees distinct mtime even if file length happened to match.
        std::thread::sleep(Duration::from_millis(20));

        // Overwrite the exact same path in place with visually distinct content.
        let s2 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=0.5:size=160x90:rate=24",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg render v2");
        assert!(s2.success());

        let frame_v2 = cache.get_or_extract(&src, 0, 160).expect("extract v2");
        assert!(frame_v2.starts_with(b"\x89PNG"));
        assert_ne!(
            frame_v1, frame_v2,
            "in-place file replacement must invalidate FramePreviewCache entry"
        );
    }

    #[test]
    fn frame_preview_cache_steps_distinct_frames_and_separates_filtered_entries() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("step_30fps.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=1.5:size=320x180:rate=30",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(status.success());

        let mut cache = FramePreviewCache::new(16);
        let mut step_frames: Vec<Vec<u8>> = Vec::new();
        for ts_ms in [0u64, 33, 66, 99] {
            let png = cache
                .get_or_extract(&src, ts_ms, 320)
                .expect("extract step frame");
            assert!(png.starts_with(b"\x89PNG"));
            step_frames.push(png);
        }
        // Every consecutive +1f click must decode a distinct frame.
        for pair in step_frames.windows(2) {
            assert_ne!(pair[0], pair[1], "consecutive +1f frames must differ");
        }
        let unique_count: std::collections::HashSet<&[u8]> =
            step_frames.iter().map(Vec::as_slice).collect();
        assert_eq!(unique_count.len(), 4);

        // Filtered vs unfiltered at the same timestamp must stay separate in cache.
        let unfiltered_0 = cache
            .get_or_extract_filtered(&src, 0, 320, None)
            .expect("cached unfiltered");
        assert_eq!(unfiltered_0, step_frames[0]);

        let filtered_0 = cache
            .get_or_extract_filtered(&src, 0, 320, Some("eq=brightness=0.25,hflip"))
            .expect("filtered frame");
        assert!(filtered_0.starts_with(b"\x89PNG"));
        assert_ne!(
            filtered_0, unfiltered_0,
            "filtered frame must differ from unfiltered frame"
        );

        // Re-fetching unfiltered frame must still return the original unfiltered bytes.
        let unfiltered_again = cache
            .get_or_extract(&src, 0, 320)
            .expect("unfiltered after filtered");
        assert_eq!(unfiltered_again, unfiltered_0);

        // Re-fetching filtered frame with extra outer spaces hits the same normalized key.
        let filtered_again = cache
            .get_or_extract_filtered(&src, 0, 320, Some("  eq=brightness=0.25,hflip  "))
            .expect("filtered cached hit");
        assert_eq!(filtered_again, filtered_0);

        // Invalid vf_extra must be rejected before invoking ffmpeg.
        assert!(
            cache
                .get_or_extract_filtered(&src, 0, 320, Some("movie=/etc/passwd"))
                .is_err()
        );
    }

    #[test]
    fn probe_has_audio_stream_distinguishes_audio_silent_png_and_invalid_inputs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let with_audio = tmp.path().join("with_audio.mp4");
        let silent = tmp.path().join("silent.mp4");
        let still_png = tmp.path().join("frame.png");

        let s1 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.5:size=160x90:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.5",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
            ])
            .arg(&with_audio)
            .status()
            .expect("ffmpeg with audio");
        assert!(s1.success());

        let s2 = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.5:size=160x90:rate=24",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
            ])
            .arg(&silent)
            .status()
            .expect("ffmpeg silent");
        assert!(s2.success());

        let png_bytes = extract_preview_frame_png(&with_audio, 0, 160).expect("extract png");
        std::fs::write(&still_png, &png_bytes).expect("write png");

        assert!(probe_has_audio_stream(&with_audio));
        assert!(!probe_has_audio_stream(&silent));
        assert!(!probe_has_audio_stream(&still_png));
        assert!(!probe_has_audio_stream(Path::new(
            "https://example.com/audio.mp4"
        )));
        assert!(!probe_has_audio_stream(&tmp.path().join("missing.mp4")));

        #[cfg(unix)]
        {
            let link_path = tmp.path().join("audio_link.mp4");
            std::os::unix::fs::symlink(&with_audio, &link_path).expect("symlink");
            assert!(!probe_has_audio_stream(&link_path));
        }
    }
}

#[test]
fn w5_read_peaks_split_and_rebin() {
    struct Split(std::io::Cursor<Vec<u8>>);
    impl Read for Split {
        fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(&mut dst[..3])
        }
    }
    let mut samples = vec![0_f32; 10001];
    samples[100] = -0.5;
    samples[8000] = 1.5;
    let bytes = samples.into_iter().flat_map(f32::to_le_bytes).collect();
    assert_eq!(
        read_peaks(Split(std::io::Cursor::new(bytes)), 4, true).unwrap(),
        [0.5, 0., 0., 1.]
    );
}

#[cfg(unix)]
#[cfg(unix)]
#[test]
fn probe_deadline_includes_inherited_output_pipes() {
    let start = Instant::now();
    let result = probe_tool("/bin/sh", &["-c", "sleep 4 & exit 0"]);
    assert!(matches!(result, Err(MediaError::ToolFailed { stderr, .. }) if stderr.contains("timed out")));
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn w5_stream_reader_deadline() {
    let result = run_with_reader(
        Command::new("sleep").arg("5"),
        Duration::from_millis(1),
        1024,
        "decoder",
        &|| false,
        |pipe| read_peaks(pipe, 96, true),
    );
    assert!(
        matches!(result,Err(MediaError::ToolFailed {stderr,..}) if stderr.contains("timed out"))
    );
}

#[test]
fn gap_exact_peaks() {
    let mut seed = 19_u32;
    for n in [10001, 3, 517, 300003] {
        let random: Vec<_> = (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as f32 / u32::MAX as f32
            })
            .collect();
        let mut impulses = vec![0.; n];
        impulses[n / 4] = -0.9;
        if n >= 4 {
            impulses[n / 4 - 1] = 1.3;
        }
        for samples in [impulses, random, vec![f32::NAN; n]] {
            let bytes: Vec<_> = samples.iter().copied().flat_map(f32::to_le_bytes).collect();
            for trimmed in [true, false] {
                let reference: Vec<_> = (0..4)
                    .map(|i| {
                        let (start, end) = if trimmed || n >= 4 {
                            let start = i * n / 4;
                            (start, ((i + 1) * n / 4).max(start + 1))
                        } else {
                            (i.min(n), (i + 1).min(n))
                        };
                        samples[start..end]
                            .iter()
                            .fold(0_f32, |p, x| p.max(x.abs()))
                            .min(1.)
                    })
                    .collect();
                assert_eq!(
                    read_peaks(bytes.as_slice(), 4, trimmed).unwrap(),
                    reference,
                    "n={n} trimmed={trimmed}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn gap_late_render_collision() {
    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path().join("stage");
    std::fs::write(&stage, b"render").unwrap();
    let dest = ConfinedPath::new(dir.path(), Path::new("final")).unwrap();
    let decoded = DecodedArtifact::from_verified_decode(
        stage.clone(),
        sha256_file(&stage).unwrap(),
        String::new(),
    );
    // A dangling link is occupied but passes the old exists() check.
    std::os::unix::fs::symlink("missing", dest.as_path()).unwrap();
    assert!(matches!(
        promote_atomic(decoded, &dest),
        Err(MediaError::TargetExists(_))
    ));
    assert_eq!(
        std::fs::read_link(dest.as_path()).unwrap(),
        Path::new("missing")
    );
}

#[cfg(test)]
mod gap_attack_waveform;

#[test]
fn regression_long_filmstrip() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("colors.mkv");
    assert!(
        Command::new("ffmpeg")
            .stdin(Stdio::null())
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:s=64x64:r=1:d=60[r];color=blue:s=64x64:r=1:d=60[b];[r][b]concat=n=2:v=1:a=0",
                "-c:v",
                "ffv1",
            ])
            .arg(&src)
            .status()
            .unwrap()
            .success()
    );
    let tiles = extract_clip_filmstrip(&src, 0., 120., 6, 64).unwrap();
    assert_eq!(tiles.len(), 6);
    assert!(tiles[0] != tiles[5], "last tile still red");
    assert_eq!(tiles[2], tiles[0]);
    assert_eq!(tiles[3], tiles[5]);
}

#[test]
fn regression_full_waveform_tail() {
    let data: Vec<_> = [0., 0.2, 0., 0.4, 0., 0., -0.9_f32]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    assert_eq!(
        read_peaks(data.as_slice(), 4, false).unwrap(),
        [0., 0.2, 0.4, 0.9]
    );
}

#[cfg(unix)]
#[test]
fn regression_trim_and_qc_stderr() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    if std::env::var_os("VH_TEST_NOISY_FFMPEG").is_none() {
        let tool = tmp.path().join("ffmpeg");
        std::fs::write(&tool, "#!/bin/sh\nprintf '%0131072d' 0 >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
        let probe = tmp.path().join("ffprobe");
        std::fs::write(&probe, "#!/bin/sh\necho '{}'\n").unwrap();
        std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .arg("regression_trim_and_qc_stderr")
                .env("VH_TEST_NOISY_FFMPEG", "1")
                .env("PATH", format!("{}:/usr/bin:/bin", tmp.path().display()))
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let src = tmp.path().join("input.mp4");
    std::fs::write(&src, []).unwrap();
    let dest = ConfinedPath::new(tmp.path(), Path::new("out.mp4")).unwrap();
    let lengths = [
        guarded_trim_and_promote(&src, &dest, 0., None, &GuardConfig::default()).unwrap_err(),
        qc::detect_black_and_frozen_frames(&src).unwrap_err(),
    ]
    .map(|err| match err {
        MediaError::ToolFailed { stderr, .. } => stderr.len(),
        _ => panic!("{err}"),
    });
    assert_eq!(lengths, [65536; 2]);
}
