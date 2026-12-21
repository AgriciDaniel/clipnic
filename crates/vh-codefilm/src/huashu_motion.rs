//! Managed `huashu-motion` (`om.js`) Rust adapter for HTML + GSAP launch films, motion graphics,
//! and transparent alpha overlays.
//!
//! All `om.js` invocations execute with stripped environment variables (`sanitized_command`),
//! fixed argv arrays, bounded timeouts, workspace-local `OM_HOME=<project>/.om`, Linux `SwiftShader`
//! fallback, non-MIT bean Huashu asset exclusion checks, and opt-in-only cloud script guards.

use crate::huashu::{
    DEFAULT_EXECUTION_TIMEOUT, DEFAULT_QA_TIMEOUT, DEFAULT_RENDER_TIMEOUT, HuashuCommandOutput,
    MAX_ASSET_CONTENT_SCAN_BYTES, confine_project_path, is_broad_sensitive_root,
    normalize_lexical_path, read_file_strict_bounded_lossy, reject_ancestor_symlinks,
    resolve_data_subpath, resolve_node_bin, resolve_playwright_browsers_path, run_bounded_output,
    validate_cloud_script_guard, validate_non_negative_finite_f64, validate_safe_token,
};
use crate::sandbox::{
    OfflineBwrapConfig, find_in_path, offline_bwrap_command_with_bin,
    runtime_prefixes_for_binary,
};
use crate::CodeFilmError;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const DOCTOR_TIMEOUT: Duration = Duration::from_secs(30);
const DIRECT_CHROME_REL: &str = ".local/opt/chrome-stable/opt/google/chrome/chrome";
const WRAPPER_CHROME_REL: &str = ".local/bin/google-chrome";
const SYSTEM_CHROME_PATHS: &[&str] = &[
    "/usr/bin/chromium",
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/usr/bin/chromium-browser",
];
const MAX_MOTION_SCAN_DEPTH: usize = 32;

/// Path and source markers blocked under the non-MIT demo asset exclusion policy.
pub const NON_MIT_EXCLUSIONS: &[&str] = &[
    "rig_huashu.js",
    "bean_huashu",
    "toon.bean",
    "assets/characters/",
    "demos/_shared/hero",
    "demos/long_scroll/frames",
    "strokes.js",
];

/// Health report for the managed `huashu-motion` engine and Node/Chromium runtime.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuMotionDoctorReport {
    pub ready: bool,
    pub engine_root: PathBuf,
    pub engine_present: bool,
    pub node_available: bool,
    pub chromium_cache_present: bool,
    pub om_doctor_output: Option<HuashuCommandOutput>,
    pub notes: Vec<String>,
}

/// Options for `om render`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuMotionRenderOptions {
    pub format: Option<String>,
    pub fps: Option<u32>,
    pub out_rel: Option<PathBuf>,
    pub transparent: bool,
    pub silent: bool,
    pub software: bool,
}

impl Default for HuashuMotionRenderOptions {
    fn default() -> Self {
        Self {
            format: None,
            fps: None,
            out_rel: None,
            transparent: false,
            silent: false,
            software: cfg!(target_os = "linux"),
        }
    }
}

/// Options for `om sound`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HuashuMotionSoundOptions {
    pub list: bool,
    pub off: bool,
    pub music_rel: Option<PathBuf>,
    pub start_sec: Option<f64>,
    pub bpm: Option<u32>,
}

/// Managed adapter wrapping `node <engine_root>/cli/om.js`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuMotionAdapter {
    pub engine_root: PathBuf,
    pub chromium_cache_dir: PathBuf,
    pub node_bin: Option<PathBuf>,
}

impl Default for HuashuMotionAdapter {
    fn default() -> Self {
        Self {
            engine_root: resolve_data_subpath("engines/huashu-motion"),
            chromium_cache_dir: resolve_playwright_browsers_path(),
            node_bin: resolve_node_bin(),
        }
    }
}

impl HuashuMotionAdapter {
    /// Creates a `HuashuMotionAdapter` with explicit paths for tests or custom installs.
    pub fn with_paths(
        engine_root: PathBuf,
        chromium_cache_dir: PathBuf,
        node_bin: Option<PathBuf>,
    ) -> Self {
        Self {
            engine_root,
            chromium_cache_dir,
            node_bin,
        }
    }

    fn om_cli_path(&self) -> PathBuf {
        self.engine_root.join("cli").join("om.js")
    }

    /// Inspects `huashu-motion` engine availability, Node runtime, Chromium cache, and runs
    /// `node <engine>/cli/om.js doctor` when available.
    pub fn doctor(&self) -> HuashuMotionDoctorReport {
        let om_cli = self.om_cli_path();
        let engine_present = self.engine_root.is_dir() && om_cli.is_file();
        let node_available = self.node_bin.as_ref().is_some_and(|p| p.is_file());
        let chromium_cache_present =
            self.chromium_cache_dir.is_dir() || self.resolve_chrome_binary().is_some();

        let mut notes = Vec::new();
        if !self.engine_root.is_dir() {
            notes.push(format!(
                "huashu-motion engine directory missing at {}",
                self.engine_root.display()
            ));
        } else if !om_cli.is_file() {
            notes.push(format!(
                "huashu-motion CLI entrypoint missing at {}",
                om_cli.display()
            ));
        }
        if !node_available {
            notes.push("Node.js binary not found in PATH or standard system locations.".to_owned());
        }
        if !chromium_cache_present {
            notes.push(format!(
                "Chromium/Playwright cache missing at {}",
                self.chromium_cache_dir.display()
            ));
        }

        let om_doctor_output = if engine_present && node_available {
            let workdir = &self.engine_root;
            match self.build_om_command(workdir, None, &["doctor".to_owned()]) {
                Ok(mut cmd) => match run_bounded_output(&mut cmd, DOCTOR_TIMEOUT, "om doctor") {
                    Ok(out) => {
                        if !out.ok {
                            notes.push(format!("om doctor exited with code {}", out.exit_code));
                        }
                        Some(out)
                    }
                    Err(err) => {
                        notes.push(format!("om doctor execution error: {err}"));
                        None
                    }
                },
                Err(err) => {
                    notes.push(format!("failed to construct om doctor command: {err}"));
                    None
                }
            }
        } else {
            None
        };

        let doctor_ok = om_doctor_output.as_ref().is_some_and(|o| o.ok);
        let ready = engine_present && node_available && chromium_cache_present && doctor_ok;
        if ready {
            notes.push("huashu-motion engine, Node runtime, and browser renderer are ready.".to_owned());
        }

        HuashuMotionDoctorReport {
            ready,
            engine_root: self.engine_root.clone(),
            engine_present,
            node_available,
            chromium_cache_present,
            om_doctor_output,
            notes,
        }
    }

    /// Hard-blocks cloud scripts (`tts-doubao.mjs`, `ai-review-video.py`, `koubo.py`) unless
    /// `allow_cloud_opt_in` is explicitly true.
    pub fn guard_cloud_script(
        &self,
        script_name: &str,
        allow_cloud_opt_in: bool,
    ) -> Result<(), CodeFilmError> {
        validate_cloud_script_guard(script_name, allow_cloud_opt_in)
    }

    /// Lists starter templates (`om templates --json`).
    pub fn templates(&self) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = vec!["templates".to_owned(), "--json".to_owned()];
        let mut cmd = self.build_om_command(&self.engine_root, None, &args)?;
        run_bounded_output(&mut cmd, DOCTOR_TIMEOUT, "om templates")
    }

    /// Builds argv for `om new <dir> [--template NAME]`.
    pub fn build_new_args(
        &self,
        project_root: &Path,
        target_dir_rel: &Path,
        template: Option<&str>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let target_dir = confine_project_path(project_root, target_dir_rel)?;
        let mut args = vec![
            "new".to_owned(),
            target_dir.to_string_lossy().into_owned(),
        ];
        if let Some(tpl) = template {
            validate_safe_token(tpl, "template")?;
            args.push("--template".to_owned());
            args.push(tpl.to_owned());
        }
        Ok(args)
    }

    /// Scaffolds a new `huashu-motion` project (`om new`) and enforces `data-om-signature="off"`
    /// on the generated `index.html` unless `enable_signature` is true.
    pub fn new_project(
        &self,
        project_root: &Path,
        target_dir_rel: &Path,
        template: Option<&str>,
        enable_signature: bool,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let target_dir = confine_project_path(project_root, target_dir_rel)?;
        let args = self.build_new_args(project_root, target_dir_rel, template)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        let out = run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "om new")?;
        if out.ok && !enable_signature {
            let index_html = target_dir.join("index.html");
            if index_html.is_file() {
                ensure_signature_off(&index_html)?;
            }
        }
        Ok(out)
    }

    /// Builds argv for `om still <target> [--at CSV] [--out PATH]`.
    pub fn build_still_args(
        &self,
        project_root: &Path,
        target_rel: &Path,
        at_csv: Option<&str>,
        out_rel: Option<&Path>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let target = confine_project_path(project_root, target_rel)?;
        let mut args = vec![
            "still".to_owned(),
            target.to_string_lossy().into_owned(),
        ];
        if let Some(at) = at_csv {
            let clean = validate_at_csv(at)?;
            args.push("--at".to_owned());
            args.push(clean);
        }
        if let Some(out) = out_rel {
            let out_path = confine_project_path(project_root, out)?;
            args.push("--out".to_owned());
            args.push(out_path.to_string_lossy().into_owned());
        }
        Ok(args)
    }

    /// Captures treatment or keyframe stills (`om still`).
    pub fn still(
        &self,
        project_root: &Path,
        target_rel: &Path,
        at_csv: Option<&str>,
        out_rel: Option<&Path>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let target = confine_project_path(project_root, target_rel)?;
        validate_motion_target_in_project(project_root, &target)?;
        if let Some(out) = out_rel {
            let out_path = confine_project_path(project_root, out)?;
            validate_motion_target_in_project(project_root, &out_path)?;
        }
        let args = self.build_still_args(project_root, target_rel, at_csv, out_rel)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "om still")
    }

    /// Builds argv for `om swatch [directions.md] [--out PATH]`.
    pub fn build_swatch_args(
        &self,
        project_root: &Path,
        directions_md_rel: Option<&Path>,
        out_rel: Option<&Path>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let mut args = vec!["swatch".to_owned()];
        if let Some(dir_md) = directions_md_rel {
            let md = confine_project_path(project_root, dir_md)?;
            args.push(md.to_string_lossy().into_owned());
        }
        if let Some(out) = out_rel {
            let out_path = confine_project_path(project_root, out)?;
            args.push("--out".to_owned());
            args.push(out_path.to_string_lossy().into_owned());
        }
        Ok(args)
    }

    /// Renders a direction palette swatch PNG (`om swatch`).
    pub fn swatch(
        &self,
        project_root: &Path,
        directions_md_rel: Option<&Path>,
        out_rel: Option<&Path>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        match directions_md_rel {
            Some(dir_md) => {
                let md = confine_project_path(project_root, dir_md)?;
                validate_motion_target_in_project(project_root, &md)?;
            }
            None => {
                validate_motion_target_in_project(project_root, project_root)?;
            }
        }
        if let Some(out) = out_rel {
            let out_path = confine_project_path(project_root, out)?;
            validate_motion_target_in_project(project_root, &out_path)?;
        }
        let args = self.build_swatch_args(project_root, directions_md_rel, out_rel)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "om swatch")
    }

    /// Builds argv for `om check [dir] [--samples N] [--source] --json`.
    pub fn build_check_args(
        &self,
        project_root: &Path,
        dir_rel: &Path,
        samples: Option<u32>,
        source_only: bool,
    ) -> Result<Vec<String>, CodeFilmError> {
        let dir = confine_project_path(project_root, dir_rel)?;
        let mut args = vec![
            "check".to_owned(),
            dir.to_string_lossy().into_owned(),
        ];
        if let Some(n) = samples {
            args.push("--samples".to_owned());
            args.push(n.to_string());
        }
        if source_only {
            args.push("--source".to_owned());
        }
        args.push("--json".to_owned());
        Ok(args)
    }

    /// Validates a motion project against non-MIT exclusions and runs `om check --json`.
    pub fn check(
        &self,
        project_root: &Path,
        dir_rel: &Path,
        samples: Option<u32>,
        source_only: bool,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let dir = confine_project_path(project_root, dir_rel)?;
        validate_motion_target_in_project(project_root, &dir)?;
        let args = self.build_check_args(project_root, dir_rel, samples, source_only)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_EXECUTION_TIMEOUT, "om check")
    }

    /// Builds argv for `om qa [target] [--loop] [--sheet [fps]] --json`.
    pub fn build_qa_args(
        &self,
        project_root: &Path,
        target_rel: &Path,
        check_loop: bool,
        sheet_fps: Option<u32>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let target = confine_project_path(project_root, target_rel)?;
        let mut args = vec![
            "qa".to_owned(),
            target.to_string_lossy().into_owned(),
        ];
        if check_loop {
            args.push("--loop".to_owned());
        }
        if let Some(fps) = sheet_fps {
            args.push("--sheet".to_owned());
            args.push(fps.to_string());
        }
        args.push("--json".to_owned());
        Ok(args)
    }

    /// Runs `om qa --json` on a rendered video or project directory.
    pub fn qa(
        &self,
        project_root: &Path,
        target_rel: &Path,
        check_loop: bool,
        sheet_fps: Option<u32>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let target = confine_project_path(project_root, target_rel)?;
        validate_motion_target_in_project(project_root, &target)?;
        let args = self.build_qa_args(project_root, target_rel, check_loop, sheet_fps)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_EXECUTION_TIMEOUT, "om qa")
    }

    /// Builds argv for `om render [dir] [--format ...] [--fps N] [--out PATH] [--transparent] [--silent] [--software]`.
    pub fn build_render_args(
        &self,
        project_root: &Path,
        dir_rel: &Path,
        opts: &HuashuMotionRenderOptions,
    ) -> Result<Vec<String>, CodeFilmError> {
        let dir = confine_project_path(project_root, dir_rel)?;
        let mut args = vec![
            "render".to_owned(),
            dir.to_string_lossy().into_owned(),
        ];
        if let Some(fmt) = opts.format.as_deref() {
            if !matches!(fmt, "mp4" | "mov" | "webm" | "gif") {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "unsupported huashu-motion render format (expected mp4|mov|webm|gif): {fmt}"
                )));
            }
            args.push("--format".to_owned());
            args.push(fmt.to_owned());
        }
        if let Some(fps) = opts.fps {
            args.push("--fps".to_owned());
            args.push(fps.to_string());
        }
        if let Some(out) = opts.out_rel.as_deref() {
            let out_path = confine_project_path(project_root, out)?;
            args.push("--out".to_owned());
            args.push(out_path.to_string_lossy().into_owned());
        }
        if opts.transparent {
            args.push("--transparent".to_owned());
        }
        if opts.silent {
            args.push("--silent".to_owned());
        }
        if opts.software {
            args.push("--software".to_owned());
        }
        Ok(args)
    }

    /// Validates non-MIT exclusions on `dir_rel` and runs `om render` with workspace-local
    /// `OM_HOME` and bounded timeout.
    pub fn render(
        &self,
        project_root: &Path,
        dir_rel: &Path,
        opts: &HuashuMotionRenderOptions,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let dir = confine_project_path(project_root, dir_rel)?;
        validate_motion_target_in_project(project_root, &dir)?;
        if let Some(out) = opts.out_rel.as_deref() {
            let out_path = confine_project_path(project_root, out)?;
            validate_motion_target_in_project(project_root, &out_path)?;
        }
        let args = self.build_render_args(project_root, dir_rel, opts)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_RENDER_TIMEOUT, "om render")
    }

    /// Lists locally available music tracks (`om music list --json`).
    pub fn music_list(&self, project_root: &Path) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = vec![
            "music".to_owned(),
            "list".to_owned(),
            "--json".to_owned(),
        ];
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DOCTOR_TIMEOUT, "om music list")
    }

    /// Copies a local track ID into a project (`om music use <id> <dir>`).
    pub fn music_use(
        &self,
        project_root: &Path,
        track_id: &str,
        dir_rel: &Path,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        validate_safe_token(track_id, "track_id")?;
        let dir = confine_project_path(project_root, dir_rel)?;
        validate_motion_target_in_project(project_root, &dir)?;
        let args = vec![
            "music".to_owned(),
            "use".to_owned(),
            track_id.to_owned(),
            dir.to_string_lossy().into_owned(),
        ];
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "om music use")
    }

    /// Builds argv for `om beats <target> [--plot PATH] [--bpm N] --json`.
    pub fn build_beats_args(
        &self,
        project_root: &Path,
        target_rel: &Path,
        plot_rel: Option<&Path>,
        bpm: Option<u32>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let target = confine_project_path(project_root, target_rel)?;
        let mut args = vec![
            "beats".to_owned(),
            target.to_string_lossy().into_owned(),
        ];
        if let Some(plot) = plot_rel {
            let plot_path = confine_project_path(project_root, plot)?;
            args.push("--plot".to_owned());
            args.push(plot_path.to_string_lossy().into_owned());
        }
        if let Some(b) = bpm {
            args.push("--bpm".to_owned());
            args.push(b.to_string());
        }
        args.push("--json".to_owned());
        Ok(args)
    }

    /// Analyzes music beats (`om beats --json`).
    pub fn beats(
        &self,
        project_root: &Path,
        target_rel: &Path,
        plot_rel: Option<&Path>,
        bpm: Option<u32>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let target = confine_project_path(project_root, target_rel)?;
        validate_motion_target_in_project(project_root, &target)?;
        if let Some(plot) = plot_rel {
            let plot_path = confine_project_path(project_root, plot)?;
            validate_motion_target_in_project(project_root, &plot_path)?;
        }
        let args = self.build_beats_args(project_root, target_rel, plot_rel, bpm)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "om beats")
    }

    /// Builds argv for `om sound [dir] [--list|--off|--music PATH] [--start F] [--bpm N]`.
    pub fn build_sound_args(
        &self,
        project_root: &Path,
        dir_rel: &Path,
        opts: &HuashuMotionSoundOptions,
    ) -> Result<Vec<String>, CodeFilmError> {
        let mut args = vec!["sound".to_owned()];
        if opts.list {
            args.push("--list".to_owned());
            return Ok(args);
        }
        let dir = confine_project_path(project_root, dir_rel)?;
        args.push(dir.to_string_lossy().into_owned());
        if opts.off {
            args.push("--off".to_owned());
        }
        if let Some(music) = opts.music_rel.as_deref() {
            let music_path = confine_project_path(project_root, music)?;
            args.push("--music".to_owned());
            args.push(music_path.to_string_lossy().into_owned());
        }
        if let Some(start) = opts.start_sec {
            validate_non_negative_finite_f64(start, "start_sec")?;
            args.push("--start".to_owned());
            args.push(format!("{start}"));
        }
        if let Some(bpm) = opts.bpm {
            args.push("--bpm".to_owned());
            args.push(bpm.to_string());
        }
        Ok(args)
    }

    /// Synthesizes or configures project sound (`om sound`).
    pub fn sound(
        &self,
        project_root: &Path,
        dir_rel: &Path,
        opts: &HuashuMotionSoundOptions,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        if !opts.list {
            let dir = confine_project_path(project_root, dir_rel)?;
            validate_motion_target_in_project(project_root, &dir)?;
            if let Some(music) = opts.music_rel.as_deref() {
                let music_path = confine_project_path(project_root, music)?;
                validate_motion_target_in_project(project_root, &music_path)?;
            }
        }
        let args = self.build_sound_args(project_root, dir_rel, opts)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_EXECUTION_TIMEOUT, "om sound")
    }

    /// Builds argv for `om share [dir] [--from F] [--to F] [--video PATH]`.
    pub fn build_share_args(
        &self,
        project_root: &Path,
        dir_rel: &Path,
        from_sec: Option<f64>,
        to_sec: Option<f64>,
        video_rel: Option<&Path>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let dir = confine_project_path(project_root, dir_rel)?;
        let mut args = vec![
            "share".to_owned(),
            dir.to_string_lossy().into_owned(),
        ];
        if let Some(from) = from_sec {
            validate_non_negative_finite_f64(from, "from_sec")?;
            args.push("--from".to_owned());
            args.push(format!("{from}"));
        }
        if let Some(to) = to_sec {
            validate_non_negative_finite_f64(to, "to_sec")?;
            args.push("--to".to_owned());
            args.push(format!("{to}"));
        }
        if let Some(video) = video_rel {
            let video_path = confine_project_path(project_root, video)?;
            args.push("--video".to_owned());
            args.push(video_path.to_string_lossy().into_owned());
        }
        Ok(args)
    }

    /// Generates a shareable GIF and summary (`om share`).
    pub fn share(
        &self,
        project_root: &Path,
        dir_rel: &Path,
        from_sec: Option<f64>,
        to_sec: Option<f64>,
        video_rel: Option<&Path>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let dir = confine_project_path(project_root, dir_rel)?;
        validate_motion_target_in_project(project_root, &dir)?;
        if let Some(video) = video_rel {
            let video_path = confine_project_path(project_root, video)?;
            validate_motion_target_in_project(project_root, &video_path)?;
        }
        let args = self.build_share_args(project_root, dir_rel, from_sec, to_sec, video_rel)?;
        let mut cmd = self.build_om_command(project_root, Some(project_root), &args)?;
        run_bounded_output(&mut cmd, DEFAULT_EXECUTION_TIMEOUT, "om share")
    }

    /// Resolves the local Chrome/Chromium executable for `huashu-motion`, strictly preferring the
    /// direct `~/.local/opt/chrome-stable/opt/google/chrome/chrome` binary ahead of the
    /// `~/.local/bin/google-chrome` wrapper so confined temp `HOME` sandboxes never fail when a
    /// wrapper script expands `$HOME`.
    pub fn resolve_chrome_binary(&self) -> Option<PathBuf> {
        let override_bin = vh_core::compat::var("CLIPNIC_CHROME_BIN")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from);
        let home_dir = std::env::var_os("HOME").map(PathBuf::from);
        let sys_paths: Vec<&Path> = SYSTEM_CHROME_PATHS.iter().map(Path::new).collect();
        resolve_chrome_binary_with_roots(
            override_bin.as_deref(),
            home_dir.as_deref(),
            &sys_paths,
            Some(self.chromium_cache_dir.as_path()),
        )
    }

    /// Constructs an offline sandboxed (`bwrap --unshare-net`; refused without bwrap)
    /// `node <engine>/cli/om.js <args...>` command enforcing workspace-local
    /// `OM_HOME=<project_root>/.om`, confined temp `HOME`, and Linux `SwiftShader` rendering.
    pub fn build_om_command(
        &self,
        workdir: &Path,
        project_root: Option<&Path>,
        om_args: &[String],
    ) -> Result<Command, CodeFilmError> {
        let bwrap = resolve_bwrap_bin();
        let chrome = self.resolve_chrome_binary();
        self.build_om_command_with_runtime(
            workdir,
            project_root,
            om_args,
            bwrap.as_deref(),
            chrome.as_deref(),
        )
    }

    fn build_om_command_with_runtime(
        &self,
        workdir: &Path,
        project_root: Option<&Path>,
        om_args: &[String],
        bwrap_bin: Option<&Path>,
        chrome_bin: Option<&Path>,
    ) -> Result<Command, CodeFilmError> {
        let node = self.node_bin.as_ref().ok_or_else(|| {
            CodeFilmError::SandboxRejected("node binary not available for huashu-motion".to_owned())
        })?;
        let resolved_node = std::fs::canonicalize(node).unwrap_or_else(|_| node.clone());
        let node_str = resolved_node.to_str().ok_or_else(|| {
            CodeFilmError::SandboxRejected(format!(
                "non-UTF-8 node path rejected: {}",
                resolved_node.display()
            ))
        })?;
        let om_cli = self.om_cli_path();
        let resolved_om_cli = std::fs::canonicalize(&om_cli).unwrap_or(om_cli);

        let om_home = match project_root {
            Some(root) => {
                let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
                canon_root.join(".om")
            }
            None => std::env::temp_dir().join("vh-om-ro"),
        };

        let mut extra_env = vec![
            ("OM_HOME".to_owned(), om_home.to_string_lossy().into_owned()),
            (
                "OM_MUSIC".to_owned(),
                om_home.join("music").to_string_lossy().into_owned(),
            ),
            (
                "OM_SAMPLES".to_owned(),
                om_home.join("samples").to_string_lossy().into_owned(),
            ),
            ("OM_SOFTWARE".to_owned(), "1".to_owned()),
            ("LIBGL_ALWAYS_SOFTWARE".to_owned(), "1".to_owned()),
        ];

        // M1: project code never runs without the bubblewrap sandbox. Inside `bwrap`,
        // `HOME` and `XDG_CACHE_HOME` live on a private tmpfs.
        if bwrap_bin.is_none() {
            return Err(CodeFilmError::SandboxRejected(
                crate::sandbox::BWRAP_MISSING.to_owned(),
            ));
        }

        let mut readonly_binds = Vec::new();
        if self.engine_root.exists() {
            readonly_binds.push(self.engine_root.clone());
        }
        for bind in safe_runtime_ro_binds(&resolved_node) {
            if !readonly_binds.contains(&bind) {
                readonly_binds.push(bind);
            }
        }
        if self.chromium_cache_dir.is_dir() {
            let cache_canon = std::fs::canonicalize(&self.chromium_cache_dir)
                .unwrap_or_else(|_| self.chromium_cache_dir.clone());
            extra_env.push((
                "PLAYWRIGHT_BROWSERS_PATH".to_owned(),
                cache_canon.to_string_lossy().into_owned(),
            ));
            if !readonly_binds.contains(&cache_canon) {
                readonly_binds.push(cache_canon);
            }
        }
        if let Some(browser) = chrome_bin {
            let browser_canon =
                std::fs::canonicalize(browser).unwrap_or_else(|_| browser.to_path_buf());
            for bind in safe_runtime_ro_binds(&browser_canon) {
                if !readonly_binds.contains(&bind) {
                    readonly_binds.push(bind);
                }
            }
            extra_env.push((
                "OM_CHROME".to_owned(),
                browser_canon.to_string_lossy().into_owned(),
            ));
        }

        let mut extra_path_dirs = Vec::new();
        if let Some(node_dir) = resolved_node.parent() {
            extra_path_dirs.push(node_dir.to_path_buf());
        }

        let writable_binds = project_root.map_or_else(Vec::new, |root| vec![root.to_path_buf()]);

        let cfg = OfflineBwrapConfig {
            program: node_str,
            workdir,
            rw_binds: writable_binds,
            ro_binds: readonly_binds,
            ro_bind_to: Vec::new(),
            extra_env,
            extra_path_dirs,
        };
        let mut cmd = offline_bwrap_command_with_bin(bwrap_bin, &cfg)?;
        cmd.arg(resolved_om_cli);
        cmd.args(om_args);
        Ok(cmd)
    }
}

fn resolve_bwrap_bin() -> Option<PathBuf> {
    let preferred = PathBuf::from("/usr/bin/bwrap");
    if preferred.is_file() {
        return Some(preferred);
    }
    find_in_path("bwrap")
}

fn resolve_chrome_binary_with_roots(
    override_bin: Option<&Path>,
    home_dir: Option<&Path>,
    system_candidates: &[&Path],
    chromium_cache_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(explicit) = override_bin
        && explicit.is_file()
    {
        return Some(explicit.to_path_buf());
    }
    if let Some(home) = home_dir {
        let direct = home.join(DIRECT_CHROME_REL);
        if direct.is_file() {
            return Some(direct);
        }
        let wrapper = home.join(WRAPPER_CHROME_REL);
        if wrapper.is_file() {
            return Some(wrapper);
        }
    }
    for sys in system_candidates {
        if sys.is_file() {
            return Some((*sys).to_path_buf());
        }
    }
    if let Some(cache) = chromium_cache_dir {
        return find_playwright_chromium_binary(cache);
    }
    None
}

fn find_playwright_chromium_binary(cache_dir: &Path) -> Option<PathBuf> {
    if !cache_dir.is_dir() {
        return None;
    }
    let mut candidates: Vec<(u64, PathBuf)> = Vec::new();
    let entries = std::fs::read_dir(cache_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(rev_str) = name_str.strip_prefix("chromium-") else {
            continue;
        };
        let Ok(rev) = rev_str.parse::<u64>() else {
            continue;
        };
        let base = entry.path();
        for sub in ["chrome-linux64", "chrome-linux"] {
            let bin = base.join(sub).join("chrome");
            if bin.is_file() {
                candidates.push((rev, bin));
                break;
            }
        }
    }
    candidates.sort_by_key(|(rev, _)| std::cmp::Reverse(*rev));
    candidates.into_iter().next().map(|(_, path)| path)
}

fn safe_runtime_ro_binds(bin_path: &Path) -> Vec<PathBuf> {
    let mut binds = Vec::new();
    for prefix in runtime_prefixes_for_binary(bin_path) {
        let norm = normalize_lexical_path(&prefix);
        if !is_broad_sensitive_root(&norm) && !binds.contains(&norm) {
            binds.push(norm);
        }
    }
    if let Some(parent) = bin_path.parent() {
        let norm_parent = normalize_lexical_path(parent);
        let covered_by_system = ["/usr", "/bin", "/sbin", "/lib", "/lib64"]
            .iter()
            .any(|sys| norm_parent.starts_with(sys));
        if !covered_by_system
            && !is_broad_sensitive_root(&norm_parent)
            && !binds.iter().any(|existing| norm_parent.starts_with(existing))
        {
            binds.push(norm_parent);
        }
    }
    binds
}

/// Validates a `huashu-motion` project directory or file against `NON_MIT_EXCLUSIONS`, blocking
/// bean Huashu demo references (`rig_huashu.js`, `TOON.bean`, `bean_huashu`), `clawd-*.gif`, and
/// restricted demo character paths.
pub fn validate_motion_project_assets(project_dir: &Path) -> Result<(), CodeFilmError> {
    let meta = std::fs::symlink_metadata(project_dir)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "huashu-motion project must be a regular directory: {}",
            project_dir.display()
        )));
    }
    validate_motion_dir_rec(project_dir, 0)
}

/// Validates a `huashu-motion` target (either a regular file such as `index.html` or a project
/// directory) against `NON_MIT_EXCLUSIONS`, symlinks, and forbidden demo asset references.
///
/// When `target` is a regular file (for example `film-01/index.html`), its confined parent
/// directory is also validated so sibling scripts, styles, and assets loaded by Chrome cannot
/// bypass non-MIT or symlink checks.
pub fn validate_motion_target(target: &Path) -> Result<(), CodeFilmError> {
    validate_motion_target_with_root(None, target)
}

fn validate_motion_target_in_project(
    project_root: &Path,
    target: &Path,
) -> Result<(), CodeFilmError> {
    let canon_root = std::fs::canonicalize(project_root)?;
    validate_motion_target_with_root(Some(&canon_root), target)
}

fn validate_motion_target_with_root(
    canon_project_root: Option<&Path>,
    target: &Path,
) -> Result<(), CodeFilmError> {
    for comp in target.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "path traversal rejected in huashu-motion target: {}",
                target.display()
            )));
        }
    }
    reject_ancestor_symlinks(target)?;
    validate_motion_path_str(target)?;
    if let Ok(meta) = std::fs::symlink_metadata(target) {
        if meta.file_type().is_symlink() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink target rejected in huashu-motion: {}",
                target.display()
            )));
        }
        if meta.is_dir() {
            validate_motion_project_assets(target)?;
        } else if meta.is_file() {
            scan_motion_source_file(target)?;
            if let Some(parent) = target.parent()
                && !parent.as_os_str().is_empty()
                && parent.is_dir()
                && !is_broad_sensitive_root(parent)
            {
                let within_project = match canon_project_root {
                    Some(root) => std::fs::canonicalize(parent)
                        .is_ok_and(|canon_parent| canon_parent.starts_with(root)),
                    None => true,
                };
                if within_project {
                    validate_motion_project_assets(parent)?;
                }
            }
        }
    }
    Ok(())
}

fn validate_motion_dir_rec(dir: &Path, depth: usize) -> Result<(), CodeFilmError> {
    if depth > MAX_MOTION_SCAN_DEPTH {
        return Err(CodeFilmError::SandboxRejected(format!(
            "huashu-motion project directory exceeds maximum scan depth ({MAX_MOTION_SCAN_DEPTH}): {}",
            dir.display()
        )));
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink rejected inside huashu-motion project: {}",
                path.display()
            )));
        }
        if meta.is_dir()
            && let Some(name) = entry.file_name().to_str()
        {
            if matches!(name, ".om" | "out") {
                reject_symlinks_in_dir_rec(&path, depth + 1)?;
                continue;
            }
            if matches!(name, "node_modules" | ".git" | "target") {
                continue;
            }
        }
        validate_motion_path_str(&path)?;
        if meta.is_dir() {
            validate_motion_dir_rec(&path, depth + 1)?;
        } else if meta.is_file() {
            scan_motion_source_file(&path)?;
        }
    }
    Ok(())
}

fn reject_symlinks_in_dir_rec(dir: &Path, depth: usize) -> Result<(), CodeFilmError> {
    if depth > MAX_MOTION_SCAN_DEPTH {
        return Err(CodeFilmError::SandboxRejected(format!(
            "huashu-motion output directory exceeds maximum symlink scan depth ({MAX_MOTION_SCAN_DEPTH}): {}",
            dir.display()
        )));
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink rejected inside huashu-motion directory: {}",
                path.display()
            )));
        }
        if meta.is_dir() {
            reject_symlinks_in_dir_rec(&path, depth + 1)?;
        }
    }
    Ok(())
}

fn validate_motion_path_str(path: &Path) -> Result<(), CodeFilmError> {
    let lower = path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    let segments: Vec<&str> = lower.split('/').filter(|s| !s.is_empty()).collect();
    for pair in segments.windows(2) {
        if pair[0] == "assets" && pair[1] == "characters" {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-MIT Huashu demo asset directory 'assets/characters/' is blocked: {}",
                path.display()
            )));
        }
    }
    for &segment in &segments {
        if segment.starts_with("clawd-") {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-MIT demo asset '{segment}' is blocked: {}",
                path.display()
            )));
        }
    }
    for marker in NON_MIT_EXCLUSIONS {
        if lower.contains(marker) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-MIT motion asset exclusion '{marker}' matched path: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn scan_motion_source_file(path: &Path) -> Result<(), CodeFilmError> {
    let ext = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "html" | "htm" | "js" | "mjs" | "cjs" | "json" | "css"
    ) {
        return Ok(());
    }
    let content = read_file_strict_bounded_lossy(path, MAX_ASSET_CONTENT_SCAN_BYTES)?;
    let lower = content.replace('\\', "/").to_ascii_lowercase();
    for marker in [
        "rig_huashu.js",
        "toon.bean",
        "bean_huashu",
        "assets/characters/",
        "clawd-",
        "strokes.js",
        "demos/_shared/hero",
        "demos/long_scroll/frames",
    ] {
        if lower.contains(marker) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "non-MIT bean Huashu demo reference '{marker}' blocked in {}",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Ensures the opening `<html>` tag in `index_html` carries `data-om-signature="off"`.
/// Returns `Ok(true)` if the file was modified, `Ok(false)` if already set.
pub fn ensure_signature_off(index_html: &Path) -> Result<bool, CodeFilmError> {
    let content = std::fs::read_to_string(index_html)?;
    let updated = apply_signature_off_html(&content)?;
    if updated == content {
        return Ok(false);
    }
    std::fs::write(index_html, updated)?;
    Ok(true)
}

fn apply_signature_off_html(html: &str) -> Result<String, CodeFilmError> {
    let lower = html.to_ascii_lowercase();
    let Some(start) = lower.find("<html") else {
        return Err(CodeFilmError::SandboxRejected(
            "generated index.html is missing an <html> root tag".to_owned(),
        ));
    };
    let rest_lower = &lower[start..];
    let Some(rel_end) = rest_lower.find('>') else {
        return Err(CodeFilmError::SandboxRejected(
            "generated index.html has an unterminated <html> tag".to_owned(),
        ));
    };
    let tag_end = start + rel_end;
    let open_tag = &html[start..tag_end];
    let open_tag_lower = &lower[start..tag_end];

    if open_tag_lower.contains("data-om-signature=\"off\"")
        || open_tag_lower.contains("data-om-signature='off'")
    {
        return Ok(html.to_owned());
    }

    if let Some(attr_idx) = open_tag_lower.find("data-om-signature") {
        let attr_name_len = "data-om-signature".len();
        let after_name = &open_tag[attr_idx + attr_name_len..];
        let trimmed_after_name = after_name.trim_start();
        let ws_before_eq = after_name.len() - trimmed_after_name.len();
        let attr_end = if let Some(after_eq) = trimmed_after_name.strip_prefix('=') {
            let val_part = after_eq.trim_start();
            let ws_after_eq = after_eq.len() - val_part.len();
            let value_len = if let Some(quote) =
                val_part.chars().next().filter(|c| *c == '"' || *c == '\'')
            {
                if let Some(close_q) = val_part[1..].find(quote) {
                    1 + close_q + 1
                } else {
                    val_part.len()
                }
            } else {
                val_part
                    .find(char::is_whitespace)
                    .unwrap_or(val_part.len())
            };
            attr_name_len + ws_before_eq + 1 + ws_after_eq + value_len
        } else {
            // Valueless boolean attribute (e.g. `<html data-om-signature lang="en">`).
            attr_name_len
        };
        let mut out = String::with_capacity(html.len() + 24);
        out.push_str(&html[..start + attr_idx]);
        out.push_str("data-om-signature=\"off\"");
        out.push_str(&html[start + attr_idx + attr_end..]);
        return Ok(out);
    }

    let mut out = String::with_capacity(html.len() + 24);
    out.push_str(&html[..tag_end]);
    out.push_str(" data-om-signature=\"off\"");
    out.push_str(&html[tag_end..]);
    Ok(out)
}

fn validate_at_csv(csv: &str) -> Result<String, CodeFilmError> {
    let trimmed = csv.trim();
    if trimmed.is_empty() {
        return Err(CodeFilmError::SandboxRejected(
            "om still --at CSV must not be empty".to_owned(),
        ));
    }
    let mut parts = Vec::new();
    for raw in trimmed.split(',') {
        let item = raw.trim();
        let val: f64 = item.parse().map_err(|_| {
            CodeFilmError::SandboxRejected(format!("invalid --at timestamp: '{item}'"))
        })?;
        if !val.is_finite() || val < 0.0 {
            return Err(CodeFilmError::SandboxRejected(format!(
                "--at timestamp must be finite and non-negative: '{item}'"
            )));
        }
        parts.push(item.to_owned());
    }
    Ok(parts.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_off_rewrites_or_inserts_cleanly() {
        let inserted = apply_signature_off_html("<!doctype html>\n<html lang=\"en\"><body></body></html>")
            .expect("insert attr");
        assert!(inserted.contains("<html lang=\"en\" data-om-signature=\"off\">"));

        let replaced = apply_signature_off_html("<html data-om-signature=\"on\" lang=\"en\"></html>")
            .expect("replace attr");
        assert!(replaced.contains("data-om-signature=\"off\""));
        assert!(!replaced.contains("data-om-signature=\"on\""));

        let unchanged = apply_signature_off_html("<html data-om-signature=\"off\"></html>")
            .expect("keep off");
        assert_eq!(unchanged, "<html data-om-signature=\"off\"></html>");

        let valueless = apply_signature_off_html("<html data-om-signature lang=\"en\"></html>")
            .expect("valueless boolean attr");
        assert_eq!(
            valueless,
            "<html data-om-signature=\"off\" lang=\"en\"></html>"
        );
    }

    #[test]
    fn non_mit_exclusions_block_bean_huashu_refs_and_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let clean = tmp.path().join("clean");
        std::fs::create_dir_all(&clean).expect("clean dir");
        std::fs::write(
            clean.join("index.html"),
            "<!doctype html><html data-om-signature=\"off\"><body><h1>Launch</h1></body></html>",
        )
        .expect("write clean");
        assert!(validate_motion_project_assets(&clean).is_ok());

        let bean_ref = tmp.path().join("bean_ref");
        std::fs::create_dir_all(&bean_ref).expect("bean dir");
        std::fs::write(
            bean_ref.join("index.html"),
            "<html><script>const actor = TOON.bean({ mood: 'happy' });</script></html>",
        )
        .expect("write bean");
        assert!(matches!(
            validate_motion_project_assets(&bean_ref),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        let rig_file = tmp.path().join("rig_dir");
        std::fs::create_dir_all(&rig_file).expect("rig dir");
        std::fs::write(rig_file.join("rig_huashu.js"), "// blocked").expect("write rig");
        assert!(matches!(
            validate_motion_project_assets(&rig_file),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        let clawd_dir = tmp.path().join("clawd_dir");
        std::fs::create_dir_all(&clawd_dir).expect("clawd dir");
        std::fs::write(clawd_dir.join("clawd-dance.gif"), b"GIF89a").expect("write gif");
        assert!(matches!(
            validate_motion_project_assets(&clawd_dir),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }

    #[test]
    fn cloud_scripts_are_refused_unless_explicitly_opted_in() {
        let adapter = HuashuMotionAdapter::default();
        for script in ["tts-doubao.mjs", "scripts/cloud/tts-doubao.mjs", "ai-review-video.py", "koubo.py"] {
            assert!(
                adapter.guard_cloud_script(script, false).is_err(),
                "expected refusal for {script}"
            );
            assert!(
                adapter.guard_cloud_script(script, true).is_ok(),
                "expected opt-in pass for {script}"
            );
        }
    }

    #[test]
    fn build_om_command_sets_workspace_local_om_home_and_swiftshader_env() {
        if !crate::sandbox::bwrap_available_for_tests() {
            eprintln!("skipped: bwrap is not installed and project code is refused without it");
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let fake_node = tmp.path().join("node");
        std::fs::write(&fake_node, "#!/bin/sh\n").expect("write node");
        let engine = tmp.path().join("engine");
        std::fs::create_dir_all(engine.join("cli")).expect("cli dir");
        std::fs::write(engine.join("cli/om.js"), "// om").expect("write om.js");

        let adapter = HuashuMotionAdapter::with_paths(
            engine,
            tmp.path().join("pw-cache"),
            Some(fake_node),
        );
        let cmd = adapter
            .build_om_command(tmp.path(), Some(tmp.path()), &["templates".to_owned(), "--json".to_owned()])
            .expect("build cmd");

        let envs: std::collections::BTreeMap<String, String> = cmd
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        let expected_om_home = std::fs::canonicalize(tmp.path())
            .expect("canon")
            .join(".om")
            .to_string_lossy()
            .into_owned();
        assert_eq!(envs.get("OM_HOME").map(String::as_str), Some(expected_om_home.as_str()));
        assert_eq!(envs.get("OM_SOFTWARE").map(String::as_str), Some("1"));
        assert_eq!(envs.get("LIBGL_ALWAYS_SOFTWARE").map(String::as_str), Some("1"));
    }

    #[test]
    fn all_subcommand_arg_builders_enforce_confinement() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = HuashuMotionAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("pw"),
            None,
        );

        let new_args = adapter
            .build_new_args(tmp.path(), Path::new("film-01"), Some("keynote-ui"))
            .expect("new args");
        assert_eq!(new_args[0], "new");
        assert!(new_args.iter().any(|a| a == "keynote-ui"));

        let still_args = adapter
            .build_still_args(
                tmp.path(),
                Path::new("film-01"),
                Some("0,2.5"),
                Some(Path::new("out/still.png")),
            )
            .expect("still args");
        assert_eq!(still_args[0], "still");
        assert!(still_args.iter().any(|a| a == "0,2.5"));

        let render_args = adapter
            .build_render_args(
                tmp.path(),
                Path::new("film-01"),
                &HuashuMotionRenderOptions {
                    format: Some("mov".to_owned()),
                    fps: Some(60),
                    out_rel: Some(PathBuf::from("out/overlay.mov")),
                    transparent: true,
                    silent: true,
                    software: true,
                },
            )
            .expect("render args");
        assert!(render_args.iter().any(|a| a == "--transparent"));
        assert!(render_args.iter().any(|a| a == "--software"));

        let qa_args = adapter
            .build_qa_args(tmp.path(), Path::new("film-01"), true, Some(4))
            .expect("qa args");
        assert!(qa_args.iter().any(|a| a == "--loop"));
        assert!(qa_args.iter().any(|a| a == "--sheet"));
        assert!(qa_args.iter().any(|a| a == "--json"));

        // Path traversal rejected.
        assert!(
            adapter
                .build_new_args(tmp.path(), Path::new("../escape"), None)
                .is_err()
        );
        // Invalid format rejected.
        assert!(
            adapter
                .build_render_args(
                    tmp.path(),
                    Path::new("film-01"),
                    &HuashuMotionRenderOptions {
                        format: Some("avi".to_owned()),
                        ..Default::default()
                    }
                )
                .is_err()
        );
    }

    #[test]
    fn validate_motion_target_handles_files_dirs_and_slashless_exclusions() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let clean_html = tmp.path().join("index.html");
        std::fs::write(&clean_html, "<html><body><h1>Clean</h1></body></html>").expect("write");
        assert!(validate_motion_target(&clean_html).is_ok());

        let bad_html = tmp.path().join("bad.html");
        std::fs::write(&bad_html, "<html><script src=\"rig_huashu.js\"></script></html>")
            .expect("write");
        assert!(matches!(
            validate_motion_target(&bad_html),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        let hero_dir = tmp.path().join("demos/_shared/hero");
        std::fs::create_dir_all(&hero_dir).expect("hero dir");
        assert!(matches!(
            validate_motion_target(&hero_dir),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        let frames_dir = tmp.path().join("demos/long_scroll/frames");
        std::fs::create_dir_all(&frames_dir).expect("frames dir");
        assert!(matches!(
            validate_motion_target(&frames_dir),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }

    #[test]
    fn studio_project_characters_dir_passes_motion_target_while_huashu_demo_assets_block() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let studio_proj = tmp.path().join("hello-clipnic");
        std::fs::create_dir_all(studio_proj.join("characters")).expect("characters dir");
        std::fs::write(
            studio_proj.join("characters/studio-host-ref.png"),
            b"\x89PNG\r\n\x1a\n",
        )
        .expect("write host ref");
        std::fs::write(
            studio_proj.join("index.html"),
            "<!doctype html><html data-om-signature=\"off\"><body><img src=\"characters/studio-host-ref.png\"></body></html>",
        )
        .expect("write index.html");
        assert!(
            validate_motion_target(&studio_proj).is_ok(),
            "standard studio project with characters/studio-host-ref.png must pass validate_motion_target"
        );

        let demo_chars = tmp.path().join("demo-chars");
        std::fs::create_dir_all(demo_chars.join("assets/characters")).expect("assets/characters");
        std::fs::write(demo_chars.join("assets/characters/bean.png"), b"png").expect("bean");
        assert!(matches!(
            validate_motion_target(&demo_chars),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        let demo_clawd = tmp.path().join("demo-clawd");
        std::fs::create_dir_all(&demo_clawd).expect("clawd");
        std::fs::write(demo_clawd.join("clawd-demo.gif"), b"GIF89a").expect("clawd");
        assert!(matches!(
            validate_motion_target(&demo_clawd),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }

    #[test]
    #[cfg(unix)]
    fn doctor_fails_closed_when_om_doctor_probe_fails_or_cannot_execute() {
        use std::os::unix::fs::PermissionsExt as _;
        if !crate::sandbox::bwrap_available_for_tests() {
            eprintln!("skipped: bwrap is not installed and project code is refused without it");
            return;
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let engine = tmp.path().join("engine");
        let pw_cache = tmp.path().join("pw-cache");
        std::fs::create_dir_all(engine.join("cli")).expect("cli dir");
        std::fs::create_dir_all(&pw_cache).expect("pw cache");
        std::fs::write(engine.join("cli/om.js"), "// stub").expect("om.js");

        // Case 1: om doctor exits non-zero -> ready must be false!
        let failing_node = tmp.path().join("failing-node");
        std::fs::write(&failing_node, "#!/bin/sh\nexit 2\n").expect("write failing node");
        std::fs::set_permissions(&failing_node, std::fs::Permissions::from_mode(0o755))
            .expect("chmod failing node");
        let adapter_fail =
            HuashuMotionAdapter::with_paths(engine.clone(), pw_cache.clone(), Some(failing_node));
        let report_fail = adapter_fail.doctor();
        assert!(report_fail.engine_present);
        assert!(report_fail.node_available);
        assert!(report_fail.chromium_cache_present);
        assert!(report_fail.om_doctor_output.as_ref().is_some_and(|o| !o.ok));
        assert!(
            !report_fail.ready,
            "doctor must fail closed when om doctor exits non-zero"
        );

        // Case 2: om doctor command construction fails -> om_doctor_output is None while
        // engine_present, node_available, and chromium_cache_present are all true -> ready must be false!
        let forbidden_engine = tmp.path().join("keyrings/engine");
        std::fs::create_dir_all(forbidden_engine.join("cli")).expect("forbidden cli dir");
        std::fs::write(forbidden_engine.join("cli/om.js"), "// stub").expect("forbidden om.js");
        let ok_node = tmp.path().join("ok-node");
        std::fs::write(&ok_node, "#!/bin/sh\nexit 0\n").expect("write ok node");
        std::fs::set_permissions(&ok_node, std::fs::Permissions::from_mode(0o755))
            .expect("chmod ok node");
        let adapter_none =
            HuashuMotionAdapter::with_paths(forbidden_engine, pw_cache, Some(ok_node));
        let report_none = adapter_none.doctor();
        assert!(report_none.engine_present);
        assert!(report_none.node_available);
        assert!(report_none.chromium_cache_present);
        assert!(report_none.om_doctor_output.is_none());
        assert!(
            !report_none.ready,
            "doctor must fail closed when om_doctor_output is None"
        );
    }

    #[test]
    fn om_command_without_project_root_confines_om_home_and_cli_floats_reject_bad_values() {
        if !crate::sandbox::bwrap_available_for_tests() {
            eprintln!("skipped: bwrap is not installed and project code is refused without it");
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let fake_node = tmp.path().join("node");
        std::fs::write(&fake_node, "#!/bin/sh\n").expect("write node");
        let engine = tmp.path().join("engine");
        std::fs::create_dir_all(engine.join("cli")).expect("cli dir");
        std::fs::write(engine.join("cli/om.js"), "// om").expect("write om.js");

        let adapter = HuashuMotionAdapter::with_paths(
            engine,
            tmp.path().join("pw-cache"),
            Some(fake_node),
        );
        let cmd = adapter
            .build_om_command(tmp.path(), None, &["doctor".to_owned()])
            .expect("build doctor cmd");
        let om_home = cmd
            .get_envs()
            .find_map(|(k, v)| (k == "OM_HOME").then(|| v.map(|s| s.to_string_lossy().into_owned())))
            .flatten();
        let expected = std::env::temp_dir()
            .join("vh-om-ro")
            .to_string_lossy()
            .into_owned();
        assert_eq!(om_home.as_deref(), Some(expected.as_str()));

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.5] {
            assert!(
                adapter
                    .build_sound_args(
                        tmp.path(),
                        Path::new("film-01"),
                        &HuashuMotionSoundOptions {
                            start_sec: Some(bad),
                            ..Default::default()
                        },
                    )
                    .is_err()
            );
            assert!(
                adapter
                    .build_share_args(tmp.path(), Path::new("film-01"), Some(bad), None, None)
                    .is_err()
            );
            assert!(
                adapter
                    .build_share_args(tmp.path(), Path::new("film-01"), None, Some(bad), None)
                    .is_err()
            );
        }
    }

    #[test]
    fn chrome_binary_precedence_prefers_direct_chrome_over_wrapper_and_falls_back_cleanly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let fake_home = tmp.path().join("home");
        let direct = fake_home.join(DIRECT_CHROME_REL);
        let wrapper = fake_home.join(WRAPPER_CHROME_REL);
        let pw_cache = tmp.path().join("ms-playwright");
        let pw_old = pw_cache.join("chromium-1180/chrome-linux64/chrome");
        let pw_new = pw_cache.join("chromium-1208/chrome-linux64/chrome");

        for p in [&direct, &wrapper, &pw_old, &pw_new] {
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).expect("create parent");
            }
            std::fs::write(p, b"bin").expect("write fake browser");
        }

        // 1. Direct chrome-stable binary takes strict precedence over ~/.local/bin/google-chrome.
        let picked = resolve_chrome_binary_with_roots(None, Some(&fake_home), &[], Some(&pw_cache));
        assert_eq!(picked.as_deref(), Some(direct.as_path()));

        // 2. Explicit CLIPNIC_CHROME_BIN override takes top priority when present.
        let custom = tmp.path().join("custom-chrome");
        std::fs::write(&custom, b"bin").expect("write custom chrome");
        let picked_override = resolve_chrome_binary_with_roots(
            Some(&custom),
            Some(&fake_home),
            &[],
            Some(&pw_cache),
        );
        assert_eq!(picked_override.as_deref(), Some(custom.as_path()));

        // 3. When direct binary moves/is absent, falls back cleanly to ~/.local/bin/google-chrome.
        std::fs::remove_file(&direct).expect("remove direct chrome");
        let picked_wrapper =
            resolve_chrome_binary_with_roots(None, Some(&fake_home), &[], Some(&pw_cache));
        assert_eq!(picked_wrapper.as_deref(), Some(wrapper.as_path()));

        // 4. When neither direct nor wrapper exists, falls back to newest Playwright Chromium.
        std::fs::remove_file(&wrapper).expect("remove wrapper chrome");
        let picked_pw =
            resolve_chrome_binary_with_roots(None, Some(&fake_home), &[], Some(&pw_cache));
        assert_eq!(picked_pw.as_deref(), Some(pw_new.as_path()));
    }

    #[test]
    fn build_om_command_uses_confined_temp_home_and_never_binds_dot_local_for_wrapper() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let fake_node = tmp.path().join("node");
        std::fs::write(&fake_node, "#!/bin/sh\n").expect("write node");
        let engine = tmp.path().join("engine");
        std::fs::create_dir_all(engine.join("cli")).expect("cli dir");
        std::fs::write(engine.join("cli/om.js"), "// om").expect("write om.js");

        // Simulate fallback to ~/.local/bin/google-chrome alongside ~/.local/share/keyrings.
        let fake_home = tmp.path().join("user-home");
        let wrapper = fake_home.join(WRAPPER_CHROME_REL);
        std::fs::create_dir_all(wrapper.parent().expect("wrapper parent")).expect("bin dir");
        std::fs::write(&wrapper, "#!/bin/sh\n").expect("write wrapper");
        std::fs::create_dir_all(fake_home.join(".local/share/keyrings")).expect("keyrings dir");

        let adapter = HuashuMotionAdapter::with_paths(
            engine,
            tmp.path().join("missing-pw-cache"),
            Some(fake_node),
        );

        let real_home = std::env::var("HOME").ok();

        // Case 1: Under bwrap, HOME is /tmp/vh-home, OM_CHROME is wrapper, and only .local/bin
        // (never .local) is mounted read-only.
        if Path::new("/usr/bin/bwrap").is_file() {
            let cmd = adapter
                .build_om_command_with_runtime(
                    tmp.path(),
                    Some(tmp.path()),
                    &["doctor".to_owned()],
                    Some(Path::new("/usr/bin/bwrap")),
                    Some(&wrapper),
                )
                .expect("bwrap command with wrapper chrome must succeed");
            let envs: std::collections::BTreeMap<String, String> = cmd
                .get_envs()
                .filter_map(|(k, v)| {
                    Some((
                        k.to_string_lossy().into_owned(),
                        v?.to_string_lossy().into_owned(),
                    ))
                })
                .collect();
            assert_eq!(envs.get("HOME").map(String::as_str), Some("/tmp/vh-home"));
            if let Some(ref host_home) = real_home {
                assert_ne!(envs.get("HOME").map(String::as_str), Some(host_home.as_str()));
            }
            let argv: Vec<String> = cmd
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert!(
                argv.windows(3)
                    .any(|w| w[0] == "--setenv" && w[1] == "HOME" && w[2] == "/tmp/vh-home"),
                "expected confined --setenv HOME /tmp/vh-home in bwrap args"
            );
            let ro_binds: Vec<String> = argv
                .windows(3)
                .filter(|w| w[0] == "--ro-bind")
                .map(|w| w[1].clone())
                .collect();
            let canon_bin = std::fs::canonicalize(wrapper.parent().expect("parent")).expect("canon bin");
            let canon_dot_local = std::fs::canonicalize(fake_home.join(".local")).expect("canon .local");
            assert!(
                ro_binds.iter().any(|b| Path::new(b) == canon_bin),
                "expected wrapper .local/bin ro-bind, got {ro_binds:?}"
            );
            assert!(
                !ro_binds.iter().any(|b| Path::new(b) == canon_dot_local),
                "must never bind .local wholesale: {ro_binds:?}"
            );
        }

        // Case 2: Without bwrap the command is refused (M1): project code never runs
        // unsandboxed.
        let refused = adapter.build_om_command_with_runtime(
            tmp.path(),
            Some(tmp.path()),
            &["doctor".to_owned()],
            None,
            Some(&wrapper),
        );
        assert!(
            matches!(refused, Err(CodeFilmError::SandboxRejected(ref m)) if m.contains("bubblewrap")),
            "expected a bubblewrap refusal, got {:?}",
            refused.err()
        );
    }

    #[test]
    #[cfg(unix)]
    fn validate_motion_target_scans_siblings_out_om_symlinks_oversized_files_and_all_subcommands() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let proj = tmp.path().join("proj");
        let film = proj.join("film-01");
        std::fs::create_dir_all(&film).expect("film dir");
        let index_html = film.join("index.html");
        std::fs::write(
            &index_html,
            "<!doctype html><html data-om-signature=\"off\"><body><script src=\"scene.js\"></script></body></html>",
        )
        .expect("write clean index.html");
        let scene_js = film.join("scene.js");
        std::fs::write(&scene_js, "const actor = TOON.bean({ mood: 'wave' });")
            .expect("write blocked sibling scene.js");

        // 1. Targeting film-01/index.html must catch blocked marker in sibling film-01/scene.js!
        assert!(matches!(
            validate_motion_target(&index_html),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        // 2. Clean sibling passes, including normal binary files in out/ and .om/.
        std::fs::write(&scene_js, "export const duration = 5;").expect("write clean scene.js");
        std::fs::create_dir_all(film.join("out")).expect("out dir");
        std::fs::create_dir_all(film.join(".om")).expect(".om dir");
        std::fs::write(film.join("out/render.mp4"), b"ftypmp42").expect("write fake mp4");
        std::fs::write(film.join(".om/state.bin"), b"ok").expect("write .om file");
        assert!(validate_motion_target(&index_html).is_ok());

        // 3. Symlinks hidden inside out/ or .om/ must be refused instead of skipped!
        let out_link = film.join("out/escape-link");
        std::os::unix::fs::symlink(&index_html, &out_link).expect("create out symlink");
        assert!(matches!(
            validate_motion_target(&film),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        std::fs::remove_file(&out_link).expect("remove out symlink");

        let om_link = film.join(".om/escape-link");
        std::os::unix::fs::symlink(&index_html, &om_link).expect("create .om symlink");
        assert!(matches!(
            validate_motion_target(&film),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        std::fs::remove_file(&om_link).expect("remove .om symlink");

        // 4. Oversized (> 2 MiB) motion source file must fail closed instead of truncating.
        let oversized_film = proj.join("film-oversized");
        std::fs::create_dir_all(&oversized_film).expect("oversized dir");
        let mut huge_js = " ".repeat(MAX_ASSET_CONTENT_SCAN_BYTES + 32);
        huge_js.push_str("rig_huashu.js");
        std::fs::write(oversized_film.join("scene.js"), huge_js).expect("write oversized js");
        assert!(matches!(
            validate_motion_target(&oversized_film),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        // 5. share(), sound(), beats(), and swatch() must reject blocked targets before spawning.
        let blocked_film = proj.join("film-blocked");
        std::fs::create_dir_all(&blocked_film).expect("blocked dir");
        std::fs::write(
            blocked_film.join("index.html"),
            "<!doctype html><html><body></body></html>",
        )
        .expect("write clean html");
        std::fs::write(
            blocked_film.join("directions.md"),
            "# Palette\n",
        )
        .expect("write directions");
        std::fs::write(
            blocked_film.join("scene.js"),
            "import './rig_huashu.js';",
        )
        .expect("write blocked scene.js");

        let adapter = HuashuMotionAdapter::with_paths(
            tmp.path().join("missing-engine"),
            tmp.path().join("missing-cache"),
            None,
        );
        assert!(matches!(
            adapter.share(&proj, Path::new("film-blocked"), None, None, None),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        assert!(matches!(
            adapter.sound(
                &proj,
                Path::new("film-blocked"),
                &HuashuMotionSoundOptions::default(),
            ),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        assert!(matches!(
            adapter.beats(&proj, Path::new("film-blocked"), None, None),
            Err(CodeFilmError::SandboxRejected(_))
        ));
        assert!(matches!(
            adapter.swatch(
                &proj,
                Some(Path::new("film-blocked/directions.md")),
                None,
            ),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }
}
