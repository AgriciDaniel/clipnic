use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use thiserror::Error;
use vh_core::proc::{drain_pipe_bounded, kill_process_group_and_reap};
use vh_core::{ArtifactHash, ConfinedPath};
use vh_media::{MediaError, promote_atomic, reject_url_or_symlink, verify_full_decode, verify_outside_media};

const POLISH_QUICK_TIMEOUT: Duration = Duration::from_secs(30);
const POLISH_ANALYSIS_TIMEOUT: Duration = Duration::from_secs(120);
const POLISH_ENCODE_TIMEOUT: Duration = Duration::from_secs(600);
const POLISH_MAX_STDOUT_BYTES: usize = 2 * 1024 * 1024;
const POLISH_MAX_STDERR_HEAD_BYTES: usize = 1024 * 1024;
const POLISH_MAX_STDERR_TAIL_BYTES: usize = 1024 * 1024;

/// Global mutex enforcing the standing `nim-on-demand-only` rule: never run two Maxine NIMs at once.
static NIM_LOCK: Mutex<()> = Mutex::new(());

/// Daniel's approved 2026-10-15 / 2026-12-10 EQ G finishing filter constants.
pub const TAPE_PITCH_FILTER: &str = "asetrate=46633,aresample=48000,atempo=1.029305";
pub const VOICE_EQ_FILTER: &str = "highpass=f=90,equalizer=f=300:t=q:w=1.2:g=-2,equalizer=f=1500:t=q:w=1.0:g=3.5,equalizer=f=3200:t=q:w=1.0:g=2,equalizer=f=7500:t=q:w=1.5:g=-3.5,highshelf=f=10000:g=-3.5";
pub const COMPRESSOR_FILTER: &str = "acompressor=threshold=-26dB:ratio=3.5:attack=6:release=120:knee=6:makeup=1";
pub const LIMITER_FILTER: &str = "aresample=192000,alimiter=limit=-1dB:level=false,aresample=48000";
pub const STEREO_FULL_GAIN_PAN: &str = "pan=stereo|c0=c0|c1=c0";

#[derive(Debug, Error)]
pub enum PolishError {
    #[error("media error: {0}")]
    Media(#[from] MediaError),

    #[error("core path error: {0}")]
    Core(#[from] vh_core::CoreError),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("ffmpeg polish stage failed ({stage}): {stderr}")]
    StageFailed { stage: String, stderr: String },

    #[error("polish.sh not found at {0}")]
    ScriptMissing(PathBuf),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolishConfig {
    pub target_lufs: f64,
    pub pad_sec: f64,
    pub apply_pitch_eq: bool,
    pub apply_master: bool,
    pub apply_silence_trim: bool,
    pub crf: u8,
    pub preset: String,
}

impl Default for PolishConfig {
    fn default() -> Self {
        Self {
            target_lufs: -14.0,
            pad_sec: 0.3,
            apply_pitch_eq: true,
            apply_master: true,
            apply_silence_trim: true,
            crf: 12,
            preset: "veryfast".to_owned(),
        }
    }
}

/// Removes any leftover `.vh-stage-*` files from interrupted polish or render runs.
pub fn cleanup_stale_staging_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".vh-stage-") && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaStripPaths {
    pub first_png: PathBuf,
    pub last_png: PathBuf,
    pub eyes_strip_png: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolishResult {
    pub clean_mp4: PathBuf,
    pub clean_wav: PathBuf,
    pub sha256: ArtifactHash,
    pub measured_lufs: Option<f64>,
    pub trim_start_sec: f64,
    pub trim_end_sec: Option<f64>,
    pub qa_strips: QaStripPaths,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NonDestructiveCutResult {
    pub kept_mp4: PathBuf,
    pub uncut_backup_mp4: PathBuf,
    pub remainder_mp4: PathBuf,
    pub cut_sec: f64,
}

/// Parameters for Daniel's `polish.sh voice` voice-only route (used on screen recordings).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VoiceOnlyConfig {
    pub offset_sec: f64,
    pub head_cut_sec: Option<f64>,
    pub zoom_out: bool,
    pub music_track: Option<PathBuf>,
}

/// Drains `reader` to EOF while retaining at most `head_cap` leading bytes and `tail_cap`
/// trailing bytes so both initial markers (`silencedetect`) and trailing summaries (`ebur128`,
/// final errors) survive under strict memory bounds.
fn drain_pipe_head_tail<R: Read>(mut reader: R, head_cap: usize, tail_cap: usize) -> Vec<u8> {
    let mut head = Vec::new();
    let mut tail_ring = Vec::new();
    let mut tail_pos = 0usize;
    let mut tail_wrapped = false;
    let mut dropped = false;
    let mut chunk = [0u8; 8192];

    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let mut slice = &chunk[..n];
                if head.len() < head_cap {
                    let take = slice.len().min(head_cap - head.len());
                    head.extend_from_slice(&slice[..take]);
                    slice = &slice[take..];
                }
                if !slice.is_empty() && tail_cap > 0 {
                    if slice.len() >= tail_cap {
                        if !tail_ring.is_empty() || slice.len() > tail_cap {
                            dropped = true;
                        }
                        let tail_start = slice.len() - tail_cap;
                        tail_ring.clear();
                        tail_ring.extend_from_slice(&slice[tail_start..]);
                        tail_pos = 0;
                        tail_wrapped = true;
                    } else if !tail_wrapped && tail_ring.len() + slice.len() <= tail_cap {
                        tail_ring.extend_from_slice(slice);
                    } else {
                        dropped = true;
                        if tail_ring.len() < tail_cap {
                            let fill = tail_cap - tail_ring.len();
                            tail_ring.extend_from_slice(&slice[..fill]);
                            slice = &slice[fill..];
                            tail_pos = 0;
                        }
                        tail_wrapped = true;
                        let first = slice.len().min(tail_cap - tail_pos);
                        tail_ring[tail_pos..tail_pos + first].copy_from_slice(&slice[..first]);
                        let rest = &slice[first..];
                        if rest.is_empty() {
                            tail_pos = (tail_pos + first) % tail_cap;
                        } else {
                            tail_ring[..rest.len()].copy_from_slice(rest);
                            tail_pos = rest.len();
                        }
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }

    if tail_ring.is_empty() {
        return head;
    }

    let mut combined = Vec::with_capacity(head.len() + tail_ring.len() + usize::from(dropped));
    combined.extend_from_slice(&head);
    if dropped {
        combined.push(b'\n');
    }
    if tail_wrapped {
        combined.extend_from_slice(&tail_ring[tail_pos..]);
        combined.extend_from_slice(&tail_ring[..tail_pos]);
    } else {
        combined.extend_from_slice(&tail_ring);
    }
    combined
}

fn run_command_bounded(
    cmd: &mut Command,
    timeout: Duration,
    stage: &str,
) -> Result<Output, PolishError> {
    let effective_timeout = timeout.max(Duration::from_millis(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = std::thread::spawn(move || {
        stdout_pipe.map_or_else(Vec::new, |pipe| {
            drain_pipe_bounded(pipe, POLISH_MAX_STDOUT_BYTES)
        })
    });
    let stderr_handle = std::thread::spawn(move || {
        stderr_pipe.map_or_else(Vec::new, |pipe| {
            drain_pipe_head_tail(
                pipe,
                POLISH_MAX_STDERR_HEAD_BYTES,
                POLISH_MAX_STDERR_TAIL_BYTES,
            )
        })
    });

    let deadline = Instant::now() + effective_timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(exit_status)) => break exit_status,
            Ok(None) => {}
            Err(err) => {
                kill_process_group_and_reap(&mut child);
                drop(stdout_handle);
                drop(stderr_handle);
                return Err(PolishError::Io(err));
            }
        }
        let now = Instant::now();
        if now >= deadline {
            kill_process_group_and_reap(&mut child);
            // Detach reader threads on timeout so grandchildren holding pipe FDs cannot hang us.
            drop(stdout_handle);
            drop(stderr_handle);
            return Err(PolishError::StageFailed {
                stage: stage.to_owned(),
                stderr: format!("timed out after {}ms", effective_timeout.as_millis()),
            });
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(remaining.min(Duration::from_millis(20)));
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Measures integrated loudness (LUFS) on a stereo file via `ffmpeg -af ebur128`.
pub fn measure_stereo_lufs(path: &Path) -> Result<f64, PolishError> {
    reject_url_or_symlink(path)?;
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-nostats", "-protocol_whitelist", "file", "-i"])
        .arg(path)
        .args(["-filter_complex", "ebur128", "-f", "null", "-"]);
    let out = run_command_bounded(&mut cmd, POLISH_ANALYSIS_TIMEOUT, "ebur128")?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut last_i = None;
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("I:")
            && let Some(num) = rest.split_whitespace().next()
            && let Ok(val) = num.parse::<f64>()
        {
            last_i = val.is_finite().then_some(val);
        }
    }
    last_i
        .filter(|_| out.status.success())
        .ok_or_else(|| PolishError::StageFailed {
            stage: "ebur128".to_owned(),
            stderr: "no integrated loudness summary found".to_owned(),
        })
}

/// Detects first speech start and last speech end using `silencedetect=n=-40dB:d=0.4`.
pub fn detect_speech_bounds(path: &Path, pad_sec: f64) -> Result<(f64, Option<f64>), PolishError> {
    reject_url_or_symlink(path)?;
    let dur = probe_duration_sec(path).unwrap_or(0.0);
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-protocol_whitelist", "file", "-i"])
        .arg(path)
        .args(["-af", "silencedetect=n=-40dB:d=0.4", "-f", "null", "-"]);
    let out = run_command_bounded(&mut cmd, POLISH_ANALYSIS_TIMEOUT, "silencedetect")?;
    let stderr = String::from_utf8_lossy(&out.stderr);

    let mut first_silence_end: Option<f64> = None;
    let mut last_silence_start: Option<f64> = None;
    let mut leading_silence = false;

    for line in stderr.lines() {
        if let Some(pos) = line.find("silence_start:") {
            let num = line[pos + 14..].split_whitespace().next().unwrap_or("");
            if let Ok(v) = num.parse::<f64>() {
                if v <= 0.05 && first_silence_end.is_none() {
                    leading_silence = true;
                }
                last_silence_start = Some(v);
            }
        }
        if let Some(pos) = line.find("silence_end:") {
            let num = line[pos + 12..].split_whitespace().next().unwrap_or("");
            if let Ok(v) = num.parse::<f64>() {
                if leading_silence && first_silence_end.is_none() {
                    first_silence_end = Some(v);
                }
                // FFmpeg also emits silence_end at EOF. Allow timestamp rounding.
                if v < dur - 0.05 {
                    last_silence_start = None;
                }
            }
        }
    }

    let start = first_silence_end.map_or(0.0, |s| (s - pad_sec).max(0.0));
    let end = last_silence_start.and_then(|ls| {
        if ls < dur && ls > start + 0.5 {
            Some((ls + pad_sec).min(dur))
        } else {
            None
        }
    });
    Ok((start, end))
}

fn probe_duration_sec(path: &Path) -> Option<f64> {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
        "-i",
    ])
    .arg(path);
    let out = run_command_bounded(&mut cmd, POLISH_QUICK_TIMEOUT, "ffprobe duration").ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().ok()
}

/// Runs the native Rust `FFmpeg` finishing chain (tape pitch + 2026-11-16 Voice EQ + two-pass
/// `-14.0 LUFS` stereo mastering + limiter + silence head/tail trim + atomic SHA-256 promotion +
/// QA strips `first.png`, `last.png`, `eyes-strip.png`).
pub fn run_native_finish_chain(
    input: &Path,
    out_dir: &Path,
    stem: &str,
    cfg: &PolishConfig,
) -> Result<PolishResult, PolishError> {
    reject_url_or_symlink(input)?;
    std::fs::create_dir_all(out_dir)?;
    let work_id = ulid::Ulid::new();

    // 1. Tone stage (unmastered mono 48 kHz, used for silence detection so trim points never shift).
    let tone_wav = out_dir.join(format!(".vh-stage-{work_id}-tone.wav"));
    let mut tone_filters = Vec::new();
    if cfg.apply_pitch_eq {
        tone_filters.push(TAPE_PITCH_FILTER);
        tone_filters.push(VOICE_EQ_FILTER);
    }
    let tone_af = if tone_filters.is_empty() {
        "anull".to_owned()
    } else {
        tone_filters.join(",")
    };
    let mut tone_cmd = Command::new("ffmpeg");
    tone_cmd
        .args(["-nostdin", "-y", "-v", "error", "-protocol_whitelist", "file", "-i"])
        .arg(input)
        .args(["-vn", "-ac", "1", "-ar", "48000", "-af", &tone_af])
        .arg(&tone_wav);
    let st_tone = match run_command_bounded(&mut tone_cmd, POLISH_ENCODE_TIMEOUT, "tone-eq") {
        Ok(out) => out,
        Err(err) => {
            let _ = std::fs::remove_file(&tone_wav);
            return Err(err);
        }
    };
    if !st_tone.status.success() {
        let _ = std::fs::remove_file(&tone_wav);
        return Err(PolishError::StageFailed {
            stage: "tone-eq".to_owned(),
            stderr: String::from_utf8_lossy(&st_tone.stderr).into_owned(),
        });
    }

    // 2. Silence-based head/tail detection on unmastered tone file.
    let (trim_start, trim_end) = if cfg.apply_silence_trim {
        match detect_speech_bounds(&tone_wav, cfg.pad_sec) {
            Ok(bounds) => bounds,
            Err(err) => {
                let _ = std::fs::remove_file(&tone_wav);
                return Err(err);
            }
        }
    } else {
        (0.0, None)
    };

    // 3. Mono mastering to `target_lufs - 3.01` + `-1 dBTP` limiter at 192 kHz, then full-gain
    //    `pan=stereo|c0=c0|c1=c0` upmix into the stereo MP4 so stereo loudness lands at `target_lufs`.
    let comp_wav = out_dir.join(format!(".vh-stage-{work_id}-comp.wav"));
    let master_wav = out_dir.join(format!(".vh-stage-{work_id}-master.wav"));
    if cfg.apply_master {
        let mut comp_cmd = Command::new("ffmpeg");
        comp_cmd
            .args(["-nostdin", "-y", "-v", "error", "-i"])
            .arg(&tone_wav)
            .args(["-af", COMPRESSOR_FILTER])
            .arg(&comp_wav);
        let st_comp =
            match run_command_bounded(&mut comp_cmd, POLISH_ENCODE_TIMEOUT, "compressor") {
                Ok(out) => out,
                Err(err) => {
                    let _ = std::fs::remove_file(&tone_wav);
                    let _ = std::fs::remove_file(&comp_wav);
                    return Err(err);
                }
            };
        if !st_comp.status.success() {
            let _ = std::fs::remove_file(&tone_wav);
            let _ = std::fs::remove_file(&comp_wav);
            return Err(PolishError::StageFailed {
                stage: "compressor".to_owned(),
                stderr: String::from_utf8_lossy(&st_comp.stderr).into_owned(),
            });
        }
        let mono_target = cfg.target_lufs - 3.01;
        let pre_lufs = measure_stereo_lufs(&comp_wav).unwrap_or(-21.0);
        let gain_db = (mono_target - pre_lufs).clamp(-30.0, 36.0);
        let gain_and_limit = format!("volume={gain_db:.2}dB,{LIMITER_FILTER}");
        let mut master_cmd = Command::new("ffmpeg");
        master_cmd
            .args(["-nostdin", "-y", "-v", "error", "-i"])
            .arg(&comp_wav)
            .args(["-ac", "1", "-ar", "48000", "-af", &gain_and_limit])
            .arg(&master_wav);
        let st_master = match run_command_bounded(
            &mut master_cmd,
            POLISH_ENCODE_TIMEOUT,
            "master-gain-limit",
        ) {
            Ok(out) => out,
            Err(err) => {
                let _ = std::fs::remove_file(&comp_wav);
                let _ = std::fs::remove_file(&tone_wav);
                let _ = std::fs::remove_file(&master_wav);
                return Err(err);
            }
        };
        let _ = std::fs::remove_file(&comp_wav);
        if !st_master.status.success() {
            let _ = std::fs::remove_file(&tone_wav);
            let _ = std::fs::remove_file(&master_wav);
            return Err(PolishError::StageFailed {
                stage: "master-gain-limit".to_owned(),
                stderr: String::from_utf8_lossy(&st_master.stderr).into_owned(),
            });
        }
    } else {
        std::fs::copy(&tone_wav, &master_wav)?;
    }
    let _ = std::fs::remove_file(&tone_wav);

    // 4. Mux mastered mono audio via full-gain stereo pan over trimmed video -> atomic promote.
    let staged_mp4 = out_dir.join(format!(".vh-stage-{work_id}.mp4"));
    let mut mux = Command::new("ffmpeg");
    mux.args(["-nostdin", "-y", "-v", "error"]);
    if trim_start > 0.0 {
        mux.args(["-ss", &format!("{trim_start:.3}")]);
    }
    mux.arg("-i").arg(input);
    if trim_start > 0.0 {
        mux.args(["-ss", &format!("{trim_start:.3}")]);
    }
    mux.arg("-i").arg(&master_wav);
    if let Some(end_s) = trim_end {
        let dur = (end_s - trim_start).max(0.2);
        mux.args(["-t", &format!("{dur:.3}")]);
    }
    mux.args([
        "-map",
        "0:v:0",
        "-map",
        "1:a:0",
        "-af",
        STEREO_FULL_GAIN_PAN,
        "-c:v",
        "libx264",
        "-crf",
        &cfg.crf.to_string(),
        "-preset",
        &cfg.preset,
        "-c:a",
        "aac",
        "-b:a",
        "320k",
        "-ac",
        "2",
        "-shortest",
    ])
    .arg(&staged_mp4);

    let st_mux = match run_command_bounded(&mut mux, POLISH_ENCODE_TIMEOUT, "mux-clean-mp4") {
        Ok(out) => out,
        Err(err) => {
            let _ = std::fs::remove_file(&master_wav);
            let _ = std::fs::remove_file(&staged_mp4);
            return Err(err);
        }
    };
    if !st_mux.status.success() {
        let _ = std::fs::remove_file(&master_wav);
        let _ = std::fs::remove_file(&staged_mp4);
        return Err(PolishError::StageFailed {
            stage: "mux-clean-mp4".to_owned(),
            stderr: String::from_utf8_lossy(&st_mux.stderr).into_owned(),
        });
    }

    // Export 48 kHz mono clean WAV for editor alongside intermediates.
    let clean_wav = out_dir.join(format!("{stem}.clean.wav"));
    if !clean_wav.exists() {
        let mut clean_wav_cmd = Command::new("ffmpeg");
        clean_wav_cmd
            .args(["-nostdin", "-y", "-v", "error", "-i"])
            .arg(&master_wav)
            .args(["-ac", "1", "-ar", "48000"])
            .arg(&clean_wav);
        let _ = run_command_bounded(
            &mut clean_wav_cmd,
            POLISH_ANALYSIS_TIMEOUT,
            "export-clean-wav",
        );
    }
    let _ = std::fs::remove_file(&master_wav);

    let decoded = match verify_full_decode(&staged_mp4) {
        Ok(d) => d,
        Err(e) => {
            let _ = std::fs::remove_file(&staged_mp4);
            return Err(PolishError::Media(e));
        }
    };
    let dest_mp4 = ConfinedPath::new(out_dir, Path::new(&format!("{stem}.clean.mp4")))?;
    let sha256 = promote_atomic(decoded, &dest_mp4)?;

    // Measure final stereo LUFS on the promoted clean MP4 (per SKILL.md rule: measure stereo MP4!).
    let measured_lufs = measure_stereo_lufs(dest_mp4.as_path()).ok();

    // 5. Generate QA strips in `checks/` next to output.
    let qa_strips = generate_qa_strips(dest_mp4.as_path(), &out_dir.join("checks"), stem)?;

    Ok(PolishResult {
        clean_mp4: dest_mp4.as_path().to_path_buf(),
        clean_wav,
        sha256,
        measured_lufs,
        trim_start_sec: trim_start,
        trim_end_sec: trim_end,
        qa_strips,
    })
}

/// Generates `checks/<stem>-first.png`, `<stem>-last.png`, and `<stem>-eyes-strip.png` (5-frame
/// horizontal eye-region contact strip for blink/gaze verification).
pub fn generate_qa_strips(
    clean_mp4: &Path,
    checks_dir: &Path,
    stem: &str,
) -> Result<QaStripPaths, PolishError> {
    reject_url_or_symlink(clean_mp4)?;
    std::fs::create_dir_all(checks_dir)?;
    let first_png = checks_dir.join(format!("{stem}-first.png"));
    let last_png = checks_dir.join(format!("{stem}-last.png"));
    let eyes_strip_png = checks_dir.join(format!("{stem}-eyes-strip.png"));

    let mut first_cmd = Command::new("ffmpeg");
    first_cmd
        .args(["-nostdin", "-y", "-v", "error", "-protocol_whitelist", "file", "-i"])
        .arg(clean_mp4)
        .args(["-frames:v", "1"])
        .arg(&first_png);
    let out_first = run_command_bounded(&mut first_cmd, POLISH_QUICK_TIMEOUT, "qa-strip-first")?;
    if !out_first.status.success() {
        return Err(PolishError::StageFailed {
            stage: "qa-strip-first".to_owned(),
            stderr: String::from_utf8_lossy(&out_first.stderr).into_owned(),
        });
    }

    let dur = probe_duration_sec(clean_mp4).unwrap_or(1.0);
    let last_ts = (dur - 0.1).max(0.0);
    let mut last_cmd = Command::new("ffmpeg");
    last_cmd
        .args([
            "-nostdin",
            "-y",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-ss",
            &format!("{last_ts:.3}"),
            "-i",
        ])
        .arg(clean_mp4)
        .args(["-frames:v", "1"])
        .arg(&last_png);
    let out_last = run_command_bounded(&mut last_cmd, POLISH_QUICK_TIMEOUT, "qa-strip-last")?;
    if !out_last.status.success() {
        return Err(PolishError::StageFailed {
            stage: "qa-strip-last".to_owned(),
            stderr: String::from_utf8_lossy(&out_last.stderr).into_owned(),
        });
    }

    // 5-tile horizontal contact sheet of center-upper crop for eye/blink check.
    let fps = (5.0 / dur.max(0.5)).clamp(0.1, 10.0);
    let vf = format!("fps={fps:.3},crop=iw/3:ih/4:iw/3:ih/5,scale=240:-1,tile=5x1");
    let mut eyes_cmd = Command::new("ffmpeg");
    eyes_cmd
        .args(["-nostdin", "-y", "-v", "error", "-protocol_whitelist", "file", "-i"])
        .arg(clean_mp4)
        .args(["-vf", &vf, "-frames:v", "1"])
        .arg(&eyes_strip_png);
    let out_eyes = run_command_bounded(&mut eyes_cmd, POLISH_ANALYSIS_TIMEOUT, "qa-strip-eyes")?;
    if !out_eyes.status.success() {
        return Err(PolishError::StageFailed {
            stage: "qa-strip-eyes".to_owned(),
            stderr: String::from_utf8_lossy(&out_eyes.stderr).into_owned(),
        });
    }

    Ok(QaStripPaths {
        first_png,
        last_png,
        eyes_strip_png,
    })
}

/// Non-destructive cut at `end_sec`: keeps `<stem>.uncut.mp4`, writes kept side and remainder
/// `<stem>.after-<END>s.mp4` so nothing is ever lost.
pub fn non_destructive_cut(
    clean_mp4: &Path,
    end_sec: f64,
    start_sec: f64,
) -> Result<NonDestructiveCutResult, PolishError> {
    reject_url_or_symlink(clean_mp4)?;
    let parent = clean_mp4.parent().unwrap_or_else(|| Path::new("."));
    let stem = clean_mp4
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("clip");
    let uncut = parent.join(format!("{stem}.uncut.mp4"));
    if !uncut.exists() {
        std::fs::copy(clean_mp4, &uncut)?;
    }

    let kept = parent.join(format!("{stem}.cut-{end_sec:.1}s.mp4"));
    let remainder = parent.join(format!("{stem}.after-{end_sec:.1}s.mp4"));
    let dur = (end_sec - start_sec).max(0.2);

    let mut kept_cmd = Command::new("ffmpeg");
    kept_cmd
        .args([
            "-nostdin",
            "-y",
            "-v",
            "error",
            "-ss",
            &format!("{start_sec:.3}"),
            "-i",
        ])
        .arg(&uncut)
        .args([
            "-t",
            &format!("{dur:.3}"),
            "-c:v",
            "libx264",
            "-crf",
            "12",
            "-preset",
            "veryfast",
            "-c:a",
            "aac",
            "-b:a",
            "320k",
        ])
        .arg(&kept);
    let st1 = run_command_bounded(&mut kept_cmd, POLISH_ENCODE_TIMEOUT, "cut-kept")?;
    if !st1.status.success() {
        return Err(PolishError::StageFailed {
            stage: "cut-kept".to_owned(),
            stderr: String::from_utf8_lossy(&st1.stderr).into_owned(),
        });
    }

    let mut rem_cmd = Command::new("ffmpeg");
    rem_cmd
        .args([
            "-nostdin",
            "-y",
            "-v",
            "error",
            "-ss",
            &format!("{end_sec:.3}"),
            "-i",
        ])
        .arg(&uncut)
        .args([
            "-c:v",
            "libx264",
            "-crf",
            "12",
            "-preset",
            "veryfast",
            "-c:a",
            "aac",
            "-b:a",
            "320k",
        ])
        .arg(&remainder);
    let _ = run_command_bounded(&mut rem_cmd, POLISH_ENCODE_TIMEOUT, "cut-remainder");

    Ok(NonDestructiveCutResult {
        kept_mp4: kept,
        uncut_backup_mp4: uncut,
        remainder_mp4: remainder,
        cut_sec: end_sec,
    })
}

const LEGACY_POLISH_SCRIPT: &str = ".claude/skills/video-polish/scripts/polish.sh";

fn locate_polish_script() -> Result<PathBuf, PolishError> {
    locate_polish_script_from(std::env::var_os("HOME"))
}

/// Finds the legacy `polish.sh` under the user's home only. With no absolute `HOME` the
/// legacy script is skipped: a shared directory such as `/tmp` is never searched.
fn locate_polish_script_from(home: Option<std::ffi::OsString>) -> Result<PathBuf, PolishError> {
    let Some(home) = home.map(PathBuf::from).filter(|h| h.is_absolute()) else {
        return Err(PolishError::ScriptMissing(
            Path::new("$HOME").join(LEGACY_POLISH_SCRIPT),
        ));
    };
    let script = home.join(LEGACY_POLISH_SCRIPT);
    if !script.is_file() {
        return Err(PolishError::ScriptMissing(script));
    }
    Ok(script)
}

#[cfg(test)]
mod polish_script_tests {
    use super::*;

    #[test]
    fn m5_polish_script_is_never_looked_up_under_tmp() {
        // A planted script under /tmp must not be found when HOME is unset or relative.
        for home in [None, Some(std::ffi::OsString::from("relative/home")), Some("".into())] {
            match locate_polish_script_from(home.clone()) {
                Err(PolishError::ScriptMissing(p)) => {
                    assert!(!p.starts_with("/tmp"), "{home:?} looked under /tmp: {}", p.display());
                }
                other => panic!("{home:?}: expected ScriptMissing, got {other:?}"),
            }
        }
    }

    #[test]
    fn m5_polish_script_is_found_under_an_absolute_home() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let script = tmp.path().join(LEGACY_POLISH_SCRIPT);
        std::fs::create_dir_all(script.parent().expect("parent")).expect("mkdir");
        std::fs::write(&script, "#!/bin/sh\n").expect("write");
        let found = locate_polish_script_from(Some(tmp.path().as_os_str().to_owned()))
            .expect("found");
        assert_eq!(found, script);
    }
}

/// Invokes `polish.sh voice` under `NIM_LOCK` (voice-only route for screen recordings).
pub fn run_voice_only_script(input: &Path, cfg: &VoiceOnlyConfig) -> Result<String, PolishError> {
    let _guard = NIM_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reject_url_or_symlink(input)?;
    let script = locate_polish_script()?;
    let mut cmd = Command::new(&script);
    cmd.arg("voice").arg(input);
    if cfg.offset_sec.abs() > f64::EPSILON {
        cmd.arg("--offset").arg(format!("{:.3}", cfg.offset_sec));
    }
    if let Some(cut) = cfg.head_cut_sec {
        cmd.arg("--cut").arg(format!("{cut:.3}"));
    }
    if cfg.zoom_out {
        cmd.arg("--zoom");
    }
    if let Some(ref track) = cfg.music_track {
        reject_url_or_symlink(track)?;
        cmd.arg("--music").arg(track);
    }
    let out = run_command_bounded(&mut cmd, POLISH_ENCODE_TIMEOUT, "polish.sh voice")?;
    if !out.status.success() {
        return Err(PolishError::StageFailed {
            stage: "polish.sh voice".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Invokes `polish.sh synctest` under `NIM_LOCK` to render labelled lip-sync offset clips.
pub fn run_sync_test_script(
    input: &Path,
    t0_sec: Option<f64>,
    crop: Option<&str>,
) -> Result<String, PolishError> {
    let _guard = NIM_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reject_url_or_symlink(input)?;
    let script = locate_polish_script()?;
    let mut cmd = Command::new(&script);
    cmd.arg("synctest").arg(input);
    if let Some(t0) = t0_sec {
        cmd.arg(format!("{t0:.2}"));
        if let Some(crop_spec) = crop {
            cmd.arg(crop_spec);
        }
    }
    let out = run_command_bounded(&mut cmd, POLISH_ENCODE_TIMEOUT, "polish.sh synctest")?;
    if !out.status.success() {
        return Err(PolishError::StageFailed {
            stage: "polish.sh synctest".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Invokes `polish.sh recheck` under `NIM_LOCK` to run CPU Whisper on one suspect phrase window.
pub fn run_whisper_recheck_script(
    input: &Path,
    start_sec: f64,
    len_sec: f64,
) -> Result<String, PolishError> {
    let _guard = NIM_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reject_url_or_symlink(input)?;
    let script = locate_polish_script()?;
    let mut cmd = Command::new(&script);
    cmd.arg("recheck")
        .arg(input)
        .arg(format!("{start_sec:.2}"))
        .arg(format!("{len_sec:.2}"));
    let out = run_command_bounded(&mut cmd, POLISH_ANALYSIS_TIMEOUT, "polish.sh recheck")?;
    if !out.status.success() {
        return Err(PolishError::StageFailed {
            stage: "polish.sh recheck".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn escape_ffmpeg_filter_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        if ch.is_ascii_control() {
            continue;
        }
        match ch {
            '\\' => out.push_str("\\\\"),
            ':' => out.push_str("\\:"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            // Two-level FFmpeg filtergraph quote escaping (`'\\\''` inside `'...'`).
            '\'' => out.push_str("'\\\\\\''"),
            _ => out.push(ch),
        }
    }
    out
}

/// Burns an `.ass` subtitle file into `input_mp4` with `libass`, verifies full decode, and
/// promotes atomically to `dest`.
pub fn burn_in_ass_captions(
    input_mp4: &Path,
    ass_file: &Path,
    dest: &ConfinedPath,
) -> Result<ArtifactHash, PolishError> {
    reject_url_or_symlink(input_mp4)?;
    reject_url_or_symlink(ass_file)?;
    if dest.as_path().exists() {
        return Err(PolishError::Media(MediaError::TargetExists(
            dest.as_path().to_path_buf(),
        )));
    }
    let parent = dest.as_path().parent().ok_or_else(|| {
        PolishError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    let staged = parent.join(format!(".vh-stage-ass-{}.mp4", ulid::Ulid::new()));
    let vf = format!("ass='{}'", escape_ffmpeg_filter_path(ass_file));

    let mut burn_cmd = Command::new("ffmpeg");
    burn_cmd
        .args(["-nostdin", "-y", "-v", "error", "-protocol_whitelist", "file", "-i"])
        .arg(input_mp4)
        .args([
            "-vf",
            &vf,
            "-c:v",
            "libx264",
            "-crf",
            "12",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "-c:a",
            "copy",
        ])
        .arg(&staged);
    let out = match run_command_bounded(&mut burn_cmd, POLISH_ENCODE_TIMEOUT, "burn-in-ass") {
        Ok(out) => out,
        Err(err) => {
            let _ = std::fs::remove_file(&staged);
            return Err(err);
        }
    };
    if !out.status.success() {
        let _ = std::fs::remove_file(&staged);
        return Err(PolishError::StageFailed {
            stage: "burn-in-ass".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }

    let decoded = match verify_outside_media(&staged, &|| false) {
        Ok(d) => d,
        Err(e) => {
            let _ = std::fs::remove_file(&staged);
            return Err(PolishError::Media(e));
        }
    };
    let hash = promote_atomic(decoded, dest)?;
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_finish_chain_masters_to_minus_14_lufs_and_generates_qa_strips() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let raw = tmp.path().join("part1.mp4");
        // Generate a quiet (-28 dB) synthetic talking-head-length clip to prove 2-pass mastering hits -14.0 +/- 0.3 LUFS.
        let st = Command::new("ffmpeg")
            .args([
                "-y", "-v", "error", "-f", "lavfi", "-i",
                "testsrc2=duration=3:size=1280x720:rate=30",
                "-f", "lavfi", "-i",
                "sine=frequency=220:duration=3",
                "-af", "volume=-8dB",
                "-c:v", "libx264", "-preset", "veryfast", "-c:a", "aac",
            ])
            .arg(&raw)
            .status()
            .expect("ffmpeg");
        assert!(st.success());

        let out_dir = tmp.path().join("polished");
        let cfg = PolishConfig {
            preset: "veryfast".to_owned(),
            ..Default::default()
        };
        let res = run_native_finish_chain(&raw, &out_dir, "part1", &cfg).expect("polish");
        assert!(res.clean_mp4.is_file());
        assert!(res.clean_wav.is_file());
        assert!(res.qa_strips.first_png.is_file());
        assert!(res.qa_strips.last_png.is_file());
        assert!(res.qa_strips.eyes_strip_png.is_file());
        let measured = res.measured_lufs.expect("measured stereo output");
        let lufs_delta = (measured - (-14.0)).abs();
        assert!(
            lufs_delta <= 0.3,
            "expected mastered LUFS within -14.0 +/- 0.3, got {measured:.2}"
        );

        let cut = non_destructive_cut(&res.clean_mp4, 1.5, 0.0).expect("cut");
        assert!(cut.kept_mp4.is_file());
        assert!(cut.uncut_backup_mp4.is_file());
        assert!(cut.remainder_mp4.is_file());
    }

    #[test]
    fn drain_pipe_head_tail_preserves_head_and_tail_within_cap() {
        let short = std::io::Cursor::new(b"abcdef".to_vec());
        assert_eq!(drain_pipe_head_tail(short, 4, 4), b"abcdef");

        let exact = std::io::Cursor::new(b"abcdefgh".to_vec());
        assert_eq!(drain_pipe_head_tail(exact, 4, 4), b"abcdefgh");

        let overflow = std::io::Cursor::new(b"HEAD-middle-dropped-bytes-TAIL".to_vec());
        let retained = drain_pipe_head_tail(overflow, 4, 4);
        assert_eq!(retained, b"HEAD\nTAIL");
    }

    #[cfg(unix)]
    #[test]
    fn run_command_bounded_enforces_timeout_and_reaps_hanging_child() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let pid_file = tmp.path().join("hang.pid");
        let script = format!("echo $$ > \"{}\"; exec sleep 30", pid_file.display());

        let mut cmd = Command::new("sh");
        cmd.args(["-c", &script]);

        let started = Instant::now();
        let res = run_command_bounded(&mut cmd, Duration::from_millis(250), "polish timeout test");
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(3),
            "bounded helper took too long to kill hanging child: {elapsed:?}"
        );
        match res {
            Err(PolishError::StageFailed { stage, stderr }) => {
                assert_eq!(stage, "polish timeout test");
                assert!(
                    stderr.contains("timed out"),
                    "expected timeout message, got: {stderr}"
                );
            }
            other => panic!("expected PolishError::StageFailed timeout, got: {other:?}"),
        }

        #[cfg(target_os = "linux")]
        if let Ok(raw_pid) = std::fs::read_to_string(&pid_file) {
            let trimmed = raw_pid.trim();
            if !trimmed.is_empty() {
                let proc_path = PathBuf::from(format!("/proc/{trimmed}"));
                assert!(
                    !proc_path.exists(),
                    "hanging child {trimmed} should be killed and reaped (no /proc entry)"
                );
            }
        }
    }

    #[test]
    fn escape_ffmpeg_filter_path_aligns_with_two_level_quote_and_separator_escaping() {
        let p = Path::new("/tmp/o'reilly[1],a;b:c\\d\n.ass");
        assert_eq!(
            escape_ffmpeg_filter_path(p),
            "/tmp/o'\\\\\\''reilly\\[1\\]\\,a\\;b\\:c\\\\d.ass"
        );
    }

    #[test]
    fn burn_in_ass_captions_handles_apostrophe_and_bracket_filenames_live() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let raw = tmp.path().join("base.mp4");
        let st = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=320x180:d=1:r=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&raw)
            .status()
            .expect("ffmpeg");
        assert!(st.success());

        let ass_path = tmp.path().join("o'reilly[1],cut;v2.ass");
        std::fs::write(
            &ass_path,
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 180\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,DejaVu Sans,20,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:00.90,Default,,0,0,0,,Hello\n",
        )
        .expect("write ass");

        let dest = ConfinedPath::new(tmp.path(), Path::new("burned.mp4")).expect("confined");
        let hash = burn_in_ass_captions(&raw, &ass_path, &dest).expect("burn in ass");
        assert_ne!(hash.short_hex(), "");
        assert!(dest.as_path().is_file());
    }
}

#[test]
fn regression_final_speech_and_long_silence() {
    let tmp = tempfile::tempdir().unwrap();
    let wav = tmp.path().join("tone.wav");
    let bounds = |interval: &str| {
        assert!(
            Command::new("ffmpeg")
                .stdin(Stdio::null())
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=duration=10",
                    "-af",
                    &format!("volume=0:enable='between(t,{interval})'")
                ])
                .arg(&wav)
                .status()
                .unwrap()
                .success()
        );
        detect_speech_bounds(&wav, 0.3).unwrap()
    };
    let pause = bounds("7.8,8.3");
    let tail = bounds("5,10");
    assert!(
        pause == (0.0, None) && tail.1.is_some_and(|s| (s - 5.3).abs() < 0.03),
        "{pause:?} {tail:?}"
    );
}
