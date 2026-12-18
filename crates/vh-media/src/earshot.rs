//! Security-hardened adapter for the isolated local `earshot` `CLI` virtual environment.
//!
//! All subprocess invocations execute strictly against an absolute, non-symlink binary path
//! (never global `PATH`), clear inherited host environment variables, isolate `HOME` and
//! `XDG_CACHE_HOME` inside private per-run `0o700` temp directories, disable Python user-site
//! imports, cap worker threads, bound stdout/stderr draining, and enforce process-group timeout
//! reaping.

use crate::{MediaError, reject_url_or_symlink, sha256_file};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};
use vh_core::proc::{drain_pipe_bounded, kill_process_group_and_reap};
use vh_core::{ArtifactHash, ConfinedPath};

/// Default thread ceiling passed to `earshot` and `BLAS`/`OpenMP` runtimes.
pub const EARSHOT_DEFAULT_THREADS: u8 = 3;

/// Commercial-safe license tag recorded on every procedural `earshot` artifact.
pub const EARSHOT_LICENSE_TAG: &str =
    "MIT procedural / commercial-safe / zero attribution required";

/// Allowed audio file extensions for `earshot` `make` and `build` outputs.
pub const EARSHOT_ALLOWED_EXTENSIONS: &[&str] = &["wav", "flac", "ogg", "mp3", "m4a", "webm"];

const EARSHOT_BASE_PATH_ENV: &str = "/usr/local/bin:/usr/bin:/bin";
const EARSHOT_MAX_PROMPT_CHARS: usize = 500;
const EARSHOT_MAX_PIPE_BYTES: usize = 1_048_576;

/// Diagnostic report returned by [`EarshotAdapter::doctor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarshotDoctorReport {
    pub bin_path: PathBuf,
    pub installed: bool,
    pub version: Option<String>,
    pub threads: u8,
    pub listen_ready: bool,
    pub notes: Vec<String>,
}

/// Structured audio analysis returned by `earshot describe --json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EarshotDescription {
    pub audio_path: PathBuf,
    pub summary: String,
    pub tags: Vec<String>,
    pub audioset_labels: Vec<String>,
    pub duration_sec: Option<f64>,
    pub lufs: Option<f64>,
    pub raw_json: serde_json::Value,
}

/// Provenance-tagged procedural sound effect artifact produced by `earshot make` or `earshot build`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EarshotArtifact {
    pub prompt: String,
    pub output_path: PathBuf,
    pub variant_paths: Vec<PathBuf>,
    pub recipe_path: Option<PathBuf>,
    pub sha256: Option<ArtifactHash>,
    pub license: String,
    pub commercial_safe: bool,
    pub attribution_required: bool,
    pub command_kind: String,
    pub raw_json: serde_json::Value,
}

/// Isolated local `earshot` `CLI` adapter with strict binary validation and environment clearing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarshotAdapter {
    pub bin_path: PathBuf,
    pub threads: u8,
    pub timeout_secs: u64,
}

fn default_earshot_bin_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("/nonexistent"), PathBuf::from);
    vh_core::compat::data_root(&home).join("venvs/earshot/bin/earshot")
}

impl Default for EarshotAdapter {
    fn default() -> Self {
        Self {
            bin_path: default_earshot_bin_path(),
            threads: EARSHOT_DEFAULT_THREADS,
            timeout_secs: 120,
        }
    }
}

impl EarshotAdapter {
    /// Creates an adapter pointing to a specific absolute `earshot` binary path.
    pub fn with_bin_path(bin_path: PathBuf) -> Self {
        Self {
            bin_path,
            ..Self::default()
        }
    }

    /// Sets the per-invocation timeout in seconds (clamped to at least 1 second).
    #[must_use]
    pub fn with_timeout_secs(mut self, secs: u64) -> Self {
        self.timeout_secs = secs.max(1);
        self
    }

    /// Sets the worker thread ceiling (clamped to `1..=8`).
    #[must_use]
    pub fn with_threads(mut self, threads: u8) -> Self {
        self.threads = threads.clamp(1, 8);
        self
    }

    fn normalized_threads(&self) -> u8 {
        self.threads.clamp(1, 8)
    }

    fn validate_binary(&self) -> Result<(), MediaError> {
        if !self.bin_path.is_absolute() {
            return Err(MediaError::ToolFailed {
                tool: "earshot".to_owned(),
                stderr: format!(
                    "refused non-absolute earshot binary path (global PATH lookup disabled): {}",
                    self.bin_path.display()
                ),
            });
        }
        if has_parent_dir_component(&self.bin_path) {
            return Err(MediaError::Core(vh_core::CoreError::PathConfined(
                self.bin_path.clone(),
            )));
        }
        reject_symlink_ancestors_and_self(&self.bin_path)?;

        let meta = std::fs::symlink_metadata(&self.bin_path).map_err(|_| {
            MediaError::ToolFailed {
                tool: "earshot".to_owned(),
                stderr: format!(
                    "isolated earshot binary not found at {}",
                    self.bin_path.display()
                ),
            }
        })?;
        if meta.file_type().is_symlink() {
            return Err(MediaError::SymlinkRefused(self.bin_path.clone()));
        }
        if !meta.is_file() {
            return Err(MediaError::ToolFailed {
                tool: "earshot".to_owned(),
                stderr: format!(
                    "earshot binary path is not a regular file: {}",
                    self.bin_path.display()
                ),
            });
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if (meta.permissions().mode() & 0o111) == 0 {
                return Err(MediaError::ToolFailed {
                    tool: "earshot".to_owned(),
                    stderr: format!(
                        "earshot binary path is not executable: {}",
                        self.bin_path.display()
                    ),
                });
            }
        }
        Ok(())
    }

    /// Builds a `Command` for `self.bin_path` with `env_clear()` and only minimal safe
    /// runtime variables (`PATH`, thread caps, `PYTHONNOUSERSITE`, `PYTHONDONTWRITEBYTECODE`,
    /// `TMPDIR`, and private per-invocation `HOME` and `XDG_CACHE_HOME` paths).
    pub fn build_sanitized_earshot_command(&self, args: &[String]) -> Command {
        let base = std::env::temp_dir().join(format!("vh-earshot-{}", ulid::Ulid::new()));
        self.build_sanitized_earshot_command_with_dirs(
            args,
            &base.join("home"),
            &base.join("cache"),
        )
    }

    /// Builds a sanitized `Command` for `self.bin_path` using caller-supplied isolated
    /// `HOME` and `XDG_CACHE_HOME` directories.
    pub fn build_sanitized_earshot_command_with_dirs(
        &self,
        args: &[String],
        isolated_home: &Path,
        isolated_cache: &Path,
    ) -> Command {
        let threads = self.normalized_threads().to_string();
        let path_env = self
            .bin_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty() && parent.is_dir())
            .map_or_else(
                || EARSHOT_BASE_PATH_ENV.to_owned(),
                |parent| format!("{}:{EARSHOT_BASE_PATH_ENV}", parent.display()),
            );

        let mut cmd = Command::new(&self.bin_path);
        cmd.env_clear()
            .env("PATH", path_env)
            .env("EARSHOT_THREADS", &threads)
            .env("OMP_NUM_THREADS", &threads)
            .env("OPENBLAS_NUM_THREADS", &threads)
            .env("MKL_NUM_THREADS", &threads)
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("TMPDIR", "/tmp")
            .env("HOME", isolated_home)
            .env("XDG_CACHE_HOME", isolated_cache)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    /// Validates `audio_path` and builds `earshot describe` `CLI` arguments without spawning.
    pub fn build_describe_args(&self, audio_path: &Path) -> Result<Vec<String>, MediaError> {
        if audio_path.as_os_str().is_empty() || has_parent_dir_component(audio_path) {
            return Err(MediaError::Core(vh_core::CoreError::PathConfined(
                audio_path.to_path_buf(),
            )));
        }
        reject_url_or_symlink(audio_path)?;
        reject_symlink_ancestors_and_self(audio_path)?;

        let path_str = audio_path.to_str().ok_or_else(|| MediaError::ToolFailed {
            tool: "earshot".to_owned(),
            stderr: format!("audio path is not valid UTF-8: {}", audio_path.display()),
        })?;
        if path_str.starts_with('-') {
            return Err(MediaError::ToolFailed {
                tool: "earshot".to_owned(),
                stderr: format!("refused audio path starting with '-': {path_str}"),
            });
        }

        Ok(vec![
            "describe".to_owned(),
            "--json".to_owned(),
            "--threads".to_owned(),
            self.normalized_threads().to_string(),
            "--".to_owned(),
            path_str.to_owned(),
        ])
    }

    /// Validates `prompt` and confined `out_path` and builds `earshot make` `CLI` arguments.
    pub fn build_make_sfx_args(
        &self,
        prompt: &str,
        out_path: &ConfinedPath,
        variations: u8,
    ) -> Result<Vec<String>, MediaError> {
        let clean_prompt = validate_prompt(prompt)?;
        let out_str = validate_output_path(out_path)?;
        let count = variations.clamp(1, 8);
        reject_preexisting_variant_targets(out_path, count)?;

        Ok(vec![
            "make".to_owned(),
            "-o".to_owned(),
            out_str,
            "--n".to_owned(),
            count.to_string(),
            "--json".to_owned(),
            "--threads".to_owned(),
            self.normalized_threads().to_string(),
            "--".to_owned(),
            clean_prompt,
        ])
    }

    /// Validates `prompt` and confined `out_path` and builds `earshot build` `CLI` arguments.
    pub fn build_build_sfx_args(
        &self,
        prompt: &str,
        out_path: &ConfinedPath,
    ) -> Result<Vec<String>, MediaError> {
        let clean_prompt = validate_prompt(prompt)?;
        let out_str = validate_output_path(out_path)?;
        reject_preexisting_recipe_sidecar(out_path)?;

        Ok(vec![
            "build".to_owned(),
            "-o".to_owned(),
            out_str,
            "--no-listen".to_owned(),
            "--json".to_owned(),
            "--threads".to_owned(),
            self.normalized_threads().to_string(),
            "--".to_owned(),
            clean_prompt,
        ])
    }

    /// Inspects the configured isolated `earshot` binary without falling back to global `PATH`.
    pub fn doctor(&self) -> EarshotDoctorReport {
        let threads = self.normalized_threads();
        let mut notes = Vec::new();

        if let Err(err) = self.validate_binary() {
            notes.push(format!("earshot unavailable: {err}"));
            notes.push(
                "install isolated earshot into ~/.local/share/clipnic/venvs/earshot (global PATH lookup is disabled)"
                    .to_owned(),
            );
            return EarshotDoctorReport {
                bin_path: self.bin_path.clone(),
                installed: false,
                version: None,
                threads,
                listen_ready: false,
                notes,
            };
        }

        let version_args = vec!["--version".to_owned()];
        let version = match self.run_bounded(&version_args, 10, "earshot --version") {
            Ok(out) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                stdout
                    .lines()
                    .chain(stderr.lines())
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(ToOwned::to_owned)
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                notes.push(format!(
                    "earshot --version exited with {}: {}",
                    out.status,
                    stderr.trim()
                ));
                None
            }
            Err(err) => {
                notes.push(format!("earshot --version failed: {err}"));
                None
            }
        };

        let doctor_args = vec!["doctor".to_owned()];
        let listen_ready = match self.run_bounded(&doctor_args, 15, "earshot doctor") {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let combined = format!("{stdout}\n{stderr}");
                let lower = combined.to_ascii_lowercase();
                for line in combined
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .take(8)
                {
                    notes.push(line.to_owned());
                }
                if out.status.success() {
                    let listen_missing = lower.contains("listen")
                        && (lower.contains("not installed")
                            || lower.contains("missing")
                            || lower.contains("unavailable")
                            || lower.contains("error"));
                    !listen_missing
                } else {
                    false
                }
            }
            Err(err) => {
                notes.push(format!("earshot doctor check failed: {err}"));
                false
            }
        };

        EarshotDoctorReport {
            bin_path: self.bin_path.clone(),
            installed: version.is_some() || listen_ready,
            version,
            threads,
            listen_ready,
            notes,
        }
    }

    /// Runs `earshot describe --json` on `audio_path` under bounded execution and parses output.
    pub fn describe_audio(&self, audio_path: &Path) -> Result<EarshotDescription, MediaError> {
        self.validate_binary()?;
        let args = self.build_describe_args(audio_path)?;
        if !audio_path.is_file() {
            return Err(MediaError::ToolFailed {
                tool: "earshot describe".to_owned(),
                stderr: format!("audio file does not exist: {}", audio_path.display()),
            });
        }

        let out = self.run_bounded(&args, self.timeout_secs, "earshot describe")?;
        if !out.status.success() {
            return Err(MediaError::ToolFailed {
                tool: "earshot describe".to_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            });
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        parse_describe_output(audio_path, &stdout)
    }

    /// Runs `earshot make` to generate procedural `SFX` variations inside a confined `out_path`.
    pub fn make_sfx(
        &self,
        prompt: &str,
        out_path: &ConfinedPath,
        variations: u8,
    ) -> Result<EarshotArtifact, MediaError> {
        self.validate_binary()?;
        ensure_confined_parent_dir(out_path)?;
        reject_preexisting_variant_targets(out_path, variations.clamp(1, 8))?;
        let args = self.build_make_sfx_args(prompt, out_path, variations)?;

        let out = self.run_bounded(&args, self.timeout_secs, "earshot make")?;
        if !out.status.success() {
            return Err(MediaError::ToolFailed {
                tool: "earshot make".to_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            });
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut artifact = parse_sfx_output(prompt, out_path.as_path(), "make", &stdout)?;
        verify_and_hash_sfx_output(out_path, &mut artifact, "earshot make")?;
        Ok(artifact)
    }

    /// Runs `earshot build --no-listen` to synthesize a procedural `SFX` and optional recipe file.
    pub fn build_sfx(
        &self,
        prompt: &str,
        out_path: &ConfinedPath,
    ) -> Result<EarshotArtifact, MediaError> {
        self.validate_binary()?;
        ensure_confined_parent_dir(out_path)?;
        reject_preexisting_recipe_sidecar(out_path)?;
        let args = self.build_build_sfx_args(prompt, out_path)?;

        let out = self.run_bounded(&args, self.timeout_secs, "earshot build")?;
        if !out.status.success() {
            return Err(MediaError::ToolFailed {
                tool: "earshot build".to_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            });
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut artifact = parse_sfx_output(prompt, out_path.as_path(), "build", &stdout)?;
        if artifact.recipe_path.is_none() {
            artifact.recipe_path = detect_recipe_sidecar(out_path.as_path());
        }
        verify_and_hash_sfx_output(out_path, &mut artifact, "earshot build")?;
        Ok(artifact)
    }

    fn run_bounded(
        &self,
        args: &[String],
        timeout_secs: u64,
        tool: &str,
    ) -> Result<Output, MediaError> {
        let isolated = create_private_isolated_root()?;
        let mut cmd = self.build_sanitized_earshot_command_with_dirs(
            args,
            isolated.home(),
            isolated.cache(),
        );
        run_command_bounded(&mut cmd, timeout_secs, tool)
    }
}

/// Parses `earshot describe --json` stdout (tolerating leading non-`JSON` log lines).
pub fn parse_describe_output(
    audio_path: &Path,
    stdout: &str,
) -> Result<EarshotDescription, MediaError> {
    let raw_json = extract_json_object(stdout).ok_or_else(|| MediaError::ToolFailed {
        tool: "earshot describe".to_owned(),
        stderr: format!(
            "unable to locate JSON object in earshot describe output: {}",
            stdout.trim()
        ),
    })?;

    let summary = raw_json
        .get("summary")
        .or_else(|| raw_json.get("description"))
        .or_else(|| raw_json.get("caption"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();

    let tags = parse_string_or_labeled_list(raw_json.get("tags"));
    let audioset_labels = parse_string_or_labeled_list(
        raw_json
            .get("audioset_labels")
            .or_else(|| raw_json.get("audioset"))
            .or_else(|| raw_json.get("audioset_tags")),
    );

    let duration_sec = raw_json
        .get("duration_sec")
        .or_else(|| raw_json.get("duration"))
        .or_else(|| raw_json.pointer("/audio/duration"))
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite());

    let lufs = raw_json
        .get("lufs")
        .or_else(|| raw_json.get("loudness_lufs"))
        .or_else(|| raw_json.get("integrated_lufs"))
        .or_else(|| raw_json.pointer("/loudness/lufs"))
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite());

    Ok(EarshotDescription {
        audio_path: audio_path.to_path_buf(),
        summary,
        tags,
        audioset_labels,
        duration_sec,
        lufs,
        raw_json,
    })
}

/// Parses optional `JSON` metadata from `earshot make` or `earshot build` stdout and stamps
/// commercial-safe `MIT` procedural provenance.
///
/// `sha256` is left `None` here so `out_path` is verified for confinement and hashed exactly
/// once in [`EarshotAdapter::make_sfx`] and [`EarshotAdapter::build_sfx`].
pub fn parse_sfx_output(
    prompt: &str,
    out_path: &Path,
    command_kind: &str,
    stdout: &str,
) -> Result<EarshotArtifact, MediaError> {
    let raw_json = extract_json_object(stdout).unwrap_or_else(|| {
        let trimmed = stdout.trim();
        if trimmed.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::Value::String(trimmed.to_owned())
        }
    });

    let mut variant_paths = Vec::new();
    for key in ["variants", "files"] {
        if let Some(arr) = raw_json.get(key).and_then(serde_json::Value::as_array) {
            for item in arr {
                let candidate = item.as_str().or_else(|| {
                    item.as_object().and_then(|obj| {
                        obj.get("path")
                            .or_else(|| obj.get("file"))
                            .or_else(|| obj.get("output"))
                            .and_then(serde_json::Value::as_str)
                    })
                });
                if let Some(raw_path) = candidate.map(str::trim).filter(|s| !s.is_empty()) {
                    let path_buf = PathBuf::from(raw_path);
                    if !variant_paths.contains(&path_buf) {
                        variant_paths.push(path_buf);
                    }
                }
            }
        }
    }

    let recipe_path = raw_json
        .get("recipe")
        .or_else(|| raw_json.get("recipe_path"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| detect_recipe_sidecar(out_path));

    Ok(EarshotArtifact {
        prompt: prompt.to_owned(),
        output_path: out_path.to_path_buf(),
        variant_paths,
        recipe_path,
        sha256: None,
        license: EARSHOT_LICENSE_TAG.to_owned(),
        commercial_safe: true,
        attribution_required: false,
        command_kind: command_kind.to_owned(),
        raw_json,
    })
}

fn has_parent_dir_component(path: &Path) -> bool {
    path.components()
        .any(|comp| matches!(comp, Component::ParentDir))
}

fn reject_symlink_ancestors_and_self(path: &Path) -> Result<(), MediaError> {
    let mut prefix = PathBuf::new();
    for comp in path.components() {
        prefix.push(comp.as_os_str());
        if prefix == Path::new("/home")
            || prefix == Path::new("/var/run")
            || prefix == Path::new("/tmp")
        {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&prefix)
            && meta.file_type().is_symlink()
        {
            return Err(MediaError::SymlinkRefused(prefix));
        }
    }
    Ok(())
}

fn validate_prompt(prompt: &str) -> Result<String, MediaError> {
    if prompt.chars().any(char::is_control) {
        return Err(MediaError::ToolFailed {
            tool: "earshot".to_owned(),
            stderr: "earshot prompt must not contain control characters".to_owned(),
        });
    }
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err(MediaError::ToolFailed {
            tool: "earshot".to_owned(),
            stderr: "earshot prompt cannot be empty".to_owned(),
        });
    }
    if trimmed.chars().count() > EARSHOT_MAX_PROMPT_CHARS {
        return Err(MediaError::ToolFailed {
            tool: "earshot".to_owned(),
            stderr: format!(
                "earshot prompt exceeds maximum length of {EARSHOT_MAX_PROMPT_CHARS} characters"
            ),
        });
    }
    Ok(trimmed.to_owned())
}

fn validate_output_path(out_path: &ConfinedPath) -> Result<String, MediaError> {
    let path = out_path.as_path();
    reject_url_or_symlink(path)?;
    reject_symlink_ancestors_and_self(path)?;

    let ext_allowed = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ext| {
            EARSHOT_ALLOWED_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        });
    if !ext_allowed {
        return Err(MediaError::ToolFailed {
            tool: "earshot".to_owned(),
            stderr: format!(
                "unsupported earshot output extension (allowed: {}): {}",
                EARSHOT_ALLOWED_EXTENSIONS.join(", "),
                path.display()
            ),
        });
    }

    if path.exists() {
        return Err(MediaError::TargetExists(path.to_path_buf()));
    }

    let path_str = path.to_str().ok_or_else(|| MediaError::ToolFailed {
        tool: "earshot".to_owned(),
        stderr: format!("output path is not valid UTF-8: {}", path.display()),
    })?;
    if path_str.is_empty() || path_str.starts_with('-') {
        return Err(MediaError::ToolFailed {
            tool: "earshot".to_owned(),
            stderr: format!("refused unsafe output path: {path_str}"),
        });
    }
    Ok(path_str.to_owned())
}

fn ensure_confined_parent_dir(out_path: &ConfinedPath) -> Result<(), MediaError> {
    if let Some(parent) = out_path.as_path().parent() {
        reject_symlink_ancestors_and_self(parent)?;
        if !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

struct IsolatedRunDirs {
    root: PathBuf,
    home: PathBuf,
    cache: PathBuf,
}

impl IsolatedRunDirs {
    fn home(&self) -> &Path {
        &self.home
    }

    fn cache(&self) -> &Path {
        &self.cache
    }
}

impl Drop for IsolatedRunDirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn create_dir_0700(path: &Path) -> Result<(), MediaError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().mode(0o700).create(path)?;
    }
    #[cfg(not(unix))]
    {
        std::fs::DirBuilder::new().create(path)?;
    }
    Ok(())
}

fn create_private_isolated_root() -> Result<IsolatedRunDirs, MediaError> {
    let root = std::env::temp_dir().join(format!("vh-earshot-{}", ulid::Ulid::new()));
    create_dir_0700(&root)?;

    let home = root.join("home");
    let cache = root.join("cache");
    let guard = IsolatedRunDirs { root, home, cache };
    create_dir_0700(guard.home())?;
    create_dir_0700(guard.cache())?;
    Ok(guard)
}

fn recipe_sidecar_path(out_path: &Path) -> Option<PathBuf> {
    let parent = out_path.parent()?;
    let stem = out_path.file_stem()?.to_str()?;
    Some(parent.join(format!("{stem}.recipe.json")))
}

fn reject_preexisting_recipe_sidecar(out_path: &ConfinedPath) -> Result<(), MediaError> {
    if let Some(sidecar) = recipe_sidecar_path(out_path.as_path())
        && let Ok(meta) = std::fs::symlink_metadata(&sidecar)
    {
        if meta.file_type().is_symlink() {
            return Err(MediaError::SymlinkRefused(sidecar));
        }
        return Err(MediaError::TargetExists(sidecar));
    }
    Ok(())
}

fn reject_preexisting_variant_targets(
    out_path: &ConfinedPath,
    variations: u8,
) -> Result<(), MediaError> {
    let count = variations.clamp(1, 8);
    if count <= 1 {
        return Ok(());
    }
    let path = out_path.as_path();
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let Some(stem) = path.file_stem().and_then(std::ffi::OsStr::to_str) else {
        return Ok(());
    };

    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let entry_path = entry.path();
            if entry.file_name().to_string_lossy().starts_with(stem)
                && let Ok(meta) = std::fs::symlink_metadata(&entry_path)
                && meta.file_type().is_symlink()
            {
                return Err(MediaError::SymlinkRefused(entry_path));
            }
        }
    }

    if let Some(ext) = path.extension().and_then(std::ffi::OsStr::to_str) {
        for idx in 1..=count {
            for sep in ['_', '-'] {
                let candidate = parent.join(format!("{stem}{sep}{idx}.{ext}"));
                if let Ok(meta) = std::fs::symlink_metadata(&candidate) {
                    if meta.file_type().is_symlink() {
                        return Err(MediaError::SymlinkRefused(candidate));
                    }
                    return Err(MediaError::TargetExists(candidate));
                }
            }
        }
    }

    Ok(())
}

fn detect_recipe_sidecar(out_path: &Path) -> Option<PathBuf> {
    let candidate = recipe_sidecar_path(out_path)?;
    let meta = std::fs::symlink_metadata(&candidate).ok()?;
    (meta.is_file() && !meta.file_type().is_symlink()).then_some(candidate)
}

fn confine_reported_path(out_path: &ConfinedPath, candidate: &Path) -> Option<PathBuf> {
    if candidate.as_os_str().is_empty() || has_parent_dir_component(candidate) {
        return None;
    }
    if reject_url_or_symlink(candidate).is_err() {
        return None;
    }
    let resolved_candidate = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else if let Some(parent) = out_path.as_path().parent() {
        let beside_out = parent.join(candidate);
        if std::fs::symlink_metadata(&beside_out).is_ok() {
            beside_out
        } else {
            candidate.to_path_buf()
        }
    } else {
        candidate.to_path_buf()
    };

    let confined = ConfinedPath::new(out_path.root(), &resolved_candidate).ok()?;
    if reject_symlink_ancestors_and_self(confined.as_path()).is_err() {
        return None;
    }
    if let Ok(meta) = std::fs::symlink_metadata(confined.as_path())
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return None;
    }
    Some(confined.as_path().to_path_buf())
}

fn verify_and_hash_sfx_output(
    out_path: &ConfinedPath,
    artifact: &mut EarshotArtifact,
    tool: &str,
) -> Result<(), MediaError> {
    let path = out_path.as_path();
    reject_url_or_symlink(path)?;
    reject_symlink_ancestors_and_self(path)?;
    let meta = std::fs::symlink_metadata(path).map_err(|_| MediaError::ToolFailed {
        tool: tool.to_owned(),
        stderr: format!(
            "{tool} completed without creating expected output file: {}",
            path.display()
        ),
    })?;
    if meta.file_type().is_symlink() {
        return Err(MediaError::SymlinkRefused(path.to_path_buf()));
    }
    if !meta.is_file() {
        return Err(MediaError::ToolFailed {
            tool: tool.to_owned(),
            stderr: format!(
                "{tool} completed without creating expected regular output file: {}",
                path.display()
            ),
        });
    }

    let mut confined_variants = Vec::with_capacity(artifact.variant_paths.len());
    for candidate in &artifact.variant_paths {
        if let Some(confined) = confine_reported_path(out_path, candidate)
            && !confined_variants.contains(&confined)
        {
            confined_variants.push(confined);
        }
    }
    artifact.variant_paths = confined_variants;

    artifact.recipe_path = artifact
        .recipe_path
        .as_deref()
        .and_then(|candidate| confine_reported_path(out_path, candidate));

    artifact.output_path = path.to_path_buf();
    artifact.sha256 = Some(sha256_file(path)?);
    Ok(())
}

fn extract_json_object(stdout: &str) -> Option<serde_json::Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && val.is_object()
    {
        return Some(val);
    }

    for (idx, _) in stdout.match_indices('{') {
        let at_line_start = idx == 0
            || stdout[..idx]
                .rsplit('\n')
                .next()
                .is_some_and(|prefix| prefix.trim().is_empty());
        if at_line_start
            && let Some(Ok(val)) = serde_json::Deserializer::from_str(&stdout[idx..])
                .into_iter::<serde_json::Value>()
                .next()
            && val.is_object()
        {
            return Some(val);
        }
    }

    for (idx, _) in stdout.match_indices('{') {
        if let Some(Ok(val)) = serde_json::Deserializer::from_str(&stdout[idx..])
            .into_iter::<serde_json::Value>()
            .next()
            && val.is_object()
        {
            return Some(val);
        }
    }

    None
}

fn parse_string_or_labeled_list(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(arr) = value.and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut items = Vec::with_capacity(arr.len());
    for entry in arr {
        if let Some(text) = entry.as_str() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                items.push(trimmed.to_owned());
            }
        } else if let Some(obj) = entry.as_object() {
            let extracted = obj
                .get("tag")
                .or_else(|| obj.get("label"))
                .or_else(|| obj.get("name"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(text) = extracted {
                items.push(text.to_owned());
            }
        }
    }
    items
}

fn run_command_bounded(
    cmd: &mut Command,
    timeout_secs: u64,
    tool: &str,
) -> Result<Output, MediaError> {
    let timeout = Duration::from_secs(timeout_secs.max(1));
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
            drain_pipe_bounded(pipe, EARSHOT_MAX_PIPE_BYTES)
        })
    });
    let stderr_handle = std::thread::spawn(move || {
        stderr_pipe.map_or_else(Vec::new, |pipe| {
            drain_pipe_bounded(pipe, EARSHOT_MAX_PIPE_BYTES)
        })
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(exit_status)) => break exit_status,
            Ok(None) => {}
            Err(err) => {
                kill_process_group_and_reap(&mut child);
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(MediaError::Io(err));
            }
        }
        if start.elapsed() >= timeout {
            kill_process_group_and_reap(&mut child);
            let _ = stdout_handle.join();
            let stderr_bytes = stderr_handle.join().unwrap_or_default();
            let stderr_text = String::from_utf8_lossy(&stderr_bytes);
            return Err(MediaError::ToolFailed {
                tool: tool.to_owned(),
                stderr: format!(
                    "timed out after {}s; partial stderr: {}",
                    timeout.as_secs(),
                    stderr_text.trim()
                ),
            });
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn default_bin_path_uses_isolated_venv_and_refuses_relative_path() {
        struct EnvGuard(Vec<(&'static str, Option<std::ffi::OsString>)>);
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                for (key, value) in self.0.drain(..).rev() {
                    // SAFETY: restores process env vars mutated only inside this test.
                    unsafe {
                        match value {
                            Some(v) => std::env::set_var(key, v),
                            None => std::env::remove_var(key),
                        }
                    }
                }
            }
        }

        let fake_home = tempfile::tempdir().expect("temp home");
        let _guard = EnvGuard(
            ["HOME", "XDG_DATA_HOME", "CLIPNIC_DATA_DIR", "VH_DATA_DIR"]
                .into_iter()
                .map(|k| (k, std::env::var_os(k)))
                .collect(),
        );
        // SAFETY: isolated to this test's env guard; restored on drop.
        unsafe {
            std::env::set_var("HOME", fake_home.path());
            std::env::remove_var("XDG_DATA_HOME");
            std::env::remove_var("CLIPNIC_DATA_DIR");
            std::env::remove_var("VH_DATA_DIR");
        }

        let adapter = EarshotAdapter::default();
        assert!(adapter.bin_path.is_absolute());
        assert_eq!(
            adapter.bin_path,
            fake_home
                .path()
                .join(".local/share/clipnic/venvs/earshot/bin/earshot")
        );
        assert_eq!(adapter.threads, EARSHOT_DEFAULT_THREADS);
        assert_eq!(adapter.timeout_secs, 120);

        let relative = EarshotAdapter::with_bin_path(PathBuf::from("earshot"));
        assert!(matches!(
            relative.validate_binary(),
            Err(MediaError::ToolFailed { .. })
        ));
        let report = relative.doctor();
        assert!(!report.installed);
        assert!(!report.listen_ready);
        assert_eq!(report.version, None);
        assert_ne!(report.notes.len(), 0);

        let traversal = EarshotAdapter::with_bin_path(PathBuf::from(
            "/tmp/clipnic/../venvs/earshot/bin/earshot",
        ));
        assert!(matches!(
            traversal.validate_binary(),
            Err(MediaError::Core(vh_core::CoreError::PathConfined(_)))
        ));
    }

    #[test]
    fn path_confinement_extension_overwrite_symlink_and_prompt_validation() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let adapter = EarshotAdapter::default();

        // Traversal outside root is rejected by ConfinedPath.
        assert!(ConfinedPath::new(tmp.path(), Path::new("../escape.wav")).is_err());

        // Unsupported .sh extension is refused.
        let bad_ext = ConfinedPath::new(tmp.path(), Path::new("payload.sh")).expect("confined");
        assert!(matches!(
            adapter.build_make_sfx_args("cinematic whoosh", &bad_ext, 1),
            Err(MediaError::ToolFailed { .. })
        ));
        assert!(matches!(
            adapter.build_build_sfx_args("cinematic whoosh", &bad_ext),
            Err(MediaError::ToolFailed { .. })
        ));

        // Pre-existing file refuses overwrite.
        let existing_path = tmp.path().join("existing.wav");
        std::fs::write(&existing_path, b"RIFF").expect("write existing");
        let existing = ConfinedPath::new(tmp.path(), Path::new("existing.wav")).expect("confined");
        assert!(matches!(
            adapter.build_make_sfx_args("metallic hit", &existing, 1),
            Err(MediaError::TargetExists(_))
        ));

        // Symlink target is refused by ConfinedPath and describe_args.
        #[cfg(unix)]
        {
            let real_target = tmp.path().join("real.wav");
            std::fs::write(&real_target, b"RIFF").expect("write real");
            let link_path = tmp.path().join("link.wav");
            std::os::unix::fs::symlink(&real_target, &link_path).expect("symlink");
            assert!(ConfinedPath::new(tmp.path(), Path::new("link.wav")).is_err());
            assert!(matches!(
                adapter.build_describe_args(&link_path),
                Err(MediaError::SymlinkRefused(_))
            ));
        }

        // Empty, control-char, and oversized prompts are refused.
        let valid_out = ConfinedPath::new(tmp.path(), Path::new("clean.wav")).expect("confined");
        assert!(matches!(
            adapter.build_make_sfx_args("   ", &valid_out, 1),
            Err(MediaError::ToolFailed { .. })
        ));
        assert!(matches!(
            adapter.build_make_sfx_args("whoosh\nrm -rf /", &valid_out, 1),
            Err(MediaError::ToolFailed { .. })
        ));
        assert!(matches!(
            adapter.build_make_sfx_args("whoosh\0null", &valid_out, 1),
            Err(MediaError::ToolFailed { .. })
        ));
        assert!(matches!(
            adapter.build_make_sfx_args("whoosh\rreturn", &valid_out, 1),
            Err(MediaError::ToolFailed { .. })
        ));
        let too_long = "a".repeat(501);
        assert!(matches!(
            adapter.build_build_sfx_args(&too_long, &valid_out),
            Err(MediaError::ToolFailed { .. })
        ));

        // URL and leading-dash audio paths are rejected in describe_args.
        assert!(matches!(
            adapter.build_describe_args(Path::new("https://example.com/clip.wav")),
            Err(MediaError::UrlInputRefused(_))
        ));
        assert!(matches!(
            adapter.build_describe_args(Path::new("-leading-dash.wav")),
            Err(MediaError::ToolFailed { .. })
        ));
    }

    #[test]
    fn builds_exact_cli_args_with_clamping_and_option_terminator() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let audio = tmp.path().join("sample.wav");
        let out = ConfinedPath::new(tmp.path(), Path::new("sfx-out.flac")).expect("confined");

        let adapter = EarshotAdapter::default().with_threads(99).with_timeout_secs(0);
        assert_eq!(adapter.threads, 8);
        assert_eq!(adapter.timeout_secs, 1);

        let describe_args = adapter.build_describe_args(&audio).expect("describe args");
        assert_eq!(
            describe_args,
            vec![
                "describe".to_owned(),
                "--json".to_owned(),
                "--threads".to_owned(),
                "8".to_owned(),
                "--".to_owned(),
                audio.to_string_lossy().into_owned(),
            ]
        );

        let default_adapter = EarshotAdapter::default();
        let make_min = default_adapter
            .build_make_sfx_args("-deep sub boom", &out, 0)
            .expect("make min");
        assert_eq!(
            make_min,
            vec![
                "make".to_owned(),
                "-o".to_owned(),
                out.as_path().to_string_lossy().into_owned(),
                "--n".to_owned(),
                "1".to_owned(),
                "--json".to_owned(),
                "--threads".to_owned(),
                "3".to_owned(),
                "--".to_owned(),
                "-deep sub boom".to_owned(),
            ]
        );

        let make_max = default_adapter
            .build_make_sfx_args("glass shatter", &out, 99)
            .expect("make max");
        assert_eq!(make_max[4], "8");

        let build_args = default_adapter
            .build_build_sfx_args("-retro synth laser", &out)
            .expect("build args");
        assert_eq!(
            build_args,
            vec![
                "build".to_owned(),
                "-o".to_owned(),
                out.as_path().to_string_lossy().into_owned(),
                "--no-listen".to_owned(),
                "--json".to_owned(),
                "--threads".to_owned(),
                "3".to_owned(),
                "--".to_owned(),
                "-retro synth laser".to_owned(),
            ]
        );
    }

    #[test]
    fn sanitized_command_clears_host_env_and_sets_safe_minimal_vars() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let fake_bin = tmp.path().join("earshot");
        let adapter = EarshotAdapter::with_bin_path(fake_bin.clone());
        let args = vec!["--version".to_owned()];

        let cmd = adapter.build_sanitized_earshot_command(&args);
        assert_eq!(cmd.get_program(), fake_bin.as_os_str());

        let env_map: HashMap<String, String> = cmd
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect();

        assert_eq!(env_map.len(), 10);
        assert_eq!(env_map.get("EARSHOT_THREADS").map(String::as_str), Some("3"));
        assert_eq!(env_map.get("OMP_NUM_THREADS").map(String::as_str), Some("3"));
        assert_eq!(
            env_map.get("OPENBLAS_NUM_THREADS").map(String::as_str),
            Some("3")
        );
        assert_eq!(env_map.get("MKL_NUM_THREADS").map(String::as_str), Some("3"));
        assert_eq!(
            env_map.get("PYTHONNOUSERSITE").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            env_map.get("PYTHONDONTWRITEBYTECODE").map(String::as_str),
            Some("1")
        );
        assert_eq!(env_map.get("TMPDIR").map(String::as_str), Some("/tmp"));

        let home_val = env_map.get("HOME").expect("HOME present");
        let cache_val = env_map.get("XDG_CACHE_HOME").expect("XDG_CACHE_HOME present");
        assert_ne!(home_val, "/tmp/vh-earshot-home");
        assert_ne!(cache_val, "/tmp/vh-earshot-cache");
        assert!(Path::new(home_val).ends_with("home"));
        assert!(Path::new(cache_val).ends_with("cache"));
        assert_eq!(Path::new(home_val).parent(), Path::new(cache_val).parent());

        let cmd_second = adapter.build_sanitized_earshot_command(&args);
        let second_home = cmd_second
            .get_envs()
            .find_map(|(k, v)| {
                if k == std::ffi::OsStr::new("HOME") {
                    v.map(|val| val.to_string_lossy().into_owned())
                } else {
                    None
                }
            })
            .expect("second HOME present");
        assert_ne!(home_val, &second_home);

        let path_val = env_map.get("PATH").expect("PATH present");
        let tmp_prefix = tmp.path().to_string_lossy();
        assert!(path_val.starts_with(tmp_prefix.as_ref()));
        assert!(path_val.ends_with("/usr/local/bin:/usr/bin:/bin"));

        assert_eq!(env_map.get("XDG_RUNTIME_DIR"), None);
        assert_eq!(env_map.get("WAYLAND_DISPLAY"), None);
        assert_eq!(env_map.get("DISPLAY"), None);
        assert_eq!(env_map.get("OPENAI_API_KEY"), None);
        assert_eq!(env_map.get("ANTHROPIC_API_KEY"), None);
        assert_eq!(env_map.get("GEMINI_API_KEY"), None);
    }

    #[test]
    fn private_isolated_root_uses_0700_and_cleans_up_on_drop() {
        let isolated = create_private_isolated_root().expect("create private isolated root");
        let root_path = isolated.root.clone();
        let home_path = isolated.home().to_path_buf();
        let cache_path = isolated.cache().to_path_buf();

        assert!(root_path.is_dir());
        assert!(home_path.is_dir());
        assert!(cache_path.is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for dir in [&root_path, &home_path, &cache_path] {
                let mode = std::fs::symlink_metadata(dir)
                    .expect("metadata")
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(mode, 0o700);
            }
        }

        drop(isolated);
        assert!(!root_path.exists());
    }

    #[test]
    fn parses_describe_and_sfx_json_outputs_with_provenance() {
        let audio_path = Path::new("/tmp/test-clip.wav");
        let describe_stdout = "\
[earshot] loading listen weights...
{
  \"summary\": \"Crisp metallic UI transition whoosh\",
  \"tags\": [{\"tag\": \"whoosh\", \"score\": 0.94}, \"metallic\"],
  \"audioset\": [{\"label\": \"Whoosh, swoosh, swish\", \"score\": 0.88}],
  \"duration\": 1.45,
  \"loudness_lufs\": -14.2
}
";
        let desc = parse_describe_output(audio_path, describe_stdout).expect("parse describe");
        assert_eq!(desc.audio_path, audio_path);
        assert_eq!(desc.summary, "Crisp metallic UI transition whoosh");
        assert_eq!(desc.tags, vec!["whoosh".to_owned(), "metallic".to_owned()]);
        assert_eq!(
            desc.audioset_labels,
            vec!["Whoosh, swoosh, swish".to_owned()]
        );
        assert!((desc.duration_sec.expect("duration") - 1.45).abs() < 1e-6);
        assert!((desc.lufs.expect("lufs") - (-14.2)).abs() < 1e-6);

        let tmp = tempfile::tempdir().expect("tempdir");
        let out_confined =
            ConfinedPath::new(tmp.path(), Path::new("whoosh.wav")).expect("confined");
        let out_wav = out_confined.as_path().to_path_buf();
        let recipe_file = out_confined.root().join("whoosh.recipe.json");
        std::fs::write(&out_wav, b"RIFFfakewavbytes").expect("write wav");
        std::fs::write(&recipe_file, b"{\"seed\":42}").expect("write recipe");

        let make_stdout = format!(
            "generating 2 variations...\n{{\"output\":\"{}\",\"variants\":[\"{}\",\"{}\"]}}\n",
            out_wav.display(),
            out_confined.root().join("whoosh_1.wav").display(),
            out_confined.root().join("whoosh_2.wav").display(),
        );
        let mut artifact =
            parse_sfx_output("ui whoosh", &out_wav, "make", &make_stdout).expect("parse sfx");
        assert_eq!(artifact.sha256, None);
        verify_and_hash_sfx_output(&out_confined, &mut artifact, "earshot make")
            .expect("verify sfx");
        assert_eq!(artifact.prompt, "ui whoosh");
        assert_eq!(artifact.output_path, out_wav);
        assert_eq!(artifact.variant_paths.len(), 2);
        assert_eq!(artifact.recipe_path, Some(recipe_file));
        assert_eq!(
            artifact.sha256,
            Some(ArtifactHash::of_slice(b"RIFFfakewavbytes"))
        );
        assert_eq!(artifact.license, EARSHOT_LICENSE_TAG);
        assert!(artifact.commercial_safe);
        assert!(!artifact.attribution_required);
        assert_eq!(artifact.command_kind, "make");

        let empty_build =
            parse_sfx_output("soft click", Path::new("/tmp/missing-click.wav"), "build", "")
                .expect("parse empty stdout");
        assert_eq!(empty_build.variant_paths.len(), 0);
        assert_eq!(empty_build.sha256, None);
        assert_eq!(empty_build.license, EARSHOT_LICENSE_TAG);
        assert!(empty_build.commercial_safe);
        assert!(!empty_build.attribution_required);
        assert_eq!(empty_build.command_kind, "build");
    }

    #[test]
    fn doctor_reports_missing_binary_gracefully() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing = tmp.path().join("does-not-exist-earshot");
        let adapter = EarshotAdapter::with_bin_path(missing.clone());
        let report = adapter.doctor();

        assert_eq!(report.bin_path, missing);
        assert!(!report.installed);
        assert!(!report.listen_ready);
        assert_eq!(report.version, None);
        assert_eq!(report.threads, EARSHOT_DEFAULT_THREADS);
        assert_ne!(report.notes.len(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn non_executable_or_broken_binary_reports_not_installed() {
        use std::os::unix::fs::PermissionsExt as _;

        let tmp = tempfile::tempdir().expect("tempdir");
        let non_exec = tmp.path().join("earshot-non-exec");
        std::fs::write(&non_exec, b"#!/bin/sh\necho earshot 1.0\n").expect("write non-exec");
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644))
            .expect("chmod 644");

        let adapter = EarshotAdapter::with_bin_path(non_exec);
        assert!(matches!(
            adapter.validate_binary(),
            Err(MediaError::ToolFailed { .. })
        ));
        let report = adapter.doctor();
        assert!(!report.installed);
        assert!(!report.listen_ready);
        assert_eq!(report.version, None);
        assert_ne!(report.notes.len(), 0);

        let broken_exec = tmp.path().join("earshot-broken");
        std::fs::write(&broken_exec, b"#!/bin/sh\nexit 1\n").expect("write broken");
        std::fs::set_permissions(&broken_exec, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
        let broken_adapter = EarshotAdapter::with_bin_path(broken_exec);
        assert!(broken_adapter.validate_binary().is_ok());
        let broken_report = broken_adapter.doctor();
        assert!(!broken_report.installed);
        assert!(!broken_report.listen_ready);
        assert_eq!(broken_report.version, None);
    }

    #[test]
    fn verify_sfx_output_strips_escaping_and_symlink_stdout_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let out_confined =
            ConfinedPath::new(tmp.path(), Path::new("whoosh.wav")).expect("confined");
        std::fs::write(out_confined.as_path(), b"RIFFconfined").expect("write out");

        let valid_variant = out_confined.root().join("whoosh_1.wav");
        std::fs::write(&valid_variant, b"RIFFvariant1").expect("write variant");

        let mut variant_entries = vec![
            "../../../etc/shadow".to_owned(),
            "/etc/hosts".to_owned(),
            valid_variant.to_string_lossy().into_owned(),
        ];

        #[cfg(unix)]
        {
            let link_variant = out_confined.root().join("whoosh_link.wav");
            std::os::unix::fs::symlink(&valid_variant, &link_variant).expect("symlink variant");
            variant_entries.push(link_variant.to_string_lossy().into_owned());
        }

        let untrusted_stdout = serde_json::json!({
            "recipe": "/etc/passwd",
            "variants": variant_entries,
        })
        .to_string();

        let mut artifact =
            parse_sfx_output("clean whoosh", out_confined.as_path(), "make", &untrusted_stdout)
                .expect("parse untrusted");
        verify_and_hash_sfx_output(&out_confined, &mut artifact, "earshot make")
            .expect("verify confined");

        assert_eq!(artifact.recipe_path, None);
        assert_eq!(artifact.variant_paths, vec![valid_variant]);
        assert_eq!(
            artifact.sha256,
            Some(ArtifactHash::of_slice(b"RIFFconfined"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn build_sfx_and_make_sfx_refuse_preexisting_sidecar_and_variant_symlinks_before_spawning() {
        use std::os::unix::fs::PermissionsExt as _;

        let tmp = tempfile::tempdir().expect("tempdir");
        let marker = tmp.path().join("spawned.flag");
        let fake_bin = tmp.path().join("fake-earshot");
        let script = format!("#!/bin/sh\necho spawned > \"{}\"\nexit 0\n", marker.display());
        std::fs::write(&fake_bin, script).expect("write fake bin");
        std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");

        let adapter = EarshotAdapter::with_bin_path(fake_bin);
        let out_confined = ConfinedPath::new(tmp.path(), Path::new("boom.wav")).expect("confined");

        let target = out_confined.root().join("real-target.json");
        std::fs::write(&target, b"{}").expect("write target");
        let recipe_symlink = out_confined.root().join("boom.recipe.json");
        std::os::unix::fs::symlink(&target, &recipe_symlink).expect("symlink recipe");

        assert!(matches!(
            adapter.build_sfx("deep cinematic boom", &out_confined),
            Err(MediaError::SymlinkRefused(_))
        ));
        assert!(!marker.exists());

        std::fs::remove_file(&recipe_symlink).expect("remove recipe symlink");

        let variant_symlink = out_confined.root().join("boom_1.wav");
        std::os::unix::fs::symlink(&target, &variant_symlink).expect("symlink variant");
        assert!(matches!(
            adapter.make_sfx("deep cinematic boom", &out_confined, 3),
            Err(MediaError::SymlinkRefused(_))
        ));
        assert!(!marker.exists());
    }

    #[test]
    fn drain_pipe_bounded_caps_retained_bytes_and_drains_to_eof() {
        let mut cursor = std::io::Cursor::new(vec![b'a'; 128]);
        let retained = drain_pipe_bounded(&mut cursor, 32);
        assert_eq!(retained.len(), 32);
        assert_eq!(cursor.position(), 128);
    }
}
