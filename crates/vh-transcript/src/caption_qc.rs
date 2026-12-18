//! Pure-Rust caption QC linting, shot-change boundary snapping, automatic
//! readability repair, and `.sbv` / `.ttml` exporters.
//!
//! Implements Subtitle Edit's core readability and timing checks without any
//! external runtime dependency:
//! - CPS, line-length, line-count, flash-cue, overlap, gap, and empty-cue lints.
//! - Shot-change boundary snapping to prevent 1-3 frame caption flicker across cuts.
//! - Automatic text normalization, optional hearing-impaired bracket stripping,
//!   micro-cue merging, overlap/gap repair, and punctuation/conjunction-aware
//!   balanced 2-line splitting.
//! - `YouTube` `.sbv` and strict XML-escaped `TTML 1.0` `.ttml` export.

use crate::CaptionCue;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

const EPSILON_SEC: f64 = 1e-9;
const MIN_NON_DEGENERATE_SEC: f64 = 0.05;
const MICRO_CUE_MERGE_MAX_GAP_SEC: f64 = 0.4;
const ZERO_DURATION_CPS_SENTINEL: f64 = 9999.9;
const MAX_FINITE_OVERLAP_SEC: f64 = 999_999.0;

/// Configuration thresholds for caption readability and timing QC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptionQcConfig {
    /// Maximum allowed reading speed in characters per second (default `20.0`).
    pub max_cps: f64,
    /// Maximum allowed characters on a single caption line (default `42`).
    pub max_line_chars: usize,
    /// Maximum allowed lines per caption cue (default `2`).
    pub max_lines: usize,
    /// Minimum cue display duration in seconds before flagging a flash cue (default `0.8`).
    pub min_duration_sec: f64,
    /// Minimum silence gap in seconds between consecutive cues (default `0.08`).
    pub min_gap_sec: f64,
}

impl Default for CaptionQcConfig {
    fn default() -> Self {
        Self {
            max_cps: 20.0,
            max_line_chars: 42,
            max_lines: 2,
            min_duration_sec: 0.8,
            min_gap_sec: 0.08,
        }
    }
}

impl CaptionQcConfig {
    fn sanitized(&self) -> Self {
        let defaults = Self::default();
        Self {
            max_cps: if self.max_cps.is_finite() && self.max_cps > 0.0 {
                self.max_cps
            } else {
                defaults.max_cps
            },
            max_line_chars: if self.max_line_chars > 0 {
                self.max_line_chars
            } else {
                defaults.max_line_chars
            },
            max_lines: if self.max_lines > 0 {
                self.max_lines
            } else {
                defaults.max_lines
            },
            min_duration_sec: if self.min_duration_sec.is_finite() && self.min_duration_sec > 0.0 {
                self.min_duration_sec
            } else {
                defaults.min_duration_sec
            },
            min_gap_sec: if self.min_gap_sec.is_finite() && self.min_gap_sec >= 0.0 {
                self.min_gap_sec
            } else {
                defaults.min_gap_sec
            },
        }
    }
}

/// Classification of a caption QC violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptionIssueKind {
    CpsExceeded,
    LineTooLong,
    TooManyLines,
    FlashCue,
    Overlap,
    GapTooShort,
    EmptyCue,
}

/// Single QC issue measured on a caption cue or consecutive cue boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptionIssue {
    /// 1-based cue index (`CaptionCue.index` when non-zero, or positional fallback).
    pub cue_index: usize,
    pub kind: CaptionIssueKind,
    /// Measured metric value (CPS, char count, line count, duration, overlap, or gap).
    pub measured: f64,
    /// Configured threshold that was violated.
    pub limit: f64,
    pub message: String,
}

/// Summary QC report produced by [`lint_caption_cues`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptionQcReport {
    pub cue_count: usize,
    pub max_observed_cps: f64,
    pub issues: Vec<CaptionIssue>,
    pub pass: bool,
}

/// Lints `cues` against `cfg` for reading speed, geometry, duration, and cue-boundary defects.
///
/// Non-finite or non-positive thresholds in `cfg` fall back to [`CaptionQcConfig::default`]
/// (`min_gap_sec` accepts `0.0` and rejects negative or non-finite values).
///
/// Character count formula used for CPS: each line is trimmed of leading and trailing
/// whitespace, empty lines are skipped, visible character counts (`chars().count()`) are
/// summed across all non-empty lines, and `1` space is added between each pair of
/// consecutive non-empty lines.
///
/// Consecutive cues are checked in presentation order as delivered so out-of-order or
/// overlapping cues are reported accurately.
pub fn lint_caption_cues(cues: &[CaptionCue], cfg: &CaptionQcConfig) -> CaptionQcReport {
    let effective = cfg.sanitized();
    let mut issues = Vec::new();
    let mut max_observed_cps = 0.0_f64;

    for (pos, cue) in cues.iter().enumerate() {
        let cue_index = if cue.index > 0 { cue.index } else { pos + 1 };

        let char_count = cue_reading_char_count(&cue.lines);
        if char_count == 0 {
            issues.push(CaptionIssue {
                cue_index,
                kind: CaptionIssueKind::EmptyCue,
                measured: 0.0,
                limit: 1.0,
                message: format!("cue {cue_index} has no visible caption text"),
            });
        }

        let invalid_timing = !cue.start_sec.is_finite()
            || !cue.end_sec.is_finite()
            || cue.start_sec < 0.0
            || cue.end_sec < 0.0
            || !(cue.end_sec - cue.start_sec).is_finite();
        let duration = if invalid_timing {
            0.0
        } else {
            (cue.end_sec - cue.start_sec).max(0.0)
        };

        if invalid_timing {
            let limit = effective.min_duration_sec;
            issues.push(CaptionIssue {
                cue_index,
                kind: CaptionIssueKind::FlashCue,
                measured: 0.0,
                limit,
                message: format!(
                    "cue {cue_index} has invalid, negative, or overflowing timestamps"
                ),
            });
        } else if duration < effective.min_duration_sec {
            let limit = effective.min_duration_sec;
            issues.push(CaptionIssue {
                cue_index,
                kind: CaptionIssueKind::FlashCue,
                measured: duration,
                limit,
                message: format!(
                    "cue {cue_index} duration {duration:.3}s is shorter than minimum {limit:.3}s"
                ),
            });
        }

        if char_count > 0 {
            let raw_cps = if duration > 1e-6 {
                char_count as f64 / duration
            } else {
                ZERO_DURATION_CPS_SENTINEL
            };
            let cps = if raw_cps.is_finite() {
                raw_cps
            } else {
                ZERO_DURATION_CPS_SENTINEL
            };
            if cps > max_observed_cps {
                max_observed_cps = cps;
            }
            if cps > effective.max_cps {
                let limit = effective.max_cps;
                issues.push(CaptionIssue {
                    cue_index,
                    kind: CaptionIssueKind::CpsExceeded,
                    measured: cps,
                    limit,
                    message: format!(
                        "cue {cue_index} reading speed {cps:.1} CPS exceeds limit {limit:.1} CPS"
                    ),
                });
            }
        }

        if cue.lines.len() > effective.max_lines {
            let count = cue.lines.len();
            let limit = effective.max_lines;
            issues.push(CaptionIssue {
                cue_index,
                kind: CaptionIssueKind::TooManyLines,
                measured: count as f64,
                limit: limit as f64,
                message: format!("cue {cue_index} has {count} lines, exceeding limit {limit}"),
            });
        }

        let longest_line = cue
            .lines
            .iter()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0);
        if longest_line > effective.max_line_chars {
            let limit = effective.max_line_chars;
            issues.push(CaptionIssue {
                cue_index,
                kind: CaptionIssueKind::LineTooLong,
                measured: longest_line as f64,
                limit: limit as f64,
                message: format!(
                    "cue {cue_index} line length {longest_line} chars exceeds limit {limit}"
                ),
            });
        }
    }

    for (pair_idx, pair) in cues.windows(2).enumerate() {
        let prev = &pair[0];
        let curr = &pair[1];
        let curr_index = if curr.index > 0 {
            curr.index
        } else {
            pair_idx + 2
        };

        if prev.end_sec.is_finite() && curr.start_sec.is_finite() {
            let gap = curr.start_sec - prev.end_sec;
            if curr.start_sec < prev.end_sec - EPSILON_SEC {
                let raw_overlap = prev.end_sec - curr.start_sec;
                let overlap_sec = if raw_overlap.is_finite() {
                    raw_overlap.max(0.0)
                } else {
                    MAX_FINITE_OVERLAP_SEC
                };
                issues.push(CaptionIssue {
                    cue_index: curr_index,
                    kind: CaptionIssueKind::Overlap,
                    measured: overlap_sec,
                    limit: 0.0,
                    message: format!(
                        "cue {curr_index} overlaps previous cue by {overlap_sec:.3}s"
                    ),
                });
            } else if gap.is_finite() && gap < effective.min_gap_sec - EPSILON_SEC {
                let measured_gap = gap.max(0.0);
                let limit = effective.min_gap_sec;
                issues.push(CaptionIssue {
                    cue_index: curr_index,
                    kind: CaptionIssueKind::GapTooShort,
                    measured: measured_gap,
                    limit,
                    message: format!(
                        "cue {curr_index} gap {measured_gap:.3}s is shorter than minimum {limit:.3}s"
                    ),
                });
            }
        }
    }

    let pass = issues.is_empty();
    CaptionQcReport {
        cue_count: cues.len(),
        max_observed_cps,
        issues,
        pass,
    }
}

fn cue_reading_char_count(lines: &[String]) -> usize {
    let mut total_chars = 0usize;
    let mut non_empty_count = 0usize;
    for line in lines {
        let trimmed = line.trim();
        let count = trimmed.chars().count();
        if count > 0 {
            total_chars += count;
            non_empty_count += 1;
        }
    }
    if non_empty_count > 1 {
        total_chars += non_empty_count - 1;
    }
    total_chars
}

/// Snaps caption cue start and end timestamps to nearby shot-change cuts within
/// `snap_window_sec` to eliminate 1-3 frame caption flicker across scene cuts.
///
/// Returns cloned cues unchanged if `snap_window_sec <= 0.0`, is non-finite, or no
/// finite non-negative timestamps exist in `cut_secs`. Never inverts a cue or pushes
/// a cue boundary across an adjacent cue. Re-indexes output cues `1..=N`.
pub fn snap_cues_to_shot_changes(
    cues: &[CaptionCue],
    cut_secs: &[f64],
    snap_window_sec: f64,
) -> Vec<CaptionCue> {
    if !snap_window_sec.is_finite() || snap_window_sec <= 0.0 {
        return cues.to_vec();
    }

    let mut sorted_cuts: Vec<f64> = cut_secs
        .iter()
        .copied()
        .filter(|cut| cut.is_finite() && *cut >= 0.0)
        .collect();
    if sorted_cuts.is_empty() {
        return cues.to_vec();
    }
    sorted_cuts.sort_by(f64::total_cmp);
    sorted_cuts.dedup_by(|a, b| (*a - *b).abs() <= EPSILON_SEC);

    let mut out = cues.to_vec();
    for idx in 0..out.len() {
        let start_val = out[idx].start_sec;
        let end_val = out[idx].end_sec;
        if !start_val.is_finite() || !end_val.is_finite() {
            continue;
        }

        let prev_end = if idx > 0 {
            let candidate = out[idx - 1].end_sec;
            candidate.is_finite().then_some(candidate)
        } else {
            None
        };

        if let Some(cut) = cuts_within_window(start_val, &sorted_cuts, snap_window_sec)
            .into_iter()
            .find(|&cut| {
                cut + MIN_NON_DEGENERATE_SEC < out[idx].end_sec
                    && prev_end.is_none_or(|pe| cut >= pe)
            })
        {
            out[idx].start_sec = cut;
        }

        let next_start = out
            .get(idx + 1)
            .map(|cue| cue.start_sec)
            .filter(|ts| ts.is_finite());

        if let Some(cut) = cuts_within_window(end_val, &sorted_cuts, snap_window_sec)
            .into_iter()
            .find(|&cut| {
                cut > out[idx].start_sec + MIN_NON_DEGENERATE_SEC
                    && next_start.is_none_or(|ns| cut <= ns)
            })
        {
            out[idx].end_sec = cut;
        }
    }

    for (pos, cue) in out.iter_mut().enumerate() {
        cue.index = pos + 1;
    }

    out
}

fn cuts_within_window(time: f64, sorted_cuts: &[f64], window: f64) -> Vec<f64> {
    let lo_bound = time - window - EPSILON_SEC;
    let hi_bound = time + window + EPSILON_SEC;
    let start_idx = sorted_cuts.partition_point(|&cut| cut < lo_bound);
    let end_idx = sorted_cuts.partition_point(|&cut| cut <= hi_bound);

    let mut candidates: Vec<(f64, f64)> = sorted_cuts[start_idx..end_idx]
        .iter()
        .copied()
        .filter_map(|cut| {
            let dist = (time - cut).abs();
            (dist <= window + EPSILON_SEC).then_some((dist, cut))
        })
        .collect();
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    candidates.into_iter().map(|(_, cut)| cut).collect()
}

struct WorkingCue {
    start_sec: f64,
    end_sec: f64,
    text: String,
}

/// Automatically repairs common caption readability, spacing, timing, and line-break
/// defects according to `cfg`.
///
/// Pipeline steps:
/// 1. Join lines, optionally strip hearing-impaired bracketed annotations (`[...]`, `(...)`),
///    collapse whitespace, and drop cues with empty text or non-finite timings.
/// 2. Sort cues chronologically by `(start_sec, end_sec)`.
/// 3. Merge micro-cues shorter than `min_duration_sec` with an adjacent cue when the gap is
///    `<= 0.4s` and combined text fits within `max_line_chars * max_lines`; otherwise extend
///    the short cue cleanly without overlapping the next cue.
/// 4. Resolve overlaps and enforce `min_gap_sec`.
/// 5. Apply Subtitle Edit style balanced, punctuation-aware and conjunction-aware line splitting.
/// 6. Re-index cues `1..=N`.
pub fn auto_fix_caption_cues(
    cues: &[CaptionCue],
    cfg: &CaptionQcConfig,
    strip_hi_brackets: bool,
) -> Vec<CaptionCue> {
    let effective = cfg.sanitized();

    // Step A: Normalize text and discard non-finite or empty cues.
    let mut working: Vec<WorkingCue> = Vec::with_capacity(cues.len());
    for cue in cues {
        if !cue.start_sec.is_finite() || !cue.end_sec.is_finite() {
            continue;
        }
        let joined = cue.lines.join(" ");
        let cleaned = if strip_hi_brackets {
            strip_hearing_impaired_brackets(&joined)
        } else {
            joined
        };
        let normalized = collapse_whitespace(&cleaned);
        if normalized.is_empty() {
            continue;
        }
        let start_sec = cue.start_sec.max(0.0);
        let end_sec = cue.end_sec.max(start_sec);
        working.push(WorkingCue {
            start_sec,
            end_sec,
            text: normalized,
        });
    }

    // Step B: Sort cues chronologically.
    working.sort_by(|a, b| {
        a.start_sec
            .total_cmp(&b.start_sec)
            .then_with(|| a.end_sec.total_cmp(&b.end_sec))
    });

    // Step C: Merge micro-cues or extend short cues within available headroom.
    let max_combined_chars = effective.max_line_chars.saturating_mul(effective.max_lines);
    let mut merged: Vec<WorkingCue> = Vec::with_capacity(working.len());
    let mut cursor = 0usize;
    while cursor < working.len() {
        let mut current = WorkingCue {
            start_sec: working[cursor].start_sec,
            end_sec: working[cursor].end_sec,
            text: working[cursor].text.clone(),
        };
        cursor += 1;

        while (current.end_sec - current.start_sec) < effective.min_duration_sec - EPSILON_SEC
            && cursor < working.len()
        {
            let next = &working[cursor];
            let gap = next.start_sec - current.end_sec;
            let combined_len = current.text.chars().count() + 1 + next.text.chars().count();
            if gap <= MICRO_CUE_MERGE_MAX_GAP_SEC + EPSILON_SEC
                && combined_len <= max_combined_chars
            {
                current.text.push(' ');
                current.text.push_str(&next.text);
                current.end_sec = current.end_sec.max(next.end_sec);
                cursor += 1;
            } else {
                break;
            }
        }

        if (current.end_sec - current.start_sec) < effective.min_duration_sec - EPSILON_SEC {
            let desired_end = current.start_sec + effective.min_duration_sec;
            if let Some(next) = working.get(cursor) {
                let cap = next.start_sec - effective.min_gap_sec;
                if cap > current.end_sec {
                    current.end_sec = desired_end.min(cap);
                }
            } else {
                current.end_sec = desired_end;
            }
        }

        merged.push(current);
    }

    // Step D: Resolve overlaps and enforce min_gap_sec.
    if let Some(first) = merged.first_mut() {
        first.end_sec = first.end_sec.max(first.start_sec + MIN_NON_DEGENERATE_SEC);
    }
    for idx in 1..merged.len() {
        let (left, right) = merged.split_at_mut(idx);
        let prev = &mut left[idx - 1];
        let curr = &mut right[0];
        prev.end_sec = prev.end_sec.max(prev.start_sec + MIN_NON_DEGENERATE_SEC);

        if prev.end_sec + effective.min_gap_sec > curr.start_sec + EPSILON_SEC {
            prev.end_sec = (curr.start_sec - effective.min_gap_sec)
                .max(prev.start_sec + MIN_NON_DEGENERATE_SEC);
            if curr.start_sec < prev.end_sec + effective.min_gap_sec - EPSILON_SEC {
                curr.start_sec = prev.end_sec + effective.min_gap_sec;
                curr.end_sec = curr.end_sec.max(curr.start_sec + MIN_NON_DEGENERATE_SEC);
            }
        } else {
            curr.end_sec = curr.end_sec.max(curr.start_sec + MIN_NON_DEGENERATE_SEC);
        }
    }

    // Step E & F: Balanced line breaking and 1..=N re-indexing.
    merged
        .into_iter()
        .enumerate()
        .map(|(pos, item)| CaptionCue {
            index: pos + 1,
            start_sec: item.start_sec,
            end_sec: item.end_sec,
            lines: break_caption_lines(&item.text, effective.max_line_chars, effective.max_lines),
        })
        .collect()
}

fn strip_hearing_impaired_brackets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut open_square = 0usize;
    let mut open_paren = 0usize;

    for ch in input.chars() {
        match ch {
            '[' => {
                stack.push((']', out.len()));
                open_square += 1;
                out.push(ch);
            }
            '(' => {
                stack.push((')', out.len()));
                open_paren += 1;
                out.push(ch);
            }
            ']' if open_square > 0 => {
                while let Some((closer, start_len)) = stack.pop() {
                    if closer == ']' {
                        open_square -= 1;
                        out.truncate(start_len);
                        out.push(' ');
                        break;
                    }
                    open_paren -= 1;
                }
            }
            ')' if open_paren > 0 => {
                while let Some((closer, start_len)) = stack.pop() {
                    if closer == ')' {
                        open_paren -= 1;
                        out.truncate(start_len);
                        out.push(' ');
                        break;
                    }
                    open_square -= 1;
                }
            }
            other => out.push(other),
        }
    }

    out
}

fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for (idx, token) in input.split_whitespace().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        out.push_str(token);
    }
    out
}

fn break_caption_lines(text: &str, max_line_chars: usize, max_lines: usize) -> Vec<String> {
    if text.chars().count() <= max_line_chars || max_lines <= 1 {
        return vec![text.to_owned()];
    }

    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= 1 {
        return vec![text.to_owned()];
    }

    let mut best_split: Option<(f64, String, String)> = None;
    for split_idx in 1..words.len() {
        let left = words[..split_idx].join(" ");
        let right = words[split_idx..].join(" ");
        let left_len = left.chars().count();
        let right_len = right.chars().count();
        if left_len <= max_line_chars && right_len <= max_line_chars {
            let score = score_two_line_split(&words, split_idx, left_len, right_len);
            if best_split
                .as_ref()
                .is_none_or(|(best_score, _, _)| score > *best_score)
            {
                best_split = Some((score, left, right));
            }
        }
    }
    if let Some((_, left, right)) = best_split {
        return vec![left, right];
    }

    greedy_wrap_words(&words, max_line_chars, max_lines)
}

fn score_two_line_split(words: &[&str], split_idx: usize, left_len: usize, right_len: usize) -> f64 {
    let width_diff = left_len.abs_diff(right_len) as f64;
    let mut score = -width_diff;

    // Gentle bottom-heavy preference matching Subtitle Edit's pyramid aesthetic.
    if right_len >= left_len {
        score += 1.5;
    }

    let prev_word = words[split_idx - 1];
    let prev_trimmed = prev_word.trim_end_matches(['"', '\'', ')', ']']);
    if let Some(last_ch) = prev_trimmed.chars().last() {
        match last_ch {
            '.' | '?' | '!' => score += 18.0,
            ',' | ';' | ':' => score += 12.0,
            _ => {}
        }
    }

    let next_norm = normalize_word_token(words[split_idx]);
    if matches!(
        next_norm.as_str(),
        "and" | "but" | "or" | "so" | "because" | "that" | "which" | "while" | "when"
    ) {
        score += 9.0;
    } else if matches!(next_norm.as_str(), "with" | "for" | "from" | "into" | "about") {
        score += 6.0;
    }

    let prev_norm = normalize_word_token(prev_word);
    if matches!(
        prev_norm.as_str(),
        "a" | "an"
            | "the"
            | "to"
            | "of"
            | "in"
            | "on"
            | "at"
            | "and"
            | "but"
            | "or"
            | "with"
            | "for"
            | "from"
            | "into"
            | "about"
    ) {
        score -= 6.0;
    }

    score
}

fn normalize_word_token(word: &str) -> String {
    word.trim_matches(|ch: char| !ch.is_alphanumeric())
        .to_ascii_lowercase()
}

fn greedy_wrap_words(words: &[&str], max_line_chars: usize, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::with_capacity(max_lines);
    let mut current = String::new();

    for &word in words {
        if current.is_empty() {
            current.push_str(word);
        } else if current.chars().count() + 1 + word.chars().count() <= max_line_chars {
            current.push(' ');
            current.push_str(word);
        } else if lines.len() + 1 < max_lines {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
        } else {
            current.push(' ');
            current.push_str(word);
        }
    }

    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn split_hms_millis(sec: f64) -> (u64, u64, u64, u64) {
    if !sec.is_finite() || sec <= 0.0 {
        return (0, 0, 0, 0);
    }
    let total_ms = (sec * 1000.0).round() as u64;
    let millis = total_ms % 1000;
    let total_sec = total_ms / 1000;
    let seconds = total_sec % 60;
    let total_min = total_sec / 60;
    let minutes = total_min % 60;
    let hours = total_min / 60;
    (hours, minutes, seconds, millis)
}

fn sanitized_cue_bounds(cue: &CaptionCue) -> (f64, f64) {
    let start = if cue.start_sec.is_finite() {
        cue.start_sec.max(0.0)
    } else {
        0.0
    };
    let end = if cue.end_sec.is_finite() {
        cue.end_sec.max(start)
    } else {
        start
    };
    (start, end)
}

fn format_sbv_timestamp(sec: f64) -> String {
    let (hours, minutes, seconds, millis) = split_hms_millis(sec);
    format!("{hours}:{minutes:02}:{seconds:02}.{millis:03}")
}

fn format_ttml_timestamp(sec: f64) -> String {
    let (hours, minutes, seconds, millis) = split_hms_millis(sec);
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

fn split_embedded_newlines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut idx = 0usize;

    while idx < bytes.len() {
        match bytes[idx] {
            b'\r' => {
                parts.push(&text[start..idx]);
                if idx + 1 < bytes.len() && bytes[idx + 1] == b'\n' {
                    idx += 2;
                } else {
                    idx += 1;
                }
                start = idx;
            }
            b'\n' => {
                parts.push(&text[start..idx]);
                idx += 1;
                start = idx;
            }
            _ => {
                idx += 1;
            }
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Renders caption cues in `YouTube` `.sbv` format (`H:MM:SS.mmm,H:MM:SS.mmm`).
pub fn render_sbv(cues: &[CaptionCue]) -> String {
    let mut out = String::new();
    for cue in cues {
        let (start, end) = sanitized_cue_bounds(cue);
        let start_ts = format_sbv_timestamp(start);
        let end_ts = format_sbv_timestamp(end);
        let _ = writeln!(out, "{start_ts},{end_ts}");
        for line in &cue.lines {
            for part in split_embedded_newlines(line) {
                if !part.trim().is_empty() {
                    out.push_str(part);
                    out.push('\n');
                }
            }
        }
        out.push('\n');
    }
    out
}

/// Renders caption cues as a valid `TTML 1.0` XML document with strict XML escaping
/// on every caption line and `<br/>` line joins.
pub fn render_ttml(cues: &[CaptionCue]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <tt xml:lang=\"en\" xmlns=\"http://www.w3.org/ns/ttml\">\n\
         \x20\x20<body>\n\
         \x20\x20\x20\x20<div>\n",
    );

    for cue in cues {
        let (start, end) = sanitized_cue_bounds(cue);
        let start_ts = format_ttml_timestamp(start);
        let end_ts = format_ttml_timestamp(end);
        let escaped_body = cue
            .lines
            .iter()
            .map(String::as_str)
            .flat_map(split_embedded_newlines)
            .map(escape_xml)
            .collect::<Vec<_>>()
            .join("<br/>");
        let _ = writeln!(
            out,
            "      <p begin=\"{start_ts}\" end=\"{end_ts}\">{escaped_body}</p>"
        );
    }

    out.push_str("    </div>\n  </body>\n</tt>\n");
    out
}

fn is_illegal_xml_1_0_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{0000}'..='\u{0008}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000E}'..='\u{001F}'
            | '\u{FFFE}'
            | '\u{FFFF}'
    )
}

fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if is_illegal_xml_1_0_char(ch) {
            continue;
        }
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_cue(index: usize, start_sec: f64, end_sec: f64, lines: &[&str]) -> CaptionCue {
        CaptionCue {
            index,
            start_sec,
            end_sec,
            lines: lines.iter().copied().map(str::to_owned).collect(),
        }
    }

    #[test]
    fn lint_passes_clean_cues_and_tracks_max_cps() {
        let cfg = CaptionQcConfig::default();
        let cues = vec![
            make_cue(1, 0.0, 2.0, &["Hello world from Rust."]),
            make_cue(2, 2.1, 4.1, &["Second cue line one", "Second cue line two"]),
        ];

        let report = lint_caption_cues(&cues, &cfg);
        assert!(report.pass);
        assert_eq!(report.cue_count, 2);
        assert_eq!(report.issues.len(), 0);
        // Cue 2 has 19 + 1 + 19 = 39 chars over 2.0s => 19.5 CPS.
        assert!((report.max_observed_cps - 19.5).abs() < 1e-6);
    }

    #[test]
    fn lint_detects_all_seven_issue_kinds() {
        let cfg = CaptionQcConfig::default();
        let cues = vec![
            // Cue 1: CPS > 20 (30 chars / 1.0s = 30.0 CPS)
            make_cue(1, 0.0, 1.0, &["123456789012345678901234567890"]),
            // Cue 2: LineTooLong (45 chars > 42)
            make_cue(
                2,
                1.2,
                4.5,
                &["This single caption line is forty five chars!"],
            ),
            // Cue 3: TooManyLines (3 > 2)
            make_cue(3, 4.7, 7.0, &["Line one", "Line two", "Line three"]),
            // Cue 4: FlashCue (0.4s < 0.8s)
            make_cue(4, 7.2, 7.6, &["Short"]),
            // Cue 5: Overlap with cue 4 (starts at 7.5 < 7.6)
            make_cue(5, 7.5, 9.0, &["Overlaps previous"]),
            // Cue 6: GapTooShort after cue 5 (9.03 - 9.00 = 0.03 < 0.08)
            make_cue(6, 9.03, 10.5, &["Too close"]),
            // Cue 7: EmptyCue (whitespace only)
            make_cue(7, 10.7, 12.0, &["   "]),
        ];

        let report = lint_caption_cues(&cues, &cfg);
        assert!(!report.pass);
        assert_eq!(report.cue_count, 7);

        let has_issue = |cue_idx: usize, kind: CaptionIssueKind| {
            report
                .issues
                .iter()
                .any(|issue| issue.cue_index == cue_idx && issue.kind == kind)
        };

        assert!(has_issue(1, CaptionIssueKind::CpsExceeded));
        assert!(has_issue(2, CaptionIssueKind::LineTooLong));
        assert!(has_issue(3, CaptionIssueKind::TooManyLines));
        assert!(has_issue(4, CaptionIssueKind::FlashCue));
        assert!(has_issue(5, CaptionIssueKind::Overlap));
        assert!(has_issue(6, CaptionIssueKind::GapTooShort));
        assert!(has_issue(7, CaptionIssueKind::EmptyCue));
    }

    #[test]
    fn lint_sanitizes_invalid_config_and_uses_positional_index_fallback() {
        let bad_cfg = CaptionQcConfig {
            max_cps: f64::NAN,
            max_line_chars: 0,
            max_lines: 0,
            min_duration_sec: -2.0,
            min_gap_sec: f64::INFINITY,
        };
        let cues = vec![make_cue(0, 0.0, 0.3, &["Fast"])];

        let report = lint_caption_cues(&cues, &bad_cfg);
        assert!(!report.pass);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].cue_index, 1);
        assert_eq!(report.issues[0].kind, CaptionIssueKind::FlashCue);
        assert!((report.issues[0].limit - 0.8).abs() < 1e-6);
    }

    #[test]
    fn snap_cues_snaps_within_window_and_respects_boundaries() {
        let cues = vec![
            // Start 0.92 -> snaps to 1.00; end 2.90 -> snaps to 3.00.
            make_cue(9, 0.92, 2.90, &["First cue"]),
            // Start 3.06 -> snaps to 3.00 (meets prev end); end 4.92 -> blocked from snapping to
            // 5.00 because next cue starts at 4.96.
            make_cue(10, 3.06, 4.92, &["Second cue"]),
            // Starts at 4.96 (far from 3.00, snaps to 5.00); end 5.50 far from cuts, unchanged.
            make_cue(11, 4.96, 5.50, &["Third cue"]),
            // Tiny cue near cut 6.00: snapping start or end would leave < MIN_NON_DEGENERATE_SEC.
            make_cue(12, 5.98, 6.02, &["Tiny"]),
            // Next cue starts at 6.04: cut 6.00 < prev_end 6.02, so start must not cross prev_end.
            make_cue(13, 6.04, 7.50, &["After tiny"]),
        ];
        let shot_cuts = [f64::NAN, -1.0, 6.00, 1.00, 3.00, 3.00, 5.00];

        let snapped = snap_cues_to_shot_changes(&cues, &shot_cuts, 0.15);
        assert_eq!(snapped.len(), 5);
        assert_eq!(snapped[0].index, 1);
        assert!((snapped[0].start_sec - 1.00).abs() < 1e-9);
        assert!((snapped[0].end_sec - 3.00).abs() < 1e-9);

        assert_eq!(snapped[1].index, 2);
        assert!((snapped[1].start_sec - 3.00).abs() < 1e-9);
        assert!((snapped[1].end_sec - 4.92).abs() < 1e-9);

        assert_eq!(snapped[2].index, 3);
        assert!((snapped[2].start_sec - 5.00).abs() < 1e-9);
        assert!((snapped[2].end_sec - 5.50).abs() < 1e-9);

        assert_eq!(snapped[3].index, 4);
        assert!((snapped[3].start_sec - 5.98).abs() < 1e-9);
        assert!((snapped[3].end_sec - 6.02).abs() < 1e-9);
        assert!(snapped[3].start_sec < snapped[3].end_sec);

        assert_eq!(snapped[4].index, 5);
        assert!((snapped[4].start_sec - 6.04).abs() < 1e-9);
        assert!(snapped[4].start_sec >= snapped[3].end_sec);
    }

    #[test]
    fn snap_cues_returns_unchanged_on_invalid_window_or_empty_cuts() {
        let cues = vec![make_cue(5, 1.05, 2.95, &["Keep me"])];
        let unchanged_empty = snap_cues_to_shot_changes(&cues, &[], 0.15);
        assert_eq!(unchanged_empty[0].index, 5);
        assert!((unchanged_empty[0].start_sec - 1.05).abs() < 1e-9);

        let unchanged_window = snap_cues_to_shot_changes(&cues, &[1.0], 0.0);
        assert_eq!(unchanged_window[0].index, 5);
        assert!((unchanged_window[0].start_sec - 1.05).abs() < 1e-9);
    }

    #[test]
    fn auto_fix_balances_two_lines_at_punctuation_and_conjunctions() {
        let cfg = CaptionQcConfig::default();
        let cues = vec![
            make_cue(
                1,
                0.0,
                3.5,
                &["We recorded the demo today,   and we shipped it fast."],
            ),
            make_cue(
                2,
                4.0,
                7.5,
                &["You can edit captions locally because it runs in Rust"],
            ),
        ];

        let fixed = auto_fix_caption_cues(&cues, &cfg, false);
        assert_eq!(fixed.len(), 2);
        assert_eq!(
            fixed[0].lines,
            vec![
                "We recorded the demo today,".to_owned(),
                "and we shipped it fast.".to_owned()
            ]
        );
        assert_eq!(
            fixed[1].lines,
            vec![
                "You can edit captions locally".to_owned(),
                "because it runs in Rust".to_owned()
            ]
        );

        let report = lint_caption_cues(&fixed, &cfg);
        assert!(report.pass);
        assert_eq!(report.issues.len(), 0);
    }

    #[test]
    fn auto_fix_strips_hi_brackets_merges_micro_cues_and_fixes_overlaps() {
        let cfg = CaptionQcConfig::default();
        let cues = vec![
            // Pure HI cue -> dropped completely.
            make_cue(1, 0.0, 1.0, &["[music]"]),
            // Pure parenthetical HI cue -> dropped completely.
            make_cue(2, 1.1, 2.0, &["(applause)"]),
            // Micro-cue (0.3s) with inline HI bracket and double spaces -> merges with next cue.
            make_cue(3, 2.5, 2.8, &["Wait  [laughter]"]),
            make_cue(4, 2.95, 4.2, &["watch this  demo."]),
            // Overlapping cue after merged cue (starts at 4.10 < 4.20)
            make_cue(5, 4.10, 5.50, &["Overlapping  follow up (sighs)"]),
            // Short-gap cue (starts at 5.52, gap 0.02 < 0.08)
            make_cue(6, 5.52, 7.00, &["Final clean line"]),
        ];

        let fixed = auto_fix_caption_cues(&cues, &cfg, true);
        assert_eq!(fixed.len(), 3);

        // First kept cue is merged cues 3 + 4.
        assert_eq!(fixed[0].index, 1);
        assert_eq!(fixed[0].lines, vec!["Wait watch this demo.".to_owned()]);
        assert!((fixed[0].start_sec - 2.5).abs() < 1e-9);
        // Trimmed from 4.20 to 4.10 - 0.08 = 4.02 to resolve overlap with next cue.
        assert!((fixed[0].end_sec - 4.02).abs() < 1e-9);

        // Second kept cue has inline "(sighs)" stripped and spacing collapsed.
        assert_eq!(fixed[1].index, 2);
        assert_eq!(fixed[1].lines, vec!["Overlapping follow up".to_owned()]);
        assert!(fixed[1].start_sec >= fixed[0].end_sec + cfg.min_gap_sec - 1e-9);

        // Third kept cue has at least min_gap_sec from second cue.
        assert_eq!(fixed[2].index, 3);
        assert_eq!(fixed[2].lines, vec!["Final clean line".to_owned()]);
        assert!(fixed[2].start_sec >= fixed[1].end_sec + cfg.min_gap_sec - 1e-9);

        let report = lint_caption_cues(&fixed, &cfg);
        assert!(report.pass);
        assert_eq!(report.issues.len(), 0);
    }

    #[test]
    fn render_sbv_formats_youtube_timestamps_and_multiline_cues() {
        let cues = vec![
            make_cue(1, 1.25, 3.5, &["Hello YouTube", "Second line"]),
            make_cue(2, 3661.005, 3665.0, &["One hour mark"]),
        ];

        let sbv = render_sbv(&cues);
        let expected = "\
0:00:01.250,0:00:03.500\n\
Hello YouTube\n\
Second line\n\
\n\
1:01:01.005,1:01:05.000\n\
One hour mark\n\
\n";
        assert_eq!(sbv, expected);
    }

    #[test]
    fn render_ttml_produces_valid_xml_with_strict_escaping_and_br_joins() {
        let cues = vec![
            make_cue(1, 1.25, 3.5, &["Line one", "<script>&\"test\"'"]),
        ];

        let ttml = render_ttml(&cues);
        let expected = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<tt xml:lang=\"en\" xmlns=\"http://www.w3.org/ns/ttml\">\n",
            "  <body>\n",
            "    <div>\n",
            "      <p begin=\"00:00:01.250\" end=\"00:00:03.500\">Line one<br/>&lt;script&gt;&amp;&quot;test&quot;&apos;</p>\n",
            "    </div>\n",
            "  </body>\n",
            "</tt>\n",
        );
        assert_eq!(ttml, expected);
    }

    #[test]
    fn lint_report_round_trips_json_on_zero_negative_nan_and_huge_timestamps() {
        let cfg = CaptionQcConfig::default();

        // Negative timestamps alone must never pass lint.
        let neg_only = vec![make_cue(1, -5.0, -1.0, &["Negative cue"])];
        let neg_report = lint_caption_cues(&neg_only, &cfg);
        assert!(!neg_report.pass);
        assert!(
            neg_report
                .issues
                .iter()
                .any(|issue| issue.kind == CaptionIssueKind::FlashCue
                    && issue.measured.abs() < 1e-9)
        );

        let cues = vec![
            // Zero-duration cue with non-empty text (would previously yield INFINITY CPS).
            make_cue(1, 1.0, 1.0, &["Zero duration"]),
            // Negative timestamps with positive span.
            make_cue(2, -3.0, -1.0, &["Negative"]),
            // NaN start timestamp.
            make_cue(3, f64::NAN, 2.0, &["NaN start"]),
            // Overflowing span (end - start = +inf).
            make_cue(4, -1e308, 1e308, &["Overflow span"]),
            // Overflowing overlap delta against cue 4 (prev.end - curr.start = +inf).
            make_cue(5, -1e308, 2.0, &["Overflow overlap"]),
        ];

        let report = lint_caption_cues(&cues, &cfg);
        assert!(!report.pass);
        assert!(report.max_observed_cps.is_finite());
        for issue in &report.issues {
            assert!(issue.measured.is_finite());
            assert!(issue.limit.is_finite());
        }

        let json = serde_json::to_string(&report).expect("CaptionQcReport should serialize");
        let decoded: CaptionQcReport =
            serde_json::from_str(&json).expect("CaptionQcReport should round-trip");
        assert_eq!(decoded, report);
    }

    #[test]
    fn render_ttml_strips_illegal_xml_control_chars_and_splits_embedded_newlines() {
        let cues = vec![make_cue(
            1,
            0.5,
            2.5,
            &["A\x00B\x07C\x0BD\x0CE\x1FF\u{FFFE}\u{FFFF}\nLine\t2\r\nLine 3\rLine 4"],
        )];

        let ttml = render_ttml(&cues);
        assert!(!ttml.contains('\0'));
        assert!(!ttml.contains('\x07'));
        assert!(!ttml.contains('\x0B'));
        assert!(!ttml.contains('\x0C'));
        assert!(!ttml.contains('\x1F'));
        assert!(!ttml.contains('\u{FFFE}'));
        assert!(!ttml.contains('\u{FFFF}'));

        let expected = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<tt xml:lang=\"en\" xmlns=\"http://www.w3.org/ns/ttml\">\n",
            "  <body>\n",
            "    <div>\n",
            "      <p begin=\"00:00:00.500\" end=\"00:00:02.500\">ABCDEF<br/>Line\t2<br/>Line 3<br/>Line 4</p>\n",
            "    </div>\n",
            "  </body>\n",
            "</tt>\n",
        );
        assert_eq!(ttml, expected);
    }

    #[test]
    fn render_sbv_sanitizes_embedded_newlines_and_preserves_block_framing() {
        let cues = vec![
            make_cue(
                1,
                0.0,
                2.0,
                &["First line\n\nSecond line\r\n   \r\nThird line\rFourth line"],
            ),
            make_cue(2, 2.5, 4.0, &["Next cue"]),
        ];

        let sbv = render_sbv(&cues);
        let expected = concat!(
            "0:00:00.000,0:00:02.000\n",
            "First line\n",
            "Second line\n",
            "Third line\n",
            "Fourth line\n",
            "\n",
            "0:00:02.500,0:00:04.000\n",
            "Next cue\n",
            "\n",
        );
        assert_eq!(sbv, expected);
        assert_eq!(sbv.trim_end().split("\n\n").count(), 2);
    }

    #[test]
    fn strip_hi_brackets_handles_many_unclosed_openers_in_linear_time() {
        let prefix = "[".repeat(5_000);
        let input = format!("{prefix}keep this text (applause) [music]");
        let stripped = strip_hearing_impaired_brackets(&input);
        assert_eq!(
            collapse_whitespace(&stripped),
            format!("{prefix}keep this text")
        );

        let opens = "(".repeat(5_000);
        let closes = "]".repeat(5_000);
        let mismatched = format!("{opens}still here{closes}");
        assert_eq!(strip_hearing_impaired_brackets(&mismatched), mismatched);
    }

    #[test]
    fn snap_cues_enforces_symmetric_headroom_and_falls_back_to_second_cut() {
        let cues = vec![
            // Anchor cue ending at 2.96; neither 2.92 nor 3.09 can legally snap its bounds.
            make_cue(1, 2.92, 2.96, &["Prev anchor"]),
            // Start 3.00: closest cut 2.92 violates prev_end (2.96); falls back to 3.09.
            // End 4.92: closest cut 4.98 violates next_start (4.96); falls back to 4.84.
            make_cue(2, 3.00, 4.92, &["Middle cue"]),
            // Anchor cue starting at 4.96.
            make_cue(3, 4.96, 6.00, &["Next anchor"]),
            // Tight cue 10.00..10.08: cut 10.04 would leave only 0.04s (< 0.05s),
            // so neither start nor end may snap to 10.04.
            make_cue(4, 10.00, 10.08, &["Tight cue"]),
        ];
        let shot_cuts = [2.92, 3.09, 4.84, 4.98, 10.04];

        let snapped = snap_cues_to_shot_changes(&cues, &shot_cuts, 0.15);
        assert_eq!(snapped.len(), 4);
        assert!((snapped[0].end_sec - 2.96).abs() < 1e-9);
        assert!((snapped[1].start_sec - 3.09).abs() < 1e-9);
        assert!((snapped[1].end_sec - 4.84).abs() < 1e-9);
        assert!((snapped[3].start_sec - 10.00).abs() < 1e-9);
        assert!((snapped[3].end_sec - 10.08).abs() < 1e-9);
    }
}
