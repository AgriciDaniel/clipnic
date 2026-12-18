//! Managed `huashu-design` Rust adapter for HTML-native prototypes, UI mockups, editable PPTX/PDF
//! decks, infographics, App Store screenshots, and Xiaohongshu card decks.
//!
//! Enforces strict Rust-side security controls before spawning any Python or Node script:
//! - Hard-blocks the `PolyForm` Shield XHS sticker directory (`assets/style-specimens/xhs/_kit/stickers/`
//!   and any `_kit/stickers` path segment or symlink pointing into it).
//! - Enforces strict SSRF/loopback/private-IP/obfuscated-IP/non-HTTPS URL validation before
//!   invoking `scripts/ref_board.py`.
//! - Enforces offline-first zero-remote-origin HTML scanning and explicit HTTPS public origin
//!   allowlisting before invoking `scripts/offline.py`.
//! - Refuses ByteDance/Volcengine cloud scripts unless explicitly opted in.
//! - Isolates state via workspace-local `HUASHU_DESIGN_HOME=<project_root>/.huashu-design`.

use crate::CodeFilmError;
use crate::huashu::{
    DEFAULT_EXECUTION_TIMEOUT, DEFAULT_QA_TIMEOUT, HuashuCommandOutput,
    MAX_ASSET_CONTENT_SCAN_BYTES, confine_project_path, has_shell_metacharacters,
    read_file_bounded_lossy, reject_ancestor_symlinks, require_venv_python, resolve_data_dir,
    resolve_node_bin, resolve_node_modules_dir, resolve_playwright_browsers_path,
    resolve_venv_python, run_bounded_output, validate_cloud_script_guard,
    validate_non_negative_finite_f32,
};
use crate::sandbox::{
    OfflineBwrapConfig, offline_bwrap_command, runtime_prefixes_for_binary,
    sanitized_command,
};
use crate::find_browser;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs as _};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SPECIMEN_CATEGORIES: &[&str] = &["app", "east", "info", "paradigm", "ppt", "web", "xhs"];
const DOCTOR_TIMEOUT: Duration = Duration::from_secs(30);
const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HTML_CSS_SCAN_BYTES: usize = 4 * 1024 * 1024;
const MAX_CSS_IMPORT_DEPTH: usize = 4;

/// One discovered `huashu-design` HTML style specimen and optional preview JPEG.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HuashuDesignSpecimen {
    pub id: String,
    pub category: String,
    pub name: String,
    pub html_path: PathBuf,
    pub preview_jpg_path: Option<PathBuf>,
}

/// Structured readiness report for the managed `huashu-design` runtime.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuDesignDoctorReport {
    pub ready: bool,
    pub engine_root: PathBuf,
    pub engine_present: bool,
    pub python_path: PathBuf,
    pub python_present: bool,
    pub node_available: bool,
    pub node_modules_present: bool,
    pub chromium_cache_present: bool,
    pub specimen_count: usize,
    pub capabilities_json: Option<serde_json::Value>,
    pub notes: Vec<String>,
}

/// Managed adapter wrapping the `huashu-design` Python and Node.js toolchain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HuashuDesignAdapter {
    pub engine_root: PathBuf,
    pub venv_dir: PathBuf,
    pub node_modules_dir: PathBuf,
    pub chromium_cache_dir: PathBuf,
    pub node_bin: Option<PathBuf>,
}

impl Default for HuashuDesignAdapter {
    fn default() -> Self {
        let data_dir = resolve_data_dir();
        Self {
            engine_root: data_dir.join("engines/huashu-design"),
            venv_dir: data_dir.join("venvs/huashu-suite"),
            node_modules_dir: resolve_node_modules_dir(),
            chromium_cache_dir: resolve_playwright_browsers_path(),
            node_bin: resolve_node_bin(),
        }
    }
}

impl HuashuDesignAdapter {
    /// Creates a `HuashuDesignAdapter` with explicit paths for tests or custom installs.
    pub fn with_paths(
        engine_root: PathBuf,
        venv_dir: PathBuf,
        node_modules_dir: PathBuf,
        chromium_cache_dir: PathBuf,
        node_bin: Option<PathBuf>,
    ) -> Self {
        Self {
            engine_root,
            venv_dir,
            node_modules_dir,
            chromium_cache_dir,
            node_bin,
        }
    }

    fn script_path(&self, name: &str) -> PathBuf {
        self.engine_root.join("scripts").join(name)
    }

    /// Runs `scripts/capabilities.py --json` when present and reports full runtime readiness.
    pub fn doctor(&self) -> HuashuDesignDoctorReport {
        let cap_script = self.script_path("capabilities.py");
        let engine_present = self.engine_root.is_dir() && cap_script.is_file();
        let resolved_py = resolve_venv_python(&self.venv_dir);
        let python_present = resolved_py.is_some();
        let python_path = resolved_py.unwrap_or_else(|| self.venv_dir.join("bin").join("python"));
        let node_available = self.node_bin.as_ref().is_some_and(|p| p.is_file());
        let node_modules_present = self.node_modules_dir.is_dir();
        let chromium_cache_present = self.chromium_cache_dir.is_dir();
        let specimen_count = self.list_specimens(None).len();

        let mut notes = Vec::new();
        if !engine_present {
            notes.push(format!(
                "huashu-design engine or capabilities.py missing under {}",
                self.engine_root.display()
            ));
        }
        if !python_present {
            notes.push(format!(
                "huashu-suite Python venv missing at {}",
                python_path.display()
            ));
        }
        if !node_available {
            notes.push("Node.js binary not found for deck PDF/PPTX exporters.".to_owned());
        }
        if !node_modules_present {
            notes.push(format!(
                "Shared Node modules directory missing at {}",
                self.node_modules_dir.display()
            ));
        }
        if !chromium_cache_present {
            notes.push(format!(
                "Playwright Chromium cache missing at {}",
                self.chromium_cache_dir.display()
            ));
        }

        let (capabilities_ok, capabilities_json) = if engine_present && python_present {
            let args = vec![
                cap_script.to_string_lossy().into_owned(),
                "--json".to_owned(),
            ];
            match self.build_python_command(&self.engine_root, None, &args, false) {
                Ok(mut cmd) => {
                    match run_bounded_output(&mut cmd, DOCTOR_TIMEOUT, "huashu-design capabilities") {
                        Ok(out) => {
                            if !out.ok {
                                let detail = out.stderr.trim();
                                if detail.is_empty() {
                                    notes.push(format!(
                                        "capabilities.py exited with code {}",
                                        out.exit_code
                                    ));
                                } else {
                                    notes.push(format!(
                                        "capabilities.py exited with code {}: {}",
                                        out.exit_code,
                                        detail.chars().take(240).collect::<String>()
                                    ));
                                }
                            }
                            (out.ok, out.parsed_json)
                        }
                        Err(err) => {
                            notes.push(format!("capabilities.py failed: {err}"));
                            (false, None)
                        }
                    }
                }
                Err(err) => {
                    notes.push(format!("failed to construct capabilities command: {err}"));
                    (false, None)
                }
            }
        } else {
            (false, None)
        };

        let ready = engine_present
            && python_present
            && node_available
            && node_modules_present
            && chromium_cache_present
            && capabilities_ok;
        if ready {
            notes.push(format!(
                "huashu-design runtime ready ({specimen_count} MIT-safe style specimens discovered)."
            ));
        }

        HuashuDesignDoctorReport {
            ready,
            engine_root: self.engine_root.clone(),
            engine_present,
            python_path,
            python_present,
            node_available,
            node_modules_present,
            chromium_cache_present,
            specimen_count,
            capabilities_json,
            notes,
        }
    }

    /// Discovers all style specimens under `assets/style-specimens/{app,east,info,paradigm,ppt,web,xhs}/`,
    /// strictly skipping `_kit` / `stickers` directories and symlinks.
    pub fn list_specimens(&self, filter: Option<&str>) -> Vec<HuashuDesignSpecimen> {
        let base = self.engine_root.join("assets").join("style-specimens");
        if !base.is_dir() {
            return Vec::new();
        }
        let needle = filter
            .map(|raw| raw.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let mut out = Vec::new();
        for &cat in SPECIMEN_CATEGORIES {
            let cat_dir = base.join(cat);
            let Ok(entries) = std::fs::read_dir(&cat_dir) else {
                continue;
            };
            let mut html_files = Vec::new();
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_file() {
                    continue;
                }
                if validate_design_asset_path(&path).is_err() {
                    continue;
                }
                if path.extension().and_then(std::ffi::OsStr::to_str) != Some("html") {
                    continue;
                }
                html_files.push(path);
            }
            html_files.sort();
            for html_path in html_files {
                let Some(stem) = html_path.file_stem().and_then(std::ffi::OsStr::to_str) else {
                    continue;
                };
                let id = format!("{cat}/{stem}");
                let name = humanize_specimen_stem(stem);
                let jpg_candidate = html_path.with_extension("jpg");
                let preview_jpg_path = jpg_candidate.is_file().then_some(jpg_candidate);
                let item = HuashuDesignSpecimen {
                    id,
                    category: cat.to_owned(),
                    name,
                    html_path,
                    preview_jpg_path,
                };
                let matched = match needle.as_deref() {
                    None => true,
                    Some(q) => {
                        item.id.to_ascii_lowercase().contains(q)
                            || item.category.to_ascii_lowercase().contains(q)
                            || item.name.to_ascii_lowercase().contains(q)
                    }
                };
                if matched {
                    out.push(item);
                }
            }
        }
        out
    }

    /// Hard-blocks ByteDance/Volcengine cloud scripts unless `allow_cloud_opt_in` is true.
    pub fn guard_cloud_script(
        &self,
        script_name: &str,
        allow_cloud_opt_in: bool,
    ) -> Result<(), CodeFilmError> {
        validate_cloud_script_guard(script_name, allow_cloud_opt_in)
    }

    /// Builds argv for `scripts/design_lint.py check <files...> [--viewport ...] [--min-body ...] [--min-label ...] --json`.
    pub fn build_design_lint_args(
        &self,
        project_root: &Path,
        files_rel: &[PathBuf],
        viewport: Option<&str>,
        min_body: Option<f32>,
        min_label: Option<f32>,
    ) -> Result<Vec<String>, CodeFilmError> {
        if files_rel.is_empty() {
            return Err(CodeFilmError::SandboxRejected(
                "design_lint requires at least one HTML file".to_owned(),
            ));
        }
        let mut args = vec![
            self.script_path("design_lint.py")
                .to_string_lossy()
                .into_owned(),
            "check".to_owned(),
        ];
        for file in files_rel {
            let confined = confine_project_path(project_root, file)?;
            validate_design_asset_path(&confined)?;
            args.push(confined.to_string_lossy().into_owned());
        }
        if let Some(vp) = viewport {
            validate_dimensions(vp, "viewport")?;
            args.push("--viewport".to_owned());
            args.push(vp.to_owned());
        }
        if let Some(mb) = min_body {
            validate_non_negative_finite_f32(mb, "min_body")?;
            args.push("--min-body".to_owned());
            args.push(format!("{mb}"));
        }
        if let Some(ml) = min_label {
            validate_non_negative_finite_f32(ml, "min_label")?;
            args.push("--min-label".to_owned());
            args.push(format!("{ml}"));
        }
        args.push("--json".to_owned());
        Ok(args)
    }

    /// Runs `scripts/design_lint.py check ... --json`.
    pub fn design_lint(
        &self,
        project_root: &Path,
        files_rel: &[PathBuf],
        viewport: Option<&str>,
        min_body: Option<f32>,
        min_label: Option<f32>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args =
            self.build_design_lint_args(project_root, files_rel, viewport, min_body, min_label)?;
        let mut cmd = self.build_python_command(project_root, Some(project_root), &args, false)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "huashu-design design_lint")
    }

    /// Builds argv for `scripts/polish.py shot <file> [--viewport ...] [--mobile]`.
    pub fn build_polish_shot_args(
        &self,
        project_root: &Path,
        file_rel: &Path,
        viewport: Option<&str>,
        mobile: bool,
    ) -> Result<Vec<String>, CodeFilmError> {
        let file = confine_project_path(project_root, file_rel)?;
        validate_design_asset_path(&file)?;
        let mut args = vec![
            self.script_path("polish.py").to_string_lossy().into_owned(),
            "shot".to_owned(),
            file.to_string_lossy().into_owned(),
        ];
        if let Some(vp) = viewport {
            validate_dimensions(vp, "viewport")?;
            args.push("--viewport".to_owned());
            args.push(vp.to_owned());
        }
        if mobile {
            args.push("--mobile".to_owned());
        }
        Ok(args)
    }

    /// Runs `scripts/polish.py shot`.
    pub fn polish_shot(
        &self,
        project_root: &Path,
        file_rel: &Path,
        viewport: Option<&str>,
        mobile: bool,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_polish_shot_args(project_root, file_rel, viewport, mobile)?;
        let mut cmd = self.build_python_command(project_root, Some(project_root), &args, false)?;
        run_bounded_output(&mut cmd, DEFAULT_QA_TIMEOUT, "huashu-design polish shot")
    }

    /// Runs `scripts/polish.py log <dir>`.
    pub fn polish_log(
        &self,
        project_root: &Path,
        dir_rel: &Path,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let dir = confine_project_path(project_root, dir_rel)?;
        validate_design_asset_path(&dir)?;
        let args = vec![
            self.script_path("polish.py").to_string_lossy().into_owned(),
            "log".to_owned(),
            dir.to_string_lossy().into_owned(),
        ];
        let mut cmd = self.build_python_command(project_root, Some(project_root), &args, false)?;
        run_bounded_output(&mut cmd, DOCTOR_TIMEOUT, "huashu-design polish log")
    }

    /// Builds argv for `node scripts/export_deck_pdf.mjs --slides <dir> --out <file.pdf> [--width N] [--height N]`.
    pub fn build_export_deck_pdf_args(
        &self,
        project_root: &Path,
        slides_dir_rel: &Path,
        out_pdf_rel: &Path,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let slides = confine_project_path(project_root, slides_dir_rel)?;
        validate_design_asset_path(&slides)?;
        let out_pdf = confine_project_path(project_root, out_pdf_rel)?;
        let mut args = vec![
            self.script_path("export_deck_pdf.mjs")
                .to_string_lossy()
                .into_owned(),
            "--slides".to_owned(),
            slides.to_string_lossy().into_owned(),
            "--out".to_owned(),
            out_pdf.to_string_lossy().into_owned(),
        ];
        if let Some(w) = width {
            args.push("--width".to_owned());
            args.push(w.to_string());
        }
        if let Some(h) = height {
            args.push("--height".to_owned());
            args.push(h.to_string());
        }
        Ok(args)
    }

    /// Exports an HTML slide deck directory to PDF via `scripts/export_deck_pdf.mjs`.
    pub fn export_deck_pdf(
        &self,
        project_root: &Path,
        slides_dir_rel: &Path,
        out_pdf_rel: &Path,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_export_deck_pdf_args(
            project_root,
            slides_dir_rel,
            out_pdf_rel,
            width,
            height,
        )?;
        let mut cmd = self.build_node_command(project_root, Some(project_root), &args)?;
        run_bounded_output(
            &mut cmd,
            DEFAULT_EXECUTION_TIMEOUT,
            "huashu-design export_deck_pdf",
        )
    }

    /// Builds argv for Route A PPTX export (`node scripts/export_deck_pptx.mjs --slides <dir> --out <file.pptx>`).
    pub fn build_export_deck_pptx_route_a_args(
        &self,
        project_root: &Path,
        slides_dir_rel: &Path,
        out_pptx_rel: &Path,
    ) -> Result<Vec<String>, CodeFilmError> {
        let slides = confine_project_path(project_root, slides_dir_rel)?;
        validate_design_asset_path(&slides)?;
        let out_pptx = confine_project_path(project_root, out_pptx_rel)?;
        Ok(vec![
            self.script_path("export_deck_pptx.mjs")
                .to_string_lossy()
                .into_owned(),
            "--slides".to_owned(),
            slides.to_string_lossy().into_owned(),
            "--out".to_owned(),
            out_pptx.to_string_lossy().into_owned(),
        ])
    }

    /// Exports an HTML slide deck directory to editable PPTX (Route A, Node + `NODE_PATH`).
    pub fn export_deck_pptx_route_a(
        &self,
        project_root: &Path,
        slides_dir_rel: &Path,
        out_pptx_rel: &Path,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args =
            self.build_export_deck_pptx_route_a_args(project_root, slides_dir_rel, out_pptx_rel)?;
        let mut cmd = self.build_node_command(project_root, Some(project_root), &args)?;
        run_bounded_output(
            &mut cmd,
            DEFAULT_EXECUTION_TIMEOUT,
            "huashu-design export_deck_pptx_route_a",
        )
    }

    /// Builds argv for Route B PPTX export (`python scripts/pptx_from_rendered.py <html> --out <file.pptx> [--selector ...] [--scale N]`).
    pub fn build_export_deck_pptx_route_b_args(
        &self,
        project_root: &Path,
        html_rel: &Path,
        out_pptx_rel: &Path,
        selector: Option<&str>,
        scale: Option<u32>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let html = confine_project_path(project_root, html_rel)?;
        validate_design_asset_path(&html)?;
        let out_pptx = confine_project_path(project_root, out_pptx_rel)?;
        let mut args = vec![
            self.script_path("pptx_from_rendered.py")
                .to_string_lossy()
                .into_owned(),
            html.to_string_lossy().into_owned(),
            "--out".to_owned(),
            out_pptx.to_string_lossy().into_owned(),
        ];
        if let Some(sel) = selector {
            if has_shell_metacharacters(sel) || sel.trim().is_empty() {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "invalid CSS selector for pptx_from_rendered: '{sel}'"
                )));
            }
            args.push("--selector".to_owned());
            args.push(sel.to_owned());
        }
        if let Some(sc) = scale {
            args.push("--scale".to_owned());
            args.push(sc.to_string());
        }
        Ok(args)
    }

    /// Exports a rendered HTML deck to editable PPTX (Route B, Python + Playwright).
    pub fn export_deck_pptx_route_b(
        &self,
        project_root: &Path,
        html_rel: &Path,
        out_pptx_rel: &Path,
        selector: Option<&str>,
        scale: Option<u32>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_export_deck_pptx_route_b_args(
            project_root,
            html_rel,
            out_pptx_rel,
            selector,
            scale,
        )?;
        let mut cmd = self.build_python_command(project_root, Some(project_root), &args, false)?;
        run_bounded_output(
            &mut cmd,
            DEFAULT_EXECUTION_TIMEOUT,
            "huashu-design export_deck_pptx_route_b",
        )
    }

    /// Builds argv for `python scripts/appstore_render.py <file.html> --out <dir> [--size ...] [--min-headline N]`.
    pub fn build_render_appstore_args(
        &self,
        project_root: &Path,
        file_rel: &Path,
        out_dir_rel: &Path,
        size: Option<&str>,
        min_headline: Option<f32>,
    ) -> Result<Vec<String>, CodeFilmError> {
        let file = confine_project_path(project_root, file_rel)?;
        validate_design_asset_path(&file)?;
        let out_dir = confine_project_path(project_root, out_dir_rel)?;
        let mut args = vec![
            self.script_path("appstore_render.py")
                .to_string_lossy()
                .into_owned(),
            file.to_string_lossy().into_owned(),
            "--out".to_owned(),
            out_dir.to_string_lossy().into_owned(),
        ];
        if let Some(sz) = size {
            validate_dimensions(sz, "size")?;
            args.push("--size".to_owned());
            args.push(sz.to_owned());
        }
        if let Some(mh) = min_headline {
            validate_non_negative_finite_f32(mh, "min_headline")?;
            args.push("--min-headline".to_owned());
            args.push(format!("{mh}"));
        }
        Ok(args)
    }

    /// Renders App Store screenshot panels (`scripts/appstore_render.py`).
    pub fn render_appstore(
        &self,
        project_root: &Path,
        file_rel: &Path,
        out_dir_rel: &Path,
        size: Option<&str>,
        min_headline: Option<f32>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_render_appstore_args(
            project_root,
            file_rel,
            out_dir_rel,
            size,
            min_headline,
        )?;
        let mut cmd = self.build_python_command(project_root, Some(project_root), &args, false)?;
        run_bounded_output(
            &mut cmd,
            DEFAULT_EXECUTION_TIMEOUT,
            "huashu-design render_appstore",
        )
    }

    /// Builds argv for `python scripts/xhs_render.py <files...> --out <dir> [--jpg] [--min-body N] [--min-label N]`.
    pub fn build_render_xhs_args(
        &self,
        project_root: &Path,
        files_rel: &[PathBuf],
        out_dir_rel: &Path,
        jpg: bool,
        min_body: Option<f32>,
        min_label: Option<f32>,
    ) -> Result<Vec<String>, CodeFilmError> {
        if files_rel.is_empty() {
            return Err(CodeFilmError::SandboxRejected(
                "render_xhs requires at least one HTML file".to_owned(),
            ));
        }
        let out_dir = confine_project_path(project_root, out_dir_rel)?;
        let mut args = vec![self
            .script_path("xhs_render.py")
            .to_string_lossy()
            .into_owned()];
        for file in files_rel {
            let confined = confine_project_path(project_root, file)?;
            validate_design_asset_path(&confined)?;
            args.push(confined.to_string_lossy().into_owned());
        }
        args.push("--out".to_owned());
        args.push(out_dir.to_string_lossy().into_owned());
        if jpg {
            args.push("--jpg".to_owned());
        }
        if let Some(mb) = min_body {
            validate_non_negative_finite_f32(mb, "min_body")?;
            args.push("--min-body".to_owned());
            args.push(format!("{mb}"));
        }
        if let Some(ml) = min_label {
            validate_non_negative_finite_f32(ml, "min_label")?;
            args.push("--min-label".to_owned());
            args.push(format!("{ml}"));
        }
        Ok(args)
    }

    /// Renders Xiaohongshu card images (`scripts/xhs_render.py`), blocking `_kit/stickers/`.
    pub fn render_xhs(
        &self,
        project_root: &Path,
        files_rel: &[PathBuf],
        out_dir_rel: &Path,
        jpg: bool,
        min_body: Option<f32>,
        min_label: Option<f32>,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_render_xhs_args(
            project_root,
            files_rel,
            out_dir_rel,
            jpg,
            min_body,
            min_label,
        )?;
        let mut cmd = self.build_python_command(project_root, Some(project_root), &args, false)?;
        run_bounded_output(
            &mut cmd,
            DEFAULT_EXECUTION_TIMEOUT,
            "huashu-design render_xhs",
        )
    }

    /// Validates origin policy and builds argv for `python scripts/offline.py <html> [--out <path>] [--inline-local]`.
    ///
    /// By default (`allow_remote_origins == false`), zero remote origins are allowed and the HTML
    /// file (plus any local linked stylesheets) is pre-scanned to reject external `http(s)://` or
    /// protocol-relative URLs before `offline.py` runs.
    /// When `allow_remote_origins == true`, `allowed_origins` must be non-empty, every origin must
    /// pass strict HTTPS public-host validation, and any URL in the HTML or linked CSS outside
    /// that allowlist is rejected.
    pub fn build_offline_bundle_args(
        &self,
        project_root: &Path,
        html_rel: &Path,
        out_rel: Option<&Path>,
        inline_local: bool,
        allowed_origins: &[String],
        allow_remote_origins: bool,
    ) -> Result<Vec<String>, CodeFilmError> {
        let normalized_origins =
            validate_offline_origin_allowlist(allowed_origins, allow_remote_origins)?;
        let html_path = confine_project_path(project_root, html_rel)?;
        validate_design_asset_path(&html_path)?;
        if html_path.is_file() {
            check_html_remote_origins_in_root(project_root, &html_path, &normalized_origins)?;
        }

        let mut args = vec![
            self.script_path("offline.py")
                .to_string_lossy()
                .into_owned(),
            html_path.to_string_lossy().into_owned(),
        ];
        if let Some(out) = out_rel {
            let out_path = confine_project_path(project_root, out)?;
            args.push("--out".to_owned());
            args.push(out_path.to_string_lossy().into_owned());
        }
        if inline_local || !allow_remote_origins {
            args.push("--inline-local".to_owned());
        }
        Ok(args)
    }

    /// Runs `scripts/offline.py` after validating origin allowlist (including fail-closed DNS IP
    /// validation when `allow_remote_origins == true`) and scanning the input HTML and linked CSS.
    pub fn offline_bundle(
        &self,
        project_root: &Path,
        html_rel: &Path,
        out_rel: Option<&Path>,
        inline_local: bool,
        allowed_origins: &[String],
        allow_remote_origins: bool,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_offline_bundle_args(
            project_root,
            html_rel,
            out_rel,
            inline_local,
            allowed_origins,
            allow_remote_origins,
        )?;
        if allow_remote_origins {
            for origin in allowed_origins {
                let trimmed = origin.trim();
                let host = extract_https_host(trimmed).ok_or_else(|| {
                    CodeFilmError::UrlBlocked(format!(
                        "unable to extract host from allowed origin: {origin}"
                    ))
                })?;
                validate_ref_board_dns(host)?;
            }
        }
        let mut cmd = self.build_python_command(
            project_root,
            Some(project_root),
            &args,
            allow_remote_origins,
        )?;
        run_bounded_output(
            &mut cmd,
            DEFAULT_EXECUTION_TIMEOUT,
            "huashu-design offline_bundle",
        )
    }

    /// Validates all URLs (strict SSRF guard) and local image paths (confined inside `project_root`
    /// and checked against `PolyForm` exclusions), then builds argv for `scripts/ref_board.py`.
    pub fn build_ref_board_args(
        &self,
        project_root: &Path,
        sources: &[String],
        out_rel: &Path,
        full_page: bool,
    ) -> Result<Vec<String>, CodeFilmError> {
        if sources.is_empty() {
            return Err(CodeFilmError::SandboxRejected(
                "ref_board requires at least one URL or local image source".to_owned(),
            ));
        }
        let out_path = confine_project_path(project_root, out_rel)?;
        let mut args = vec![self
            .script_path("ref_board.py")
            .to_string_lossy()
            .into_owned()];

        for src in sources {
            let trimmed = src.trim();
            if looks_like_url_or_scheme(trimmed) {
                let safe_url = validate_ref_board_url(trimmed)?;
                args.push(safe_url);
            } else {
                let confined = confine_project_path(project_root, Path::new(trimmed))?;
                validate_design_asset_path(&confined)?;
                args.push(confined.to_string_lossy().into_owned());
            }
        }
        args.push("--out".to_owned());
        args.push(out_path.to_string_lossy().into_owned());
        if full_page {
            args.push("--full".to_owned());
        }
        Ok(args)
    }

    /// Runs `scripts/ref_board.py` after validating all URLs against SSRF (lexical + DNS
    /// pre-flight) and confining local paths.
    pub fn ref_board(
        &self,
        project_root: &Path,
        sources: &[String],
        out_rel: &Path,
        full_page: bool,
    ) -> Result<HuashuCommandOutput, CodeFilmError> {
        let args = self.build_ref_board_args(project_root, sources, out_rel, full_page)?;
        for src in sources {
            let trimmed = src.trim();
            if looks_like_url_or_scheme(trimmed) {
                let host = extract_https_host(trimmed).ok_or_else(|| {
                    CodeFilmError::UrlBlocked(format!(
                        "unable to extract host for ref_board DNS check: {trimmed}"
                    ))
                })?;
                validate_ref_board_dns(host)?;
            }
        }
        let mut cmd = self.build_python_command(project_root, Some(project_root), &args, true)?;
        run_bounded_output(
            &mut cmd,
            DEFAULT_EXECUTION_TIMEOUT,
            "huashu-design ref_board",
        )
    }

    fn build_python_command(
        &self,
        workdir: &Path,
        project_root: Option<&Path>,
        args: &[String],
        allow_network: bool,
    ) -> Result<Command, CodeFilmError> {
        let py_path = require_venv_python(&self.venv_dir, "huashu-design")?;
        let py_str = py_path.to_str().ok_or_else(|| {
            CodeFilmError::SandboxRejected(format!(
                "non-UTF-8 python path rejected: {}",
                py_path.display()
            ))
        })?;
        let extra_env = self.collect_shared_env(project_root);

        if allow_network {
            let mut cmd = sanitized_command(py_str, workdir);
            for (k, v) in extra_env {
                cmd.env(k, v);
            }
            cmd.args(args);
            return Ok(cmd);
        }

        let mut readonly_binds = self.collect_shared_ro_binds();
        if self.venv_dir.exists() {
            readonly_binds.push(self.venv_dir.clone());
        }
        readonly_binds.extend(runtime_prefixes_for_binary(&py_path));
        let extra_path_dirs = self.collect_node_path_dirs();
        let writable_binds = project_root.map_or_else(Vec::new, |root| vec![root.to_path_buf()]);

        let cfg = OfflineBwrapConfig {
            program: py_str,
            workdir,
            rw_binds: writable_binds,
            ro_binds: readonly_binds,
            ro_bind_to: Vec::new(),
            extra_env,
            extra_path_dirs,
        };
        let mut cmd = offline_bwrap_command(&cfg)?;
        cmd.args(args);
        Ok(cmd)
    }

    fn build_node_command(
        &self,
        workdir: &Path,
        project_root: Option<&Path>,
        args: &[String],
    ) -> Result<Command, CodeFilmError> {
        let node = self.node_bin.as_ref().ok_or_else(|| {
            CodeFilmError::SandboxRejected("node binary not available for huashu-design".to_owned())
        })?;
        let resolved_node = std::fs::canonicalize(node).unwrap_or_else(|_| node.clone());
        let node_str = resolved_node.to_str().ok_or_else(|| {
            CodeFilmError::SandboxRejected(format!(
                "non-UTF-8 node path rejected: {}",
                resolved_node.display()
            ))
        })?;

        let extra_env = self.collect_shared_env(project_root);
        let mut readonly_binds = self.collect_shared_ro_binds();
        readonly_binds.extend(runtime_prefixes_for_binary(&resolved_node));
        let mut extra_path_dirs = self.collect_node_path_dirs();
        if let Some(dir) = resolved_node.parent()
            && !extra_path_dirs.iter().any(|p| p == dir)
        {
            extra_path_dirs.push(dir.to_path_buf());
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
        let mut cmd = offline_bwrap_command(&cfg)?;
        cmd.args(args);
        Ok(cmd)
    }

    fn collect_shared_env(&self, project_root: Option<&Path>) -> Vec<(String, String)> {
        let mut envs = Vec::new();
        if let Some(root) = project_root {
            let canon = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
            envs.push((
                "HUASHU_DESIGN_HOME".to_owned(),
                canon.join(".huashu-design").to_string_lossy().into_owned(),
            ));
        }
        if self.node_modules_dir.is_dir() {
            let nm = std::fs::canonicalize(&self.node_modules_dir)
                .unwrap_or_else(|_| self.node_modules_dir.clone());
            envs.push(("NODE_PATH".to_owned(), nm.to_string_lossy().into_owned()));
        }
        if self.chromium_cache_dir.is_dir() {
            let pw = std::fs::canonicalize(&self.chromium_cache_dir)
                .unwrap_or_else(|_| self.chromium_cache_dir.clone());
            envs.push((
                "PLAYWRIGHT_BROWSERS_PATH".to_owned(),
                pw.to_string_lossy().into_owned(),
            ));
        }
        envs.push(("LIBGL_ALWAYS_SOFTWARE".to_owned(), "1".to_owned()));
        envs
    }

    fn collect_shared_ro_binds(&self) -> Vec<PathBuf> {
        let mut binds = Vec::new();
        for candidate in [
            &self.engine_root,
            &self.node_modules_dir,
            &self.chromium_cache_dir,
        ] {
            if candidate.exists() {
                binds.push(candidate.clone());
            }
        }
        if let Some(node) = self.node_bin.as_deref() {
            binds.extend(runtime_prefixes_for_binary(node));
        }
        if let Some(browser) = find_browser() {
            binds.extend(runtime_prefixes_for_binary(&browser));
        }
        binds
    }

    fn collect_node_path_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(node) = self.node_bin.as_deref() {
            let resolved = std::fs::canonicalize(node).unwrap_or_else(|_| node.to_path_buf());
            if let Some(parent) = resolved.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
        dirs
    }
}

/// Hard-blocks the `PolyForm` Shield XHS sticker directory (`assets/style-specimens/xhs/_kit/stickers/`,
/// any `_kit/stickers` path segment, any symlink pointing to it, or any HTML/JS/JSON/CSS file
/// referencing `_kit/stickers`).
pub fn validate_design_asset_path(path: &Path) -> Result<(), CodeFilmError> {
    let Some(raw) = path.to_str() else {
        return Err(CodeFilmError::SandboxRejected(format!(
            "non-UTF-8 design asset path rejected: {}",
            path.display()
        )));
    };
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "path traversal rejected in design asset path: {}",
                path.display()
            )));
        }
    }
    reject_ancestor_symlinks(path)?;
    check_polyform_sticker_str(raw, path)?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink design asset rejected: {}",
                path.display()
            )));
        }
        let canon = std::fs::canonicalize(path)?;
        if let Some(canon_str) = canon.to_str() {
            check_polyform_sticker_str(canon_str, &canon)?;
        }
        if meta.is_file() {
            scan_design_source_content(&canon)?;
        } else if meta.is_dir() {
            scan_design_dir_rec(&canon)?;
        }
    }
    Ok(())
}

fn scan_design_dir_rec(dir: &Path) -> Result<(), CodeFilmError> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink rejected inside huashu-design directory: {}",
                path.display()
            )));
        }
        if meta.is_dir()
            && let Some(name) = entry.file_name().to_str()
            && matches!(name, "node_modules" | ".git" | ".huashu-design" | "target")
        {
            continue;
        }
        if let Some(raw) = path.to_str() {
            check_polyform_sticker_str(raw, &path)?;
        }
        if meta.is_dir() {
            scan_design_dir_rec(&path)?;
        } else if meta.is_file() {
            scan_design_source_content(&path)?;
        }
    }
    Ok(())
}

fn scan_design_source_content(path: &Path) -> Result<(), CodeFilmError> {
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
    let content = read_file_bounded_lossy(path, MAX_ASSET_CONTENT_SCAN_BYTES)?;
    let lower = content.replace('\\', "/").to_ascii_lowercase();
    if lower.contains("_kit/stickers") {
        return Err(CodeFilmError::SandboxRejected(format!(
            "PolyForm Shield XHS sticker reference (_kit/stickers) is hard-blocked in {}",
            path.display()
        )));
    }
    Ok(())
}

fn check_polyform_sticker_str(raw: &str, display_path: &Path) -> Result<(), CodeFilmError> {
    let normalized = raw.replace('\\', "/").to_ascii_lowercase();
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    for pair in segments.windows(2) {
        if pair[0] == "_kit" && pair[1] == "stickers" {
            return Err(CodeFilmError::SandboxRejected(format!(
                "PolyForm Shield XHS sticker directory (_kit/stickers) is hard-blocked: {}",
                display_path.display()
            )));
        }
    }
    if normalized.contains("assets/style-specimens/xhs/_kit/stickers") {
        return Err(CodeFilmError::SandboxRejected(format!(
            "PolyForm Shield XHS sticker directory is hard-blocked: {}",
            display_path.display()
        )));
    }
    Ok(())
}

/// Strict SSRF, loopback, private-IP, obfuscated-IP, and scheme validator for `ref_board.py` URLs
/// and `offline.py` allowed origins.
///
/// Only public `https://` URLs with no userinfo, no loopback/private/link-local/CGNAT/ULA/mapped
/// IP addresses, no `.localhost`/`.local`/`.internal` hostnames, and no decimal/octal/hex
/// obfuscated numeric IP addresses are permitted.
pub fn validate_ref_board_url(raw: &str) -> Result<String, CodeFilmError> {
    if raw != raw.trim() || raw.is_empty() {
        return Err(CodeFilmError::UrlBlocked(
            "URL must be non-empty with no leading or trailing whitespace".to_owned(),
        ));
    }
    if has_shell_metacharacters(raw) || raw.chars().any(char::is_control) {
        return Err(CodeFilmError::UrlBlocked(format!(
            "URL contains forbidden control or shell characters: {raw}"
        )));
    }

    let Some(rest) = raw
        .strip_prefix("https://")
        .or_else(|| {
            let prefix_len = "https://".len();
            if raw
                .get(..prefix_len)
                .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
            {
                raw.get(prefix_len..)
            } else {
                None
            }
        })
    else {
        return Err(CodeFilmError::UrlBlocked(format!(
            "only https:// URLs are permitted: {raw}"
        )));
    };

    let authority_end = rest
        .find(['/', '?', '#'])
        .unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(CodeFilmError::UrlBlocked(format!(
            "URL is missing a host: {raw}"
        )));
    }
    if authority.contains('@') {
        return Err(CodeFilmError::UrlBlocked(format!(
            "URL userinfo ('@') is rejected: {raw}"
        )));
    }

    let (host, port_opt) = split_host_and_port(authority, raw)?;
    if let Some(port_str) = port_opt {
        let port: u16 = port_str.parse().map_err(|_| {
            CodeFilmError::UrlBlocked(format!("invalid port in URL: {raw}"))
        })?;
        if port == 0 {
            return Err(CodeFilmError::UrlBlocked(format!(
                "port 0 is rejected in URL: {raw}"
            )));
        }
    }

    validate_public_host(host, raw)?;
    Ok(raw.to_owned())
}

/// Validates the remote origin allowlist policy for `scripts/offline.py`.
///
/// - When `allow_remote_origins` is `false`, returns an empty allowlist (zero remote origins).
/// - When `allow_remote_origins` is `true`, requires a non-empty list of valid `https://` public
///   origins (each checked with `validate_ref_board_url` and containing no path, query, or fragment).
pub fn validate_offline_origin_allowlist(
    allowed_origins: &[String],
    allow_remote_origins: bool,
) -> Result<Vec<String>, CodeFilmError> {
    if !allow_remote_origins {
        return Ok(Vec::new());
    }
    if allowed_origins.is_empty() {
        return Err(CodeFilmError::UrlBlocked(
            "allow_remote_origins=true requires a non-empty https:// origin allowlist".to_owned(),
        ));
    }
    let mut normalized = Vec::with_capacity(allowed_origins.len());
    for raw in allowed_origins {
        let validated = validate_ref_board_url(raw)?;
        let without_scheme = validated.get("https://".len()..).unwrap_or("");
        let trimmed = without_scheme.trim_end_matches('/');
        if trimmed.contains(['/', '?', '#']) {
            return Err(CodeFilmError::UrlBlocked(format!(
                "allowed origin must not include a path, query, or fragment: {raw}"
            )));
        }
        normalized.push(format!("https://{}", trimmed.to_ascii_lowercase()));
    }
    Ok(normalized)
}

/// Scans an HTML file (and any local `<link rel="stylesheet">` CSS files plus inline `<style>`
/// blocks and nested local `@import` stylesheets up to depth 4) for external URLs (ignoring exact
/// benign SVG/XLink `xmlns` attribute assignments). Enforces a 4 MiB bounded file cap, refuses
/// symlinks, and rejects non-HTTPS schemes (`http://`, `ftp://`, `ws://`, `wss://`, `file://`),
/// protocol-relative URLs (`//<host>`), and any `https://` origin not present in `allowed_origins`.
pub fn check_html_remote_origins(
    html_path: &Path,
    allowed_origins: &[String],
) -> Result<(), CodeFilmError> {
    let default_root = html_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    check_html_remote_origins_in_root(default_root, html_path, allowed_origins)
}

fn check_html_remote_origins_in_root(
    project_root: &Path,
    html_path: &Path,
    allowed_origins: &[String],
) -> Result<(), CodeFilmError> {
    let canonical_root = std::fs::canonicalize(project_root)?;
    let raw = read_regular_file_bounded_utf8(html_path, MAX_HTML_CSS_SCAN_BYTES)?;
    scan_text_remote_urls(&raw, allowed_origins, "HTML")?;

    let html_dir = html_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(std::fs::canonicalize)
        .transpose()?
        .unwrap_or_else(|| canonical_root.clone());

    let mut visited_css: HashSet<PathBuf> = HashSet::new();

    // Scan inline <style> blocks for CSS @import and url(...) references.
    for style_body in extract_inline_style_blocks(&raw) {
        scan_css_content(
            style_body,
            &html_dir,
            &canonical_root,
            allowed_origins,
            0,
            &mut visited_css,
        )?;
    }

    // Scan local <link ... rel="stylesheet" ... href="..."> stylesheets confined inside project_root.
    for href in extract_stylesheet_link_hrefs(&raw) {
        if let Some(css_path) =
            resolve_confined_css_target(&href, &html_dir, &canonical_root, allowed_origins)?
        {
            scan_css_file(
                &css_path,
                &canonical_root,
                allowed_origins,
                0,
                &mut visited_css,
            )?;
        }
    }

    Ok(())
}

fn read_regular_file_bounded_utf8(path: &Path, max_bytes: usize) -> Result<String, CodeFilmError> {
    reject_ancestor_symlinks(path)?;
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "refusing symlink or non-regular file during origin scan: {}",
            path.display()
        )));
    }
    if meta.len() > max_bytes as u64 {
        return Err(CodeFilmError::SandboxRejected(format!(
            "file exceeds {max_bytes} byte scan limit: {}",
            path.display()
        )));
    }
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take((max_bytes + 1) as u64).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(CodeFilmError::SandboxRejected(format!(
            "file exceeded {max_bytes} byte scan limit while reading: {}",
            path.display()
        )));
    }
    String::from_utf8(buf).map_err(|_| {
        CodeFilmError::SandboxRejected(format!(
            "non-UTF-8 bytes rejected during origin scan: {}",
            path.display()
        ))
    })
}

fn scan_text_remote_urls(
    raw: &str,
    allowed_origins: &[String],
    context: &str,
) -> Result<(), CodeFilmError> {
    let cleaned = raw
        .replace("xmlns=\"http://www.w3.org/2000/svg\"", "xmlns=\"\"")
        .replace("xmlns='http://www.w3.org/2000/svg'", "xmlns=''")
        .replace(
            "xmlns:xlink=\"http://www.w3.org/1999/xlink\"",
            "xmlns:xlink=\"\"",
        )
        .replace(
            "xmlns:xlink='http://www.w3.org/1999/xlink'",
            "xmlns:xlink=''",
        );
    let lower = cleaned.to_ascii_lowercase();

    for scheme in ["http://", "https://", "ftp://", "ws://", "wss://", "file://"] {
        let mut cursor = 0usize;
        while let Some(rel_idx) = lower[cursor..].find(scheme) {
            let start = cursor + rel_idx;
            let tail = &cleaned[start..];
            let end_offset = tail
                .find(|c: char| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | ',' | '`' | ';'
                        )
                })
                .unwrap_or(tail.len());
            let found_url = &tail[..end_offset];
            // Advance immediately past the matched scheme so every embedded URL is inspected.
            cursor = start + scheme.len();

            if scheme != "https://" {
                return Err(CodeFilmError::UrlBlocked(format!(
                    "non-HTTPS remote URL blocked in {context} before offline.py: {found_url}"
                )));
            }
            validate_https_origin_in_allowlist(found_url, allowed_origins)?;
        }
    }

    check_protocol_relative_urls(&cleaned, &lower)?;
    Ok(())
}

fn validate_https_origin_in_allowlist(
    found_url: &str,
    allowed_origins: &[String],
) -> Result<(), CodeFilmError> {
    let after_scheme = found_url.get("https://".len()..).unwrap_or("");
    let auth_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let origin = format!("https://{}", after_scheme[..auth_end].to_ascii_lowercase());
    if !allowed_origins.iter().any(|allowed| allowed == &origin) {
        return Err(CodeFilmError::UrlBlocked(format!(
            "remote origin '{origin}' is not on the offline.py allowlist (found {found_url})"
        )));
    }
    Ok(())
}

fn check_single_css_url(
    raw_target: &str,
    allowed_origins: &[String],
    label: &str,
) -> Result<(), CodeFilmError> {
    let trimmed = raw_target.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:") || lower.starts_with('#') {
        return Ok(());
    }
    if lower.starts_with("//") {
        return Err(CodeFilmError::UrlBlocked(format!(
            "protocol-relative remote URL blocked in CSS {label}: {trimmed}"
        )));
    }
    if lower.starts_with("https://") {
        return validate_https_origin_in_allowlist(trimmed, allowed_origins);
    }
    if looks_like_url_or_scheme(trimmed) {
        return Err(CodeFilmError::UrlBlocked(format!(
            "non-HTTPS remote URL blocked in CSS {label}: {trimmed}"
        )));
    }
    Ok(())
}

fn scan_css_file(
    css_path: &Path,
    canonical_root: &Path,
    allowed_origins: &[String],
    depth: usize,
    visited: &mut HashSet<PathBuf>,
) -> Result<(), CodeFilmError> {
    if depth > MAX_CSS_IMPORT_DEPTH {
        return Err(CodeFilmError::UrlBlocked(format!(
            "CSS @import nesting exceeded maximum depth of {MAX_CSS_IMPORT_DEPTH}: {}",
            css_path.display()
        )));
    }
    let canon_css = std::fs::canonicalize(css_path)?;
    if !canon_css.starts_with(canonical_root) {
        return Err(CodeFilmError::SandboxRejected(format!(
            "stylesheet escapes project_root: {}",
            css_path.display()
        )));
    }
    if !visited.insert(canon_css.clone()) {
        return Ok(());
    }
    let content = read_regular_file_bounded_utf8(css_path, MAX_HTML_CSS_SCAN_BYTES)?;
    let css_dir = canon_css
        .parent()
        .unwrap_or(canonical_root)
        .to_path_buf();
    scan_css_content(
        &content,
        &css_dir,
        canonical_root,
        allowed_origins,
        depth,
        visited,
    )
}

fn scan_css_content(
    css_text: &str,
    base_dir: &Path,
    canonical_root: &Path,
    allowed_origins: &[String],
    depth: usize,
    visited: &mut HashSet<PathBuf>,
) -> Result<(), CodeFilmError> {
    scan_text_remote_urls(css_text, allowed_origins, "CSS")?;

    let stripped = strip_css_comments(css_text);
    for url_target in extract_css_urls(&stripped) {
        check_single_css_url(&url_target, allowed_origins, "url()")?;
    }

    for import_target in extract_css_imports(&stripped) {
        check_single_css_url(&import_target, allowed_origins, "@import")?;
        let trimmed = import_target.trim();
        let lower = trimmed.to_ascii_lowercase();
        if trimmed.is_empty()
            || lower.starts_with("data:")
            || lower.starts_with('#')
            || looks_like_url_or_scheme(trimmed)
        {
            continue;
        }
        let next_depth = depth + 1;
        if next_depth > MAX_CSS_IMPORT_DEPTH {
            return Err(CodeFilmError::UrlBlocked(format!(
                "CSS @import nesting exceeded maximum depth of {MAX_CSS_IMPORT_DEPTH} at '{trimmed}'"
            )));
        }
        if let Some(child_css) =
            resolve_confined_css_target(trimmed, base_dir, canonical_root, allowed_origins)?
        {
            scan_css_file(
                &child_css,
                canonical_root,
                allowed_origins,
                next_depth,
                visited,
            )?;
        }
    }

    Ok(())
}

fn resolve_confined_css_target(
    raw_ref: &str,
    base_dir: &Path,
    canonical_root: &Path,
    allowed_origins: &[String],
) -> Result<Option<PathBuf>, CodeFilmError> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Ok(None);
    }
    if trimmed.to_ascii_lowercase().starts_with("data:") {
        return Ok(None);
    }
    if looks_like_url_or_scheme(trimmed) {
        check_single_css_url(trimmed, allowed_origins, "stylesheet")?;
        return Ok(None);
    }
    let without_query = trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    if without_query.is_empty() {
        return Ok(None);
    }
    if has_shell_metacharacters(without_query) || without_query.chars().any(char::is_control) {
        return Err(CodeFilmError::UrlBlocked(format!(
            "invalid characters in local stylesheet reference: {raw_ref}"
        )));
    }

    let candidate_path = Path::new(without_query);
    if candidate_path.is_absolute() {
        let confined = confine_project_path(canonical_root, candidate_path)?;
        if let Ok(meta) = std::fs::symlink_metadata(&confined) {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "refusing symlink or non-regular stylesheet: {}",
                    confined.display()
                )));
            }
            return Ok(Some(confined));
        }
        return Ok(None);
    }

    let rel_base = base_dir
        .strip_prefix(canonical_root)
        .map_err(|_| {
            CodeFilmError::SandboxRejected(format!(
                "base directory {} escapes project_root {}",
                base_dir.display(),
                canonical_root.display()
            ))
        })?;

    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    for comp in rel_base.components() {
        if let Component::Normal(seg) = comp {
            stack.push(seg.to_os_string());
        }
    }
    for comp in candidate_path.components() {
        match comp {
            Component::Normal(seg) => stack.push(seg.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(CodeFilmError::SandboxRejected(format!(
                        "local stylesheet path escapes project_root: {raw_ref}"
                    )));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "disallowed path component in local stylesheet: {raw_ref}"
                )));
            }
        }
    }
    if stack.is_empty() {
        return Ok(None);
    }

    let mut cur = canonical_root.to_path_buf();
    for seg in &stack {
        cur.push(seg);
        if let Ok(meta) = std::fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            return Err(CodeFilmError::SandboxRejected(format!(
                "symlink rejected in local stylesheet path: {}",
                cur.display()
            )));
        }
    }

    if let Ok(meta) = std::fs::symlink_metadata(&cur) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "refusing symlink or non-regular stylesheet: {}",
                cur.display()
            )));
        }
        let canon = std::fs::canonicalize(&cur)?;
        if !canon.starts_with(canonical_root) {
            return Err(CodeFilmError::SandboxRejected(format!(
                "local stylesheet escapes project_root: {}",
                cur.display()
            )));
        }
        return Ok(Some(cur));
    }

    Ok(None)
}

fn extract_inline_style_blocks(html: &str) -> Vec<&str> {
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("<style") {
        let start = cursor + rel;
        let after_tag = start + "<style".len();
        let next_ok = bytes
            .get(after_tag)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>');
        if !next_ok {
            cursor = after_tag;
            continue;
        }
        let Some(open_end_rel) = lower[after_tag..].find('>') else {
            break;
        };
        let content_start = after_tag + open_end_rel + 1;
        let Some(close_rel) = lower[content_start..].find("</style") else {
            blocks.push(&html[content_start..]);
            break;
        };
        let content_end = content_start + close_rel;
        blocks.push(&html[content_start..content_end]);
        cursor = content_end + "</style".len();
    }
    blocks
}

fn extract_stylesheet_link_hrefs(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut hrefs = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("<link") {
        let start = cursor + rel;
        let after_name = start + "<link".len();
        let next_ok = bytes
            .get(after_name)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'/' || *b == b'>');
        if !next_ok {
            cursor = after_name;
            continue;
        }
        let mut idx = after_name;
        let mut quote: Option<u8> = None;
        let mut tag_end = None;
        while idx < bytes.len() {
            let b = bytes[idx];
            match quote {
                Some(q) if b == q => quote = None,
                None if b == b'"' || b == b'\'' => quote = Some(b),
                None if b == b'>' => {
                    tag_end = Some(idx);
                    break;
                }
                Some(_) | None => {}
            }
            idx += 1;
        }
        let Some(end_pos) = tag_end else {
            break;
        };
        let attrs_str = &html[after_name..end_pos];
        if let Some(href) = parse_stylesheet_link_attrs(attrs_str) {
            hrefs.push(href);
        }
        cursor = end_pos + 1;
    }
    hrefs
}

fn parse_stylesheet_link_attrs(attrs: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    let mut is_stylesheet = false;
    let mut href_val: Option<String> = None;

    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = attrs[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let slice = &attrs[v_start..i];
                if i < bytes.len() && bytes[i] == q {
                    i += 1;
                }
                Some(slice.to_owned())
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                let raw = attrs[v_start..i].trim_end_matches('/');
                Some(raw.to_owned())
            }
        } else {
            None
        };

        if name == "rel"
            && let Some(ref rel_str) = val
            && rel_str
                .split_ascii_whitespace()
                .any(|tok| tok.eq_ignore_ascii_case("stylesheet"))
        {
            is_stylesheet = true;
        } else if name == "href"
            && let Some(h) = val
        {
            href_val = Some(h);
        }
    }

    if is_stylesheet { href_val } else { None }
}

fn strip_css_comments(css: &str) -> String {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut i = 0usize;
    let mut copy_from = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 1;
                if i < bytes.len() {
                    if let Some(ch) = css[i..].chars().next() {
                        i += ch.len_utf8();
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            if b == q || b == b'\n' || b == b'\r' {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            out.push_str(&css[copy_from..i]);
            out.push(' ');
            let after_open = i + 2;
            if let Some(rel_end) = css[after_open..].find("*/") {
                i = after_open + rel_end + 2;
                copy_from = i;
            } else {
                return out;
            }
            continue;
        }
        i += 1;
    }
    out.push_str(&css[copy_from..]);
    out
}

fn extract_css_imports(css: &str) -> Vec<String> {
    let lower = css.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut imports = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("@import") {
        let start = cursor + rel;
        let after = start + "@import".len();
        cursor = after;
        let boundary_ok = bytes
            .get(after)
            .is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'"' | b'\''));
        if !boundary_ok {
            continue;
        }
        let tail = css[after..].trim_start();
        if let Some(first) = tail.chars().next() {
            if first == '"' || first == '\'' {
                if let Some(val) = parse_css_quoted_string(tail) {
                    imports.push(val);
                }
            } else if tail
                .get(..4)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("url("))
                && let Some(val) = parse_css_url_arg(&tail[4..])
            {
                imports.push(val);
            }
        }
    }
    imports
}

fn extract_css_urls(css: &str) -> Vec<String> {
    let lower = css.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut urls = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("url(") {
        let start = cursor + rel;
        cursor = start + 4;
        if start > 0 {
            let prev = bytes[start - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' {
                continue;
            }
        }
        if let Some(val) = parse_css_url_arg(&css[cursor..]) {
            urls.push(val);
        }
    }
    urls
}

fn parse_css_quoted_string(s: &str) -> Option<String> {
    let mut chars = s.chars();
    let quote = chars.next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for ch in chars {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

fn parse_css_url_arg(after_open_paren: &str) -> Option<String> {
    let trimmed = after_open_paren.trim_start();
    if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        return parse_css_quoted_string(trimmed);
    }
    let end = trimmed.find(')')?;
    Some(trimmed[..end].trim().to_owned())
}

fn check_protocol_relative_urls(cleaned: &str, lower: &str) -> Result<(), CodeFilmError> {
    let bytes = lower.as_bytes();
    let mut cursor = 0usize;
    while let Some(rel_idx) = lower[cursor..].find("//") {
        let start = cursor + rel_idx;
        cursor = start + 2;

        // Skip `scheme://` occurrences (already handled by explicit scheme scanning).
        if start > 0 && bytes[start - 1] == b':' {
            continue;
        }
        let Some(&next_b) = bytes.get(start + 2) else {
            continue;
        };
        // Protocol-relative hostnames start with ASCII alphanumeric or `[` (IPv6); this skips
        // standard JS comments like `// comment` or `///`.
        if !(next_b.is_ascii_alphanumeric() || next_b == b'[') {
            continue;
        }

        let before = &lower[..start];
        let prev_same_line = before.trim_end_matches([' ', '\t']).as_bytes().last().copied();
        let prev_any_ws = before.trim_end().as_bytes().last().copied();

        let tail = &cleaned[start..];
        let end_offset = tail
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | ',' | '`' | ';'
                    )
            })
            .unwrap_or(tail.len());
        let candidate = &tail[..end_offset];
        let host_and_rest = candidate.get(2..).unwrap_or("");

        let is_direct_url_context =
            matches!(prev_any_ws, Some(b'"' | b'\'' | b'(')) || prev_same_line == Some(b'=');
        let is_comma_srcset_context = prev_any_ws == Some(b',')
            && (next_b == b'['
                || host_and_rest.contains('.')
                || host_and_rest.contains('/')
                || host_and_rest.contains(':'));

        if is_direct_url_context || is_comma_srcset_context {
            return Err(CodeFilmError::UrlBlocked(format!(
                "protocol-relative remote URL blocked in HTML before offline.py: {candidate}"
            )));
        }
    }
    Ok(())
}

fn split_host_and_port<'a>(
    authority: &'a str,
    full_url: &str,
) -> Result<(&'a str, Option<&'a str>), CodeFilmError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some(close_idx) = rest.find(']') else {
            return Err(CodeFilmError::UrlBlocked(format!(
                "unterminated IPv6 bracket in URL: {full_url}"
            )));
        };
        let host = &rest[..close_idx];
        let after = &rest[close_idx + 1..];
        if after.is_empty() {
            return Ok((host, None));
        }
        let Some(port) = after.strip_prefix(':') else {
            return Err(CodeFilmError::UrlBlocked(format!(
                "unexpected characters after IPv6 host in URL: {full_url}"
            )));
        };
        return Ok((host, Some(port)));
    }
    if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') {
            return Err(CodeFilmError::UrlBlocked(format!(
                "unbracketed IPv6 literal rejected in URL: {full_url}"
            )));
        }
        return Ok((host, Some(port)));
    }
    Ok((authority, None))
}

fn validate_public_host(raw_host: &str, full_url: &str) -> Result<(), CodeFilmError> {
    let host = raw_host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err(CodeFilmError::UrlBlocked(format!(
            "empty host in URL: {full_url}"
        )));
    }

    if host == "localhost"
        || host.ends_with(".localhost")
        || host.strip_suffix(".local").is_some()
        || host.ends_with(".internal")
        || host.ends_with(".home.arpa")
    {
        return Err(CodeFilmError::UrlBlocked(format!(
            "local or internal hostname '{host}' rejected: {full_url}"
        )));
    }

    // Standard IPv6 literal.
    if let Ok(v6) = host.parse::<Ipv6Addr>() {
        if !is_public_ipv6(v6) {
            return Err(CodeFilmError::UrlBlocked(format!(
                "non-public IPv6 address '{v6}' rejected: {full_url}"
            )));
        }
        return Ok(());
    }

    // Standard IPv4 literal.
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        if !is_public_ipv4(v4) {
            return Err(CodeFilmError::UrlBlocked(format!(
                "non-public IPv4 address '{v4}' rejected: {full_url}"
            )));
        }
        return Ok(());
    }

    // Reject obfuscated decimal, octal, hex, or shorthand numeric IPv4 literals
    // (e.g., 2130706433, 0x7f000001, 0177.0.0.1, 127.1, 10.1).
    if is_obfuscated_numeric_ip(&host) {
        return Err(CodeFilmError::UrlBlocked(format!(
            "obfuscated numeric IP host '{host}' rejected: {full_url}"
        )));
    }

    // Reject single-label hostnames (e.g., http-style internal service names like `metadata`).
    if !host.contains('.') {
        return Err(CodeFilmError::UrlBlocked(format!(
            "single-label non-FQDN host '{host}' rejected: {full_url}"
        )));
    }

    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
    {
        return Err(CodeFilmError::UrlBlocked(format!(
            "invalid hostname characters in '{host}': {full_url}"
        )));
    }

    Ok(())
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let is_loopback = o[0] == 127;
    let is_unspecified = o[0] == 0;
    let is_private_10 = o[0] == 10;
    let is_private_172 = o[0] == 172 && (16..=31).contains(&o[1]);
    let is_private_192 = o[0] == 192 && o[1] == 168;
    let is_ietf_protocol = o[0] == 192 && o[1] == 0 && o[2] == 0;
    let is_link_local = o[0] == 169 && o[1] == 254;
    let is_cgnat = o[0] == 100 && (64..=127).contains(&o[1]);
    let is_multicast_or_reserved = o[0] >= 224;
    let is_benchmark = o[0] == 198 && (o[1] == 18 || o[1] == 19);
    let is_doc = (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113);

    !(is_loopback
        || is_unspecified
        || is_private_10
        || is_private_172
        || is_private_192
        || is_ietf_protocol
        || is_link_local
        || is_cgnat
        || is_multicast_or_reserved
        || is_benchmark
        || is_doc)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let segs = ip.segments();
    // ULA fc00::/7
    if (segs[0] & 0xfe00) == 0xfc00 {
        return false;
    }
    // Link-local fe80::/10
    if (segs[0] & 0xffc0) == 0xfe80 {
        return false;
    }
    // Site-local deprecated fec0::/10
    if (segs[0] & 0xffc0) == 0xfec0 {
        return false;
    }
    // IPv4-mapped (::ffff:0:0/96) or IPv4-compatible (::/96)
    if segs[0..5] == [0, 0, 0, 0, 0] && (segs[5] == 0xffff || segs[5] == 0) {
        return false;
    }
    // SIIT IPv4-translated (::ffff:0:0:0/96)
    if segs[0..4] == [0, 0, 0, 0] && segs[4] == 0xffff && segs[5] == 0 {
        return false;
    }
    // 6to4 (2002::/16)
    if segs[0] == 0x2002 {
        return false;
    }
    // Teredo (2001::/32)
    if segs[0] == 0x2001 && segs[1] == 0x0000 {
        return false;
    }
    // Discard-only (100::/64)
    if segs[0] == 0x0100 && segs[1..4] == [0, 0, 0] {
        return false;
    }
    // NAT64 well-known prefix 64:ff9b::/96
    if segs[0] == 0x0064 && segs[1] == 0xff9b {
        return false;
    }
    // Documentation 2001:db8::/32
    if segs[0] == 0x2001 && segs[1] == 0x0db8 {
        return false;
    }
    true
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn extract_https_host(raw: &str) -> Option<&str> {
    let prefix_len = "https://".len();
    let rest = raw
        .get(..prefix_len)
        .filter(|p| p.eq_ignore_ascii_case("https://"))
        .and_then(|_| raw.get(prefix_len..))?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    split_host_and_port(authority, raw).ok().map(|(host, _)| host)
}

fn validate_ref_board_dns(host: &str) -> Result<(), CodeFilmError> {
    let clean_host = host.trim().trim_end_matches('.');
    if clean_host.is_empty() {
        return Err(CodeFilmError::UrlBlocked(
            "empty host for DNS pre-flight check".to_owned(),
        ));
    }
    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        if !is_public_ip(ip) {
            return Err(CodeFilmError::UrlBlocked(format!(
                "host '{clean_host}' is a non-public IP address '{ip}'"
            )));
        }
        return Ok(());
    }

    let owned_host = clean_host.to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let res = (owned_host.as_str(), 443u16)
            .to_socket_addrs()
            .map(|iter| iter.map(|addr| addr.ip()).collect::<Vec<IpAddr>>());
        let _ = tx.send(res);
    });

    let ips = match rx.recv_timeout(DNS_LOOKUP_TIMEOUT) {
        Ok(Ok(ips)) => ips,
        Ok(Err(err)) => {
            return Err(CodeFilmError::UrlBlocked(format!(
                "DNS lookup failed closed for host '{clean_host}': {err}"
            )));
        }
        Err(_) => {
            return Err(CodeFilmError::UrlBlocked(format!(
                "DNS lookup timed out after {}s for host '{clean_host}'",
                DNS_LOOKUP_TIMEOUT.as_secs()
            )));
        }
    };

    if ips.is_empty() {
        return Err(CodeFilmError::UrlBlocked(format!(
            "DNS lookup returned zero addresses for host '{clean_host}'"
        )));
    }
    for ip in ips {
        if !is_public_ip(ip) {
            return Err(CodeFilmError::UrlBlocked(format!(
                "host '{clean_host}' resolved to non-public IP address '{ip}'"
            )));
        }
    }
    Ok(())
}

fn is_obfuscated_numeric_ip(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    parts.iter().all(|part| is_numeric_ip_component(part))
}

fn is_numeric_ip_component(part: &str) -> bool {
    if part.is_empty() {
        return false;
    }
    if let Some(hex) = part.strip_prefix("0x") {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    part.bytes().all(|b| b.is_ascii_digit())
}

/// Returns `true` if `s` looks like a URL, protocol-relative reference (`//...`), or carries an
/// RFC 3986 scheme prefix (`scheme:...`, length >= 2) before any path separator.
pub fn looks_like_url_or_scheme(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.starts_with("//") || trimmed.contains("://") {
        return true;
    }
    let Some(colon_idx) = trimmed.find(':') else {
        return false;
    };
    let prefix = &trimmed[..colon_idx];
    if prefix.len() < 2 || prefix.contains(['/', '\\']) {
        return false;
    }
    let bytes = prefix.as_bytes();
    bytes[0].is_ascii_alphabetic()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn validate_dimensions(raw: &str, label: &str) -> Result<(), CodeFilmError> {
    let Some((w_str, h_str)) = raw.split_once(['x', 'X']) else {
        return Err(CodeFilmError::SandboxRejected(format!(
            "invalid {label} format (expected WxH): '{raw}'"
        )));
    };
    let w: u32 = w_str.parse().map_err(|_| {
        CodeFilmError::SandboxRejected(format!("invalid {label} width: '{raw}'"))
    })?;
    let h: u32 = h_str.parse().map_err(|_| {
        CodeFilmError::SandboxRejected(format!("invalid {label} height: '{raw}'"))
    })?;
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err(CodeFilmError::SandboxRejected(format!(
            "{label} dimensions out of range: '{raw}'"
        )));
    }
    Ok(())
}

fn humanize_specimen_stem(stem: &str) -> String {
    stem.split('-')
        .skip_while(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        .filter(|p| !p.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                None => String::new(),
                Some(c) => format!("{}{}", c.to_ascii_uppercase(), chars.as_str()),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ref_board_url_blocks_ssrf_loopback_private_ipv6_and_obfuscated_ips() {
        let blocked = [
            "http://example.com",
            "file:///etc/passwd",
            "ftp://example.com/a.png",
            "javascript:alert(1)",
            "data:text/html,hi",
            "https://user:pass@example.com/a",
            "https://localhost/admin",
            "https://sub.localhost/admin",
            "https://printer.local/",
            "https://service.internal/metrics",
            "https://metadata/",
            "https://127.0.0.1/",
            "https://127.0.0.2:8080/x",
            "https://0.0.0.0/",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.1/",
            "https://172.16.0.1/",
            "https://172.31.255.254/",
            "https://192.168.1.1/",
            "https://100.64.0.1/",
            "https://[::1]/",
            "https://[::]/",
            "https://[fc00::1]/",
            "https://[fd12:3456::1]/",
            "https://[fe80::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://[::ffff:169.254.169.254]/",
            "https://2130706433/",
            "https://0x7f000001/",
            "https://0177.0.0.1/",
            "https://017700000001/",
            "https://127.1/",
            "https://10.1/",
            "https://169.254.43518/",
        ];
        for bad in blocked {
            assert!(
                validate_ref_board_url(bad).is_err(),
                "expected SSRF block for {bad}"
            );
        }

        let allowed = [
            "https://example.com/design",
            "https://fonts.googleapis.com/css2?family=Inter",
            "https://1.1.1.1/cdn",
            "https://[2606:4700:4700::1111]/",
        ];
        for ok in allowed {
            assert!(
                validate_ref_board_url(ok).is_ok(),
                "expected public https URL allowed: {ok}"
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn polyform_shield_xhs_stickers_dir_and_symlinks_are_hard_blocked() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert!(
            validate_design_asset_path(Path::new(
                "assets/style-specimens/xhs/_kit/stickers/star.png"
            ))
            .is_err()
        );
        assert!(validate_design_asset_path(Path::new("foo/_kit/stickers/a.svg")).is_err());

        let stickers = tmp.path().join("_kit/stickers");
        std::fs::create_dir_all(&stickers).expect("stickers dir");
        std::fs::write(stickers.join("cat.png"), b"png").expect("sticker");

        let link = tmp.path().join("innocent_icons");
        std::os::unix::fs::symlink(&stickers, &link).expect("symlink");
        assert!(validate_design_asset_path(&link.join("cat.png")).is_err());
    }

    #[test]
    fn offline_origin_allowlist_defaults_to_offline_and_blocks_unlisted_html_urls() {
        assert_eq!(
            validate_offline_origin_allowlist(&[], false).expect("offline default"),
            Vec::<String>::new()
        );
        assert!(validate_offline_origin_allowlist(&[], true).is_err());
        assert!(
            validate_offline_origin_allowlist(&["https://127.0.0.1".to_owned()], true).is_err()
        );
        assert!(
            validate_offline_origin_allowlist(&["https://cdn.example.com/path".to_owned()], true)
                .is_err()
        );

        let allowed = validate_offline_origin_allowlist(&["https://cdn.example.com".to_owned()], true)
            .expect("valid allowlist");
        assert_eq!(allowed, vec!["https://cdn.example.com".to_owned()]);

        let tmp = tempfile::tempdir().expect("tempdir");
        let html_remote = tmp.path().join("page.html");
        std::fs::write(
            &html_remote,
            "<html><head><link href=\"https://cdn.example.com/a.css\"></head><body><svg xmlns=\"http://www.w3.org/2000/svg\"></svg></body></html>",
        )
        .expect("write html");

        // Offline default rejects the external https://cdn.example.com URL.
        assert!(check_html_remote_origins(&html_remote, &[]).is_err());
        // With explicit allowlist, it passes (and ignores benign SVG xmlns).
        assert!(check_html_remote_origins(&html_remote, &allowed).is_ok());

        // Unlisted origin rejected even when allowlist is non-empty.
        let html_evil = tmp.path().join("evil.html");
        std::fs::write(
            &html_evil,
            "<html><body><img src=\"https://evil.example.net/pixel.png\"></body></html>",
        )
        .expect("write evil");
        assert!(check_html_remote_origins(&html_evil, &allowed).is_err());
    }

    #[test]
    fn list_specimens_discovers_html_pairs_and_skips_kit_stickers() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let xhs = tmp.path().join("assets/style-specimens/xhs");
        std::fs::create_dir_all(xhs.join("_kit/stickers")).expect("stickers");
        std::fs::write(xhs.join("01-specimen-journal.html"), "<html></html>").expect("html");
        std::fs::write(xhs.join("01-specimen-journal.jpg"), b"jpg").expect("jpg");
        std::fs::write(xhs.join("_kit/stickers/blocked.html"), "<html></html>").expect("blocked");

        let adapter = HuashuDesignAdapter::with_paths(
            tmp.path().to_path_buf(),
            tmp.path().join("venv"),
            tmp.path().join("node_modules"),
            tmp.path().join("pw"),
            None,
        );
        let list = adapter.list_specimens(None);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "xhs/01-specimen-journal");
        assert!(list[0].preview_jpg_path.is_some());
    }

    #[test]
    fn cloud_scripts_and_design_arg_builders_work_cleanly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = HuashuDesignAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("venv"),
            tmp.path().join("node_modules"),
            tmp.path().join("pw"),
            None,
        );

        assert!(
            adapter
                .guard_cloud_script("scripts/cloud/tts-doubao.mjs", false)
                .is_err()
        );
        assert!(
            adapter
                .guard_cloud_script("scripts/cloud/ai-review-video.py", false)
                .is_err()
        );
        assert!(
            adapter
                .guard_cloud_script("scripts/cloud/tts-doubao.mjs", true)
                .is_ok()
        );

        let pdf = adapter
            .build_export_deck_pdf_args(
                tmp.path(),
                Path::new("slides"),
                Path::new("out/deck.pdf"),
                Some(1920),
                Some(1080),
            )
            .expect("pdf args");
        assert!(pdf[0].ends_with("scripts/export_deck_pdf.mjs"));

        let pptx_a = adapter
            .build_export_deck_pptx_route_a_args(
                tmp.path(),
                Path::new("slides"),
                Path::new("out/deck.pptx"),
            )
            .expect("pptx route a");
        assert!(pptx_a[0].ends_with("scripts/export_deck_pptx.mjs"));

        let pptx_b = adapter
            .build_export_deck_pptx_route_b_args(
                tmp.path(),
                Path::new("deck.html"),
                Path::new("out/deck.pptx"),
                Some(".slide"),
                Some(3),
            )
            .expect("pptx route b");
        assert!(pptx_b[0].ends_with("scripts/pptx_from_rendered.py"));

        // ref_board blocks SSRF URLs and allows public HTTPS + confined local files.
        assert!(
            adapter
                .build_ref_board_args(
                    tmp.path(),
                    &["https://169.254.169.254/latest".to_owned()],
                    Path::new("refs/board.jpg"),
                    false,
                )
                .is_err()
        );
        let rb = adapter
            .build_ref_board_args(
                tmp.path(),
                &[
                    "https://example.com/design".to_owned(),
                    "refs/local.png".to_owned(),
                ],
                Path::new("refs/board.jpg"),
                true,
            )
            .expect("valid ref_board");
        assert!(rb[0].ends_with("scripts/ref_board.py"));
        assert!(rb.iter().any(|a| a == "--full"));
    }

    #[test]
    fn ref_board_url_handles_multibyte_utf8_without_panicking() {
        for bad in ["aéééé://example.com", "中国中://example.com"] {
            assert!(
                matches!(validate_ref_board_url(bad), Err(CodeFilmError::UrlBlocked(_))),
                "expected UrlBlocked without panic for {bad}"
            );
        }
        assert!(validate_ref_board_url("HTTPS://example.com/ok").is_ok());
    }

    #[test]
    fn check_html_remote_origins_blocks_svg_ns_spoof_srcset_schemes_and_protocol_relative() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let allowlist = validate_offline_origin_allowlist(&["https://cdn.example.com".to_owned()], true)
            .expect("allowlist");

        // 1. Protocol-relative URL blocked in offline mode.
        let proto_rel = tmp.path().join("proto_rel.html");
        std::fs::write(&proto_rel, "<html><script src=\"//evil.example/a.js\"></script></html>")
            .expect("write");
        assert!(matches!(
            check_html_remote_origins(&proto_rel, &[]),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        // 2. Spoofed SVG namespace URLs blocked!
        let svg_userinfo = tmp.path().join("svg_userinfo.html");
        std::fs::write(
            &svg_userinfo,
            "<html><img src=\"http://www.w3.org/2000/svg@127.0.0.1/\"></html>",
        )
        .expect("write");
        assert!(matches!(
            check_html_remote_origins(&svg_userinfo, &[]),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        let svg_host = tmp.path().join("svg_host.html");
        std::fs::write(
            &svg_host,
            "<html><script src=\"http://www.w3.org/2000/svg.evil.com/x.js\"></script></html>",
        )
        .expect("write");
        assert!(matches!(
            check_html_remote_origins(&svg_host, &[]),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        // 3. Comma-delimited srcset URL with unlisted SSRF target blocked even with allowlist!
        let srcset = tmp.path().join("srcset.html");
        std::fs::write(
            &srcset,
            "<html><img srcset=\"https://cdn.example.com/ok.png,https://169.254.169.254/latest/meta-data/\"></html>",
        )
        .expect("write");
        assert!(matches!(
            check_html_remote_origins(&srcset, &allowlist),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        // 4. Non-HTTPS schemes ws://, wss://, ftp://, file:// blocked!
        for (idx, snippet) in [
            "<script>new WebSocket('ws://evil.example/s')</script>",
            "<script>new WebSocket('wss://evil.example/s')</script>",
            "<a href=\"ftp://evil.example/a.zip\">dl</a>",
            "<img src=\"file:///etc/passwd\">",
        ]
        .iter()
        .enumerate()
        {
            let p = tmp.path().join(format!("scheme-{idx}.html"));
            std::fs::write(&p, format!("<html><body>{snippet}</body></html>")).expect("write");
            assert!(
                matches!(
                    check_html_remote_origins(&p, &allowlist),
                    Err(CodeFilmError::UrlBlocked(_))
                ),
                "expected scheme block for {snippet}"
            );
        }

        // 5. Valid SVG xmlns and JS line comments still pass offline mode.
        let valid_svg = tmp.path().join("valid_svg.html");
        std::fs::write(
            &valid_svg,
            "<html><body><svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink='http://www.w3.org/1999/xlink'></svg><script>// normal comment\nconst a = 1; //inline\nconst arr = [\n  1,\n  //TODO\n  2\n];\n</script></body></html>",
        )
        .expect("write");
        assert!(check_html_remote_origins(&valid_svg, &[]).is_ok());
    }

    #[test]
    fn looks_like_url_or_scheme_catches_rfc3986_and_protocol_relative_in_ref_board() {
        for urlish in [
            "http:127.0.0.1",
            "https:127.0.0.1",
            "ftp:127.0.0.1",
            "gopher:127.0.0.1",
            "//127.0.0.1",
            "javascript:alert(1)",
            "data:text/html,hi",
            "file:/etc/passwd",
        ] {
            assert!(
                looks_like_url_or_scheme(urlish),
                "expected looks_like_url_or_scheme=true for {urlish}"
            );
        }
        for local in ["refs/local.png", "dir/file:name.png", "C:\\foo\\bar.png"] {
            assert!(
                !looks_like_url_or_scheme(local),
                "expected looks_like_url_or_scheme=false for {local}"
            );
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = HuashuDesignAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("venv"),
            tmp.path().join("node_modules"),
            tmp.path().join("pw"),
            None,
        );
        for bad_src in ["http:127.0.0.1", "gopher:127.0.0.1", "//127.0.0.1"] {
            let err = adapter
                .build_ref_board_args(
                    tmp.path(),
                    &[bad_src.to_owned()],
                    Path::new("refs/board.jpg"),
                    false,
                )
                .expect_err("scheme-like source must fail with UrlBlocked");
            assert!(
                matches!(err, CodeFilmError::UrlBlocked(_)),
                "expected UrlBlocked for {bad_src}, got {err:?}"
            );
        }
    }

    #[test]
    fn is_public_ipv6_blocks_siit_6to4_teredo_discard_and_dns_preflight_blocks_loopback() {
        for raw_ip in [
            "::ffff:0:127.0.0.1",
            "2002:7f00:0001::1",
            "2001:0000:4136:e378:8000:63bf:3fff:fdd2",
            "100::1",
        ] {
            let ip: Ipv6Addr = raw_ip.parse().expect("valid ipv6");
            assert!(!is_public_ipv6(ip), "expected non-public IPv6 for {raw_ip}");
            let url = format!("https://[{raw_ip}]/");
            assert!(
                matches!(validate_ref_board_url(&url), Err(CodeFilmError::UrlBlocked(_))),
                "expected UrlBlocked for {url}"
            );
        }
        let pub_v6: Ipv6Addr = "2606:4700:4700::1111".parse().expect("public ipv6");
        assert!(is_public_ipv6(pub_v6));

        assert!(matches!(
            validate_ref_board_dns("127.0.0.1"),
            Err(CodeFilmError::UrlBlocked(_))
        ));
        assert!(matches!(
            validate_ref_board_dns("localhost"),
            Err(CodeFilmError::UrlBlocked(_))
        ));
        assert!(validate_ref_board_dns("1.1.1.1").is_ok());
    }

    #[test]
    fn design_asset_content_scan_blocks_sticker_refs_and_cli_floats_reject_bad_values() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let html = tmp.path().join("card.html");
        std::fs::write(
            &html,
            "<html><body><img src=\"../_kit/stickers/star.png\"></body></html>",
        )
        .expect("write html");
        assert!(matches!(
            validate_design_asset_path(&html),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        let adapter = HuashuDesignAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("venv"),
            tmp.path().join("node_modules"),
            tmp.path().join("pw"),
            None,
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
            assert!(
                adapter
                    .build_design_lint_args(
                        tmp.path(),
                        &[PathBuf::from("clean.html")],
                        None,
                        Some(bad),
                        None,
                    )
                    .is_err()
            );
            assert!(
                adapter
                    .build_design_lint_args(
                        tmp.path(),
                        &[PathBuf::from("clean.html")],
                        None,
                        None,
                        Some(bad),
                    )
                    .is_err()
            );
            assert!(
                adapter
                    .build_render_appstore_args(
                        tmp.path(),
                        Path::new("clean.html"),
                        Path::new("out"),
                        None,
                        Some(bad),
                    )
                    .is_err()
            );
            assert!(
                adapter
                    .build_render_xhs_args(
                        tmp.path(),
                        &[PathBuf::from("clean.html")],
                        Path::new("out"),
                        false,
                        Some(bad),
                        None,
                    )
                    .is_err()
            );
            assert!(
                adapter
                    .build_render_xhs_args(
                        tmp.path(),
                        &[PathBuf::from("clean.html")],
                        Path::new("out"),
                        false,
                        None,
                        Some(bad),
                    )
                    .is_err()
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn doctor_fails_closed_when_node_modules_missing_or_capabilities_probe_fails() {
        use std::os::unix::fs::PermissionsExt as _;
        if !crate::sandbox::bwrap_available_for_tests() {
            eprintln!("skipped: bwrap is not installed and project code is refused without it");
            return;
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let engine = tmp.path().join("engine");
        let venv = tmp.path().join("venv");
        let nm = tmp.path().join("node_modules");
        let pw = tmp.path().join("pw");
        let fake_node = tmp.path().join("node");
        std::fs::create_dir_all(engine.join("scripts")).expect("scripts");
        std::fs::create_dir_all(venv.join("bin")).expect("venv bin");
        std::fs::create_dir_all(&pw).expect("pw");
        std::fs::write(engine.join("scripts/capabilities.py"), "# stub\n").expect("cap.py");
        std::fs::write(&fake_node, "#!/bin/sh\nexit 0\n").expect("node");
        std::fs::set_permissions(&fake_node, std::fs::Permissions::from_mode(0o755))
            .expect("chmod node");

        // Stub venv python that exits 0 with valid JSON.
        let ok_py = venv.join("bin/python");
        std::fs::write(&ok_py, "#!/bin/sh\necho '{\"tier\":\"T0\"}'\n").expect("ok py");
        std::fs::set_permissions(&ok_py, std::fs::Permissions::from_mode(0o755))
            .expect("chmod ok py");

        // Missing node_modules_dir must fail closed even when capabilities.py succeeds!
        let missing_nm_adapter = HuashuDesignAdapter::with_paths(
            engine.clone(),
            venv.clone(),
            tmp.path().join("missing-node-modules"),
            pw.clone(),
            Some(fake_node.clone()),
        );
        let doc_no_nm = missing_nm_adapter.doctor();
        assert!(!doc_no_nm.node_modules_present);
        assert!(doc_no_nm.capabilities_json.is_some());
        assert!(
            !doc_no_nm.ready,
            "huashu-design doctor must fail closed when node_modules_present is false"
        );

        // Failing capabilities.py must fail closed even when node_modules_dir exists!
        std::fs::create_dir_all(&nm).expect("nm");
        std::fs::write(&ok_py, "#!/bin/sh\necho 'broken' >&2\nexit 1\n").expect("failing py");
        let fail_cap_adapter =
            HuashuDesignAdapter::with_paths(engine, venv, nm, pw, Some(fake_node));
        let doc_fail_cap = fail_cap_adapter.doctor();
        assert!(doc_fail_cap.node_modules_present);
        assert!(
            !doc_fail_cap.ready,
            "huashu-design doctor must fail closed when capabilities probe fails"
        );
    }

    #[test]
    fn validate_ref_board_dns_and_offline_bundle_fail_closed_on_unresolvable_hosts() {
        assert!(matches!(
            validate_ref_board_dns("nonexistent.invalid"),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            tmp.path().join("index.html"),
            "<html><head><link rel=\"stylesheet\" href=\"https://nonexistent.invalid/a.css\"></head></html>",
        )
        .expect("write html");
        let adapter = HuashuDesignAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("venv"),
            tmp.path().join("nm"),
            tmp.path().join("pw"),
            None,
        );
        let err = adapter
            .offline_bundle(
                tmp.path(),
                Path::new("index.html"),
                None,
                true,
                &["https://nonexistent.invalid".to_owned()],
                true,
            )
            .expect_err("offline_bundle with allow_remote_origins=true must DNS-validate origins");
        assert!(matches!(err, CodeFilmError::UrlBlocked(_)));
    }

    #[test]
    #[cfg(unix)]
    fn check_html_remote_origins_scans_linked_css_imports_urls_depth_and_4mib_cap() {
        let tmp = tempfile::tempdir().expect("tempdir");

        // 1. Clean local HTML + local CSS + local @import + local url() passes.
        std::fs::write(
            tmp.path().join("clean.html"),
            "<html><head><link rel=\"stylesheet\" href=\"base.css\"></head><body>ok</body></html>",
        )
        .expect("write clean.html");
        std::fs::write(
            tmp.path().join("base.css"),
            "@import \"tokens.css\";\nbody { background: url('./bg.png'); }\n",
        )
        .expect("write base.css");
        std::fs::write(tmp.path().join("tokens.css"), ":root { --ink: #111; }\n")
            .expect("write tokens.css");
        assert!(check_html_remote_origins(&tmp.path().join("clean.html"), &[]).is_ok());

        // 2. Reversed attribute order + @import url(https://...) blocked!
        std::fs::write(
            tmp.path().join("rev.html"),
            "<html><head><link href='bad_import.css' rel='stylesheet'></head></html>",
        )
        .expect("write rev.html");
        std::fs::write(
            tmp.path().join("bad_import.css"),
            "@import url(\"https://evil.example/fonts.css\");\n",
        )
        .expect("write bad_import.css");
        assert!(matches!(
            check_html_remote_origins(&tmp.path().join("rev.html"), &[]),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        // 3. Unquoted link attrs + CSS @import "..." with remote http:// blocked!
        std::fs::write(
            tmp.path().join("unquoted.html"),
            "<html><head><link rel=stylesheet href=bad_str.css></head></html>",
        )
        .expect("write unquoted.html");
        std::fs::write(
            tmp.path().join("bad_str.css"),
            "@import \"http://evil.example/a.css\";\n",
        )
        .expect("write bad_str.css");
        assert!(matches!(
            check_html_remote_origins(&tmp.path().join("unquoted.html"), &[]),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        // 4. Remote protocol-relative url(//evil.example/img.png) inside nested local @import blocked!
        std::fs::write(
            tmp.path().join("nested.html"),
            "<html><head><link rel=\"stylesheet\" href=\"layer1.css\"></head></html>",
        )
        .expect("write nested.html");
        std::fs::write(tmp.path().join("layer1.css"), "@import url(layer2.css);\n")
            .expect("write layer1.css");
        std::fs::write(
            tmp.path().join("layer2.css"),
            ".hero { background-image: url(//evil.example/pixel.png); }\n",
        )
        .expect("write layer2.css");
        assert!(matches!(
            check_html_remote_origins(&tmp.path().join("nested.html"), &[]),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        // 5. CSS @import depth > 4 is rejected!
        for i in 0..=5 {
            let body = if i < 5 {
                format!("@import \"deep_{}.css\";\n", i + 1)
            } else {
                "body { color: #000; }\n".to_owned()
            };
            std::fs::write(tmp.path().join(format!("deep_{i}.css")), body).expect("write deep");
        }
        std::fs::write(
            tmp.path().join("deep.html"),
            "<html><head><link rel=\"stylesheet\" href=\"deep_0.css\"></head></html>",
        )
        .expect("write deep.html");
        assert!(matches!(
            check_html_remote_origins(&tmp.path().join("deep.html"), &[]),
            Err(CodeFilmError::UrlBlocked(_))
        ));

        // 6. Oversized file (> 4 MiB) rejected!
        let oversized = tmp.path().join("huge.html");
        let huge_payload = "a".repeat(MAX_HTML_CSS_SCAN_BYTES + 16);
        std::fs::write(&oversized, huge_payload).expect("write huge");
        assert!(matches!(
            check_html_remote_origins(&oversized, &[]),
            Err(CodeFilmError::SandboxRejected(_))
        ));

        // 7. Symlinked local stylesheet rejected!
        let outside_tmp = tempfile::tempdir().expect("outside tempdir");
        let outside_css = outside_tmp.path().join("outside.css");
        std::fs::write(&outside_css, "body { color: red; }\n").expect("write outside css");
        std::os::unix::fs::symlink(&outside_css, tmp.path().join("sym.css"))
            .expect("symlink css");
        std::fs::write(
            tmp.path().join("sym.html"),
            "<html><head><link rel=\"stylesheet\" href=\"sym.css\"></head></html>",
        )
        .expect("write sym.html");
        assert!(matches!(
            check_html_remote_origins(&tmp.path().join("sym.html"), &[]),
            Err(CodeFilmError::SandboxRejected(_))
        ));
    }

    #[test]
    fn missing_venv_python_fails_closed_for_huashu_design_execution() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(tmp.path().join("index.html"), "<html><body>ok</body></html>")
            .expect("write html");
        let adapter = HuashuDesignAdapter::with_paths(
            tmp.path().join("engine"),
            tmp.path().join("missing-venv"),
            tmp.path().join("nm"),
            tmp.path().join("pw"),
            None,
        );
        let err = adapter
            .design_lint(tmp.path(), &[PathBuf::from("index.html")], None, None, None)
            .expect_err("missing venv must fail closed instead of falling back to system python3");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
        let doc = adapter.doctor();
        assert!(!doc.python_present);
        assert!(!doc.ready);
    }

    #[test]
    fn offline_design_commands_wrap_in_bwrap_unshare_net_while_network_commands_do_not() {
        if !crate::sandbox::bwrap_available_for_tests() {
            eprintln!("skipped: bwrap is not installed and project code is refused without it");
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let engine = tmp.path().join("engine");
        let venv = tmp.path().join("venv");
        std::fs::create_dir_all(&engine).expect("engine");
        std::fs::create_dir_all(venv.join("bin")).expect("venv bin");
        let py = venv.join("bin/python");
        std::fs::write(&py, "#!/bin/sh\nexit 0\n").expect("py");

        let adapter = HuashuDesignAdapter::with_paths(
            engine,
            venv,
            tmp.path().join("nm"),
            tmp.path().join("pw"),
            None,
        );

        let offline_cmd = adapter
            .build_python_command(tmp.path(), Some(tmp.path()), &["design_lint.py".to_owned()], false)
            .expect("offline cmd");
        let online_cmd = adapter
            .build_python_command(tmp.path(), Some(tmp.path()), &["ref_board.py".to_owned()], true)
            .expect("online cmd");

        if Path::new("/usr/bin/bwrap").is_file() {
            assert_eq!(offline_cmd.get_program(), std::ffi::OsStr::new("/usr/bin/bwrap"));
            let off_args: Vec<String> = offline_cmd
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert!(off_args.iter().any(|a| a == "--unshare-net"));
        }
        assert_eq!(online_cmd.get_program(), py.as_os_str());
    }

    #[test]
    fn css_import_scanner_handles_multibyte_utf8_and_quoted_comment_markers() {
        let tmp = tempfile::tempdir().expect("tempdir");

        // Regression for audit High #1: multibyte UTF-8 right after `@import` must never panic.
        let utf8_css = "body::after { content: \"@import 你好\"; }\n@import 中文;\n";
        assert_eq!(extract_css_imports(utf8_css), Vec::<String>::new());

        // Regression for audit High #2: `/*` inside a quoted `@import` string must NOT hide
        // subsequent `@import` statements from the nested CSS scanner.
        std::fs::create_dir_all(tmp.path().join("a")).expect("mkdir a");
        std::fs::write(tmp.path().join("a/*not-a-comment.css"), "body { color: #111; }\n")
            .expect("write benign first import");
        std::fs::write(
            tmp.path().join("outer.css"),
            "@import \"a/*not-a-comment.css\";\n@import \"nested_remote.css\";\n",
        )
        .expect("write outer.css");
        std::fs::write(
            tmp.path().join("nested_remote.css"),
            "body { background: url('https://evil.example/bg.png'); }\n",
        )
        .expect("write nested_remote.css");
        let html = tmp.path().join("index.html");
        std::fs::write(
            &html,
            "<!doctype html><html><head><link rel=\"stylesheet\" href=\"outer.css\"></head><body></body></html>\n",
        )
        .expect("write index.html");

        let err = check_html_remote_origins(&html, &[])
            .expect_err("quoted /* in first @import must not blind scanner to nested_remote.css");
        assert!(
            matches!(err, CodeFilmError::UrlBlocked(_)),
            "expected UrlBlocked, got {err:?}"
        );
        assert!(
            err.to_string().contains("evil.example"),
            "expected evil.example in error, got: {err}"
        );
    }
}
