//! Confined `Pexels` stock media search and validated
//! atomic download into project-confined paths.

use crate::{MediaError, sha256_file};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};
use vh_core::proc::{drain_pipe_bounded, kill_process_group_and_reap};
use vh_core::{ArtifactHash, ConfinedPath};

const PEXELS_SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
const PEXELS_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(210);
const PEXELS_MAX_STDOUT_BYTES: usize = 4 * 1024 * 1024;
const PEXELS_MAX_STDERR_BYTES: usize = 256 * 1024;

const PEXELS_SEARCH_PY: &str = r#"import json, os, sys, urllib.parse, urllib.request
api_key = os.environ.get("PEXELS_API_KEY", "").strip()
if not api_key:
    sys.stderr.write("PEXELS_API_KEY is not set\n")
    sys.exit(1)
query = os.environ.get("CLIPNIC_PEXELS_QUERY", "").strip()
media_type = os.environ.get("CLIPNIC_PEXELS_TYPE", "video").strip().lower()
per_page = os.environ.get("CLIPNIC_PEXELS_PER_PAGE", "12").strip()
if media_type == "photo":
    url = "https://api.pexels.com/v1/search?" + urllib.parse.urlencode({"query": query, "per_page": per_page})
else:
    url = "https://api.pexels.com/videos/search?" + urllib.parse.urlencode({"query": query, "per_page": per_page})
req = urllib.request.Request(url, headers={"Authorization": api_key, "User-Agent": "Clipnic/1.0"})
try:
    with urllib.request.urlopen(req, timeout=20) as resp:
        data = json.loads(resp.read().decode("utf-8"))
except Exception as exc:
    sys.stderr.write(f"pexels api request failed: {type(exc).__name__}\n")
    sys.exit(2)
items = []
if media_type == "photo":
    for p in data.get("photos", []):
        src = p.get("src") or {}
        dl = src.get("original") or src.get("large2x") or src.get("large") or ""
        thumb = src.get("medium") or src.get("small") or dl
        creator = p.get("photographer") or "Pexels Creator"
        alt = (p.get("alt") or "").strip() or f"Pexels Photo {p.get('id', '')}"
        items.append({
            "id": str(p.get("id", "")),
            "media_type": "photo",
            "title": alt,
            "creator": creator,
            "source_url": p.get("url") or "",
            "thumbnail_url": thumb,
            "download_url": dl,
            "width": int(p.get("width") or 0),
            "height": int(p.get("height") or 0),
            "duration_sec": None,
            "attribution": f"Photo by {creator} on Pexels",
        })
else:
    for v in data.get("videos", []):
        files = v.get("video_files") or []
        mp4s = [f for f in files if (f.get("file_type") or "").endswith("mp4") and f.get("link")]
        mp4s.sort(key=lambda f: int(f.get("width") or 0), reverse=True)
        chosen = mp4s[0] if mp4s else (files[0] if files else {})
        creator = (v.get("user") or {}).get("name") or "Pexels Creator"
        vid_id = str(v.get("id", ""))
        items.append({
            "id": vid_id,
            "media_type": "video",
            "title": f"Pexels Video {vid_id}",
            "creator": creator,
            "source_url": v.get("url") or "",
            "thumbnail_url": v.get("image") or "",
            "download_url": chosen.get("link") or "",
            "width": int(chosen.get("width") or v.get("width") or 0),
            "height": int(chosen.get("height") or v.get("height") or 0),
            "duration_sec": float(v.get("duration")) if v.get("duration") is not None else None,
            "attribution": f"Video by {creator} on Pexels",
        })
sys.stdout.write(json.dumps(items))
"#;

/// Normalized stock media record returned by `search_pexels`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PexelsItem {
    pub id: String,
    pub media_type: String,
    pub title: String,
    pub creator: String,
    pub source_url: String,
    pub thumbnail_url: String,
    pub download_url: String,
    pub width: u32,
    pub height: u32,
    pub duration_sec: Option<f64>,
    pub attribution: String,
}

/// Strictly validates that `raw` is an `HTTPS` URL pointing to `pexels.com` or `*.pexels.com`,
/// rejecting `HTTP`, userinfo spoofing, arbitrary ports, control characters, and external hosts.
pub fn validate_pexels_url(raw: &str) -> Result<(), MediaError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    let host = if let Some((h, port)) = authority.split_once(':') {
        if port != "443" {
            return Err(MediaError::UrlInputRefused(raw.to_owned()));
        }
        h
    } else {
        authority
    };
    let host_lower = host.to_ascii_lowercase();
    if !host_lower
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    let host_ok = host_lower == "pexels.com"
        || (host_lower.ends_with(".pexels.com")
            && host_lower.len() > ".pexels.com".len()
            && !host_lower.starts_with('.')
            && !host_lower.contains(".."));
    if !host_ok {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    let tail = &rest[authority_end..];
    if !tail.is_empty() && !tail.starts_with('/') {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    Ok(())
}

fn resolve_with_key_bin() -> Option<PathBuf> {
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let candidate = dir.join("with-key");
            if vh_core::proc::executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".local/bin/with-key");
        if vh_core::proc::executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn key_available() -> bool {
    vh_core::api_keys::Provider::Pexels.resolve().is_some() || resolve_with_key_bin().is_some()
}

/// Builds the hardened `curl` argument vector for downloading a validated `Pexels` asset
/// into `staged`, disabling `.curlrc` (`-q`), pinning `HTTPS` across redirects, and capping
/// redirect hops, timeouts, and file size.
pub fn build_pexels_download_curl_args(staged: &Path, download_url: &str) -> Vec<OsString> {
    vec![
        OsString::from("-q"),
        OsString::from("-fsSL"),
        OsString::from("--proto"),
        OsString::from("=https"),
        OsString::from("--proto-redir"),
        OsString::from("=https"),
        OsString::from("--max-redirs"),
        OsString::from("5"),
        OsString::from("--connect-timeout"),
        OsString::from("20"),
        OsString::from("--max-time"),
        OsString::from("180"),
        OsString::from("--max-filesize"),
        OsString::from("629145600"),
        OsString::from("-o"),
        staged.as_os_str().to_os_string(),
        OsString::from("--"),
        OsString::from(download_url),
    ]
}

fn run_command_bounded(
    cmd: &mut Command,
    timeout: Duration,
    tool: &str,
) -> Result<Output, MediaError> {
    let effective_timeout = timeout.max(Duration::from_millis(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = std::thread::spawn(move || {
        stdout_pipe.map_or_else(Vec::new, |pipe| {
            drain_pipe_bounded(pipe, PEXELS_MAX_STDOUT_BYTES)
        })
    });
    let stderr_handle = std::thread::spawn(move || {
        stderr_pipe.map_or_else(Vec::new, |pipe| {
            drain_pipe_bounded(pipe, PEXELS_MAX_STDERR_BYTES)
        })
    });

    let deadline = Instant::now() + effective_timeout;
    let status = loop {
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
        let now = Instant::now();
        if now >= deadline {
            kill_process_group_and_reap(&mut child);
            // Detach reader threads on timeout so grandchildren holding pipe FDs cannot hang us.
            drop(stdout_handle);
            drop(stderr_handle);
            return Err(MediaError::ToolFailed {
                tool: tool.to_owned(),
                stderr: format!("timed out after {}ms", effective_timeout.as_millis()),
            });
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(remaining.min(Duration::from_millis(20)));
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Searches `Pexels` stock videos or photos,
/// passing parameters exclusively through environment variables with zero shell interpolation.
pub fn search_pexels(
    query: &str,
    media_type: &str,
    per_page: u32,
) -> Result<Vec<PexelsItem>, MediaError> {
    let trimmed_query = query.trim();
    if trimmed_query.is_empty() {
        return Err(MediaError::ToolFailed {
            tool: "pexels search".to_owned(),
            stderr: "query must not be empty".to_owned(),
        });
    }
    let normalized_type = match media_type.trim().to_ascii_lowercase().as_str() {
        "photo" | "photos" | "image" => "photo",
        _ => "video",
    };
    let clamped_per_page = per_page.clamp(1, 40);
    let provider = vh_core::api_keys::Provider::Pexels;
    let mut cmd = if let Some(key) = provider.resolve() {
        let mut cmd = Command::new("python3");
        key.inject(&mut cmd, provider);
        cmd
    } else {
        let helper = resolve_with_key_bin().ok_or_else(|| MediaError::ToolFailed {
            tool: "pexels search".to_owned(),
            stderr: "Add your Pexels key in Settings > Tools or set PEXELS_API_KEY".to_owned(),
        })?;
        let mut cmd = Command::new(helper);
        cmd.env_remove(provider.name())
            .args(["-k", provider.name(), "--", "python3"]);
        cmd
    };
    cmd.args(["-c", PEXELS_SEARCH_PY])
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_AI_API_KEY")
        .env("CLIPNIC_PEXELS_QUERY", trimmed_query)
        .env("CLIPNIC_PEXELS_TYPE", normalized_type)
        .env("CLIPNIC_PEXELS_PER_PAGE", clamped_per_page.to_string());

    let out = run_command_bounded(&mut cmd, PEXELS_SEARCH_TIMEOUT, "pexels search")?;

    if !out.status.success() {
        return Err(MediaError::ToolFailed {
            tool: "pexels search".to_owned(),
            stderr: "Pexels search failed. Check your API key and connection.".to_owned(),
        });
    }

    let items: Vec<PexelsItem> =
        serde_json::from_slice(&out.stdout).map_err(|_| MediaError::ToolFailed {
            tool: "pexels search json".to_owned(),
            stderr: "Invalid Pexels response".to_owned(),
        })?;

    Ok(items
        .into_iter()
        .filter(|item| validate_pexels_url(&item.download_url).is_ok())
        .collect())
}

/// Downloads a validated `PexelsItem` into a unique staging file beside `dest`, computes its
/// `SHA-256` hash, and promotes it atomically to `dest` without overwriting existing files.
pub fn download_pexels_to_confined(
    item: &PexelsItem,
    dest: &ConfinedPath,
) -> Result<ArtifactHash, MediaError> {
    validate_pexels_url(&item.download_url)?;
    if dest.as_path().exists() {
        return Err(MediaError::TargetExists(dest.as_path().to_path_buf()));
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
        .unwrap_or("bin");
    let staged = parent.join(format!(".vh-stage-pexels-{}.{ext}", ulid::Ulid::new()));

    let curl_args = build_pexels_download_curl_args(&staged, &item.download_url);
    let mut cmd = Command::new("curl");
    cmd.args(&curl_args)
        .env_remove("PEXELS_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_AI_API_KEY");
    let out = match run_command_bounded(&mut cmd, PEXELS_DOWNLOAD_TIMEOUT, "curl pexels") {
        Ok(out) => out,
        Err(err) => {
            let _ = std::fs::remove_file(&staged);
            return Err(err);
        }
    };

    if !out.status.success() || !staged.is_file() {
        let _ = std::fs::remove_file(&staged);
        return Err(MediaError::ToolFailed {
            tool: "curl pexels".to_owned(),
            stderr: "Pexels download failed".to_owned(),
        });
    }

    let hash = match sha256_file(&staged) {
        Ok(h) => h,
        Err(err) => {
            let _ = std::fs::remove_file(&staged);
            return Err(err);
        }
    };

    let staged_file = OpenOptions::new().read(true).open(&staged)?;
    staged_file.sync_all()?;
    drop(staged_file);

    if let Err(err) = std::fs::hard_link(&staged, dest.as_path()) {
        let _ = std::fs::remove_file(&staged);
        return Err(MediaError::Io(err));
    }
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    let _ = std::fs::remove_file(&staged);
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_pexels_https_hosts_and_rejects_untrusted_urls() {
        assert!(validate_pexels_url("https://images.pexels.com/photos/123/photo.jpeg").is_ok());
        assert!(validate_pexels_url("https://videos.pexels.com/video-files/456/clip.mp4").is_ok());
        assert!(validate_pexels_url("https://pexels.com/video/789").is_ok());

        assert!(validate_pexels_url("http://pexels.com/video/789").is_err());
        assert!(validate_pexels_url("https://evil.com/video.mp4").is_err());
        assert!(validate_pexels_url("https://evilpexels.com/video.mp4").is_err());
        assert!(validate_pexels_url("https://pexels.com@evil.com/video.mp4").is_err());
        assert!(validate_pexels_url("https://videos.pexels.com:8443/clip.mp4").is_err());
        assert!(validate_pexels_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn build_pexels_download_curl_args_sets_hardened_flags() {
        let staged = Path::new("/tmp/project/.vh-stage-pexels-01.mp4");
        let url = "https://videos.pexels.com/video-files/456/clip.mp4";
        let args: Vec<String> = build_pexels_download_curl_args(staged, url)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        assert_eq!(args.first().map(String::as_str), Some("-q"));
        assert!(args.windows(2).any(|w| w == ["--proto", "=https"]));
        assert!(args.windows(2).any(|w| w == ["--proto-redir", "=https"]));
        assert!(args.windows(2).any(|w| w == ["--max-redirs", "5"]));
        assert!(args.windows(2).any(|w| w == ["--connect-timeout", "20"]));
        assert!(args.windows(2).any(|w| w == ["--max-time", "180"]));
        assert!(args.windows(2).any(|w| w == ["--max-filesize", "629145600"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["-o", "/tmp/project/.vh-stage-pexels-01.mp4"])
        );
        assert!(args.windows(2).any(|w| w == ["--", url]));
        assert!(args.iter().any(|a| a == "-fsSL"));
    }

    #[test]
    fn drain_pipe_bounded_caps_retained_bytes_and_drains_to_eof() {
        let mut cursor = std::io::Cursor::new(vec![b'x'; 256]);
        let retained = drain_pipe_bounded(&mut cursor, 48);
        assert_eq!(retained.len(), 48);
        assert_eq!(cursor.position(), 256);
    }

    #[cfg(unix)]
    #[test]
    fn run_command_bounded_kills_and_reaps_timed_out_child_promptly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let pid_file = tmp.path().join("child.pid");
        let script = format!("echo $$ > \"{}\"; exec sleep 30", pid_file.display());

        let mut cmd = Command::new("sh");
        cmd.args(["-c", &script]);

        let started = Instant::now();
        let res = run_command_bounded(&mut cmd, Duration::from_millis(250), "pexels timeout test");
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(3),
            "bounded runner took too long to kill hanging child: {elapsed:?}"
        );
        match res {
            Err(MediaError::ToolFailed { tool, stderr }) => {
                assert_eq!(tool, "pexels timeout test");
                assert!(
                    stderr.contains("timed out"),
                    "expected timeout error, got: {stderr}"
                );
            }
            other => panic!("expected MediaError::ToolFailed timeout, got: {other:?}"),
        }

        if let Ok(raw_pid) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = raw_pid.trim().parse::<libc::pid_t>()
        {
            // Confirm process was killed and reaped (not alive or lingering as zombie).
            // SAFETY: signal 0 checks process existence without delivering a signal.
            let alive = unsafe { libc::kill(pid, 0) } == 0;
            assert!(!alive, "timed-out child pid {pid} should be dead and reaped");
        }
    }
}
