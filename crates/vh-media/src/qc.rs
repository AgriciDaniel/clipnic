//! Deterministic visual quality control (`blackdetect`, `freezedetect`, `VFR` probe,
//! and disk space preflight).

use crate::{MediaError, probe_json, reject_url_or_symlink};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Command, Stdio};

/// A detected half-open time interval in seconds (used for black or frozen frame spans).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimeIntervalSec {
    pub start_sec: f64,
    pub end_sec: f64,
}

/// Visual quality findings gathered by `FFmpeg` `blackdetect`, `freezedetect`, and `FFprobe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualQcFindings {
    pub black_frames: Vec<TimeIntervalSec>,
    pub frozen_frames: Vec<TimeIntervalSec>,
    pub is_vfr: bool,
    pub avg_fps: f64,
    pub nominal_fps: f64,
    pub duration_sec: f64,
}

fn parse_rational_fps(raw: &str) -> f64 {
    let trimmed = raw.trim();
    if let Some((num_s, den_s)) = trimmed.split_once('/') {
        let num = num_s.trim().parse::<f64>().unwrap_or(0.0);
        let den = den_s.trim().parse::<f64>().unwrap_or(0.0);
        if den > 0.0 && num.is_finite() && den.is_finite() {
            return num / den;
        }
        return 0.0;
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0)
}

fn parse_key_f64(line: &str, key: &str) -> Option<f64> {
    let idx = line.find(key)?;
    let rest = line[idx + key.len()..].trim_start();
    let token = rest.split_whitespace().next()?;
    let cleaned = token.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.' && c != '-');
    cleaned.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn probe_fps_and_duration(path: &Path) -> Result<(f64, f64, f64), MediaError> {
    let raw = probe_json(path)?;
    let val: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| MediaError::ToolFailed {
            tool: "ffprobe visual qc json".to_owned(),
            stderr: e.to_string(),
        })?;
    let duration_sec = val
        .pointer("/format/duration")
        .and_then(serde_json::Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);

    let video_stream = val
        .get("streams")
        .and_then(serde_json::Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|s| s.get("codec_type").and_then(serde_json::Value::as_str) == Some("video"))
        });

    let avg_fps = video_stream
        .and_then(|s| s.get("avg_frame_rate"))
        .and_then(serde_json::Value::as_str)
        .map_or(0.0, parse_rational_fps);
    let nominal_fps = video_stream
        .and_then(|s| s.get("r_frame_rate"))
        .and_then(serde_json::Value::as_str)
        .map_or(0.0, parse_rational_fps);

    Ok((avg_fps, nominal_fps, duration_sec))
}

/// Runs `FFmpeg` `blackdetect` and `freezedetect` plus `FFprobe` `VFR` inspection on `path`.
pub fn detect_black_and_frozen_frames(path: &Path) -> Result<VisualQcFindings, MediaError> {
    reject_url_or_symlink(path)?;
    let (avg_fps, nominal_fps, duration_sec) = probe_fps_and_duration(path)?;
    let is_vfr = if nominal_fps > 0.0 && avg_fps > 0.0 {
        ((avg_fps - nominal_fps).abs() / nominal_fps) > 0.02
    } else {
        false
    };

    let out = crate::media_output(
        Command::new("ffmpeg")
            .args(["-nostdin", "-nostats", "-hide_banner", "-i"])
            .arg(path)
            .args([
                "-vf",
                "blackdetect=d=0.08:pix_th=0.10,freezedetect=n=-50dB:d=0.5",
                "-an",
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::null()),
        "ffmpeg visual qc",
    )?;

    if !out.status.success() {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg visual qc".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }

    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut black_frames = Vec::new();
    let mut frozen_frames = Vec::new();
    let mut pending_freeze_start: Option<f64> = None;

    for line in stderr.lines() {
        if let Some(start_sec) = parse_key_f64(line, "black_start:")
            && let Some(end_sec) = parse_key_f64(line, "black_end:")
        {
            black_frames.push(TimeIntervalSec { start_sec, end_sec });
        }
        if let Some(start_sec) = parse_key_f64(line, "freeze_start:") {
            pending_freeze_start = Some(start_sec);
        }
        if let Some(end_sec) = parse_key_f64(line, "freeze_end:") {
            let start_sec = pending_freeze_start.take().unwrap_or(0.0);
            frozen_frames.push(TimeIntervalSec { start_sec, end_sec });
        }
    }

    if let Some(open_start) = pending_freeze_start {
        frozen_frames.push(TimeIntervalSec {
            start_sec: open_start,
            end_sec: duration_sec.max(open_start),
        });
    }

    Ok(VisualQcFindings {
        black_frames,
        frozen_frames,
        is_vfr,
        avg_fps,
        nominal_fps,
        duration_sec,
    })
}

/// Checks available free disk space on the filesystem containing `dir` using `df -B1 --output=avail`.
/// Returns available bytes or `MediaError::ToolFailed` if below `min_bytes`.
pub fn check_free_disk_space(dir: &Path, min_bytes: u64) -> Result<u64, MediaError> {
    check_free_disk_space_cancelable(dir, min_bytes, &|| false)
}

/// Allow production to stop while the filesystem preflight is running.
pub fn check_free_disk_space_cancelable(
    dir: &Path,
    min_bytes: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<u64, MediaError> {
    let target = if dir.exists() {
        dir
    } else {
        dir.parent().unwrap_or(Path::new("/"))
    };
    let mut cmd = Command::new("df");
    cmd.args(["-B1", "--output=avail"]).arg(target);
    let out = crate::run_tool_bounded(
        &mut cmd,
        std::time::Duration::from_secs(30),
        4096,
        4096,
        "df",
        cancelled,
    )?;
    if !out.status.success() {
        return Err(MediaError::ToolFailed {
            tool: "df".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let avail_bytes = stdout
        .lines()
        .skip(1)
        .find_map(|line| line.trim().parse::<u64>().ok())
        .ok_or_else(|| MediaError::ToolFailed {
            tool: "df".to_owned(),
            stderr: format!("unable to parse available bytes from df output: {stdout}"),
        })?;
    if avail_bytes < min_bytes {
        return Err(MediaError::ToolFailed {
            tool: "disk preflight".to_owned(),
            stderr: format!(
                "free disk space {avail_bytes} bytes is below required {min_bytes} bytes at {}",
                target.display()
            ),
        });
    }
    Ok(avail_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_synthetic_black_and_frozen_frames_and_checks_disk_space() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let clip = tmp.path().join("black-freeze.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=320x180:r=24:d=1.0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
            ])
            .arg(&clip)
            .status()
            .expect("ffmpeg");
        assert!(st.success());

        let findings = detect_black_and_frozen_frames(&clip).expect("qc findings");
        assert_ne!(findings.black_frames.len(), 0);
        assert_ne!(findings.frozen_frames.len(), 0);
        assert!(!findings.is_vfr);
        assert!(findings.duration_sec >= 0.8);

        let avail = check_free_disk_space(tmp.path(), 1_024).expect("disk space ok");
        assert!(avail >= 1_024);
        assert!(check_free_disk_space(tmp.path(), u64::MAX).is_err());
    }
}
