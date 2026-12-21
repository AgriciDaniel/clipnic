//! External Sculta CLI adapter. No engine code is linked into Clipnic.
use crate::{
    CodeFilmError,
    huashu::{
        confine_project_path, spawn_and_wait_bounded_cancelable, spawn_and_wait_bounded_labeled,
    },
    sanitized_command,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fmt::Write as _,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use vh_core::compat;

pub const SCULTA_PINNED_VERSION: &str = "v0.4.7";
pub const SCULTA_PINNED_COMMIT: &str = "72f85d57e766fcaab7cf7d23e638c77cd653566a";
pub const SCULTA_LICENSE_NOTICE: &str = "GPL-3.0-or-later (external out-of-process CLI/MCP binary only; zero Rust crate linking, .blend bridge disabled)";
pub const SCULTA_ALLOWED_EXPORT_EXTS: &[&str] = &["glb", "step", "stp", "3mf", "stl", "obj"];
pub const SCULTA_ALLOWED_CAMERA_MOTIONS: &[&str] =
    &["orbit", "hero_arc", "dolly_in", "elevate", "static"];
/// Managed binary discovery and version diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScultaDoctorReport {
    pub ready: bool,
    pub sculta_bin: Option<PathBuf>,
    pub sculta_mcp_bin: Option<PathBuf>,
    pub version: Option<String>,
    pub pinned_version: String,
    pub licence_notice: String,
    pub install_dir: PathBuf,
    pub notes: Vec<String>,
}
/// Asset generation settings. Strict scene export and a preview are enabled by default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScultaEvalOptions {
    pub asset_slug: String,
    pub unit: Option<String>,
    pub strict: bool,
    pub scene: bool,
    pub critique: bool,
    pub export_ext: Option<String>,
    pub render_preview: bool,
    pub render_view: Option<String>,
    pub render_size: Option<u32>,
    pub draw_blueprint: bool,
    pub allow_project_imports: bool,
    pub timeout_secs: u64,
}
/// Evaluation diagnostics and paths published by this invocation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScultaEvalResult {
    pub ok: bool,
    pub exit_code: i32,
    pub strict_failed: bool,
    pub boolean_approximate: bool,
    pub asset_dir: PathBuf,
    pub mesh_path: Option<PathBuf>,
    pub preview_png_path: Option<PathBuf>,
    pub blueprint_svg_path: Option<PathBuf>,
    pub raw_json: serde_json::Value,
    pub summary_text: String,
    pub warnings: Vec<String>,
}
/// Script quality checks and original CLI diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScultaLintResult {
    pub ok: bool,
    pub clean: bool,
    pub boolean_approximate: bool,
    pub findings: Vec<String>,
    pub raw_json: serde_json::Value,
    pub warnings: Vec<String>,
}
/// Topology measurements reported by the inspector.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScultaInspectResult {
    pub ok: bool,
    pub watertight: bool,
    pub non_manifold_edges: u64,
    pub raw_json: serde_json::Value,
    pub summary_text: String,
    pub warnings: Vec<String>,
}
/// Release archive and checksum location for the selected target.
#[derive(Debug, Clone, Serialize)]
pub struct ScultaReleaseAsset {
    pub target_triple: &'static str,
    pub archive_name: &'static str,
    pub sha256_file_name: &'static str,
    pub download_url: String,
    pub sha256_url: String,
    pub pinned_sha256: &'static str,
}
/// Animated 3D video render settings using Sculta's pure-Rust software camera renderer and `FFmpeg`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScultaVideoOptions {
    pub asset_slug: String,
    pub unit: Option<String>,
    pub strict: bool,
    pub scene: bool,
    pub camera_motion: String,
    pub duration_secs: f32,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub fov_y_degrees: f64,
    pub elevation_deg: f64,
    pub export_glb: bool,
    pub allow_project_imports: bool,
    pub timeout_secs: u64,
}
/// Verified outputs from an animated Sculta 3D video render.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScultaVideoResult {
    pub ok: bool,
    pub exit_code: i32,
    pub strict_failed: bool,
    pub boolean_approximate: bool,
    pub asset_dir: PathBuf,
    pub video_path: Option<PathBuf>,
    pub mesh_path: Option<PathBuf>,
    pub preview_png_path: Option<PathBuf>,
    pub frame_count: u32,
    pub fps: u32,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub camera_motion: String,
    pub warnings: Vec<String>,
}
impl Default for ScultaVideoOptions {
    fn default() -> Self {
        Self {
            asset_slug: "asset".into(),
            unit: None,
            strict: true,
            scene: true,
            camera_motion: "hero_arc".into(),
            duration_secs: 3.0,
            fps: 30,
            width: 1280,
            height: 720,
            fov_y_degrees: 35.0,
            elevation_deg: 24.0,
            export_glb: true,
            allow_project_imports: false,
            timeout_secs: 180,
        }
    }
}
impl Default for ScultaEvalOptions {
    fn default() -> Self {
        Self {
            asset_slug: "asset".into(),
            unit: None,
            strict: true,
            scene: true,
            critique: true,
            export_ext: Some("glb".into()),
            render_preview: true,
            render_view: Some("quad".into()),
            render_size: Some(512),
            draw_blueprint: false,
            allow_project_imports: false,
            timeout_secs: 30,
        }
    }
}

/// Locations of trusted, separately installed executables.
#[derive(Clone, Debug, Serialize)]
pub struct ScultaAdapter {
    sculta_bin: Option<PathBuf>,
    sculta_mcp_bin: Option<PathBuf>,
    install_dir: PathBuf,
}
impl Default for ScultaAdapter {
    fn default() -> Self {
        let home = compat::var_os("HOME").unwrap_or_default();
        let dir = compat::data_subpath(Path::new(&home), "engines/sculta/bin");
        let path = compat::var_os("PATH").unwrap_or_default();
        let find = |name: &str| {
            let filename = format!("{name}{}", std::env::consts::EXE_SUFFIX);
            std::iter::once(dir.clone())
                .chain(std::env::split_paths(&path))
                .filter(|p| p.is_absolute())
                .map(|p| p.join(&filename))
                .find(|p| p.is_file())
        };
        Self::with_binaries(find("sculta"), find("sculta-mcp"), dir)
    }
}
fn reject(reason: &str) -> CodeFilmError {
    CodeFilmError::SandboxRejected(reason.into())
}
fn check_source(text: &str) -> Result<(), CodeFilmError> {
    if text.trim().is_empty() {
        return Err(reject("Sculta script cannot be empty"));
    }
    if text.to_ascii_lowercase().contains(".blend") {
        return Err(reject("Sculta .blend bridge disabled"));
    }
    Ok(())
}
fn choice(
    cmd: &mut Command,
    flag: &str,
    value: Option<&str>,
    allowed: &[&str],
) -> Result<(), CodeFilmError> {
    if let Some(v) = value {
        if !allowed.contains(&v) {
            return Err(reject(&format!("Invalid Sculta {flag}")));
        }
        cmd.args([flag, v]);
    }
    Ok(())
}
fn run(cmd: &mut Command, seconds: u64) -> Result<Output, CodeFilmError> {
    spawn_and_wait_bounded_labeled(cmd, Duration::from_secs(seconds.min(3600)), "sculta")
}
fn run_bounded_cancelable(
    cmd: &mut Command,
    timeout: Duration,
    label: &str,
    cancel: Option<&AtomicBool>,
) -> Result<Output, CodeFilmError> {
    spawn_and_wait_bounded_cancelable(
        cmd,
        timeout.min(Duration::from_secs(3600)),
        label,
        cancel,
    )
}
fn remaining_budget(deadline: Instant, cap: Duration, label: &str) -> Result<Duration, CodeFilmError> {
    let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
        return Err(CodeFilmError::RenderFailed(format!(
            "{label} timed out (overall job deadline exceeded)"
        )));
    };
    if rem.is_zero() {
        return Err(CodeFilmError::RenderFailed(format!(
            "{label} timed out (overall job deadline exceeded)"
        )));
    }
    Ok(rem.min(cap))
}
fn ffmpeg_has_libx264() -> bool {
    let mut cmd = sanitized_command("ffmpeg", Path::new("."));
    cmd.args(["-hide_banner", "-encoders"]);
    let Ok(out) = spawn_and_wait_bounded_labeled(&mut cmd, Duration::from_secs(5), "ffmpeg") else {
        return false;
    };
    out.status.success() && String::from_utf8_lossy(&out.stdout).contains("libx264")
}
fn verify_staged_file(path: &Path, err_msg: &str) -> Result<(), CodeFilmError> {
    let meta = fs::symlink_metadata(path).map_err(|_| reject(err_msg))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(reject(err_msg));
    }
    Ok(())
}
fn text_output(cmd: &mut Command) -> Result<String, CodeFilmError> {
    let out = run(cmd, 30)?;
    if !out.status.success() {
        return Err(CodeFilmError::RenderFailed(
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
struct Response {
    code: i32,
    ok: bool,
    json: Value,
    summary: String,
    warnings: Vec<String>,
}
fn json_output(cmd: &mut Command, seconds: u64) -> Result<Response, CodeFilmError> {
    json_output_bounded(cmd, Duration::from_secs(seconds.min(3600)))
}
fn json_output_bounded(cmd: &mut Command, timeout: Duration) -> Result<Response, CodeFilmError> {
    let out = run_bounded_cancelable(cmd, timeout, "sculta", None)?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let json: Value = match serde_json::from_slice(&out.stdout) {
        Ok(value) => value,
        Err(_) if !out.status.success() => serde_json::json!({"error":stderr.trim()}),
        Err(err) => return Err(err.into()),
    };
    let mut warnings: Vec<_> = json["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| w.as_str().map_or_else(|| w.to_string(), str::to_owned))
        .collect();
    if !stderr.trim().is_empty() {
        warnings.push(stderr.trim().into());
    }
    let ok =
        out.status.success() && json.is_object() && json["ok"] != false && json["error"].is_null();
    let summary = json["text"]
        .as_str()
        .or_else(|| json["error"].as_str())
        .unwrap_or(stderr.trim())
        .to_owned();
    if !ok && !summary.is_empty() && !warnings.contains(&summary) {
        warnings.push(summary.clone());
    }
    Ok(Response {
        code: out.status.code().unwrap_or(-1),
        ok,
        json,
        summary,
        warnings,
    })
}

// Generate fresh files, then rename them over previous results. Never truncate
// an existing hard link or return stale paths after a failed strict check.
struct Stage(PathBuf);
impl Stage {
    fn new(root: &Path, parent: &Path) -> Result<Self, CodeFilmError> {
        let dir =
            confine_project_path(root, &parent.join(format!(".sculta-{}", ulid::Ulid::new())))?;
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
    fn script(&self, source: &str) -> Result<PathBuf, CodeFilmError> {
        let file = self.0.join("script.sculta");
        fs::File::create_new(&file)?.write_all(source.as_bytes())?;
        Ok(file)
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl ScultaAdapter {
    /// Override discovery for explicit installations.
    pub fn with_binaries(
        sculta_bin: Option<PathBuf>,
        sculta_mcp_bin: Option<PathBuf>,
        install_dir: PathBuf,
    ) -> Self {
        Self {
            sculta_bin,
            sculta_mcp_bin,
            install_dir,
        }
    }
    fn command(&self, dir: &Path, action: &str) -> Result<Command, CodeFilmError> {
        let bin = self
            .sculta_bin
            .as_deref()
            .and_then(Path::to_str)
            .ok_or_else(|| {
                CodeFilmError::RenderFailed(
                    "Sculta CLI unavailable (approve and run `clipnic sculta install`, or verify with `clipnic sculta doctor`)".into(),
                )
            })?;
        let mut cmd = sanitized_command(bin, dir);
        cmd.arg(action);
        Ok(cmd)
    }
    fn json_command(
        &self,
        dir: &Path,
        action: &str,
        unit: Option<&str>,
    ) -> Result<Command, CodeFilmError> {
        let mut cmd = self.command(dir, action)?;
        cmd.arg("--json");
        choice(
            &mut cmd,
            "--unit",
            unit,
            &["m", "cm", "mm", "um", "in", "ft"],
        )?;
        Ok(cmd)
    }
    /// Check the CLI pin. The MCP companion is optional.
    pub fn doctor(&self) -> ScultaDoctorReport {
        let mut notes = vec![];
        let version = match self
            .command(Path::new("."), "--version")
            .and_then(|mut cmd| text_output(&mut cmd))
        {
            Ok(s) => Some(
                s.trim()
                    .strip_prefix("sculta ")
                    .unwrap_or(s.trim())
                    .to_owned(),
            ),
            Err(e) => {
                notes.push(e.to_string());
                None
            }
        };
        let ready = version.as_deref() == SCULTA_PINNED_VERSION.strip_prefix('v');
        if !ready {
            notes.push(format!("Expected sculta {SCULTA_PINNED_VERSION}"));
        }
        if !self.sculta_mcp_bin.as_ref().is_some_and(|p| p.is_file()) {
            notes.push("Optional sculta-mcp unavailable".into());
        }
        if !ffmpeg_has_libx264() {
            notes.push("FFmpeg libx264 encoder unavailable (required for render-video)".into());
        }
        ScultaDoctorReport {
            ready,
            version,
            notes,
            sculta_bin: self.sculta_bin.clone(),
            sculta_mcp_bin: self.sculta_mcp_bin.clone(),
            pinned_version: SCULTA_PINNED_VERSION.into(),
            licence_notice: SCULTA_LICENSE_NOTICE.into(),
            install_dir: self.install_dir.clone(),
        }
    }
    /// Evaluate a script with a timeout capped at one hour. Exit 3 is a structured failure.
    pub fn eval_script(
        &self,
        project_root: &Path,
        script: &str,
        opts: &ScultaEvalOptions,
    ) -> Result<ScultaEvalResult, CodeFilmError> {
        check_source(script)?;
        let slug = Self::validate_asset_slug(&opts.asset_slug)?;
        let ext = opts
            .export_ext
            .as_deref()
            .map(Self::validate_export_extension)
            .transpose()?;
        let root = confine_project_path(project_root, Path::new("."))?;
        let asset_dir = confine_project_path(&root, &Path::new("work/3d").join(slug))?;
        let mut cmd = self.json_command(&root, "eval", opts.unit.as_deref())?;
        cmd.arg(if opts.strict {
            "--strict"
        } else {
            "--no-strict"
        });
        if opts.allow_project_imports {
            cmd.arg("--allow-import-dir").arg(&root);
        } else {
            cmd.arg("--no-fs");
        }
        if opts.scene {
            cmd.arg("--scene");
        }
        if opts.critique {
            cmd.arg("--critique");
        }
        if opts.render_preview {
            choice(
                &mut cmd,
                "--view",
                opts.render_view.as_deref(),
                &["quad", "front", "back", "right", "left", "top", "iso"],
            )?;
            if let Some(size) = opts.render_size {
                if !(1..=4096).contains(&size) {
                    return Err(reject("Invalid Sculta render_size (expected 1..=4096)"));
                }
                cmd.arg("--size").arg(size.to_string());
            }
        }
        fs::create_dir_all(&asset_dir)?;
        let stage = Stage::new(&root, &asset_dir)?;
        let mut outputs = vec![];
        let mut plan = |flag: &str, name: &str| -> Result<PathBuf, CodeFilmError> {
            let dest = confine_project_path(&root, &asset_dir.join(name))?;
            let src = stage.0.join(name);
            cmd.arg(flag).arg(&src);
            outputs.push((src, dest.clone()));
            Ok(dest)
        };
        let mesh = ext
            .map(|e| plan("--out", &format!("scene.{e}")))
            .transpose()?;
        let preview = opts
            .render_preview
            .then(|| plan("--render", "preview.png"))
            .transpose()?;
        let blueprint = opts
            .draw_blueprint
            .then(|| plan("--draw", "blueprint.svg"))
            .transpose()?;
        let input = confine_project_path(&root, &asset_dir.join("script.sculta"))?;
        let staged_script = stage.script(script)?;
        outputs.push((staged_script.clone(), input));
        let r = json_output(cmd.arg(staged_script), opts.timeout_secs)?;
        if r.ok {
            let mut verified = Vec::with_capacity(outputs.len());
            for (from, to) in outputs {
                verify_staged_file(&from, "Missing Sculta artifact")?;
                let confined = confine_project_path(&root, &to)?;
                verified.push((from, confined));
            }
            for (from, to) in verified {
                fs::rename(from, to)?;
            }
        }
        Ok(ScultaEvalResult {
            ok: r.ok,
            exit_code: r.code,
            strict_failed: r.code == 3,
            boolean_approximate: r.json["boolean_approximate"] == true,
            asset_dir,
            mesh_path: mesh.filter(|_| r.ok),
            preview_png_path: preview.filter(|_| r.ok),
            blueprint_svg_path: blueprint.filter(|_| r.ok),
            raw_json: r.json,
            summary_text: r.summary,
            warnings: r.warnings,
        })
    }
    /// Lint without permitting filesystem imports or replacing saved assets.
    pub fn lint_script(
        &self,
        project_root: &Path,
        script: &str,
        unit: Option<&str>,
        profile: Option<&str>,
    ) -> Result<ScultaLintResult, CodeFilmError> {
        check_source(script)?;
        let root = confine_project_path(project_root, Path::new("."))?;
        let mut cmd = self.json_command(&root, "lint", unit)?;
        cmd.arg("--no-fs");
        choice(
            &mut cmd,
            "--profile",
            profile,
            &["general", "mechanical", "print"],
        )?;
        let stage = Stage::new(&root, &root)?;
        let r = json_output(cmd.arg(stage.script(script)?), 30)?;
        let findings = parse_lint_findings(&r.json);
        Ok(ScultaLintResult {
            ok: r.ok,
            clean: r.ok && r.json["clean"] == true,
            boolean_approximate: r.json["boolean_approximate"] == true,
            findings,
            raw_json: r.json,
            warnings: r.warnings,
        })
    }
    /// Inspect a project-local GLB, OBJ or STL.
    pub fn inspect_mesh(
        &self,
        project_root: &Path,
        mesh_rel_or_abs: &Path,
        unit: Option<&str>,
    ) -> Result<ScultaInspectResult, CodeFilmError> {
        check_source(&mesh_rel_or_abs.to_string_lossy())?;
        let root = confine_project_path(project_root, Path::new("."))?;
        let mesh = confine_project_path(&root, mesh_rel_or_abs)?;
        let ext = mesh.extension().unwrap_or_default().to_ascii_lowercase();
        if !matches!(ext.to_str(), Some("glb" | "obj" | "stl")) || !mesh.is_file() {
            return Err(reject("Expected a project GLB, OBJ or STL file"));
        }
        let mut cmd = self.json_command(&root, "inspect", unit)?;
        let r = json_output(cmd.arg(mesh), 30)?;
        let facts = &r.json["invariants"];
        Ok(ScultaInspectResult {
            ok: r.ok,
            watertight: facts["watertight"] == true,
            non_manifold_edges: facts["non_manifold_edges"].as_u64().unwrap_or_default(),
            raw_json: r.json,
            summary_text: r.summary,
            warnings: r.warnings,
        })
    }
    /// Render an animated 3D video (camera sweep and/or parametric `t` motion) directly
    /// with Sculta's zero-GPU `--camera` renderer and encode a `yuv420p` H.264 MP4 via `FFmpeg`.
    pub fn render_video(
        &self,
        project_root: &Path,
        script: &str,
        opts: &ScultaVideoOptions,
    ) -> Result<ScultaVideoResult, CodeFilmError> {
        check_source(script)?;
        let slug = Self::validate_asset_slug(&opts.asset_slug)?;
        if !SCULTA_ALLOWED_CAMERA_MOTIONS.contains(&opts.camera_motion.as_str()) {
            return Err(reject("Unsupported Sculta camera_motion"));
        }
        if !opts.duration_secs.is_finite() || !(0.5..=20.0).contains(&opts.duration_secs) {
            return Err(reject("Invalid Sculta duration_secs (expected 0.5..=20.0)"));
        }
        if !(12..=60).contains(&opts.fps) {
            return Err(reject("Invalid Sculta fps (expected 12..=60)"));
        }
        if !(256..=1920).contains(&opts.width) || !(256..=1080).contains(&opts.height) {
            return Err(reject("Invalid Sculta video dimensions (expected 256..=1920 x 256..=1080)"));
        }
        if !opts.fov_y_degrees.is_finite() || !(15.0..=90.0).contains(&opts.fov_y_degrees) {
            return Err(reject("Invalid Sculta fov_y_degrees (expected 15..=90)"));
        }
        if !opts.elevation_deg.is_finite() || !(-60.0..=80.0).contains(&opts.elevation_deg) {
            return Err(reject("Invalid Sculta elevation_deg (expected -60..=80)"));
        }
        let width = opts.width & !1;
        let height = opts.height & !1;
        let frame_count_f = (f64::from(opts.duration_secs) * f64::from(opts.fps)).round();
        let frame_count = frame_count_f.clamp(1.0, 601.0) as u32;
        if frame_count > 600 {
            return Err(reject("Sculta render_video frame_count exceeds 600 frame cap"));
        }
        if !ffmpeg_has_libx264() {
            return Err(CodeFilmError::RenderFailed(
                "FFmpeg with libx264 encoder is required for Sculta render-video".into(),
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(opts.timeout_secs.clamp(1, 3600));
        let root = confine_project_path(project_root, Path::new("."))?;
        let asset_dir = confine_project_path(&root, &Path::new("work/3d").join(&slug))?;
        fs::create_dir_all(&asset_dir)?;
        let stage = Stage::new(&root, &asset_dir)?;

        let frame0_script_text = prepend_anim_vars(script, 0.0, 0, opts.fps);
        let frame0_script_path = stage.0.join("frame_00000.sculta");
        fs::File::create_new(&frame0_script_path)?.write_all(frame0_script_text.as_bytes())?;

        // Step 1: Validate frame 0 in strict mode, extract scene bounds, export optional GLB + 4-view preview.
        let mut pre_cmd = self.json_command(&root, "eval", opts.unit.as_deref())?;
        pre_cmd.arg(if opts.strict { "--strict" } else { "--no-strict" });
        if opts.allow_project_imports {
            pre_cmd.arg("--allow-import-dir").arg(&root);
        } else {
            pre_cmd.arg("--no-fs");
        }
        if opts.scene {
            pre_cmd.arg("--scene");
        }
        let staged_glb = stage.0.join("scene.glb");
        let staged_preview = stage.0.join("preview.png");
        if opts.export_glb {
            pre_cmd.arg("--out").arg(&staged_glb);
        }
        pre_cmd
            .arg("--render")
            .arg(&staged_preview)
            .arg("--view")
            .arg("quad")
            .arg("--size")
            .arg("512")
            .arg(&frame0_script_path);
        let pre_budget = remaining_budget(deadline, Duration::from_secs(60), "sculta render_video")?;
        let pre = json_output_bounded(&mut pre_cmd, pre_budget)?;
        let duration_ms = u64::from(frame_count) * 1000 / u64::from(opts.fps);
        if !pre.ok {
            return Ok(ScultaVideoResult {
                ok: false,
                exit_code: pre.code,
                strict_failed: pre.code == 3,
                boolean_approximate: pre.json["boolean_approximate"] == true,
                asset_dir,
                video_path: None,
                mesh_path: None,
                preview_png_path: None,
                frame_count,
                fps: opts.fps,
                duration_ms,
                width,
                height,
                camera_motion: opts.camera_motion.clone(),
                warnings: pre.warnings,
            });
        }

        let mut warnings = pre.warnings;
        let (center, radius, found_bounds) = extract_scene_bounds(&pre.json);
        if !found_bounds {
            warnings.push(
                "Scene bounds missing from Sculta eval JSON; using fallback framing (center=[0,0,0], radius=1.0)"
                    .into(),
            );
        }
        let base_dist = compute_base_camera_distance(radius, opts.fov_y_degrees, width, height);

        // Step 2: Render all frames in parallel with bounded concurrency, shared deadline, and fast cancellation.
        let workers = std::thread::available_parallelism()
            .map_or(4, |n| n.get().clamp(1, 8))
            .min(frame_count as usize);
        let per_frame_cap = Duration::from_secs(opts.timeout_secs.clamp(1, 60));
        let use_parametric = script_uses_anim_vars(script);
        let shared_script = if use_parametric {
            None
        } else {
            Some(frame0_script_path.clone())
        };
        let next_idx = std::sync::atomic::AtomicU32::new(0);
        let abort = AtomicBool::new(false);
        let first_err: std::sync::Mutex<Option<CodeFilmError>> = std::sync::Mutex::new(None);
        let stage_dir = &stage.0;

        std::thread::scope(|scope| {
            for _ in 0..workers {
                let next_idx = &next_idx;
                let abort = &abort;
                let first_err = &first_err;
                let shared_script = shared_script.as_ref();
                let root = &root;
                scope.spawn(move || {
                    loop {
                        if abort.load(Ordering::Relaxed) {
                            break;
                        }
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        if idx >= frame_count {
                            break;
                        }
                        let u = if opts.camera_motion == "orbit" || frame_count <= 1 {
                            f64::from(idx) / f64::from(frame_count.max(1))
                        } else {
                            f64::from(idx) / f64::from(frame_count - 1)
                        };
                        let cam_json = compute_camera_frame_json(
                            &opts.camera_motion,
                            u,
                            center,
                            base_dist,
                            opts.elevation_deg,
                            width,
                            height,
                            opts.fov_y_degrees,
                        );
                        let cam_path = stage_dir.join(format!("cam_{idx:05}.json"));
                        let png_path = stage_dir.join(format!("frame_{idx:05}.png"));
                        let frame_script_path = if let Some(shared) = shared_script {
                            shared.clone()
                        } else if idx == 0 {
                            stage_dir.join("frame_00000.sculta")
                        } else {
                            let p = stage_dir.join(format!("frame_{idx:05}.sculta"));
                            let src = prepend_anim_vars(script, u, idx, opts.fps);
                            if let Err(err) = fs::write(&p, src) {
                                abort.store(true, Ordering::Relaxed);
                                if let Ok(mut g) = first_err.lock()
                                    && g.is_none()
                                {
                                    *g = Some(err.into());
                                }
                                break;
                            }
                            p
                        };
                        if let Err(err) = fs::write(&cam_path, cam_json) {
                            abort.store(true, Ordering::Relaxed);
                            if let Ok(mut g) = first_err.lock()
                                && g.is_none()
                            {
                                *g = Some(err.into());
                            }
                            break;
                        }
                        let res = (|| -> Result<(), CodeFilmError> {
                            let budget = remaining_budget(
                                deadline,
                                per_frame_cap,
                                "sculta render_video",
                            )?;
                            let mut cmd = self.command(root, "render")?;
                            choice(
                                &mut cmd,
                                "--unit",
                                opts.unit.as_deref(),
                                &["m", "cm", "mm", "um", "in", "ft"],
                            )?;
                            cmd.arg(if opts.strict { "--strict" } else { "--no-strict" });
                            if opts.allow_project_imports {
                                cmd.arg("--allow-import-dir").arg(root);
                            } else {
                                cmd.arg("--no-fs");
                            }
                            if opts.scene {
                                cmd.arg("--scene");
                            }
                            cmd.arg("--camera")
                                .arg(&cam_path)
                                .arg("--out")
                                .arg(&png_path)
                                .arg(&frame_script_path);
                            let out = run_bounded_cancelable(
                                &mut cmd,
                                budget,
                                "sculta render",
                                Some(abort),
                            )?;
                            if !out.status.success() {
                                return Err(CodeFilmError::RenderFailed(format!(
                                    "sculta render frame {idx} failed (exit {:?}): {}",
                                    out.status.code(),
                                    String::from_utf8_lossy(&out.stderr).trim()
                                )));
                            }
                            verify_staged_file(&png_path, "Missing rendered Sculta frame PNG")?;
                            Ok(())
                        })();
                        if let Err(err) = res {
                            abort.store(true, Ordering::Relaxed);
                            if let Ok(mut g) = first_err.lock()
                                && g.is_none()
                            {
                                *g = Some(err);
                            }
                            break;
                        }
                    }
                });
            }
        });
        if let Some(err) = first_err.into_inner().ok().flatten() {
            return Err(err);
        }

        // Step 3: Encode PNG sequence to broadcast-ready BT.709 H.264 yuv420p MP4 via FFmpeg.
        let ff_budget = remaining_budget(deadline, Duration::from_secs(600), "sculta render_video")?;
        let staged_mp4 = stage.0.join("clip.mp4");
        let mut ff = sanitized_command("ffmpeg", &stage.0);
        ff.args([
            "-nostdin",
            "-y",
            "-v",
            "error",
            "-framerate",
            &opts.fps.to_string(),
            "-i",
            "frame_%05d.png",
            "-vf",
            "scale=out_color_matrix=bt709:out_range=tv,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_range",
            "tv",
            "-movflags",
            "+faststart",
        ])
        .arg(&staged_mp4);
        let ff_out = run_bounded_cancelable(&mut ff, ff_budget, "ffmpeg", None)?;
        if !ff_out.status.success() {
            return Err(CodeFilmError::RenderFailed(format!(
                "ffmpeg encode failed: {}",
                String::from_utf8_lossy(&ff_out.stderr).trim()
            )));
        }

        // Step 4: Validate every staged output before promoting into work/3d/<asset_slug>/ (clip.mp4 last).
        let staged_script_clean = stage.script(script)?;
        let dest_preview = confine_project_path(&root, &asset_dir.join("preview.png"))?;
        let dest_script = confine_project_path(&root, &asset_dir.join("script.sculta"))?;
        let dest_mp4 = confine_project_path(&root, &asset_dir.join("clip.mp4"))?;
        let dest_glb = if opts.export_glb {
            let dest = confine_project_path(&root, &asset_dir.join("scene.glb"))?;
            verify_staged_file(&staged_glb, "Missing exported Sculta scene.glb")?;
            Some(dest)
        } else {
            None
        };
        verify_staged_file(&staged_preview, "Missing Sculta preview.png")?;
        verify_staged_file(&staged_script_clean, "Missing staged Sculta script")?;
        verify_staged_file(&staged_mp4, "Missing encoded Sculta clip.mp4")?;

        fs::rename(&staged_preview, &dest_preview)?;
        fs::rename(&staged_script_clean, &dest_script)?;
        if let Some(ref dest) = dest_glb {
            fs::rename(&staged_glb, dest)?;
        } else if let Ok(stale_glb) = confine_project_path(&root, &asset_dir.join("scene.glb"))
            && fs::symlink_metadata(&stale_glb).is_ok_and(|m| m.is_file())
        {
            let _ = fs::remove_file(stale_glb);
        }
        fs::rename(&staged_mp4, &dest_mp4)?;

        Ok(ScultaVideoResult {
            ok: true,
            exit_code: 0,
            strict_failed: false,
            boolean_approximate: pre.json["boolean_approximate"] == true,
            asset_dir,
            video_path: Some(dest_mp4),
            mesh_path: dest_glb,
            preview_png_path: Some(dest_preview),
            frame_count,
            fps: opts.fps,
            duration_ms,
            width,
            height,
            camera_motion: opts.camera_motion.clone(),
            warnings,
        })
    }
    /// Read the installed language reference or grammar.
    pub fn spec(&self, topic: Option<&str>, gbnf: bool) -> Result<String, CodeFilmError> {
        let mut cmd = self.command(Path::new("."), "spec")?;
        choice(
            &mut cmd,
            "--topic",
            topic,
            &["deform", "curves", "uv", "remesh", "scene"],
        )?;
        if gbnf {
            cmd.arg("--gbnf");
        }
        text_output(&mut cmd)
    }
    /// Resolve the verified release for the given `(os, arch)` pair. Fail closed on unverified targets.
    pub fn release_asset_for_target(
        os: &str,
        arch: &str,
        version: &str,
    ) -> Result<ScultaReleaseAsset, CodeFilmError> {
        if version.strip_prefix('v').unwrap_or(version)
            != SCULTA_PINNED_VERSION.trim_start_matches('v')
        {
            return Err(reject("Unsupported Sculta release version"));
        }
        let (target_triple, archive_name, sha256_file_name, pinned_sha256) = match (os, arch) {
            ("linux", "x86_64") => (
                "x86_64-unknown-linux-musl",
                "sculta-linux-x86_64-musl.tar.gz",
                "sculta-linux-x86_64-musl.sha256",
                "6372c368ff2fd2c5525d400ef1746ea8765617c0c0f701809933027d6d107f29",
            ),
            ("linux", "aarch64") => (
                "aarch64-unknown-linux-musl",
                "sculta-linux-aarch64-musl.tar.gz",
                "sculta-linux-aarch64-musl.sha256",
                "214a9b47ebfdcca1d7e2f16b012c8f73300663c81f85b783384d12f1ae4e532d",
            ),
            ("macos", "aarch64") => (
                "aarch64-apple-darwin",
                "sculta-macos-aarch64.tar.gz",
                "sculta-macos-aarch64.sha256",
                "5dad2c36edd2341759995ee164d1462e0f54d67aeedbf73d1cc2a4467e7ae554",
            ),
            ("macos", "x86_64") => (
                "x86_64-apple-darwin",
                "sculta-macos-x86_64.tar.gz",
                "sculta-macos-x86_64.sha256",
                "df10df3d161469af1540b35d14dcd3450871097845d17a4dda5904c4a93af9cc",
            ),
            ("windows", "x86_64") => (
                "x86_64-pc-windows-msvc",
                "sculta-windows-x86_64.zip",
                "sculta-windows-x86_64.sha256",
                "e3219806d314595138a8cba5ab9cbee6c8dc3f2d212ceaa5bbff75808eb30eea",
            ),
            _ => return Err(reject("Unsupported Sculta platform")),
        };
        let base = format!(
            "https://github.com/wrong-nebula/sculta/releases/download/{SCULTA_PINNED_VERSION}"
        );
        Ok(ScultaReleaseAsset {
            target_triple,
            archive_name,
            sha256_file_name,
            download_url: format!("{base}/{archive_name}"),
            sha256_url: format!("{base}/{sha256_file_name}"),
            pinned_sha256,
        })
    }
    /// Resolve the verified release for this host. Fail closed on unverified platforms.
    pub fn release_asset_for_current_platform(
        version: &str,
    ) -> Result<ScultaReleaseAsset, CodeFilmError> {
        Self::release_asset_for_target(std::env::consts::OS, std::env::consts::ARCH, version)
    }
    /// Require a unique checksum entry for the exact requested archive.
    pub fn verify_sha256_manifest(
        manifest_text: &str,
        archive_name: &str,
        actual_sha256_hex: &str,
    ) -> Result<String, CodeFilmError> {
        let mut matches = manifest_text.lines().filter_map(|line| {
            let mut fields = line.split_whitespace();
            let hash = fields.next()?;
            let name = fields.next()?;
            (name.strip_prefix('*').unwrap_or(name) == archive_name && fields.next().is_none())
                .then_some(hash)
        });
        let expected = matches
            .next()
            .ok_or_else(|| reject("Missing Sculta archive checksum"))?;
        if matches.next().is_some()
            || expected.len() != 64
            || !expected.bytes().all(|b| b.is_ascii_hexdigit())
            || !expected.eq_ignore_ascii_case(actual_sha256_hex)
        {
            return Err(reject("Invalid, duplicate or mismatched Sculta SHA-256"));
        }
        Ok(expected.to_ascii_lowercase())
    }
    /// Normalize one optional leading dot and restrict exports to native formats.
    pub fn validate_export_extension(ext: &str) -> Result<String, CodeFilmError> {
        let normalized = ext.strip_prefix('.').unwrap_or(ext).to_ascii_lowercase();
        if !SCULTA_ALLOWED_EXPORT_EXTS.contains(&normalized.as_str()) {
            return Err(reject(
                "Unsupported Sculta export extension (.blend disabled)",
            ));
        }
        Ok(normalized)
    }
    /// Validate a single asset directory component.
    pub fn validate_asset_slug(slug: &str) -> Result<String, CodeFilmError> {
        if !(1..=64).contains(&slug.len())
            || slug.starts_with('-')
            || !slug
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(reject("Invalid Sculta asset slug"));
        }
        Ok(slug.to_owned())
    }
}
fn parse_lint_findings(json: &Value) -> Vec<String> {
    json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let sev = item["severity"].as_str().unwrap_or("info");
            let code = item["code"].as_str().unwrap_or("FINDING");
            let part = item["part"].as_str().unwrap_or("");
            let msg = item["message"].as_str().unwrap_or("");
            if part.is_empty() {
                format!("[{sev}] {code}: {msg}")
            } else {
                format!("[{sev}] {code} ({part}): {msg}")
            }
        })
        .collect()
}

fn script_uses_anim_vars(script: &str) -> bool {
    for line in script.lines() {
        let code = line.split('#').next().unwrap_or("");
        for token in code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            if matches!(token, "t" | "frame") {
                return true;
            }
        }
    }
    false
}

fn prepend_anim_vars(script: &str, t: f64, frame: u32, fps: u32) -> String {
    let defines = |name: &str| {
        script.lines().any(|line| {
            let trimmed = line.split('#').next().unwrap_or("").trim();
            trimmed.strip_prefix(name).is_some_and(|rest| {
                rest.trim_start()
                    .strip_prefix('=')
                    .is_some_and(|after| !after.starts_with('='))
            })
        })
    };
    let mut header = String::new();
    if !defines("t") {
        let _ = writeln!(header, "t = {t:.6}");
    }
    if !defines("frame") {
        let _ = writeln!(header, "frame = {frame}");
    }
    if !defines("fps") {
        let _ = writeln!(header, "fps = {fps}");
    }
    if header.is_empty() {
        script.to_owned()
    } else {
        format!("{header}{script}")
    }
}

fn extract_scene_bounds(json: &Value) -> ([f64; 3], f64, bool) {
    let mut min_v = [f64::INFINITY; 3];
    let mut max_v = [f64::NEG_INFINITY; 3];
    if let Some(parts) = json["parts"].as_object() {
        for part in parts.values() {
            if let (Some(bmin), Some(bmax)) =
                (part["bbox_min"].as_array(), part["bbox_max"].as_array())
                && bmin.len() == 3
                && bmax.len() == 3
            {
                for i in 0..3 {
                    if let (Some(lo), Some(hi)) = (bmin[i].as_f64(), bmax[i].as_f64()) {
                        min_v[i] = min_v[i].min(lo);
                        max_v[i] = max_v[i].max(hi);
                    }
                }
            }
        }
    }
    if !min_v[0].is_finite() || !max_v[0].is_finite() {
        return ([0.0, 0.0, 0.0], 1.0, false);
    }
    let center = [
        f64::midpoint(min_v[0], max_v[0]),
        f64::midpoint(min_v[1], max_v[1]),
        f64::midpoint(min_v[2], max_v[2]),
    ];
    let dx = max_v[0] - min_v[0];
    let dy = max_v[1] - min_v[1];
    let dz = max_v[2] - min_v[2];
    let radius = (dx * dx + dy * dy + dz * dz).sqrt() * 0.5;
    (center, radius.max(1e-3), true)
}

fn compute_base_camera_distance(radius: f64, fov_y_degrees: f64, width: u32, height: u32) -> f64 {
    let vfov = fov_y_degrees.to_radians();
    let aspect = (f64::from(width) / f64::from(height.max(1))).max(0.1);
    let hfov = 2.0 * ((vfov * 0.5).tan() * aspect).atan();
    let limiting_fov = vfov.min(hfov);
    (radius / (limiting_fov * 0.5).sin()).max(radius * 1.8) * 1.05
}

#[allow(clippy::too_many_arguments)]
fn compute_camera_frame_json(
    motion: &str,
    u: f64,
    center: [f64; 3],
    base_dist: f64,
    elevation_deg: f64,
    width: u32,
    height: u32,
    fov_y_degrees: f64,
) -> String {
    let ease = u * u * (3.0 - 2.0 * u);
    let (az_deg, elev_deg, dist) = match motion {
        "orbit" => (-45.0 + 360.0 * u, elevation_deg, base_dist),
        "hero_arc" => (
            -55.0 + 95.0 * ease,
            (elevation_deg + 8.0 - 12.0 * ease).clamp(-60.0, 80.0),
            base_dist * (1.12 - 0.18 * ease),
        ),
        "dolly_in" => (-42.0 + 18.0 * ease, elevation_deg, base_dist * (1.42 - 0.52 * ease)),
        "elevate" => (
            -48.0 + 36.0 * ease,
            (6.0 + 42.0 * ease).clamp(-60.0, 80.0),
            base_dist * (1.08 - 0.08 * ease),
        ),
        _ => (-38.0, elevation_deg, base_dist),
    };
    let az = az_deg.to_radians();
    let el = elev_deg.to_radians();
    let horiz = dist * el.cos();
    let eye = [
        center[0] + horiz * az.cos(),
        center[1] + horiz * az.sin(),
        center[2] + dist * el.sin(),
    ];
    serde_json::json!({
        "eye": eye,
        "target": center,
        "up": [0.0, 0.0, 1.0],
        "width": width,
        "height": height,
        "fov_y_degrees": fov_y_degrees,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_formats_and_safe_slugs() {
        for ext in SCULTA_ALLOWED_EXPORT_EXTS {
            assert_eq!(ScultaAdapter::validate_export_extension(ext).unwrap(), *ext);
        }
        for bad in ["blend", ".BLEND", "xyz", "../glb"] {
            assert!(ScultaAdapter::validate_export_extension(bad).is_err());
        }
        for bad in ["", "..", "-", "-demo", "a/b", "a\\b", "a b", &"a".repeat(65)] {
            assert!(ScultaAdapter::validate_asset_slug(bad).is_err());
        }
        assert!(ScultaAdapter::validate_asset_slug("A-b_1").is_ok());
    }
    #[test]
    fn prepend_anim_vars_ignores_equality_and_respects_assignment() {
        let cmp_script = "t == 0\nframe == 1\nbox(1, 1, 1)";
        let injected = prepend_anim_vars(cmp_script, 0.25, 7, 30);
        assert!(injected.contains("t = 0.250000\n"), "{injected}");
        assert!(injected.contains("frame = 7\n"), "{injected}");
        assert!(injected.contains("fps = 30\n"), "{injected}");

        let assigned_script = "t = 0.5\nframe = 2\nbox(1, 1, 1)";
        let kept = prepend_anim_vars(assigned_script, 0.25, 7, 30);
        assert!(!kept.contains("t = 0.250000\n"), "{kept}");
        assert!(!kept.contains("frame = 7\n"), "{kept}");
        assert!(kept.contains("fps = 30\n"), "{kept}");
    }
    #[test]
    fn exact_manifest_line() {
        let hash = "a".repeat(64);
        let other = "b".repeat(64);
        let manifest = format!(
            "{other}  sculta-server.tar.gz\n{hash}  sculta.tar.gz\n{other} *sculta-sandbox.zip"
        );
        let verify = |name, actual| ScultaAdapter::verify_sha256_manifest(&manifest, name, actual);
        assert_eq!(verify("sculta.tar.gz", &hash).unwrap(), hash);
        assert!(verify("sculta.tar.gz", &other).is_err());
        assert!(verify("server.tar.gz", &other).is_err());
        assert!(verify("missing", &hash).is_err());
    }
    #[test]
    fn confined_inputs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let adapter = ScultaAdapter::default();
        let mut opts = ScultaEvalOptions {
            asset_slug: "../bad".into(),
            ..Default::default()
        };
        assert!(matches!(
            adapter.eval_script(root, "box(1,1,1)", &opts),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        opts.asset_slug = "test".into();
        assert!(
            adapter
                .eval_script(root, "   \n", &opts)
                .is_err()
        );
        assert!(
            adapter
                .eval_script(root, "load(\"a.BLEND\")", &opts)
                .is_err()
        );
        fs::write(root.join("bad.py"), "print(1)\n").unwrap();
        assert!(
            adapter
                .inspect_mesh(root, Path::new("bad.py"), None)
                .is_err()
        );
        fs::write(root.join("empty.glb"), b"").unwrap();
        assert!(
            adapter
                .inspect_mesh(root, Path::new("../x.glb"), None)
                .is_err()
        );
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), root.join("work")).unwrap();
            assert!(adapter.eval_script(root, "box(1,1,1)", &opts).is_err());
            assert!(!outside.path().join("3d").exists());
        }
    }
    #[cfg(unix)]
    #[test]
    fn timeout_terminates_child_with_open_pipes() {
        let mut cmd = sanitized_command("/bin/sh", Path::new("."));
        let start = std::time::Instant::now();
        let err = run(cmd.args(["-c", "sleep 10 & wait"]), 1).unwrap_err();
        assert!(err.to_string().contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn release_pin_all_supported_platforms_and_crlf_manifest() {
        for (os, arch, expected_archive) in [
            ("linux", "x86_64", "sculta-linux-x86_64-musl.tar.gz"),
            ("linux", "aarch64", "sculta-linux-aarch64-musl.tar.gz"),
            ("macos", "aarch64", "sculta-macos-aarch64.tar.gz"),
            ("macos", "x86_64", "sculta-macos-x86_64.tar.gz"),
            ("windows", "x86_64", "sculta-windows-x86_64.zip"),
        ] {
            let asset =
                ScultaAdapter::release_asset_for_target(os, arch, SCULTA_PINNED_VERSION).unwrap();
            assert_eq!(asset.archive_name, expected_archive);
            assert!(
                asset
                    .download_url
                    .ends_with(&format!("/v0.4.7/{expected_archive}"))
            );
            assert!(asset.sha256_url.ends_with(".sha256"));
            let pin = asset.pinned_sha256;
            assert_eq!(pin.len(), 64);
            let crlf_manifest = format!(
                "{}  other.zip\r\n{pin}  {expected_archive}\r\n",
                "0".repeat(64)
            );
            assert_eq!(
                ScultaAdapter::verify_sha256_manifest(&crlf_manifest, expected_archive, pin)
                    .unwrap(),
                pin
            );
        }
        assert!(ScultaAdapter::release_asset_for_target("linux", "x86_64", "latest").is_err());
        assert!(ScultaAdapter::release_asset_for_target("freebsd", "x86_64", "v0.4.7").is_err());
    }

    #[test]
    fn portrait_camera_framing_uses_horizontal_fov_and_missing_bounds_warns() {
        let landscape = compute_base_camera_distance(1.0, 35.0, 1280, 720);
        let portrait = compute_base_camera_distance(1.0, 35.0, 608, 1080);
        assert!(
            portrait > landscape * 1.5,
            "portrait={portrait} should step back farther than landscape={landscape}"
        );
        let (_, radius, found) = extract_scene_bounds(&serde_json::json!({"ok": true}));
        assert!(!found);
        assert!((radius - 1.0).abs() < f64::EPSILON);
    }

    #[cfg(unix)]
    #[test]
    fn render_video_enforces_global_deadline_and_cancels_workers() {
        use std::os::unix::fs::PermissionsExt as _;
        if !ffmpeg_has_libx264() {
            eprintln!("FFmpeg libx264 unavailable, skipping mock render_video deadline test");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mock_bin = root.join("mock-sculta.sh");
        let script_body = r#"#!/bin/sh
cmd="$1"
shift
if [ "$cmd" = "eval" ]; then
  out=""
  render=""
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --out) out="$2"; shift 2 ;;
      --render) render="$2"; shift 2 ;;
      *) shift ;;
    esac
  done
  [ -n "$out" ] && printf 'glb' > "$out"
  [ -n "$render" ] && printf 'png' > "$render"
  printf '{"ok":true,"parts":{"p":{"bbox_min":[0,0,0],"bbox_max":[1,1,1]}}}\n'
  exit 0
fi
if [ "$cmd" = "render" ]; then
  sleep 2
  out=""
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --out) out="$2"; shift 2 ;;
      *) shift ;;
    esac
  done
  [ -n "$out" ] && printf 'png' > "$out"
  exit 0
fi
exit 1
"#;
        fs::write(&mock_bin, script_body).unwrap();
        fs::set_permissions(&mock_bin, fs::Permissions::from_mode(0o755)).unwrap();

        let adapter = ScultaAdapter::with_binaries(Some(mock_bin), None, root.to_path_buf());
        let opts = ScultaVideoOptions {
            asset_slug: "deadline-test".into(),
            duration_secs: 2.0,
            fps: 12,
            width: 320,
            height: 256,
            timeout_secs: 3,
            ..Default::default()
        };
        let start = Instant::now();
        let err = adapter
            .render_video(root, "box(1, 1, 1)", &opts)
            .unwrap_err();
        let elapsed = start.elapsed();
        assert!(
            err.to_string().contains("timed out"),
            "expected timeout error, got: {err}"
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "render_video must respect 3s total deadline; took {elapsed:?}"
        );
        let leftover = fs::read_dir(root.join("work/3d/deadline-test"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".sculta-"))
            .count();
        assert_eq!(leftover, 0);
    }

    #[test]
    fn installed_sculta() {
        let a = ScultaAdapter::default();
        if a.sculta_bin.is_none() {
            eprintln!("Sculta unavailable, skipping installed CLI checks");
            return;
        }
        let report = a.doctor();
        eprintln!(
            "Sculta CLI {:?} version {:?}",
            report.sculta_bin, report.version
        );
        assert!(report.ready, "{report:?}");
        assert_eq!(report.version.as_deref(), Some("0.4.7"));
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let script = "box(4,2,0.4) | cut(cyl(0.5,1))";
        assert!(a.spec(None, false).unwrap().contains("box("));
        let lint = a.lint_script(root, script, None, Some("general")).unwrap();
        assert!(lint.ok && lint.clean && lint.findings.is_empty(), "{lint:?}");
        let overlap = "a = box(10, 10, 10)\nb = box(10, 10, 10) | move(2, 0, 0)";
        let dirty = a
            .lint_script(root, overlap, None, Some("mechanical"))
            .unwrap();
        assert!(dirty.ok && !dirty.clean, "{dirty:?}");
        assert!(
            dirty
                .findings
                .iter()
                .any(|f| f.contains("PART_INTERSECTION")),
            "{dirty:?}"
        );
        let mut opts = ScultaEvalOptions {
            asset_slug: "fixture".into(),
            draw_blueprint: true,
            ..Default::default()
        };
        let eval = a.eval_script(root, script, &opts).unwrap();
        assert!(eval.ok, "{eval:?}");
        assert_eq!(
            fs::read_to_string(root.join("work/3d/fixture/script.sculta")).unwrap(),
            script
        );
        assert!(
            fs::read(eval.preview_png_path.unwrap())
                .unwrap()
                .starts_with(b"\x89PNG")
        );
        assert!(
            fs::read_to_string(eval.blueprint_svg_path.unwrap())
                .unwrap()
                .contains("<svg")
        );
        let facts = a
            .inspect_mesh(root, &eval.mesh_path.unwrap(), None)
            .unwrap();
        assert!(facts.ok && facts.watertight, "{facts:?}");
        assert_eq!(facts.non_manifold_edges, 0);
        fs::write(
            root.join("open.obj"),
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
        )
        .unwrap();
        let open = "load(\"open.obj\")";
        assert!(!a.eval_script(root, open, &opts).unwrap().ok);
        opts.allow_project_imports = true;
        let bad = a.eval_script(root, open, &opts).unwrap();
        assert_eq!(bad.exit_code, 3, "{bad:?}");
        assert!(bad.strict_failed && !bad.ok && bad.mesh_path.is_none());
        // Regression M2: failed strict eval must preserve the prior good script.sculta
        // and leave zero temporary `.sculta-*` staging directories behind.
        assert_eq!(
            fs::read_to_string(root.join("work/3d/fixture/script.sculta")).unwrap(),
            script
        );
        let leftover_stages = fs::read_dir(root.join("work/3d/fixture"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".sculta-"))
            .count();
        assert_eq!(leftover_stages, 0);
        // Empty .glb must fail inspect cleanly (non-zero ok=false).
        fs::write(root.join("empty.glb"), b"").unwrap();
        let empty_insp = a
            .inspect_mesh(root, Path::new("empty.glb"), None)
            .unwrap();
        assert!(!empty_insp.ok, "{empty_insp:?}");
        // Regression L2: out-of-bounds render_size must be rejected before spawning.
        let mut zero_size = opts.clone();
        zero_size.render_size = Some(0);
        assert!(a.eval_script(root, script, &zero_size).is_err());

        // End-to-end parametric animated 3D video render (camera arc + rotating part -> H.264 MP4).
        let vopts = ScultaVideoOptions {
            asset_slug: "spin-demo".into(),
            camera_motion: "hero_arc".into(),
            duration_secs: 0.5,
            fps: 12,
            width: 320,
            height: 256,
            ..Default::default()
        };
        let anim_script = "part = box(2, 1, 0.5) | rot(0, 0, 90 * t)";
        let vres = a.render_video(root, anim_script, &vopts).unwrap();
        assert!(vres.ok, "{vres:?}");
        assert_eq!(vres.frame_count, 6);
        assert!(vres.video_path.as_ref().is_some_and(|p| p.is_file()));
        assert!(vres.mesh_path.as_ref().is_some_and(|p| p.is_file()));
        assert!(vres.preview_png_path.as_ref().is_some_and(|p| p.is_file()));

        // Re-running with export_glb=false must clear any stale scene.glb in the same asset dir.
        let mut no_glb_opts = vopts.clone();
        no_glb_opts.export_glb = false;
        let vres2 = a.render_video(root, anim_script, &no_glb_opts).unwrap();
        assert!(vres2.ok && vres2.mesh_path.is_none(), "{vres2:?}");
        assert!(!root.join("work/3d/spin-demo/scene.glb").exists());

        // Security invariant: allow_project_imports must reject in-project symlinks escaping root.
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            let secret_obj = outside.path().join("outside.obj");
            fs::write(&secret_obj, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
            std::os::unix::fs::symlink(&secret_obj, root.join("sym_escape.obj")).unwrap();
            let sym_eval = a
                .eval_script(root, "load(\"sym_escape.obj\")", &opts)
                .unwrap();
            assert!(!sym_eval.ok, "symlink escape must be rejected: {sym_eval:?}");
        }
    }
}
