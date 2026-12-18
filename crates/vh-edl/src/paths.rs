//! Project-relative path resolution and confinement helpers for timelines and EDLs.

use crate::{EditDecisionList, EdlError};
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use vh_media::reject_url_or_symlink;
use vh_timeline::{OverlayKind, ProjectTimeline};

/// Returns `true` when `raw` begins with or encodes a network or `FFmpeg` input protocol scheme
/// (such as `http://`, `file:`, `subfile,...:`, `concat:`, `concatf:`, `data:`, `crypto:`,
/// `pipe:`, or `fd:`) that must never be treated as a local filesystem path.
pub(crate) fn is_url_like(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        return true;
    }
    // Any `:` in the first segment before `/` is interpreted by FFmpeg as a protocol specifier
    // (including `file:/etc/passwd`, `subfile,,start,0,,:/etc/passwd`, `concat:...`, `data:...`).
    // Leading `/` (absolute Unix paths) yields an empty first segment and is unaffected.
    if let Some(first_seg) = trimmed.split('/').next()
        && first_seg.contains(':')
    {
        return true;
    }
    false
}

/// Returns `true` when `path` has a still image extension supported for looped V1/V2 inputs.
pub(crate) fn is_still_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp"
            )
        })
}

fn is_project_subdir_name(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "deliverables" | "work" | "ready ones" | "exports" | "renders"
            )
        })
}

/// Infers the owning project root directory from an output path inside `deliverables/`, `work/`,
/// `ready ones/`, `exports/`, or `renders/` (stepping past up to two nested project subdirectories
/// such as `work/exports/`), or falls back to the output file's immediate parent directory.
pub(crate) fn infer_project_dir(dest_path: &Path) -> Option<PathBuf> {
    let parent = dest_path.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    if is_project_subdir_name(parent)
        && let Some(grandparent) = parent.parent()
        && !grandparent.as_os_str().is_empty()
    {
        if is_project_subdir_name(grandparent)
            && let Some(great_grandparent) = grandparent.parent()
            && !great_grandparent.as_os_str().is_empty()
        {
            return Some(great_grandparent.to_path_buf());
        }
        return Some(grandparent.to_path_buf());
    }
    Some(parent.to_path_buf())
}

/// Validates a direct media path passed outside a `project_dir` context (such as
/// `export_vertical_short_9x16`): rejects empty paths, control characters, `FFmpeg` protocol
/// specifiers, `..` traversal components, and symlinks.
pub(crate) fn validate_direct_media_path(raw: &Path) -> Result<(), EdlError> {
    let raw_str = raw.to_string_lossy();
    if raw_str.trim().is_empty() {
        return Err(EdlError::Core(vh_core::CoreError::PathConfined(
            raw.to_path_buf(),
        )));
    }
    if raw_str.contains('\0') || raw_str.contains('\r') || raw_str.contains('\n') {
        return Err(EdlError::AssembleFailed(
            "media path must not contain NUL or newline control characters".to_owned(),
        ));
    }
    if is_url_like(&raw_str) {
        return Err(EdlError::Media(vh_media::MediaError::UrlInputRefused(
            raw_str.into_owned(),
        )));
    }
    for comp in raw.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                raw.to_path_buf(),
            )));
        }
    }
    reject_url_or_symlink(raw)?;
    Ok(())
}

/// Lexically normalizes a relative path against `project_dir`, refusing any `..` escape above
/// `project_dir` or empty targets. Preserves valid absolute paths without `..`.
fn normalize_path_against_project(
    raw: &Path,
    project_dir: &Path,
) -> Result<PathBuf, EdlError> {
    let raw_str = raw.to_string_lossy();
    if raw_str.trim().is_empty() {
        return Err(EdlError::Core(vh_core::CoreError::PathConfined(
            raw.to_path_buf(),
        )));
    }
    if raw_str.contains('\0') || raw_str.contains('\r') || raw_str.contains('\n') {
        return Err(EdlError::AssembleFailed(
            "asset path must not contain NUL or newline control characters".to_owned(),
        ));
    }
    if is_url_like(&raw_str) {
        return Err(EdlError::Media(vh_media::MediaError::UrlInputRefused(
            raw_str.into_owned(),
        )));
    }

    if raw.is_absolute() {
        for comp in raw.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                    raw.to_path_buf(),
                )));
            }
        }
        return Ok(raw.to_path_buf());
    }

    if project_dir.as_os_str().is_empty() {
        return Err(EdlError::Core(vh_core::CoreError::PathConfined(
            raw.to_path_buf(),
        )));
    }

    let mut stack: Vec<&OsStr> = Vec::new();
    for comp in raw.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => stack.push(seg),
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                        raw.to_path_buf(),
                    )));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                    raw.to_path_buf(),
                )));
            }
        }
    }
    if stack.is_empty() {
        return Err(EdlError::Core(vh_core::CoreError::PathConfined(
            raw.to_path_buf(),
        )));
    }

    let mut joined = project_dir.to_path_buf();
    for seg in stack {
        joined.push(seg);
    }
    Ok(joined)
}

/// Verifies on-disk confinement for a resolved path under `project_dir` when `project_dir`
/// exists, catching both intermediate directory symlinks (escaping `project_dir`) and dangling
/// symlinks along the path.
fn verify_confinement_inside_project(
    resolved: &Path,
    project_dir: &Path,
) -> Result<(), EdlError> {
    if !project_dir.exists() {
        return Ok(());
    }
    let canon_root = std::fs::canonicalize(project_dir)?;
    let mut probe = resolved;
    loop {
        if let Ok(meta) = std::fs::symlink_metadata(probe) {
            if meta.file_type().is_symlink() {
                // Dangling symlinks fail canonicalize; live symlinks must remain inside canon_root
                // and leaf symlinks are also rejected by reject_url_or_symlink.
                let Ok(canon_target) = std::fs::canonicalize(probe) else {
                    return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                        resolved.to_path_buf(),
                    )));
                };
                if !canon_target.starts_with(&canon_root) {
                    return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                        resolved.to_path_buf(),
                    )));
                }
            }
            if probe.exists() {
                let canon_probe = std::fs::canonicalize(probe)?;
                if !canon_probe.starts_with(&canon_root) {
                    return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                        resolved.to_path_buf(),
                    )));
                }
                break;
            }
        }
        match probe.parent() {
            Some(parent) => probe = parent,
            None => {
                return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                    resolved.to_path_buf(),
                )));
            }
        }
    }
    Ok(())
}

/// Resolves and validates a single asset path against `project_dir`.
///
/// - Valid absolute paths (with no `..` traversal components) are preserved without forcing them
///   under `project_dir`, so shared vault/library assets continue working; if an absolute path
///   lexically starts with `project_dir`, intermediate symlink confinement is also verified.
/// - Relative paths are normalized against `project_dir`, verified not to traverse above
///   `project_dir` lexically or through intermediate/dangling symlinks, and checked with
///   `reject_url_or_symlink`.
pub(crate) fn resolve_and_validate_path(
    raw: &Path,
    project_dir: &Path,
    enforce_symlink_check: bool,
) -> Result<PathBuf, EdlError> {
    let was_relative = !raw.is_absolute();
    let resolved = normalize_path_against_project(raw, project_dir)?;
    if enforce_symlink_check {
        reject_url_or_symlink(&resolved)?;
    }
    if was_relative
        || (!project_dir.as_os_str().is_empty() && resolved.starts_with(project_dir))
    {
        verify_confinement_inside_project(&resolved, project_dir)?;
    }
    Ok(resolved)
}

fn resolve_path_best_effort(raw: &Path, project_dir: &Path) -> PathBuf {
    if raw.as_os_str().is_empty() || raw.is_absolute() || project_dir.as_os_str().is_empty() {
        return raw.to_path_buf();
    }
    let raw_str = raw.to_string_lossy();
    if raw_str.trim().is_empty() || is_url_like(&raw_str) {
        return raw.to_path_buf();
    }
    match normalize_path_against_project(raw, project_dir) {
        Ok(resolved) => {
            if verify_confinement_inside_project(&resolved, project_dir).is_ok() {
                resolved
            } else {
                raw.to_path_buf()
            }
        }
        Err(_) => raw.to_path_buf(),
    }
}

/// Resolves relative media paths inside `timeline` against `project_dir`:
/// - `video_clips[].asset_path`
/// - `video_clips[].color.lut_path`
/// - `overlays[].source_or_text` when `kind` is `OverlayKind::Image` or `OverlayKind::VideoPip`
/// - `audio_tracks[].asset_path`
///
/// Valid absolute paths are preserved unchanged, and traversing paths that attempt to escape
/// `project_dir` are never collapsed outside `project_dir`.
pub fn resolve_timeline_paths(timeline: &ProjectTimeline, project_dir: &Path) -> ProjectTimeline {
    let mut resolved = timeline.clone();
    for clip in &mut resolved.video_clips {
        clip.asset_path = resolve_path_best_effort(&clip.asset_path, project_dir);
        if let Some(ref lut) = clip.color.lut_path {
            clip.color.lut_path = Some(resolve_path_best_effort(lut, project_dir));
        }
    }
    for ov in &mut resolved.overlays {
        if matches!(ov.kind, OverlayKind::Image | OverlayKind::VideoPip) {
            let trimmed = ov.source_or_text.trim();
            if !trimmed.is_empty() {
                let p = resolve_path_best_effort(Path::new(trimmed), project_dir);
                ov.source_or_text = p.to_string_lossy().into_owned();
            }
        }
    }
    for track in &mut resolved.audio_tracks {
        track.asset_path = resolve_path_best_effort(&track.asset_path, project_dir);
    }
    resolved
}

/// Resolves and strictly validates all media paths inside `timeline` against `project_dir`,
/// returning `Err` if any relative path attempts traversal or symlink escape.
pub(crate) fn resolve_and_validate_timeline_paths(
    timeline: &ProjectTimeline,
    project_dir: &Path,
    enforce_symlink_check: bool,
) -> Result<ProjectTimeline, EdlError> {
    let mut resolved = timeline.clone();
    for clip in &mut resolved.video_clips {
        clip.asset_path =
            resolve_and_validate_path(&clip.asset_path, project_dir, enforce_symlink_check)?;
        if let Some(ref lut) = clip.color.lut_path {
            clip.color.lut_path =
                Some(resolve_and_validate_path(lut, project_dir, enforce_symlink_check)?);
        }
    }
    for ov in &mut resolved.overlays {
        if matches!(ov.kind, OverlayKind::Image | OverlayKind::VideoPip) {
            if ov.source_or_text.contains('\0')
                || ov.source_or_text.contains('\r')
                || ov.source_or_text.contains('\n')
            {
                return Err(EdlError::AssembleFailed(
                    "overlay asset path must not contain NUL or newline control characters"
                        .to_owned(),
                ));
            }
            let trimmed = ov.source_or_text.trim();
            if trimmed.is_empty() {
                return Err(EdlError::Core(vh_core::CoreError::PathConfined(
                    PathBuf::from(&ov.source_or_text),
                )));
            }
            let p = resolve_and_validate_path(
                Path::new(trimmed),
                project_dir,
                enforce_symlink_check,
            )?;
            ov.source_or_text = p.to_string_lossy().into_owned();
        }
    }
    for track in &mut resolved.audio_tracks {
        track.asset_path =
            resolve_and_validate_path(&track.asset_path, project_dir, enforce_symlink_check)?;
    }
    Ok(resolved)
}

/// Resolves relative clip, music bed, and overlay paths inside `edl` against `project_dir`.
/// Valid absolute paths are preserved unchanged, and traversing paths are never collapsed outside
/// `project_dir`.
pub fn resolve_edl_paths(edl: &EditDecisionList, project_dir: &Path) -> EditDecisionList {
    let mut resolved = edl.clone();
    for clip in &mut resolved.clips {
        clip.source_path = resolve_path_best_effort(&clip.source_path, project_dir);
    }
    if let Some(ref music) = resolved.music_bed {
        resolved.music_bed = Some(resolve_path_best_effort(music, project_dir));
    }
    for ov in &mut resolved.overlays {
        ov.source_path = resolve_path_best_effort(&ov.source_path, project_dir);
    }
    resolved
}

/// Resolves and strictly validates all media paths inside `edl` against `project_dir`.
pub(crate) fn resolve_and_validate_edl_paths(
    edl: &EditDecisionList,
    project_dir: &Path,
    enforce_symlink_check: bool,
) -> Result<EditDecisionList, EdlError> {
    let mut resolved = edl.clone();
    for clip in &mut resolved.clips {
        clip.source_path =
            resolve_and_validate_path(&clip.source_path, project_dir, enforce_symlink_check)?;
    }
    if let Some(ref music) = resolved.music_bed {
        resolved.music_bed =
            Some(resolve_and_validate_path(music, project_dir, enforce_symlink_check)?);
    }
    for ov in &mut resolved.overlays {
        ov.source_path =
            resolve_and_validate_path(&ov.source_path, project_dir, enforce_symlink_check)?;
    }
    Ok(resolved)
}
