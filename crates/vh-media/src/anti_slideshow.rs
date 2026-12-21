//! Engine-agnostic native `Rust` + `FFmpeg` Anti-Slideshow Gate (`freezedetect` and
//! `mpdecimate` analysis) and `SSIM` motion-clone diff strip generator with bounded child
//! execution.

use crate::{MediaError, probe_duration_ms, reject_url_or_symlink};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Thresholds and timeout configuration for the anti-slideshow gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AntiSlideshowConfig {
    pub max_frozen_hold_ms: u64,
    pub max_static_ratio: f64,
    pub freeze_noise_db: f64,
    pub min_freeze_detect_sec: f64,
    pub timeout_secs: u64,
}

impl Default for AntiSlideshowConfig {
    fn default() -> Self {
        Self {
            max_frozen_hold_ms: 3_500,
            max_static_ratio: 0.45,
            freeze_noise_db: -50.0,
            min_freeze_detect_sec: 0.5,
            timeout_secs: 60,
        }
    }
}

/// A detected frozen interval in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration_ms: u64,
}

/// Aggregated anti-slideshow verdict and metrics for a rendered or source video clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AntiSlideshowReport {
    pub total_duration_ms: u64,
    pub frozen_segment_count: usize,
    pub longest_frozen_ms: u64,
    pub total_frozen_ms: u64,
    pub static_frame_ratio: f64,
    pub frozen_segments: Vec<FrozenSegment>,
    pub pass: bool,
    pub failure_reasons: Vec<String>,
}

/// Single sampled timestamp `SSIM` reading comparing reference and candidate frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionDiffSample {
    pub sample_index: usize,
    pub timestamp_ms: u64,
    pub ssim: f64,
}

/// Aggregated `SSIM` motion-clone comparison report plus rendered visual diff strip `PNG`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionDiffReport {
    pub sample_count: usize,
    pub samples: Vec<MotionDiffSample>,
    pub mean_ssim: f64,
    pub min_ssim: f64,
    pub worst_drift_ms: u64,
    pub diff_strip_png: PathBuf,
    pub pass: bool,
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

fn sec_to_ms(sec: f64) -> u64 {
    if !sec.is_finite() || sec <= 0.0 {
        return 0;
    }
    (sec * 1000.0).round() as u64
}

fn parse_key_f64(line: &str, key: &str) -> Option<f64> {
    let idx = line.find(key)?;
    let rest = line[idx + key.len()..].trim_start();
    let token = rest.split_whitespace().next()?;
    let cleaned = token.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.' && c != '-');
    cleaned.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_key_i64(line: &str, key: &str) -> Option<i64> {
    let idx = line.find(key)?;
    let rest = line[idx + key.len()..].trim_start();
    let token = rest.split_whitespace().next()?;
    let cleaned = token.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '-');
    cleaned.parse::<i64>().ok()
}

/// Parses `FFmpeg` `freezedetect` stderr lines into `FrozenSegment` intervals, handling both
/// closed `freeze_start`/`freeze_end` pairs and trailing unclosed freezes up to
/// `total_duration_ms`.
pub fn parse_freezedetect_output(stderr: &str, total_duration_ms: u64) -> Vec<FrozenSegment> {
    let mut segments = Vec::new();
    let mut pending_start_ms: Option<u64> = None;
    let mut pending_duration_ms: Option<u64> = None;

    for line in stderr.lines() {
        if let Some(start_sec) = parse_key_f64(line, "freeze_start:") {
            let start_ms = sec_to_ms(start_sec);
            if let Some(prev_start) = pending_start_ms.replace(start_ms) {
                let end_ms = pending_duration_ms
                    .take()
                    .map_or(start_ms.max(prev_start), |d| prev_start.saturating_add(d));
                let duration_ms = end_ms.saturating_sub(prev_start);
                segments.push(FrozenSegment {
                    start_ms: prev_start,
                    end_ms,
                    duration_ms,
                });
            }
            pending_duration_ms = None;
        }
        if let Some(dur_sec) = parse_key_f64(line, "freeze_duration:") {
            pending_duration_ms = Some(sec_to_ms(dur_sec));
        }
        if let Some(end_sec) = parse_key_f64(line, "freeze_end:") {
            let end_ms = sec_to_ms(end_sec);
            let hint_dur = pending_duration_ms.take();
            let start_ms = pending_start_ms
                .take()
                .unwrap_or_else(|| end_ms.saturating_sub(hint_dur.unwrap_or(0)));
            let clamped_end = end_ms.max(start_ms);
            let span_dur = clamped_end.saturating_sub(start_ms);
            let duration_ms = if span_dur > 0 {
                span_dur
            } else {
                hint_dur.unwrap_or(0)
            };
            segments.push(FrozenSegment {
                start_ms,
                end_ms: clamped_end.max(start_ms.saturating_add(duration_ms)),
                duration_ms,
            });
        }
    }

    if let Some(open_start) = pending_start_ms {
        let end_ms = total_duration_ms
            .max(open_start.saturating_add(pending_duration_ms.unwrap_or(0)))
            .max(open_start);
        let duration_ms = end_ms.saturating_sub(open_start);
        segments.push(FrozenSegment {
            start_ms: open_start,
            end_ms,
            duration_ms,
        });
    }

    segments
}

/// Parses `FFmpeg` `mpdecimate` debug or verbose stderr lines (`keep`/`drop`/`drop_count`) and
/// returns the fraction of dropped (static) frames in `0.0..=1.0`, or `None` if no decimate
/// records were present.
pub fn parse_mpdecimate_static_ratio(stderr: &str) -> Option<f64> {
    let mut kept: u64 = 0;
    let mut dropped: u64 = 0;

    for line in stderr.lines() {
        let lower = line.to_ascii_lowercase();
        let relevant = lower.contains("mpdecimate")
            || lower.contains("drop_count:")
            || lower.starts_with("keep ")
            || lower.starts_with("drop ");
        if !relevant {
            continue;
        }
        let tokens: Vec<&str> = lower.split_whitespace().collect();
        if tokens.contains(&"drop") {
            dropped = dropped.saturating_add(1);
        } else if tokens.contains(&"keep") {
            kept = kept.saturating_add(1);
        } else if let Some(drop_count) = parse_key_i64(&lower, "drop_count:") {
            if drop_count > 0 {
                dropped = dropped.saturating_add(1);
            } else {
                kept = kept.saturating_add(1);
            }
        }
    }

    let total = kept.saturating_add(dropped);
    if total == 0 {
        return None;
    }
    Some((dropped as f64 / total as f64).clamp(0.0, 1.0))
}

fn merge_frozen_segments(mut segments: Vec<FrozenSegment>) -> Vec<FrozenSegment> {
    if segments.is_empty() {
        return segments;
    }
    for seg in &mut segments {
        let min_end = seg.start_ms.saturating_add(seg.duration_ms);
        if seg.end_ms < min_end {
            seg.end_ms = min_end;
        }
        seg.duration_ms = seg.end_ms.saturating_sub(seg.start_ms);
    }
    segments.sort_by_key(|s| (s.start_ms, s.end_ms));

    let mut merged: Vec<FrozenSegment> = Vec::with_capacity(segments.len());
    for seg in segments {
        if let Some(last) = merged.last_mut()
            && seg.start_ms <= last.end_ms
        {
            if seg.end_ms > last.end_ms {
                last.end_ms = seg.end_ms;
            }
            last.duration_ms = last.end_ms.saturating_sub(last.start_ms);
            continue;
        }
        merged.push(seg);
    }
    merged
}

/// Evaluates anti-slideshow pass/fail criteria from parsed frozen segments and optional
/// `mpdecimate` static ratio, merging overlapping segments before computing ratios.
pub fn evaluate_anti_slideshow_report(
    total_duration_ms: u64,
    frozen_segments: Vec<FrozenSegment>,
    decimate_static_ratio: Option<f64>,
    cfg: &AntiSlideshowConfig,
) -> AntiSlideshowReport {
    let merged = merge_frozen_segments(frozen_segments);
    let frozen_segment_count = merged.len();
    let longest_frozen_ms = merged.iter().map(|s| s.duration_ms).max().unwrap_or(0);
    let raw_total_frozen_ms: u64 = merged
        .iter()
        .fold(0u64, |acc, seg| acc.saturating_add(seg.duration_ms));
    let total_frozen_ms = if total_duration_ms > 0 {
        raw_total_frozen_ms.min(total_duration_ms)
    } else {
        raw_total_frozen_ms
    };

    let freeze_ratio = if total_duration_ms == 0 {
        0.0
    } else {
        (total_frozen_ms as f64 / total_duration_ms as f64).clamp(0.0, 1.0)
    };
    let decimate_ratio = decimate_static_ratio
        .filter(|v| v.is_finite())
        .map_or(0.0, |v| v.clamp(0.0, 1.0));
    let static_frame_ratio = freeze_ratio.max(decimate_ratio).clamp(0.0, 1.0);

    let effective_max_static_ratio = if cfg.max_static_ratio.is_finite() {
        cfg.max_static_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mut failure_reasons = Vec::new();
    if longest_frozen_ms > cfg.max_frozen_hold_ms {
        failure_reasons.push(format!(
            "longest frozen hold {longest_frozen_ms} ms exceeds limit {} ms",
            cfg.max_frozen_hold_ms
        ));
    }
    if static_frame_ratio > effective_max_static_ratio {
        failure_reasons.push(format!(
            "static frame ratio {static_frame_ratio:.3} exceeds limit {effective_max_static_ratio:.3}"
        ));
    }

    let pass = failure_reasons.is_empty();
    AntiSlideshowReport {
        total_duration_ms,
        frozen_segment_count,
        longest_frozen_ms,
        total_frozen_ms,
        static_frame_ratio,
        frozen_segments: merged,
        pass,
        failure_reasons,
    }
}

/// Runs an `FFmpeg` child command with `stdin(Stdio::null())`, concurrent stdout/stderr pipe
/// draining threads (preventing pipe deadlocks), and bounded timeout reaping (`kill` + `wait`)
/// so no stray child process can leak.
pub fn run_ffmpeg_bounded(
    cmd: &mut Command,
    timeout_secs: u64,
    tool: &str,
) -> Result<Output, MediaError> {
    let timeout = Duration::from_secs(timeout_secs.max(1));
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let stdout_handle = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe.take() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe.take() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(exit_status)) => break exit_status,
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(MediaError::Io(e));
            }
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_handle.join();
            let stderr_bytes = stderr_handle.join().unwrap_or_default();
            let stderr_text = String::from_utf8_lossy(&stderr_bytes);
            return Err(MediaError::ToolFailed {
                tool: tool.to_owned(),
                stderr: format!(
                    "timed out after {}s; partial stderr: {}",
                    timeout.as_secs(),
                    stderr_text.trim()
                ),
            });
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Runs the bounded `FFmpeg` `freezedetect` anti-slideshow gate on `input_mp4`.
pub fn run_anti_slideshow_gate(
    input_mp4: &Path,
    cfg: &AntiSlideshowConfig,
) -> Result<AntiSlideshowReport, MediaError> {
    run_anti_slideshow_gate_with_duration(input_mp4, cfg, None)
}

/// Runs the bounded `FFmpeg` `freezedetect` anti-slideshow gate on `input_mp4`, skipping
/// the `ffprobe` duration call when `known_duration_ms` is already measured.
pub fn run_anti_slideshow_gate_with_duration(
    input_mp4: &Path,
    cfg: &AntiSlideshowConfig,
    known_duration_ms: Option<u64>,
) -> Result<AntiSlideshowReport, MediaError> {
    reject_url_or_symlink(input_mp4)?;
    reject_symlink_ancestors_and_self(input_mp4)?;
    let total_duration_ms = match known_duration_ms {
        Some(ms) => ms,
        None => probe_duration_ms(input_mp4)?,
    };
    let noise_db = if cfg.freeze_noise_db.is_finite() {
        cfg.freeze_noise_db.clamp(-90.0, 0.0)
    } else {
        -50.0
    };
    let min_sec = if cfg.min_freeze_detect_sec.is_finite() {
        cfg.min_freeze_detect_sec.clamp(0.05, 60.0)
    } else {
        0.5
    };
    let filter = format!("freezedetect=n={noise_db:.1}dB:d={min_sec:.3}");

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-i"])
        .arg(input_mp4)
        .args(["-vf", &filter, "-an", "-f", "null", "-"]);

    let out = run_ffmpeg_bounded(&mut cmd, cfg.timeout_secs, "ffmpeg freezedetect")?;
    if !out.status.success() {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg freezedetect".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }

    let stderr = String::from_utf8_lossy(&out.stderr);
    let frozen_segments = parse_freezedetect_output(&stderr, total_duration_ms);
    let decimate_ratio = parse_mpdecimate_static_ratio(&stderr);
    Ok(evaluate_anti_slideshow_report(
        total_duration_ms,
        frozen_segments,
        decimate_ratio,
        cfg,
    ))
}

/// Parses `All:<float>` `SSIM` scores from `FFmpeg` `ssim` filter output (both summary lines
/// and per-frame `n:... Y:... All:...` lines).
pub fn parse_ssim_all_values(stderr: &str) -> Vec<f64> {
    let mut values = Vec::new();
    for line in stderr.lines() {
        let is_ssim_line = line.contains("SSIM")
            || (line.contains("All:") && (line.contains("Y:") || line.trim_start().starts_with("n:")));
        if is_ssim_line
            && let Some(val) = parse_key_f64(line, "All:")
        {
            values.push(val.clamp(0.0, 1.0));
        }
    }
    values
}

fn extract_uniform_tile_png(
    src_mp4: &Path,
    timestamp_ms: u64,
    dest_png: &Path,
) -> Result<(), MediaError> {
    let secs = (timestamp_ms as f64) / 1000.0;
    let vf = "scale=320:180:force_original_aspect_ratio=decrease,pad=320:180:(ow-iw)/2:(oh-ih)/2";
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-y",
        "-v",
        "error",
        "-ss",
        &format!("{secs:.3}"),
        "-i",
    ])
    .arg(src_mp4)
    .args(["-vf", vf, "-frames:v", "1"])
    .arg(dest_png);
    let out = run_ffmpeg_bounded(&mut cmd, 30, "ffmpeg sample frame")?;
    if out.status.success() && dest_png.is_file() {
        return Ok(());
    }

    // Fallback to frame 0 when seeking near EOF yields no decoded frame.
    let mut fallback_cmd = Command::new("ffmpeg");
    fallback_cmd
        .args(["-nostdin", "-y", "-v", "error", "-i"])
        .arg(src_mp4)
        .args(["-vf", vf, "-frames:v", "1"])
        .arg(dest_png);
    let fb_out = run_ffmpeg_bounded(&mut fallback_cmd, 30, "ffmpeg sample frame fallback")?;
    if !fb_out.status.success() || !dest_png.is_file() {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg sample frame".to_owned(),
            stderr: String::from_utf8_lossy(&fb_out.stderr).into_owned(),
        });
    }
    Ok(())
}

fn measure_pair_ssim_bounded(ref_png: &Path, cand_png: &Path) -> Result<f64, MediaError> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-i"])
        .arg(ref_png)
        .arg("-i")
        .arg(cand_png)
        .args([
            "-lavfi",
            "[0:v][1:v]scale2ref[r][c];[r][c]ssim",
            "-f",
            "null",
            "-",
        ]);
    let out = run_ffmpeg_bounded(&mut cmd, 30, "ffmpeg ssim")?;
    if !out.status.success() {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg ssim".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let scores = parse_ssim_all_values(&stderr);
    scores.last().copied().ok_or_else(|| MediaError::ToolFailed {
        tool: "ffmpeg ssim".to_owned(),
        stderr: format!("unable to parse SSIM All score from stderr: {stderr}"),
    })
}

fn render_diff_strip_png(
    ref_pngs: &[PathBuf],
    cand_pngs: &[PathBuf],
    out_dir: &Path,
) -> Result<PathBuf, MediaError> {
    let final_path = out_dir.join("motion-diff-strip.png");
    reject_url_or_symlink(&final_path)?;

    let count = ref_pngs.len();
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-y", "-v", "error"]);
    for path in ref_pngs {
        cmd.arg("-i").arg(path);
    }
    for path in cand_pngs {
        cmd.arg("-i").arg(path);
    }

    let mut filter = String::new();
    for idx in 0..count {
        let _ = write!(filter, "[{idx}:v]");
    }
    let _ = write!(filter, "hstack=inputs={count}[top];");
    for idx in 0..count {
        let input_idx = count + idx;
        let _ = write!(filter, "[{input_idx}:v]");
    }
    let _ = write!(
        filter,
        "hstack=inputs={count}[bot];[top][bot]vstack=inputs=2[out]"
    );

    let staged_path = out_dir.join(format!(".motion-diff-stage-{}.png", ulid::Ulid::new()));
    let mut staged_guard = TempFileGuard::new(staged_path.clone());

    cmd.args([
        "-filter_complex",
        &filter,
        "-map",
        "[out]",
        "-frames:v",
        "1",
    ])
    .arg(&staged_path);

    let out = run_ffmpeg_bounded(&mut cmd, 30, "ffmpeg diff strip")?;
    if !out.status.success() || !staged_path.is_file() {
        return Err(MediaError::ToolFailed {
            tool: "ffmpeg diff strip".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }

    reject_url_or_symlink(&final_path)?;
    std::fs::rename(&staged_path, &final_path)?;
    staged_guard.disarm();
    Ok(final_path)
}

/// Samples evenly spaced frames across `reference_mp4` and `candidate_mp4`, measures per-sample
/// `SSIM` via bounded `FFmpeg`, and writes a stacked Reference (top) vs Candidate (bottom)
/// comparison strip to `out_dir/motion-diff-strip.png`.
pub fn compare_motion_clone(
    reference_mp4: &Path,
    candidate_mp4: &Path,
    out_dir: &Path,
    sample_count: usize,
) -> Result<MotionDiffReport, MediaError> {
    reject_url_or_symlink(reference_mp4)?;
    reject_symlink_ancestors_and_self(reference_mp4)?;
    reject_url_or_symlink(candidate_mp4)?;
    reject_symlink_ancestors_and_self(candidate_mp4)?;
    reject_url_or_symlink(out_dir)?;
    reject_symlink_ancestors_and_self(out_dir)?;
    reject_url_or_symlink(&out_dir.join("motion-diff-strip.png"))?;
    std::fs::create_dir_all(out_dir)?;

    let count = sample_count.clamp(2, 12);
    let ref_dur = probe_duration_ms(reference_mp4)?;
    let cand_dur = probe_duration_ms(candidate_mp4)?;
    let effective_ms = ref_dur.min(cand_dur).max(100);

    let tmp_dir = TempDirGuard(
        std::env::temp_dir().join(format!("vh-motion-diff-{}", ulid::Ulid::new())),
    );
    std::fs::create_dir_all(&tmp_dir.0)?;

    let mut samples = Vec::with_capacity(count);
    let mut ref_pngs = Vec::with_capacity(count);
    let mut cand_pngs = Vec::with_capacity(count);

    for idx in 0..count {
        let num = (u128::try_from(idx).unwrap_or(0) * 2 + 1) * u128::from(effective_ms);
        let den = u128::try_from(count).unwrap_or(1) * 2;
        let ts_ms = u64::try_from(num / den)
            .unwrap_or(0)
            .min(effective_ms.saturating_sub(1));

        let ref_png = tmp_dir.0.join(format!("ref-{idx:02}.png"));
        let cand_png = tmp_dir.0.join(format!("cand-{idx:02}.png"));
        extract_uniform_tile_png(reference_mp4, ts_ms, &ref_png)?;
        extract_uniform_tile_png(candidate_mp4, ts_ms, &cand_png)?;

        let ssim = measure_pair_ssim_bounded(&ref_png, &cand_png)?;
        samples.push(MotionDiffSample {
            sample_index: idx,
            timestamp_ms: ts_ms,
            ssim,
        });
        ref_pngs.push(ref_png);
        cand_pngs.push(cand_png);
    }

    let mean_ssim = samples.iter().map(|s| s.ssim).sum::<f64>() / (samples.len() as f64);
    let (mut min_ssim, mut worst_drift_ms) = samples
        .first()
        .map_or((0.0_f64, 0u64), |s| (s.ssim, s.timestamp_ms));
    for sample in samples.iter().skip(1) {
        if sample.ssim < min_ssim {
            min_ssim = sample.ssim;
            worst_drift_ms = sample.timestamp_ms;
        }
    }

    let diff_strip_png = render_diff_strip_png(&ref_pngs, &cand_pngs, out_dir)?;
    let pass = mean_ssim >= 0.75;

    Ok(MotionDiffReport {
        sample_count: samples.len(),
        samples,
        mean_ssim,
        min_ssim,
        worst_drift_ms,
        diff_strip_png,
        pass,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_thresholds_and_merges_overlapping_segments() {
        let cfg = AntiSlideshowConfig::default();

        // Active video passes.
        let ok = evaluate_anti_slideshow_report(10_000, Vec::new(), Some(0.05), &cfg);
        assert!(ok.pass);
        assert_eq!(ok.failure_reasons.len(), 0);
        assert!((ok.static_frame_ratio - 0.05).abs() < 1e-6);

        // Frozen hold > 3500 ms fails.
        let long_hold = evaluate_anti_slideshow_report(
            20_000,
            vec![FrozenSegment {
                start_ms: 1_000,
                end_ms: 5_000,
                duration_ms: 4_000,
            }],
            None,
            &cfg,
        );
        assert!(!long_hold.pass);
        assert_eq!(long_hold.longest_frozen_ms, 4_000);
        assert_eq!(long_hold.failure_reasons.len(), 1);

        // Overlapping segments merge cleanly and do not exceed ratio 1.0.
        let merged = evaluate_anti_slideshow_report(
            10_000,
            vec![
                FrozenSegment {
                    start_ms: 1_000,
                    end_ms: 4_000,
                    duration_ms: 3_000,
                },
                FrozenSegment {
                    start_ms: 2_500,
                    end_ms: 6_500,
                    duration_ms: 4_000,
                },
            ],
            None,
            &cfg,
        );
        assert!(!merged.pass);
        assert_eq!(merged.frozen_segment_count, 1);
        assert_eq!(merged.longest_frozen_ms, 5_500);
        assert_eq!(merged.total_frozen_ms, 5_500);
        assert!((merged.static_frame_ratio - 0.55).abs() < 1e-6);
        assert_eq!(merged.failure_reasons.len(), 2);

        // High static ratio alone fails even if individual holds <= 3500 ms.
        let static_fail = evaluate_anti_slideshow_report(
            10_000,
            vec![
                FrozenSegment {
                    start_ms: 0,
                    end_ms: 2_500,
                    duration_ms: 2_500,
                },
                FrozenSegment {
                    start_ms: 5_000,
                    end_ms: 7_500,
                    duration_ms: 2_500,
                },
            ],
            None,
            &cfg,
        );
        assert!(!static_fail.pass);
        assert_eq!(static_fail.longest_frozen_ms, 2_500);
        assert!((static_fail.static_frame_ratio - 0.50).abs() < 1e-6);
    }

    #[test]
    fn parses_freezedetect_mpdecimate_and_ssim_output() {
        let freeze_log = "\
[freezedetect @ 0x55] lavfi.freezedetect.freeze_start: 1.0
[freezedetect @ 0x55] lavfi.freezedetect.freeze_duration: 1.5
[freezedetect @ 0x55] lavfi.freezedetect.freeze_end: 2.5
noise line without keys
[freezedetect @ 0x55] lavfi.freezedetect.freeze_start: 6.0
";
        let segs = parse_freezedetect_output(freeze_log, 10_000);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start_ms, 1_000);
        assert_eq!(segs[0].end_ms, 2_500);
        assert_eq!(segs[0].duration_ms, 1_500);
        assert_eq!(segs[1].start_ms, 6_000);
        assert_eq!(segs[1].end_ms, 10_000);
        assert_eq!(segs[1].duration_ms, 4_000);

        let decimate_log = "\
[Parsed_mpdecimate_0 @ 0x1] keep pts:0 drop_count:-1
[Parsed_mpdecimate_0 @ 0x1] drop pts:1 drop_count:1
[Parsed_mpdecimate_0 @ 0x1] drop pts:2 drop_count:2
[Parsed_mpdecimate_0 @ 0x1] keep pts:3 drop_count:-1
";
        let ratio = parse_mpdecimate_static_ratio(decimate_log).expect("decimate ratio");
        assert!((ratio - 0.5).abs() < 1e-6);

        let ssim_log = "\
n:1 Y:0.980 U:0.990 V:0.995 All:0.985000 (18.239087)
[Parsed_ssim_1 @ 0x55] SSIM Y:0.912345 (10.57) U:0.950000 (13.01) V:0.940000 (12.22) All:0.925000 (11.249387)
";
        let scores = parse_ssim_all_values(ssim_log);
        assert_eq!(scores.len(), 2);
        assert!((scores[0] - 0.985).abs() < 1e-6);
        assert!((scores[1] - 0.925).abs() < 1e-6);
    }

    #[test]
    fn live_ffmpeg_anti_slideshow_gate_and_motion_diff_strip() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let moving = tmp.path().join("moving.mp4");
        let static_clip = tmp.path().join("static.mp4");

        let mut mk_moving = Command::new("ffmpeg");
        mk_moving
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=2.0:size=320x180:rate=24",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&moving);
        let out_m = run_ffmpeg_bounded(&mut mk_moving, 30, "mk moving").expect("mk moving");
        assert!(out_m.status.success());

        let mut mk_static = Command::new("ffmpeg");
        mk_static
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=320x180:r=24:d=4.5",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&static_clip);
        let out_s = run_ffmpeg_bounded(&mut mk_static, 30, "mk static").expect("mk static");
        assert!(out_s.status.success());

        let cfg = AntiSlideshowConfig::default();
        let moving_rep = run_anti_slideshow_gate(&moving, &cfg).expect("moving report");
        assert!(moving_rep.pass, "moving clip should pass: {moving_rep:?}");

        let static_rep = run_anti_slideshow_gate(&static_clip, &cfg).expect("static report");
        assert!(!static_rep.pass, "solid 4.5s clip should fail: {static_rep:?}");
        assert!(static_rep.longest_frozen_ms > cfg.max_frozen_hold_ms);

        let same_dir = tmp.path().join("diff-same");
        let same_report =
            compare_motion_clone(&moving, &moving, &same_dir, 3).expect("same diff");
        assert!(same_report.pass);
        assert!(same_report.mean_ssim >= 0.95);
        assert_eq!(same_report.sample_count, 3);
        let same_bytes = std::fs::read(&same_report.diff_strip_png).expect("read same strip");
        assert!(same_bytes.starts_with(b"\x89PNG"));

        let diff_dir = tmp.path().join("diff-changed");
        let diff_report =
            compare_motion_clone(&moving, &static_clip, &diff_dir, 3).expect("changed diff");
        assert!(diff_report.mean_ssim < same_report.mean_ssim);
        assert!(diff_report.mean_ssim < 0.75);
        assert!(!diff_report.pass);
        let diff_bytes = std::fs::read(&diff_report.diff_strip_png).expect("read diff strip");
        assert!(diff_bytes.starts_with(b"\x89PNG"));
    }

    #[test]
    fn non_finite_max_static_ratio_fails_closed() {
        let nan_cfg = AntiSlideshowConfig {
            max_static_ratio: f64::NAN,
            ..AntiSlideshowConfig::default()
        };
        let rep = evaluate_anti_slideshow_report(10_000, Vec::new(), Some(0.05), &nan_cfg);
        assert!(!rep.pass, "NaN max_static_ratio must fail closed");
        assert_eq!(rep.failure_reasons.len(), 1);

        let inf_cfg = AntiSlideshowConfig {
            max_static_ratio: f64::INFINITY,
            ..AntiSlideshowConfig::default()
        };
        let inf_rep = evaluate_anti_slideshow_report(10_000, Vec::new(), Some(0.05), &inf_cfg);
        assert!(!inf_rep.pass, "Inf max_static_ratio must fail closed");
        assert_eq!(inf_rep.failure_reasons.len(), 1);
    }

    #[test]
    #[cfg(unix)]
    fn compare_motion_clone_rejects_symlinked_ancestor_and_strip_target() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let clip = tmp.path().join("clip.mp4");
        let mut mk_clip = Command::new("ffmpeg");
        mk_clip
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
            .arg(&clip);
        let out = run_ffmpeg_bounded(&mut mk_clip, 30, "mk clip").expect("mk clip");
        assert!(out.status.success());

        // 1. Symlinked ancestor directory in out_dir (evil_link/sub).
        let real_target_dir = tmp.path().join("real-target");
        std::fs::create_dir(&real_target_dir).expect("create real target dir");
        let evil_link = tmp.path().join("evil_link");
        std::os::unix::fs::symlink(&real_target_dir, &evil_link).expect("create dir symlink");
        let nested_out_dir = evil_link.join("sub");
        assert!(matches!(
            compare_motion_clone(&clip, &clip, &nested_out_dir, 2),
            Err(MediaError::SymlinkRefused(_))
        ));
        assert!(!real_target_dir.join("sub").exists());

        // 2. Pre-existing symlink at out_dir/motion-diff-strip.png.
        let strip_out_dir = tmp.path().join("strip-out");
        std::fs::create_dir(&strip_out_dir).expect("create strip out dir");
        let victim = tmp.path().join("victim.png");
        std::fs::write(&victim, b"do-not-overwrite").expect("write victim");
        let strip_link = strip_out_dir.join("motion-diff-strip.png");
        std::os::unix::fs::symlink(&victim, &strip_link).expect("create strip symlink");
        assert!(matches!(
            compare_motion_clone(&clip, &clip, &strip_out_dir, 2),
            Err(MediaError::SymlinkRefused(_))
        ));
        assert_eq!(
            std::fs::read(&victim).expect("read victim"),
            b"do-not-overwrite"
        );
    }
}
