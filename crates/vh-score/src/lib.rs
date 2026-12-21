use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;
use thiserror::Error;
use vh_core::{
    AnnotationStatus, ArtifactHash, ConfinedPath, CriticStatus, CriticVerdict, ProjectSlug,
    ReviewVerdict, SceneStatus,
};
use vh_ledger::Ledger;
use vh_media::anti_slideshow::{AntiSlideshowConfig, run_anti_slideshow_gate};
use vh_media::{probe_json, reject_url_or_symlink, run_ffmpeg_bounded, sha256_file};
use vh_vault::StudioVault;

#[derive(Debug, Error)]
pub enum ScoreError {
    #[error("ledger error: {0}")]
    Ledger(#[from] vh_ledger::LedgerError),

    #[error("media error: {0}")]
    Media(#[from] vh_media::MediaError),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid verify input: {0}")]
    InvalidInput(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DimensionScore {
    pub id: String,
    pub label: String,
    pub points: u8,
    pub max_points: u8,
    pub passed: bool,
    pub evidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scorecard {
    pub project_slug: ProjectSlug,
    pub artifact_sha256: Option<ArtifactHash>,
    pub total_score: u8,
    pub max_score: u8,
    pub grade: String,
    pub ready_for_human_accept: bool,
    pub measured_lufs: Option<f64>,
    pub measured_resolution: Option<String>,
    #[serde(default)]
    pub critic_verdict: Option<CriticVerdict>,
    pub dimensions: Vec<DimensionScore>,
    pub evaluated_at: String,
}

impl Scorecard {
    pub fn grade_for(score: u8) -> &'static str {
        match score {
            95..=100 => "A+",
            88..=94 => "A",
            80..=87 => "B",
            70..=79 => "C",
            60..=69 => "D",
            _ => "F",
        }
    }
}

/// Consolidated visual, framing, motion-rhythm, and secret-hygiene QC summary for a project.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VisualQcSummary {
    pub black_frame_count: usize,
    pub frozen_frame_count: usize,
    pub is_vfr: bool,
    pub safe_zone_breaches: Vec<String>,
    pub secret_warnings: Vec<String>,
    pub perpetual_motion_warnings: Vec<String>,
}

fn secret_pattern_rules() -> Vec<(&'static str, String)> {
    vec![
        (
            "PEM private key header",
            ["-----BEGIN ", "PRIVATE KEY-----"].concat(),
        ),
        (
            "RSA private key header",
            ["-----BEGIN ", "RSA PRIVATE KEY-----"].concat(),
        ),
        ("OpenAI-style key prefix", ["sk", "-proj-"].concat()),
        ("Anthropic-style key prefix", ["sk", "-ant-"].concat()),
        ("GitHub token prefix", ["gh", "p_"].concat()),
        ("Google API key prefix", ["AI", "zaSy"].concat()),
        ("Slack bot token prefix", ["xo", "xb-"].concat()),
        ("Bearer JWT header", ["Bearer ", "eyJ"].concat()),
    ]
}

fn scan_file_for_secret_patterns(
    proj_dir: &Path,
    rel_path: &Path,
    rel_label: &str,
    rules: &[(&'static str, String)],
    warnings: &mut Vec<String>,
) {
    let Some(confined) = confine_regular_file(proj_dir, rel_path) else {
        return;
    };
    let content = if rel_path == Path::new("work/timeline.json") {
        vh_timeline::read_timeline_json(proj_dir).ok().flatten()
    } else {
        read_bounded_utf8(confined.as_path(), MAX_PROJECT_DOC_BYTES)
    };
    let Some(content) = content else {
        return;
    };
    for (idx, line) in content.lines().enumerate() {
        for (label, needle) in rules {
            if line.contains(needle.as_str()) {
                warnings.push(format!(
                    "{rel_label}:{} matched potential {label} (redacted)",
                    idx + 1
                ));
            }
        }
    }
}

/// Runs visual QC (`blackdetect`, `freezedetect`, `VFR`), overlay safe-zone checks
/// (`0.04..=0.94`), perpetual-motion rhythm checks, and lightweight secret-pattern scans on
/// `PROJECT.md` and `work/timeline.json`.
pub fn run_visual_qc_summary(
    vault: &StudioVault,
    slug: &ProjectSlug,
    media_path: Option<&Path>,
    timeline: Option<&vh_timeline::ProjectTimeline>,
) -> VisualQcSummary {
    let mut summary = VisualQcSummary::default();

    if let Some(mp) = media_path
        && reject_url_or_symlink(mp).is_ok()
        && has_no_symlink_ancestors_and_self(mp)
        && is_regular_non_symlink_file(mp)
        && let Ok(findings) = vh_media::qc::detect_black_and_frozen_frames(mp)
    {
        summary.black_frame_count = findings.black_frames.len();
        summary.frozen_frame_count = findings.frozen_frames.len();
        summary.is_vfr = findings.is_vfr;
    }

    if let Some(tl) = timeline {
        for ov in &tl.overlays {
            let x_ok = (0.04..=0.94).contains(&ov.x_norm);
            let y_ok = (0.04..=0.94).contains(&ov.y_norm);
            if !x_ok || !y_ok {
                summary.safe_zone_breaches.push(format!(
                    "overlay '{}' outside 0.04..=0.94 safe zone (x={:.3}, y={:.3})",
                    ov.overlay_id, ov.x_norm, ov.y_norm
                ));
            }
        }

        let mut consecutive_motion = 0usize;
        for clip in &tl.video_clips {
            let aggressive = !matches!(
                clip.transform.motion_preset,
                vh_timeline::MotionPreset::None | vh_timeline::MotionPreset::ComprehensionHold
            );
            if aggressive {
                consecutive_motion += 1;
                if consecutive_motion > 2 {
                    summary.perpetual_motion_warnings.push(format!(
                        "clip '{}' ('{}') extends aggressive motion streak to {consecutive_motion} clips without a ComprehensionHold",
                        clip.clip_id, clip.label
                    ));
                }
            } else {
                consecutive_motion = 0;
            }
        }
    }

    let proj_dir = vault.project_dir(slug);
    let rules = secret_pattern_rules();
    scan_file_for_secret_patterns(
        &proj_dir,
        Path::new("PROJECT.md"),
        "PROJECT.md",
        &rules,
        &mut summary.secret_warnings,
    );
    scan_file_for_secret_patterns(
        &proj_dir,
        Path::new("work/timeline.json"),
        "work/timeline.json",
        &rules,
        &mut summary.secret_warnings,
    );

    summary
}

/// Source tier from which the active on-disk deliverable for a project was resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ActiveMediaSource {
    /// Newest on-disk file recorded in the project `artifacts` ledger table.
    LedgerArtifact,
    /// Rendered master referenced by `work/timeline.json` and present on disk.
    TimelineMaster,
    /// Newest `.mp4` or `.mov` found by `mtime` in `deliverables/` or `ready ones/`.
    DeliverablesScan,
    /// Pre-promotion candidate cut referenced by `work/production.json` or `work/out/<slug>.mp4`.
    ProductionCandidate,
    /// Explicit local media file passed via `--input`.
    ExplicitInput,
}

impl ActiveMediaSource {
    /// Stable kebab-case identifier for scorecard evidence strings.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LedgerArtifact => "ledger-artifact",
            Self::TimelineMaster => "timeline-master",
            Self::DeliverablesScan => "deliverables-scan",
            Self::ProductionCandidate => "production-candidate",
            Self::ExplicitInput => "explicit-input",
        }
    }
}

/// Active on-disk deliverable resolved for scoring, together with integrity metadata
/// and any non-fatal stale ledger rows whose files are missing from disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedActiveDeliverable {
    pub abs_path: PathBuf,
    pub rel_label: String,
    pub source: ActiveMediaSource,
    pub sha256: Option<ArtifactHash>,
    pub decoded_ok: bool,
    pub ledger_sha_match: Option<bool>,
    pub stale_ledger_entries: Vec<String>,
}

const MAX_PROJECT_DOC_BYTES: u64 = 4 * 1024 * 1024;

fn is_safe_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
}

fn is_regular_non_symlink_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.file_type().is_file() && !meta.file_type().is_symlink())
}

fn has_no_symlink_ancestors_and_self(path: &Path) -> bool {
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
            return false;
        }
    }
    true
}

fn is_supported_deliverable_ext(path: &Path) -> bool {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("mov"))
}

fn has_no_symlink_components_under(root: &Path, rel: &Path) -> bool {
    let mut cursor = root.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                cursor.push(seg);
                let Ok(meta) = std::fs::symlink_metadata(&cursor) else {
                    return false;
                };
                if meta.file_type().is_symlink() {
                    return false;
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

fn confine_regular_file(proj_dir: &Path, candidate: &Path) -> Option<ConfinedPath> {
    if !is_safe_dir(proj_dir) || candidate.as_os_str().is_empty() {
        return None;
    }
    let raw_str = candidate.to_string_lossy();
    let lower = raw_str.to_ascii_lowercase();
    for scheme in [
        "http://", "https://", "rtsp://", "rtmp://", "file://", "concat:", "pipe:",
    ] {
        if lower.starts_with(scheme) {
            return None;
        }
    }

    let confined = ConfinedPath::new(proj_dir, candidate).ok()?;

    if candidate.is_absolute() {
        let rel = candidate
            .strip_prefix(proj_dir)
            .ok()
            .or_else(|| candidate.strip_prefix(confined.root()).ok())?;
        if !has_no_symlink_components_under(confined.root(), rel) {
            return None;
        }
    } else if !has_no_symlink_components_under(proj_dir, candidate) {
        return None;
    }

    if !has_no_symlink_components_under(confined.root(), &confined.relative_to_root()) {
        return None;
    }

    if !is_regular_non_symlink_file(confined.as_path()) {
        return None;
    }

    Some(confined)
}

fn rel_label_from_confined(confined: &ConfinedPath) -> String {
    confined
        .relative_to_root()
        .to_string_lossy()
        .replace('\\', "/")
}

fn probe_has_video_stream(path: &Path) -> bool {
    let Ok(raw) = probe_json(path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    val.get("streams")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|streams| {
            streams.iter().any(|s| {
                s.get("codec_type").and_then(serde_json::Value::as_str) == Some("video")
                    && s.get("width")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0)
                        > 0
                    && s.get("height")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0)
                        > 0
            })
        })
}

fn verify_bounded_decode(abs_path: &Path) -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-v", "error", "-i"])
        .arg(abs_path)
        .args(["-f", "null", "-"]);
    run_ffmpeg_bounded(&mut cmd, 60, "ffmpeg decode").is_ok_and(|out| out.status.success())
}

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    let mut limited = file.take(max_bytes.saturating_add(1));
    limited.read_to_end(&mut buf).ok()?;
    if (buf.len() as u64) > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn push_json_path_field(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    out: &mut Vec<String>,
) {
    if let Some(raw) = obj.get(key).and_then(serde_json::Value::as_str) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_owned());
        }
    }
}

fn resolve_timeline_master(proj_dir: &Path) -> Option<ConfinedPath> {
    confine_regular_file(proj_dir, Path::new("work/timeline.json"))?;
    let raw = vh_timeline::read_timeline_json(proj_dir).ok()??;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let obj = val.as_object()?;

    let mut candidates = Vec::new();
    for key in [
        "rendered_master",
        "master_path",
        "output_path",
        "last_export_path",
        "rendered_master_path",
        "export_path",
    ] {
        push_json_path_field(obj, key, &mut candidates);
    }
    for nested_key in ["render", "export"] {
        if let Some(nested) = obj.get(nested_key).and_then(serde_json::Value::as_object) {
            for key in ["rendered_master", "master_path", "output_path", "path"] {
                push_json_path_field(nested, key, &mut candidates);
            }
        }
    }

    for cand in candidates {
        let cand_path = Path::new(&cand);
        if is_supported_deliverable_ext(cand_path)
            && let Some(confined) = confine_regular_file(proj_dir, cand_path)
        {
            return Some(confined);
        }
    }

    for fallback in ["deliverables/master.mp4", "deliverables/final.mp4"] {
        let fallback_path = Path::new(fallback);
        if let Some(confined) = confine_regular_file(proj_dir, fallback_path) {
            return Some(confined);
        }
    }

    None
}

fn resolve_deliverables_scan(proj_dir: &Path) -> Option<ConfinedPath> {
    if !is_safe_dir(proj_dir) {
        return None;
    }
    let mut best: Option<(SystemTime, String, String, ConfinedPath)> = None;

    for dir_name in ["deliverables", "ready ones"] {
        let dir_rel = Path::new(dir_name);
        if !has_no_symlink_components_under(proj_dir, dir_rel) {
            continue;
        }
        let Ok(confined_dir) = ConfinedPath::new(proj_dir, dir_rel) else {
            continue;
        };
        if !is_safe_dir(confined_dir.as_path()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(confined_dir.as_path()) else {
            continue;
        };

        for entry in entries.flatten() {
            let file_name_os = entry.file_name();
            let file_name = file_name_os.to_string_lossy();
            if file_name.starts_with('.') {
                continue;
            }
            let rel_candidate = dir_rel.join(&file_name_os);
            if !is_supported_deliverable_ext(&rel_candidate) {
                continue;
            }
            let Some(confined) = confine_regular_file(proj_dir, &rel_candidate) else {
                continue;
            };
            let mtime = std::fs::symlink_metadata(confined.as_path())
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            let rel_label = rel_label_from_confined(&confined);
            let name_owned = file_name.into_owned();

            let is_better = best.as_ref().is_none_or(|(best_mtime, best_name, best_rel, _)| {
                (mtime, &name_owned, &rel_label) > (*best_mtime, best_name, best_rel)
            });
            if is_better {
                best = Some((mtime, name_owned, rel_label, confined));
            }
        }
    }

    best.map(|(_, _, _, confined)| confined)
}

fn build_unregistered_resolved(
    confined: &ConfinedPath,
    source: ActiveMediaSource,
    stale_ledger_entries: Vec<String>,
) -> ResolvedActiveDeliverable {
    let abs_path = confined.as_path().to_path_buf();
    let rel_label = rel_label_from_confined(confined);
    let sha256 = sha256_file(&abs_path).ok();
    let decoded_ok = sha256.is_some()
        && probe_has_video_stream(&abs_path)
        && verify_bounded_decode(&abs_path);
    ResolvedActiveDeliverable {
        abs_path,
        rel_label,
        source,
        sha256,
        decoded_ok,
        ledger_sha_match: None,
        stale_ledger_entries,
    }
}

fn resolve_production_candidate(proj_dir: &Path, slug: Option<&str>) -> Option<ConfinedPath> {
    if let Some(prod_confined) = confine_regular_file(proj_dir, Path::new("work/production.json"))
        && let Some(raw) = read_bounded_utf8(prod_confined.as_path(), MAX_PROJECT_DOC_BYTES)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(out_rel) = val.get("output").and_then(serde_json::Value::as_str)
    {
        let cand_path = Path::new(out_rel.trim());
        if is_supported_deliverable_ext(cand_path)
            && let Some(confined) = confine_regular_file(proj_dir, cand_path)
        {
            return Some(confined);
        }
    }
    if let Some(s) = slug {
        let fallback = format!("work/out/{s}.mp4");
        if let Some(confined) = confine_regular_file(proj_dir, Path::new(&fallback)) {
            return Some(confined);
        }
    }
    None
}

fn score_storyboard_plan(proj_dir: &Path) -> Option<(u8, String)> {
    let sb_confined = confine_regular_file(proj_dir, Path::new("work/storyboard.json"))?;
    let raw = read_bounded_utf8(sb_confined.as_path(), MAX_PROJECT_DOC_BYTES)?;
    let sb: vh_core::HybridStoryboard = serde_json::from_str(&raw).ok()?;
    if sb.shots.is_empty() {
        return None;
    }

    let prod_good_shots: std::collections::HashSet<String> = confine_regular_file(
        proj_dir,
        Path::new("work/production.json"),
    )
    .and_then(|c| read_bounded_utf8(c.as_path(), MAX_PROJECT_DOC_BYTES))
    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
    .and_then(|v| v.get("units").and_then(serde_json::Value::as_array).cloned())
    .map(|units| {
        units
            .into_iter()
            .filter_map(|u| {
                let id = u.get("id").and_then(serde_json::Value::as_str)?;
                let st = u.get("state").and_then(serde_json::Value::as_str)?;
                matches!(st, "ok" | "cached").then(|| id.to_owned())
            })
            .collect()
    })
    .unwrap_or_default();

    let total = sb.shots.len();
    let directed = sb
        .shots
        .iter()
        .filter(|s| {
            s.direction
                .as_deref()
                .is_some_and(|d| !d.trim().is_empty())
                && !s.design_brain_justification.trim().is_empty()
        })
        .count();
    let produced = sb
        .shots
        .iter()
        .filter(|s| {
            prod_good_shots.contains(&s.shot_id)
                || s.rendered_clip_path
                    .as_deref()
                    .is_some_and(|rel| confine_regular_file(proj_dir, Path::new(rel)).is_some())
                || confine_regular_file(
                    proj_dir,
                    Path::new(&format!("work/shots/{}/clip.mp4", s.shot_id)),
                )
                .is_some()
        })
        .count();

    let prod_ratio = (produced as f64) / (total as f64);
    let dir_pts: u8 = if directed == total {
        5
    } else if directed > 0 {
        3
    } else {
        1
    };
    let pts = ((prod_ratio * 10.0).round() as u8 + dir_pts).min(15);
    Some((
        pts,
        format!(
            "storyboard: {produced}/{total} shots produced; {directed}/{total} directed with Design Brain justification (work/storyboard.json)"
        ),
    ))
}

fn build_explicit_input_resolved(
    input: &Path,
    stale_ledger_entries: Vec<String>,
) -> Result<ResolvedActiveDeliverable, ScoreError> {
    reject_url_or_symlink(input)
        .map_err(|e| ScoreError::InvalidInput(format!("rejected input path: {e}")))?;
    if !has_no_symlink_ancestors_and_self(input) || !is_regular_non_symlink_file(input) {
        return Err(ScoreError::InvalidInput(
            "input path is missing, not a regular file, or traverses a symlink".to_owned(),
        ));
    }
    let abs_path = std::fs::canonicalize(input)
        .map_err(|e| ScoreError::InvalidInput(format!("could not resolve input path: {e}")))?;
    if !is_regular_non_symlink_file(&abs_path) {
        return Err(ScoreError::InvalidInput(
            "resolved input path is not a regular non-symlink file".to_owned(),
        ));
    }
    if !probe_has_video_stream(&abs_path) || !verify_bounded_decode(&abs_path) {
        return Err(ScoreError::InvalidInput(
            "input file has no decodable video stream".to_owned(),
        ));
    }
    let rel_label = abs_path
        .file_name()
        .map_or_else(|| "input.mp4".to_owned(), |n| n.to_string_lossy().into_owned());
    let sha256 = sha256_file(&abs_path).ok();
    let decoded_ok = sha256.is_some();
    Ok(ResolvedActiveDeliverable {
        abs_path,
        rel_label,
        source: ActiveMediaSource::ExplicitInput,
        sha256,
        decoded_ok,
        ledger_sha_match: None,
        stale_ledger_entries,
    })
}

fn resolve_active_deliverable_inner(
    proj_dir: &Path,
    artifacts: &[vh_ledger::ArtifactRecord],
    slug: Option<&str>,
) -> (Option<ResolvedActiveDeliverable>, Vec<String>) {
    if !is_safe_dir(proj_dir) {
        return (None, Vec::new());
    }
    let mut stale_ledger_entries = Vec::new();
    let mut chosen_ledger: Option<(&vh_ledger::ArtifactRecord, ConfinedPath)> = None;

    for art in artifacts {
        if let Some(confined) = confine_regular_file(proj_dir, Path::new(&art.rel_path)) {
            if chosen_ledger.is_none() {
                chosen_ledger = Some((art, confined));
            }
        } else {
            stale_ledger_entries.push(art.rel_path.clone());
        }
    }

    if let Some((art, confined)) = chosen_ledger {
        let abs_path = confined.as_path().to_path_buf();
        let rel_label = rel_label_from_confined(&confined);
        let rehash = sha256_file(&abs_path).ok();
        let sha_match = rehash.is_some_and(|h| h == art.sha256);
        let resolved = ResolvedActiveDeliverable {
            abs_path,
            rel_label,
            source: ActiveMediaSource::LedgerArtifact,
            sha256: rehash.or(Some(art.sha256)),
            decoded_ok: art.decoded_ok && sha_match,
            ledger_sha_match: Some(sha_match),
            stale_ledger_entries: stale_ledger_entries.clone(),
        };
        return (Some(resolved), stale_ledger_entries);
    }

    if let Some(confined) = resolve_timeline_master(proj_dir) {
        let resolved = build_unregistered_resolved(
            &confined,
            ActiveMediaSource::TimelineMaster,
            stale_ledger_entries.clone(),
        );
        return (Some(resolved), stale_ledger_entries);
    }

    if let Some(confined) = resolve_deliverables_scan(proj_dir) {
        let resolved = build_unregistered_resolved(
            &confined,
            ActiveMediaSource::DeliverablesScan,
            stale_ledger_entries.clone(),
        );
        return (Some(resolved), stale_ledger_entries);
    }

    if let Some(confined) = resolve_production_candidate(proj_dir, slug) {
        let resolved = build_unregistered_resolved(
            &confined,
            ActiveMediaSource::ProductionCandidate,
            stale_ledger_entries.clone(),
        );
        return (Some(resolved), stale_ledger_entries);
    }

    (None, stale_ledger_entries)
}

/// Resolves the active on-disk deliverable for a project using deterministic 4-tier priority:
/// 1. Newest existing ledger row in `artifacts` (`ActiveMediaSource::LedgerArtifact`).
/// 2. Rendered master path referenced by `work/timeline.json` (`ActiveMediaSource::TimelineMaster`).
/// 3. Newest `.mp4` or `.mov` in `deliverables/` or `ready ones/` by `mtime`
///    (`ActiveMediaSource::DeliverablesScan`).
/// 4. Pre-promotion candidate cut from `work/production.json` (`ActiveMediaSource::ProductionCandidate`).
///
/// Always refuses symlinks and path traversal via `ConfinedPath` and `symlink_metadata`, and
/// collects any missing or invalid ledger rows as non-fatal `stale_ledger_entries`.
pub fn resolve_active_deliverable(
    proj_dir: &Path,
    artifacts: &[vh_ledger::ArtifactRecord],
) -> Option<ResolvedActiveDeliverable> {
    resolve_active_deliverable_inner(proj_dir, artifacts, None).0
}

/// Measures integrated loudness (`LUFS`) via `ffmpeg -af ebur128` on a local media file
/// with bounded execution and closed stdin.
pub fn measure_integrated_lufs(media_path: &Path) -> Option<f64> {
    reject_url_or_symlink(media_path).ok()?;
    if !has_no_symlink_ancestors_and_self(media_path) || !is_regular_non_symlink_file(media_path) {
        return None;
    }
    let canonical = std::fs::canonicalize(media_path).ok()?;
    if !is_regular_non_symlink_file(&canonical) {
        return None;
    }
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-nostats", "-i"])
        .arg(&canonical)
        .args(["-filter_complex", "ebur128", "-f", "null", "-"]);
    let out = run_ffmpeg_bounded(&mut cmd, 60, "ffmpeg ebur128").ok()?;
    if !out.status.success() {
        return None;
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Look for summary line: "    I:         -14.2 LUFS"
    let mut last_i: Option<f64> = None;
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("I:")
            && let Some(num_str) = rest.split_whitespace().next()
            && let Ok(val) = num_str.parse::<f64>()
            && val.is_finite()
        {
            last_i = Some(val);
        }
    }
    last_i
}

/// Runs the deterministic 6-dimension Scout Verifier rubric against a project and its active
/// on-disk deliverable (or pre-promotion production candidate), producing a weighted `0..=100`
/// `Scorecard` with exact measured evidence.
pub fn evaluate_project(vault: &StudioVault, ledger: &Ledger, slug: &ProjectSlug) -> Result<Scorecard, ScoreError> {
    evaluate_project_with_input(vault, ledger, slug, None)
}

/// Runs the deterministic 6-dimension Scout Verifier rubric with an optional explicit local
/// video file (`--input`), falling back to ledger artifacts, timeline masters, deliverables,
/// and `work/production.json` candidate outputs.
pub fn evaluate_project_with_input(
    vault: &StudioVault,
    ledger: &Ledger,
    slug: &ProjectSlug,
    explicit_input: Option<&Path>,
) -> Result<Scorecard, ScoreError> {
    let project = ledger.get_project(slug)?;
    let artifacts = ledger.list_artifacts(slug)?;
    let scenes = ledger.list_scene_cards(slug)?;
    let annotations = ledger.list_annotations(slug)?;
    let reviews = ledger.list_reviews(slug)?;
    let approvals = ledger.list_approvals(slug)?;

    let proj_dir = vault.project_dir(slug);
    let (resolved, stale_ledger_entries) = if let Some(input_path) = explicit_input {
        let mut stale = Vec::new();
        for art in &artifacts {
            if confine_regular_file(&proj_dir, Path::new(&art.rel_path)).is_none() {
                stale.push(art.rel_path.clone());
            }
        }
        let item = build_explicit_input_resolved(input_path, stale.clone())?;
        (Some(item), stale)
    } else {
        resolve_active_deliverable_inner(&proj_dir, &artifacts, Some(slug.as_str()))
    };
    let latest_sha = resolved.as_ref().and_then(|r| r.sha256);

    // 1. Technical Decode & Integrity (20 pts)
    let deliverables_dir = proj_dir.join("deliverables");
    let mut tech_pts: u8 = 0;
    let media_abs_path = resolved.as_ref().map(|r| r.abs_path.clone());
    let mut tech_ev = if let Some(ref active) = resolved {
        let no_orphan_stage = if is_safe_dir(&proj_dir) && is_safe_dir(&deliverables_dir) {
            std::fs::read_dir(&deliverables_dir).ok().is_none_or(|rd| {
                rd.flatten()
                    .all(|e| !e.file_name().to_string_lossy().starts_with(".vh-stage-"))
            })
        } else {
            !std::fs::symlink_metadata(&deliverables_dir)
                .is_ok_and(|m| m.file_type().is_symlink())
        };
        if active.decoded_ok {
            tech_pts += 10;
        }
        let hash_ok = match active.source {
            ActiveMediaSource::LedgerArtifact => active.ledger_sha_match.unwrap_or(false),
            ActiveMediaSource::TimelineMaster
            | ActiveMediaSource::DeliverablesScan
            | ActiveMediaSource::ProductionCandidate
            | ActiveMediaSource::ExplicitInput => active.sha256.is_some(),
        };
        if hash_ok {
            tech_pts += 7;
        }
        if no_orphan_stage {
            tech_pts += 3;
        }
        let hash_label = match active.source {
            ActiveMediaSource::LedgerArtifact => format!("sha256_match={hash_ok}"),
            ActiveMediaSource::TimelineMaster
            | ActiveMediaSource::DeliverablesScan
            | ActiveMediaSource::ProductionCandidate
            | ActiveMediaSource::ExplicitInput => {
                format!("sha256_computed={hash_ok}")
            }
        };
        format!(
            "source={} file={} decoded={} {hash_label} clean_staging={no_orphan_stage}",
            active.source.as_str(),
            active.rel_label,
            active.decoded_ok
        )
    } else if stale_ledger_entries.is_empty() {
        String::from("No promoted artifact yet")
    } else {
        format!(
            "Artifact missing on disk: {}",
            stale_ledger_entries.join(", ")
        )
    };
    if resolved.is_some() && !stale_ledger_entries.is_empty() {
        let _ = write!(
            tech_ev,
            " | stale_ledger_rows={} (cleanup note: missing on disk: {})",
            stale_ledger_entries.len(),
            stale_ledger_entries.join(", ")
        );
    }

    // 2. Audio & Loudness (20 pts: aligned with /video-polish target -14.0 +/- 0.5 LUFS stereo)
    let mut audio_pts: u8 = 0;
    let mut measured_lufs = None;
    let audio_ev = if let Some(ref mp) = media_abs_path {
        if let Some(lufs) = measure_integrated_lufs(mp) {
            measured_lufs = Some(lufs);
            let delta = (lufs - (-14.0)).abs();
            if delta <= 0.5 {
                audio_pts = 20;
            } else if delta <= 1.5 {
                audio_pts = 17;
            } else if delta <= 3.5 {
                audio_pts = 12;
            } else {
                audio_pts = 6;
            }
            format!("Measured stereo loudness: {lufs:.1} LUFS (target -14.0 +/- 0.3)")
        } else {
            audio_pts = 6;
            String::from("Audio stream present or silent; ebur128 summary unavailable")
        }
    } else {
        String::from("Awaiting promoted media for ebur128 loudness check")
    };

    // 3. Visual, Framing & Anti-Slop QC (15 pts: 8 resolution + 3 visual checks/contact sheet + 4 blind Design Brain critic)
    let latest_critic_record = ledger.latest_critic_verdict(slug)?;
    let (matching_critic, critic_pts, critic_label): (Option<CriticVerdict>, u8, &str) =
        match (latest_critic_record, latest_sha) {
            (None, _) => (None, 0, "pending"),
            (Some(rec), _) if rec.artifact_sha256.is_none() => (None, 0, "unhashed"),
            (Some(rec), Some(active_sha)) if rec.artifact_sha256 == Some(active_sha) => {
                let (pts, label) = match rec.verdict.status {
                    CriticStatus::Ship => (4, "ship"),
                    CriticStatus::Revise => (0, "revise"),
                    CriticStatus::Reject => (0, "reject"),
                };
                (Some(rec.verdict), pts, label)
            }
            (Some(_), _) => (None, 0, "stale"),
        };
    let checks_dir = deliverables_dir.join("checks");
    let has_visual_checks = is_safe_dir(&proj_dir)
        && is_safe_dir(&deliverables_dir)
        && is_safe_dir(&checks_dir)
        && std::fs::read_dir(&checks_dir).is_ok_and(|rd| {
            rd.flatten().any(|e| {
                let path = e.path();
                is_regular_non_symlink_file(&path)
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            })
        });
    let mut vis_pts: u8 = 0;
    let mut measured_resolution = None;
    let vis_ev = if let Some(ref mp) = media_abs_path {
        if let Ok(raw) = probe_json(mp)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(streams) = val.get("streams").and_then(serde_json::Value::as_array)
            && let Some(v) = streams
                .iter()
                .find(|s| s.get("codec_type").and_then(serde_json::Value::as_str) == Some("video"))
        {
            let w = v.get("width").and_then(serde_json::Value::as_u64).unwrap_or(0);
            let h = v.get("height").and_then(serde_json::Value::as_u64).unwrap_or(0);
            let fps = v
                .get("r_frame_rate")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("?");
            if w > 0 && h > 0 {
                measured_resolution = Some(format!("{w}x{h}@{fps}"));
            }
            let res_pts: u8 = if h >= 1080 {
                8
            } else if h >= 720 {
                6
            } else if h > 0 {
                4
            } else {
                0
            };
            let check_pts: u8 = if has_visual_checks { 3 } else { 0 };
            let anti_slideshow_label: String =
                match run_anti_slideshow_gate(mp, &AntiSlideshowConfig::default()) {
                    Ok(report) if report.pass => String::from("pass"),
                    Ok(report) => format!(
                        "warn (longest_freeze={}ms static_ratio={:.2})",
                        report.longest_frozen_ms, report.static_frame_ratio
                    ),
                    Err(err) => format!("warn (error: {err})"),
                };
            vis_pts = (res_pts + check_pts + critic_pts).min(15);
            format!(
                "Video {w}x{h}@{fps} | contact_checks={has_visual_checks} | design_critic={critic_label} | anti_slideshow={anti_slideshow_label}"
            )
        } else {
            String::from("Could not inspect video stream via ffprobe")
        }
    } else {
        String::from("Awaiting promoted media for stream probe")
    };

    // 4. Story & Plan Coverage (15 pts)
    let (plan_pts, plan_ev) = if !scenes.is_empty() {
        let ready_or_ok = scenes
            .iter()
            .filter(|s| matches!(s.status, SceneStatus::ReadyToWatch | SceneStatus::Approved))
            .count();
        let with_criteria = scenes
            .iter()
            .filter(|s| !s.acceptance_criteria.is_empty())
            .count();
        let ratio = (ready_or_ok as f64) / (scenes.len() as f64);
        let pts = (ratio * 10.0).round() as u8 + if with_criteria == scenes.len() { 5 } else { 2 };
        (
            pts.min(15),
            format!(
                "{ready_or_ok}/{} scenes ready/approved; {with_criteria}/{} have acceptance criteria",
                scenes.len(),
                scenes.len()
            ),
        )
    } else if let Some(sb_score) = score_storyboard_plan(&proj_dir) {
        sb_score
    } else {
        (5, String::from("No Plan scene cards defined yet"))
    };

    // 5. Review Notes & Dissent (15 pts)
    let open_notes = annotations
        .iter()
        .filter(|a| matches!(a.status, AnnotationStatus::Open | AnnotationStatus::Dispatched))
        .count();
    let fail_reviews = reviews
        .iter()
        .filter(|r| r.verdict == ReviewVerdict::Fail)
        .count();
    let pass_reviews = reviews
        .iter()
        .filter(|r| r.verdict == ReviewVerdict::Pass)
        .count();
    let review_pts: u8 = if fail_reviews > 0 {
        3
    } else if open_notes == 0 && pass_reviews > 0 {
        15
    } else if open_notes == 0 {
        11
    } else {
        7
    };
    let review_ev = format!(
        "open_notes={open_notes} pass_reviews={pass_reviews} fail_reviews={fail_reviews}"
    );

    // 6. Governance & Provenance (15 pts)
    let md_exists = confine_regular_file(&proj_dir, Path::new("PROJECT.md")).is_some();
    let vh_json_exists =
        confine_regular_file(&proj_dir, Path::new(vh_vault::project_json_name(&proj_dir)))
            .is_some();
    let pending_approvals = approvals
        .iter()
        .filter(|a| a.human_decision == vh_core::ApprovalDecision::Pending)
        .count();
    let mut gov_pts: u8 = 0;
    if md_exists {
        gov_pts += 6;
    }
    if vh_json_exists {
        gov_pts += 4;
    }
    if pending_approvals == 0 {
        gov_pts += 5;
    } else {
        gov_pts += 2;
    }
    let gov_ev = format!(
        "stage={} obsidian_md={} pending_approvals={pending_approvals}",
        project.stage.as_str(),
        md_exists
    );

    let dimensions = vec![
        DimensionScore {
            id: "technical".to_owned(),
            label: "Technical Decode & SHA-256".to_owned(),
            points: tech_pts,
            max_points: 20,
            passed: tech_pts >= 17,
            evidence: tech_ev,
        },
        DimensionScore {
            id: "audio".to_owned(),
            label: "Audio & Loudness (LUFS)".to_owned(),
            points: audio_pts,
            max_points: 20,
            passed: audio_pts >= 14,
            evidence: audio_ev,
        },
        DimensionScore {
            id: "visual".to_owned(),
            label: "Visual & Framing".to_owned(),
            points: vis_pts,
            max_points: 15,
            passed: vis_pts >= 12,
            evidence: vis_ev,
        },
        DimensionScore {
            id: "plan".to_owned(),
            label: "Story & Plan Coverage".to_owned(),
            points: plan_pts,
            max_points: 15,
            passed: plan_pts >= 10,
            evidence: plan_ev,
        },
        DimensionScore {
            id: "review".to_owned(),
            label: "Review Notes & Dissent".to_owned(),
            points: review_pts,
            max_points: 15,
            passed: fail_reviews == 0 && open_notes == 0,
            evidence: review_ev,
        },
        DimensionScore {
            id: "governance".to_owned(),
            label: "Governance & Provenance".to_owned(),
            points: gov_pts,
            max_points: 15,
            passed: md_exists && vh_json_exists,
            evidence: gov_ev,
        },
    ];

    let total_score: u8 = dimensions.iter().map(|d| d.points).sum();
    let max_score: u8 = dimensions.iter().map(|d| d.max_points).sum();
    let critic_approved = matching_critic
        .as_ref()
        .is_some_and(|c| c.status == CriticStatus::Ship);
    let ready_for_human_accept = total_score >= 80
        && fail_reviews == 0
        && tech_pts >= 17
        && critic_approved
        && measured_resolution.is_some();

    Ok(Scorecard {
        project_slug: slug.clone(),
        artifact_sha256: latest_sha,
        total_score,
        max_score,
        grade: Scorecard::grade_for(total_score).to_owned(),
        ready_for_human_accept,
        measured_lufs,
        measured_resolution,
        critic_verdict: matching_critic,
        dimensions,
        evaluated_at: Timestamp::now().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::time::Duration;
    use vh_core::{ClientRequestId, ProjectKind};
    use vh_media::{GuardConfig, guarded_trim_and_promote};

    #[test]
    fn evaluates_real_promoted_clip_with_measured_lufs_and_resolution() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        let slug = ProjectSlug::parse("score-demo").expect("slug");
        let proj = ledger
            .create_project(
                &slug,
                "Score Demo",
                ProjectKind::Recorded,
                "Projects/Active/score-demo",
                &ClientRequestId::generate(),
            )
            .expect("create");
        let dir = vault.scaffold_project_dirs(&slug).expect("dirs");
        let src = tmp.path().join("src.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-y", "-v", "error", "-f", "lavfi", "-i",
                "testsrc=duration=2:size=1280x720:rate=30",
                "-f", "lavfi", "-i",
                "sine=frequency=440:duration=2,volume=-11dB",
                "-c:v", "libx264", "-c:a", "aac",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(st.success());

        let dest = ConfinedPath::new(&dir.join("deliverables"), Path::new("v1.mp4")).expect("dest");
        let (sha, probe) =
            guarded_trim_and_promote(&src, &dest, 0.0, Some(2.0), &GuardConfig::default())
                .expect("promote");
        ledger
            .record_promoted_artifact(
                &slug,
                sha,
                "deliverables/v1.mp4",
                "cut",
                &probe,
                "Rune",
                &ClientRequestId::generate(),
            )
            .expect("record");
        let arts = ledger.list_artifacts(&slug).expect("arts");
        vault.project_obsidian_view(&proj, &arts, &[]).expect("obsidian");

        let card = evaluate_project(&vault, &ledger, &slug).expect("score");
        assert!(card.total_score >= 63, "expected >= 63 on unmastered clip without critic, got {}", card.total_score);
        assert!(!card.ready_for_human_accept);
        assert!(card.measured_lufs.is_some());
        assert_eq!(card.measured_resolution.as_deref(), Some("1280x720@30/1"));
        assert_eq!(card.dimensions.len(), 6);
    }

    #[test]
    fn visual_qc_summary_detects_safe_zone_perpetual_motion_and_secrets() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let slug = ProjectSlug::parse("qc-guard").expect("slug");
        let proj_dir = vault.scaffold_project_dirs(&slug).expect("scaffold");

        // Dynamically assemble a synthetic key header so no literal secret ever sits in source.
        let synthetic_pem = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
        let synthetic_bearer = ["Bearer ", "eyJ", "syntheticPayload"].concat();
        std::fs::write(
            proj_dir.join("PROJECT.md"),
            format!("# Notes\n{synthetic_pem}\n"),
        )
        .expect("write project md");
        std::fs::write(
            proj_dir.join("work/timeline.json"),
            format!("{{\"note\":\"{synthetic_bearer}\"}}\n"),
        )
        .expect("write timeline json");

        let mut clip_one =
            vh_timeline::VideoTrackClip::new(proj_dir.join("inputs/a.mp4"), "One".into(), 2_000);
        clip_one.transform.motion_preset = vh_timeline::MotionPreset::SlowPushIn;
        let mut clip_two =
            vh_timeline::VideoTrackClip::new(proj_dir.join("inputs/b.mp4"), "Two".into(), 2_000);
        clip_two.transform.motion_preset = vh_timeline::MotionPreset::ProofPunchIn;
        let mut clip_three =
            vh_timeline::VideoTrackClip::new(proj_dir.join("inputs/c.mp4"), "Three".into(), 2_000);
        clip_three.transform.motion_preset = vh_timeline::MotionPreset::StakesPush;

        let timeline = vh_timeline::ProjectTimeline {
            title: "QC Guard".into(),
            video_clips: vec![clip_one, clip_two, clip_three],
            overlays: vec![
                vh_timeline::OverlayClip {
                    overlay_id: "ov-safe".into(),
                    kind: vh_timeline::OverlayKind::LowerThird,
                    source_or_text: "Safe".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    x_norm: 0.10,
                    y_norm: 0.80,
                    scale: 1.0,
                    opacity: 1.0,
                },
                vh_timeline::OverlayClip {
                    overlay_id: "ov-edge".into(),
                    kind: vh_timeline::OverlayKind::TextTitle,
                    source_or_text: "Too High".into(),
                    start_ms: 0,
                    duration_ms: 1_000,
                    x_norm: 0.50,
                    y_norm: 0.01,
                    scale: 1.0,
                    opacity: 1.0,
                },
            ],
            ..vh_timeline::ProjectTimeline::default()
        };

        let qc = run_visual_qc_summary(&vault, &slug, None, Some(&timeline));
        assert_eq!(qc.safe_zone_breaches.len(), 1);
        assert!(qc.safe_zone_breaches[0].contains("ov-edge"));
        assert_eq!(qc.perpetual_motion_warnings.len(), 1);
        assert!(qc.perpetual_motion_warnings[0].contains("Three"));
        assert_eq!(qc.secret_warnings.len(), 2);
    }

    fn write_file_with_mtime(path: &Path, bytes: &[u8], secs_since_epoch: u64) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        let mut file = std::fs::File::create(path).expect("create file");
        file.write_all(bytes).expect("write bytes");
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs_since_epoch))
            .expect("set mtime");
    }

    fn synthetic_ledger_row(
        slug: &ProjectSlug,
        rel_path: &str,
        sha256: ArtifactHash,
    ) -> vh_ledger::ArtifactRecord {
        vh_ledger::ArtifactRecord {
            sha256,
            project_slug: slug.clone(),
            rel_path: rel_path.to_owned(),
            artifact_type: "master".to_owned(),
            decoded_ok: true,
            ffprobe_json: "{}".to_owned(),
            produced_by_role: "Rune".to_owned(),
            created_at: Timestamp::now().to_string(),
        }
    }

    #[test]
    fn evaluates_real_deliverable_when_stale_ledger_row_is_missing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        let slug = ProjectSlug::parse("ghost-row-fix").expect("slug");
        let proj = ledger
            .create_project(
                &slug,
                "Ghost Row Fix",
                ProjectKind::Recorded,
                "Projects/Active/ghost-row-fix",
                &ClientRequestId::generate(),
            )
            .expect("create");
        let dir = vault.scaffold_project_dirs(&slug).expect("dirs");

        // Render a real moving clip directly in deliverables/ (not registered as latest ledger row).
        let real_clip = dir.join("deliverables").join("real-v2.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=1280x720:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2,volume=-11dB",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
            ])
            .arg(&real_clip)
            .status()
            .expect("ffmpeg");
        assert!(st.success());
        let expected_sha = sha256_file(&real_clip).expect("sha256 real clip");

        // Insert a stale newer ledger row whose file does NOT exist on disk.
        let ghost_sha = ArtifactHash::of_slice(b"deleted-dec6-ghost-artifact");
        ledger
            .record_promoted_artifact(
                &slug,
                ghost_sha,
                "deliverables/deleted-dec6.mp4",
                "master",
                "{}",
                "Rune",
                &ClientRequestId::generate(),
            )
            .expect("record ghost row");
        let arts = ledger.list_artifacts(&slug).expect("arts");
        vault
            .project_obsidian_view(&proj, &arts, &[])
            .expect("obsidian");

        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard");
        assert!(
            card.total_score >= 63,
            "expected >= 63 with real on-disk deliverable despite stale ledger row, got {} ({})",
            card.total_score,
            card.grade
        );
        assert!(!card.ready_for_human_accept);
        assert_eq!(card.measured_resolution.as_deref(), Some("1280x720@30/1"));
        assert!(card.measured_lufs.is_some());
        assert_eq!(card.artifact_sha256, Some(expected_sha));

        let tech_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "technical")
            .expect("technical dim");
        assert!(
            tech_dim.evidence.contains("deliverables/deleted-dec6.mp4"),
            "expected stale ledger row in technical evidence, got: {}",
            tech_dim.evidence
        );
        assert!(
            tech_dim.evidence.contains("cleanup note"),
            "expected non-fatal cleanup note in technical evidence, got: {}",
            tech_dim.evidence
        );

        let vis_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "visual")
            .expect("visual dim");
        assert!(
            vis_dim.evidence.contains("anti_slideshow=pass"),
            "expected anti_slideshow=pass in visual evidence, got: {}",
            vis_dim.evidence
        );
    }

    #[test]
    fn resolve_active_deliverable_respects_priority_and_refuses_symlinks() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj_dir = tmp.path().join("project-a");
        std::fs::create_dir_all(proj_dir.join("deliverables")).expect("deliverables dir");
        std::fs::create_dir_all(proj_dir.join("ready ones")).expect("ready ones dir");
        std::fs::create_dir_all(proj_dir.join("work")).expect("work dir");
        let slug = ProjectSlug::parse("priority-test").expect("slug");

        // Outside file that symlinks and path traversals must never resolve to.
        let outside_file = tmp.path().join("outside.mp4");
        write_file_with_mtime(&outside_file, b"outside-secret-media", 1_900_000_000);

        // Hidden staging artifacts must be skipped by directory scan.
        write_file_with_mtime(
            &proj_dir.join("deliverables/.vh-stage-tmp.mp4"),
            b"stage-a",
            1_950_000_000,
        );
        write_file_with_mtime(
            &proj_dir.join("ready ones/.proxy-stage-tmp.mov"),
            b"stage-b",
            1_950_000_001,
        );

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                &outside_file,
                proj_dir.join("deliverables/symlink-escape.mp4"),
            )
            .expect("symlink file");
            std::os::unix::fs::symlink(tmp.path(), proj_dir.join("deliverables/symlink-dir"))
                .expect("symlink dir");
        }

        // Unsafe ledger rows (traversal and symlink) must be refused and recorded as stale.
        let unsafe_rows = vec![
            synthetic_ledger_row(
                &slug,
                "../outside.mp4",
                ArtifactHash::of_slice(b"traversal"),
            ),
            synthetic_ledger_row(
                &slug,
                "deliverables/symlink-escape.mp4",
                ArtifactHash::of_slice(b"symlink-file"),
            ),
            synthetic_ledger_row(
                &slug,
                "deliverables/symlink-dir/outside.mp4",
                ArtifactHash::of_slice(b"symlink-dir"),
            ),
        ];
        assert!(resolve_active_deliverable(&proj_dir, &unsafe_rows).is_none());

        // Priority 3: scan deliverables/ and ready ones/ by mtime, tie-broken by filename descending.
        write_file_with_mtime(
            &proj_dir.join("deliverables/a-cut.mp4"),
            b"older-cut",
            1_700_000_100,
        );
        write_file_with_mtime(
            &proj_dir.join("deliverables/b-cut.mp4"),
            b"same-mtime-b",
            1_700_000_100,
        );
        let tie_res = resolve_active_deliverable(&proj_dir, &[]).expect("tie scan");
        assert_eq!(tie_res.source, ActiveMediaSource::DeliverablesScan);
        assert_eq!(tie_res.rel_label, "deliverables/b-cut.mp4");

        write_file_with_mtime(
            &proj_dir.join("ready ones/final-cut.mov"),
            b"newest-ready-cut",
            1_700_000_500,
        );
        let scan_pick = resolve_active_deliverable(&proj_dir, &[]).expect("p3 scan");
        assert_eq!(scan_pick.source, ActiveMediaSource::DeliverablesScan);
        assert_eq!(scan_pick.rel_label, "ready ones/final-cut.mov");
        assert_eq!(scan_pick.stale_ledger_entries.len(), 0);

        // Priority 2: work/timeline.json rendered master beats Priority 3 even with an older mtime,
        // while refusing symlink targets in timeline.json.
        std::fs::write(
            proj_dir.join("work/timeline.json"),
            r#"{"rendered_master":"deliverables/symlink-escape.mp4"}"#,
        )
        .expect("write bad timeline");
        let fallback_to_scan = resolve_active_deliverable(&proj_dir, &[]).expect("fallback p3");
        assert_eq!(fallback_to_scan.source, ActiveMediaSource::DeliverablesScan);
        assert_eq!(fallback_to_scan.rel_label, "ready ones/final-cut.mov");

        write_file_with_mtime(
            &proj_dir.join("deliverables/timeline-master.mp4"),
            b"timeline-master-bytes",
            1_700_000_050,
        );
        std::fs::write(
            proj_dir.join("work/timeline.json"),
            r#"{"rendered_master":"deliverables/timeline-master.mp4"}"#,
        )
        .expect("write valid timeline");
        let timeline_pick = resolve_active_deliverable(&proj_dir, &[]).expect("p2 timeline master");
        assert_eq!(timeline_pick.source, ActiveMediaSource::TimelineMaster);
        assert_eq!(timeline_pick.rel_label, "deliverables/timeline-master.mp4");

        // Priority 1: newest on-disk ledger row beats Priority 2 and Priority 3,
        // skipping a missing newer ledger row and recording it in stale_ledger_entries.
        let ledger_path = proj_dir.join("deliverables/ledger-v1.mp4");
        write_file_with_mtime(&ledger_path, b"ledger-v1-bytes", 1_700_000_010);
        let ledger_sha = sha256_file(&ledger_path).expect("ledger sha");
        let rows = vec![
            synthetic_ledger_row(
                &slug,
                "deliverables/deleted-newest.mp4",
                ArtifactHash::of_slice(b"missing"),
            ),
            synthetic_ledger_row(&slug, "deliverables/ledger-v1.mp4", ledger_sha),
        ];
        let ledger_pick = resolve_active_deliverable(&proj_dir, &rows).expect("p1 ledger artifact");
        assert_eq!(ledger_pick.source, ActiveMediaSource::LedgerArtifact);
        assert_eq!(ledger_pick.rel_label, "deliverables/ledger-v1.mp4");
        assert_eq!(ledger_pick.ledger_sha_match, Some(true));
        assert_eq!(ledger_pick.sha256, Some(ledger_sha));
        assert_eq!(ledger_pick.stale_ledger_entries.len(), 1);
        assert_eq!(
            ledger_pick.stale_ledger_entries[0],
            "deliverables/deleted-newest.mp4"
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_active_deliverable_refuses_symlinked_proj_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_proj = tmp.path().join("real-project");
        let clip_path = real_proj.join("deliverables/final.mp4");
        write_file_with_mtime(&clip_path, b"real-media-bytes", 1_700_000_100);
        let clip_sha = sha256_file(&clip_path).expect("sha256");
        let slug = ProjectSlug::parse("symlink-root-test").expect("slug");
        let rows = vec![synthetic_ledger_row(&slug, "deliverables/final.mp4", clip_sha)];

        assert!(resolve_active_deliverable(&real_proj, &rows).is_some());

        let symlink_proj = tmp.path().join("symlink-project");
        std::os::unix::fs::symlink(&real_proj, &symlink_proj).expect("symlink proj_dir");

        assert!(resolve_active_deliverable(&symlink_proj, &rows).is_none());
        assert!(resolve_active_deliverable(&symlink_proj, &[]).is_none());
    }

    #[test]
    fn resolve_active_deliverable_marks_tampered_ledger_artifact_decoded_false() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj_dir = tmp.path().join("tamper-project");
        let clip_path = proj_dir.join("deliverables/ledger-v1.mp4");
        write_file_with_mtime(&clip_path, b"original-verified-media-bytes", 1_700_000_100);
        let original_sha = sha256_file(&clip_path).expect("original sha256");
        let slug = ProjectSlug::parse("tamper-test").expect("slug");
        let rows = vec![synthetic_ledger_row(
            &slug,
            "deliverables/ledger-v1.mp4",
            original_sha,
        )];

        // Overwrite bytes after ledger recording so on-disk SHA-256 diverges.
        write_file_with_mtime(&clip_path, b"tampered-corrupted-bytes", 1_700_000_200);

        let resolved = resolve_active_deliverable(&proj_dir, &rows).expect("resolved tampered");
        assert_eq!(resolved.source, ActiveMediaSource::LedgerArtifact);
        assert!(!resolved.decoded_ok);
        assert_eq!(resolved.ledger_sha_match, Some(false));
        assert_ne!(resolved.sha256, Some(original_sha));
    }

    #[cfg(unix)]
    #[test]
    fn visual_qc_summary_refuses_symlinked_project_md() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let slug = ProjectSlug::parse("symlink-md-qc").expect("slug");
        let proj_dir = vault.scaffold_project_dirs(&slug).expect("scaffold");

        let outside_secret = tmp.path().join("outside-secret.txt");
        let synthetic_pem = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
        std::fs::write(&outside_secret, format!("{synthetic_pem}\n")).expect("write outside");

        let project_md = proj_dir.join("PROJECT.md");
        let _ = std::fs::remove_file(&project_md);
        std::os::unix::fs::symlink(&outside_secret, &project_md).expect("symlink PROJECT.md");

        let qc = run_visual_qc_summary(&vault, &slug, None, None);
        assert_eq!(qc.secret_warnings.len(), 0);
    }

    #[test]
    fn measure_integrated_lufs_rejects_symlinks_and_urls() {
        assert!(measure_integrated_lufs(Path::new("https://example.com/clip.mp4")).is_none());
        assert!(measure_integrated_lufs(Path::new("file:///tmp/clip.mp4")).is_none());
        assert!(measure_integrated_lufs(Path::new("concat:/tmp/a.mp4|/tmp/b.mp4")).is_none());

        #[cfg(unix)]
        {
            let tmp = tempfile::tempdir().expect("tempdir");
            let real_dir = tmp.path().join("real-dir");
            let real_file = real_dir.join("clip.mp4");
            write_file_with_mtime(&real_file, b"not-even-read", 1_700_000_100);

            let link_file = tmp.path().join("link.mp4");
            std::os::unix::fs::symlink(&real_file, &link_file).expect("symlink file");
            assert!(measure_integrated_lufs(&link_file).is_none());

            let link_dir = tmp.path().join("link-dir");
            std::os::unix::fs::symlink(&real_dir, &link_dir).expect("symlink dir");
            assert!(measure_integrated_lufs(&link_dir.join("clip.mp4")).is_none());
        }
    }

    fn setup_high_scoring_project(
        slug_str: &str,
        static_video: bool,
        critic_status: Option<CriticStatus>,
    ) -> (tempfile::TempDir, StudioVault, Ledger, ProjectSlug) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        let slug = ProjectSlug::parse(slug_str).expect("slug");
        let proj = ledger
            .create_project(
                &slug,
                "Score Gate Test",
                ProjectKind::Recorded,
                &format!("Projects/Active/{slug_str}"),
                &ClientRequestId::generate(),
            )
            .expect("create project");
        let dir = vault.scaffold_project_dirs(&slug).expect("scaffold dirs");

        let (v_filter, duration) = if static_video {
            ("color=c=blue:size=1920x1080:duration=4:rate=30", "4")
        } else {
            ("testsrc=duration=2:size=1920x1080:rate=30", "2")
        };
        let a_filter = format!("sine=frequency=440:duration={duration},volume=-11dB");
        let src = tmp.path().join("src.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin", "-y", "-v", "error", "-f", "lavfi", "-i", v_filter, "-f", "lavfi",
                "-i", &a_filter, "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg");
        assert!(st.success(), "ffmpeg fixture generation failed");

        let dest =
            ConfinedPath::new(&dir.join("deliverables"), Path::new("v1.mp4")).expect("dest");
        let (sha, probe) = guarded_trim_and_promote(
            &src,
            &dest,
            0.0,
            Some(duration.parse::<f64>().expect("duration")),
            &GuardConfig::default(),
        )
        .expect("promote");

        ledger
            .record_promoted_artifact(
                &slug,
                sha,
                "deliverables/v1.mp4",
                "master",
                &probe,
                "Rune",
                &ClientRequestId::generate(),
            )
            .expect("record artifact");

        // Add a contact check PNG so visual check points (3) are awarded.
        let checks_dir = dir.join("deliverables/checks");
        std::fs::create_dir_all(&checks_dir).expect("create checks dir");
        std::fs::write(checks_dir.join("contact.png"), b"png-placeholder")
            .expect("write check png");

        // Record an approved scene card and a passing review so total_score stays >= 80
        // even when critic_pts is 0, isolating the critic and anti-slideshow gates.
        ledger
            .upsert_scene_cards(
                &slug,
                &[vh_core::SceneCard {
                    scene_id: "sc-1".to_owned(),
                    project_slug: slug.clone(),
                    title: "Intro".to_owned(),
                    summary: "Opening hook".to_owned(),
                    acceptance_criteria: vec!["clean 1080p frame".to_owned()],
                    start_ms: 0,
                    duration_ms: 2_000,
                    status: SceneStatus::Approved,
                }],
                &ClientRequestId::generate(),
            )
            .expect("upsert scene card");

        ledger
            .record_review(
                &slug,
                sha,
                "Scout",
                ReviewVerdict::Pass,
                "{}",
                "clean cut",
                &ClientRequestId::generate(),
            )
            .expect("record review");

        if let Some(status) = critic_status {
            let verdict = CriticVerdict {
                reviewer_role: "DesignCritic".to_owned(),
                status,
                slop_flags: Vec::new(),
                findings: vec!["checked contact sheet".to_owned()],
                contact_sheet_path: Some("deliverables/checks/contact.png".to_owned()),
                evaluated_at: Timestamp::now().to_string(),
            };
            ledger
                .record_critic_verdict(&slug, Some(sha), &verdict)
                .expect("record critic verdict");
        }

        let arts = ledger.list_artifacts(&slug).expect("arts");
        vault
            .project_obsidian_view(&proj, &arts, &[])
            .expect("obsidian");

        (tmp, vault, ledger, slug)
    }

    #[test]
    fn critic_revise_blocks_ready_for_human_accept() {
        let (_tmp, vault, ledger, slug) =
            setup_high_scoring_project("critic-revise-gate", false, Some(CriticStatus::Revise));
        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard");
        assert!(
            card.total_score >= 80,
            "expected total_score >= 80 to isolate critic gate, got {}",
            card.total_score
        );
        assert!(
            !card.ready_for_human_accept,
            "CriticStatus::Revise must block ready_for_human_accept"
        );
        let vis_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "visual")
            .expect("visual dim");
        assert!(vis_dim.evidence.contains("design_critic=revise"));
        assert_eq!(
            vis_dim.points, 11,
            "CriticStatus::Revise must not award critic credit (8 res + 3 checks + 0 critic)"
        );
    }

    #[test]
    fn missing_critic_blocks_ready_for_human_accept() {
        let (_tmp, vault, ledger, slug) =
            setup_high_scoring_project("critic-none-gate", false, None);
        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard");
        assert!(
            card.total_score >= 80,
            "expected total_score >= 80 to isolate critic gate, got {}",
            card.total_score
        );
        assert!(
            !card.ready_for_human_accept,
            "missing critic verdict (None) must block ready_for_human_accept"
        );
        let vis_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "visual")
            .expect("visual dim");
        assert!(vis_dim.evidence.contains("design_critic=pending"));
        assert_eq!(
            vis_dim.points, 11,
            "missing critic verdict must not award critic credit (8 res + 3 checks + 0 critic)"
        );
    }

    #[test]
    fn critic_ship_allows_ready_for_human_accept() {
        let (_tmp, vault, ledger, slug) =
            setup_high_scoring_project("critic-ship-gate", false, Some(CriticStatus::Ship));
        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard");
        assert!(
            card.total_score >= 80,
            "expected total_score >= 80, got {}",
            card.total_score
        );
        assert!(
            card.ready_for_human_accept,
            "CriticStatus::Ship should allow ready_for_human_accept when other gates pass"
        );
        let vis_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "visual")
            .expect("visual dim");
        assert!(vis_dim.evidence.contains("design_critic=ship"));
        assert_eq!(vis_dim.points, 15);
    }

    #[test]
    fn failed_anti_slideshow_warns_without_blocking_ready_for_human_accept() {
        let (_tmp, vault, ledger, slug) =
            setup_high_scoring_project("anti-slideshow-warn", true, Some(CriticStatus::Ship));
        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard");
        assert!(
            card.ready_for_human_accept,
            "failed anti-slideshow check should warn, not block ready_for_human_accept (score={})",
            card.total_score
        );
        let vis_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "visual")
            .expect("visual dim");
        assert!(
            vis_dim.evidence.contains("anti_slideshow=warn"),
            "expected anti_slideshow=warn in visual evidence, got: {}",
            vis_dim.evidence
        );
        assert!(
            vis_dim.passed,
            "visual dimension should still pass when anti-slideshow only warns"
        );
    }

    #[test]
    fn stale_critic_ship_for_v1_blocks_ready_for_human_accept_on_v2() {
        let (tmp, vault, mut ledger, slug) =
            setup_high_scoring_project("stale-critic-v2", false, Some(CriticStatus::Ship));

        // Promote a different v2 clip without recording a new critic verdict.
        let dir = vault.project_dir(&slug);
        let src_v2 = tmp.path().join("src-v2.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=2:size=1920x1080:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=660:duration=2,volume=-11dB",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
            ])
            .arg(&src_v2)
            .status()
            .expect("ffmpeg v2");
        assert!(st.success(), "ffmpeg v2 fixture generation failed");

        let dest_v2 =
            ConfinedPath::new(&dir.join("deliverables"), Path::new("v2.mp4")).expect("dest v2");
        let (sha_v2, probe_v2) =
            guarded_trim_and_promote(&src_v2, &dest_v2, 0.0, Some(2.0), &GuardConfig::default())
                .expect("promote v2");
        ledger
            .record_promoted_artifact(
                &slug,
                sha_v2,
                "deliverables/v2.mp4",
                "master",
                &probe_v2,
                "Rune",
                &ClientRequestId::generate(),
            )
            .expect("record v2 artifact");

        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard v2");
        assert_eq!(card.artifact_sha256, Some(sha_v2));
        assert!(
            card.total_score >= 80,
            "expected total_score >= 80 to isolate stale critic gate, got {}",
            card.total_score
        );
        assert!(
            !card.ready_for_human_accept,
            "Ship verdict recorded for v1 must not approve a different v2 artifact"
        );
        assert!(
            card.critic_verdict.is_none(),
            "stale critic verdict must not be reported as the active artifact's verdict"
        );
        let vis_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "visual")
            .expect("visual dim");
        assert!(
            vis_dim.evidence.contains("design_critic=stale"),
            "expected design_critic=stale in visual evidence, got: {}",
            vis_dim.evidence
        );
        assert_eq!(
            vis_dim.points, 11,
            "stale Ship verdict must award 0 critic points (8 res + 3 checks + 0 critic)"
        );
    }

    #[test]
    fn unhashed_critic_ship_blocks_ready_for_human_accept() {
        let (_tmp, vault, mut ledger, slug) =
            setup_high_scoring_project("unhashed-critic-ship", false, None);

        let verdict = CriticVerdict {
            reviewer_role: "DesignCritic".to_owned(),
            status: CriticStatus::Ship,
            slop_flags: Vec::new(),
            findings: vec!["approved without hash".to_owned()],
            contact_sheet_path: Some("deliverables/checks/contact.png".to_owned()),
            evaluated_at: Timestamp::now().to_string(),
        };
        ledger
            .record_critic_verdict(&slug, None, &verdict)
            .expect("record unhashed critic verdict");

        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard");
        assert!(
            card.total_score >= 80,
            "expected total_score >= 80 to isolate unhashed critic gate, got {}",
            card.total_score
        );
        assert!(
            !card.ready_for_human_accept,
            "Ship verdict with no artifact hash must block ready_for_human_accept"
        );
        assert!(
            card.critic_verdict.is_none(),
            "unhashed critic verdict must not be reported as the active artifact's verdict"
        );
        let vis_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "visual")
            .expect("visual dim");
        assert!(
            vis_dim.evidence.contains("design_critic=unhashed"),
            "expected design_critic=unhashed in visual evidence, got: {}",
            vis_dim.evidence
        );
        assert_eq!(
            vis_dim.points, 11,
            "unhashed Ship verdict must award 0 critic points (8 res + 3 checks + 0 critic)"
        );
    }

    #[test]
    fn critic_ship_matching_current_artifact_hash_allows_ready_for_human_accept() {
        let (tmp, vault, mut ledger, slug) =
            setup_high_scoring_project("matching-critic-v2", false, Some(CriticStatus::Ship));

        let dir = vault.project_dir(&slug);
        let src_v2 = tmp.path().join("src-v2.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=2:size=1920x1080:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=660:duration=2,volume=-11dB",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
            ])
            .arg(&src_v2)
            .status()
            .expect("ffmpeg v2");
        assert!(st.success(), "ffmpeg v2 fixture generation failed");

        let dest_v2 =
            ConfinedPath::new(&dir.join("deliverables"), Path::new("v2.mp4")).expect("dest v2");
        let (sha_v2, probe_v2) =
            guarded_trim_and_promote(&src_v2, &dest_v2, 0.0, Some(2.0), &GuardConfig::default())
                .expect("promote v2");
        ledger
            .record_promoted_artifact(
                &slug,
                sha_v2,
                "deliverables/v2.mp4",
                "master",
                &probe_v2,
                "Rune",
                &ClientRequestId::generate(),
            )
            .expect("record v2 artifact");

        let verdict_v2 = CriticVerdict {
            reviewer_role: "DesignCritic".to_owned(),
            status: CriticStatus::Ship,
            slop_flags: Vec::new(),
            findings: vec!["checked v2 contact sheet".to_owned()],
            contact_sheet_path: Some("deliverables/checks/contact.png".to_owned()),
            evaluated_at: Timestamp::now().to_string(),
        };
        ledger
            .record_critic_verdict(&slug, Some(sha_v2), &verdict_v2)
            .expect("record v2 critic verdict");

        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard v2");
        assert_eq!(card.artifact_sha256, Some(sha_v2));
        assert!(
            card.total_score >= 80,
            "expected total_score >= 80, got {}",
            card.total_score
        );
        assert!(
            card.ready_for_human_accept,
            "Ship verdict matching current v2 artifact hash must allow ready_for_human_accept"
        );
        assert!(card.critic_verdict.is_some());
        let vis_dim = card
            .dimensions
            .iter()
            .find(|d| d.id == "visual")
            .expect("visual dim");
        assert!(
            vis_dim.evidence.contains("design_critic=ship"),
            "expected design_critic=ship in visual evidence, got: {}",
            vis_dim.evidence
        );
        assert_eq!(vis_dim.points, 15);
    }

    #[test]
    fn regression_p5_verify_scores_storyboard_and_production_candidate_without_promotion() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        let slug = ProjectSlug::parse("p5-verify-demo").expect("slug");
        let proj = ledger
            .create_project(
                &slug,
                "P5 Verify Demo",
                ProjectKind::Hybrid,
                "Projects/Active/p5-verify-demo",
                &ClientRequestId::generate(),
            )
            .expect("create");
        let dir = vault.scaffold_project_dirs(&slug).expect("dirs");
        vault.project_obsidian_view(&proj, &[], &[]).expect("obsidian");

        let out_dir = dir.join("work/out");
        std::fs::create_dir_all(&out_dir).expect("mkdir work/out");
        let cand_mp4 = out_dir.join("p5-master.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=2:size=1920x1080:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2,volume=-11dB",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&cand_mp4)
            .status()
            .expect("ffmpeg");
        assert!(st.success(), "ffmpeg candidate fixture failed");

        let mut sb = vh_core::HybridStoryboard::starter_hybrid_template("P5 Verify Demo");
        for shot in &mut sb.shots {
            shot.direction = Some("Crisp moving shot".to_owned());
        }
        std::fs::write(
            dir.join("work/storyboard.json"),
            serde_json::to_vec_pretty(&sb).expect("sb json"),
        )
        .expect("write storyboard");
        let units: Vec<serde_json::Value> = sb
            .shots
            .iter()
            .map(|s| serde_json::json!({ "id": s.shot_id, "state": "ok" }))
            .collect();
        std::fs::write(
            dir.join("work/production.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "output": "work/out/p5-master.mp4",
                "units": units
            }))
            .expect("prod json"),
        )
        .expect("write production.json");

        // Zero legacy plan scenes and zero promoted artifacts: must still evaluate the candidate + storyboard.
        let card = evaluate_project(&vault, &ledger, &slug).expect("scorecard");
        let tech = card.dimensions.iter().find(|d| d.id == "technical").expect("tech");
        let vis = card.dimensions.iter().find(|d| d.id == "visual").expect("vis");
        let plan = card.dimensions.iter().find(|d| d.id == "plan").expect("plan");
        assert!(tech.points >= 17, "expected tech >= 17, got {} ({})", tech.points, tech.evidence);
        assert!(tech.evidence.contains("source=production-candidate"), "{}", tech.evidence);
        assert!(vis.points >= 8, "expected vis >= 8, got {} ({})", vis.points, vis.evidence);
        assert!(plan.points >= 14, "expected plan >= 14 from storyboard, got {} ({})", plan.points, plan.evidence);
        assert!(plan.evidence.contains("storyboard:"), "{}", plan.evidence);
        assert!(card.total_score >= 60, "expected total_score >= 60, got {}", card.total_score);

        // Explicit --input override works identically with source=explicit-input.
        let explicit = evaluate_project_with_input(&vault, &ledger, &slug, Some(&cand_mp4))
            .expect("explicit scorecard");
        let exp_tech = explicit
            .dimensions
            .iter()
            .find(|d| d.id == "technical")
            .expect("tech");
        assert!(exp_tech.evidence.contains("source=explicit-input"), "{}", exp_tech.evidence);

        // M6 + L8: refused explicit --input (missing, symlink, or non-video text file) must error cleanly.
        let text_file = tmp.path().join("not-a-video.txt");
        std::fs::write(&text_file, "root:x:0:0:root:/root:/bin/bash\n").expect("write text");
        assert!(
            evaluate_project_with_input(&vault, &ledger, &slug, Some(&text_file)).is_err(),
            "non-video explicit --input must fail instead of recording a scorecard"
        );
        assert!(
            evaluate_project_with_input(&vault, &ledger, &slug, Some(&tmp.path().join("nope.mp4")))
                .is_err(),
            "missing explicit --input must fail instead of returning ok"
        );
        #[cfg(unix)]
        {
            let link = tmp.path().join("leaf-link.mp4");
            std::os::unix::fs::symlink(&cand_mp4, &link).expect("symlink");
            assert!(
                evaluate_project_with_input(&vault, &ledger, &slug, Some(&link)).is_err(),
                "symlink explicit --input must fail instead of returning ok"
            );
        }
    }
}

#[cfg(test)]
#[path = "../../vh-timeline/tests/support/large.rs"]
mod large_fixture;

#[test]
fn reads_large_timeline_after_fifty_edits() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    large_fixture::seed(root);
    let mut warnings = Vec::new();
    scan_file_for_secret_patterns(
        root, Path::new("work/timeline.json"), "timeline",
        &[("test", "Large timeline".into())], &mut warnings,
    );
    assert_eq!(warnings.len(), 1);
}
