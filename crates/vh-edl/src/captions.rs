//! Clean ASS subtitle generation and RAII temporary file confinement for `timeline.captions`.

use crate::EdlError;
use std::fmt::Write as _;
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use vh_media::reject_url_or_symlink;
use vh_timeline::CaptionClip;

fn fmt_ass_ms(ms: u64) -> String {
    let whole_centis = ms / 10;
    let centiseconds = whole_centis % 100;
    let whole_secs = whole_centis / 100;
    let seconds = whole_secs % 60;
    let minutes = (whole_secs / 60) % 60;
    let hours = whole_secs / 3600;
    format!("{hours}:{minutes:02}:{seconds:02}.{centiseconds:02}")
}

/// Sanitizes untrusted caption text for ASS dialogue lines: normalizes line breaks into `\N`,
/// strips control characters, and neutralizes ASS override tag braces (`{` / `}`) and backslash
/// escape sequences.
fn sanitize_ass_dialogue_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len() + 16);
    for ch in normalized.chars() {
        match ch {
            '\n' => out.push_str("\\N"),
            '\t' => out.push(' '),
            c if c.is_ascii_control() => {}
            '{' => out.push('('),
            '}' => out.push(')'),
            '\\' => out.push('/'),
            _ => out.push(ch),
        }
    }
    out.trim().to_owned()
}

/// Renders `captions` into a self-contained ASS v4+ subtitle document styled with Onest/sans-serif
/// typography scaled to `(target_w, target_h)` for 1080p, 4K, or 9:16 vertical exports.
/// Returns `None` when no valid non-empty caption cue is present.
pub fn render_timeline_captions_ass(
    captions: &[CaptionClip],
    target_w: u32,
    target_h: u32,
) -> Option<String> {
    let mut cues: Vec<&CaptionClip> = captions
        .iter()
        .filter(|c| c.end_ms > c.start_ms && !c.text.trim().is_empty())
        .collect();
    if cues.is_empty() {
        return None;
    }
    cues.sort_by_key(|c| (c.start_ms, c.end_ms));

    let play_w = target_w.max(320);
    let play_h = target_h.max(180);
    let is_vertical = play_h > play_w;

    let font_size = if is_vertical {
        ((f64::from(play_w) * 0.056).round() as u32).clamp(24, 140)
    } else {
        ((f64::from(play_h) * 0.048).round() as u32).clamp(24, 140)
    };
    let outline = ((f64::from(font_size) * 0.18).round() as u32).clamp(4, 24);
    let margin_x = ((f64::from(play_w) * 0.06).round() as u32).max(24);
    let margin_v = if is_vertical {
        ((f64::from(play_h) * 0.14).round() as u32).max(48)
    } else {
        ((f64::from(play_h) * 0.075).round() as u32).max(36)
    };

    let mut ass = String::with_capacity(512 + cues.len() * 80);
    let _ = writeln!(
        ass,
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {play_w}\nPlayResY: {play_h}\nWrapStyle: 2\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Onest,{font_size},&H00FFFFFF,&H000000FF,&H80000000,&HB010141C,0,0,0,0,100,100,0,0,3,{outline},0,2,{margin_x},{margin_x},{margin_v},1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text"
    );

    let mut emitted = 0usize;
    for cue in cues {
        let text = sanitize_ass_dialogue_text(&cue.text);
        if text.is_empty() {
            continue;
        }
        let _ = writeln!(
            ass,
            "Dialogue: 0,{},{},Default,,0,0,0,,{text}",
            fmt_ass_ms(cue.start_ms),
            fmt_ass_ms(cue.end_ms),
        );
        emitted += 1;
    }

    if emitted == 0 { None } else { Some(ass) }
}

/// RAII temporary `.ass` subtitle file confined inside a private per-render directory under
/// `std::env::temp_dir()`. Automatically removes the file and directory on drop.
pub(crate) struct TempCaptionsFile {
    dir_path: PathBuf,
    file_path: PathBuf,
}

impl TempCaptionsFile {
    pub(crate) fn path(&self) -> &Path {
        &self.file_path
    }
}

impl Drop for TempCaptionsFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file_path);
        let _ = std::fs::remove_dir(&self.dir_path);
    }
}

/// Creates a private RAII temporary `.ass` file inside `std::env::temp_dir()` for `captions`,
/// returning `Ok(None)` if `captions` contains no valid non-empty cues.
pub(crate) fn create_temp_captions_ass(
    captions: &[CaptionClip],
    target_w: u32,
    target_h: u32,
) -> Result<Option<TempCaptionsFile>, EdlError> {
    let Some(content) = render_timeline_captions_ass(captions, target_w, target_h) else {
        return Ok(None);
    };

    let dir_path = std::env::temp_dir().join(format!("vh-edl-cap-{}", ulid::Ulid::new()));
    let mut dir_builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir_builder.mode(0o700);
    }
    dir_builder.create(&dir_path)?;

    let file_path = dir_path.join("captions.ass");
    let guard = TempCaptionsFile {
        dir_path,
        file_path: file_path.clone(),
    };

    let mut open_opts = OpenOptions::new();
    open_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
    }
    let mut file = open_opts.open(&file_path)?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
    drop(file);

    reject_url_or_symlink(&file_path)?;
    Ok(Some(guard))
}
