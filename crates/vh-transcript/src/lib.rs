pub mod caption_qc;
pub mod engine;
pub use caption_qc::{
    CaptionIssue, CaptionIssueKind, CaptionQcConfig, CaptionQcReport, auto_fix_caption_cues,
    lint_caption_cues, render_sbv, render_ttml, snap_cues_to_shot_changes,
};
pub mod rough_cut;
pub use rough_cut::{
    RoughCutCandidate, RoughCutConfig, RoughCutReason, TranscriptWord, ZoomKeyframePoint,
    build_manual_cut_range, build_smart_zoom_keyframe_specs, detect_rough_cut_candidates,
};

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use thiserror::Error;

/// Known NVIDIA Parakeet TDT 0.6B v2 mishears documented in Daniel's `video-polish/SKILL.md`.
pub const KNOWN_MISHEARS: &[(&str, &str)] = &[
    ("cloud code", "Claude Code"),
    ("Cloud Code", "Claude Code"),
    ("codecs", "Codex"),
    ("Codecs", "Codex"),
    ("herder", "Herdr"),
    ("Herder", "Herdr"),
    ("fully on", "fully"),
    ("fully un", "fully"),
    ("takumi", "Takumi"),
];

#[derive(Debug, Error)]
pub enum TranscriptError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("parakeet script not found at {0}")]
    ParakeetMissing(PathBuf),

    #[error("parakeet transcription failed: {0}")]
    TranscribeFailed(String),

    #[error("transcript is empty: {0}")]
    Empty(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WordStamp {
    pub word: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub flagged_mishear: Option<String>,
    #[serde(default)]
    pub confidence: Option<f32>,
}

/// Auditable manual correction for a single word slot in a transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionCorrection {
    pub word_index: usize,
    pub expected: String,
    pub replacement: String,
    pub reviewer: String,
}

/// Candidate vertical short mined from a long-form transcript across 6 editorial lanes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortCandidate {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub score: u8,
    pub hook_line: String,
    pub transcript_excerpt: String,
    pub lane_scores: [u8; 6],
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptionCue {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptDoc {
    pub words: Vec<WordStamp>,
    pub applied_fixes: usize,
    pub cues: Vec<CaptionCue>,
}

/// Returns `(index, WordStamp)` for every non-empty word whose `confidence` is below `threshold`.
pub fn low_confidence_words(words: &[WordStamp], threshold: f32) -> Vec<(usize, WordStamp)> {
    words
        .iter()
        .enumerate()
        .filter(|(_, stamp)| {
            !stamp.word.trim().is_empty() && stamp.confidence.is_some_and(|conf| conf < threshold)
        })
        .map(|(idx, stamp)| (idx, stamp.clone()))
        .collect()
}

/// Applies reviewer-verified word replacements only when the target index still matches `expected`.
/// Returns `(applied, rejected)` counts and records reviewer provenance in `flagged_mishear`.
pub fn apply_auditable_word_corrections(
    words: &mut [WordStamp],
    corrections: &[CaptionCorrection],
) -> (usize, usize) {
    let mut applied = 0usize;
    let mut rejected = 0usize;
    for corr in corrections {
        let replacement = corr.replacement.trim();
        let expected = corr.expected.trim();
        if replacement.is_empty() || expected.is_empty() {
            rejected += 1;
            continue;
        }
        let Some(slot) = words.get_mut(corr.word_index) else {
            rejected += 1;
            continue;
        };
        if slot.word.trim().eq_ignore_ascii_case(expected) {
            let reviewer = if corr.reviewer.trim().is_empty() {
                "reviewer"
            } else {
                corr.reviewer.trim()
            };
            slot.flagged_mishear = Some(format!("{} -> {replacement} (by {reviewer})", slot.word));
            replacement.clone_into(&mut slot.word);
            applied += 1;
        } else {
            rejected += 1;
        }
    }
    (applied, rejected)
}

/// Builds caption cues respecting `max_chars` per line, `max_lines` per cue, pause gap breaks
/// (`>= gap_break_sec`, typically `0.42s`), and sentence-ending punctuation (`.`, `!`, `?`).
pub fn build_cues_with_gap_break(
    words: &[WordStamp],
    max_chars: usize,
    max_lines: usize,
    gap_break_sec: f64,
) -> Vec<CaptionCue> {
    let char_limit = max_chars.max(8);
    let line_limit = max_lines.clamp(1, 4);
    let pause_limit = if gap_break_sec.is_finite() && gap_break_sec > 0.0 {
        gap_break_sec
    } else {
        0.42
    };
    let clean: Vec<&WordStamp> = words.iter().filter(|w| !w.word.trim().is_empty()).collect();
    let mut cues: Vec<CaptionCue> = Vec::new();
    let mut cur_lines: Vec<String> = vec![String::new()];
    let mut cue_start = 0.0_f64;
    let mut cue_end = 0.0_f64;
    let mut prev_end: Option<f64> = None;

    let flush = |cues: &mut Vec<CaptionCue>,
                 lines: &mut Vec<String>,
                 start: f64,
                 end: f64| {
        if lines.first().is_some_and(|first| !first.is_empty()) {
            let finished = std::mem::replace(lines, vec![String::new()]);
            cues.push(CaptionCue {
                index: cues.len() + 1,
                start_sec: start,
                end_sec: end.max(start + 0.2),
                lines: finished,
            });
        }
    };

    for stamp in clean {
        if cur_lines[0].is_empty() {
            cue_start = stamp.start_sec;
        } else if prev_end.is_some_and(|prior| (stamp.start_sec - prior) >= pause_limit) {
            flush(&mut cues, &mut cur_lines, cue_start, cue_end);
            cue_start = stamp.start_sec;
        }

        let token = stamp.word.trim();
        let active_len = cur_lines.last().map_or(0, |line| line.chars().count());
        let candidate_len = if active_len == 0 {
            token.chars().count()
        } else {
            active_len + 1 + token.chars().count()
        };

        if active_len == 0 || candidate_len <= char_limit {
            if let Some(active) = cur_lines.last_mut() {
                if !active.is_empty() {
                    active.push(' ');
                }
                active.push_str(token);
            }
            cue_end = stamp.end_sec;
        } else if cur_lines.len() < line_limit {
            cur_lines.push(token.to_owned());
            cue_end = stamp.end_sec;
        } else {
            flush(&mut cues, &mut cur_lines, cue_start, cue_end);
            token.clone_into(&mut cur_lines[0]);
            cue_start = stamp.start_sec;
            cue_end = stamp.end_sec;
        }

        prev_end = Some(stamp.end_sec);
        let ends_sentence = token
            .trim_end_matches(['"', '\'', ')', ']'])
            .ends_with(['.', '!', '?']);
        if ends_sentence {
            flush(&mut cues, &mut cur_lines, cue_start, cue_end);
        }
    }

    flush(&mut cues, &mut cur_lines, cue_start, cue_end);
    cues
}

fn ends_with_sentence_punct(word: &str) -> bool {
    word.trim()
        .trim_end_matches(['"', '\'', ')', ']'])
        .ends_with(['.', '!', '?'])
}

/// Twice the fastest sustained speech. Real transcripts stay below it; broken timestamps, such as
/// every word at the same second, do not.
const MAX_SPOKEN_WORDS_PER_SEC: f64 = 12.0;

/// Words that suggest a payoff near the end of a clip. No trigger holds a space, so one that is
/// in the joined text is always inside a single word.
const PAYOFF_TRIGGERS: [&str; 18] = [
    "result", "means", "because", "therefore", "works", "saved", "faster", "better", "exact",
    "finally", "ready", "fix", "built", "ship", "takeaway", "summary", "done", "wins",
];

/// Words that suggest concrete proof anywhere in a clip.
const PROOF_TRIGGERS: [&str; 16] = [
    "benchmark", "tested", "measured", "proof", "demo", "live", "seconds", "percent", "minutes",
    "hours", "local", "zero", "fps", "4k", "lufs", "ms",
];

const HOOK_TRIGGERS: [&str; 17] = [
    "how", "why", "stop", "never", "secret", "mistake", "watch", "instead", "before", "after",
    "here", "fast", "proven", "three", "real", "built", "fixed",
];

/// A transcript read once, so that scoring a window does not read its words again.
struct SpokenWords<'a> {
    words: Vec<&'a WordStamp>,
    /// Counts among the words before index `i`.
    fillers: Vec<u32>,
    flagged: Vec<u32>,
    with_digits: Vec<u32>,
    /// The first word at or after `i` that ends a sentence, or the number of words.
    sentence_end: Vec<usize>,
    /// For each trigger, one more than the last word at or before `i` that holds it, or zero.
    payoff_seen: Vec<[u32; PAYOFF_TRIGGERS.len()]>,
    proof_seen: Vec<[u32; PROOF_TRIGGERS.len()]>,
    /// How often a word was read.
    #[cfg(test)]
    reads: std::cell::Cell<u64>,
    /// How many windows were looked at.
    #[cfg(test)]
    windows: std::cell::Cell<u64>,
}

/// The score of one window. Holds everything the notes need, so text is built only for windows
/// that are chosen.
struct WindowScore {
    lanes: [u8; 6],
    score: u8,
    words_per_sec: f64,
    clean_edges: bool,
}

/// Confidence values summed in word order. The order matters: `f32` sums round differently in
/// another one.
#[derive(Clone, Copy, Default)]
struct Confidence {
    sum: f32,
    count: usize,
}

impl Confidence {
    fn add(&mut self, value: Option<f32>) {
        if let Some(value) = value {
            self.sum += value;
            self.count += 1;
        }
    }
}

impl<'a> SpokenWords<'a> {
    fn new(words: Vec<&'a WordStamp>) -> Self {
        let mut this = Self {
            fillers: vec![0; words.len() + 1],
            flagged: vec![0; words.len() + 1],
            with_digits: vec![0; words.len() + 1],
            sentence_end: vec![words.len(); words.len() + 1],
            payoff_seen: Vec::with_capacity(words.len()),
            proof_seen: Vec::with_capacity(words.len()),
            words,
            #[cfg(test)]
            reads: std::cell::Cell::new(0),
            #[cfg(test)]
            windows: std::cell::Cell::new(0),
        };
        let mut payoff = [0; PAYOFF_TRIGGERS.len()];
        let mut proof = [0; PROOF_TRIGGERS.len()];
        for i in 0..this.words.len() {
            let word = this.text(i);
            let lower = word.to_ascii_lowercase();
            let bare = lower.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            let filler = matches!(bare, "um" | "uh" | "erm" | "hmm");
            let digit = word.chars().any(|c| c.is_ascii_digit());
            let flagged = this.words[i].flagged_mishear.is_some();
            this.fillers[i + 1] = this.fillers[i] + u32::from(filler);
            this.with_digits[i + 1] = this.with_digits[i] + u32::from(digit);
            this.flagged[i + 1] = this.flagged[i] + u32::from(flagged);
            for (seen, trigger) in payoff.iter_mut().zip(PAYOFF_TRIGGERS) {
                if lower.contains(trigger) {
                    *seen = i as u32 + 1;
                }
            }
            for (seen, trigger) in proof.iter_mut().zip(PROOF_TRIGGERS) {
                if lower.contains(trigger) {
                    *seen = i as u32 + 1;
                }
            }
            this.payoff_seen.push(payoff);
            this.proof_seen.push(proof);
        }
        for i in (0..this.words.len()).rev() {
            let ends = ends_with_sentence_punct(this.text(i));
            this.sentence_end[i] = if ends { i } else { this.sentence_end[i + 1] };
        }
        this
    }

    fn len(&self) -> usize {
        self.words.len()
    }

    fn text(&self, i: usize) -> &'a str {
        #[cfg(test)]
        self.reads.set(self.reads.get() + 1);
        self.words[i].word.trim()
    }

    fn joined(&self, start: usize, end: usize) -> String {
        (start..end).map(|i| self.text(i)).collect::<Vec<_>>().join(" ")
    }

    fn ends_sentence(&self, i: usize) -> bool {
        self.sentence_end[i] == i
    }

    /// Whether speech pauses for at least `gap_sec` after word `i`.
    fn pause_after(&self, i: usize, gap_sec: f64) -> bool {
        (self.words[i + 1].start_sec - self.words[i].end_sec) >= gap_sec
    }

    /// How many words of the window open it: its first sentence or its first 12 words.
    fn hook_len(&self, start: usize, end: usize) -> usize {
        let sentence_end = self.sentence_end[start];
        if sentence_end <= end {
            (sentence_end - start + 1).min(14)
        } else {
            (end - start + 1).min(12)
        }
    }

    fn hook_score(&self, start: usize, hook_len: usize) -> u8 {
        let hook_line = self.joined(start, start + hook_len);
        let hook_lower = hook_line.to_ascii_lowercase();
        let mut raw: u32 = 42;
        if hook_line.contains('?') {
            raw += 22;
        }
        if hook_line.chars().any(|c| c.is_ascii_digit()) {
            raw += 16;
        }
        let hits = HOOK_TRIGGERS
            .iter()
            .filter(|&&kw| {
                hook_lower
                    .split_whitespace()
                    .any(|tok| tok.trim_matches(|c: char| !c.is_ascii_alphanumeric()) == kw)
            })
            .count();
        raw += (hits.min(3) * 12) as u32;
        if hook_len <= 10 {
            raw += 8;
        }
        raw.min(100) as u8
    }

    /// Scores the window from word `start` to word `end`, both included.
    fn score(
        &self,
        start: usize,
        end: usize,
        hook_score: u8,
        weak_opening: bool,
        confidence: Confidence,
    ) -> WindowScore {
        let count = end - start + 1;
        let duration_sec = (self.words[end].end_sec - self.words[start].start_sec).max(0.1);
        let within = |counts: &[u32]| (counts[end + 1] - counts[start]) as usize;
        let held = |seen: &[u32], from: usize| seen.iter().filter(|&&s| s as usize > from).count();

        // Payoff and decision, in the last quarter
        let payoff_hits = held(&self.payoff_seen[end], start + (count * 3) / 4);
        let mut payoff_raw: u32 = 40 + (payoff_hits.min(3) * 16) as u32;
        if self.ends_sentence(end) {
            payoff_raw += 16;
        }

        // Clarity (confidence, low fillers, low mishear rate)
        let avg_conf = if confidence.count == 0 {
            0.92_f32
        } else {
            confidence.sum / (confidence.count as f32)
        };
        let clarity_raw = ((f64::from(avg_conf.clamp(0.0, 1.0)) * 96.0).round() as u32)
            .saturating_sub((within(&self.fillers).min(10) * 10) as u32)
            .saturating_sub((within(&self.flagged).min(25) * 4) as u32);

        // Pacing density (ideal 2.2..=3.6 words/sec)
        let words_per_sec = (count as f64) / duration_sec;
        let pacing_score: u8 = if (2.2..=3.6).contains(&words_per_sec) {
            95
        } else if (1.7..=4.2).contains(&words_per_sec) {
            78
        } else if (1.2..=4.8).contains(&words_per_sec) {
            58
        } else {
            35
        };

        // Concrete proof (numbers, units, evidence words)
        let proof_raw = 30
            + (within(&self.with_digits).min(4) * 14) as u32
            + (held(&self.proof_seen[end], start).min(3) * 12) as u32;

        // Self-contained boundaries
        let clean_start =
            start == 0 || self.ends_sentence(start - 1) || self.pause_after(start - 1, 0.42);
        let clean_end =
            end + 1 == self.len() || self.ends_sentence(end) || self.pause_after(end, 0.42);
        let mut boundary_raw = 35 + 30 * u32::from(clean_start) + 30 * u32::from(clean_end);
        if weak_opening {
            boundary_raw = boundary_raw.saturating_sub(25);
        }

        let lanes = [
            hook_score,
            payoff_raw.min(100) as u8,
            clarity_raw.min(100) as u8,
            pacing_score,
            proof_raw.min(100) as u8,
            boundary_raw.min(100) as u8,
        ];
        let weighted = lanes
            .iter()
            .zip([22, 20, 15, 15, 14, 14])
            .map(|(&lane, weight)| u32::from(lane) * weight)
            .sum::<u32>()
            / 100;
        WindowScore {
            lanes,
            score: weighted.min(100) as u8,
            words_per_sec,
            clean_edges: clean_start && clean_end,
        }
    }

    /// Whether the first word leans on what came before it.
    fn weak_opening(&self, start: usize) -> bool {
        matches!(
            self.text(start)
                .trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_lowercase()
                .as_str(),
            "and" | "but" | "also" | "which" | "then" | "or"
        )
    }

    fn candidate(&self, start: usize, end: usize) -> ShortCandidate {
        let mut confidence = Confidence::default();
        for word in &self.words[start..=end] {
            confidence.add(word.confidence);
        }
        let hook_len = self.hook_len(start, end);
        let hook_score = self.hook_score(start, hook_len);
        let window = self.score(start, end, hook_score, self.weak_opening(start), confidence);
        let mut notes = vec![format!(
            "pacing={:.2} wps ({} words)",
            window.words_per_sec,
            end - start + 1
        )];
        if window.lanes[0] >= 70 {
            notes.push("strong opening hook".to_owned());
        }
        if window.lanes[4] >= 65 {
            notes.push("contains concrete numbers or proof terms".to_owned());
        }
        if !window.clean_edges {
            notes.push("boundary may need trim polish".to_owned());
        }
        let (start_sec, end_sec) = (self.words[start].start_sec, self.words[end].end_sec);
        ShortCandidate {
            start_sec,
            end_sec,
            duration_sec: end_sec - start_sec,
            score: window.score,
            hook_line: self.joined(start, start + hook_len),
            transcript_excerpt: self.joined(start, end + 1),
            lane_scores: window.lanes,
            notes,
        }
    }
}

/// Mines non-overlapping long-to-short highlight candidates within `[min_sec, max_sec]` scored
/// across 6 editorial lanes: hook strength, payoff/decision, clarity, pacing density, concrete
/// proof, and self-contained boundaries.
///
/// Contract: at most `max_results` windows, best first, none sharing more than half of the
/// shorter one with another. The work is bounded for any transcript: no more than `max_sec` times
/// [`MAX_SPOKEN_WORDS_PER_SEC`] windows per word, and scoring a window does not read its words.
pub fn build_short_candidates(
    words: &[WordStamp],
    min_sec: f64,
    max_sec: f64,
    max_results: usize,
) -> Vec<ShortCandidate> {
    if words.is_empty()
        || max_results == 0
        || !min_sec.is_finite()
        || !max_sec.is_finite()
        || min_sec <= 0.0
        || max_sec < min_sec
    {
        return Vec::new();
    }
    let spoken = SpokenWords::new(words.iter().filter(|w| !w.word.trim().is_empty()).collect());
    mine_windows(&spoken, min_sec, max_sec, max_results)
}

fn mine_windows(
    spoken: &SpokenWords<'_>,
    min_sec: f64,
    max_sec: f64,
    max_results: usize,
) -> Vec<ShortCandidate> {
    let words = &spoken.words;
    let max_words = (max_sec * MAX_SPOKEN_WORDS_PER_SEC).ceil() as usize;
    // Windows by score, in the order they were found.
    let mut by_score: Vec<Vec<(u32, u32)>> = vec![Vec::new(); 101];
    for start in 0..spoken.len() {
        let natural =
            start == 0 || spoken.ends_sentence(start - 1) || spoken.pause_after(start - 1, 0.45);
        if !natural && !start.is_multiple_of(8) {
            continue;
        }
        let start_sec = words[start].start_sec;
        let weak_opening = spoken.weak_opening(start);
        let mut confidence = Confidence::default();
        let mut hook = (0, 0);
        for end in start..spoken.len().min(start.saturating_add(max_words)) {
            #[cfg(test)]
            spoken.windows.set(spoken.windows.get() + 1);
            confidence.add(words[end].confidence);
            let duration_sec = words[end].end_sec - start_sec;
            if duration_sec > max_sec {
                break;
            }
            if duration_sec < min_sec {
                continue;
            }
            let natural_end = end + 1 == spoken.len()
                || spoken.ends_sentence(end)
                || spoken.pause_after(end, 0.42)
                || (words[end + 1].end_sec - start_sec) > max_sec;
            if !natural_end {
                continue;
            }
            let hook_len = spoken.hook_len(start, end);
            if hook.0 != hook_len {
                hook = (hook_len, spoken.hook_score(start, hook_len));
            }
            let window = spoken.score(start, end, hook.1, weak_opening, confidence);
            by_score[usize::from(window.score)].push((start as u32, end as u32));
        }
    }

    let mut chosen: Vec<ShortCandidate> = Vec::new();
    for windows in by_score.iter_mut().rev() {
        windows.sort_by(|left, right| {
            let starts = |w: &(u32, u32)| words[w.0 as usize].start_sec;
            starts(left).total_cmp(&starts(right))
        });
        for &(start, end) in windows.iter() {
            if chosen.len() >= max_results {
                return chosen;
            }
            let (start, end) = (start as usize, end as usize);
            let (start_sec, end_sec) = (words[start].start_sec, words[end].end_sec);
            let duration_sec = end_sec - start_sec;
            let overlaps_existing = chosen.iter().any(|picked| {
                let inter_start = picked.start_sec.max(start_sec);
                let inter_end = picked.end_sec.min(end_sec);
                let inter = (inter_end - inter_start).max(0.0);
                let shorter_dur = picked.duration_sec.min(duration_sec);
                let min_dur = shorter_dur.max(0.01);
                (inter / min_dur) > 0.5
            });
            if !overlaps_existing {
                chosen.push(spoken.candidate(start, end));
            }
        }
    }
    chosen
}

/// Applies Daniel's known `Parakeet` mishear dictionary to a word list, preserving review flags.
pub fn apply_mishear_dictionary(words: &mut [WordStamp]) -> usize {
    let mut fixes = 0;
    for i in 0..words.len() {
        // Two-word phrase checks first.
        if i + 1 < words.len() {
            let pair = format!("{} {}", words[i].word, words[i + 1].word);
            for &(bad, good) in KNOWN_MISHEARS {
                if pair.eq_ignore_ascii_case(bad) {
                    let mut parts = good.split_whitespace();
                    if let Some(first) = parts.next() {
                        words[i].flagged_mishear = Some(format!("{pair} -> {good}"));
                        first.clone_into(&mut words[i].word);
                        if let Some(second) = parts.next() {
                            second.clone_into(&mut words[i + 1].word);
                        } else {
                            words[i + 1].word.clear();
                        }
                        fixes += 1;
                        break;
                    }
                }
            }
        }
        // Single-word checks.
        for &(bad, good) in KNOWN_MISHEARS {
            if !bad.contains(' ') && words[i].word.eq_ignore_ascii_case(bad) {
                words[i].flagged_mishear = Some(format!("{} -> {good}", words[i].word));
                good.clone_into(&mut words[i].word);
                fixes += 1;
                break;
            }
        }
    }
    fixes
}

/// Builds caption cues strictly obeying Daniel's `2 x 42` character rule (`<= 2` lines, `<= 42` chars per line).
pub fn build_cues_2x42(words: &[WordStamp]) -> Vec<CaptionCue> {
    let clean: Vec<&WordStamp> = words.iter().filter(|w| !w.word.trim().is_empty()).collect();
    let mut cues = Vec::new();
    let mut cur_lines: Vec<String> = vec![String::new()];
    let mut cue_start = 0.0;
    let mut cue_end = 0.0;

    for w in clean {
        if cur_lines[0].is_empty() {
            cue_start = w.start_sec;
        }
        let word = w.word.trim();
        let active_line = cur_lines.last_mut().expect("at least one line");
        let candidate_len = if active_line.is_empty() {
            word.chars().count()
        } else {
            active_line.chars().count() + 1 + word.chars().count()
        };

        if active_line.is_empty() || candidate_len <= 42 {
            if !active_line.is_empty() {
                active_line.push(' ');
            }
            active_line.push_str(word);
            cue_end = w.end_sec;
        } else if cur_lines.len() < 2 {
            cur_lines.push(word.to_owned());
            cue_end = w.end_sec;
        } else {
            cues.push(CaptionCue {
                index: cues.len() + 1,
                start_sec: cue_start,
                end_sec: cue_end.max(cue_start + 0.2),
                lines: cur_lines,
            });
            cur_lines = vec![word.to_owned()];
            cue_start = w.start_sec;
            cue_end = w.end_sec;
        }
    }

    if !cur_lines[0].is_empty() {
        cues.push(CaptionCue {
            index: cues.len() + 1,
            start_sec: cue_start,
            end_sec: cue_end.max(cue_start + 0.2),
            lines: cur_lines,
        });
    }
    cues
}

/// Renders standard `.srt` subtitle output.
pub fn render_srt(cues: &[CaptionCue]) -> String {
    let mut out = String::new();
    for cue in cues {
        let _ = writeln!(out, "{}", cue.index);
        let _ = writeln!(
            out,
            "{} --> {}",
            fmt_srt_time(cue.start_sec),
            fmt_srt_time(cue.end_sec)
        );
        for line in &cue.lines {
            let _ = writeln!(out, "{line}");
        }
        out.push('\n');
    }
    out
}

/// Renders `libass` `.ass` subtitles in Daniel's approved 1440p style:
/// Onest Medium 64 on a soft dark box, positioned clear of the bottom face bubble.
pub fn render_ass_1440p(cues: &[CaptionCue]) -> String {
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 2560\nPlayResY: 1440\nWrapStyle: 2\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Onest Medium,64,&H00FFFFFF,&H000000FF,&H80000000,&HB010141C,0,0,0,0,100,100,0,0,3,12,0,2,120,120,110,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for cue in cues {
        let text = cue.lines.join("\\N");
        let _ = writeln!(
            out,
            "Dialogue: 0,{},{},Default,,0,0,0,,{text}",
            fmt_ass_time(cue.start_sec),
            fmt_ass_time(cue.end_sec)
        );
    }
    out
}

/// Exports normalized word-level timing JSON matching `@remotion/captions` (`Caption[]`)
/// so Remotion and 21st.dev kinetic caption components consume Parakeet timestamps directly.
pub fn render_remotion_captions_json(words: &[WordStamp]) -> Result<String, TranscriptError> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct RemotionCaption {
        text: String,
        start_ms: u64,
        end_ms: u64,
        timestamp_ms: u64,
        confidence: f64,
    }

    let items: Vec<RemotionCaption> = words
        .iter()
        .filter(|w| !w.word.trim().is_empty())
        .enumerate()
        .map(|(i, w)| {
            let start_ms = (w.start_sec.max(0.0) * 1000.0).round() as u64;
            let end_ms = (w.end_sec.max(w.start_sec) * 1000.0).round() as u64;
            let text = if i == 0 {
                w.word.trim().to_owned()
            } else {
                format!(" {}", w.word.trim())
            };
            RemotionCaption {
                text,
                start_ms,
                end_ms,
                timestamp_ms: start_ms,
                confidence: w.confidence.map_or(1.0, f64::from),
            }
        })
        .collect();
    Ok(serde_json::to_string_pretty(&items)?)
}

/// Renders `WebVTT` output directly consumable by `dmtrKovalenko/fframes`'s `webvtt-parser` crate.
pub fn render_webvtt(cues: &[CaptionCue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        let _ = writeln!(
            out,
            "{} --> {}",
            fmt_vtt_time(cue.start_sec),
            fmt_vtt_time(cue.end_sec)
        );
        for line in &cue.lines {
            let _ = writeln!(out, "{line}");
        }
        out.push('\n');
    }
    out
}

// Anonymous files let the controller poll without blocking on pipe capacity
// or waiting for EOF from a descendant that inherited stdout or stderr.
fn run_parakeet(
    cmd: &mut Command,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> std::io::Result<std::process::Output> {
    use std::io::{ErrorKind, Read, Seek, SeekFrom};
    fn tail(mut file: std::fs::File) -> std::io::Result<Vec<u8>> {
        let mut buf = Vec::new();
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(65536)))?;
        file.take(65536).read_to_end(&mut buf)?;
        Ok(buf)
    }
    let start = Instant::now();
    let stdout = tempfile::tempfile()?;
    let stderr = tempfile::tempfile()?;
    cmd.stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?);
    let check = || {
        if cancelled() {
            Err(std::io::Error::new(
                ErrorKind::Interrupted,
                "Parakeet cancelled",
            ))
        } else if start.elapsed() >= timeout {
            Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "Parakeet timed out",
            ))
        } else {
            Ok(())
        }
    };
    check()?;
    let (mut child, group) = vh_core::proc::spawn_worker(cmd)?;
    let status = loop {
        match check().and_then(|()| child.try_wait()) {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(err) => {
                vh_core::proc::kill_process_group_and_child(&mut child);
                let _ = child.wait();
                return Err(err);
            }
        }
    };
    drop(group);
    Ok(std::process::Output {
        status,
        stdout: tail(stdout)?,
        stderr: tail(stderr)?,
    })
}

/// Extract word timestamps using the same engine selected by Doctor.
pub fn transcribe_with_parakeet(media_path: &Path) -> Result<TranscriptDoc, TranscriptError> {
    transcribe_with_parakeet_cancelable(media_path, Duration::from_secs(3600), &|| false)
}

/// Poll for cancellation during transcription. Returns an interrupted or
/// timed-out I/O error after killing the group and waiting for the script.
pub fn transcribe_with_parakeet_cancelable(
    media_path: &Path,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<TranscriptDoc, TranscriptError> {
    let (mut command, scratch) = engine::command(media_path)?;
    let out = run_parakeet(&mut command, timeout, cancelled)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return Err(TranscriptError::TranscribeFailed(format!(
            "transcription exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let json_path = stdout
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("words json:"))
        .map(|p| PathBuf::from(p.trim()))
        .ok_or_else(|| {
            TranscriptError::TranscribeFailed(format!(
                "transcription printed no `words json:` line; output was: {}",
                stdout.trim()
            ))
        })?;
    let raw = std::fs::read_to_string(&json_path).map_err(|e| {
        TranscriptError::TranscribeFailed(format!("cannot read {}: {e}", json_path.display()))
    })?;
    match scratch {
        engine::Scratch::Legacy => remove_script_temp_files(&json_path),
        engine::Scratch::Local(dir) => drop(dir),
        engine::Scratch::External => {}
    }
    let mut words = parse_parakeet_words(&raw)?;
    let applied_fixes = apply_mishear_dictionary(&mut words);
    let cues = build_cues_2x42(&words);
    Ok(TranscriptDoc {
        words,
        applied_fixes,
        cues,
    })
}

/// `polish.sh words` leaves `in.wav` and `words.json` in a fresh `mktemp -d` folder under the
/// system temp dir (RAM on this machine). Remove exactly those two files and the then empty
/// folder, and nothing else.
fn remove_script_temp_files(json_path: &Path) {
    let Some(dir) = json_path.parent() else {
        return;
    };
    let in_tmp = dir.parent() == Some(std::env::temp_dir().as_path())
        && dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("tmp."));
    if in_tmp && json_path.file_name().and_then(|n| n.to_str()) == Some("words.json") {
        let _ = std::fs::remove_file(dir.join("in.wav"));
        let _ = std::fs::remove_file(json_path);
        let _ = std::fs::remove_dir(dir);
    }
}

/// Parses Parakeet output: either the script's `{"words":[{"w","s","e"}]}` object or a plain
/// `WordStamp` array. Fails when no spoken word is left.
pub fn parse_parakeet_words(raw: &str) -> Result<Vec<WordStamp>, TranscriptError> {
    #[derive(Deserialize)]
    struct ScriptWord {
        w: String,
        s: f64,
        e: f64,
    }
    #[derive(Deserialize)]
    struct ScriptOut {
        words: Vec<ScriptWord>,
    }
    let words: Vec<WordStamp> = if let Ok(out) = serde_json::from_str::<ScriptOut>(raw) {
        out.words
            .into_iter()
            .map(|w| WordStamp {
                word: w.w,
                start_sec: w.s,
                end_sec: w.e.max(w.s),
                flagged_mishear: None,
                confidence: None,
            })
            .collect()
    } else {
        serde_json::from_str::<Vec<WordStamp>>(raw)?
    };
    let words: Vec<WordStamp> = words
        .into_iter()
        .filter(|w| {
            !w.word.trim().is_empty() && w.start_sec.is_finite() && w.end_sec.is_finite()
        })
        .collect();
    if words.is_empty() {
        return Err(TranscriptError::Empty(
            "Parakeet heard no words (silent or music-only audio, or no audio stream)".to_owned(),
        ));
    }
    Ok(words)
}

/// Writes the transcript where the other transcript commands look for it
/// (`work/transcript.words.json`) plus `captions.srt`, `.ass`, `.vtt` and `.remotion.json`.
/// Returns the written paths.
pub fn write_transcript_files(
    work_dir: &Path,
    doc: &TranscriptDoc,
) -> Result<Vec<PathBuf>, TranscriptError> {
    if doc.words.is_empty() {
        return Err(TranscriptError::Empty("refusing to write an empty transcript".to_owned()));
    }
    std::fs::create_dir_all(work_dir)?;
    let files = [
        ("transcript.words.json", serde_json::to_string_pretty(&doc.words)?),
        ("captions.srt", render_srt(&doc.cues)),
        ("captions.ass", render_ass_1440p(&doc.cues)),
        ("captions.vtt", render_webvtt(&doc.cues)),
        ("captions.remotion.json", render_remotion_captions_json(&doc.words)?),
    ];
    let stage = tempfile::Builder::new().prefix(".vh-transcript-").tempdir_in(work_dir)?;
    let mut paths = Vec::with_capacity(files.len());
    for (name, body) in files {
        vh_core::fs::write_atomic(&stage.path().join(name), body.as_bytes())?;
        paths.push(work_dir.join(name));
    }
    publish_transcript(work_dir, stage.path(), &paths)?;
    Ok(paths)
}

#[test]
fn transcript_reader_locks_the_publication_file() {
    let dir = tempfile::tempdir().unwrap();
    let reader = lock_transcript_parent(&dir.path().join("captions.srt")).unwrap();
    let writer = transcript_lock_file(dir.path()).unwrap();
    assert!(matches!(writer.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
    drop(reader);
    writer.try_lock().unwrap();
}

// Windows locks regular files, so readers and writers share a persistent sidecar.
fn transcript_lock_file(parent: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(windows)]
    return vh_core::fs::open_windows_lock(
        &parent.join(".vh-transcript.lock"),
        &mut std::fs::File::options(),
    );
    #[cfg(not(windows))]
    std::fs::File::open(parent)
}

/// Keep the returned handle alive while consuming a transcript artifact.
pub fn lock_transcript_parent(path: &Path) -> std::io::Result<std::fs::File> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let directory = transcript_lock_file(parent)?;
    directory.lock_shared()?;
    Ok(directory)
}

pub fn read_transcript_text(path: &Path) -> std::io::Result<String> {
    let _lock = lock_transcript_parent(path)?;
    std::fs::read_to_string(path)
}

/// Read all five outputs of a completed transcript publication.
pub fn read_transcript_files(work_dir: &Path) -> std::io::Result<TranscriptFiles> {
    let directory = transcript_lock_file(work_dir)?;
    directory.lock_shared()?;
    let read = |name: &str| std::fs::read_to_string(work_dir.join(name));
    Ok(TranscriptFiles {
        words_json: read("transcript.words.json")?,
        srt: read("captions.srt")?,
        ass: read("captions.ass")?,
        vtt: read("captions.vtt")?,
        remotion_json: read("captions.remotion.json")?,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub struct TranscriptFiles {
    pub words_json: String,
    pub srt: String,
    pub ass: String,
    pub vtt: String,
    pub remotion_json: String,
}

// Writers serialize on the directory. A concurrent multi-file reader must hold
// a shared lock there. Prefer links to keep the old names visible, but
// moving originals under the exclusive lock also permits rollback.
fn publish_transcript(
    work_dir: &Path,
    stage: &Path,
    paths: &[PathBuf],
) -> std::io::Result<()> {
    use std::fs;
    let directory = transcript_lock_file(work_dir)?;
    directory.lock()?;
    let backup = tempfile::Builder::new().prefix(".vh-previous-").tempdir_in(work_dir)?;
    let mut saved = Vec::new();
    let mut installed = Vec::new();
    let result = (|| {
        for path in paths {
            match path.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Ok(meta) if meta.is_file() => {}
                Ok(_) => return Err(std::io::Error::other("expected a regular transcript file")),
                Err(e) => return Err(e),
            }
            let old = backup.path().join(path.file_name().unwrap());
            if fs::hard_link(path, &old).is_err() {
                fs::rename(path, &old)?;
            }
            saved.push((old, path));
        }
        for path in paths.iter().rev() {
            fs::rename(stage.join(path.file_name().unwrap()), path)?;
            if !saved.iter().any(|(_, original)| *original == path) {
                installed.push(path);
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut restored = true;
        for path in installed {
            restored &= fs::remove_file(path).is_ok();
        }
        for (old, path) in saved.into_iter().rev() {
            if !restored && path == &paths[0] {
                // Words still have a backup. Withdraw the completion marker.
                let _ = fs::remove_file(path);
                break;
            }
            restored &= fs::rename(old, path).is_ok();
        }
        if !restored {
            // Preserve unrecovered originals, never advertise a partial set.
            let _ = backup.keep();
            return Err(std::io::Error::other(format!("transcript rollback incomplete after {error}")));
        }
        return Err(error);
    }
    directory.sync_all()
}

/// Rebuilds 2 x 42 caption cues after a cut. `map` takes a word's source range in ms and
/// returns its new timeline range, or `None` when the word was cut out.
pub fn captions_through_cut(
    words: &[WordStamp],
    map: impl Fn(u64, u64) -> Option<(u64, u64)>,
) -> Vec<CaptionCue> {
    let to_ms = |sec: f64| (sec.max(0.0) * 1000.0).round() as u64;
    let moved: Vec<WordStamp> = words
        .iter()
        .filter(|w| !w.word.trim().is_empty())
        .filter_map(|w| {
            let (start, end) = map(to_ms(w.start_sec), to_ms(w.end_sec))?;
            let mut out = w.clone();
            out.start_sec = start as f64 / 1000.0;
            out.end_sec = end as f64 / 1000.0;
            Some(out)
        })
        .collect();
    build_cues_with_gap_break(&moved, 42, 2, 0.42)
}

fn fmt_srt_time(secs: f64) -> String {
    let total_ms = (secs.max(0.0) * 1000.0).round() as u64;
    let h = total_ms / 3_600_000;
    let m = (total_ms % 3_600_000) / 60_000;
    let s = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

fn fmt_ass_time(secs: f64) -> String {
    let total_cs = (secs.max(0.0) * 100.0).round() as u64;
    let h = total_cs / 360_000;
    let m = (total_cs % 360_000) / 6000;
    let s = (total_cs % 6000) / 100;
    let cs = total_cs % 100;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn fmt_vtt_time(secs: f64) -> String {
    let total_ms = (secs.max(0.0) * 1000.0).round() as u64;
    let h = total_ms / 3_600_000;
    let m = (total_ms % 3_600_000) / 60_000;
    let s = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic speech at 2 to 4 words per second, with sentences, pauses and numbers.
    fn speech(count: usize, seed: u64) -> Vec<WordStamp> {
        let vocab = [
            "how", "we", "built", "the", "local", "render", "in", "12", "seconds", "and", "it",
            "works", "because", "every", "frame", "um", "is", "tested", "before", "you", "ship",
        ];
        let mut state = seed;
        let mut next = |n: u64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % n
        };
        let mut now_ms = 0;
        (0..count)
            .map(|_| {
                let mut word = vocab[next(vocab.len() as u64) as usize].to_owned();
                let ends = next(11) == 0;
                if ends {
                    word.push(if next(4) == 0 { '?' } else { '.' });
                }
                let start_ms = now_ms;
                let end_ms = start_ms + 150 + next(250);
                now_ms = end_ms + if ends { 200 + next(600) } else { next(60) };
                WordStamp {
                    word,
                    start_sec: start_ms as f64 / 1000.0,
                    end_sec: end_ms as f64 / 1000.0,
                    flagged_mishear: None,
                    confidence: Some(0.8 + next(20) as f32 / 100.0),
                }
            })
            .collect()
    }

    /// Score, start and end, recorded from 0.2.2 before the search was bounded.
    const GOLDEN: [(u8, f64, f64); 5] = [
        (93, 646.733, 666.099),
        (92, 341.416, 358.843),
        (91, 383.974, 410.1),
        (91, 727.759, 742.985),
        (90, 88.522, 117.723),
    ];

    #[test]
    fn short_candidates_for_real_speech_are_unchanged() {
        let words = speech(3000, 7);
        let got: Vec<(u8, f64, f64)> = build_short_candidates(&words, 15.0, 60.0, 5)
            .iter()
            .map(|c| (c.score, c.start_sec, c.end_sec))
            .collect();
        assert_eq!(got, GOLDEN);
        for c in build_short_candidates(&words, 15.0, 60.0, 5) {
            let said: Vec<&str> = words
                .iter()
                .filter(|w| w.start_sec >= c.start_sec && w.end_sec <= c.end_sec)
                .map(|w| w.word.as_str())
                .collect();
            assert_eq!(c.transcript_excerpt, said.join(" "));
        }
    }

    /// Generated transcripts with everything the search looks at: trigger words in odd case and
    /// punctuation, blanks, spaces inside a word, pauses, overlaps, missing confidence, flags,
    /// and 1 to 13 words per second.
    fn mixed(count: usize, seed: u64) -> Vec<WordStamp> {
        let vocab = [
            "How", "why", "\"never\"", "mistake", "three", "3", "4K", "MS.", "um", "Uh,", "hmm",
            "result", "Therefore", "better.", "exact?", "ship!", "tested", "percent", "50%", " ",
            "zero", "and", "But", "which", "or", "the", "a", "frame", "seconds", "live", "two words",
            "caf\u{e9}", "demo)", "it", "we", "make", "of", "on", "to", "then",
        ];
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let step = 77 + next(900);
        let mut now_ms = 0;
        (0..count)
            .map(|_| {
                let start_ms = now_ms;
                let end_ms = start_ms + step / 2 + next(step);
                now_ms += step / 2 + next(step) + if next(12) == 0 { 500 } else { 0 };
                WordStamp {
                    word: vocab[next(vocab.len() as u64) as usize].to_owned(),
                    start_sec: start_ms as f64 / 1000.0,
                    end_sec: end_ms as f64 / 1000.0,
                    flagged_mishear: (next(20) == 0).then(|| "check".to_owned()),
                    confidence: (next(5) != 0).then(|| next(1000) as f32 / 999.0),
                }
            })
            .collect()
    }

    const MIXED: (usize, &str) = (
        1118,
        "f95cfc8e9ff2d8010e39ba43f73d2e606f78141f5cc72f0b70944a50341984bd",
    );

    /// One digest over every field of the results for 240 searches, recorded from the search as
    /// it was before windows were scored from running totals.
    #[test]
    fn short_candidates_for_mixed_transcripts_are_unchanged() {
        let mut all = String::new();
        let mut found = 0;
        for seed in 0..80 {
            let words = mixed(260, seed);
            for (min, max, results) in [(4.0, 12.0, 4), (10.0, 30.0, 6), (15.0, 60.0, 5)] {
                let got = build_short_candidates(&words, min, max, results);
                found += got.len();
                all.push_str(&serde_json::to_string(&got).unwrap());
                all.push('\n');
            }
        }
        let digest = vh_core::ArtifactHash::of_slice(all.as_bytes()).to_hex();
        assert_eq!((found, digest.as_str()), MIXED);
    }

    /// An agent can send 20,000 words in one MCP call, with any timing. Counts, not seconds: the
    /// search may look at `max_words` windows per word and read each word a few times.
    #[test]
    fn the_work_of_a_search_is_bounded_for_any_timing() {
        for (case, count, step_sec) in [
            // All in one minute, every start with every end in reach.
            ("300 words a second", 20_000_u32, 0.003),
            // Just below the limit, so every window it allows is scored.
            ("11 words a second", 4_000, 0.09),
            ("speech", 4_000, 0.4),
        ] {
            let words: Vec<WordStamp> = (0..count)
                .map(|i| WordStamp {
                    word: "word.".to_owned(),
                    start_sec: f64::from(i) * step_sec,
                    end_sec: f64::from(i) * step_sec + step_sec / 2.0,
                    flagged_mishear: None,
                    confidence: Some(0.9),
                })
                .collect();
            let spoken = SpokenWords::new(words.iter().collect());
            let found = mine_windows(&spoken, 15.0, 60.0, 5);
            assert_eq!(found.len(), if step_sec < 0.01 { 0 } else { 5 }, "{case}");
            let (reads, windows) = (spoken.reads.get(), spoken.windows.get());
            if case == "11 words a second" {
                // The limit must not shorten windows of speech below it: 60 seconds hold 667.
                assert!(windows > u64::from(count) * 600, "{case}: {windows} windows");
            }
            assert!(windows <= u64::from(count) * 720, "{case}: {windows} windows");
            assert!(reads <= u64::from(count) * 20, "{case}: {reads} reads");
        }
    }

    #[test]
    fn parses_polish_script_words_and_refuses_empty_transcripts() {
        let raw = r#"{"words": [{"w": "Hello", "s": 0.5, "e": 0.9}, {"w": "", "s": 1.0, "e": 1.1},
            {"w": "world.", "s": 1.2, "e": 1.6}], "text": "Hello world."}"#;
        let words = parse_parakeet_words(raw).expect("script format parses");
        assert_eq!(words.len(), 2);
        assert_eq!(words[1].word, "world.");
        assert!((words[1].start_sec - 1.2).abs() < 1e-9);

        let plain = r#"[{"word":"Hi","start_sec":0.0,"end_sec":0.3,"flagged_mishear":null}]"#;
        assert_eq!(parse_parakeet_words(plain).expect("plain array").len(), 1);

        for empty in [r#"{"words": [], "text": ""}"#, "[]", r#"{"words":[{"w":" ","s":0,"e":1}]}"#] {
            let err = parse_parakeet_words(empty).expect_err("empty must fail");
            assert!(matches!(err, TranscriptError::Empty(_)), "{err}");
        }

        let tmp = std::env::temp_dir().join(format!("vh-transcript-empty-{}", std::process::id()));
        let doc = TranscriptDoc {
            words: Vec::new(),
            applied_fixes: 0,
            cues: Vec::new(),
        };
        assert!(write_transcript_files(&tmp, &doc).is_err());
        assert!(!tmp.join("transcript.words.json").exists());
    }

    #[test]
    fn cut_cues_break_on_sentences_and_pauses_and_count_characters() {
        let words = parse_parakeet_words(
            r#"{"words":[{"w":"Done.","s":0.0,"e":0.4},{"w":"two","s":0.5,"e":0.8},
            {"w":"éééééééééééééééé","s":4.0,"e":4.4},{"w":"éééééééééé","s":4.5,"e":4.9}]}"#,
        )
        .expect("words");
        let cues = captions_through_cut(&words, |s, e| Some((s, e)));
        assert_eq!(cues.len(), 3);
        assert_eq!(cues[2].lines.len(), 1);
        assert_eq!(build_cues_2x42(&words[2..])[0].lines.len(), 1);
    }

    #[test]
    fn disk_regression_missing_stage_rolls_back_installed_captions() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let stage = tempfile::tempdir_in(dir).unwrap();
        let paths = ["transcript.words.json", "captions.srt", "captions.ass", "captions.vtt"]
            .map(|name| dir.join(name));
        for path in &paths[..3] {
            std::fs::write(path, "old").unwrap();
        }
        // Two renames succeed before the missing SRT makes publication fail.
        for name in ["transcript.words.json", "captions.ass", "captions.vtt"] {
            std::fs::write(stage.path().join(name), "new").unwrap();
        }
        assert!(publish_transcript(dir, stage.path(), &paths).is_err());
        drop(stage);
        for path in &paths[..3] {
            assert_eq!(std::fs::read(path).unwrap(), b"old");
        }
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 3);
    }

    #[test]
    fn disk_regression_transcript_set() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let words = parse_parakeet_words(r#"{"words":[{"w":"new","s":0,"e":1}]}"#).unwrap();
        let doc = TranscriptDoc { cues: build_cues_2x42(&words), words, applied_fixes: 0 };
        for name in ["transcript.words.json", "captions.srt"] {
            std::fs::write(dir.join(name), "old").unwrap();
        }
        std::fs::create_dir(dir.join("captions.vtt")).unwrap();
        assert!(write_transcript_files(dir, &doc).is_err());
        for name in ["transcript.words.json", "captions.srt"] {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"old");
        }
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 3);
    }

    #[test]
    fn writes_words_file_and_captions_then_rebuilds_captions_after_a_cut() {
        let words = parse_parakeet_words(
            r#"{"words":[{"w":"One","s":0.0,"e":0.4},{"w":"um","s":0.5,"e":0.8},
            {"w":"two.","s":2.0,"e":2.4}]}"#,
        )
        .expect("words");
        let doc = TranscriptDoc {
            cues: build_cues_2x42(&words),
            words,
            applied_fixes: 0,
        };
        let dir = std::env::temp_dir().join(format!("vh-transcript-write-{}", std::process::id()));
        let written = write_transcript_files(&dir, &doc).expect("write");
        assert_eq!(written.len(), 5);
        let snapshot = read_transcript_files(&dir).expect("read transcript");
        let back: Vec<WordStamp> =
            serde_json::from_str(&snapshot.words_json).expect("WordStamp array");
        assert_eq!(back.len(), 3);
        assert!(snapshot.srt.contains("One um two."));
        std::fs::remove_dir_all(&dir).expect("cleanup");

        // Cut 450..1950 ms: "um" goes, "two." moves 1.5 s earlier.
        let cues = captions_through_cut(&doc.words, |s, e| {
            if e <= 450 {
                Some((s, e))
            } else if s >= 1950 {
                Some((s - 1500, e - 1500))
            } else {
                None
            }
        });
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].lines, vec!["One two.".to_owned()]);
        assert!((cues[0].end_sec - 0.9).abs() < 1e-9);
        assert_eq!(RoughCutReason::parse("filler_word"), Some(RoughCutReason::FillerWord));
        assert_eq!(RoughCutReason::parse("nope"), None);
    }

    #[test]
    fn fixes_parakeet_mishears_and_enforces_2x42_captions() {
        let mut words = vec![
            WordStamp { word: "We".into(), start_sec: 0.0, end_sec: 0.2, flagged_mishear: None, confidence: Some(0.98) },
            WordStamp { word: "ran".into(), start_sec: 0.2, end_sec: 0.4, flagged_mishear: None, confidence: Some(0.95) },
            WordStamp { word: "cloud".into(), start_sec: 0.4, end_sec: 0.6, flagged_mishear: None, confidence: Some(0.62) },
            WordStamp { word: "code".into(), start_sec: 0.6, end_sec: 0.8, flagged_mishear: None, confidence: Some(0.91) },
            WordStamp { word: "and".into(), start_sec: 0.8, end_sec: 1.0, flagged_mishear: None, confidence: Some(0.99) },
            WordStamp { word: "herder".into(), start_sec: 1.0, end_sec: 1.3, flagged_mishear: None, confidence: Some(0.55) },
            WordStamp { word: "with".into(), start_sec: 1.3, end_sec: 1.5, flagged_mishear: None, confidence: Some(0.97) },
            WordStamp { word: "codecs".into(), start_sec: 1.5, end_sec: 1.8, flagged_mishear: None, confidence: Some(0.70) },
        ];
        let fixes = apply_mishear_dictionary(&mut words);
        assert_eq!(fixes, 3);
        assert_eq!(words[2].word, "Claude");
        assert_eq!(words[3].word, "Code");
        assert_eq!(words[5].word, "Herdr");
        assert_eq!(words[7].word, "Codex");

        let cues = build_cues_2x42(&words);
        assert_ne!(cues.len(), 0);
        for c in &cues {
            assert!(c.lines.len() <= 2);
            for line in &c.lines {
                assert!(line.len() <= 42);
            }
        }
        let ass = render_ass_1440p(&cues);
        assert!(ass.contains("Onest Medium,64"));
        let srt = render_srt(&cues);
        assert!(srt.contains("Claude Code"));
        let vtt = render_webvtt(&cues);
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("Claude Code"));
        let remotion = render_remotion_captions_json(&words).expect("remotion json");
        assert!(remotion.contains("\"startMs\""));
        assert!(remotion.contains("Claude"));
    }

    #[test]
    fn low_confidence_auditable_corrections_gap_break_and_short_miner() {
        let mut words = vec![
            WordStamp { word: "Why".into(), start_sec: 0.0, end_sec: 0.3, flagged_mishear: None, confidence: Some(0.95) },
            WordStamp { word: "did".into(), start_sec: 0.3, end_sec: 0.6, flagged_mishear: None, confidence: Some(0.94) },
            WordStamp { word: "3".into(), start_sec: 0.6, end_sec: 0.9, flagged_mishear: None, confidence: Some(0.91) },
            WordStamp { word: "local".into(), start_sec: 0.9, end_sec: 1.3, flagged_mishear: None, confidence: Some(0.61) },
            WordStamp { word: "renders".into(), start_sec: 1.3, end_sec: 1.7, flagged_mishear: None, confidence: Some(0.92) },
            WordStamp { word: "finish?".into(), start_sec: 1.7, end_sec: 2.1, flagged_mishear: None, confidence: Some(0.96) },
            // 0.60s pause gap -> forces cue break
            WordStamp { word: "Our".into(), start_sec: 2.7, end_sec: 3.0, flagged_mishear: None, confidence: Some(0.95) },
            WordStamp { word: "benchmark".into(), start_sec: 3.0, end_sec: 3.5, flagged_mishear: None, confidence: Some(0.50) },
            WordStamp { word: "measured".into(), start_sec: 3.5, end_sec: 4.0, flagged_mishear: None, confidence: Some(0.93) },
            WordStamp { word: "60".into(), start_sec: 4.0, end_sec: 4.4, flagged_mishear: None, confidence: Some(0.97) },
            WordStamp { word: "fps".into(), start_sec: 4.4, end_sec: 4.8, flagged_mishear: None, confidence: Some(0.96) },
            WordStamp { word: "with".into(), start_sec: 4.8, end_sec: 5.1, flagged_mishear: None, confidence: Some(0.95) },
            WordStamp { word: "zero".into(), start_sec: 5.1, end_sec: 5.5, flagged_mishear: None, confidence: Some(0.97) },
            WordStamp { word: "drops".into(), start_sec: 5.5, end_sec: 5.9, flagged_mishear: None, confidence: Some(0.94) },
            WordStamp { word: "and".into(), start_sec: 5.9, end_sec: 6.2, flagged_mishear: None, confidence: Some(0.95) },
            WordStamp { word: "faster".into(), start_sec: 6.2, end_sec: 6.6, flagged_mishear: None, confidence: Some(0.96) },
            WordStamp { word: "results.".into(), start_sec: 6.6, end_sec: 7.1, flagged_mishear: None, confidence: Some(0.98) },
        ];

        let low = low_confidence_words(&words, 0.75);
        assert_eq!(low.len(), 2);
        assert_eq!(low[0].0, 3);
        assert_eq!(low[1].0, 7);

        let (applied, rejected) = apply_auditable_word_corrections(
            &mut words,
            &[
                CaptionCorrection {
                    word_index: 3,
                    expected: "local".into(),
                    replacement: "native".into(),
                    reviewer: "Daniel".into(),
                },
                CaptionCorrection {
                    word_index: 7,
                    expected: "wrong-expected".into(),
                    replacement: "ignored".into(),
                    reviewer: "Daniel".into(),
                },
            ],
        );
        assert_eq!(applied, 1);
        assert_eq!(rejected, 1);
        assert_eq!(words[3].word, "native");
        assert!(words[3].flagged_mishear.as_deref().is_some_and(|s| s.contains("Daniel")));

        let cues = build_cues_with_gap_break(&words, 42, 2, 0.42);
        assert!(cues.len() >= 2);
        assert!(cues[0].lines.join(" ").ends_with("finish?"));

        let shorts = build_short_candidates(&words, 4.0, 10.0, 3);
        assert_ne!(shorts.len(), 0);
        assert!(shorts[0].score >= 60);
        assert!((4.0..=10.0).contains(&shorts[0].duration_sec));
        assert!(shorts[0].lane_scores.iter().all(|&s| s <= 100));

        // Legacy WordStamp JSON without confidence still deserializes cleanly.
        let legacy: WordStamp = serde_json::from_str(
            r#"{"word":"hello","start_sec":0.0,"end_sec":0.4,"flagged_mishear":null}"#,
        )
        .expect("legacy word");
        assert_eq!(legacy.confidence, None);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod parent_death;

#[cfg(all(test, target_os = "linux"))]
#[test]
fn polish_dies_with_parent() {
    parent_death::check(".claude/skills/video-polish/scripts/polish.sh", |path| {
        transcribe_with_parakeet(path).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(10));
    });
}

#[cfg(target_os = "linux")]
#[cfg(test)]
#[test]
fn parakeet_timeout_reaps_group() {
    check_stop(false);
}
#[cfg(all(test, target_os = "linux"))]
#[test]
fn parakeet_cancel_reaps_group() {
    check_stop(true);
}
#[cfg(all(test, target_os = "linux"))]
fn check_stop(cancel: bool) {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("started");
    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            r#"sleep 3 &
echo "$$ $!" > "$1"
wait"#,
            "fixture",
        ])
        .arg(&marker);
    let start = Instant::now();
    let err = run_parakeet(&mut command, Duration::from_millis(500), &|| {
        cancel && marker.exists()
    })
    .unwrap_err();
    assert_eq!(
        err.kind(),
        if cancel {
            std::io::ErrorKind::Interrupted
        } else {
            std::io::ErrorKind::TimedOut
        }
    );
    assert!(start.elapsed() < Duration::from_secs(2));
    let pids = std::fs::read_to_string(marker).unwrap();
    let mut ids = pids.split_whitespace();
    assert!(!Path::new(&format!("/proc/{}", ids.next().unwrap())).exists());
    let worker = format!("/proc/{}/stat", ids.next().unwrap());
    while start.elapsed() < Duration::from_secs(2) {
        if !std::fs::read_to_string(&worker).is_ok_and(|s| !s.contains(") Z ")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn parakeet_retains_final_path_after_verbose_output() {
    let out = run_parakeet(
        Command::new("/bin/sh").args([
            "-c",
            "head -c 131072 /dev/zero; head -c 131072 /dev/zero >&2; echo 'words json: result.json'",
        ]),
        Duration::from_secs(5),
        &|| false,
    )
    .unwrap();
    assert!(out.status.success());
    assert!(out.stdout.ends_with(b"words json: result.json\n"));
    assert_eq!(out.stdout.len(), 65536);
    assert_eq!(out.stderr.len(), 65536);
}

#[test]
fn gap_transcript_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let publish = |word: &str| {
        let words = parse_parakeet_words(&format!(r#"{{"words":[{{"w":"{word}","s":0,"e":1}}]}}"#))
            .unwrap();
        let doc = TranscriptDoc {
            cues: build_cues_2x42(&words),
            words,
            applied_fixes: 0,
        };
        write_transcript_files(dir, &doc).unwrap();
    };
    let expected = ["first", "second"].map(|word| {
        publish(word);
        read_transcript_files(dir).unwrap()
    });
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for _ in 0..30 {
                publish("first");
                publish("second");
            }
        });
        loop {
            let snapshot = read_transcript_files(dir).unwrap();
            assert!(expected.contains(&snapshot), "{snapshot:?}");
            if writer.is_finished() {
                break;
            }
        }
    });
}
