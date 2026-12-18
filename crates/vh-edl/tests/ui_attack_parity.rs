use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use vh_core::ConfinedPath;
use vh_edl::{
    ExportOptions, build_keyframe_piecewise_expr, compile_timeline_and_render_in_project,
};
use vh_timeline::{
    ClipKeyframe, KEYFRAME_EXPORT_SUBSTEPS, KeyframeEasing, KeyframeTrack, ProjectTimeline,
    VideoTrackClip,
};

struct FfmpegExprEval<'a> {
    bytes: &'a [u8],
    pos: usize,
    t: f64,
    on: f64,
}

impl FfmpegExprEval<'_> {
    fn eval(expr: &str, t: f64, on: f64) -> Result<f64, String> {
        let cleaned = expr.replace("\\,", ",");
        let mut p = FfmpegExprEval {
            bytes: cleaned.as_bytes(),
            pos: 0,
            t,
            on,
        };
        let v = p.parse_add_sub()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            return Err(format!("trailing tokens at {} in `{cleaned}`", p.pos));
        }
        Ok(v)
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn parse_add_sub(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_mul_div()?;
        loop {
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    lhs += self.parse_mul_div()?;
                }
                Some(b'-') => {
                    self.pos += 1;
                    lhs -= self.parse_mul_div()?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_mul_div(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    lhs *= self.parse_unary()?;
                }
                Some(b'/') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    if rhs == 0.0 {
                        return Err("division by zero in ffmpeg expr".into());
                    }
                    lhs /= rhs;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(b'-') => {
                self.pos += 1;
                Ok(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_args(&mut self) -> Result<Vec<f64>, String> {
        if self.peek() != Some(b'(') {
            return Err(format!("expected '(' at {}", self.pos));
        }
        self.pos += 1;
        let mut args = Vec::new();
        if self.peek() == Some(b')') {
            self.pos += 1;
            return Ok(args);
        }
        loop {
            args.push(self.parse_add_sub()?);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b')') => {
                    self.pos += 1;
                    break;
                }
                other => return Err(format!("unexpected arg token {other:?}")),
            }
        }
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(b'(') => {
                self.pos += 1;
                let v = self.parse_add_sub()?;
                if self.peek() != Some(b')') {
                    return Err(format!("expected ')' at {}", self.pos));
                }
                self.pos += 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.pos;
                while self.pos < self.bytes.len()
                    && (self.bytes[self.pos].is_ascii_digit() || self.bytes[self.pos] == b'.')
                {
                    self.pos += 1;
                }
                std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|e| e.to_string())?
                    .parse::<f64>()
                    .map_err(|e| e.to_string())
            }
            Some(c) if c.is_ascii_alphabetic() || c == b'_' => {
                let start = self.pos;
                while self.pos < self.bytes.len()
                    && (self.bytes[self.pos].is_ascii_alphanumeric()
                        || self.bytes[self.pos] == b'_')
                {
                    self.pos += 1;
                }
                let ident =
                    std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|e| e.to_string())?;
                if self.peek() == Some(b'(') {
                    let args = self.parse_args()?;
                    match ident {
                        "if" => Ok(if args[0] == 0.0 { args[2] } else { args[1] }),
                        "lt" => Ok(if args[0] < args[1] { 1.0 } else { 0.0 }),
                        "between" => Ok(if args[0] >= args[1] && args[0] <= args[2] {
                            1.0
                        } else {
                            0.0
                        }),
                        "min" => Ok(args[0].min(args[1])),
                        "max" => Ok(args[0].max(args[1])),
                        other => Err(format!("unsupported fn `{other}`")),
                    }
                } else {
                    match ident {
                        "t" => Ok(self.t),
                        "on" => Ok(self.on),
                        other => Err(format!("unsupported var `{other}`")),
                    }
                }
            }
            other => Err(format!("unexpected token {other:?} at {}", self.pos)),
        }
    }
}

fn synth_test_clip(dir: &Path, name: &str, dur_sec: f32) -> PathBuf {
    let mp4 = dir.join(name);
    let st = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size=320x180:rate=30:duration={dur_sec:.2}"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&mp4)
        .stdin(Stdio::null())
        .status()
        .expect("spawn ffmpeg synth");
    assert!(st.success(), "ffmpeg synth failed");
    mp4
}

#[test]
fn atk_parity_1ms_eased_span_must_not_divide_by_zero_in_ffmpeg_expr() {
    let kfs = vec![
        ClipKeyframe {
            time_ms: 1_000,
            property: "scale".into(),
            value: 1.0,
            easing: KeyframeEasing::EaseInOut,
        },
        ClipKeyframe {
            time_ms: 1_001,
            property: "scale".into(),
            value: 2.0,
            easing: KeyframeEasing::Linear,
        },
    ];
    // Public API clamps steps to 1..=32. At 32 substeps on a 1ms span,
    // sdt = 0.001 / 32 = 0.00003125 formats as "0.0000" -> division by zero.
    let expr =
        build_keyframe_piecewise_expr(&kfs, "scale", 1.0, 1.0, 4.0, 32).expect("expr for 1ms span");
    assert!(
        !expr.contains("/0.0000"),
        "build_keyframe_piecewise_expr emitted division by zero `/0.0000`: {expr}"
    );
    let val = FfmpegExprEval::eval(&expr, 1.0005, 0.0)
        .unwrap_or_else(|err| panic!("1ms span expr failed: {err}\nexpr={expr}"));
    assert!(val.is_finite() && (1.0..=4.0).contains(&val), "got {val}");
}

#[test]
fn atk_parity_real_ffmpeg_106_beat_keyframes_renders_cleanly() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let proj_dir = tmp.path().join("proj");
    std::fs::create_dir_all(&proj_dir).expect("proj_dir");
    let src = synth_test_clip(&proj_dir, "beats.mp4", 2.0);

    // Real agent scenario cited in fx-preview report: 106 beat-synced EaseOut scale keyframes.
    let mut clip = VideoTrackClip::new(src, "Beats".into(), 2_000);
    clip.keyframes = (0..106)
        .map(|i| ClipKeyframe {
            time_ms: i * 18,
            property: "scale".into(),
            value: if i % 2 == 0 { 1.0 } else { 1.18 },
            easing: KeyframeEasing::EaseOut,
        })
        .collect();
    let timeline = ProjectTimeline {
        title: "Beat106".into(),
        fps: 30,
        width: 320,
        height: 180,
        video_clips: vec![clip],
        ..ProjectTimeline::default()
    };
    let dest = ConfinedPath::new(&proj_dir, Path::new("out-106.mp4")).expect("dest");
    compile_timeline_and_render_in_project(
        &timeline,
        &proj_dir,
        &dest,
        &ExportOptions::default(),
        |_| {},
    )
    .expect("real ffmpeg export must handle 106 beat-synced EaseOut keyframes");
}

#[test]
fn atk_parity_1ms_span_at_default_substeps_matches_preview_within_tolerance() {
    // Even with KEYFRAME_EXPORT_SUBSTEPS = 6, rounding dt/t0/t1 to {:.4} causes >0.05 drift.
    let kfs = vec![
        ClipKeyframe {
            time_ms: 1_000,
            property: "scale".into(),
            value: 1.0,
            easing: KeyframeEasing::EaseOut,
        },
        ClipKeyframe {
            time_ms: 1_001,
            property: "scale".into(),
            value: 3.0,
            easing: KeyframeEasing::Linear,
        },
    ];
    let track =
        KeyframeTrack::from_keyframes(&kfs, "scale", 1.0, 1.0, 4.0, KEYFRAME_EXPORT_SUBSTEPS)
            .expect("track");
    let expr =
        build_keyframe_piecewise_expr(&kfs, "scale", 1.0, 1.0, 4.0, KEYFRAME_EXPORT_SUBSTEPS)
            .expect("expr");
    for step in 0..=10 {
        let t = 1.0 + f64::from(step) * 0.0001;
        let prev = track.evaluate(t);
        let exp = FfmpegExprEval::eval(&expr, t, 0.0).expect("eval");
        assert!(
            (prev - exp).abs() < 0.05,
            "short span rounding drift at t={t:.4}: preview={prev:.4} export={exp:.4}\nexpr={expr}"
        );
    }
}
