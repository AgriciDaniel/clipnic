//! Zero-API-key archival media search and download client for `Wikimedia Commons`,
//! `Internet Archive`, and `NASA` Image and Video Library with strict `HTTPS` host allowlisting
//! and hop-by-hop redirect validation (`SSRF` defense).

use crate::{MediaError, promote_atomic, sha256_file, verify_outside_media};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use vh_core::{ArtifactHash, ConfinedPath};

const MAX_SEARCH_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ASSET_DOWNLOAD_BYTES: u64 = 600 * 1024 * 1024;

/// Supported zero-API-key archival media providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenArchiveProvider {
    WikimediaCommons,
    InternetArchive,
    Nasa,
}

impl OpenArchiveProvider {
    /// Returns the canonical snake-case provider identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WikimediaCommons => "wikimedia_commons",
            Self::InternetArchive => "internet_archive",
            Self::Nasa => "nasa",
        }
    }
}

impl fmt::Display for OpenArchiveProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Normalized search result item returned by open archival media providers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenArchiveItem {
    pub provider: OpenArchiveProvider,
    pub id: String,
    pub title: String,
    pub author: String,
    pub license: String,
    pub media_type: String,
    pub source_url: String,
    pub download_url: String,
    pub thumbnail_url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_sec: Option<f64>,
}

/// Provenance and attribution record for a downloaded archival asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveAssetAttribution {
    pub source: String,
    pub provider: OpenArchiveProvider,
    pub title: String,
    pub author: String,
    pub license: String,
    pub source_url: String,
    pub local_path: PathBuf,
    pub sha256: ArtifactHash,
}

impl ArchiveAssetAttribution {
    /// Formats a single sanitized Markdown bullet ready to append to `ATTRIBUTIONS.md`.
    /// Newlines, control characters, and raw `HTML` delimiters are stripped so untrusted
    /// provider metadata cannot inject headings or markup.
    pub fn to_attribution_markdown_line(&self) -> String {
        let title_clean = sanitize_markdown_field(&self.title);
        let author_clean = sanitize_markdown_field(&self.author);
        let license_clean = sanitize_markdown_field(&self.license);
        let title = fallback_non_empty(&title_clean, "Untitled");
        let author = fallback_non_empty(&author_clean, "Unknown");
        let license = fallback_non_empty(&license_clean, "Unspecified");
        let source_url = sanitize_markdown_field(&self.source_url);
        let provider = self.provider.as_str();
        let short_hash = self.sha256.short_hex();
        format!(
            "- {title} by {author} ({license}) | provider: {provider} | source: {source_url} | sha256: {short_hash}"
        )
    }

    /// Produces a `JSON` object matching `AssetRightsRecord` fields (`rel_path`, `status`,
    /// `basis`, `license`, `attribution`).
    pub fn to_rights_metadata(&self) -> Value {
        let title_clean = sanitize_markdown_field(&self.title);
        let author_clean = sanitize_markdown_field(&self.author);
        let license_clean = sanitize_markdown_field(&self.license);
        let title = fallback_non_empty(&title_clean, "Untitled");
        let author = fallback_non_empty(&author_clean, "Unknown");
        let license = fallback_non_empty(&license_clean, "Unspecified");
        let source_url = sanitize_markdown_field(&self.source_url);
        let status = if is_clear_open_license(&self.license) {
            "cleared"
        } else {
            "needs_review"
        };
        let attribution = if source_url.is_empty() {
            format!("{title} by {author} ({license})")
        } else {
            format!("{title} by {author} ({license}) | {source_url}")
        };
        serde_json::json!({
            "rel_path": self.local_path.to_string_lossy(),
            "status": status,
            "basis": format!("open_archive:{}", self.provider.as_str()),
            "license": license,
            "attribution": attribution,
        })
    }
}

/// Hop-by-hop redirect policy enforced in Rust before every `HTTPS` redirect hop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveRedirectPolicy {
    pub max_hops: usize,
}

impl Default for ArchiveRedirectPolicy {
    fn default() -> Self {
        Self { max_hops: 5 }
    }
}

impl ArchiveRedirectPolicy {
    /// Validates a redirect hop against both the hop ceiling and the strict host allowlist.
    pub fn check_hop(
        &self,
        current_url: &str,
        location: &str,
        hop_index: usize,
    ) -> Result<String, MediaError> {
        if hop_index >= self.max_hops {
            return Err(MediaError::UrlInputRefused(format!(
                "redirect hop limit ({}) exceeded at {current_url}",
                self.max_hops
            )));
        }
        resolve_and_validate_redirect(current_url, location)
    }
}

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn fallback_non_empty<'a>(val: &'a str, default_val: &'a str) -> &'a str {
    if val.is_empty() { default_val } else { val }
}

fn sanitize_markdown_field(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_control() || ch.is_whitespace() || matches!(ch, '<' | '>' | '[' | ']' | '`' | '|')
        {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_owned()
}

fn is_clear_open_license(license: &str) -> bool {
    let lower = license.to_ascii_lowercase();
    lower.contains("public domain")
        || lower.contains("publicdomain")
        || lower.contains("cc0")
        || lower.contains("cc-by")
        || lower.contains("cc by")
        || lower.contains("nasa")
}

/// Checks whether `host` strictly matches one of the 6 allowlisted open-archive host patterns.
pub fn is_allowed_archive_host(host: &str) -> bool {
    if host.is_empty()
        || !host.is_ascii()
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return false;
    }
    if host.parse::<IpAddr>().is_ok() {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.rsplit('.').next() == Some("local") {
        return false;
    }
    if !lower
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return false;
    }

    if matches!(
        lower.as_str(),
        "commons.wikimedia.org"
            | "upload.wikimedia.org"
            | "archive.org"
            | "images-api.nasa.gov"
            | "images-assets.nasa.gov"
    ) {
        return true;
    }

    if let Some(label) = lower.strip_suffix(".us.archive.org") {
        if label.contains('.') || label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if let Some(suffix) = label.strip_prefix("ia") {
            return !suffix.is_empty()
                && !suffix.starts_with('-')
                && !suffix.ends_with('-')
                && suffix.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && suffix.chars().any(|c| c.is_ascii_alphanumeric());
        }
    }

    false
}

/// Strictly validates that `raw` is an `HTTPS` URL pointing to an allowlisted archival host.
/// Rejects empty strings, control chars, whitespace, backslashes, non-`HTTPS` schemes, userinfo,
/// non-`443` ports, `IP` literals, `localhost`, `.local`, double dots, and malformed tails.
pub fn validate_open_archive_url(raw: &str) -> Result<String, MediaError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    let scheme_len = "https://".len();
    let Some(rest) = trimmed
        .get(..scheme_len)
        .filter(|prefix| prefix.eq_ignore_ascii_case("https://"))
        .and_then(|_| trimmed.get(scheme_len..))
    else {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('[')
        || authority.contains(']')
    {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    let (host, explicit_443) = if let Some((h, port)) = authority.split_once(':') {
        if h.is_empty() || port != "443" {
            return Err(MediaError::UrlInputRefused(raw.to_owned()));
        }
        (h, true)
    } else {
        (authority, false)
    };
    if !is_allowed_archive_host(host) {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    let tail = &rest[authority_end..];
    if !tail.is_empty() && !tail.starts_with('/') {
        return Err(MediaError::UrlInputRefused(raw.to_owned()));
    }
    let port_part = if explicit_443 { ":443" } else { "" };
    Ok(format!(
        "https://{}{port_part}{tail}",
        host.to_ascii_lowercase()
    ))
}

fn normalize_url_path(path: &str) -> String {
    let trailing_slash = path.ends_with('/') && path.len() > 1;
    let mut stack: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            normal => stack.push(normal),
        }
    }
    if stack.is_empty() {
        return "/".to_owned();
    }
    let mut out = String::from("/");
    out.push_str(&stack.join("/"));
    if trailing_slash {
        out.push('/');
    }
    out
}

fn has_uri_scheme_prefix(s: &str) -> bool {
    let prefix_end = s.find(['/', '?', '#']).unwrap_or(s.len());
    let head = &s[..prefix_end];
    let Some((scheme, _)) = head.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Resolves a `Location` redirect header against `current_url` (handling absolute,
/// protocol-relative, origin-relative, and path-relative redirects) and strictly validates
/// the resolved target through `validate_open_archive_url`.
pub fn resolve_and_validate_redirect(
    current_url: &str,
    location_header: &str,
) -> Result<String, MediaError> {
    let validated_current = validate_open_archive_url(current_url)?;
    let loc = location_header.trim();
    if loc.is_empty()
        || loc
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(MediaError::UrlInputRefused(location_header.to_owned()));
    }

    let after_scheme = &validated_current["https://".len()..];
    let path_offset = after_scheme
        .find('/')
        .map_or(validated_current.len(), |idx| "https://".len() + idx);
    let origin = &validated_current[..path_offset];
    let current_tail = &validated_current[path_offset..];
    let current_path_only = current_tail
        .split(['?', '#'])
        .next()
        .unwrap_or("/");

    let candidate = if loc.starts_with("//") {
        format!("https:{loc}")
    } else if loc.starts_with('/') {
        let (path_part, rest_part) = match loc.find(['?', '#']) {
            Some(idx) => (&loc[..idx], &loc[idx..]),
            None => (loc, ""),
        };
        format!("{origin}{}{rest_part}", normalize_url_path(path_part))
    } else if has_uri_scheme_prefix(loc) {
        loc.to_owned()
    } else if loc.starts_with('?') || loc.starts_with('#') {
        let base_path = if current_path_only.is_empty() {
            "/"
        } else {
            current_path_only
        };
        format!("{origin}{base_path}{loc}")
    } else {
        let base_dir = current_path_only
            .rfind('/')
            .map_or("/", |idx| &current_path_only[..=idx]);
        let (rel_path, rest_part) = match loc.find(['?', '#']) {
            Some(idx) => (&loc[..idx], &loc[idx..]),
            None => (loc, ""),
        };
        let combined = format!("{base_dir}{rel_path}");
        format!("{origin}{}{rest_part}", normalize_url_path(&combined))
    };

    validate_open_archive_url(&candidate)
}

fn parse_http_headers(raw_headers: &str) -> (u16, Option<String>) {
    let mut status_code = 0u16;
    let mut location: Option<String> = None;
    for raw_line in raw_headers.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.starts_with("HTTP/") {
            status_code = line
                .split_whitespace()
                .nth(1)
                .and_then(|tok| tok.parse::<u16>().ok())
                .unwrap_or(0);
            location = None;
            continue;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("location")
        {
            location = Some(value.trim().to_owned());
        }
    }
    (status_code, location)
}

fn reject_symlink_ancestors_and_self(path: &Path) -> Result<(), MediaError> {
    let mut prefix = PathBuf::new();
    for comp in path.components() {
        prefix.push(comp.as_os_str());
        if prefix == Path::new("/home")
            || prefix == Path::new("/var/run")
            || prefix == Path::new("/tmp")
        {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&prefix)
            && meta.file_type().is_symlink()
        {
            return Err(MediaError::SymlinkRefused(prefix));
        }
    }
    Ok(())
}

/// Performs an allowlisted `HTTPS` fetch via `curl -q --no-location`, enforcing every redirect hop
/// through `policy` in Rust and guaranteeing cleanup of temporary header and staging files.
pub fn fetch_https_checked(
    url: &str,
    policy: &ArchiveRedirectPolicy,
    dest_file: Option<&Path>,
    max_bytes: u64,
) -> Result<Vec<u8>, MediaError> {
    let mut current_url = validate_open_archive_url(url)?;
    if let Some(dest) = dest_file {
        if dest == Path::new("-") {
            return Err(MediaError::Core(vh_core::CoreError::PathConfined(
                dest.to_path_buf(),
            )));
        }
        reject_symlink_ancestors_and_self(dest)?;
        if dest.exists() {
            return Err(MediaError::TargetExists(dest.to_path_buf()));
        }
    }
    let byte_limit = max_bytes.max(1);

    for hop in 0..=policy.max_hops {
        let hdr_guard = TempFileGuard::new(
            std::env::temp_dir().join(format!(".vh-archive-hdr-{}.txt", ulid::Ulid::new())),
        );
        let body_guard = if dest_file.is_none() {
            Some(TempFileGuard::new(
                std::env::temp_dir().join(format!(".vh-archive-body-{}.bin", ulid::Ulid::new())),
            ))
        } else {
            None
        };
        let target_path = dest_file.unwrap_or_else(|| {
            body_guard
                .as_ref()
                .expect("body guard exists when dest_file is None")
                .path()
        });

        let out = Command::new("curl")
            .args([
                "-q",
                "--globoff",
                "--no-location",
                "--max-redirs",
                "0",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "15",
                "--max-time",
                "60",
                "--max-filesize",
                &byte_limit.to_string(),
                "-sS",
                "-A",
                "Clipnic/1.0",
                "-D",
            ])
            .arg(hdr_guard.path())
            .arg("-o")
            .arg(target_path)
            .arg("--")
            .arg(&current_url)
            .stdin(Stdio::null())
            .output()?;

        if !out.status.success() {
            if let Some(dest) = dest_file {
                let _ = std::fs::remove_file(dest);
            }
            return Err(MediaError::ToolFailed {
                tool: "curl open_archive".to_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }

        let header_bytes = std::fs::read(hdr_guard.path())?;
        let header_text = String::from_utf8_lossy(&header_bytes);
        let (status_code, location) = parse_http_headers(&header_text);

        if matches!(status_code, 301 | 302 | 303 | 307 | 308) {
            if let Some(dest) = dest_file {
                let _ = std::fs::remove_file(dest);
            }
            let Some(loc) = location else {
                return Err(MediaError::UrlInputRefused(format!(
                    "redirect {status_code} missing Location header for {current_url}"
                )));
            };
            current_url = policy.check_hop(&current_url, &loc, hop)?;
            continue;
        }

        if (200..300).contains(&status_code) {
            let written_len = std::fs::metadata(target_path)?.len();
            if written_len > byte_limit {
                if let Some(dest) = dest_file {
                    let _ = std::fs::remove_file(dest);
                }
                return Err(MediaError::ToolFailed {
                    tool: "curl open_archive".to_owned(),
                    stderr: format!(
                        "response size {written_len} bytes exceeds limit {byte_limit} bytes"
                    ),
                });
            }
            if dest_file.is_some() {
                return Ok(Vec::new());
            }
            let bytes = std::fs::read(target_path)?;
            return Ok(bytes);
        }

        if let Some(dest) = dest_file {
            let _ = std::fs::remove_file(dest);
        }
        return Err(MediaError::ToolFailed {
            tool: "curl open_archive".to_owned(),
            stderr: format!("unexpected HTTP status {status_code} for {current_url}"),
        });
    }

    if let Some(dest) = dest_file {
        let _ = std::fs::remove_file(dest);
    }
    Err(MediaError::UrlInputRefused(format!(
        "redirect hop limit ({}) exceeded for {url}",
        policy.max_hops
    )))
}

fn strip_html_tags(raw: &str) -> String {
    let mut no_tags = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                no_tags.push(' ');
            }
            '>' => {
                in_tag = false;
            }
            _ if !in_tag => no_tags.push(ch),
            _ => {}
        }
    }
    let decoded = no_tags
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn value_as_clean_string(val: Option<&Value>) -> Option<String> {
    let v = val?;
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        }
        Value::Array(items) => {
            let parts: Vec<&str> = items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join(", "))
            }
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn parse_duration_seconds(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    if let Some(n) = v.as_f64() {
        return (n.is_finite() && n > 0.0).then_some(n);
    }
    let s = v.as_str()?.trim();
    if let Ok(n) = s.parse::<f64>() {
        return (n.is_finite() && n > 0.0).then_some(n);
    }
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() == 2 || parts.len() == 3 {
        let mut total = 0.0_f64;
        for part in parts {
            let num = part.trim().parse::<f64>().ok()?;
            if !num.is_finite() || num < 0.0 {
                return None;
            }
            total = total * 60.0 + num;
        }
        return (total > 0.0).then_some(total);
    }
    None
}

/// Parses a `Wikimedia Commons` `action=query&generator=search&prop=imageinfo` `JSON` payload
/// into validated `OpenArchiveItem` records, dropping any item with a non-allowlisted download `URL`.
pub fn parse_wikimedia_search_json(raw: &str) -> Result<Vec<OpenArchiveItem>, MediaError> {
    let root: Value = serde_json::from_str(raw).map_err(|e| MediaError::ToolFailed {
        tool: "wikimedia search json".to_owned(),
        stderr: e.to_string(),
    })?;
    let Some(pages_val) = root.pointer("/query/pages") else {
        return Ok(Vec::new());
    };
    let pages: Vec<&Value> = match pages_val {
        Value::Object(map) => map.values().collect(),
        Value::Array(arr) => arr.iter().collect(),
        _ => return Ok(Vec::new()),
    };

    let mut items = Vec::new();
    for page in pages {
        let Some(info) = page
            .get("imageinfo")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
        else {
            continue;
        };
        let Some(raw_dl) = info.get("url").and_then(Value::as_str) else {
            continue;
        };
        let Ok(download_url) = validate_open_archive_url(raw_dl) else {
            continue;
        };
        let source_url = info
            .get("descriptionurl")
            .and_then(Value::as_str)
            .and_then(|u| validate_open_archive_url(u).ok())
            .unwrap_or_else(|| download_url.clone());
        let thumbnail_url = info
            .get("thumburl")
            .and_then(Value::as_str)
            .and_then(|u| validate_open_archive_url(u).ok());

        let raw_title = page
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Wikimedia Media");
        let title = raw_title
            .strip_prefix("File:")
            .unwrap_or(raw_title)
            .trim()
            .to_owned();
        let id = value_as_clean_string(page.get("pageid")).unwrap_or_else(|| title.clone());

        let artist_raw = info
            .pointer("/extmetadata/Artist/value")
            .and_then(Value::as_str)
            .unwrap_or("");
        let artist_clean = strip_html_tags(artist_raw);
        let author = if artist_clean.is_empty() {
            "Wikimedia Commons Contributor".to_owned()
        } else {
            artist_clean
        };

        let license_raw = info
            .pointer("/extmetadata/LicenseShortName/value")
            .and_then(Value::as_str)
            .unwrap_or("");
        let license_clean = strip_html_tags(license_raw);
        let license = if license_clean.is_empty() {
            "Wikimedia Commons".to_owned()
        } else {
            license_clean
        };

        let mime = info
            .get("mime")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let mt = info
            .get("mediatype")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let media_type = if mime.starts_with("video/") || mt == "VIDEO" {
            "video"
        } else if mime.starts_with("audio/") || mt == "AUDIO" {
            "audio"
        } else {
            "image"
        }
        .to_owned();

        let width = info
            .get("width")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok());
        let height = info
            .get("height")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok());
        let duration_sec = parse_duration_seconds(info.get("duration"));

        items.push(OpenArchiveItem {
            provider: OpenArchiveProvider::WikimediaCommons,
            id,
            title,
            author,
            license,
            media_type,
            source_url,
            download_url,
            thumbnail_url,
            width,
            height,
            duration_sec,
        });
    }
    Ok(items)
}

fn is_safe_archive_identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Parses an `Internet Archive` `advancedsearch.php?output=json` response into validated
/// `OpenArchiveItem` records.
pub fn parse_internet_archive_search_json(raw: &str) -> Result<Vec<OpenArchiveItem>, MediaError> {
    let root: Value = serde_json::from_str(raw).map_err(|e| MediaError::ToolFailed {
        tool: "internet archive search json".to_owned(),
        stderr: e.to_string(),
    })?;
    let Some(docs) = root.pointer("/response/docs").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };

    let mut items = Vec::new();
    for doc in docs {
        let Some(identifier) = value_as_clean_string(doc.get("identifier")) else {
            continue;
        };
        if !is_safe_archive_identifier(&identifier) {
            continue;
        }
        let Ok(source_url) =
            validate_open_archive_url(&format!("https://archive.org/details/{identifier}"))
        else {
            continue;
        };
        let raw_download = value_as_clean_string(doc.get("download_url"))
            .unwrap_or_else(|| format!("https://archive.org/download/{identifier}"));
        let Ok(download_url) = validate_open_archive_url(&raw_download) else {
            continue;
        };
        let thumbnail_url =
            validate_open_archive_url(&format!("https://archive.org/services/img/{identifier}"))
                .ok();

        let title =
            value_as_clean_string(doc.get("title")).unwrap_or_else(|| identifier.clone());
        let author = value_as_clean_string(doc.get("creator"))
            .unwrap_or_else(|| "Internet Archive Contributor".to_owned());
        let license = value_as_clean_string(doc.get("rights"))
            .or_else(|| value_as_clean_string(doc.get("licenseurl")))
            .unwrap_or_else(|| "Internet Archive".to_owned());

        let raw_mt = value_as_clean_string(doc.get("mediatype"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let media_type = match raw_mt.as_str() {
            "movies" | "video" => "video".to_owned(),
            "audio" | "etree" => "audio".to_owned(),
            "" => "unknown".to_owned(),
            other => other.to_owned(),
        };
        let duration_sec = parse_duration_seconds(doc.get("length"));

        items.push(OpenArchiveItem {
            provider: OpenArchiveProvider::InternetArchive,
            id: identifier,
            title,
            author,
            license,
            media_type,
            source_url,
            download_url,
            thumbnail_url,
            width: None,
            height: None,
            duration_sec,
        });
    }
    Ok(items)
}

/// Parses a `NASA` Image and Video Library `images-api.nasa.gov/search` `JSON` payload into
/// validated `OpenArchiveItem` records, rejecting items with non-allowlisted asset `URL`s.
pub fn parse_nasa_search_json(raw: &str) -> Result<Vec<OpenArchiveItem>, MediaError> {
    let root: Value = serde_json::from_str(raw).map_err(|e| MediaError::ToolFailed {
        tool: "nasa search json".to_owned(),
        stderr: e.to_string(),
    })?;
    let Some(raw_items) = root.pointer("/collection/items").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };

    let mut items = Vec::new();
    for entry in raw_items {
        let Some(data) = entry
            .get("data")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
        else {
            continue;
        };
        let Some(nasa_id) = value_as_clean_string(data.get("nasa_id")) else {
            continue;
        };
        let preview_href = entry
            .get("links")
            .and_then(Value::as_array)
            .and_then(|links| {
                links
                    .iter()
                    .find(|l| l.get("rel").and_then(Value::as_str) == Some("preview"))
                    .or_else(|| links.first())
            })
            .and_then(|l| l.get("href"))
            .and_then(Value::as_str);
        let collection_href = entry.get("href").and_then(Value::as_str);

        let Some(raw_dl) = preview_href.or(collection_href) else {
            continue;
        };
        let Ok(download_url) = validate_open_archive_url(raw_dl) else {
            continue;
        };
        let thumbnail_url = preview_href.and_then(|u| validate_open_archive_url(u).ok());
        let source_url = collection_href
            .and_then(|u| validate_open_archive_url(u).ok())
            .unwrap_or_else(|| download_url.clone());

        let title = value_as_clean_string(data.get("title")).unwrap_or_else(|| nasa_id.clone());
        let author = value_as_clean_string(data.get("photographer"))
            .or_else(|| value_as_clean_string(data.get("secondary_creator")))
            .or_else(|| value_as_clean_string(data.get("center")))
            .unwrap_or_else(|| "NASA".to_owned());
        let media_type = value_as_clean_string(data.get("media_type"))
            .map_or_else(|| "image".to_owned(), |s| s.to_ascii_lowercase());

        items.push(OpenArchiveItem {
            provider: OpenArchiveProvider::Nasa,
            id: nasa_id,
            title,
            author,
            license: "Public Domain (NASA)".to_owned(),
            media_type,
            source_url,
            download_url,
            thumbnail_url,
            width: None,
            height: None,
            duration_sec: None,
        });
    }
    Ok(items)
}

fn percent_encode_query(input: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(input.len() * 2);
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Searches one of the 3 zero-API-key archival providers over validated `HTTPS`.
pub fn search_open_archive(
    provider: OpenArchiveProvider,
    query: &str,
    limit: u32,
) -> Result<Vec<OpenArchiveItem>, MediaError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(MediaError::ToolFailed {
            tool: "open_archive search".to_owned(),
            stderr: "query must not be empty".to_owned(),
        });
    }
    let clamped = limit.clamp(1, 50);
    let encoded = percent_encode_query(trimmed);

    let url = match provider {
        OpenArchiveProvider::WikimediaCommons => format!(
            "https://commons.wikimedia.org/w/api.php?action=query&format=json&generator=search&gsrnamespace=6&gsrsearch={encoded}&gsrlimit={clamped}&prop=imageinfo&iiprop=url%7Csize%7Cextmetadata%7Cmediatype%7Cmime&iiurlwidth=640"
        ),
        OpenArchiveProvider::InternetArchive => format!(
            "https://archive.org/advancedsearch.php?q={encoded}&fl%5B%5D=identifier&fl%5B%5D=title&fl%5B%5D=creator&fl%5B%5D=licenseurl&fl%5B%5D=rights&fl%5B%5D=mediatype&fl%5B%5D=length&rows={clamped}&page=1&output=json"
        ),
        OpenArchiveProvider::Nasa => {
            format!("https://images-api.nasa.gov/search?q={encoded}&page_size={clamped}")
        }
    };

    let bytes = fetch_https_checked(
        &url,
        &ArchiveRedirectPolicy::default(),
        None,
        MAX_SEARCH_RESPONSE_BYTES,
    )?;
    let raw = String::from_utf8(bytes).map_err(|e| MediaError::ToolFailed {
        tool: "open_archive utf8".to_owned(),
        stderr: e.to_string(),
    })?;

    match provider {
        OpenArchiveProvider::WikimediaCommons => parse_wikimedia_search_json(&raw),
        OpenArchiveProvider::InternetArchive => parse_internet_archive_search_json(&raw),
        OpenArchiveProvider::Nasa => parse_nasa_search_json(&raw),
    }
}

/// Downloads an `OpenArchiveItem` through hop-checked `HTTPS` into a unique staging file beside
/// `dest`, optionally verifies a full `FFmpeg` decode, and atomically promotes to `dest` without
/// overwriting existing files.
pub fn download_open_archive_asset(
    item: &OpenArchiveItem,
    dest: &ConfinedPath,
    verify_decode: bool,
) -> Result<ArchiveAssetAttribution, MediaError> {
    let validated_dl = validate_open_archive_url(&item.download_url)?;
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
    let staged_path = parent.join(format!(".vh-stage-archive-{}.{ext}", ulid::Ulid::new()));
    let mut staged_guard = TempFileGuard::new(staged_path);

    fetch_https_checked(
        &validated_dl,
        &ArchiveRedirectPolicy::default(),
        Some(staged_guard.path()),
        MAX_ASSET_DOWNLOAD_BYTES,
    )?;

    let sha256 = if verify_decode {
        let decoded = verify_outside_media(staged_guard.path(), &|| false)?;
        let hash = promote_atomic(decoded, dest)?;
        staged_guard.disarm();
        hash
    } else {
        let hash = sha256_file(staged_guard.path())?;
        let staged_file = OpenOptions::new().read(true).open(staged_guard.path())?;
        staged_file.sync_all()?;
        drop(staged_file);

        std::fs::hard_link(staged_guard.path(), dest.as_path())?;
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
        let _ = std::fs::remove_file(staged_guard.path());
        staged_guard.disarm();
        hash
    };

    Ok(ArchiveAssetAttribution {
        source: format!("open_archive:{}", item.provider.as_str()),
        provider: item.provider,
        title: item.title.clone(),
        author: item.author.clone(),
        license: item.license.clone(),
        source_url: item.source_url.clone(),
        local_path: dest.as_path().to_path_buf(),
        sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_accepts_all_six_host_patterns() {
        for host in [
            "commons.wikimedia.org",
            "upload.wikimedia.org",
            "archive.org",
            "ia800100.us.archive.org",
            "ia601500.us.archive.org",
            "images-api.nasa.gov",
            "images-assets.nasa.gov",
        ] {
            assert!(is_allowed_archive_host(host), "expected allowed: {host}");
            let url = format!("https://{host}/asset/file.mp4");
            assert_eq!(validate_open_archive_url(&url).expect("valid url"), url);
        }
    }

    #[test]
    fn rejects_hostile_urls_and_ssrf_variants() {
        let hostile = [
            "",
            "http://commons.wikimedia.org/wiki/File:A.jpg",
            "file:///etc/passwd",
            "https://localhost/secret",
            "https://127.0.0.1/admin",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/admin",
            "https://commons.wikimedia.org:8443/wiki/File:A.jpg",
            "https://commons.wikimedia.org@evil.com/file.mp4",
            "https://evilarchive.org/download/x",
            "https://ia1.evil.us.archive.org/file.mp4",
            "https://ia.us.archive.org/file.mp4",
            "https://ia-.us.archive.org/file.mp4",
            "https://commons.wikimedia.org\\@evil.com/file.mp4",
            "https://archive.org/file.mp4\nHost: evil.com",
            "https://commons.wikimedia.org.local/a",
            "https://commons..wikimedia.org/a",
        ];
        for raw in hostile {
            assert!(
                matches!(
                    validate_open_archive_url(raw),
                    Err(MediaError::UrlInputRefused(_))
                ),
                "expected refusal for {raw:?}"
            );
        }
    }

    #[test]
    fn validates_redirect_hops_and_relative_resolution() {
        let policy = ArchiveRedirectPolicy { max_hops: 2 };

        let rel = policy
            .check_hop("https://archive.org/download/x", "/serve/file.mp4", 0)
            .expect("relative redirect allowed");
        assert_eq!(rel, "https://archive.org/serve/file.mp4");

        let proto_rel = policy
            .check_hop(
                "https://archive.org/download/x",
                "//ia800100.us.archive.org/1/items/x/file.mp4",
                1,
            )
            .expect("protocol-relative allowlisted redirect");
        assert_eq!(proto_rel, "https://ia800100.us.archive.org/1/items/x/file.mp4");

        // Exceeds max_hops (hop index 2 >= 2).
        assert!(matches!(
            policy.check_hop("https://archive.org/a", "/b", 2),
            Err(MediaError::UrlInputRefused(_))
        ));

        // Hostile redirects must be blocked.
        for bad_loc in [
            "https://evil.com/b",
            "http://commons.wikimedia.org/b",
            "https://127.0.0.1/admin",
            "https://169.254.169.254/latest",
            "file:///etc/passwd",
            "//evil.com/payload.mp4",
        ] {
            assert!(
                matches!(
                    policy.check_hop("https://commons.wikimedia.org/a", bad_loc, 0),
                    Err(MediaError::UrlInputRefused(_))
                ),
                "expected hostile redirect blocked: {bad_loc}"
            );
        }
    }

    #[test]
    fn parses_wikimedia_json_and_filters_hostile_urls() {
        let payload = r#"{
            "query": {
                "pages": {
                    "101": {
                        "pageid": 101,
                        "title": "File:Saturn V launch.jpg",
                        "imageinfo": [{
                            "url": "https://upload.wikimedia.org/wikipedia/commons/a/ab/Saturn_V.jpg",
                            "descriptionurl": "https://commons.wikimedia.org/wiki/File:Saturn_V_launch.jpg",
                            "thumburl": "https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/Saturn_V.jpg/640px-Saturn_V.jpg",
                            "width": 1920,
                            "height": 1080,
                            "mime": "image/jpeg",
                            "extmetadata": {
                                "Artist": { "value": "<a href=\"https://nasa.gov\">NASA &amp; Staff</a>" },
                                "LicenseShortName": { "value": "Public domain" }
                            }
                        }]
                    },
                    "102": {
                        "pageid": 102,
                        "title": "File:Evil.jpg",
                        "imageinfo": [{
                            "url": "https://evil.example.com/payload.jpg",
                            "descriptionurl": "https://commons.wikimedia.org/wiki/File:Evil.jpg"
                        }]
                    }
                }
            }
        }"#;

        let items = parse_wikimedia_search_json(payload).expect("parse wikimedia");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].provider, OpenArchiveProvider::WikimediaCommons);
        assert_eq!(items[0].title, "Saturn V launch.jpg");
        assert_eq!(items[0].author, "NASA & Staff");
        assert_eq!(items[0].license, "Public domain");
        assert_eq!(items[0].width, Some(1920));
        assert_eq!(items[0].height, Some(1080));
    }

    #[test]
    fn parses_internet_archive_and_nasa_json_safely() {
        let ia_payload = r#"{
            "response": {
                "docs": [
                    {
                        "identifier": "apollo11_film_1969",
                        "title": "Apollo 11 Mission",
                        "creator": ["NASA", "Manned Spacecraft Center"],
                        "rights": "Public Domain",
                        "mediatype": "movies",
                        "length": "02:30"
                    },
                    {
                        "identifier": "../escape",
                        "title": "Bad Identifier"
                    }
                ]
            }
        }"#;
        let ia_items = parse_internet_archive_search_json(ia_payload).expect("parse ia");
        assert_eq!(ia_items.len(), 1);
        assert_eq!(ia_items[0].provider, OpenArchiveProvider::InternetArchive);
        assert_eq!(ia_items[0].source_url, "https://archive.org/details/apollo11_film_1969");
        assert_eq!(ia_items[0].download_url, "https://archive.org/download/apollo11_film_1969");
        assert_eq!(ia_items[0].media_type, "video");
        assert!((ia_items[0].duration_sec.expect("dur") - 150.0).abs() < 1e-6);

        let nasa_payload = r#"{
            "collection": {
                "items": [
                    {
                        "href": "https://images-assets.nasa.gov/image/PIA001/collection.json",
                        "data": [{
                            "nasa_id": "PIA001",
                            "title": "Jupiter Storm",
                            "center": "JPL",
                            "media_type": "image"
                        }],
                        "links": [{
                            "href": "https://images-assets.nasa.gov/image/PIA001/PIA001~thumb.jpg",
                            "rel": "preview"
                        }]
                    },
                    {
                        "href": "https://evil.com/collection.json",
                        "data": [{
                            "nasa_id": "BAD001",
                            "title": "Spoofed",
                            "media_type": "image"
                        }],
                        "links": [{
                            "href": "http://127.0.0.1/ssrf.jpg",
                            "rel": "preview"
                        }]
                    }
                ]
            }
        }"#;
        let nasa_items = parse_nasa_search_json(nasa_payload).expect("parse nasa");
        assert_eq!(nasa_items.len(), 1);
        assert_eq!(nasa_items[0].provider, OpenArchiveProvider::Nasa);
        assert_eq!(nasa_items[0].id, "PIA001");
        assert_eq!(nasa_items[0].license, "Public Domain (NASA)");
        assert_eq!(nasa_items[0].author, "JPL");
    }

    #[test]
    fn attribution_markdown_sanitizes_newlines_and_html() {
        let attr = ArchiveAssetAttribution {
            source: "open_archive:nasa".to_owned(),
            provider: OpenArchiveProvider::Nasa,
            title: "Mars\n# Injected Heading <script>alert(1)</script>".to_owned(),
            author: "JPL\r\nTeam".to_owned(),
            license: "Public Domain (NASA)".to_owned(),
            source_url: "https://images-assets.nasa.gov/image/PIA001/PIA001~thumb.jpg".to_owned(),
            local_path: PathBuf::from("assets/mars.jpg"),
            sha256: ArtifactHash::of_slice(b"mars-bytes"),
        };
        let line = attr.to_attribution_markdown_line();
        assert!(!line.contains('\n'));
        assert!(!line.contains('\r'));
        assert!(!line.contains('<'));
        assert!(!line.contains('>'));
        assert!(line.starts_with("- "));

        let rights = attr.to_rights_metadata();
        assert_eq!(rights["rel_path"], "assets/mars.jpg");
        assert_eq!(rights["status"], "cleared");
        assert_eq!(rights["basis"], "open_archive:nasa");
        assert_eq!(rights["license"], "Public Domain (NASA)");
        assert!(rights["attribution"].as_str().is_some_and(|s| !s.contains('\n')));
    }

    #[test]
    fn accepts_case_insensitive_https_and_normalizes_scheme() {
        let normalized =
            validate_open_archive_url("HTTPS://COMMONS.WIKIMEDIA.ORG/wiki/File:Test.png")
                .expect("uppercase https scheme should be accepted");
        assert_eq!(
            normalized,
            "https://commons.wikimedia.org/wiki/File:Test.png"
        );
    }

    #[test]
    #[cfg(unix)]
    fn fetch_https_checked_rejects_dash_symlink_and_existing_dest() {
        let policy = ArchiveRedirectPolicy::default();
        let url = "https://commons.wikimedia.org/wiki/File:Test.png";

        // 1. Refuse "-" (curl stdout sentinel).
        assert!(matches!(
            fetch_https_checked(url, &policy, Some(Path::new("-")), 1024),
            Err(MediaError::Core(vh_core::CoreError::PathConfined(_)))
        ));

        let tmp = tempfile::tempdir().expect("tempdir");

        // 2. Refuse symlink destination without touching symlink target.
        let secret_target = tmp.path().join("target.txt");
        std::fs::write(&secret_target, b"keep-me-intact").expect("write target");
        let link_dest = tmp.path().join("dest-link.bin");
        std::os::unix::fs::symlink(&secret_target, &link_dest).expect("create symlink");
        assert!(matches!(
            fetch_https_checked(url, &policy, Some(&link_dest), 1024),
            Err(MediaError::SymlinkRefused(_))
        ));
        assert_eq!(
            std::fs::read(&secret_target).expect("read target"),
            b"keep-me-intact"
        );

        // 3. Refuse symlinked ancestor directory.
        let real_dir = tmp.path().join("real-dir");
        std::fs::create_dir(&real_dir).expect("create real dir");
        let dir_link = tmp.path().join("dir-link");
        std::os::unix::fs::symlink(&real_dir, &dir_link).expect("create dir symlink");
        let nested_dest = dir_link.join("asset.bin");
        assert!(matches!(
            fetch_https_checked(url, &policy, Some(&nested_dest), 1024),
            Err(MediaError::SymlinkRefused(_))
        ));

        // 4. Refuse pre-existing destination and preserve its contents.
        let existing_dest = tmp.path().join("existing.bin");
        std::fs::write(&existing_dest, b"original-caller-bytes").expect("write existing");
        assert!(matches!(
            fetch_https_checked(url, &policy, Some(&existing_dest), 1024),
            Err(MediaError::TargetExists(_))
        ));
        assert_eq!(
            std::fs::read(&existing_dest).expect("read existing"),
            b"original-caller-bytes"
        );
    }
}
