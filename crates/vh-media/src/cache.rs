//! Cache lifecycle inspection and soft-quarantine pruning (orphan-then-`LRU`, never hard-delete).

use crate::MediaError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_QUOTA_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const DEFAULT_MAX_AGE_DAYS: u64 = 30;

/// Retention rules governing cache inspection and quarantine pruning.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheLifecyclePolicy {
    pub quota_bytes: u64,
    pub max_age_days: u64,
    pub protected_prefixes: Vec<String>,
}

impl Default for CacheLifecyclePolicy {
    fn default() -> Self {
        Self {
            quota_bytes: DEFAULT_QUOTA_BYTES,
            max_age_days: DEFAULT_MAX_AGE_DAYS,
            protected_prefixes: vec!["runtime".to_owned(), "active-jobs".to_owned()],
        }
    }
}

/// Metadata about a single cache entry discovered inside `cache_root`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntryInfo {
    pub rel_path: String,
    pub size_bytes: u64,
    pub age_days: u64,
    pub orphan: bool,
    pub protected: bool,
}

/// Summary report returned by `inspect_cache` and `prune_cache_to_trash`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheCleanupReport {
    pub dry_run: bool,
    pub total_bytes: u64,
    pub retained_bytes: u64,
    pub reclaimed_bytes: u64,
    pub candidates: Vec<CacheEntryInfo>,
    pub quarantined: Vec<String>,
}

struct ScannedEntry {
    info: CacheEntryInfo,
    mtime_nanos: u128,
}

fn normalize_rel_path(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_protected_rel(rel_path: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|raw| {
        let trimmed = raw.trim().trim_matches('/');
        if trimmed.is_empty() {
            return false;
        }
        rel_path == trimmed
            || rel_path
                .strip_prefix(trimmed)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn scan_cache_entries(
    dir: &Path,
    root: &Path,
    now: SystemTime,
    policy: &CacheLifecyclePolicy,
    live_set: &BTreeSet<String>,
    out: &mut Vec<ScannedEntry>,
) -> Result<(), MediaError> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if entry.file_name().to_str() == Some(".trash") && dir == root {
                continue;
            }
            scan_cache_entries(&path, root, now, policy, live_set, out)?;
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let rel_path = normalize_rel_path(&path, root);
        // Never rename through a lossy conversion or a Unix filename containing a backslash.
        if root.join(&rel_path) != path {
            continue;
        }
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        let mtime_nanos = modified
            .duration_since(UNIX_EPOCH)
            .map_or(0, |dur| dur.as_nanos());
        let age_days = now
            .duration_since(modified)
            .map_or(0, |dur| dur.as_secs() / 86_400);
        let protected = is_protected_rel(&rel_path, &policy.protected_prefixes);
        let orphan = !live_set.contains(&rel_path);
        out.push(ScannedEntry {
            info: CacheEntryInfo {
                rel_path,
                size_bytes: meta.len(),
                age_days,
                orphan,
                protected,
            },
            mtime_nanos,
        });
    }
    Ok(())
}

fn plan_cache_cleanup(
    cache_root: &Path,
    policy: &CacheLifecyclePolicy,
    live_rel_paths: &[String],
    dry_run: bool,
) -> Result<CacheCleanupReport, MediaError> {
    if !cache_root.is_dir() {
        return Ok(CacheCleanupReport {
            dry_run,
            total_bytes: 0,
            retained_bytes: 0,
            reclaimed_bytes: 0,
            candidates: Vec::new(),
            quarantined: Vec::new(),
        });
    }

    let live_set: BTreeSet<String> = live_rel_paths
        .iter()
        .map(|s| s.trim().trim_start_matches("./").replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .collect();
    let now = SystemTime::now();
    let mut entries = Vec::new();
    scan_cache_entries(cache_root, cache_root, now, policy, &live_set, &mut entries)?;

    Ok(select_entries(
        entries,
        policy,
        !live_set.is_empty(),
        dry_run,
    ))
}

fn select_entries(
    mut entries: Vec<ScannedEntry>,
    policy: &CacheLifecyclePolicy,
    has_live_manifest: bool,
    dry_run: bool,
) -> CacheCleanupReport {
    let total_bytes: u64 = entries.iter().map(|e| e.info.size_bytes).sum();

    // Sort unprotected entries in eviction order: orphans first, then oldest mtime (LRU).
    entries.sort_by(|left, right| {
        right
            .info
            .orphan
            .cmp(&left.info.orphan)
            .then_with(|| left.mtime_nanos.cmp(&right.mtime_nanos))
            .then_with(|| left.info.rel_path.cmp(&right.info.rel_path))
    });

    let mut remaining_bytes = total_bytes;
    let mut candidates = Vec::new();
    let mut selected_paths = BTreeSet::new();

    // Pass 1: evict expired entries and known orphans (when a live manifest was supplied).
    for entry in &entries {
        if entry.info.protected {
            continue;
        }
        let expired = entry.info.age_days > policy.max_age_days;
        let known_orphan = has_live_manifest && entry.info.orphan;
        if expired || known_orphan {
            remaining_bytes = remaining_bytes.saturating_sub(entry.info.size_bytes);
            selected_paths.insert(entry.info.rel_path.clone());
            candidates.push(entry.info.clone());
        }
    }

    // Pass 2: if still over quota, evict remaining unprotected entries in orphan-then-LRU order.
    if remaining_bytes > policy.quota_bytes {
        for entry in &entries {
            if remaining_bytes <= policy.quota_bytes {
                break;
            }
            if entry.info.protected || selected_paths.contains(&entry.info.rel_path) {
                continue;
            }
            remaining_bytes = remaining_bytes.saturating_sub(entry.info.size_bytes);
            selected_paths.insert(entry.info.rel_path.clone());
            candidates.push(entry.info.clone());
        }
    }

    let reclaimed_bytes: u64 = candidates.iter().map(|c| c.size_bytes).sum();
    let retained_bytes = total_bytes.saturating_sub(reclaimed_bytes);

    CacheCleanupReport {
        dry_run,
        total_bytes,
        retained_bytes,
        reclaimed_bytes,
        candidates,
        quarantined: Vec::new(),
    }
}

/// Inspects `cache_root` without modifying any files and reports orphan-then-`LRU` cleanup candidates.
pub fn inspect_cache(
    cache_root: &Path,
    policy: &CacheLifecyclePolicy,
    live_rel_paths: &[String],
) -> Result<CacheCleanupReport, MediaError> {
    plan_cache_cleanup(cache_root, policy, live_rel_paths, true)
}

/// Quarantines cleanup candidates into `<cache_root>/.trash/<ulid>/...` (never hard-deletes).
pub fn prune_cache_to_trash(
    cache_root: &Path,
    policy: &CacheLifecyclePolicy,
    live_rel_paths: &[String],
) -> Result<CacheCleanupReport, MediaError> {
    let mut report = plan_cache_cleanup(cache_root, policy, live_rel_paths, false)?;
    if report.candidates.is_empty() {
        return Ok(report);
    }

    report.quarantined = quarantine(
        cache_root,
        report
            .candidates
            .iter()
            .map(|entry| entry.rel_path.as_str()),
    )?;
    Ok(report)
}

fn quarantine<'a>(
    root: &Path,
    paths: impl Iterator<Item = &'a str>,
) -> Result<Vec<String>, MediaError> {
    let mut moved = Vec::new();
    let trash = root.join(".trash");
    if trash.is_symlink() || root.is_symlink() {
        return Err(std::io::Error::other("Unsafe cache directory").into());
    }
    std::fs::create_dir_all(&trash)?;
    let batch_id = ulid::Ulid::new().to_string();
    let batch = trash.join(&batch_id);
    std::fs::create_dir(&batch)?;
    for rel in paths {
        let src = root.join(rel);
        if !std::fs::symlink_metadata(&src)?.is_file() {
            return Err(std::io::Error::other("Cache entry changed during pruning").into());
        }
        let dst = batch.join(rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(src, dst)?;
        moved.push(format!(".trash/{batch_id}/{rel}"));
    }
    Ok(moved)
}

/// Apply a single quota across vault, active and archived project caches.
/// Paths in the manifest and returned report are relative to the vault.
pub fn studio_cache(
    vault: &Path,
    live: &BTreeSet<String>,
    prune: bool,
) -> Result<CacheCleanupReport, MediaError> {
    let policy = CacheLifecyclePolicy::default();
    let projects = vault.join("Projects");
    let mut roots = vec![vault.join(".cache")];
    if !projects.is_symlink() {
        for area in ["Active", "Archived"] {
            let parent = projects.join(area);
            if !parent.is_dir() || parent.is_symlink() {
                continue;
            }
            for project in std::fs::read_dir(parent)? {
                let project = project?;
                if project.file_type()?.is_dir() {
                    roots.push(project.path().join(".cache"));
                }
            }
        }
    }

    let mut entries = Vec::new();
    let now = SystemTime::now();

    for root in roots {
        let prefix = normalize_rel_path(&root, vault);
        if !root.is_dir() || root.is_symlink() || vault.join(&prefix) != root {
            continue;
        }
        let start = entries.len();
        scan_cache_entries(&root, &root, now, &policy, &BTreeSet::new(), &mut entries)?;
        for entry in &mut entries[start..] {
            let info = &mut entry.info;
            // Posters are reused by directory lookup and annotations can be attached to
            // messages. Only proxies have explicit orphan semantics.
            info.protected |= info.rel_path.starts_with("originals/");
            let proxy = info.rel_path.starts_with("proxies/");
            info.rel_path = format!("{prefix}/{}", info.rel_path);
            info.protected |= live.contains(&info.rel_path);
            info.orphan = proxy && !info.protected;
        }
    }
    let mut report = select_entries(entries, &policy, true, !prune);
    if prune {
        let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
        for item in &report.candidates {
            // Paths come from the scan above, with one of two fixed root layouts.
            let split = if item.rel_path.starts_with(".cache/") {
                0
            } else {
                3
            };
            let (end, _) = item
                .rel_path
                .match_indices('/')
                .nth(split)
                .expect("cache prefix");
            groups
                .entry(&item.rel_path[..end])
                .or_default()
                .push(&item.rel_path[end + 1..]);
        }
        for (prefix, paths) in groups {
            let moved = quarantine(&vault.join(prefix), paths.into_iter())?;
            report
                .quarantined
                .extend(moved.into_iter().map(|path| format!("{prefix}/{path}")));
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_inspection_and_trash_agree_across_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let files = [
            ".cache/proxies/live.mp4",
            "Projects/Active/a/.cache/poster-frames/post.jpg",
            "Projects/Archived/b/.cache/proxies/lost.mp4",
            "Projects/Active/a/.cache/runtime/session",
            "Projects/Archived/b/original.mp4",
        ];
        for name in files {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"data").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root, root.join("Projects/Active/linked")).unwrap();
        let live = BTreeSet::from([files[0].to_owned()]);
        let dry = studio_cache(root, &live, false).unwrap();
        assert_eq!((dry.total_bytes, dry.reclaimed_bytes), (16, 4));
        assert!(files.iter().all(|path| root.join(path).is_file()));
        assert_eq!(dry.candidates[0].rel_path, files[2]);
        let pruned = studio_cache(root, &live, true).unwrap();
        assert_eq!(pruned.quarantined.len(), 1);
        assert_eq!(
            std::fs::read(root.join(&pruned.quarantined[0])).unwrap(),
            b"data"
        );
        for path in files {
            assert_eq!(root.join(path).is_file(), path != files[2]);
        }
        assert_eq!(studio_cache(root, &live, false).unwrap().total_bytes, 12);
    }

    #[test]
    fn orphan_then_lru_quarantine_respects_protected_prefixes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("runtime")).expect("runtime");
        std::fs::create_dir_all(root.join("proxies")).expect("proxies");

        // Write files with deterministic mtime gaps so LRU order is clear.
        std::fs::write(root.join("runtime/state.bin"), vec![1u8; 100]).expect("protected");
        std::fs::write(root.join("proxies/live-old.mp4"), vec![2u8; 100]).expect("live old");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(root.join("proxies/orphan.mp4"), vec![3u8; 100]).expect("orphan");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(root.join("proxies/live-new.mp4"), vec![4u8; 100]).expect("live new");

        let policy = CacheLifecyclePolicy {
            quota_bytes: 220,
            max_age_days: 30,
            protected_prefixes: vec!["runtime".to_owned(), "active-jobs".to_owned()],
        };
        let live = vec![
            "proxies/live-old.mp4".to_owned(),
            "proxies/live-new.mp4".to_owned(),
        ];

        let dry = inspect_cache(root, &policy, &live).expect("inspect");
        assert!(dry.dry_run);
        assert_eq!(dry.total_bytes, 400);
        assert_eq!(dry.candidates.len(), 2);
        assert_eq!(dry.candidates[0].rel_path, "proxies/orphan.mp4");
        assert_eq!(dry.candidates[1].rel_path, "proxies/live-old.mp4");
        assert_eq!(dry.retained_bytes, 200);
        assert_eq!(dry.reclaimed_bytes, 200);
        assert_eq!(dry.quarantined.len(), 0);

        let pruned = prune_cache_to_trash(root, &policy, &live).expect("prune");
        assert!(!pruned.dry_run);
        assert_eq!(pruned.quarantined.len(), 2);
        assert!(!root.join("proxies/orphan.mp4").exists());
        assert!(!root.join("proxies/live-old.mp4").exists());
        assert!(root.join("proxies/live-new.mp4").is_file());
        assert!(root.join("runtime/state.bin").is_file());
        for rel in &pruned.quarantined {
            assert!(root.join(rel).is_file());
        }
    }
}
