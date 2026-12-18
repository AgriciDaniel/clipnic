use crate::CodeFilmError;
use crate::huashu::spawn_and_wait_bounded_labeled;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use vh_core::ConfinedPath;
use vh_media::{probe_duration_ms, reject_url_or_symlink};

const CONTACT_SHEET_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactSheetArtifact {
    pub image_path: PathBuf,
    pub cols: u32,
    pub rows: u32,
    pub sample_count: u32,
    pub duration_ms: u64,
}

/// Generates a 3x2 contact sheet PNG from any rendered video (Talking-Head, `FFrames`,
/// Remotion + 21st.dev, or Hybrid) for inline chat preview and blind Design Brain critique.
pub fn generate_contact_sheet(
    video_path: &Path,
    dest_png: &ConfinedPath,
    cols: u32,
    rows: u32,
) -> Result<ContactSheetArtifact, CodeFilmError> {
    reject_url_or_symlink(video_path)?;
    if let Some(parent) = dest_png.as_path().parent() {
        std::fs::create_dir_all(parent)?;
    }
    let sample_count = (cols * rows).max(1);
    let duration_ms = probe_duration_ms(video_path).unwrap_or(5_000).max(500);
    let dur_sec = (duration_ms as f64) / 1000.0;
    let fps_expr = (f64::from(sample_count) / dur_sec).max(0.1);
    let vf = format!(
        "fps={fps_expr:.4},scale=426:240:force_original_aspect_ratio=decrease,pad=426:240:(ow-iw)/2:(oh-ih)/2:color=#0c0c0e,tile={cols}x{rows}"
    );

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-y", "-v", "error", "-i"])
        .arg(video_path)
        .args(["-frames:v", "1", "-vf", &vf])
        .arg(dest_png.as_path());
    let out = spawn_and_wait_bounded_labeled(&mut cmd, CONTACT_SHEET_TIMEOUT, "ffmpeg contact sheet")?;

    if !out.status.success() || !dest_png.as_path().is_file() {
        return Err(CodeFilmError::RenderFailed(format!(
            "contact sheet generation failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }

    Ok(ContactSheetArtifact {
        image_path: dest_png.as_path().to_path_buf(),
        cols,
        rows,
        sample_count,
        duration_ms,
    })
}
