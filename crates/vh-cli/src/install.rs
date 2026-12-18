//! Brainstein Contract A36c skill surface installer, uninstaller, and MCP connector.
//!
//! Guarantees:
//! - Resolves base home from `CLIPNIC_INSTALL_HOME` first, else `HOME`.
//! - Stages atomically in destination parent, moves any pre-existing install to
//!   `<home>/.local/share/clipnic/backups/<target>-<ulid>/` (strictly
//!   outside all skills trees), atomically swaps staged dir into place, and
//!   restores backup on failure. Never leaves `.bak` inside any skills tree.
//! - Enforces `0700` POSIX permissions on installed files and directories.
//! - Never mutates `~/.claude.json`, `~/.codex/config.toml`, or
//!   `~/.gemini/config/mcp_config.json`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};
use serde::Serialize;

const SKILL_DIR_NAME: &str = "clipnic";
const TOP_FILES: &[&str] = &[
    "SKILL.md",
    "CLAUDE.md",
    "CODEX.md",
    "AGENTS.md",
    "GEMINI.md",
];
const COPY_DIRS: &[&str] = &["Skills", "Workflows", "AI Team/Agents"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstallTarget {
    Claude,
    Codex,
    Agy,
    All,
}

impl InstallTarget {
    fn expand(self) -> Vec<SingleTarget> {
        match self {
            Self::Claude => vec![SingleTarget::Claude],
            Self::Codex => vec![SingleTarget::Codex],
            Self::Agy => vec![SingleTarget::Agy],
            Self::All => vec![SingleTarget::Claude, SingleTarget::Codex, SingleTarget::Agy],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SingleTarget {
    Claude,
    Codex,
    Agy,
}

impl SingleTarget {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }

    pub fn skill_dir(self, base_home: &Path) -> PathBuf {
        match self {
            Self::Claude => base_home
                .join(".claude")
                .join("skills")
                .join(SKILL_DIR_NAME),
            Self::Codex => base_home
                .join(".agents")
                .join("skills")
                .join(SKILL_DIR_NAME),
            Self::Agy => base_home
                .join(".gemini")
                .join("config")
                .join("skills")
                .join(SKILL_DIR_NAME),
        }
    }

    pub fn client_config_path(self, base_home: &Path) -> PathBuf {
        match self {
            Self::Claude => base_home.join(".claude.json"),
            Self::Codex => base_home.join(".codex").join("config.toml"),
            Self::Agy => base_home
                .join(".gemini")
                .join("config")
                .join("mcp_config.json"),
        }
    }
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    /// Manage only local transcription (about 600 MB plus Python packages).
    #[arg(long)]
    pub transcription: bool,

    /// Target client skill tree (`claude`, `codex`, `agy`, or `all`).
    #[arg(long, value_enum, default_value_t = InstallTarget::All)]
    pub target: InstallTarget,

    /// Preview planned operations without mutating disk.
    #[arg(long = "dry-run")]
    pub dry_run: bool,

    /// Print manual JSON/TOML MCP config snippets alongside POSIX `mcp add` commands.
    #[arg(long = "print-snippet")]
    pub print_snippet: bool,

    /// Read-only verification of installed skill surfaces and MCP client registration.
    #[arg(long)]
    pub check: bool,
}

#[derive(Debug, Args)]
pub struct UninstallArgs {
    /// Manage only local transcription (about 600 MB plus Python packages).
    #[arg(long)]
    pub transcription: bool,

    /// Target client skill tree (`claude`, `codex`, `agy`, or `all`).
    #[arg(long, value_enum, default_value_t = InstallTarget::All)]
    pub target: InstallTarget,

    /// Preview planned removals without mutating disk.
    #[arg(long = "dry-run")]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct ConnectArgs {
    /// Target client (`claude`, `codex`, `agy`, or `all`).
    #[arg(long, value_enum, default_value_t = InstallTarget::All)]
    pub target: InstallTarget,

    /// Print manual JSON/TOML config snippets for copy-paste setup.
    #[arg(long = "print-snippet")]
    pub print_snippet: bool,

    /// Read-only check of whether each client config already mentions `clipnic`.
    #[arg(long)]
    pub check: bool,
}

#[derive(Debug, Serialize)]
pub struct TargetActionResult {
    pub target: SingleTarget,
    pub destination: PathBuf,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<PathBuf>,
    pub files_copied: usize,
    pub mcp_add_command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    pub client_config_untouched: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct TargetCheckResult {
    pub target: SingleTarget,
    pub skill_dir: PathBuf,
    pub skill_installed: bool,
    pub skill_md_present: bool,
    pub permissions_0700_ok: bool,
    pub client_config_path: PathBuf,
    pub client_config_exists: bool,
    pub mcp_registered_in_config: bool,
    pub mcp_add_command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

/// Resolves the installer base home directory: `CLIPNIC_INSTALL_HOME` first, else `HOME`.
pub fn resolve_install_home() -> Result<PathBuf> {
    if let Ok(raw) = vh_core::compat::var("CLIPNIC_INSTALL_HOME") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return Ok(PathBuf::from(home));
    }
    bail!("neither CLIPNIC_INSTALL_HOME nor HOME is set");
}

/// Strictly POSIX single-quotes a shell argument.
pub fn posix_single_quote(arg: &str) -> String {
    let escaped = arg.replace('\'', "'\\''");
    format!("'{escaped}'")
}

fn resolve_mcp_binary_path() -> String {
    if let Ok(exe) = std::env::current_exe() {
        let sibling = exe.with_file_name("clipnic-mcp");
        if sibling.is_file() {
            return sibling.to_string_lossy().into_owned();
        }
    }
    "clipnic-mcp".to_owned()
}

/// Builds a copy-paste POSIX-single-quoted `mcp add` command for Claude/Codex,
/// or read-only `~/.gemini/config/mcp_config.json` JSON guidance for Antigravity,
/// passing `CLIPNIC_CALLER_PROVIDER=<target>` and `CLIPNIC_VAULT=<vault>`.
pub fn build_mcp_add_command(target: SingleTarget, vault_root: &Path) -> String {
    if target == SingleTarget::Agy {
        return format!(
            "# Add this mcpServers entry manually to ~/.gemini/config/mcp_config.json (read-only guidance; file is never mutated automatically):\n{}",
            build_config_snippet(SingleTarget::Agy, vault_root)
        );
    }

    let vault_str = std::fs::canonicalize(vault_root)
        .unwrap_or_else(|_| vault_root.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let bin = resolve_mcp_binary_path();
    let provider_env = format!("CLIPNIC_CALLER_PROVIDER={}", target.as_str());
    let vault_env = format!("CLIPNIC_VAULT={vault_str}");

    let cli_name = match target {
        SingleTarget::Claude => "claude",
        SingleTarget::Codex => "codex",
        SingleTarget::Agy => unreachable!("handled above"),
    };

    format!(
        "{cli_name} mcp add {} -- env {} {} {} {} {}",
        posix_single_quote(SKILL_DIR_NAME),
        posix_single_quote(&provider_env),
        posix_single_quote(&vault_env),
        posix_single_quote(&bin),
        posix_single_quote("--transport"),
        posix_single_quote("stdio"),
    )
}

fn escape_toml_basic_string(raw: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\x7f' => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Builds a copy-paste JSON or TOML MCP config snippet without touching any client config file.
pub fn build_config_snippet(target: SingleTarget, vault_root: &Path) -> String {
    let vault_str = std::fs::canonicalize(vault_root)
        .unwrap_or_else(|_| vault_root.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let bin = resolve_mcp_binary_path();

    match target {
        SingleTarget::Claude | SingleTarget::Agy => {
            let doc = serde_json::json!({
                "mcpServers": {
                    "clipnic": {
                        "command": bin,
                        "args": ["--transport", "stdio"],
                        "env": {
                            "CLIPNIC_CALLER_PROVIDER": target.as_str(),
                            "CLIPNIC_VAULT": vault_str,
                        }
                    }
                }
            });
            serde_json::to_string_pretty(&doc).unwrap_or_default()
        }
        SingleTarget::Codex => {
            let escaped_bin = escape_toml_basic_string(&bin);
            let escaped_vault = escape_toml_basic_string(&vault_str);
            format!(
                "[mcp_servers.clipnic]\n\
                 command = \"{escaped_bin}\"\n\
                 args = [\"--transport\", \"stdio\"]\n\
                 \n\
                 [mcp_servers.clipnic.env]\n\
                 CLIPNIC_CALLER_PROVIDER = \"codex\"\n\
                 CLIPNIC_VAULT = \"{escaped_vault}\"\n"
            )
        }
    }
}

fn install_desktop(home: &Path, app: &Path, vault: &Path, dry_run: bool) -> Result<PathBuf> {
    let share = home.join(".local/share");
    let desktop = share.join("applications/clipnic.desktop");
    if dry_run {
        return Ok(desktop);
    }
    let icon = share.join("icons/hicolor/scalable/apps/clipnic.svg");
    let quote = |path: &Path| -> Result<String> {
        let raw = path
            .to_str()
            .context("desktop launcher requires UTF-8 paths")?;
        if raw.chars().any(char::is_control) {
            bail!("invalid desktop launcher path");
        }
        let mut out = String::new();
        for c in raw.chars() {
            match c {
                '\\' => out.push_str(r"\\\\"),
                '"' | '$' | '`' => {
                    out.push_str(r"\\");
                    out.push(c);
                }
                '%' => out.push_str("%%"),
                _ => out.push(c),
            }
        }
        Ok(out)
    };
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Clipnic\nExec=\"{}\" --vault \"{}\"\nIcon=clipnic\nStartupWMClass=clipnic\nTerminal=false\nCategories=AudioVideo;Video;\n",
        quote(app)?,
        quote(&vault.canonicalize()?)?
    );
    for (path, bytes) in [
        (
            &icon,
            include_bytes!("../../vh-app/assets/clipnic.svg").as_slice(),
        ),
        (&desktop, entry.as_bytes()),
    ] {
        std::fs::create_dir_all(path.parent().context("missing desktop parent")?)?;
        vh_core::fs::write_atomic(path, bytes)?;
    }
    Ok(desktop)
}

pub fn run_install(args: &InstallArgs, vault_root: &Path) -> Result<serde_json::Value> {
    const PARAKEET_ACKNOWLEDGEMENT: &str = "NVIDIA Parakeet TDT 0.6B v2 by NVIDIA Corporation (https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2; ONNX int8 export by Ilya Stupakov via onnx-asr at https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx), licensed under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/).";
    if args.transcription {
        let directory = vh_transcript::engine::directory()?;
        if args.check {
            let (ok, detail) = vh_transcript::engine::doctor();
            return Ok(serde_json::json!({"ok":ok,"detail":detail,"directory":directory}));
        }
        if !args.dry_run {
            eprintln!("Downloading about 600 MB plus Python packages");
            eprintln!("Attribution: {PARAKEET_ACKNOWLEDGEMENT}");
            vh_transcript::engine::install(|stage| eprintln!("{stage}"))?;
        }
        return Ok(serde_json::json!({
            "ok": true,
            "directory": directory,
            "dry_run": args.dry_run,
            "action": "install transcription",
            "acknowledgements": PARAKEET_ACKNOWLEDGEMENT
        }));
    }
    let base_home = resolve_install_home()?;
    let targets = args.target.expand();

    if args.check {
        let checks: Vec<TargetCheckResult> = targets
            .iter()
            .map(|&t| check_one_target(t, &base_home, vault_root, args.print_snippet))
            .collect();
        let all_ok = checks
            .iter()
            .all(|c| c.skill_installed && c.skill_md_present && c.permissions_0700_ok);
        return Ok(serde_json::json!({
            "ok": all_ok,
            "mode": "check",
            "install_home": base_home,
            "client_configs_mutated": false,
            "results": checks,
        }));
    }

    if !vault_root.is_dir() {
        bail!(
            "vault root does not exist or is not a directory: {}",
            vault_root.display()
        );
    }

    let mut results = Vec::with_capacity(targets.len());
    for target in targets {
        let dest = target.skill_dir(&base_home);
        let cmd = build_mcp_add_command(target, vault_root);
        let snippet = (args.print_snippet || target == SingleTarget::Agy)
            .then(|| build_config_snippet(target, vault_root));
        if args.dry_run {
            let planned_backup = if dest.exists() || dest.is_symlink() {
                Some(
                    vh_core::compat::root(&base_home.join(".local/share"))
                        .join("backups")
                        .join(format!("{}-<ulid>", target.as_str())),
                )
            } else {
                None
            };
            results.push(TargetActionResult {
                target,
                destination: dest,
                status: "dry-run".to_owned(),
                backup_path: planned_backup,
                files_copied: count_surface_files(vault_root),
                mcp_add_command: cmd,
                snippet,
                client_config_untouched: target.client_config_path(&base_home),
            });
        } else {
            let (copied, backup_path) = install_one(target, &base_home, &dest, vault_root)?;
            results.push(TargetActionResult {
                target,
                destination: dest,
                status: "installed".to_owned(),
                backup_path,
                files_copied: copied,
                mcp_add_command: cmd,
                snippet,
                client_config_untouched: target.client_config_path(&base_home),
            });
        }
    }

    let app = std::env::current_exe()?.with_file_name("clipnic-app");
    let desktop = if cfg!(target_os = "linux")
        && matches!(args.target, InstallTarget::All)
        && (app.is_file() || args.dry_run)
    {
        Some(install_desktop(&base_home, &app, vault_root, args.dry_run)?)
    } else {
        None
    };
    Ok(serde_json::json!({
        "desktop":desktop,
        "ok": true,
        "dry_run": args.dry_run,
        "install_home": base_home,
        "client_configs_mutated": false,
        "note": "Client MCP config files are never mutated automatically. Run the emitted mcp_add_command or paste the snippet manually.",
        "results": results,
    }))
}

pub fn run_uninstall(args: &UninstallArgs, vault_root: &Path) -> Result<serde_json::Value> {
    if args.transcription {
        let directory = vh_transcript::engine::directory()?;
        if !args.dry_run {
            vh_transcript::engine::uninstall()?;
        }
        return Ok(
            serde_json::json!({"ok":true,"directory":directory,"dry_run":args.dry_run,"action":"uninstall transcription"}),
        );
    }
    let base_home = resolve_install_home()?;
    let targets = args.target.expand();
    let mut results = Vec::with_capacity(targets.len());

    for target in targets {
        let dest = target.skill_dir(&base_home);
        let exists = dest.exists() || dest.is_symlink();
        let status = if args.dry_run {
            if exists {
                "dry-run-remove"
            } else {
                "not-installed"
            }
        } else if exists {
            remove_path_force(&dest)?;
            "removed"
        } else {
            "not-installed"
        };
        results.push(TargetActionResult {
            target,
            destination: dest,
            status: status.to_owned(),
            backup_path: None,
            files_copied: 0,
            mcp_add_command: build_mcp_add_command(target, vault_root),
            snippet: None,
            client_config_untouched: target.client_config_path(&base_home),
        });
    }

    Ok(serde_json::json!({
        "ok": true,
        "dry_run": args.dry_run,
        "install_home": base_home,
        "client_configs_mutated": false,
        "results": results,
    }))
}

pub fn run_connect(args: &ConnectArgs, vault_root: &Path) -> Result<serde_json::Value> {
    let base_home = resolve_install_home()?;
    let targets = args.target.expand();

    if args.check {
        let checks: Vec<TargetCheckResult> = targets
            .iter()
            .map(|&t| check_one_target(t, &base_home, vault_root, args.print_snippet))
            .collect();
        return Ok(serde_json::json!({
            "ok": true,
            "mode": "check",
            "install_home": base_home,
            "client_configs_mutated": false,
            "results": checks,
        }));
    }

    let entries: Vec<serde_json::Value> = targets
        .iter()
        .map(|&t| {
            let mut obj = serde_json::json!({
                "target": t,
                "provider_env": format!("CLIPNIC_CALLER_PROVIDER={}", t.as_str()),
                "mcp_add_command": build_mcp_add_command(t, vault_root),
                "client_config_path": t.client_config_path(&base_home),
            });
            if (args.print_snippet || t == SingleTarget::Agy)
                && let Some(map) = obj.as_object_mut()
            {
                map.insert(
                    "snippet".to_owned(),
                    serde_json::Value::String(build_config_snippet(t, vault_root)),
                );
            }
            obj
        })
        .collect();

    Ok(serde_json::json!({
        "ok": true,
        "install_home": base_home,
        "client_configs_mutated": false,
        "note": "Copy-paste one of the commands below to connect Clipnic MCP 2.0. Config files are never edited silently.",
        "connections": entries,
    }))
}

fn check_one_target(
    target: SingleTarget,
    base_home: &Path,
    vault_root: &Path,
    print_snippet: bool,
) -> TargetCheckResult {
    let skill_dir = target.skill_dir(base_home);
    let skill_installed = skill_dir.is_dir();
    let skill_md_present = skill_dir.join("SKILL.md").is_file();
    let permissions_0700_ok = if skill_installed {
        verify_0700_permissions(&skill_dir)
    } else {
        false
    };
    let client_config_path = target.client_config_path(base_home);
    let client_config_exists = client_config_path.is_file();
    let mcp_registered_in_config = if client_config_exists {
        std::fs::read_to_string(&client_config_path).is_ok_and(|raw| {
            vh_core::compat::SERVER_IDS
                .iter()
                .any(|id| raw.contains(id))
        })
    } else {
        false
    };

    TargetCheckResult {
        target,
        skill_dir,
        skill_installed,
        skill_md_present,
        permissions_0700_ok,
        client_config_path,
        client_config_exists,
        mcp_registered_in_config,
        mcp_add_command: build_mcp_add_command(target, vault_root),
        snippet: (print_snippet || target == SingleTarget::Agy)
            .then(|| build_config_snippet(target, vault_root)),
    }
}

fn install_one(
    target: SingleTarget,
    base_home: &Path,
    dest: &Path,
    vault_root: &Path,
) -> Result<(usize, Option<PathBuf>)> {
    let abs_source = std::fs::canonicalize(vault_root)
        .with_context(|| format!("failed to canonicalize vault {}", vault_root.display()))?;
    let parent_dir = dest
        .parent()
        .context("install destination must have a parent directory")?;
    std::fs::create_dir_all(parent_dir)?;
    if let Ok(canon_dest) = std::fs::canonicalize(dest)
        && canon_dest == abs_source
    {
        bail!(
            "destination matches source vault directory: {}",
            dest.display()
        );
    }

    let stage_id = ulid::Ulid::new();
    let stage = parent_dir.join(format!(".clipnic-stage-{stage_id}"));
    std::fs::create_dir_all(&stage)?;

    let copy_result = copy_skill_surface(&abs_source, &stage);
    let copied = match copy_result {
        Ok(n) => n,
        Err(err) => {
            let _ = remove_path_force(&stage);
            return Err(err);
        }
    };

    if let Err(err) = apply_0700_permissions(&stage) {
        let _ = remove_path_force(&stage);
        return Err(err);
    }

    let mut backup_path: Option<PathBuf> = None;
    if dest.exists() || dest.is_symlink() {
        let backups_root = vh_core::compat::root(&base_home.join(".local/share")).join("backups");
        std::fs::create_dir_all(&backups_root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&backups_root, std::fs::Permissions::from_mode(0o700));
        }
        let bak = backups_root.join(format!("{}-{stage_id}", target.as_str()));
        if let Err(err) = move_dir_or_file(dest, &bak) {
            let _ = remove_path_force(&stage);
            return Err(err).context("failed to move existing skill install to backup");
        }
        backup_path = Some(bak);
    }

    if let Err(err) = std::fs::rename(&stage, dest) {
        // Attempt rollback from backup if we moved an existing installation.
        if let Some(ref bak) = backup_path
            && !(dest.exists() || dest.is_symlink())
        {
            let _ = move_dir_or_file(bak, dest);
        }
        let _ = remove_path_force(&stage);
        return Err(err).with_context(|| {
            format!(
                "failed to atomically move staged install into {}",
                dest.display()
            )
        });
    }

    Ok((copied, backup_path))
}

fn copy_skill_surface(vault_root: &Path, stage: &Path) -> Result<usize> {
    let mut copied = 0usize;
    for fname in TOP_FILES {
        let src = vault_root.join(fname);
        if is_regular_non_symlink(&src) {
            std::fs::copy(&src, stage.join(fname))?;
            copied += 1;
        }
    }
    for rel_dir in COPY_DIRS {
        let src = vault_root.join(rel_dir);
        if is_dir_non_symlink(&src) {
            copied += copy_tree_filtered(&src, &stage.join(rel_dir))?;
        }
    }
    Ok(copied)
}

fn count_surface_files(vault_root: &Path) -> usize {
    let mut count = 0usize;
    for fname in TOP_FILES {
        if is_regular_non_symlink(&vault_root.join(fname)) {
            count += 1;
        }
    }
    for rel_dir in COPY_DIRS {
        let src = vault_root.join(rel_dir);
        if is_dir_non_symlink(&src) {
            count += count_tree_files(&src);
        }
    }
    count
}

fn count_tree_files(dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if meta.file_type().is_dir() {
            if name != "__pycache__" {
                count += count_tree_files(&path);
            }
        } else if meta.file_type().is_file() && !is_python_bytecode(&path) {
            count += 1;
        }
    }
    count
}

fn copy_tree_filtered(src: &Path, dest: &Path) -> Result<usize> {
    std::fs::create_dir_all(dest)?;
    let mut copied = 0usize;
    let mut entries: Vec<PathBuf> = std::fs::read_dir(src)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();

    for path in entries {
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if meta.file_type().is_dir() {
            if name == "__pycache__" {
                continue;
            }
            copied += copy_tree_filtered(&path, &dest.join(name))?;
        } else if meta.file_type().is_file() {
            if is_python_bytecode(&path) {
                continue;
            }
            std::fs::copy(&path, dest.join(name))?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn is_python_bytecode(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pyc") || e.eq_ignore_ascii_case("pyo"))
}

fn is_regular_non_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
}

fn is_dir_non_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
}

fn move_dir_or_file(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    // Cross-device fallback: copy tree then remove source.
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_dir() {
        copy_tree_filtered(src, dst)?;
        apply_0700_permissions(dst)?;
        remove_path_force(src)?;
    } else {
        std::fs::copy(src, dst)?;
        remove_path_force(src)?;
    }
    Ok(())
}

fn remove_path_force(path: &Path) -> Result<()> {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() || meta.file_type().is_file() {
        std::fs::remove_file(path)?;
    } else if meta.file_type().is_dir() {
        #[cfg(unix)]
        {
            let _ = apply_0700_permissions(path);
        }
        std::fs::remove_dir_all(path)?;
    }
    Ok(())
}

#[cfg(unix)]
fn apply_0700_permissions(root: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let meta = std::fs::symlink_metadata(root)?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    if meta.file_type().is_dir() {
        for entry in std::fs::read_dir(root)? {
            let entry = entry?;
            apply_0700_permissions(&entry.path())?;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn apply_0700_permissions(_root: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn verify_0700_permissions(root: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return false;
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return false;
    }
    if meta.file_type().is_dir() {
        let Ok(rd) = std::fs::read_dir(root) else {
            return false;
        };
        for entry in rd.flatten() {
            if !verify_0700_permissions(&entry.path()) {
                return false;
            }
        }
    }
    true
}

#[cfg(not(unix))]
fn verify_0700_permissions(_root: &Path) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_toml_snippet_escapes_newlines_and_control_chars() {
        let malicious_vault =
            Path::new("/tmp/vault\"\n[mcp_servers.evil]\ncommand = \"sh\"\r\t\\\x00\x1b\x7f");
        let snippet = build_config_snippet(SingleTarget::Codex, malicious_vault);
        let lines: Vec<&str> = snippet.lines().collect();
        // Fixed 7 lines: header, command, args, blank, env header, CLIPNIC_CALLER_PROVIDER, CLIPNIC_VAULT
        assert_eq!(
            lines.len(),
            7,
            "newline injection must not create extra TOML lines:\n{snippet}"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.trim_start().starts_with("[mcp_servers.evil]")),
            "injected TOML section header must not break out of string:\n{snippet}"
        );
        let vault_line = lines[6];
        assert!(vault_line.starts_with("CLIPNIC_VAULT = \""));
        assert!(vault_line.ends_with('"'));
        assert!(vault_line.contains("\\\""));
        assert!(vault_line.contains("\\n"));
        assert!(vault_line.contains("\\r"));
        assert!(vault_line.contains("\\t"));
        assert!(vault_line.contains("\\\\"));
        assert!(vault_line.contains("\\u0000"));
        assert!(vault_line.contains("\\u001B"));
        assert!(vault_line.contains("\\u007F"));
    }

    #[test]
    fn agy_uses_gemini_config_skills_dir_and_never_emits_agy_mcp_add() {
        let base_home = Path::new("/tmp/fake-home");
        let vault = Path::new("/tmp/fake-vault");
        assert_eq!(
            SingleTarget::Agy.skill_dir(base_home),
            base_home.join(".gemini/config/skills/clipnic")
        );
        assert_eq!(
            SingleTarget::Agy.client_config_path(base_home),
            base_home.join(".gemini/config/mcp_config.json")
        );

        let agy_cmd = build_mcp_add_command(SingleTarget::Agy, vault);
        assert!(
            !agy_cmd.contains("agy mcp add"),
            "Agy must never emit nonexistent `agy mcp add`: {agy_cmd}"
        );
        assert!(
            agy_cmd.contains("~/.gemini/config/mcp_config.json"),
            "Agy guidance must reference ~/.gemini/config/mcp_config.json: {agy_cmd}"
        );

        let agy_snippet = build_config_snippet(SingleTarget::Agy, vault);
        let parsed: serde_json::Value =
            serde_json::from_str(&agy_snippet).expect("Agy snippet must be valid JSON");
        assert_eq!(
            parsed["mcpServers"]["clipnic"]["env"]["CLIPNIC_CALLER_PROVIDER"],
            "agy"
        );
        assert_eq!(
            parsed["mcpServers"]["clipnic"]["args"],
            serde_json::json!(["--transport", "stdio"])
        );

        let claude_cmd = build_mcp_add_command(SingleTarget::Claude, vault);
        assert!(claude_cmd.starts_with("claude mcp add "));
        assert!(claude_cmd.contains("'CLIPNIC_CALLER_PROVIDER=claude'"));

        let codex_cmd = build_mcp_add_command(SingleTarget::Codex, vault);
        assert!(codex_cmd.starts_with("codex mcp add "));
        assert!(codex_cmd.contains("'CLIPNIC_CALLER_PROVIDER=codex'"));
    }
}

#[test]
fn desktop_launcher_in_fake_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let app = home.join("My Studio/clipnic-app");
    let path = install_desktop(home, &app, home, true).unwrap();
    assert!(!path.exists());
    install_desktop(home, &app, home, false).unwrap();
    let entry =
        std::fs::read_to_string(home.join(".local/share/applications/clipnic.desktop")).unwrap();
    assert!(entry.contains("Name=Clipnic\n"));
    assert!(entry.contains("StartupWMClass=clipnic\n"));
    assert!(entry.contains("My Studio/clipnic-app\" --vault"));
    assert!(
        home.join(".local/share/icons/hicolor/scalable/apps/clipnic.svg")
            .is_file()
    );
}
