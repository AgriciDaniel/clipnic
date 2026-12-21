//! Legacy names are accepted on input only.
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

pub const OLD_ID: &str = "video-hub-pro";
pub const SERVER_IDS: [&str; 3] = ["clipnic", OLD_ID, "video_hub_pro"];

pub fn server_id(key: &str) -> bool {
    SERVER_IDS.iter().any(|id| key.eq_ignore_ascii_case(id))
}

pub fn env_key(key: &str) -> &str {
    if env::var_os(key).is_some() {
        return key;
    }
    let old = match key {
        "CLIPNIC_MEASURE_SLUG" => "VHP_MEASURE_SLUG",
        "CLIPNIC_MEASURE_VAULT" => "VHP_MEASURE_VAULT",
        "CLIPNIC_RENDER_DIR" => "VHP_RENDER_DIR",
        "CLIPNIC_RENDER_EXPORT_UI" => "VHP_RENDER_EXPORT_UI",
        "CLIPNIC_RENDER_FIXES" => "VHP_RENDER_FIXES",
        "CLIPNIC_RENDER_NARROW" => "VHP_RENDER_NARROW",
        "CLIPNIC_RENDER_SLUG" => "VHP_RENDER_SLUG",
        "CLIPNIC_RENDER_SMALL" => "VHP_RENDER_SMALL",
        "CLIPNIC_RENDER_STILL" => "VHP_RENDER_STILL",
        "CLIPNIC_RENDER_VAULT" => "VHP_RENDER_VAULT",
        "CLIPNIC_RENDER_WARMUP_SECS" => "VHP_RENDER_WARMUP_SECS",
        "CLIPNIC_V2_DEMO_CLIP" => "VHP_V2_DEMO_CLIP",
        "CLIPNIC_V2_DIR" => "VHP_V2_DIR",
        "CLIPNIC_V2_TOUR_DIR" => "VHP_V2_TOUR_DIR",
        "CLIPNIC_CALLER_PROVIDER" => "VH_CALLER_PROVIDER",
        "CLIPNIC_DARWIN_ALLOW_NETWORK" => "VH_DARWIN_ALLOW_NETWORK",
        "CLIPNIC_DATA_DIR" => "VH_DATA_DIR",
        "CLIPNIC_INSTALL_HOME" => "VH_INSTALL_HOME",
        "CLIPNIC_MCP_HTTP_TOKEN" => "VH_MCP_HTTP_TOKEN",
        "CLIPNIC_AGY_BIN" => "VIDEO_HUB_AGY_BIN",
        "CLIPNIC_CHROME_BIN" => "VIDEO_HUB_CHROME_BIN",
        "CLIPNIC_CLAUDE_BIN" => "VIDEO_HUB_CLAUDE_BIN",
        "CLIPNIC_CODEX_BIN" => "VIDEO_HUB_CODEX_BIN",
        "CLIPNIC_HERDR_BIN" => "VIDEO_HUB_HERDR_BIN",
        "CLIPNIC_PROJECT" => "VIDEO_HUB_PROJECT",
        "CLIPNIC_SANDBOX_IMAGE" => "VIDEO_HUB_SANDBOX_IMAGE",
        "CLIPNIC_SOCK" => "VIDEO_HUB_SOCK",
        "CLIPNIC_VAULT" => "VIDEO_HUB_VAULT",
        _ => return key,
    };
    if env::var_os(old).is_some() { old } else { key }
}

pub fn var_os(key: &str) -> Option<OsString> {
    env::var_os(env_key(key))
}
pub fn var(key: &str) -> Result<String, env::VarError> {
    env::var(env_key(key))
}

pub fn preferred(current: PathBuf, old: PathBuf) -> PathBuf {
    if current
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && old
            .symlink_metadata()
            .is_ok_and(|m| !m.file_type().is_symlink())
    {
        old
    } else {
        current
    }
}

pub fn root(parent: &Path) -> PathBuf {
    preferred(parent.join("clipnic"), parent.join(OLD_ID))
}

pub fn data_root(home: &Path) -> PathBuf {
    if let Some(dir) = var_os("CLIPNIC_DATA_DIR").filter(|s| !s.is_empty()) {
        return dir.into();
    }
    root(
        &env::var_os("XDG_DATA_HOME")
            .filter(|s| !s.is_empty())
            .map_or_else(|| home.join(".local/share"), PathBuf::from),
    )
}

/// Resolves a managed engine, venv, or runtime subpath under Clipnic's data root,
/// falling back per-subpath to legacy `video-hub-pro` when `~/.local/share/clipnic`
/// already exists (for example after installing one new engine like Sculta) while
/// older engines or venvs remain under `~/.local/share/video-hub-pro`.
pub fn data_subpath(home: &Path, rel: impl AsRef<Path>) -> PathBuf {
    let rel = rel.as_ref();
    if let Some(dir) = var_os("CLIPNIC_DATA_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(dir).join(rel);
    }
    let parent = env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map_or_else(|| home.join(".local/share"), PathBuf::from);
    preferred(
        parent.join("clipnic").join(rel),
        parent.join(OLD_ID).join(rel),
    )
}

/// Resolves the canonical write destination under Clipnic's data root without falling back
/// to the legacy `video-hub-pro` namespace. Use for fresh managed-engine installations.
pub fn canonical_data_subpath(home: &Path, rel: impl AsRef<Path>) -> PathBuf {
    let rel = rel.as_ref();
    if let Some(dir) = var_os("CLIPNIC_DATA_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(dir).join(rel);
    }
    let parent = env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map_or_else(|| home.join(".local/share"), PathBuf::from);
    parent.join("clipnic").join(rel)
}

pub fn skill_slug(slug: &str) -> &str {
    if slug == OLD_ID { "clipnic" } else { slug }
}

/// Normalize only the authority and the exact root skill, never arbitrary URI content.
pub fn skill_uri(uri: &str) -> std::borrow::Cow<'_, str> {
    if let Some(path) = uri
        .strip_prefix("skill://video-hub-pro/")
        .or_else(|| uri.strip_prefix("skill://video_hub_pro/"))
    {
        let mut parts = path.splitn(3, '/');
        if let (Some(root @ ("skills" | "skill")), Some(OLD_ID)) = (parts.next(), parts.next()) {
            let mut normalized = format!("skill://clipnic/{root}/clipnic");
            if let Some(rest) = parts.next() {
                normalized.push('/');
                normalized.push_str(rest);
            }
            return normalized.into();
        }
        format!("skill://clipnic/{path}").into()
    } else if let Some(path) = uri.strip_prefix("workflow://video-hub-pro/") {
        format!("workflow://clipnic/{path}").into()
    } else {
        uri.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_subpath_falls_back_per_engine_when_clipnic_dir_exists() {
        let root = env::temp_dir().join(format!("clipnic-compat-test-{}", ulid::Ulid::new()));
        let share = root.join(".local/share");
        let clipnic_sculta = share.join("clipnic/engines/sculta/bin");
        let legacy_motion = share.join("video-hub-pro/engines/huashu-motion");
        std::fs::create_dir_all(&clipnic_sculta).expect("create sculta");
        std::fs::create_dir_all(&legacy_motion).expect("create legacy motion");

        // When only clipnic/engines/sculta exists, sculta resolves under clipnic while
        // existing engines under video-hub-pro remain discoverable via per-subpath fallback.
        assert_eq!(
            preferred(
                share.join("clipnic/engines/sculta/bin"),
                share.join("video-hub-pro/engines/sculta/bin"),
            ),
            clipnic_sculta
        );
        assert_eq!(
            preferred(
                share.join("clipnic/engines/huashu-motion"),
                share.join("video-hub-pro/engines/huashu-motion"),
            ),
            legacy_motion
        );
        // Uninstalled subpaths default to the canonical clipnic path.
        assert_eq!(
            preferred(
                share.join("clipnic/engines/new-engine"),
                share.join("video-hub-pro/engines/new-engine"),
            ),
            share.join("clipnic/engines/new-engine")
        );

        // Symlinked legacy subpaths must never be selected over the canonical path.
        #[cfg(unix)]
        {
            let target = root.join("outside-target");
            std::fs::create_dir_all(&target).expect("create target");
            let sym_old = share.join("video-hub-pro/engines/symlinked-engine");
            std::os::unix::fs::symlink(&target, &sym_old).expect("symlink legacy path");
            let canonical = share.join("clipnic/engines/symlinked-engine");
            assert_eq!(preferred(canonical.clone(), sym_old), canonical);
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
