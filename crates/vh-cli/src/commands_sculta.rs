use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, ensure};
use clap::Subcommand;
use serde_json::json;
use vh_codefilm::sculta::{
    SCULTA_PINNED_VERSION, ScultaAdapter, ScultaEvalOptions, ScultaVideoOptions,
};
use vh_core::ProjectSlug;
use vh_vault::StudioVault;

use crate::emit_json;

#[derive(Subcommand)]
pub enum ScultaAction {
    /// Check the installed version and optional MCP companion.
    Doctor,
    /// Install the pinned release after verifying both checksums.
    Install {
        #[arg(long, default_value = SCULTA_PINNED_VERSION)]
        version: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Build an asset from a script file or stdin (-).
    Eval {
        script_or_dash: PathBuf,
        #[arg(long)]
        project: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        unit: Option<String>,
        #[arg(long, conflicts_with = "no_out")]
        out: Option<String>,
        #[arg(long)]
        no_out: bool,
        #[arg(long)]
        no_render: bool,
        #[arg(long, default_value = "quad")]
        view: String,
        #[arg(long, default_value_t = 512)]
        size: u32,
        #[arg(long)]
        draw: bool,
        #[arg(long)]
        no_scene: bool,
        #[arg(long)]
        no_strict: bool,
        #[arg(long)]
        allow_project_imports: bool,
        #[arg(long, default_value_t = 30)]
        timeout: u64,
    },
    /// Check a script file or stdin (-).
    Lint {
        script_or_dash: PathBuf,
        #[arg(long)]
        project: String,
        #[arg(long)]
        unit: Option<String>,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Inspect a project mesh.
    Inspect {
        mesh_path: PathBuf,
        #[arg(long)]
        project: String,
        #[arg(long)]
        unit: Option<String>,
    },
    /// Render an animated 3D MP4 clip directly via Sculta's zero-GPU camera renderer + `FFmpeg` (`duration * fps <= 600` frames).
    RenderVideo {
        script_or_dash: PathBuf,
        #[arg(long)]
        project: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        unit: Option<String>,
        #[arg(long, default_value = "hero_arc")]
        motion: String,
        /// Duration in seconds (0.5..=20.0; duration * fps must be <= 600 frames).
        #[arg(long, default_value_t = 3.0)]
        duration: f32,
        /// Frame rate (12..=60; duration * fps must be <= 600 frames).
        #[arg(long, default_value_t = 30)]
        fps: u32,
        #[arg(long, default_value_t = 1280)]
        width: u32,
        #[arg(long, default_value_t = 720)]
        height: u32,
        #[arg(long, default_value_t = 35.0)]
        fov: f64,
        #[arg(long, default_value_t = 24.0)]
        elevation: f64,
        #[arg(long)]
        no_glb: bool,
        #[arg(long)]
        no_scene: bool,
        #[arg(long)]
        no_strict: bool,
        #[arg(long)]
        allow_project_imports: bool,
        /// Overall job wall-clock deadline in seconds (1..=3600).
        #[arg(long, default_value_t = 180)]
        timeout: u64,
    },
    /// Print the language reference or grammar.
    Spec {
        #[arg(long)]
        topic: Option<String>,
        #[arg(long)]
        gbnf: bool,
    },
}

fn script(path: &Path) -> Result<String> {
    Ok(if path == Path::new("-") {
        std::io::read_to_string(std::io::stdin().lock())?
    } else {
        fs::read_to_string(path)?
    })
}

fn project_dir(vault: &StudioVault, project: &str) -> Result<PathBuf> {
    let dir = Path::new(project);
    if dir.is_dir() {
        return Ok(dir.to_owned());
    }
    let root = vault.project_dir(&ProjectSlug::parse(project)?);
    ensure!(root.is_dir(), "Project not found");
    Ok(root)
}

pub fn run(vault: &StudioVault, action: ScultaAction, json: bool) -> Result<i32> {
    let adapter = ScultaAdapter::default();
    match action {
        ScultaAction::Doctor => {
            let report = adapter.doctor();
            if json {
                emit_json(&json!(report))?;
            } else {
                println!(
                    "Sculta {} (expected {}, ready={})",
                    report.version.as_deref().unwrap_or("missing"),
                    report.pinned_version,
                    report.ready
                );
                for note in report.notes {
                    println!("{note}");
                }
            }
        }
        ScultaAction::Install { version, dry_run } => install(&version, dry_run, json)?,
        ScultaAction::Eval {
            script_or_dash,
            project,
            name,
            unit,
            out,
            no_out,
            no_render,
            view,
            size,
            draw,
            no_scene,
            no_strict,
            allow_project_imports,
            timeout,
        } => {
            let opts = ScultaEvalOptions {
                asset_slug: name,
                unit,
                strict: !no_strict,
                scene: !no_scene,
                export_ext: (!no_out).then(|| out.unwrap_or_else(|| "glb".into())),
                render_preview: !no_render,
                render_view: Some(view),
                render_size: Some(size),
                draw_blueprint: draw,
                allow_project_imports,
                timeout_secs: timeout,
                ..Default::default()
            };
            let r = adapter.eval_script(
                &project_dir(vault, &project)?,
                &script(&script_or_dash)?,
                &opts,
            )?;
            if json {
                emit_json(&json!(r))?;
            } else {
                println!("Sculta ok={} {}", r.ok, r.summary_text);
                for path in [r.mesh_path, r.preview_png_path, r.blueprint_svg_path]
                    .into_iter()
                    .flatten()
                {
                    println!("{}", path.display());
                }
            }
            return Ok(if r.strict_failed { 3 } else { i32::from(!r.ok) });
        }
        ScultaAction::Lint {
            script_or_dash,
            project,
            unit,
            profile,
        } => {
            let r = adapter.lint_script(
                &project_dir(vault, &project)?,
                &script(&script_or_dash)?,
                unit.as_deref(),
                profile.as_deref(),
            )?;
            if json {
                emit_json(&json!(r))?;
            } else {
                println!(
                    "Sculta lint ok={} clean={} approximate={} findings={} warnings={}",
                    r.ok,
                    r.clean,
                    r.boolean_approximate,
                    r.findings.len(),
                    r.warnings.len()
                );
                for finding in &r.findings {
                    println!("finding: {finding}");
                }
                for warning in &r.warnings {
                    println!("warning: {warning}");
                }
            }
            return Ok(i32::from(!r.ok));
        }
        ScultaAction::Inspect {
            mesh_path,
            project,
            unit,
        } => {
            let r = adapter.inspect_mesh(
                &project_dir(vault, &project)?,
                &mesh_path,
                unit.as_deref(),
            )?;
            if json {
                emit_json(&json!(r))?;
            } else {
                println!(
                    "Sculta inspect ok={} watertight={} non_manifold_edges={}",
                    r.ok, r.watertight, r.non_manifold_edges
                );
                if !r.summary_text.is_empty() {
                    println!("{}", r.summary_text);
                }
            }
            return Ok(i32::from(!r.ok));
        }
        ScultaAction::RenderVideo {
            script_or_dash,
            project,
            name,
            unit,
            motion,
            duration,
            fps,
            width,
            height,
            fov,
            elevation,
            no_glb,
            no_scene,
            no_strict,
            allow_project_imports,
            timeout,
        } => {
            let opts = ScultaVideoOptions {
                asset_slug: name,
                unit,
                strict: !no_strict,
                scene: !no_scene,
                camera_motion: motion,
                duration_secs: duration,
                fps,
                width,
                height,
                fov_y_degrees: fov,
                elevation_deg: elevation,
                export_glb: !no_glb,
                allow_project_imports,
                timeout_secs: timeout,
            };
            let r = adapter.render_video(
                &project_dir(vault, &project)?,
                &script(&script_or_dash)?,
                &opts,
            )?;
            if json {
                emit_json(&json!(r))?;
            } else {
                println!(
                    "Sculta render-video ok={} frames={} fps={} {}x{} motion={}",
                    r.ok, r.frame_count, r.fps, r.width, r.height, r.camera_motion
                );
                for path in [r.video_path, r.mesh_path, r.preview_png_path]
                    .into_iter()
                    .flatten()
                {
                    println!("{}", path.display());
                }
            }
            return Ok(if r.strict_failed { 3 } else { i32::from(!r.ok) });
        }
        ScultaAction::Spec { topic, gbnf } => {
            let spec = adapter.spec(topic.as_deref(), gbnf)?;
            if json {
                emit_json(&json!({"ok":true,"spec":spec}))?;
            } else {
                println!("{spec}");
            }
        }
    }
    Ok(0)
}

struct Staging(PathBuf);
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn install(version: &str, dry_run: bool, json: bool) -> Result<()> {
    let asset = ScultaAdapter::release_asset_for_current_platform(version)?;
    let home = vh_core::compat::var_os("HOME").unwrap_or_default();
    let dir = vh_core::compat::canonical_data_subpath(Path::new(&home), "engines/sculta/bin");
    if dry_run {
        if json {
            return emit_json(&json!({
                "ok": true,
                "dry_run": true,
                "install_dir": dir,
                "download_url": asset.download_url,
                "sha256_url": asset.sha256_url,
                "pinned_sha256": asset.pinned_sha256,
            }));
        }
        println!("Sculta install dry-run ({})", asset.target_triple);
        println!("  download: {}", asset.download_url);
        println!("  sha256:   {}", asset.sha256_url);
        println!("  pin:      {}", asset.pinned_sha256);
        println!("  dest:     {}", dir.display());
        return Ok(());
    }
    ensure!(dir.is_absolute(), "Expected absolute install directory");
    fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".install-{}", ulid::Ulid::new()));
    fs::create_dir(&tmp)?;
    let stage = Staging(tmp);
    let archive = stage.0.join(asset.archive_name);
    let manifest = stage.0.join(asset.sha256_file_name);
    for (url, path) in [
        (&asset.download_url, &archive),
        (&asset.sha256_url, &manifest),
    ] {
        let status = Command::new("curl")
            .args([
                "-q",
                "-fsSL",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--tlsv1.2",
                "--max-time",
                "120",
                "-o",
            ])
            .arg(path)
            .arg(url)
            .status()?;
        ensure!(status.success(), "Sculta download failed");
    }
    let hash = vh_media::sha256_file(&archive)?.to_hex();
    ScultaAdapter::verify_sha256_manifest(
        &fs::read_to_string(manifest)?,
        asset.archive_name,
        &hash,
    )?;
    ensure!(
        asset.pinned_sha256.eq_ignore_ascii_case(&hash),
        "Sculta pin mismatch"
    );

    // Accept only the release's flat file names. Stream to new files with cleared env
    // and bounded timeout so tar never chooses destinations, creates links, or hangs.
    let is_zip = Path::new(asset.archive_name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
    let expected_cli = format!("sculta{}", std::env::consts::EXE_SUFFIX);
    let expected_mcp = format!("sculta-mcp{}", std::env::consts::EXE_SUFFIX);
    let list_flag = if is_zip { "-tf" } else { "-tzf" };
    let extract_flag = if is_zip { "-xOf" } else { "-xOzf" };
    let mut list_cmd = vh_codefilm::sanitized_command("tar", &stage.0);
    list_cmd.arg(list_flag).arg(&archive);
    let listing = wait_bounded_output(&mut list_cmd, std::time::Duration::from_secs(60))?;
    ensure!(listing.status.success(), "Cannot list Sculta archive");
    let names = String::from_utf8(listing.stdout)?;
    let entries: Vec<_> = names
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    ensure!(
        entries.contains(&expected_cli.as_str())
            && entries
                .iter()
                .all(|name| *name == expected_cli || *name == expected_mcp),
        "Unexpected Sculta archive entry"
    );
    for name in &entries {
        let path = stage.0.join(name);
        let file = fs::File::create_new(&path)?;
        let mut extract_cmd = vh_codefilm::sanitized_command("tar", &stage.0);
        extract_cmd
            .arg(extract_flag)
            .arg(&archive)
            .arg(name)
            .stdout(file);
        let status = wait_bounded_status(&mut extract_cmd, std::time::Duration::from_secs(60))?;
        ensure!(
            status.success() && fs::metadata(&path)?.len() > 0,
            "Cannot extract {name}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
    }
    let staged = ScultaAdapter::with_binaries(
        Some(stage.0.join(&expected_cli)),
        None,
        stage.0.clone(),
    );
    ensure!(staged.doctor().ready, "Staged Sculta failed doctor");
    for name in entries {
        fs::rename(stage.0.join(name), dir.join(name))?;
    }
    let report = ScultaAdapter::default().doctor();
    ensure!(report.ready, "Installed Sculta failed doctor");
    if json {
        emit_json(&json!(report))
    } else {
        println!(
            "Installed Sculta {} into {}",
            report.version.as_deref().unwrap_or("unknown"),
            report.install_dir.display()
        );
        Ok(())
    }
}

fn wait_bounded_output(
    cmd: &mut Command,
    timeout: std::time::Duration,
) -> Result<std::process::Output> {
    use std::io::Read as _;
    use std::process::Stdio;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let status = wait_child_bounded(&mut child, timeout)?;
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

fn wait_bounded_status(
    cmd: &mut Command,
    timeout: std::time::Duration,
) -> Result<std::process::ExitStatus> {
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::null()).spawn()?;
    wait_child_bounded(&mut child, timeout)
}

fn wait_child_bounded(
    child: &mut std::process::Child,
    timeout: std::time::Duration,
) -> Result<std::process::ExitStatus> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Sculta archive command timed out");
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}
