use crate::contact_sheet::{ContactSheetArtifact, generate_contact_sheet};
use crate::huashu::spawn_and_wait_bounded_labeled;
use crate::sandbox::{
    OfflineBwrapConfig, find_in_path, offline_bwrap_command_with_bin, resolve_bwrap,
    scan_untrusted_source_tree,
};
use crate::{
    CodeFilmError, EngineDoctorReport, PreviewRequest, RawRenderOutput, RenderAdapter,
    RenderRequest, ScaffoldRequest,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use vh_core::{ConfinedPath, VideoEngineKind};
use vh_media::{promote_atomic, verify_full_decode};

const FFRAMES_RENDER_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FFramesBackendConfig {
    pub prefer_vulkan_skia: bool,
    pub compile_time_svgtree: bool,
}

impl Default for FFramesBackendConfig {
    fn default() -> Self {
        Self {
            prefer_vulkan_skia: true,
            compile_time_svgtree: true,
        }
    }
}

/// Built-in visual layout presets for native Rust `FFrames` compositions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FFramesPreset {
    #[default]
    TitleCard,
    MetricCard,
    LowerThird,
    SplitCompare,
}

impl FFramesPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TitleCard => "title-card",
            Self::MetricCard => "metric-card",
            Self::LowerThird => "lower-third",
            Self::SplitCompare => "split-compare",
        }
    }
}

/// Native Rust programmatic video adapter backed by `dmtrKovalenko/fframes` (MIT).
/// Isolates compilation and rendering inside per-project sandboxes so `vh-app` stays fast.
#[derive(Default)]
pub struct FFramesAdapter {
    pub config: FFramesBackendConfig,
}

impl FFramesAdapter {
    pub fn has_vulkan_runtime() -> bool {
        Path::new("/usr/lib64/libvulkan.so.1").exists()
            || Path::new("/usr/lib/x86_64-linux-gnu/libvulkan.so.1").exists()
            || find_in_path("vulkaninfo").is_some()
    }

    /// Scaffolds an isolated `FFrames` sandbox with transition helpers (`fade_in_out`,
    /// `slide_in_x`) and SVG layout tuned to `preset`.
    pub fn scaffold_with_preset(
        &self,
        req: &ScaffoldRequest,
        preset: FFramesPreset,
    ) -> Result<PathBuf, CodeFilmError> {
        let sandbox_dir = req
            .project_root
            .join("sandboxes")
            .join(format!("fframes-{}", req.composition_id));
        let src_dir = sandbox_dir.join("src");
        std::fs::create_dir_all(&src_dir)?;

        let pkg_name = format!("vh_fframes_{}", req.composition_id.replace('-', "_"));
        let features = if self.config.compile_time_svgtree {
            r#"["compile-time-svgtree"]"#
        } else {
            "[]"
        };

        let cargo_toml = format!(
            r#"[package]
name = "{pkg_name}"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
fframes = {{ version = "1.2", features = {features} }}
"#
        );

        let theme_rs = format!(
            r#"//! Centralized Design Brain palette and typography tokens.
//! Never hardcode brand hex values outside this token module.

pub const BG_STAGE: &str = "{}";
pub const BG_SURFACE: &str = "{}";
pub const TEXT_PRIMARY: &str = "{}";
pub const TEXT_MUTED: &str = "{}";
pub const ACCENT_PRIMARY: &str = "{}";
pub const FONT_DISPLAY: &str = "Inter";
pub const FONT_MONO: &str = "JetBrains Mono";
pub const WIDTH: usize = {};
pub const HEIGHT: usize = {};
pub const FPS: usize = {};
pub const DURATION_SECS: f32 = {:.2};
"#,
            req.tokens.bg_stage,
            req.tokens.bg_surface,
            req.tokens.text_primary,
            req.tokens.text_muted,
            req.tokens.accent_primary,
            req.width,
            req.height,
            req.fps,
            req.duration_secs,
        );

        let svg_body = match preset {
            FFramesPreset::TitleCard => r#"                <rect width="100%" height="100%" fill={theme::BG_STAGE} />
                <g opacity={opacity} transform={translate}>
                    <text x="120" y="480" font-family={theme::FONT_DISPLAY} font-size="88" font-weight="600" fill={theme::TEXT_PRIMARY}>
                        {self.headline.as_str()}
                    </text>
                    <text x="120" y="560" font-family={theme::FONT_DISPLAY} font-size="34" font-weight="400" fill={theme::TEXT_MUTED}>
                        {self.subline.as_str()}
                    </text>
                </g>"#,
            FFramesPreset::MetricCard => r#"                <rect width="100%" height="100%" fill={theme::BG_STAGE} />
                <g opacity={opacity} transform={translate}>
                    <rect x="120" y="280" width="1680" height="520" rx="24" fill={theme::BG_SURFACE} stroke={theme::ACCENT_PRIMARY} stroke-width="2" />
                    <text x="200" y="520" font-family={theme::FONT_MONO} font-size="140" font-weight="600" fill={theme::TEXT_PRIMARY}>
                        {self.headline.as_str()}
                    </text>
                    <text x="200" y="620" font-family={theme::FONT_DISPLAY} font-size="38" font-weight="400" fill={theme::TEXT_MUTED}>
                        {self.subline.as_str()}
                    </text>
                </g>"#,
            FFramesPreset::LowerThird => r#"                <rect width="100%" height="100%" fill="none" />
                <g opacity={opacity} transform={slide_x}>
                    <rect x="84" y="830" width="760" height="148" rx="16" fill={theme::BG_SURFACE} />
                    <rect x="84" y="830" width="8" height="148" rx="4" fill={theme::ACCENT_PRIMARY} />
                    <text x="124" y="896" font-family={theme::FONT_DISPLAY} font-size="40" font-weight="600" fill={theme::TEXT_PRIMARY}>
                        {self.headline.as_str()}
                    </text>
                    <text x="124" y="944" font-family={theme::FONT_DISPLAY} font-size="26" font-weight="400" fill={theme::TEXT_MUTED}>
                        {self.subline.as_str()}
                    </text>
                </g>"#,
            FFramesPreset::SplitCompare => r#"                <rect width="100%" height="100%" fill={theme::BG_STAGE} />
                <g opacity={opacity}>
                    <rect x="96" y="160" width="840" height="760" rx="20" fill={theme::BG_SURFACE} />
                    <rect x="984" y="160" width="840" height="760" rx="20" fill={theme::BG_SURFACE} stroke={theme::ACCENT_PRIMARY} stroke-width="2" />
                    <text x="148" y="260" font-family={theme::FONT_DISPLAY} font-size="44" font-weight="600" fill={theme::TEXT_MUTED}>
                        "Before"
                    </text>
                    <text x="1036" y="260" font-family={theme::FONT_DISPLAY} font-size="44" font-weight="600" fill={theme::TEXT_PRIMARY}>
                        {self.headline.as_str()}
                    </text>
                    <text x="1036" y="340" font-family={theme::FONT_DISPLAY} font-size="28" font-weight="400" fill={theme::TEXT_MUTED}>
                        {self.subline.as_str()}
                    </text>
                </g>"#,
        };

        let lib_rs = format!(
            r#"pub mod theme;

use fframes::{{AudioMap, Duration, Easing, FFramesContext, Frame, Svgr, Video}};

/// Smooth ease-in-out opacity envelope for scene entrance and exit transitions.
pub fn fade_in_out(seconds: f32, total_secs: f32, ramp_secs: f32) -> f32 {{
    let ramp = ramp_secs.max(0.05);
    let fade_in = Easing::EaseInOutCubic.ease((seconds / ramp).clamp(0.0, 1.0));
    let remaining = (total_secs - seconds).max(0.0);
    let fade_out = Easing::EaseInOutCubic.ease((remaining / ramp).clamp(0.0, 1.0));
    fade_in.min(fade_out)
}}

/// Ease-out horizontal slide offset (px) settling cleanly to zero.
pub fn slide_in_x(seconds: f32, ramp_secs: f32, offset_px: f32) -> f32 {{
    let p = Easing::EaseOutCubic.ease((seconds / ramp_secs.max(0.05)).clamp(0.0, 1.0));
    offset_px * (1.0 - p)
}}

pub struct StudioFilm {{
    pub headline: String,
    pub subline: String,
}}

impl Default for StudioFilm {{
    fn default() -> Self {{
        Self {{
            headline: "{}".to_owned(),
            subline: "{}".to_owned(),
        }}
    }}
}}

impl Video for StudioFilm {{
    const FPS: usize = theme::FPS;
    const WIDTH: usize = theme::WIDTH;
    const HEIGHT: usize = theme::HEIGHT;

    fn duration(&self) -> Duration<'_> {{
        Duration::Seconds(theme::DURATION_SECS)
    }}

    fn audio(&self) -> AudioMap<'_> {{
        AudioMap::none()
    }}

    fn render_frame(&self, frame: Frame, ctx: &FFramesContext) -> Svgr<'_> {{
        let sec = frame.seconds();
        let alpha = fade_in_out(sec, theme::DURATION_SECS, 0.55);
        let y_shift = 24.0 * (1.0 - Easing::EaseOutCubic.ease((sec / 0.55).clamp(0.0, 1.0)));
        let x_shift = slide_in_x(sec, 0.45, -36.0);
        let opacity = format!("{{alpha:.3}}");
        let translate = format!("translate(0, {{y_shift:.2}})");
        let slide_x = format!("translate({{x_shift:.2}}, 0)");
        let _ = (&translate, &slide_x);

        fframes::svgr!(
            <svg
                xmlns="http://www.w3.org/2000/svg"
                viewBox={{format!("0 0 {{}} {{}}", theme::WIDTH, theme::HEIGHT)}}
                width={{ctx.current_video_size.width}}
                height={{ctx.current_video_size.height}}
            >
{svg_body}
            </svg>
        )
    }}
}}
"#,
            req.title.replace('"', "'"),
            req.subtitle.replace('"', "'"),
        );

        let main_rs = format!(
            r#"use {pkg_name}::StudioFilm;

fn main() {{
    let film = StudioFilm::default();
    let out = std::env::args().nth(1).unwrap_or_else(|| "out.mp4".to_owned());
    println!("Ready to render {{}} ({{}}x{{}}) -> {{out}}", film.headline, {w}, {h});
}}
"#,
            w = req.width,
            h = req.height,
        );

        std::fs::write(sandbox_dir.join("Cargo.toml"), cargo_toml)?;
        std::fs::write(src_dir.join("theme.rs"), theme_rs)?;
        std::fs::write(src_dir.join("lib.rs"), lib_rs)?;
        std::fs::write(src_dir.join("main.rs"), main_rs)?;

        let manifest = serde_json::json!({
            "schema_version": 2,
            "engine": "fframes",
            "preset": preset.as_str(),
            "composition_id": req.composition_id,
            "title": req.title,
            "width": req.width,
            "height": req.height,
            "fps": req.fps,
            "duration_secs": req.duration_secs,
            "prefer_vulkan_skia": self.config.prefer_vulkan_skia,
            "created_at": jiff::Timestamp::now().to_string(),
        });
        std::fs::write(
            sandbox_dir.join("fframes-manifest.json"),
            serde_json::to_string_pretty(&manifest)?,
        )?;
        Ok(sandbox_dir)
    }
}

/// Private `CARGO_HOME` inside the sandbox; the host's own `~/.cargo` (and its credentials) is
/// never mounted.
const SANDBOX_CARGO_HOME: &str = ".vh-cargo-home";

/// The host Rust toolchain used for `FFrames` renders, resolved on the host before any project
/// code runs and mounted read-only into the sandbox.
#[derive(Debug, Clone)]
pub(crate) struct CargoToolchain {
    pub cargo: PathBuf,
    pub rustc: PathBuf,
    pub sysroot: PathBuf,
    /// Host `CARGO_HOME`, whose crate registry index and cache are mounted read-only.
    pub host_cargo_home: Option<PathBuf>,
    /// The `cargo-fframes` plugin binary, when installed.
    pub fframes_plugin: Option<PathBuf>,
}

impl CargoToolchain {
    pub(crate) fn resolve() -> Result<Self, CodeFilmError> {
        let rustc_on_path = find_in_path("rustc")
            .ok_or_else(|| CodeFilmError::RenderFailed("rustc was not found on PATH".to_owned()))?;
        // Ask the default toolchain from a neutral directory, so a project toolchain file
        // cannot choose the compiler.
        let mut probe = Command::new(&rustc_on_path);
        probe.env_clear().current_dir(std::env::temp_dir());
        for key in ["PATH", "HOME", "RUSTUP_HOME", "CARGO_HOME"] {
            if let Some(val) = std::env::var_os(key) {
                probe.env(key, val);
            }
        }
        probe.args(["--print", "sysroot"]);
        let out = spawn_and_wait_bounded_labeled(
            &mut probe,
            std::time::Duration::from_secs(30),
            "rustc sysroot",
        )?;
        let sysroot = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        if !out.status.success() || !sysroot.is_absolute() {
            return Err(CodeFilmError::RenderFailed(
                "could not find the Rust toolchain (rustc --print sysroot failed)".to_owned(),
            ));
        }
        let sysroot = std::fs::canonicalize(&sysroot)?;
        let cargo = sysroot.join("bin").join("cargo");
        let rustc = sysroot.join("bin").join("rustc");
        if !cargo.is_file() || !rustc.is_file() {
            return Err(CodeFilmError::RenderFailed(format!(
                "cargo and rustc were not found in {}",
                sysroot.display()
            )));
        }
        let host_cargo_home = std::env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")))
            .filter(|p| p.is_absolute());
        Ok(Self {
            cargo,
            rustc,
            sysroot,
            host_cargo_home,
            fframes_plugin: find_in_path("cargo-fframes"),
        })
    }
}

/// Builds the `FFrames` render as an offline bwrap command. Project code (build scripts,
/// proc macros and the render itself) runs with no network, a private `CARGO_HOME`, the
/// toolchain and crate cache read-only, and the sandbox directory as the only writable mount.
/// Refuses when `bwrap` is missing.
pub(crate) fn fframes_render_command(
    bwrap: Option<&Path>,
    toolchain: &CargoToolchain,
    sandbox_dir: &Path,
    staged: &Path,
) -> Result<Command, CodeFilmError> {
    let cargo_home = sandbox_dir.join(SANDBOX_CARGO_HOME);
    let mut ro_bind_to = Vec::new();
    if let Some(host) = &toolchain.host_cargo_home {
        for sub in ["registry/index", "registry/cache", "git/db"] {
            let src = host.join(sub);
            if src.is_dir() {
                let dest = cargo_home.join(sub);
                std::fs::create_dir_all(&dest)?;
                ro_bind_to.push((src, dest));
            }
        }
    }
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    if let Some(plugin) = &toolchain.fframes_plugin {
        let dest = cargo_home.join("bin").join("cargo-fframes");
        std::fs::create_dir_all(cargo_home.join("bin"))?;
        if !dest.exists() {
            std::fs::write(&dest, b"")?;
        }
        ro_bind_to.push((plugin.clone(), dest));
        args.extend(["fframes".into(), "render".into(), "--output".into()]);
    } else {
        args.extend(["run".into(), "--release".into(), "--offline".into(), "--".into()]);
    }
    args.push(staged.as_os_str().to_owned());

    let program = toolchain.cargo.to_str().ok_or_else(|| {
        CodeFilmError::SandboxRejected("non-UTF-8 cargo path".to_owned())
    })?;
    let cfg = OfflineBwrapConfig {
        program,
        workdir: sandbox_dir,
        rw_binds: vec![sandbox_dir.to_path_buf()],
        ro_binds: if toolchain.sysroot.starts_with("/usr") {
            Vec::new()
        } else {
            vec![toolchain.sysroot.clone()]
        },
        ro_bind_to,
        extra_env: vec![
            ("CARGO_HOME".to_owned(), cargo_home.to_string_lossy().into_owned()),
            ("RUSTC".to_owned(), toolchain.rustc.to_string_lossy().into_owned()),
            ("CARGO_NET_OFFLINE".to_owned(), "true".to_owned()),
        ],
        extra_path_dirs: vec![cargo_home.join("bin")],
    };
    let mut cmd = offline_bwrap_command_with_bin(bwrap, &cfg)?;
    cmd.args(args);
    Ok(cmd)
}

impl RenderAdapter for FFramesAdapter {
    fn kind(&self) -> VideoEngineKind {
        VideoEngineKind::FFrames
    }

    fn preflight(&self) -> Result<EngineDoctorReport, CodeFilmError> {
        let has_cargo = find_in_path("cargo").is_some();
        let has_bwrap = matches!(resolve_bwrap(), Ok(Some(_)));
        let has_cargo_fframes = find_in_path("cargo-fframes").is_some();
        let has_ffmpeg = find_in_path("ffmpeg").is_some();
        let has_vulkan = Self::has_vulkan_runtime();
        let mut notes = vec![
            "Renders run offline in the bwrap sandbox with the crates already in your Cargo cache. Fetch dependencies yourself first (`cargo fetch` in the sandbox).".to_owned(),
        ];
        if !has_bwrap {
            notes.push(crate::sandbox::BWRAP_MISSING.to_owned());
        }
        if !has_cargo_fframes {
            notes.push("cargo-fframes CLI not installed yet (install via `cargo install --locked cargo-fframes` after approval); raw Cargo sandbox scaffolding still works.".to_owned());
        }
        if self.config.prefer_vulkan_skia && has_vulkan {
            notes.push("Vulkan runtime detected: eligible for GPU-accelerated fframes_skia_renderer (automatic tiny-skia CPU fallback available).".to_owned());
        } else {
            notes.push("Using portable tiny-skia multi-core CPU renderer.".to_owned());
        }
        Ok(EngineDoctorReport {
            engine: VideoEngineKind::FFrames,
            ready: has_cargo && has_bwrap && has_cargo_fframes && has_ffmpeg,
            backend_label: if self.config.prefer_vulkan_skia && has_vulkan {
                "fframes (Skia Vulkan GPU / tiny-skia CPU fallback)".to_owned()
            } else {
                "fframes (tiny-skia multi-core CPU)".to_owned()
            },
            licence_notice: "MIT Licence (dmtrKovalenko/fframes)".to_owned(),
            notes,
        })
    }

    fn scaffold_project(&self, req: &ScaffoldRequest) -> Result<PathBuf, CodeFilmError> {
        self.scaffold_with_preset(req, FFramesPreset::TitleCard)
    }

    fn render_preview_stills(
        &self,
        req: &PreviewRequest,
    ) -> Result<ContactSheetArtifact, CodeFilmError> {
        let scan = scan_untrusted_source_tree(&req.sandbox_dir)?;
        if !scan.clean {
            return Err(CodeFilmError::SandboxRejected(format!(
                "blocked {} security finding(s) in fframes sandbox",
                scan.findings.len()
            )));
        }
        let preview_mp4 = req.sandbox_dir.join("preview.mp4");
        if !preview_mp4.is_file() {
            return Err(CodeFilmError::RenderFailed(format!(
                "render preview clip first at {} (run `cargo fframes render` inside sandbox)",
                preview_mp4.display()
            )));
        }
        generate_contact_sheet(&preview_mp4, &req.contact_sheet_dest, 3, 2)
    }

    fn render_master(&self, req: &RenderRequest) -> Result<RawRenderOutput, CodeFilmError> {
        let scan = scan_untrusted_source_tree(&req.sandbox_dir)?;
        if !scan.clean {
            return Err(CodeFilmError::SandboxRejected(format!(
                "blocked {} security finding(s) in fframes sandbox",
                scan.findings.len()
            )));
        }

        // Stage inside the sandbox (its only writable mount), then verify and promote.
        let out_dir = req.sandbox_dir.join("out");
        std::fs::create_dir_all(&out_dir)?;
        let staged = out_dir.join(format!(".vh-stage-fframes-{}.mp4", ulid::Ulid::new()));
        let bwrap = resolve_bwrap()?;
        let toolchain = CargoToolchain::resolve()?;
        let mut cmd = fframes_render_command(bwrap.as_deref(), &toolchain, &req.sandbox_dir, &staged)?;
        let out =
            spawn_and_wait_bounded_labeled(&mut cmd, FFRAMES_RENDER_TIMEOUT, "fframes render")?;
        let regular = std::fs::symlink_metadata(&staged).is_ok_and(|m| m.file_type().is_file());
        if !out.status.success() || !regular {
            let _ = std::fs::remove_file(&staged);
            return Err(CodeFilmError::RenderFailed(
                String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            ));
        }

        let decoded = verify_full_decode(&staged)?;
        let probe_json = decoded.ffprobe_json().to_owned();
        let sha256 = promote_atomic(decoded, &req.dest)?;

        let cs_path = req
            .dest
            .as_path()
            .parent()
            .unwrap_or(&req.sandbox_dir)
            .join("checks")
            .join(format!("fframes-{}-sheet.png", sha256.short_hex()));
        let contact_sheet = ConfinedPath::new(req.dest.root(), &cs_path)
            .ok()
            .and_then(|cp| generate_contact_sheet(req.dest.as_path(), &cp, 3, 2).ok());

        Ok(RawRenderOutput {
            engine: VideoEngineKind::FFrames,
            promoted_path: req.dest.as_path().to_path_buf(),
            sha256,
            probe_json,
            contact_sheet,
        })
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    const BWRAP: &str = "/usr/bin/bwrap";

    fn script(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    fn fake_toolchain(tmp: &Path, cargo_body: &str) -> CargoToolchain {
        let sysroot = tmp.join("toolchain");
        script(&sysroot.join("bin/cargo"), cargo_body);
        script(&sysroot.join("bin/rustc"), "exit 0");
        let host = tmp.join("host-cargo");
        std::fs::create_dir_all(host.join("registry/index")).expect("index");
        std::fs::create_dir_all(host.join("registry/cache")).expect("cache");
        std::fs::write(host.join("credentials.toml"), "token = \"secret\"\n").expect("creds");
        CargoToolchain {
            cargo: sysroot.join("bin/cargo"),
            rustc: sysroot.join("bin/rustc"),
            sysroot,
            host_cargo_home: Some(host),
            fframes_plugin: None,
        }
    }

    #[test]
    fn h3_fframes_render_refuses_without_bwrap() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let toolchain = fake_toolchain(tmp.path(), "exit 0");
        let sandbox = tmp.path().join("fframes-main");
        std::fs::create_dir_all(&sandbox).expect("mkdir");
        let err = fframes_render_command(None, &toolchain, &sandbox, &sandbox.join("out/x.mp4"))
            .expect_err("FFrames must not run project code without bwrap");
        assert!(
            matches!(err, CodeFilmError::SandboxRejected(ref m) if m.contains("bubblewrap")),
            "{err:?}"
        );
    }

    #[test]
    fn h3_fframes_render_runs_offline_in_bwrap_with_private_cargo_home() {
        if !Path::new(BWRAP).is_file() {
            eprintln!("skipped: bwrap not installed");
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = tmp.path().join("host-cargo");
        // Fake cargo: records env, tries to read the host Cargo credentials, writes the output.
        let toolchain = fake_toolchain(
            tmp.path(),
            &format!(
                "env > \"$PWD/env.txt\"; echo \"$@\" > \"$PWD/args.txt\"; \
                 if cat '{}/credentials.toml' > /dev/null 2>&1; then echo leaked > \"$PWD/creds.txt\"; fi; \
                 ls \"$CARGO_HOME/registry\" > \"$PWD/registry.txt\"; \
                 for last; do :; done; : > \"$last\"",
                host.display()
            ),
        );
        let sandbox = tmp.path().join("fframes-main");
        std::fs::create_dir_all(sandbox.join("out")).expect("mkdir");
        let staged = sandbox.join("out/.vh-stage-fframes-test.mp4");

        let mut cmd =
            fframes_render_command(Some(Path::new(BWRAP)), &toolchain, &sandbox, &staged)
                .expect("command");
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.iter().any(|a| a == "--unshare-net"), "{args:?}");
        assert!(
            !args.iter().any(|a| Path::new(a) == host),
            "the host CARGO_HOME itself must never be mounted: {args:?}"
        );

        let out = cmd.output().expect("run bwrap");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(staged.is_file(), "staged output must be written inside the sandbox");
        assert!(!sandbox.join("creds.txt").exists(), "host Cargo credentials were readable");
        let env = std::fs::read_to_string(sandbox.join("env.txt")).expect("env");
        assert!(!env.contains("CARGO_MANIFEST_DIR="), "host env leaked: {env}");
        assert!(env.contains("CARGO_NET_OFFLINE=true"), "{env}");
        assert!(
            env.contains(&format!("CARGO_HOME={}", sandbox.join(SANDBOX_CARGO_HOME).display())),
            "{env}"
        );
        let registry = std::fs::read_to_string(sandbox.join("registry.txt")).expect("registry");
        assert!(registry.contains("index") && registry.contains("cache"), "{registry}");
        let args = std::fs::read_to_string(sandbox.join("args.txt")).expect("args");
        assert!(args.starts_with("run --release --offline -- "), "{args}");
    }
}
