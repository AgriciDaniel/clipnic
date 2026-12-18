//! Transcript-driven rough-cut candidate detection and Smart Zoom keyframe compilation.
//!
//! Produces non-destructive cut candidates (long silences, filler words, repeated takes,
//! and padded manual ranges) plus Smart Zoom keyframe specs aligned with `vh-timeline`
//! `ClipKeyframe` property and easing conventions.

use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashMap;

/// Type alias matching the transcript word timing record in this crate.
pub type TranscriptWord = crate::WordStamp;

/// Configuration for transcript-driven rough-cut detection and word-edge padding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoughCutConfig {
    /// Minimum inter-word silence gap (ms) before proposing a silence cut.
    pub max_silence_ms: u64,
    /// Leading safety padding (ms) preserved before the start of a kept word.
    pub word_pad_head_ms: u64,
    /// Trailing safety padding (ms) preserved after the end of a kept word.
    pub word_pad_tail_ms: u64,
    /// Recommended audio crossfade duration (ms) applied at edit boundaries.
    pub audio_crossfade_ms: u64,
    /// Single-word and multi-word filler phrases eligible for automatic removal.
    pub filler_words: Vec<String>,
    /// Whether to detect adjacent flubbed or repeated takes.
    pub detect_repeated_takes: bool,
    /// Minimum cut span (ms) after padding required to emit an automatic candidate.
    pub min_cut_duration_ms: u64,
}

impl Default for RoughCutConfig {
    fn default() -> Self {
        Self {
            max_silence_ms: 650,
            word_pad_head_ms: 35,
            word_pad_tail_ms: 50,
            audio_crossfade_ms: 20,
            filler_words: vec![
                "um".to_string(),
                "uh".to_string(),
                "erm".to_string(),
                "hmm".to_string(),
                "uhm".to_string(),
                "you know".to_string(),
                "i mean".to_string(),
            ],
            detect_repeated_takes: true,
            min_cut_duration_ms: 80,
        }
    }
}

/// Editorial reason a rough-cut candidate was proposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RoughCutReason {
    LongSilence,
    FillerWord,
    RepeatedTake,
    ManualSelection,
}

impl RoughCutReason {
    /// Parses a kebab-case reason name such as `long-silence` (underscores also accepted).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "long-silence" | "silence" => Some(Self::LongSilence),
            "filler-word" | "filler" => Some(Self::FillerWord),
            "repeated-take" | "repeat" => Some(Self::RepeatedTake),
            "manual-selection" | "manual" => Some(Self::ManualSelection),
            _ => None,
        }
    }

    fn priority(self) -> u8 {
        match self {
            Self::RepeatedTake => 4,
            Self::FillerWord => 3,
            Self::LongSilence => 2,
            Self::ManualSelection => 1,
        }
    }
}

/// A proposed non-destructive cut interval derived from word-level timestamps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoughCutCandidate {
    pub id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub reason: RoughCutReason,
    pub label: String,
    pub excerpt: String,
    pub confidence: f32,
}

/// Pure data keyframe point aligned with `vh-timeline` `ClipKeyframe` fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZoomKeyframePoint {
    pub time_ms: u64,
    /// Target transform property name (`"scale"`, `"x_offset"`, or `"y_offset"`).
    pub property: String,
    pub value: f32,
    /// Easing name matching `KeyframeEasing` kebab-case values (`"ease-in-out"`, `"ease-out"`,
    /// `"ease-in"`, `"linear"`, `"hold"`).
    pub easing: String,
}

#[derive(Debug, Clone)]
struct SpokenWord<'a> {
    raw: &'a str,
    normalized: String,
    start_ms: u64,
    end_ms: u64,
    ends_sentence: bool,
    confidence: Option<f32>,
}

#[derive(Debug, Clone)]
struct PhraseSpan<'a> {
    start_idx: usize,
    end_idx: usize,
    norm_words: Vec<&'a str>,
    ends_sentence: bool,
}

fn sec_to_ms(sec: f64) -> u64 {
    (sec.max(0.0) * 1000.0).round() as u64
}

fn is_valid_spoken_word(word: &TranscriptWord) -> bool {
    !word.word.trim().is_empty()
        && word.start_sec.is_finite()
        && word.end_sec.is_finite()
        && word.start_sec >= 0.0
        && word.end_sec >= 0.0
}

fn normalize_word(raw: &str) -> String {
    raw.trim()
        .trim_matches(|ch: char| !ch.is_alphanumeric())
        .to_ascii_lowercase()
}

fn has_sentence_ending_punct(raw: &str) -> bool {
    raw.trim_end()
        .trim_end_matches(['"', '\'', ')', ']', '}'])
        .ends_with(['.', '!', '?'])
}

fn parse_filler_phrases(fillers: &[String]) -> Vec<Vec<String>> {
    let mut phrases: Vec<Vec<String>> = fillers
        .iter()
        .map(|entry| {
            entry
                .split_whitespace()
                .map(normalize_word)
                .filter(|token| !token.is_empty())
                .collect::<Vec<String>>()
        })
        .filter(|tokens| !tokens.is_empty())
        .collect();
    // Match multi-word filler phrases before single-word prefixes.
    phrases.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    phrases.dedup();
    phrases
}

fn collect_spoken_words(words: &[TranscriptWord]) -> Vec<SpokenWord<'_>> {
    words
        .iter()
        .filter(|word| is_valid_spoken_word(word))
        .map(|word| {
            let start_ms = sec_to_ms(word.start_sec);
            let clamped_end_sec = word.end_sec.max(word.start_sec);
            let end_ms = sec_to_ms(clamped_end_sec).max(start_ms);
            SpokenWord {
                raw: word.word.trim(),
                normalized: normalize_word(&word.word),
                start_ms,
                end_ms,
                ends_sentence: has_sentence_ending_punct(&word.word),
                confidence: word.confidence,
            }
        })
        .collect()
}

fn compute_filler_bounds(
    spoken: &[SpokenWord<'_>],
    active_filler: &[bool],
    start_idx: usize,
    end_idx: usize,
    cfg: &RoughCutConfig,
) -> (u64, u64) {
    let filler_start_ms = spoken[start_idx].start_ms;
    let filler_end_ms = spoken[end_idx].end_ms;

    let prev_kept_end_ms = (0..start_idx)
        .rev()
        .find(|&prev_i| !active_filler[prev_i])
        .map(|prev_i| spoken[prev_i].end_ms);
    let next_kept_start_ms = ((end_idx + 1)..spoken.len())
        .find(|&next_i| !active_filler[next_i])
        .map(|next_i| spoken[next_i].start_ms);

    let safe_start = prev_kept_end_ms.map_or(filler_start_ms, |prev_end| {
        filler_start_ms.max(prev_end.saturating_add(cfg.word_pad_tail_ms))
    });
    let safe_end = next_kept_start_ms.map_or(filler_end_ms, |next_start| {
        filler_end_ms.min(next_start.saturating_sub(cfg.word_pad_head_ms))
    });

    (safe_start, safe_end)
}

fn detect_filler_candidates(
    spoken: &[SpokenWord<'_>],
    cfg: &RoughCutConfig,
) -> (Vec<RoughCutCandidate>, Vec<bool>) {
    let phrases = parse_filler_phrases(&cfg.filler_words);
    if phrases.is_empty() || spoken.is_empty() {
        return (Vec::new(), vec![false; spoken.len()]);
    }

    let mut matched_spans: Vec<(usize, usize)> = Vec::new();
    let mut active_filler = vec![false; spoken.len()];
    let mut idx = 0usize;

    while idx < spoken.len() {
        let mut matched_len = 0usize;
        for phrase in &phrases {
            if idx + phrase.len() > spoken.len() {
                continue;
            }
            let tokens_match = phrase
                .iter()
                .enumerate()
                .all(|(offset, token)| spoken[idx + offset].normalized == *token);
            if !tokens_match {
                continue;
            }
            let internal_gaps_ok = (0..phrase.len().saturating_sub(1)).all(|offset| {
                spoken[idx + offset + 1]
                    .start_ms
                    .saturating_sub(spoken[idx + offset].end_ms)
                    <= cfg.max_silence_ms
            });
            // "You know" and "I mean" are also ordinary speech ("you know it yourself"), so a
            // phrase of two or more words counts as filler only when it is set apart.
            let last = idx + phrase.len() - 1;
            let set_apart = phrase.len() == 1
                || (spoken[last].raw.trim_end().ends_with(',')
                    && last + 1 < spoken.len()
                    && (idx == 0
                        || spoken[idx - 1]
                            .raw
                            .trim_end()
                            .ends_with([',', '.', '!', '?'])));
            if internal_gaps_ok && set_apart {
                matched_len = phrase.len();
                break;
            }
        }

        if matched_len > 0 {
            let end_idx = idx + matched_len - 1;
            matched_spans.push((idx, end_idx));
            for slot in &mut active_filler[idx..=end_idx] {
                *slot = true;
            }
            idx += matched_len;
        } else {
            idx += 1;
        }
    }

    let mut span_active = vec![true; matched_spans.len()];
    loop {
        let mut demoted = false;
        for (span_idx, &(start_idx, end_idx)) in matched_spans.iter().enumerate() {
            if !span_active[span_idx] {
                continue;
            }
            let (safe_start, safe_end) =
                compute_filler_bounds(spoken, &active_filler, start_idx, end_idx, cfg);
            if safe_end <= safe_start || (safe_end - safe_start) < cfg.min_cut_duration_ms {
                span_active[span_idx] = false;
                for slot in &mut active_filler[start_idx..=end_idx] {
                    *slot = false;
                }
                demoted = true;
            }
        }
        if !demoted {
            break;
        }
    }

    let mut candidates = Vec::new();
    for (span_idx, &(start_idx, end_idx)) in matched_spans.iter().enumerate() {
        if !span_active[span_idx] {
            continue;
        }
        let (safe_start, safe_end) =
            compute_filler_bounds(spoken, &active_filler, start_idx, end_idx, cfg);
        let excerpt = spoken[start_idx..=end_idx]
            .iter()
            .map(|word| word.raw)
            .collect::<Vec<&str>>()
            .join(" ");
        let base_conf = if start_idx == end_idx { 0.90 } else { 0.86 };
        let asr_conf = average_confidence(&spoken[start_idx..=end_idx]);
        let confidence = asr_conf
            .map_or(base_conf, |avg| (0.65 * base_conf + 0.35 * avg).clamp(0.65, 0.98));

        candidates.push(RoughCutCandidate {
            id: String::new(),
            start_ms: safe_start,
            end_ms: safe_end,
            reason: RoughCutReason::FillerWord,
            label: format!("Filler word: \"{excerpt}\""),
            excerpt,
            confidence,
        });
    }

    (candidates, active_filler)
}

fn average_confidence(words: &[SpokenWord<'_>]) -> Option<f32> {
    let mut sum = 0.0_f32;
    let mut count = 0usize;
    for word in words {
        if let Some(conf) = word.confidence
            && conf.is_finite()
        {
            sum += conf.clamp(0.0, 1.0);
            count += 1;
        }
    }
    if count == 0 {
        None
    } else {
        Some(sum / (count as f32))
    }
}

fn detect_silence_candidates(
    spoken: &[SpokenWord<'_>],
    emitted_filler: &[bool],
    cfg: &RoughCutConfig,
) -> Vec<RoughCutCandidate> {
    let mut candidates = Vec::new();
    for idx in 0..spoken.len().saturating_sub(1) {
        let prev = &spoken[idx];
        let next = &spoken[idx + 1];
        let gap_ms = next.start_ms.saturating_sub(prev.end_ms);
        if gap_ms <= cfg.max_silence_ms {
            continue;
        }

        // Preserve consonant padding on kept words; when an adjacent word is already cut as a
        // filler, align the edge flush so overlap merging removes any dead sliver between them.
        let cut_start = if emitted_filler[idx] {
            prev.end_ms
        } else {
            prev.end_ms.saturating_add(cfg.word_pad_tail_ms)
        };
        let cut_end = if emitted_filler[idx + 1] {
            next.start_ms
        } else {
            next.start_ms.saturating_sub(cfg.word_pad_head_ms)
        };

        if cut_end > cut_start && (cut_end - cut_start) >= cfg.min_cut_duration_ms {
            let ratio = (gap_ms as f32) / (cfg.max_silence_ms.max(1) as f32);
            let confidence = (0.78 + 0.10 * (ratio - 1.0)).clamp(0.78, 0.98);
            candidates.push(RoughCutCandidate {
                id: String::new(),
                start_ms: cut_start,
                end_ms: cut_end,
                reason: RoughCutReason::LongSilence,
                label: format!("Long silence ({gap_ms}ms)"),
                excerpt: format!("{} [{gap_ms}ms silence] {}", prev.raw, next.raw),
                confidence,
            });
        }
    }
    candidates
}

fn segment_phrases<'a>(spoken: &'a [SpokenWord<'a>], cfg: &RoughCutConfig) -> Vec<PhraseSpan<'a>> {
    if spoken.is_empty() {
        return Vec::new();
    }
    let pause_split_ms = cfg.max_silence_ms.clamp(150, 450);
    let mut phrases = Vec::new();
    let mut phrase_start = 0usize;

    for idx in 0..spoken.len() {
        let is_last = idx + 1 == spoken.len();
        let pause_break = !is_last
            && spoken[idx + 1].start_ms.saturating_sub(spoken[idx].end_ms) >= pause_split_ms;
        if is_last || spoken[idx].ends_sentence || pause_break {
            let norm_words = spoken[phrase_start..=idx]
                .iter()
                .map(|word| word.normalized.as_str())
                .filter(|norm| !norm.is_empty())
                .collect::<Vec<&str>>();
            phrases.push(PhraseSpan {
                start_idx: phrase_start,
                end_idx: idx,
                norm_words,
                ends_sentence: spoken[idx].ends_sentence,
            });
            phrase_start = idx + 1;
        }
    }

    phrases
}

fn unigram_containment(needle: &[&str], haystack: &[&str]) -> f32 {
    if needle.is_empty() {
        return 0.0;
    }
    let mut counts: HashMap<&str, usize> = HashMap::with_capacity(haystack.len());
    for &word in haystack {
        *counts.entry(word).or_insert(0) += 1;
    }
    let mut matched = 0usize;
    for &word in needle {
        if let Some(remaining) = counts.get_mut(word)
            && *remaining > 0
        {
            *remaining -= 1;
            matched += 1;
        }
    }
    (matched as f32) / (needle.len() as f32)
}

fn bigram_containment(needle: &[&str], haystack: &[&str]) -> f32 {
    if needle.len() < 2 || haystack.len() < 2 {
        return 0.0;
    }
    let mut counts: HashMap<(&str, &str), usize> = HashMap::with_capacity(haystack.len() - 1);
    for pair in haystack.windows(2) {
        *counts.entry((pair[0], pair[1])).or_insert(0) += 1;
    }
    let total = needle.len() - 1;
    let mut matched = 0usize;
    for pair in needle.windows(2) {
        if let Some(remaining) = counts.get_mut(&(pair[0], pair[1]))
            && *remaining > 0
        {
            *remaining -= 1;
            matched += 1;
        }
    }
    (matched as f32) / (total as f32)
}

fn detect_repeated_take_candidates(
    spoken: &[SpokenWord<'_>],
    cfg: &RoughCutConfig,
) -> Vec<RoughCutCandidate> {
    if !cfg.detect_repeated_takes || spoken.len() < 4 {
        return Vec::new();
    }

    let phrases = segment_phrases(spoken, cfg);
    let mut candidates = Vec::new();

    for pair in phrases.windows(2) {
        let prev_take = &pair[0];
        let next_take = &pair[1];
        let prev_len = prev_take.norm_words.len();
        let next_len = next_take.norm_words.len();
        if prev_len < 2 || next_len < 2 {
            continue;
        }

        let common_prefix = prev_take
            .norm_words
            .iter()
            .zip(next_take.norm_words.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let prefix_ratio = (common_prefix as f32) / (prev_len as f32);
        let unigram = unigram_containment(&prev_take.norm_words, &next_take.norm_words);
        let bigram = bigram_containment(&prev_take.norm_words, &next_take.norm_words);

        let next_completes = next_take.ends_sentence && !prev_take.ends_sentence;
        let prefix_match = common_prefix >= 2 && (next_len >= prev_len || next_completes);
        let overlap_match = unigram >= 0.70
            && (next_len > prev_len
                || next_completes
                || (next_len >= prev_len && (!prev_take.ends_sentence || bigram >= 0.50)));

        if !prefix_match && !overlap_match {
            continue;
        }

        let prev_start_ms = spoken[prev_take.start_idx].start_ms;
        let next_start_ms = spoken[next_take.start_idx].start_ms;
        let prev_kept_end_ms = if prev_take.start_idx > 0 {
            Some(spoken[prev_take.start_idx - 1].end_ms)
        } else {
            None
        };

        let cut_start = prev_kept_end_ms.map_or(prev_start_ms, |prev_end| {
            prev_start_ms.max(prev_end.saturating_add(cfg.word_pad_tail_ms))
        });
        let cut_end = next_start_ms.saturating_sub(cfg.word_pad_head_ms);

        if cut_end > cut_start && (cut_end - cut_start) >= cfg.min_cut_duration_ms {
            let excerpt = spoken[prev_take.start_idx..=prev_take.end_idx]
                .iter()
                .map(|word| word.raw)
                .collect::<Vec<&str>>()
                .join(" ");
            let score = (0.50 * prefix_ratio + 0.35 * unigram + 0.15 * bigram).clamp(0.0, 1.0);
            let confidence = (0.72 + 0.25 * score).clamp(0.72, 0.97);

            candidates.push(RoughCutCandidate {
                id: String::new(),
                start_ms: cut_start,
                end_ms: cut_end,
                reason: RoughCutReason::RepeatedTake,
                label: "Repeated take".to_string(),
                excerpt,
                confidence,
            });
        }
    }

    candidates
}

fn merge_candidates(mut raw: Vec<RoughCutCandidate>) -> Vec<RoughCutCandidate> {
    if raw.is_empty() {
        return raw;
    }

    raw.sort_by_key(|cand| (cand.start_ms, cand.end_ms, Reverse(cand.reason.priority())));

    let mut merged: Vec<RoughCutCandidate> = Vec::with_capacity(raw.len());
    for next in raw {
        if let Some(cur) = merged.last_mut()
            && next.start_ms <= cur.end_ms
        {
            cur.end_ms = cur.end_ms.max(next.end_ms);
            if next.reason.priority() > cur.reason.priority() {
                cur.reason = next.reason;
                cur.label = next.label;
            }
            cur.confidence = cur.confidence.max(next.confidence);
            if cur.excerpt.is_empty() {
                cur.excerpt = next.excerpt;
            } else if !next.excerpt.is_empty() && !cur.excerpt.contains(&next.excerpt) {
                if next.excerpt.contains(&cur.excerpt) {
                    cur.excerpt = next.excerpt;
                } else {
                    cur.excerpt = format!("{} | {}", cur.excerpt, next.excerpt);
                }
            }
            continue;
        }
        merged.push(next);
    }

    for (idx, cand) in merged.iter_mut().enumerate() {
        cand.id = format!("rc-{:03}", idx + 1);
    }

    merged
}

/// Detects rough-cut candidates (long silences, filler words, and repeated takes) from
/// word-level transcript timestamps, applying consonant-safe word-edge padding and merging
/// overlapping or touching intervals deterministically.
pub fn detect_rough_cut_candidates(
    words: &[TranscriptWord],
    cfg: &RoughCutConfig,
) -> Vec<RoughCutCandidate> {
    let spoken = collect_spoken_words(words);
    if spoken.is_empty() {
        return Vec::new();
    }

    let (filler_candidates, emitted_filler) = detect_filler_candidates(&spoken, cfg);
    let silence_candidates = detect_silence_candidates(&spoken, &emitted_filler, cfg);
    let repeated_candidates = detect_repeated_take_candidates(&spoken, cfg);

    let mut all = Vec::with_capacity(
        filler_candidates.len() + silence_candidates.len() + repeated_candidates.len(),
    );
    all.extend(silence_candidates);
    all.extend(filler_candidates);
    all.extend(repeated_candidates);

    merge_candidates(all)
}

/// Builds a consonant-safe manual rough-cut candidate covering `words[start_idx..=end_idx]`.
///
/// Clamps the cut bounds against adjacent kept words using `cfg.word_pad_tail_ms` and
/// `cfg.word_pad_head_ms`. Returns `None` if indices are invalid, timings are non-finite or
/// negative, the selected excerpt is empty, or padding leaves no positive duration.
pub fn build_manual_cut_range(
    words: &[TranscriptWord],
    start_idx: usize,
    end_idx: usize,
    cfg: &RoughCutConfig,
) -> Option<RoughCutCandidate> {
    if start_idx > end_idx || end_idx >= words.len() {
        return None;
    }

    let first = &words[start_idx];
    let last = &words[end_idx];
    if !first.start_sec.is_finite()
        || first.start_sec < 0.0
        || !first.end_sec.is_finite()
        || first.end_sec < 0.0
        || !last.start_sec.is_finite()
        || last.start_sec < 0.0
        || !last.end_sec.is_finite()
        || last.end_sec < 0.0
    {
        return None;
    }

    let raw_start_ms = sec_to_ms(first.start_sec);
    let raw_end_ms = sec_to_ms(last.end_sec.max(last.start_sec));

    let prev_end_ms = words[..start_idx]
        .iter()
        .rev()
        .find(|word| is_valid_spoken_word(word))
        .map(|word| sec_to_ms(word.end_sec.max(word.start_sec)));
    let next_start_ms = words[(end_idx + 1)..]
        .iter()
        .find(|word| is_valid_spoken_word(word))
        .map(|word| sec_to_ms(word.start_sec));

    let cut_start = prev_end_ms.map_or(raw_start_ms, |prev_end| {
        raw_start_ms.max(prev_end.saturating_add(cfg.word_pad_tail_ms))
    });
    let cut_end = next_start_ms.map_or(raw_end_ms, |next_start| {
        raw_end_ms.min(next_start.saturating_sub(cfg.word_pad_head_ms))
    });

    if cut_end <= cut_start {
        return None;
    }

    let excerpt = words[start_idx..=end_idx]
        .iter()
        .map(|word| word.word.trim())
        .filter(|text| !text.is_empty())
        .collect::<Vec<&str>>()
        .join(" ");
    if excerpt.is_empty() {
        return None;
    }
    let word_count = end_idx - start_idx + 1;
    let label = if word_count == 1 {
        "Manual selection (1 word)".to_string()
    } else {
        format!("Manual selection ({word_count} words)")
    };

    Some(RoughCutCandidate {
        id: format!("rc-manual-{start_idx}-{end_idx}"),
        start_ms: cut_start,
        end_ms: cut_end,
        reason: RoughCutReason::ManualSelection,
        label,
        excerpt,
        confidence: 1.0,
    })
}

fn normalize_zero(val: f32) -> f32 {
    if val.abs() < f32::EPSILON {
        0.0
    } else {
        val
    }
}

/// Compiles Smart Zoom keyframe specs for `scale`, `x_offset`, and `y_offset` over
/// `[start_ms, end_ms]`.
///
/// Target coordinates are normalized in `[0.0, 1.0]` around center `(0.5, 0.5)`. Pan offsets
/// use `((0.5 - target) * (scale - 1.0))` clamped to `+/- ((scale - 1.0) / (2.0 * scale))` so
/// the zoomed viewport never exposes black edges outside the source frame. Ease durations whose
/// sum exceeds `end_ms - start_ms` are scaled down proportionally so `t1 <= t2`, and equal
/// adjacent timestamps are deduplicated so each property has strictly increasing `time_ms`.
///
/// Returns an empty `Vec` when `end_ms <= start_ms`, any floating-point input is non-finite,
/// or the clamped scale is at or below `1.001`.
#[allow(clippy::similar_names)]
pub fn build_smart_zoom_keyframe_specs(
    start_ms: u64,
    end_ms: u64,
    target_x_norm: f32,
    target_y_norm: f32,
    scale: f32,
    ease_in_ms: u64,
    ease_out_ms: u64,
) -> Vec<ZoomKeyframePoint> {
    if end_ms <= start_ms
        || !target_x_norm.is_finite()
        || !target_y_norm.is_finite()
        || !scale.is_finite()
    {
        return Vec::new();
    }

    let clamped_scale = scale.clamp(1.0, 4.0);
    if clamped_scale <= 1.001 {
        return Vec::new();
    }

    let clamped_x = target_x_norm.clamp(0.0, 1.0);
    let clamped_y = target_y_norm.clamp(0.0, 1.0);

    let duration = end_ms - start_ms;
    let total_ease = u128::from(ease_in_ms) + u128::from(ease_out_ms);
    let (clamped_ease_in, clamped_ease_out) = if total_ease > u128::from(duration) {
        let dur_u128 = u128::from(duration);
        let scaled_in = ((u128::from(ease_in_ms) * dur_u128) / total_ease) as u64;
        let scaled_out = duration.saturating_sub(scaled_in);
        (scaled_in, scaled_out)
    } else {
        (ease_in_ms, ease_out_ms)
    };

    let max_offset = ((clamped_scale - 1.0) / (2.0 * clamped_scale)).max(0.0);
    let x_offset =
        normalize_zero(((0.5 - clamped_x) * (clamped_scale - 1.0)).clamp(-max_offset, max_offset));
    let y_offset =
        normalize_zero(((0.5 - clamped_y) * (clamped_scale - 1.0)).clamp(-max_offset, max_offset));

    let t0 = start_ms;
    let t1 = start_ms.saturating_add(clamped_ease_in);
    let t2 = end_ms.saturating_sub(clamped_ease_out);
    let t3 = end_ms;

    let mut keyframes: Vec<(u64, f32, f32, f32, &'static str)> = Vec::with_capacity(4);
    if t1 > t0 {
        keyframes.push((t0, 1.0_f32, 0.0_f32, 0.0_f32, "ease-in-out"));
        let t1_easing = if t2 > t1 { "hold" } else { "ease-in-out" };
        keyframes.push((t1, clamped_scale, x_offset, y_offset, t1_easing));
    } else {
        let t0_easing = if t2 > t0 { "hold" } else { "ease-in-out" };
        keyframes.push((t0, clamped_scale, x_offset, y_offset, t0_easing));
    }

    if t2 > t1 && t2 < t3 {
        keyframes.push((t2, clamped_scale, x_offset, y_offset, "ease-in-out"));
    }

    let last_time_ms = keyframes.last().map_or(t0, |frame| frame.0);
    if t3 > last_time_ms {
        keyframes.push((t3, 1.0_f32, 0.0_f32, 0.0_f32, "linear"));
    }

    let mut points = Vec::with_capacity(keyframes.len() * 3);
    for (time_ms, scale_val, x_val, y_val, easing) in keyframes {
        points.push(ZoomKeyframePoint {
            time_ms,
            property: "scale".to_string(),
            value: scale_val,
            easing: easing.to_string(),
        });
        points.push(ZoomKeyframePoint {
            time_ms,
            property: "x_offset".to_string(),
            value: x_val,
            easing: easing.to_string(),
        });
        points.push(ZoomKeyframePoint {
            time_ms,
            property: "y_offset".to_string(),
            value: y_val,
            easing: easing.to_string(),
        });
    }

    points.sort_by(|a, b| {
        a.time_ms
            .cmp(&b.time_ms)
            .then_with(|| a.property.cmp(&b.property))
    });
    points
}

#[cfg(test)]
mod tests {
    use super::{
        RoughCutConfig, RoughCutReason, TranscriptWord, ZoomKeyframePoint, build_manual_cut_range,
        build_smart_zoom_keyframe_specs, detect_rough_cut_candidates,
    };

    fn word(text: &str, start_sec: f64, end_sec: f64) -> TranscriptWord {
        TranscriptWord {
            word: text.to_string(),
            start_sec,
            end_sec,
            flagged_mishear: None,
            confidence: Some(0.95),
        }
    }

    #[test]
    fn word_edge_padding_preserves_35ms_head_and_50ms_tail() {
        let cfg = RoughCutConfig::default();
        assert_eq!(cfg.word_pad_head_ms, 35);
        assert_eq!(cfg.word_pad_tail_ms, 50);

        let words = vec![
            word("start", 0.0, 0.400),
            word("um", 0.410, 0.690),
            word("finish", 0.700, 1.100),
        ];

        let cuts = detect_rough_cut_candidates(&words, &cfg);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].reason, RoughCutReason::FillerWord);
        // Previous word ends at 400ms (+50ms tail = 450ms); next starts at 700ms (-35ms head = 665ms).
        assert_eq!(cuts[0].start_ms, 450);
        assert_eq!(cuts[0].end_ms, 665);
    }

    #[test]
    fn long_silence_threshold_and_padded_bounds() {
        let cfg = RoughCutConfig::default();

        // Exactly 650ms gap: not strictly greater than max_silence_ms, so ignored.
        let short_gap = vec![word("alpha", 0.0, 0.500), word("beta", 1.150, 1.500)];
        assert_eq!(detect_rough_cut_candidates(&short_gap, &cfg).len(), 0);

        // 900ms gap (> 650ms): emitted with +50ms tail and -35ms head padding.
        let long_gap = vec![word("alpha", 0.0, 0.500), word("beta", 1.400, 1.800)];
        let cuts = detect_rough_cut_candidates(&long_gap, &cfg);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].id, "rc-001");
        assert_eq!(cuts[0].reason, RoughCutReason::LongSilence);
        assert_eq!(cuts[0].start_ms, 550);
        assert_eq!(cuts[0].end_ms, 1365);
    }

    #[test]
    fn detects_single_and_multi_word_fillers() {
        let cfg = RoughCutConfig::default();
        let words = vec![
            word("We", 0.000, 0.250),
            word("um,", 0.350, 0.600),
            word("shipped", 0.700, 1.050),
            word("uh", 1.150, 1.380),
            word("fast,", 1.480, 1.800),
            word("you", 1.900, 2.050),
            word("know,", 2.070, 2.300),
            word("today.", 2.400, 2.800),
        ];

        let cuts = detect_rough_cut_candidates(&words, &cfg);
        assert_eq!(cuts.len(), 3);

        assert_eq!(cuts[0].reason, RoughCutReason::FillerWord);
        assert_eq!(cuts[0].start_ms, 350);
        assert_eq!(cuts[0].end_ms, 600);
        assert_eq!(cuts[0].excerpt, "um,");

        assert_eq!(cuts[1].reason, RoughCutReason::FillerWord);
        assert_eq!(cuts[1].start_ms, 1150);
        assert_eq!(cuts[1].end_ms, 1380);
        assert_eq!(cuts[1].excerpt, "uh");

        assert_eq!(cuts[2].reason, RoughCutReason::FillerWord);
        assert_eq!(cuts[2].start_ms, 1900);
        assert_eq!(cuts[2].end_ms, 2300);
        assert_eq!(cuts[2].excerpt, "you know,");
    }

    #[test]
    fn ordinary_clauses_are_not_fillers() {
        let words: Vec<_> = "Do you know? As you know, this is what I mean."
            .split_whitespace()
            .enumerate()
            .map(|(i, s)| word(s, i as f64 * 0.3, i as f64 * 0.3 + 0.2))
            .collect();
        assert_eq!(
            detect_rough_cut_candidates(&words, &RoughCutConfig::default()),
            vec![]
        );
    }

    #[test]
    fn keeps_you_know_when_it_belongs_to_the_sentence() {
        let cfg = RoughCutConfig::default();
        // From a real recording: cutting this left "GitHub is fantastic, it yourself."
        let mut words = vec![
            word("fantastic,", 0.940, 1.340),
            word("you", 1.420, 1.500),
            word("know", 1.500, 1.620),
            word("it", 1.660, 1.780),
            word("yourself.", 1.820, 2.300),
        ];
        assert_eq!(detect_rough_cut_candidates(&words, &cfg), Vec::new());

        // The same words followed by a comma are filler.
        words[2] = word("know,", 1.500, 1.620);
        assert_eq!(detect_rough_cut_candidates(&words, &cfg).len(), 1);
    }

    #[test]
    fn detects_adjacent_repeated_and_flubbed_takes() {
        let cfg = RoughCutConfig::default();
        let words = vec![
            word("Intro.", 0.000, 0.400),
            // Flubbed take 1
            word("Today", 0.600, 0.850),
            word("we", 0.880, 1.000),
            word("are", 1.020, 1.180),
            // Pause (>= 450ms splits phrase) before clean take 2
            word("Today", 1.700, 1.950),
            word("we", 1.980, 2.100),
            word("are", 2.120, 2.280),
            word("shipping", 2.300, 2.650),
            word("it.", 2.680, 2.900),
        ];

        let cuts = detect_rough_cut_candidates(&words, &cfg);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].id, "rc-001");
        assert_eq!(cuts[0].reason, RoughCutReason::RepeatedTake);
        // Take 1 starts at 600ms (past Intro 400ms + 50ms tail); ends 35ms before Take 2 (1700ms).
        assert_eq!(cuts[0].start_ms, 600);
        assert_eq!(cuts[0].end_ms, 1665);
        assert!(cuts[0].excerpt.contains("Today we are"));
    }

    #[test]
    fn merges_overlapping_filler_silence_and_repeated_take_by_priority() {
        let cfg = RoughCutConfig::default();

        // Case 1: Filler directly next to a long silence merges into one FillerWord cut.
        let filler_and_silence = vec![
            word("Hello", 0.000, 0.400),
            word("um", 0.500, 0.750),
            word("world", 1.850, 2.200),
        ];
        let merged_fs = detect_rough_cut_candidates(&filler_and_silence, &cfg);
        assert_eq!(merged_fs.len(), 1);
        assert_eq!(merged_fs[0].id, "rc-001");
        assert_eq!(merged_fs[0].reason, RoughCutReason::FillerWord);
        assert_eq!(merged_fs[0].start_ms, 500);
        assert_eq!(merged_fs[0].end_ms, 1815);

        // Case 2: Repeated take containing a filler and trailing long silence merges with
        // RepeatedTake winning priority over FillerWord and LongSilence.
        let take_with_filler = vec![
            word("Now", 0.000, 0.250),
            word("open", 0.280, 0.520),
            word("um", 0.600, 0.850),
            word("Now", 1.900, 2.150),
            word("open", 2.180, 2.420),
            word("the", 2.450, 2.600),
            word("app.", 2.620, 2.950),
        ];
        let merged_rt = detect_rough_cut_candidates(&take_with_filler, &cfg);
        assert_eq!(merged_rt.len(), 1);
        assert_eq!(merged_rt[0].id, "rc-001");
        assert_eq!(merged_rt[0].reason, RoughCutReason::RepeatedTake);
        assert_eq!(merged_rt[0].start_ms, 0);
        assert_eq!(merged_rt[0].end_ms, 1865);
    }

    #[test]
    fn manual_cut_range_validates_bounds_and_neighbor_padding() {
        let cfg = RoughCutConfig::default();
        let words = vec![
            word("Keep", 0.000, 0.400),
            word("drop", 0.420, 0.700),
            word("this", 0.720, 0.990),
            word("next", 1.000, 1.400),
        ];

        // Out-of-bounds and reversed indices return None.
        assert!(build_manual_cut_range(&words, 2, 1, &cfg).is_none());
        assert!(build_manual_cut_range(&words, 0, 4, &cfg).is_none());
        assert!(build_manual_cut_range(&[], 0, 0, &cfg).is_none());

        // Valid middle selection gets clamped against neighbors (+50ms tail, -35ms head).
        let cut = build_manual_cut_range(&words, 1, 2, &cfg).expect("valid manual range");
        assert_eq!(cut.reason, RoughCutReason::ManualSelection);
        assert_eq!(cut.start_ms, 450);
        assert_eq!(cut.end_ms, 965);
        assert_eq!(cut.excerpt, "drop this");
        assert!((cut.confidence - 1.0).abs() < f32::EPSILON);

        // Tight single word completely inside neighbor padding collapses to None.
        let tight = vec![
            word("Keep", 0.000, 0.500),
            word("tiny", 0.505, 0.540),
            word("next", 0.545, 0.900),
        ];
        assert!(build_manual_cut_range(&tight, 1, 1, &cfg).is_none());
    }

    #[test]
    fn smart_zoom_keyframe_specs_clamp_and_emit_expected_points() {
        // Zero, inverted, non-finite, and <= 1.001 scale return empty.
        assert_eq!(
            build_smart_zoom_keyframe_specs(1000, 1000, 0.5, 0.5, 1.5, 200, 200).len(),
            0
        );
        assert_eq!(
            build_smart_zoom_keyframe_specs(2000, 1000, 0.5, 0.5, 1.5, 200, 200).len(),
            0
        );
        assert_eq!(
            build_smart_zoom_keyframe_specs(1000, 2000, f32::NAN, 0.5, 1.5, 200, 200).len(),
            0
        );
        assert_eq!(
            build_smart_zoom_keyframe_specs(1000, 2000, 0.5, 0.5, 1.001, 200, 200).len(),
            0
        );

        // Standard 4-point zoom with out-of-range coords and scale > 4.0 clamped safely.
        let pts = build_smart_zoom_keyframe_specs(1000, 3000, -0.5, 1.8, 6.0, 300, 400);
        assert_eq!(pts.len(), 12);

        // Sorted deterministically by (time_ms, property).
        for pair in pts.windows(2) {
            assert!(
                (pair[0].time_ms, pair[0].property.as_str())
                    <= (pair[1].time_ms, pair[1].property.as_str())
            );
        }

        // Clamped scale = 4.0, max_offset = (4.0 - 1.0) / 8.0 = 0.375.
        // Clamped x = 0.0 -> +0.375; clamped y = 1.0 -> -0.375.
        let scale_pts: Vec<&ZoomKeyframePoint> =
            pts.iter().filter(|p| p.property == "scale").collect();
        assert_eq!(scale_pts.len(), 4);
        assert_eq!(scale_pts[0].time_ms, 1000);
        assert!((scale_pts[0].value - 1.0).abs() < 1e-6);
        assert_eq!(scale_pts[0].easing, "ease-in-out");
        assert_eq!(scale_pts[1].time_ms, 1300);
        assert!((scale_pts[1].value - 4.0).abs() < 1e-6);
        assert_eq!(scale_pts[1].easing, "hold");
        assert_eq!(scale_pts[2].time_ms, 2600);
        assert!((scale_pts[2].value - 4.0).abs() < 1e-6);
        assert_eq!(scale_pts[2].easing, "ease-in-out");
        assert_eq!(scale_pts[3].time_ms, 3000);
        assert!((scale_pts[3].value - 1.0).abs() < 1e-6);
        assert_eq!(scale_pts[3].easing, "linear");

        let x_peak = pts
            .iter()
            .find(|p| p.property == "x_offset" && p.time_ms == 1300)
            .expect("x_offset peak");
        let y_peak = pts
            .iter()
            .find(|p| p.property == "y_offset" && p.time_ms == 1300)
            .expect("y_offset peak");
        assert!((x_peak.value - 0.375).abs() < 1e-6);
        assert!((y_peak.value + 0.375).abs() < 1e-6);

        // When ease_in_ms + ease_out_ms > duration, eases scale proportionally and t2 == t1
        // deduplicates to 3 timestamps per property (9 points total).
        let compact = build_smart_zoom_keyframe_specs(1000, 1600, 0.5, 0.5, 2.0, 800, 400);
        assert_eq!(compact.len(), 9);
        let compact_scale: Vec<&ZoomKeyframePoint> =
            compact.iter().filter(|p| p.property == "scale").collect();
        assert_eq!(compact_scale.len(), 3);
        assert_eq!(compact_scale[0].time_ms, 1000);
        assert_eq!(compact_scale[1].time_ms, 1400);
        assert_eq!(compact_scale[1].easing, "ease-in-out");
        assert!((compact_scale[1].value - 2.0).abs() < 1e-6);
        assert_eq!(compact_scale[2].time_ms, 1600);
        assert!((compact_scale[2].value - 1.0).abs() < 1e-6);
    }

    #[test]
    fn filters_whitespace_and_non_finite_timings_safely() {
        let cfg = RoughCutConfig::default();
        let words = vec![
            word("   ", 0.0, 0.2),
            word("bad_nan", f64::NAN, 0.5),
            word("bad_neg", -0.5, 0.5),
            word("good", 0.5, 0.9),
            word("next", 1.9, 2.2),
        ];
        let cuts = detect_rough_cut_candidates(&words, &cfg);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].reason, RoughCutReason::LongSilence);
        assert_eq!(cuts[0].start_ms, 950);
        assert_eq!(cuts[0].end_ms, 1865);
    }

    #[test]
    fn unemitted_short_filler_retains_padding_next_to_emitted_filler() {
        let cfg = RoughCutConfig::default();

        // Short "um" (50ms < 80ms) before emitted "uh" must retain 50ms tail padding.
        let short_before = vec![
            word("Start", 0.000, 0.300),
            word("um", 0.400, 0.450),
            word("uh", 0.460, 0.800),
            word("finish", 0.900, 1.200),
        ];
        let cuts_before = detect_rough_cut_candidates(&short_before, &cfg);
        assert_eq!(cuts_before.len(), 1);
        assert_eq!(cuts_before[0].reason, RoughCutReason::FillerWord);
        assert_eq!(cuts_before[0].excerpt, "uh");
        assert!(cuts_before[0].start_ms >= 500);
        assert_eq!(cuts_before[0].start_ms, 500);
        assert_eq!(cuts_before[0].end_ms, 800);

        // Short "um" (50ms < 80ms) after emitted "uh" must retain 35ms head padding
        // via the fixed-point demotion pass.
        let short_after = vec![
            word("Start", 0.000, 0.300),
            word("uh", 0.400, 0.750),
            word("um", 0.760, 0.810),
            word("finish", 0.900, 1.200),
        ];
        let cuts_after = detect_rough_cut_candidates(&short_after, &cfg);
        assert_eq!(cuts_after.len(), 1);
        assert_eq!(cuts_after[0].reason, RoughCutReason::FillerWord);
        assert_eq!(cuts_after[0].excerpt, "uh");
        assert_eq!(cuts_after[0].start_ms, 400);
        assert!(cuts_after[0].end_ms <= 725);
        assert_eq!(cuts_after[0].end_ms, 725);
    }

    #[test]
    fn smart_zoom_zero_eases_emit_strictly_increasing_unique_timestamps() {
        let cases = [
            // ease_in_ms = 0, ease_out_ms > 0
            (0_u64, 400_u64, vec![1000_u64, 2600, 3000]),
            // ease_in_ms > 0, ease_out_ms = 0
            (300_u64, 0_u64, vec![1000_u64, 1300, 3000]),
            // Both ease_in_ms = 0 and ease_out_ms = 0
            (0_u64, 0_u64, vec![1000_u64, 3000]),
            // ease_in_ms = 0, ease_out_ms >= duration
            (0_u64, 2500_u64, vec![1000_u64, 3000]),
            // ease_in_ms >= duration, ease_out_ms = 0
            (2500_u64, 0_u64, vec![1000_u64, 3000]),
        ];

        for (ease_in, ease_out, expected_times) in cases {
            let pts =
                build_smart_zoom_keyframe_specs(1000, 3000, 0.25, 0.75, 2.0, ease_in, ease_out);
            assert_eq!(pts.len(), expected_times.len() * 3);

            for pair in pts.windows(2) {
                assert!(
                    (pair[0].time_ms, pair[0].property.as_str())
                        < (pair[1].time_ms, pair[1].property.as_str())
                );
            }

            for prop in ["scale", "x_offset", "y_offset"] {
                let times: Vec<u64> = pts
                    .iter()
                    .filter(|pt| pt.property == prop)
                    .map(|pt| pt.time_ms)
                    .collect();
                assert_eq!(times, expected_times);
                for pair in times.windows(2) {
                    assert!(pair[0] < pair[1]);
                }
            }
        }

        let instant = build_smart_zoom_keyframe_specs(1000, 3000, 0.5, 0.5, 2.0, 0, 0);
        let scale_pts: Vec<&ZoomKeyframePoint> =
            instant.iter().filter(|pt| pt.property == "scale").collect();
        assert_eq!(scale_pts.len(), 2);
        assert_eq!(scale_pts[0].time_ms, 1000);
        assert!((scale_pts[0].value - 2.0).abs() < 1e-6);
        assert_eq!(scale_pts[0].easing, "hold");
        assert_eq!(scale_pts[1].time_ms, 3000);
        assert!((scale_pts[1].value - 1.0).abs() < 1e-6);
        assert_eq!(scale_pts[1].easing, "linear");
    }

    #[test]
    fn manual_cut_validation_and_zero_silence_repeated_take_floor() {
        let cfg = RoughCutConfig::default();

        let bad_first_end = vec![word("alpha", 0.0, f64::NAN), word("beta", 0.4, 0.8)];
        assert!(build_manual_cut_range(&bad_first_end, 0, 1, &cfg).is_none());

        let whitespace_only = vec![
            word("Keep", 0.0, 0.3),
            word("   ", 0.4, 0.7),
            word("next", 0.8, 1.1),
        ];
        assert!(build_manual_cut_range(&whitespace_only, 1, 1, &cfg).is_none());

        let zero_silence_cfg = RoughCutConfig {
            max_silence_ms: 0,
            ..RoughCutConfig::default()
        };
        let words = vec![
            word("Today", 0.000, 0.200),
            word("we", 0.230, 0.350),
            word("ship", 0.380, 0.550),
            word("Today", 0.750, 0.950),
            word("we", 0.980, 1.100),
            word("ship", 1.130, 1.300),
            word("fast.", 1.330, 1.600),
        ];
        let cuts = detect_rough_cut_candidates(&words, &zero_silence_cfg);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].reason, RoughCutReason::RepeatedTake);
    }
}
