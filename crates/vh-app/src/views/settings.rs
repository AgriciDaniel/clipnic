//! Studio Settings view: Dark Graphite / Light AA theme toggle, Reduce Motion,
//! Render Guard speed presets, `Connect Your Agent (MCP 2.0)` STDIO Read-Only
//! panel, and live `FFmpeg` / `FFrames` / Remotion / Brainstein Vault doctor diagnostics.

use crate::assets::icon_svg;
use crate::defaults::{StudioDefaults, default_model_for, mode_words};
use crate::doctor::PillarCheck;
use crate::views::metrics::{CONTROL_H, ICON};
use vh_core::paid_video::{VEO_SHUT_DOWN, why_off};
use vh_core::{EngineKind, ExecutionMode, ReasoningEffort};
use crate::state::{RenderSpeedPreset, StudioApp};
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::{
    borderless_pill, card_surface, monochrome_toggle, normalize_us_english, on_activate,
    primary_button, quiet_dot_badge, scrollable_pane, subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

const JEV_DESCRIPTION: &str = "Not active yet. Ask Jev for a quick second opinion on each shot. It is recorded next to the checker's verdict and never decides.";

/// Maximum bytes read from any external AI agent config file (4 MiB).
const MAX_HARNESS_CONFIG_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HarnessKind {
    Claude,
    Codex,
    Agy,
}

impl HarnessKind {
    const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Agy];

    const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "OpenAI Codex",
            Self::Agy => "Antigravity (agy)",
        }
    }

    const fn short_tab_label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Agy => "Antigravity",
        }
    }

    const fn config_hint(self) -> &'static str {
        match self {
            Self::Claude => "~/.claude.json",
            Self::Codex => "~/.codex/config.toml",
            Self::Agy => "~/.gemini/config/mcp_config.json",
        }
    }

    const fn skill_dir_hint(self) -> &'static str {
        match self {
            Self::Claude => "~/.claude/skills/clipnic/",
            Self::Codex => "~/.agents/skills/clipnic/",
            Self::Agy => "~/.gemini/config/skills/clipnic/",
        }
    }

    const fn icon_path(self) -> &'static str {
        match self {
            Self::Claude => "icons/brand-claude.svg",
            Self::Codex => "icons/brand-codex.svg",
            Self::Agy => "icons/brand-antigravity.svg",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HarnessStatus {
    kind: HarnessKind,
    config_present: bool,
    mcp_registered: bool,
    skill_installed: bool,
    symlink_blocked: bool,
    read_limit_exceeded: bool,
    detail: String,
}

/// Concise display preview for the Studio Skill Installer card (clipboard payloads still carry the resolved binary path).
const STUDIO_SKILL_INSTALL_PREVIEW: &str = "clipnic install --target all";

const CONNECT_TITLE: &str = "Connect desktop AI apps (MCP stdio)";

const CONFIG_HINT: &str = "Copyable client config (read-only). Clipnic never edits your config files automatically.";

const CHAT_TOOLS: &str = "Give built-in AI chats Studio tools (MCP)";

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConnectAgentSnippets {
    claude_cli: String,
    claude_json: String,
    codex_cli: String,
    codex_toml: String,
    agy_json: String,
    stdio_verify: String,
    install_skill_dry_run_cli: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ConnectAgentViewState {
    pub(crate) active_tab: usize,
    pub(crate) copied_tab: Option<usize>,
    pub(crate) probe_started: bool,
    pub(crate) probe_in_flight: bool,
    pub(crate) probe_generation: u64,
    pub(crate) home_unavailable: bool,
    pub(crate) vh_bin_path: PathBuf,
    pub(crate) harness_statuses: Option<Vec<HarnessStatus>>,
}

impl Default for ConnectAgentViewState {
    fn default() -> Self {
        Self {
            active_tab: 0,
            copied_tab: None,
            probe_started: false,
            probe_in_flight: false,
            probe_generation: 0,
            home_unavailable: false,
            vh_bin_path: PathBuf::from("clipnic"),
            harness_statuses: None,
        }
    }
}

impl ConnectAgentViewState {
    /// Marks this instance's read-only agent config cache stale so the next
    /// Settings render re-probes configs/skills after a background `clipnic install`.
    pub(crate) fn mark_probe_stale(&mut self) {
        self.probe_started = false;
        self.probe_in_flight = false;
        self.probe_generation = self.probe_generation.wrapping_add(1);
    }
}

/// Quotes a string as a single POSIX shell argument (`'...'`, escaping internal `'` as `'\''`)
/// so shell metacharacters like `$(...)`, backticks, and `$VAR` are never expanded.
pub(crate) fn posix_single_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn build_connect_agent_snippets(vh_bin: &Path, vault_root: &Path) -> ConnectAgentSnippets {
    let vh_str = vh_bin.to_string_lossy().into_owned();
    let vault_str = vault_root.to_string_lossy().into_owned();
    let q_vh = posix_single_quote(&vh_str);
    let q_vault = posix_single_quote(&vault_str);

    let claude_cli = format!(
        "claude mcp add clipnic -e CLIPNIC_CALLER_PROVIDER=claude -- {q_vh} mcp --transport stdio --vault {q_vault}"
    );
    let codex_cli = format!(
        "codex mcp add clipnic --env CLIPNIC_CALLER_PROVIDER=codex -- {q_vh} mcp --transport stdio --vault {q_vault}"
    );

    let claude_json_val = json!({
        "mcpServers": {
            "clipnic": {
                "command": vh_str,
                "args": ["mcp", "--transport", "stdio", "--vault", vault_str],
                "env": {
                    "CLIPNIC_CALLER_PROVIDER": "claude"
                }
            }
        }
    });
    let claude_json =
        serde_json::to_string_pretty(&claude_json_val).unwrap_or_else(|_| "{}".to_owned());

    let agy_json_val = json!({
        "mcpServers": {
            "clipnic": {
                "command": vh_str,
                "args": ["mcp", "--transport", "stdio", "--vault", vault_str],
                "env": {
                    "CLIPNIC_CALLER_PROVIDER": "agy"
                }
            }
        }
    });
    let agy_json =
        serde_json::to_string_pretty(&agy_json_val).unwrap_or_else(|_| "{}".to_owned());

    let quoted_vh_toml =
        serde_json::to_string(&vh_str).unwrap_or_else(|_| "\"clipnic\"".to_owned());
    let quoted_vault_toml =
        serde_json::to_string(&vault_str).unwrap_or_else(|_| "\"studio-vault\"".to_owned());
    let codex_toml = format!(
        "[mcp_servers.\"clipnic\"]\ncommand = {quoted_vh_toml}\nargs = [\"mcp\", \"--transport\", \"stdio\", \"--vault\", {quoted_vault_toml}]\n\n[mcp_servers.\"clipnic\".env]\nCLIPNIC_CALLER_PROVIDER = \"codex\""
    );

    let stdio_verify = format!(
        "printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"server/discover\"}}\\n' | {q_vh} mcp --transport stdio --vault {q_vault}"
    );

    let install_skill_dry_run_cli =
        format!("{q_vh} --vault {q_vault} install --target all --dry-run");

    ConnectAgentSnippets {
        claude_cli,
        claude_json,
        codex_cli,
        codex_toml,
        agy_json,
        stdio_verify,
        install_skill_dry_run_cli,
    }
}

fn compact_home_paths(text: &str) -> String {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return text.to_owned();
    };
    let home_str = home.to_string_lossy();
    if home_str.is_empty() {
        return text.to_owned();
    }
    let mut out = text.replace(home_str.as_ref(), "~");
    if let Ok(canon) = std::fs::canonicalize(&home) {
        let canon_str = canon.to_string_lossy();
        if !canon_str.is_empty() && canon_str != home_str {
            out = out.replace(canon_str.as_ref(), "~");
        }
    }
    if let Some(stripped) = home_str.strip_prefix("/var")
        && !stripped.is_empty()
    {
        out = out.replace(stripped, "~");
    }
    out
}

/// Compacts only the `clipnic` binary path for display while keeping the real absolute
/// `--vault` path intact so transcribed commands and JSON/TOML snippets stay valid
/// (POSIX single quotes and MCP host configs do not expand `~`).
fn compact_command_display(raw: &str, vh_bin: &Path) -> String {
    let vh_str = vh_bin.to_string_lossy();
    let q_vh = posix_single_quote(&vh_str);
    let mut out = raw.replace(&q_vh, "clipnic");
    if vh_str.contains('/') {
        out = out.replace(vh_str.as_ref(), "clipnic");
    }
    out
}

enum BoundedReadOutcome {
    Missing,
    SymlinkBlocked,
    NonRegular,
    TooLarge(u64),
    Ok(String),
}

/// Strictly read-only, symlink-safe, regular-file bounded read (`<= 4 MiB`) under `home`.
/// Checks every relative path component under `home` for symlinks before opening.
fn read_harness_file_bounded(home: &Path, rel_segments: &[&str]) -> BoundedReadOutcome {
    let mut cur = home.to_path_buf();
    for (idx, seg) in rel_segments.iter().enumerate() {
        cur.push(seg);
        let Ok(meta) = fs::symlink_metadata(&cur) else {
            return BoundedReadOutcome::Missing;
        };
        if meta.file_type().is_symlink() {
            return BoundedReadOutcome::SymlinkBlocked;
        }
        let is_last = idx + 1 == rel_segments.len();
        if is_last {
            if !meta.file_type().is_file() {
                return BoundedReadOutcome::NonRegular;
            }
        } else if !meta.file_type().is_dir() {
            return BoundedReadOutcome::NonRegular;
        }
    }

    let Ok(file) = File::open(&cur) else {
        return BoundedReadOutcome::Missing;
    };
    let Ok(fmeta) = file.metadata() else {
        return BoundedReadOutcome::NonRegular;
    };
    if !fmeta.file_type().is_file() {
        return BoundedReadOutcome::NonRegular;
    }
    if fmeta.len() > MAX_HARNESS_CONFIG_BYTES {
        return BoundedReadOutcome::TooLarge(fmeta.len());
    }

    let mut buf = Vec::new();
    let mut limited = file.take(MAX_HARNESS_CONFIG_BYTES + 1);
    if limited.read_to_end(&mut buf).is_err() {
        return BoundedReadOutcome::NonRegular;
    }
    if buf.len() as u64 > MAX_HARNESS_CONFIG_BYTES {
        return BoundedReadOutcome::TooLarge(buf.len() as u64);
    }
    BoundedReadOutcome::Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn check_skill_dir_installed(home: &Path, rel_segments: &[&str]) -> (bool, bool) {
    let mut cur = home.to_path_buf();
    for seg in rel_segments {
        cur.push(seg);
        let Ok(meta) = fs::symlink_metadata(&cur) else {
            return (false, false);
        };
        if meta.file_type().is_symlink() {
            return (false, true);
        }
        if !meta.file_type().is_dir() {
            return (false, false);
        }
    }
    let skill_md = cur.join("SKILL.md");
    match fs::symlink_metadata(&skill_md) {
        Ok(m) if m.file_type().is_symlink() => (false, true),
        Ok(m) if m.file_type().is_file() && m.len() > 0 => (true, false),
        _ => (false, false),
    }
}

fn json_has_vhp_mcp_server(raw: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return false;
    };
    let Some(servers) = val.get("mcpServers").and_then(serde_json::Value::as_object) else {
        return false;
    };
    servers.keys().any(|k| vh_core::compat::server_id(k))
}

fn is_vhp_mcp_toml_path(segments: &[String]) -> bool {
    segments.len() >= 2
        && segments[0].eq_ignore_ascii_case("mcp_servers")
        && vh_core::compat::server_id(&segments[1])
}

fn skip_toml_spaces(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && matches!(bytes[*i], b' ' | b'\t') {
        *i += 1;
    }
}

fn skip_toml_line(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && bytes[*i] != b'\n' {
        *i += 1;
    }
    if *i < bytes.len() {
        *i += 1;
    }
}

fn skip_toml_string(bytes: &[u8], i: &mut usize) {
    if bytes[*i..].starts_with(b"\"\"\"") {
        *i += 3;
        while *i < bytes.len() {
            if bytes[*i] == b'\\' {
                *i = (*i + 2).min(bytes.len());
            } else if bytes[*i..].starts_with(b"\"\"\"") {
                *i += 3;
                // TOML allows up to 2 extra quotes at the end of a multiline basic string.
                let mut extra = 0usize;
                while extra < 2 && *i < bytes.len() && bytes[*i] == b'"' {
                    *i += 1;
                    extra += 1;
                }
                return;
            } else {
                *i += 1;
            }
        }
    } else if bytes[*i..].starts_with(b"'''") {
        *i += 3;
        while *i < bytes.len() {
            if bytes[*i..].starts_with(b"'''") {
                *i += 3;
                let mut extra = 0usize;
                while extra < 2 && *i < bytes.len() && bytes[*i] == b'\'' {
                    *i += 1;
                    extra += 1;
                }
                return;
            }
            *i += 1;
        }
    } else if bytes[*i] == b'"' {
        *i += 1;
        while *i < bytes.len() {
            if bytes[*i] == b'\\' {
                *i = (*i + 2).min(bytes.len());
            } else if bytes[*i] == b'"' {
                *i += 1;
                return;
            } else if bytes[*i] == b'\n' {
                return;
            } else {
                *i += 1;
            }
        }
    } else if bytes[*i] == b'\'' {
        *i += 1;
        while *i < bytes.len() {
            if bytes[*i] == b'\'' {
                *i += 1;
                return;
            }
            if bytes[*i] == b'\n' {
                return;
            }
            *i += 1;
        }
    }
}

fn parse_toml_key_path(raw: &str, i: &mut usize, stop_byte: u8) -> Option<Vec<String>> {
    let bytes = raw.as_bytes();
    let mut parts = Vec::new();
    loop {
        skip_toml_spaces(bytes, i);
        if *i >= bytes.len() {
            return None;
        }
        let seg = if bytes[*i] == b'"' {
            *i += 1;
            let mut buf = String::new();
            let mut closed = false;
            while *i < bytes.len() {
                let b = bytes[*i];
                if b == b'\\' && *i + 1 < bytes.len() {
                    *i += 1;
                    buf.push(bytes[*i] as char);
                    *i += 1;
                } else if b == b'"' {
                    *i += 1;
                    closed = true;
                    break;
                } else if b == b'\n' {
                    return None;
                } else {
                    let ch = raw[*i..].chars().next()?;
                    buf.push(ch);
                    *i += ch.len_utf8();
                }
            }
            if !closed {
                return None;
            }
            buf
        } else if bytes[*i] == b'\'' {
            *i += 1;
            let start = *i;
            while *i < bytes.len() && bytes[*i] != b'\'' && bytes[*i] != b'\n' {
                *i += 1;
            }
            if *i >= bytes.len() || bytes[*i] != b'\'' {
                return None;
            }
            let s = raw[start..*i].to_owned();
            *i += 1;
            s
        } else {
            let start = *i;
            while *i < bytes.len()
                && (bytes[*i].is_ascii_alphanumeric() || matches!(bytes[*i], b'_' | b'-'))
            {
                *i += 1;
            }
            if *i == start {
                return None;
            }
            raw[start..*i].to_owned()
        };
        parts.push(seg);
        skip_toml_spaces(bytes, i);
        if *i < bytes.len() && bytes[*i] == b'.' {
            *i += 1;
            continue;
        }
        if *i < bytes.len() && bytes[*i] == stop_byte {
            *i += 1;
            return Some(parts);
        }
        return None;
    }
}

fn skip_toml_value(bytes: &[u8], i: &mut usize) {
    let mut bracket_depth: usize = 0;
    let mut brace_depth: usize = 0;
    while *i < bytes.len() {
        let b = bytes[*i];
        if b == b'"' || b == b'\'' {
            skip_toml_string(bytes, i);
        } else if b == b'#' {
            while *i < bytes.len() && bytes[*i] != b'\n' {
                *i += 1;
            }
            if bracket_depth == 0 && brace_depth == 0 {
                if *i < bytes.len() {
                    *i += 1;
                }
                return;
            }
        } else if b == b'[' {
            bracket_depth += 1;
            *i += 1;
        } else if b == b']' {
            bracket_depth = bracket_depth.saturating_sub(1);
            *i += 1;
        } else if b == b'{' {
            brace_depth += 1;
            *i += 1;
        } else if b == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            *i += 1;
        } else if b == b'\n' {
            *i += 1;
            if bracket_depth == 0 && brace_depth == 0 {
                return;
            }
        } else {
            *i += 1;
        }
    }
}

/// TOML-aware detector for Codex `[mcp_servers."clipnic"]` tables, sub-tables,
/// inline comments, and dotted keys while ignoring comments and multi-line strings.
fn toml_has_vhp_mcp_server(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut current_table: Vec<String> = Vec::new();

    while i < bytes.len() {
        skip_toml_spaces(bytes, &mut i);
        if i >= bytes.len() {
            break;
        }
        match bytes[i] {
            b'\r' | b'\n' => {
                i += 1;
            }
            b'#' => {
                skip_toml_line(bytes, &mut i);
            }
            b'[' => {
                let is_array = bytes[i..].starts_with(b"[[");
                i += if is_array { 2 } else { 1 };
                if let Some(parts) = parse_toml_key_path(raw, &mut i, b']') {
                    if is_array && i < bytes.len() && bytes[i] == b']' {
                        i += 1;
                    }
                    skip_toml_spaces(bytes, &mut i);
                    let rest_ok = i >= bytes.len() || matches!(bytes[i], b'\r' | b'\n' | b'#');
                    if rest_ok {
                        if is_vhp_mcp_toml_path(&parts) {
                            return true;
                        }
                        current_table = parts;
                    }
                }
                skip_toml_line(bytes, &mut i);
            }
            _ => {
                if let Some(key_parts) = parse_toml_key_path(raw, &mut i, b'=') {
                    let mut full = current_table.clone();
                    full.extend(key_parts);
                    if is_vhp_mcp_toml_path(&full) {
                        return true;
                    }
                    skip_toml_value(bytes, &mut i);
                } else {
                    skip_toml_line(bytes, &mut i);
                }
            }
        }
    }
    false
}

/// Pure read-only harness config and skill detector (never creates or edits any file).
fn probe_harness_statuses_in(home: &Path) -> Vec<HarnessStatus> {
    let specs: [(HarnessKind, &[&str], &[&str], bool); 3] = [
        (
            HarnessKind::Claude,
            &[".claude.json"],
            &[".claude", "skills", "clipnic"],
            true,
        ),
        (
            HarnessKind::Codex,
            &[".codex", "config.toml"],
            &[".agents", "skills", "clipnic"],
            false,
        ),
        (
            HarnessKind::Agy,
            &[".gemini", "config", "mcp_config.json"],
            &[".gemini", "config", "skills", "clipnic"],
            true,
        ),
    ];

    specs
        .into_iter()
        .map(|(kind, cfg_rel, skill_rel, is_json)| {
            let (skill_installed, skill_symlink) = check_skill_dir_installed(home, skill_rel);
            match read_harness_file_bounded(home, cfg_rel) {
                BoundedReadOutcome::SymlinkBlocked => HarnessStatus {
                    kind,
                    config_present: false,
                    mcp_registered: false,
                    skill_installed,
                    symlink_blocked: true,
                    read_limit_exceeded: false,
                    detail: format!(
                        "Symlink skipped safely at {}",
                        kind.config_hint()
                    ),
                },
                BoundedReadOutcome::NonRegular => HarnessStatus {
                    kind,
                    config_present: false,
                    mcp_registered: false,
                    skill_installed,
                    symlink_blocked: skill_symlink,
                    read_limit_exceeded: false,
                    detail: format!("Non-regular file skipped at {}", kind.config_hint()),
                },
                BoundedReadOutcome::TooLarge(bytes) => HarnessStatus {
                    kind,
                    config_present: true,
                    mcp_registered: false,
                    skill_installed,
                    symlink_blocked: skill_symlink,
                    read_limit_exceeded: true,
                    detail: format!(
                        "Config exceeds {} MB read limit ({:.1} MB) \u{00b7} Skill: {}",
                        MAX_HARNESS_CONFIG_BYTES / (1024 * 1024),
                        bytes as f64 / 1_048_576.0,
                        if skill_installed {
                            "installed"
                        } else {
                            "not installed"
                        }
                    ),
                },
                BoundedReadOutcome::Missing => HarnessStatus {
                    kind,
                    config_present: false,
                    mcp_registered: false,
                    skill_installed,
                    symlink_blocked: skill_symlink,
                    read_limit_exceeded: false,
                    detail: format!(
                        "Config not found ({}) \u{00b7} Skill: {}",
                        kind.config_hint(),
                        if skill_installed { "installed" } else { "not installed" }
                    ),
                },
                BoundedReadOutcome::Ok(content) => {
                    let mcp_registered = if is_json {
                        json_has_vhp_mcp_server(&content)
                    } else {
                        toml_has_vhp_mcp_server(&content)
                    };
                    let detail = format!(
                        "MCP: {} \u{00b7} Skill: {}",
                        if mcp_registered {
                            "registered"
                        } else {
                            "not registered"
                        },
                        if skill_installed {
                            "installed"
                        } else {
                            "not installed"
                        }
                    );
                    HarnessStatus {
                        kind,
                        config_present: true,
                        mcp_registered,
                        skill_installed,
                        symlink_blocked: skill_symlink,
                        read_limit_exceeded: false,
                        detail,
                    }
                }
            }
        })
        .collect()
}

fn is_executable_regular_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_vh_in_path() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("clipnic");
        if is_executable_regular_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn detect_vh_binary_off_thread() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("clipnic");
        if is_executable_regular_file(&sibling) {
            return sibling;
        }
    }
    find_vh_in_path().unwrap_or_else(|| PathBuf::from("clipnic"))
}

fn resolve_harness_home_from(
    vh_install_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    vh_install_home
        .filter(|v| !v.is_empty())
        .or_else(|| home.filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

/// Resolves the target home directory for agent config/skill inspection,
/// honoring `CLIPNIC_INSTALL_HOME` before `HOME` to match `clipnic install`.
fn resolve_harness_home() -> Option<PathBuf> {
    resolve_harness_home_from(
        vh_core::compat::var_os("CLIPNIC_INSTALL_HOME"),
        std::env::var_os("HOME"),
    )
}

fn schedule_harness_probe_if_needed(app: &StudioApp, cx: &mut Context<StudioApp>) {
    if !app.connect_agent.probe_started && !app.connect_agent.probe_in_flight {
        let weak = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = weak.update(cx, |this, cx| {
                if !this.connect_agent.probe_started && !this.connect_agent.probe_in_flight {
                    start_harness_probe(this, cx);
                }
            });
        });
    }
}

/// Starts a per-instance off-thread agent config probe if one is not already running.
/// Returns `false` when a probe is already in flight.
pub(crate) fn start_harness_probe(app: &mut StudioApp, cx: &mut Context<StudioApp>) -> bool {
    if app.connect_agent.probe_in_flight {
        return false;
    }
    app.connect_agent.probe_started = true;
    app.connect_agent.probe_in_flight = true;
    app.connect_agent.probe_generation = app.connect_agent.probe_generation.wrapping_add(1);
    let generation = app.connect_agent.probe_generation;

    cx.spawn(async move |weak, cx| {
        let (vh_bin, home_found, statuses) = cx
            .background_executor()
            .spawn(async move {
                let vh_bin = detect_vh_binary_off_thread();
                match resolve_harness_home() {
                    Some(home) => (vh_bin, true, probe_harness_statuses_in(&home)),
                    None => (vh_bin, false, Vec::new()),
                }
            })
            .await;
        let _ = weak.update(cx, |this, cx| {
            if this.connect_agent.probe_generation != generation {
                return;
            }
            this.connect_agent.vh_bin_path = vh_bin;
            this.connect_agent.home_unavailable = !home_found;
            this.connect_agent.harness_statuses = Some(statuses);
            this.connect_agent.probe_in_flight = false;
            cx.notify();
        });
    })
    .detach();
    true
}

/// Keeps stored engine, model, and effort as a valid catalog pair.
pub(crate) fn effective_defaults(mut d: StudioDefaults) -> StudioDefaults {
    let catalog = vh_runtime::available_models(d.engine);
    if !catalog.iter().any(|m| m.id == d.model) {
        d.model = default_model_for(d.engine);
    }
    if let Some(current) = catalog.iter().find(|m| m.id == d.model) {
        let valid = supported_efforts(d.engine, &d.model);
        if !valid.is_empty() && !valid.contains(&d.effort) {
            d.effort =
                if d.effort == ReasoningEffort::XHigh && valid.contains(&ReasoningEffort::High) {
                    ReasoningEffort::High
                } else if valid.contains(&ReasoningEffort::Medium) {
                    ReasoningEffort::Medium
                } else {
                    valid[0]
                };
        }
        if d.engine == EngineKind::Agy
            && let Some(row) = catalog
                .iter()
                .find(|m| m.label == current.label && m.efforts.contains(&d.effort))
        {
            d.model.clone_from(&row.id);
        }
    }
    d
}

pub(crate) fn model_choices(engine: EngineKind) -> Vec<vh_runtime::ModelOption> {
    let mut choices = vh_runtime::available_models(engine);
    let mut seen = std::collections::HashSet::new();
    if engine == EngineKind::Agy {
        let default_label = choices
            .iter()
            .find(|m| m.is_default)
            .map(|m| m.label.clone());
        choices.retain(|m| seen.insert(m.label.clone()));
        for m in &mut choices {
            m.is_default = Some(&m.label) == default_label.as_ref();
        }
    }
    choices
}

pub(crate) fn supported_efforts(engine: EngineKind, model: &str) -> Vec<ReasoningEffort> {
    let catalog = vh_runtime::available_models(engine);
    let Some(current) = catalog.iter().find(|m| {
        if model == "default" {
            m.is_default
        } else {
            m.id == model
        }
    }) else {
        return Vec::new();
    };
    ReasoningEffort::ALL
        .into_iter()
        .filter(|e| {
            catalog.iter().any(|m| {
                (m.id == current.id || (engine == EngineKind::Agy && m.label == current.label))
                    && m.efforts.contains(e)
            })
        })
        .collect()
}

fn efforts(d: &StudioDefaults) -> Vec<ReasoningEffort> {
    supported_efforts(d.engine, &d.model)
}

pub(crate) fn composer_model_trigger_label(
    engine: EngineKind,
    model_id: &str,
    effort: ReasoningEffort,
) -> String {
    let raw_label = vh_runtime::available_models(engine)
        .into_iter()
        .find(|m| m.id == model_id)
        .map_or_else(|| model_id.to_owned(), |m| m.label);
    let name = raw_label;
    if supported_efforts(engine, model_id).is_empty() {
        name
    } else {
        format!("{name} \u{00b7} {}", effort.short_label())
    }
}

pub(crate) fn start_label(d: &StudioDefaults) -> String {
    composer_model_trigger_label(d.engine, &d.model, d.effort)
}

fn settings_summary(d: &StudioDefaults) -> String {
    if efforts(d).is_empty() {
        return format!(
            "Uses {}, {}, {}",
            d.engine.short_label(),
            d.model_label(),
            mode_words(d.mode)
        );
    }
    d.summary_line()
}

/// "Defaults for new videos": the engine, model, effort and mode a new video starts with.
/// The Projects start box shows these in one line, so a person makes no technical choice.
fn render_defaults_card(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Stateful<Div> {
    let d = app.studio_defaults.clone();
    let row = |label: &'static str, pills: Div| {
        div()
            .h_flex()
            .items_start()
            .gap(px(10.0))
            .child(
                div()
                    .w(px(90.0))
                    .pt(px(5.0))
                    .flex_shrink_0()
                    .text_size(px(14.0))
                    .text_color(p.text_secondary)
                    .child(label),
            )
            .child(pills.flex_1().min_w_0().h_flex().flex_wrap().gap(px(10.0)))
    };
    let pill = |id: String, label: String, active: bool| {
        borderless_pill(SharedString::from(id), active, p)
            .px(px(10.0))
            .text_size(px(14.0))
            .child(label)
    };

    let mut engine_pills = div();
    for engine in EngineKind::ALL {
        engine_pills = engine_pills.child(on_activate(
            pill(
                format!("def-engine-{}", engine.as_str()),
                engine.short_label().to_owned(),
                d.engine == engine,
            ),
            cx,
            move |this, _w, cx| {
                let mut defaults = this.studio_defaults.clone();
                defaults.engine = engine;
                defaults.model = default_model_for(engine);
                this.set_studio_defaults(defaults);
                cx.notify();
            },
        ));
    }
    let engines = row("Engine", engine_pills);

    let mut model_pills = div();
    for (i, m) in model_choices(d.engine).into_iter().enumerate() {
        let active = d.model_label() == m.label;
        let id = m.id.clone();
        model_pills = model_pills.child(on_activate(
            pill(
                format!("def-model-{i}"),
                if m.is_default {
                    format!("{} · Default", m.label)
                } else {
                    m.label.clone()
                },
                active,
            ),
            cx,
            move |this, _w, cx| {
                let mut defaults = this.studio_defaults.clone();
                defaults.model.clone_from(&id);
                this.set_studio_defaults(defaults);
                cx.notify();
            },
        ));
    }
    let models = row("Model", model_pills);

    let choices = efforts(&d);
    let mut effort_pills = div();
    for &effort in &choices {
        effort_pills = effort_pills.child(on_activate(
            pill(
                format!("def-effort-{}", effort.as_str()),
                effort.short_label().to_owned(),
                d.effort == effort,
            ),
            cx,
            move |this, _w, cx| {
                let mut defaults = this.studio_defaults.clone();
                defaults.effort = effort;
                this.set_studio_defaults(defaults);
                cx.notify();
            },
        ));
    }
    let efforts_row = row("Effort", effort_pills);

    let mut freedom_pills = div();
    for mode in ExecutionMode::ALL {
        freedom_pills = freedom_pills.child(on_activate(
            pill(
                format!("def-mode-{}", mode.as_str()),
                mode.label().to_owned(),
                d.mode == mode,
            ),
            cx,
            move |this, _w, cx| {
                let mut defaults = this.studio_defaults.clone();
                defaults.mode = mode;
                this.set_studio_defaults(defaults);
                cx.notify();
            },
        ));
    }
    let freedom = row("Freedom", freedom_pills);

    card_surface(p)
        .id("settings-defaults")
        .p(px(16.0))
        .v_flex()
        .gap(px(12.0))
        .child(
            div()
                .v_flex()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_semibold()
                        .text_color(p.text)
                        .child("Defaults for new videos"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.text_secondary)
                        .child(settings_summary(&d)),
                ),
        )
        .child(engines)
        .when(d.engine == EngineKind::Codex, |el| {
            el.when_some(vh_runtime::models::codex_info(), |el, info| {
                let text = format!("{} · {}", info.version, info.path.display());
                let tip = text.clone();
                el.child(row(
                    "Codex CLI",
                    div().min_w_0().flex_1().overflow_hidden().child(
                        div()
                            .id("settings-codex-cli")
                            .min_w_0()
                            .pt(px(5.0))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            })
                            .child(text),
                    ),
                ))
            })
        })
        .child(models)
        .when(!choices.is_empty(), |el| el.child(efforts_row))
        .child(freedom)
}

pub fn render_settings_view(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let content = div()
        .w_full()
        .max_w(px(900.0))
        .mx_auto()
        .px(px(24.0))
        .pt(px(64.0))
        .pb(px(24.0))
        .v_flex()
        .gap(px(16.0))
        .child(
            div()
                .text_size(px(24.0))
                .font_semibold()
                .text_color(p.text)
                .child("Settings"),
        )
        .child(render_defaults_card(app, p, cx))
        // Appearance card
        .child(
            card_surface(p)
                .p(px(16.0))
                .v_flex()
                .gap(px(14.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_semibold()
                        .text_color(p.text)
                        .child("Look"),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(90.))
                                .text_size(px(14.))
                                .text_color(p.text_secondary)
                                .child("Theme"),
                        )
                        .children([("Dark", true), ("Light", false)].map(|(name, dark)| {
                            on_activate(
                                borderless_pill(name, app.is_dark == dark, p)
                                    .h(px(CONTROL_H))
                                    .text_size(px(14.))
                                    .child(name),
                                cx,
                                move |this, window, cx| {
                                    if this.is_dark != dark {
                                        this.toggle_theme(window, cx);
                                    }
                                },
                            )
                        })),
                )
                .child(div().h(px(1.0)).bg(p.hairline))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .text_color(p.text)
                                        .child("Reduce motion"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.text_secondary)
                                        .child("Limit animations"),
                                ),
                        )
                        .child(on_activate(
                            monochrome_toggle("set-motion-toggle", app.reduce_motion, p)
                                .aria_label("Reduce motion"),
                            cx,
                            |this, _w, cx| {
                                this.toggle_reduce_motion();
                                cx.notify();
                            },
                        )),
                ),
        )
        .child(on_activate(
            card_surface(p)
                .id("settings-advanced")
                .aria_label("Advanced settings")
                .focusable()
                .tab_stop(true)
                .focus_visible(move |s| s.border_color(p.text_secondary))
                .p(px(16.))
                .h_flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(move |s| s.bg(p.surface_hover))
                .child(div().text_size(px(14.)).font_semibold().child("Advanced"))
                .child(icon_svg(
                    if app.shell.advanced {
                        "icons/chevron-down.svg"
                    } else {
                        "icons/chevron-right.svg"
                    },
                    ICON,
                    p.text_secondary,
                )),
            cx,
            |this, _, cx| {
                this.shell.advanced = !this.shell.advanced;
                if this.shell.advanced && !this.connect_agent.probe_started {
                    start_harness_probe(this, cx);
                }
                cx.notify();
            },
        ))
        .when(app.shell.advanced, |el| {
            el.child(render_advanced(app, p, cx))
        });

    div()
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .v_flex()
        .child(scrollable_pane("settings-main-scroll", content))
}

fn render_advanced(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    schedule_harness_probe_if_needed(app, cx);

    let active_tab = app.connect_agent.active_tab.min(2);
    let probe_in_flight = app.connect_agent.probe_in_flight;
    let home_unavailable = app.connect_agent.home_unavailable;
    let vh_bin = app.connect_agent.vh_bin_path.clone();
    let statuses = app.connect_agent.harness_statuses.clone();
    let auto_attach = app.chat_routing_settings.attach_studio_mcp_per_run;

    let snippets = build_connect_agent_snippets(&vh_bin, app.vault.root());

    let presets = [
        (
            RenderSpeedPreset::FullPower,
            "Full Power",
            "Normal CPU priority",
        ),
        (
            RenderSpeedPreset::Balanced,
            "Balanced",
            "Reduced CPU priority",
        ),
        (
            RenderSpeedPreset::Quiet,
            "Quiet",
            "Low CPU priority",
        ),
    ];

    let ram_dot = match app.media_doctor.telemetry.status.as_str() {
        "critical" => p.dot_rose,
        "throttled" => p.dot_amber,
        _ => p.dot_green,
    };

    let pillar_count = app.studio_doctor.pillars.len();

    div()
        .v_flex()
        .gap(px(24.))
        // Render Guard speed preset
        .child(
            card_surface(p)
                .p(px(18.0))
                .v_flex()
                .gap(px(12.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_semibold()
                                .text_color(p.text)
                                .child("Render power"),
                        )
                        .child(quiet_dot_badge(
                            format!(
                                "RAM {:.1}/{:.1} GB free \u{00b7} {}",
                                app.media_doctor.telemetry.available_ram_mb as f64 / 1024.0,
                                app.media_doctor.telemetry.total_ram_mb as f64 / 1024.0,
                                app.media_doctor.telemetry.status
                            ),
                            ram_dot,
                            p,
                        )),
                )
                .child(
                    div()
                        .h_flex()
                        .gap(px(10.0))
                        .children(presets.into_iter().map(|(preset, title, desc)| {
                            let active = app.speed_preset == preset;
                            let is_dark = app.is_dark;
                            let active_bg: Hsla = if is_dark {
                                rgb(0x1e_1e24).into()
                            } else {
                                p.surface_active
                            };
                            let active_border: Hsla = if is_dark {
                                rgba(0xff_ffff73).into()
                            } else {
                                p.primary
                            };
                            let active_pill_bg: Hsla = if is_dark {
                                rgba(0xff_ffff1a).into()
                            } else {
                                p.surface_elevated
                            };
                            on_activate(
                                div()
                                    .id(SharedString::from(format!("set-preset-{preset:?}")))
                                    .focusable()
                                    .tab_stop(true)
                                    .focus_visible(move |s| s.border_color(p.text_secondary))
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(12.0))
                                    .rounded(px(11.0))
                                    .cursor_pointer()
                                    .bg(if active { active_bg } else { p.surface })
                                    .border_1()
                                    .border_color(if active { active_border } else { p.hairline })
                                    .when(!active, |el| el.hover(move |s| s.bg(p.surface_hover)))
                                    .v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .when(
                                                        active,
                                                        gpui_kit::component::StyledExt::font_semibold,
                                                    )
                                                    .when(
                                                        !active,
                                                        gpui_kit::component::StyledExt::font_medium,
                                                    )
                                                    .text_color(if active {
                                                        p.text
                                                    } else {
                                                        p.text_secondary
                                                    })
                                                    .child(title),
                                            )
                                            .when(active, |row| {
                                                row.child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .flex_shrink_0()
                                                        .gap(px(5.0))
                                                        .px(px(7.0))
                                                        .py(px(2.0))
                                                        .rounded_full()
                                                        .bg(active_pill_bg)
                                                        .child(
                                                            div()
                                                                .size(px(6.0))
                                                                .rounded_full()
                                                                .bg(p.dot_green)
                                                                .flex_shrink_0(),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .font_semibold()
                                                                .text_color(p.text)
                                                                .child("Active"),
                                                        ),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(if active {
                                                p.text_secondary
                                            } else {
                                                p.text_muted
                                            })
                                            .child(desc),
                                    ),
                                cx,
                                move |this, _w, cx| {
                                    this.set_render_power(preset);
                                    cx.notify();
                                },
                            )
                        })),
                ),
        )
        // Connect your agent (MCP 2.0, read-only)
        .child(render_connect_your_agent_card(
            app,
            active_tab,
            auto_attach,
            probe_in_flight,
            home_unavailable,
            statuses.as_deref(),
            &vh_bin,
            &snippets,
            p,
            cx,
        ))
        // Studio readiness checks (including all 5 Huashu Best One engines and Herdr workers)
        .child(
            card_surface(p)
                .p(px(18.0))
                .v_flex()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(14.0))
                                .font_semibold()
                                .text_color(p.text)
                                .truncate()
                                .child("Tools"),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(quiet_dot_badge(
                                    if app.huashu_doctor.probe_in_flight
                                        && !app.huashu_doctor.all_checked()
                                    {
                                        "Checking...".to_owned()
                                    } else {
                                        format!(
                                            "{}/{} Ready",
                                            app.studio_doctor.ready_count,
                                            pillar_count
                                        )
                                    },
                                    if app.huashu_doctor.probe_in_flight
                                        && !app.huashu_doctor.all_checked()
                                    {
                                        p.dot_blue
                                    } else if app.studio_doctor.ready_count == pillar_count {
                                        p.dot_green
                                    } else {
                                        p.dot_amber
                                    },
                                    p,
                                ))
                                .child(on_activate(
                                    subtle_button("set-recheck-doctor", p)
                                        .py(px(4.0))
                                        .child(if app.huashu_doctor.probe_in_flight {
                                            "Checking..."
                                        } else {
                                            "Re-check"
                                        }),
                                    cx,
                                    |this, _w, cx| {
                                        this.refresh_full_doctor();
                                        cx.notify();
                                    },
                                )),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .gap(px(8.0))
                        .items_center()
                        .child(on_activate(
                            primary_button("set-install-transcription", p)
                                .child(if app.transcription_setup.is_some() {
                                    "Installing..."
                                } else {
                                    "Install transcription"
                                }),
                            cx,
                            |this, _w, cx| {
                                if this.transcription_setup.is_none() {
                                    this.transcription_setup = Some("Starting setup...".to_owned());
                                    this.jobs.install_transcription();
                                    cx.notify();
                                }
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .child(app.transcription_setup.clone().unwrap_or_else(|| {
                                    "About 600 MB plus Python packages".to_owned()
                                })),
                        ),
                )
                .child(div().text_size(px(12.0)).text_color(p.text_muted)
                    .child("Copy a key to save it in a private, unencrypted file outside the vault."))
                .child(api_key_row(vh_core::api_keys::Provider::Pexels, p, cx))
                .child(api_key_row(vh_core::api_keys::Provider::Veo, p, cx))
                .children(why_off().map(|why| {
                    div().text_size(px(12.0)).text_color(p.text_muted)
                        .child(format!("{why} A key saved here is kept for a later model."))
                }))
                .children(readiness_order(&app.studio_doctor.pillars).into_iter().enumerate().map(|(idx, index)| {
                    let pillar = &app.studio_doctor.pillars[index];
                    doctor_row(pillar, idx + 1 == pillar_count, p, cx)
                })),
        )
        // Cache storage lifecycle (orphan-first then LRU to .trash)
        .child(
            card_surface(p)
                .p(px(18.0))
                .v_flex()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .child("Cache storage"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.text_muted)
                                        .child(
                                            "Inspect render cache and move old or unused files safely into .trash (4 GB limit, 30 days)",
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .gap(px(6.0))
                                .child(on_activate(
                                    subtle_button("set-cache-inspect", p)
                                        .py(px(4.5))
                                        .child("Inspect Cache"),
                                    cx,
                                    |this, _w, cx| {
                                        this.trigger_cache_inspect();
                                        cx.notify();
                                    },
                                ))
                                .child(on_activate(
                                    subtle_button("set-cache-prune", p)
                                        .py(px(4.5))
                                        .child("Prune to Trash"),
                                    cx,
                                    |this, _w, cx| {
                                        this.trigger_cache_prune();
                                        cx.notify();
                                    },
                                )),
                        ),
                )
                .child(if let Some(ref rep) = app.cache_report {
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(quiet_dot_badge(
                            format!("Total {}", crate::theme::format_bytes(rep.total_bytes)),
                            p.dot_blue,
                            p,
                        ))
                        .child(quiet_dot_badge(
                            format!(
                                "{} {} ({} items)",
                                if rep.dry_run {
                                    "Reclaimable"
                                } else {
                                    "Quarantined"
                                },
                                crate::theme::format_bytes(rep.reclaimed_bytes),
                                if rep.dry_run {
                                    rep.candidates.len()
                                } else {
                                    rep.quarantined.len()
                                }
                            ),
                            if rep.reclaimed_bytes > 0 {
                                p.dot_amber
                            } else {
                                p.dot_green
                            },
                            p,
                        ))
                        .into_any_element()
                } else {
                    div()
                        .text_size(px(12.0))
                        .text_color(p.text_muted)
                        .child(
                            "Click Inspect Cache for a dry-run audit, or Prune to Trash to quarantine expired cache files safely.",
                        )
                        .into_any_element()
                }),
        )
        // Experimental / inactive feature placed last under Advanced
        .child(
            card_surface(p)
                .p(px(16.))
                .h_flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(3.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_medium()
                                        .text_color(p.text_secondary)
                                        .child("TypeSafe Jev"),
                                )
                                .child(quiet_dot_badge("Not active yet", p.text_muted, p)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.text_muted)
                                .child(JEV_DESCRIPTION),
                        ),
                )
                .child(on_activate(
                    monochrome_toggle(
                        "set-jev",
                        app.studio_defaults.typesafe_jev_second_opinion,
                        p,
                    )
                    .aria_label("TypeSafe Jev second opinion"),
                    cx,
                    |this, _, cx| {
                        let mut defaults = this.studio_defaults.clone();
                        defaults.typesafe_jev_second_opinion =
                            !defaults.typesafe_jev_second_opinion;
                        this.set_studio_defaults(defaults);
                        cx.notify();
                    },
                )),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_connect_your_agent_card(
    app: &StudioApp,
    active_tab: usize,
    auto_attach: bool,
    probe_in_flight: bool,
    home_unavailable: bool,
    statuses: Option<&[HarnessStatus]>,
    vh_bin: &Path,
    snippets: &ConnectAgentSnippets,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let copied_is = |key: &str| {
        app.copied_feedback_key
            .as_ref()
            .is_some_and(|(k, _)| k.as_ref() == key)
    };
    let copied_for_tab = |key: &str| {
        copied_is(key) && app.connect_agent.copied_tab == Some(active_tab)
    };

    let (client_hint, snippet_btn_label, cli_cmd, config_snippet) = match active_tab {
        1 => (
            HarnessKind::Codex.config_hint(),
            "Copy TOML",
            Some(snippets.codex_cli.clone()),
            snippets.codex_toml.clone(),
        ),
        2 => (
            HarnessKind::Agy.config_hint(),
            "Copy JSON",
            None,
            snippets.agy_json.clone(),
        ),
        _ => (
            HarnessKind::Claude.config_hint(),
            "Copy JSON",
            Some(snippets.claude_cli.clone()),
            snippets.claude_json.clone(),
        ),
    };

    let snippet_display = compact_command_display(&config_snippet, vh_bin);
    let verify_cmd = snippets.stdio_verify.clone();
    let verify_display = compact_command_display(&verify_cmd, vh_bin);
    let dry_run_cmd = snippets.install_skill_dry_run_cli.clone();

    card_surface(p)
        .p(px(18.0))
        .v_flex()
        .gap(px(14.0))
        // Header row
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_semibold()
                                .text_color(p.text)
                                .child(CONNECT_TITLE),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.text_muted)
                                .child(
                                    "Connect Claude Code, OpenAI Codex, or Antigravity over local MCP",
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(quiet_dot_badge("Read-only", p.dot_blue, p))
                        .child(on_activate(
                            subtle_button("set-mcp-recheck", p)
                                .py(px(4.0))
                                .when(probe_in_flight, |el| el.opacity(0.6).cursor_default())
                                .child(if probe_in_flight {
                                    "Checking..."
                                } else {
                                    "Re-check"
                                }),
                            cx,
                            |this, _w, cx| {
                                if start_harness_probe(this, cx) {
                                    this.show_notice(
                                        "Re-checking Claude Code, Codex, and Antigravity configs (read-only)...",
                                    );
                                } else {
                                    this.show_notice(
                                        "Agent config check already in progress...",
                                    );
                                }
                                cx.notify();
                            },
                        )),
                ),
        )
        // Read-only safety disclosure
        .child(
            div()
                .px(px(12.0))
                .py(px(8.5))
                .rounded(px(9.0))
                .bg(p.surface_subtle)
                .border_1()
                .border_color(p.hairline)
                .h_flex()
                .items_center()
                .gap(px(8.0))
                .child(icon_svg("icons/shield.svg", 13.5, p.dot_blue))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .child(CONFIG_HINT),
                ),
        )
        // Auto-attach Studio MCP toggle + 1-click Install Studio Skill
        .child(
            div()
                .v_flex()
                .gap(px(10.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(p.surface_elevated)
                .border_1()
                .border_color(p.hairline)
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_medium()
                                        .text_color(p.text)
                                        .child(CHAT_TOOLS),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_muted)
                                        .child(
                                            "Give internal specialist runs access to local skills and timeline tools.",
                                        ),
                                ),
                        )
                        .child(on_activate(
                            monochrome_toggle("set-mcp-auto-attach", auto_attach, p)
                                .aria_label(CHAT_TOOLS),
                            cx,
                            |this, _w, cx| {
                                let next = !this.chat_routing_settings.attach_studio_mcp_per_run;
                                this.show_notice(if next {
                                    "Built-in chats can now use Studio tools"
                                } else {
                                    "Studio tools paused for built-in chats"
                                });
                                this.toggle_mcp_auto_attach();
                                cx.notify();
                            },
                        )),
                )
                .child(div().h(px(1.0)).bg(p.hairline))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_medium()
                                        .text_color(p.text)
                                        .child("Studio skill installer"),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.0))
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child(STUDIO_SKILL_INSTALL_PREVIEW),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(on_activate(
                                    subtle_button("set-mcp-install-dryrun", p).child(
                                        if copied_is("set-mcp-install-dryrun") {
                                            "Copied Dry-Run"
                                        } else {
                                            "Copy Dry-Run"
                                        },
                                    ),
                                    cx,
                                    move |this, _w, cx| {
                                        this.copy_text_with_feedback(
                                            "set-mcp-install-dryrun",
                                            dry_run_cmd.clone(),
                                            cx,
                                        );
                                        this.show_notice(
                                            "Copied safe dry-run skill install command (never edits agent configs)",
                                        );
                                        cx.notify();
                                    },
                                ))
                                .child(on_activate(
                                    primary_button("set-mcp-install-skill", p)
                                        .when(app.skill_install_in_flight, |el| {
                                            el.opacity(0.6).cursor_default()
                                        })
                                        .child(if app.skill_install_in_flight {
                                            "Installing..."
                                        } else {
                                            "Install Studio Skill"
                                        }),
                                    cx,
                                    |this, _w, cx| {
                                        if !this.skill_install_in_flight {
                                            this.trigger_install_studio_skill();
                                            cx.notify();
                                        }
                                    },
                                )),
                        ),
                ),
        )
        // Read-only detected agent status rows
        .child(
            div()
                .v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_semibold()
                        .text_color(p.text_muted)
                        .child("Detected agents (read-only)"),
                )
                .children(match statuses {
                    Some(list) if !list.is_empty() => list
                        .iter()
                        .map(|st| render_harness_status_row(st, p))
                        .collect::<Vec<_>>(),
                    Some(_) if home_unavailable => HarnessKind::ALL
                        .into_iter()
                        .map(|kind| {
                            div()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(p.surface_elevated)
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(p.text_secondary)
                                                .child(kind.label()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(p.text_muted)
                                                .child("HOME directory not set"),
                                        ),
                                )
                                .child(quiet_dot_badge("Unavailable", p.dot_amber, p))
                        })
                        .collect::<Vec<_>>(),
                    _ => HarnessKind::ALL
                        .into_iter()
                        .map(|kind| {
                            div()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(8.0))
                                .bg(p.surface_elevated)
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.text_secondary)
                                        .child(kind.label()),
                                )
                                .child(quiet_dot_badge("Scanning...", p.dot_blue, p))
                        })
                        .collect::<Vec<_>>(),
                }),
        )
        // Client Tab Switcher (Claude Code | Codex | Antigravity)
        .child(
            div()
                .h_flex()
                .gap(px(4.0))
                .p(px(3.0))
                .rounded(px(10.0))
                .bg(p.well)
                .border_1()
                .border_color(p.hairline)
                .children(HarnessKind::ALL.into_iter().enumerate().map(|(idx, kind)| {
                    let active = active_tab == idx;
                    on_activate(
                        div()
                            .id(SharedString::from(format!("set-mcp-tab-{idx}")))
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(move |s| s.border_color(p.text_secondary))
                            .flex_1()
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .h_flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .bg(if active {
                                p.surface_elevated
                            } else {
                                transparent_black()
                            })
                            .border_1()
                            .border_color(if active {
                                p.hairline_strong
                            } else {
                                transparent_black()
                            })
                            .text_size(px(12.0))
                            .text_color(if active { p.text } else { p.text_muted })
                            .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
                            .child(icon_svg(kind.icon_path(), 13.0, p.text_secondary))
                            .child(kind.short_tab_label()),
                        cx,
                        move |this, _w, cx| {
                            if this.connect_agent.active_tab != idx {
                                this.connect_agent.active_tab = idx;
                                this.connect_agent.copied_tab = None;
                                if this.copied_feedback_key.as_ref().is_some_and(|(k, _)| {
                                    matches!(
                                        k.as_ref(),
                                        "set-mcp-copy-snippet" | "set-mcp-copy-cli"
                                    )
                                }) {
                                    this.copied_feedback_key = None;
                                }
                                cx.notify();
                            }
                        },
                    )
                })),
        )
        // CLI Registration Command (or read-only JSON guidance when no CLI registration subcommand exists)
        .child(if let Some(cli_cmd) = cli_cmd {
            let cli_display = compact_command_display(&cli_cmd, vh_bin);
            div()
                .v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_medium()
                                .text_color(p.text)
                                .child("Command line setup"),
                        )
                        .child(on_activate(
                            borderless_pill("set-mcp-copy-cli", false, p)
                                .px(px(8.0))
                                .py(px(3.5))
                                .text_size(px(11.5))
                                .child(icon_svg("icons/copy.svg", 11.5, p.text_muted))
                                .child(if copied_for_tab("set-mcp-copy-cli") {
                                    "Copied"
                                } else {
                                    "Copy CLI"
                                }),
                            cx,
                            move |this, _w, cx| {
                                this.connect_agent.copied_tab = Some(active_tab);
                                this.copy_text_with_feedback(
                                    "set-mcp-copy-cli",
                                    cli_cmd.clone(),
                                    cx,
                                );
                            },
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(p.well)
                        .border_1()
                        .border_color(p.hairline)
                        .font_family(MONO_FONT)
                        .text_size(px(11.0))
                        .text_color(p.text_secondary)
                        .child(cli_display),
                )
                .into_any_element()
        } else {
            div()
                .px(px(12.0))
                .py(px(9.0))
                .rounded(px(9.0))
                .bg(p.surface_subtle)
                .border_1()
                .border_color(p.hairline)
                .v_flex()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_medium()
                        .text_color(p.text)
                        .child("Antigravity JSON setup"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_secondary)
                        .child(format!(
                            "Antigravity loads local MCP servers from {client_hint}. Copy the JSON snippet below and add the clipnic entry under mcpServers."
                        )),
                )
                .into_any_element()
        })
        // Config Snippet (JSON / TOML)
        .child(
            div()
                .v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_medium()
                                        .text_color(p.text)
                                        .child("Config snippet"),
                                )
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(p.text_muted)
                                        .child(client_hint),
                                ),
                        )
                        .child(on_activate(
                            borderless_pill("set-mcp-copy-snippet", false, p)
                                .px(px(8.0))
                                .py(px(3.5))
                                .text_size(px(11.5))
                                .child(icon_svg("icons/copy.svg", 11.5, p.text_muted))
                                .child(if copied_for_tab("set-mcp-copy-snippet") {
                                    "Copied"
                                } else {
                                    snippet_btn_label
                                }),
                            cx,
                            move |this, _w, cx| {
                                this.connect_agent.copied_tab = Some(active_tab);
                                this.copy_text_with_feedback(
                                    "set-mcp-copy-snippet",
                                    config_snippet.clone(),
                                    cx,
                                );
                            },
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(9.0))
                        .rounded(px(8.0))
                        .bg(p.well)
                        .border_1()
                        .border_color(p.hairline)
                        .font_family(MONO_FONT)
                        .text_size(px(11.0))
                        .line_height(px(16.5))
                        .text_color(p.text_secondary)
                        .child(snippet_display),
                ),
        )
        // One-line STDIO server/discover verification command
        .child(
            div()
                .px(px(12.0))
                .py(px(9.0))
                .rounded(px(9.0))
                .bg(p.surface_elevated)
                .border_1()
                .border_color(p.hairline)
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_semibold()
                                .text_color(p.text_muted)
                                .child("Verify connection"),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(10.8))
                                .text_color(p.text_secondary)
                                .truncate()
                                .child(verify_display),
                        ),
                )
                .child(on_activate(
                    subtle_button("set-mcp-copy-verify", p)
                        .py(px(4.0))
                        .child(if copied_is("set-mcp-copy-verify") {
                            "Copied"
                        } else {
                            "Copy Verify"
                        }),
                    cx,
                    move |this, _w, cx| {
                        this.copy_text_with_feedback(
                            "set-mcp-copy-verify",
                            verify_cmd.clone(),
                            cx,
                        );
                    },
                )),
        )
}

fn render_harness_status_row(status: &HarnessStatus, p: Palette) -> Div {
    let (badge_label, badge_dot) = if status.symlink_blocked {
        ("Symlink Blocked", p.dot_amber)
    } else if status.read_limit_exceeded {
        ("Too Large", p.dot_amber)
    } else if status.mcp_registered && status.skill_installed {
        ("Connected", p.dot_green)
    } else if status.mcp_registered || status.skill_installed {
        ("Partial", p.dot_blue)
    } else if status.config_present {
        ("Not Registered", p.dot_amber)
    } else {
        ("Not Found", p.text_muted)
    };

    div()
        .px(px(10.0))
        .py(px(7.5))
        .rounded(px(8.0))
        .bg(p.surface_elevated)
        .border_1()
        .border_color(p.hairline)
        .h_flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_flex()
                .items_center()
                .gap(px(8.0))
                .child(icon_svg(status.kind.icon_path(), 14.0, p.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_medium()
                                .text_color(p.text)
                                .truncate()
                                .child(status.kind.label()),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(format!(
                                    "{} \u{00b7} {}",
                                    status.detail,
                                    status.kind.skill_dir_hint()
                                )),
                        ),
                ),
        )
        .child(quiet_dot_badge(badge_label, badge_dot, p))
}

fn api_key_row(
    provider: vh_core::api_keys::Provider,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let (label, id) = match provider {
        vh_core::api_keys::Provider::Pexels => ("Pexels", "save-pexels-key"),
        vh_core::api_keys::Provider::Veo if VEO_SHUT_DOWN.is_some() => {
            ("Google Veo (paid call switched off)", "save-veo-key")
        }
        vh_core::api_keys::Provider::Veo => ("Google Veo", "save-veo-key"),
    };
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .text_size(px(12.0))
        .text_color(p.text)
        .child(format!("{label}   {}", provider.status()))
        .child(on_activate(
            subtle_button(id, p).child("Paste and save key"),
            cx,
            move |this, _, cx| {
                let message = match cx.read_from_clipboard().and_then(|item| item.text()) {
                    Some(key) if provider.save(&key, this.vault.root()).is_ok() => {
                        "Key saved locally. Environment variables take priority."
                    }
                    _ => "Could not save key. Copy just the key and check config permissions.",
                };
                this.show_notice(message);
                cx.notify();
            },
        ))
}

fn readiness_order(pillars: &[PillarCheck]) -> Vec<usize> {
    let mut indices: Vec<_> = (0..pillars.len()).collect();
    indices.sort_by_key(|&i| {
        let check = &pillars[i];
        (check.ok && !check.checking, check.checking)
    });
    indices
}

fn doctor_row(
    pillar: &PillarCheck,
    is_last: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let (badge_label, badge_dot) = if pillar.checking {
        ("Checking...", p.dot_blue)
    } else if pillar.ok {
        ("Ready", p.dot_green)
    } else {
        ("Check", p.dot_amber)
    };
    let should_wrap = !pillar.ok && !pillar.checking;
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .py(px(6.0))
        .when(!is_last, |el| el.border_b_1().border_color(p.hairline))
        .child(
            div()
                .flex_1()
                .v_flex()
                .gap(px(2.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.text)
                        .child(normalize_us_english(&pillar.name)),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(11.0))
                        .text_color(p.text_muted)
                        .when(!should_wrap, Styled::truncate)
                        .child(normalize_us_english(&compact_home_paths(&pillar.detail))),
                )
                .when(!pillar.links.is_empty(), |column| {
                    column.child(div().h_flex().flex_wrap().gap(px(5.0)).children(
                        pillar.links.iter().map(|link| {
                            let url = link.url;
                            on_activate(
                                div()
                                    .id(url)
                                    .focusable()
                                    .tab_stop(true)
                                    .cursor_pointer()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(p.hairline)
                                    .bg(p.surface_subtle)
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .text_size(px(11.0))
                                    .text_color(p.link)
                                    .hover(Styled::underline)
                                    .focus_visible(move |s| s.border_color(p.link).underline())
                                    .tooltip(move |w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(url)
                                            .build(w, cx)
                                    })
                                    .child(link.label),
                                cx,
                                move |this, _, cx| {
                                    if let Err(err) =
                                        crate::views::primitives::open_external_https_url(url)
                                    {
                                        this.show_notice(err);
                                        cx.notify();
                                    }
                                },
                            )
                        }),
                    ))
                }),
        )
        .child(quiet_dot_badge(badge_label, badge_dot, p))
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn w4_advanced_creator_labels() {
        assert_eq!(super::CONNECT_TITLE, "Connect desktop AI apps (MCP stdio)");
        assert!(super::CONFIG_HINT.starts_with("Copyable client config (read-only)"));
        assert_eq!(
            super::CHAT_TOOLS,
            "Give built-in AI chats Studio tools (MCP)"
        );
    }

    use super::*;

    #[::core::prelude::v1::test]
    fn council_readiness() {
        let checks = [true, false, true, false].map(|ok| super::PillarCheck {
            name: String::new(),
            links: &[],
            ok,
            checking: false,
            detail: String::new(),
        });
        assert_eq!(super::readiness_order(&checks), [1, 3, 0, 2]);
    }

    #[::core::prelude::v1::test]
    fn jev_discloses_inactive_switch() {
        assert!(JEV_DESCRIPTION.starts_with("Not active yet"));
    }

    #[::core::prelude::v1::test]
    fn settings_offer_one_effort_for_each_model_family() {
        use ReasoningEffort::{High, Medium, XHigh};
        let models = model_choices(EngineKind::Agy);
        let labels: Vec<_> = models.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Gemini 4 Neon",
                "Gemini 4 Carbon",
                "Gemini 4 Hydrogen",
                "Orchestrator (Neon)",
                "Orchestrator (Carbon)",
                "Orchestrator (Argon)",
                "Claude Opus 5.5",
                "Claude Sonnet 5.5"
            ]
        );
        let mut d = effective_defaults(StudioDefaults::parse(
            r#"{"model":"gemini-4-neon-high","effort":"medium"}"#,
        ));
        assert_eq!(d.model, "gemini-4-neon-medium");
        assert_eq!(efforts(&d), [ReasoningEffort::Low, Medium, High, XHigh]);
        assert!(settings_summary(&d).contains("Gemini 4 Neon, medium effort"));
        d.model = "gemini-pro-orchestrator-neon".into();
        assert_eq!(efforts(&d), [] as [ReasoningEffort; 0]);
        assert!(!settings_summary(&d).contains("effort"));
        d.engine = EngineKind::Claude;
        d.model = default_model_for(d.engine);
        assert!(!efforts(&d).contains(&XHigh));
        d.engine = EngineKind::Codex;
        d.model = default_model_for(d.engine);
        assert!(efforts(&d).contains(&XHigh));
    }

    #[::core::prelude::v1::test]
    fn posix_single_quote_blocks_shell_injection() {
        assert_eq!(posix_single_quote("simple"), "'simple'");
        assert_eq!(
            posix_single_quote("/home/user/Clipnic Studio/clipnic"),
            "'/home/user/Clipnic Studio/clipnic'"
        );
        assert_eq!(
            posix_single_quote("bad'quote$(whoami)`id`;rm -rf /"),
            "'bad'\\''quote$(whoami)`id`;rm -rf /'"
        );
    }

    #[::core::prelude::v1::test]
    fn stdio_mcp_snippets_carry_caller_provider_and_stdio_discover() {
        let vh_bin = Path::new("/opt/my studio/bin/clipnic");
        let vault = Path::new("/home/editor/Clipnic Studio/studio-vault");
        let sn = build_connect_agent_snippets(vh_bin, vault);

        assert!(sn.claude_cli.contains("CLIPNIC_CALLER_PROVIDER=claude"));
        assert!(sn.claude_cli.contains("'/opt/my studio/bin/clipnic'"));
        assert!(
            sn.claude_cli
                .contains("'/home/editor/Clipnic Studio/studio-vault'")
        );

        assert!(sn.codex_cli.contains("CLIPNIC_CALLER_PROVIDER=codex"));
        assert!(sn.codex_cli.contains("--env CLIPNIC_CALLER_PROVIDER=codex"));
        assert!(sn.codex_toml.contains("[mcp_servers.\"clipnic\"]"));
        assert!(
            sn.codex_toml
                .contains("CLIPNIC_CALLER_PROVIDER = \"codex\"")
        );

        assert!(sn.agy_json.contains("\"CLIPNIC_CALLER_PROVIDER\": \"agy\""));
        assert!(!sn.agy_json.contains("agy mcp add"));
        assert!(!sn.claude_cli.contains("agy mcp add"));
        assert!(!sn.codex_cli.contains("agy mcp add"));
        assert_eq!(HarnessKind::Agy.config_hint(), "~/.gemini/config/mcp_config.json");
        assert_eq!(
            HarnessKind::Agy.skill_dir_hint(),
            "~/.gemini/config/skills/clipnic/"
        );
        assert!(
            sn.claude_json
                .contains("\"CLIPNIC_CALLER_PROVIDER\": \"claude\"")
        );

        assert!(sn.stdio_verify.contains("\"method\":\"server/discover\""));
        assert!(sn.stdio_verify.contains("mcp --transport stdio --vault"));
        assert!(
            sn.install_skill_dry_run_cli
                .contains("'/opt/my studio/bin/clipnic'")
        );
        assert!(
            sn.install_skill_dry_run_cli
                .contains("--vault '/home/editor/Clipnic Studio/studio-vault'")
        );
        assert!(sn.install_skill_dry_run_cli.contains("--dry-run"));

        let compact = compact_command_display(&sn.claude_cli, vh_bin);
        assert!(compact.contains(" -- clipnic mcp --transport stdio"));
        assert!(!compact.contains("/opt/my studio/bin/clipnic"));
        assert_eq!(STUDIO_SKILL_INSTALL_PREVIEW, "clipnic install --target all");
    }

    #[::core::prelude::v1::test]
    fn read_only_harness_probe_detects_configs_and_never_mutates_disk() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path();

        let claude_cfg = home.join(".claude.json");
        let claude_raw = r#"{"mcpServers":{"clipnic":{"command":"clipnic","args":["mcp"]}}}"#;
        fs::write(&claude_cfg, claude_raw).expect("write claude json");
        let claude_skill = home.join(".claude/skills/clipnic");
        fs::create_dir_all(&claude_skill).expect("create claude skill dir");
        fs::write(claude_skill.join("SKILL.md"), "# Studio Skill\n").expect("write skill");

        let codex_dir = home.join(".codex");
        fs::create_dir_all(&codex_dir).expect("create codex dir");
        let codex_cfg = codex_dir.join("config.toml");
        let codex_raw = "[mcp_servers.\"clipnic\"]\ncommand = \"clipnic\"\n";
        fs::write(&codex_cfg, codex_raw).expect("write codex toml");
        let codex_skill = home.join(".agents/skills/clipnic");
        fs::create_dir_all(&codex_skill).expect("create codex skill dir");
        fs::write(codex_skill.join("SKILL.md"), "# Studio Skill\n").expect("write codex skill");

        let agy_dir = home.join(".gemini/config");
        fs::create_dir_all(&agy_dir).expect("create agy dir");
        let agy_cfg = agy_dir.join("mcp_config.json");
        let agy_raw = r#"{"mcpServers":{"other-server":{"command":"python3"}}}"#;
        fs::write(&agy_cfg, agy_raw).expect("write agy json");
        let agy_skill = home.join(".gemini/config/skills/clipnic");
        fs::create_dir_all(&agy_skill).expect("create agy skill dir");
        fs::write(agy_skill.join("SKILL.md"), "# Studio Skill\n").expect("write agy skill");

        let claude_before = fs::read(&claude_cfg).expect("read claude");
        let codex_before = fs::read(&codex_cfg).expect("read codex");
        let agy_before = fs::read(&agy_cfg).expect("read agy");

        let statuses = probe_harness_statuses_in(home);
        assert_eq!(statuses.len(), 3);

        let claude = statuses
            .iter()
            .find(|s| s.kind == HarnessKind::Claude)
            .expect("claude status");
        assert!(claude.config_present);
        assert!(claude.mcp_registered);
        assert!(claude.skill_installed);
        assert!(!claude.symlink_blocked);

        let codex = statuses
            .iter()
            .find(|s| s.kind == HarnessKind::Codex)
            .expect("codex status");
        assert!(codex.config_present);
        assert!(codex.mcp_registered);
        assert!(codex.skill_installed);

        let agy = statuses
            .iter()
            .find(|s| s.kind == HarnessKind::Agy)
            .expect("agy status");
        assert!(agy.config_present);
        assert!(!agy.mcp_registered);
        assert!(agy.skill_installed);

        // Verify zero mutation of user config files.
        assert_eq!(fs::read(&claude_cfg).expect("re-read claude"), claude_before);
        assert_eq!(fs::read(&codex_cfg).expect("re-read codex"), codex_before);
        assert_eq!(fs::read(&agy_cfg).expect("re-read agy"), agy_before);
    }

    #[cfg(unix)]
    #[::core::prelude::v1::test]
    fn read_only_harness_probe_blocks_symlinks() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path();
        let target = home.join("real.json");
        fs::write(&target, r#"{"mcpServers":{"clipnic":{}}}"#).expect("write target");
        std::os::unix::fs::symlink(&target, home.join(".claude.json")).expect("symlink");

        let statuses = probe_harness_statuses_in(home);
        let claude = statuses
            .iter()
            .find(|s| s.kind == HarnessKind::Claude)
            .expect("claude");
        assert!(claude.symlink_blocked);
        assert!(!claude.mcp_registered);
    }

    #[::core::prelude::v1::test]
    fn w11_empty_skill_dir_is_not_reported_as_installed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path();
        let empty_skill_dir = home.join(".claude/skills/clipnic");
        fs::create_dir_all(&empty_skill_dir).expect("mkdir empty skill dir");

        let statuses = probe_harness_statuses_in(home);
        let claude = statuses
            .iter()
            .find(|s| s.kind == HarnessKind::Claude)
            .expect("claude");
        assert!(
            !claude.skill_installed,
            "empty skill directory without SKILL.md must not report installed"
        );

        // Zero-byte SKILL.md must also not report installed.
        fs::write(empty_skill_dir.join("SKILL.md"), b"").expect("write empty SKILL.md");
        let statuses_zero = probe_harness_statuses_in(home);
        let claude_zero = statuses_zero
            .iter()
            .find(|s| s.kind == HarnessKind::Claude)
            .expect("claude");
        assert!(!claude_zero.skill_installed);

        // Non-empty SKILL.md reports installed.
        fs::write(empty_skill_dir.join("SKILL.md"), "# Clipnic\n").expect("write SKILL.md");
        let statuses_ok = probe_harness_statuses_in(home);
        let claude_ok = statuses_ok
            .iter()
            .find(|s| s.kind == HarnessKind::Claude)
            .expect("claude");
        assert!(claude_ok.skill_installed);
    }

    #[::core::prelude::v1::test]
    fn w11_toml_detector_handles_comments_dotted_keys_and_multiline_strings() {
        for id in ["video-hub-pro", "video_hub_pro", "clipnic"] {
            assert!(toml_has_vhp_mcp_server(&format!("[mcp_servers.{id}]")));
            assert!(json_has_vhp_mcp_server(
                &serde_json::json!({"mcpServers":{(id):{}}}).to_string()
            ));
        }
        assert!(toml_has_vhp_mcp_server(
            "[mcp_servers.\"clipnic\"] # inline comment\ncommand = \"clipnic\"\n"
        ));
        assert!(toml_has_vhp_mcp_server(
            "mcp_servers.\"clipnic\".command = \"clipnic\"\n"
        ));
        assert!(toml_has_vhp_mcp_server(
            "[mcp_servers.\"clipnic\".env]\nCLIPNIC_CALLER_PROVIDER = \"codex\"\n"
        ));
        assert!(toml_has_vhp_mcp_server(
            "[mcp_servers]\n\"clipnic\" = { command = \"clipnic\" }\n"
        ));
        // Must NOT false-positive on text inside multiline basic or literal strings or comments.
        assert!(!toml_has_vhp_mcp_server(
            "note = \"\"\"\n[mcp_servers.\"clipnic\"]\ncommand = \"clipnic\"\n\"\"\"\n"
        ));
        assert!(!toml_has_vhp_mcp_server(
            "note = '''\n[mcp_servers.\"clipnic\"]\n'''\n"
        ));
        assert!(!toml_has_vhp_mcp_server("# [mcp_servers.\"clipnic\"]\n"));
    }

    #[::core::prelude::v1::test]
    fn w11_oversized_config_reports_read_limit_warning_instead_of_silent_not_registered() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path();
        let big = vec![b' '; (MAX_HARNESS_CONFIG_BYTES as usize) + 64];
        fs::write(home.join(".claude.json"), &big).expect("write oversized config");

        let statuses = probe_harness_statuses_in(home);
        let claude = statuses
            .iter()
            .find(|s| s.kind == HarnessKind::Claude)
            .expect("claude");
        assert!(claude.read_limit_exceeded);
        assert!(claude.detail.contains("read limit"));
        assert!(!claude.mcp_registered);
    }

    #[::core::prelude::v1::test]
    fn w11_probe_prefers_vh_install_home_before_home() {
        assert_eq!(
            resolve_harness_home_from(
                Some(std::ffi::OsString::from("/custom/vh-home")),
                Some(std::ffi::OsString::from("/real/home")),
            ),
            Some(PathBuf::from("/custom/vh-home"))
        );
        assert_eq!(
            resolve_harness_home_from(
                Some(std::ffi::OsString::new()),
                Some(std::ffi::OsString::from("/real/home")),
            ),
            Some(PathBuf::from("/real/home"))
        );
        assert_eq!(resolve_harness_home_from(None, None), None);
    }

    #[::core::prelude::v1::test]
    fn w11_displayed_snippets_keep_real_vault_path_without_tilde() {
        let home = std::env::var_os("HOME")
            .map_or_else(|| PathBuf::from("/home/editor"), PathBuf::from);
        let vault = home.join("studio-vault");
        let vh_bin = Path::new("/opt/clipnic/clipnic");
        let sn = build_connect_agent_snippets(vh_bin, &vault);
        let vault_str = vault.to_string_lossy();

        let cli_disp = compact_command_display(&sn.claude_cli, vh_bin);
        let json_disp = compact_command_display(&sn.claude_json, vh_bin);
        let toml_disp = compact_command_display(&sn.codex_toml, vh_bin);

        assert!(cli_disp.contains(vault_str.as_ref()), "cli={cli_disp}");
        assert!(!cli_disp.contains("'~/"), "POSIX single-quoted ~ never expands: {cli_disp}");
        assert!(json_disp.contains(vault_str.as_ref()), "json={json_disp}");
        assert!(!json_disp.contains("\"~/"), "JSON ~ never expands: {json_disp}");
        assert!(toml_disp.contains(vault_str.as_ref()), "toml={toml_disp}");
        assert!(!toml_disp.contains("\"~/"), "TOML ~ never expands: {toml_disp}");
    }

    #[::core::prelude::v1::test]
    fn p1_and_p3_composer_trigger_and_settings_summary_stay_consistent() {
        // Default Antigravity Neon Medium: no duplicate effort in composer trigger.
        let d = effective_defaults(StudioDefaults::default());
        assert_eq!(
            composer_model_trigger_label(d.engine, &d.model, d.effort),
            "Gemini 4 Neon \u{00b7} Medium"
        );
        // Antigravity XHigh uses "Highest" (not XHigh).
        assert_eq!(
            composer_model_trigger_label(
                EngineKind::Agy,
                "gemini-4-neon-xhigh",
                ReasoningEffort::XHigh
            ),
            "Gemini 4 Neon \u{00b7} Highest"
        );
        // Orchestrator (Neon) has no effort options, omits effort from trigger, and keeps engine in summary.
        assert_eq!(
            supported_efforts(EngineKind::Agy, "gemini-pro-orchestrator-neon"),
            [] as [ReasoningEffort; 0]
        );
        assert_eq!(
            composer_model_trigger_label(
                EngineKind::Agy,
                "gemini-pro-orchestrator-neon",
                ReasoningEffort::Medium
            ),
            "Orchestrator (Neon)"
        );
        let orchestrator = StudioDefaults {
            engine: EngineKind::Agy,
            model: "gemini-pro-orchestrator-neon".to_owned(),
            mode: ExecutionMode::Auto,
            ..StudioDefaults::default()
        };
        assert_eq!(
            settings_summary(&orchestrator),
            "Uses Antigravity, Orchestrator (Neon), auto"
        );
        // Claude filters out XHigh.
        assert_eq!(
            supported_efforts(EngineKind::Claude, "claude-sonnet-5-5"),
            vec![
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn b3_effective_defaults_clamps_invalid_pairs_on_every_engine() {
        let claude_from_xhigh = effective_defaults(StudioDefaults {
            engine: EngineKind::Claude,
            model: "nonexistent-model".to_owned(),
            effort: ReasoningEffort::XHigh,
            ..StudioDefaults::default()
        });
        assert_eq!(claude_from_xhigh.model, default_model_for(EngineKind::Claude));
        assert_eq!(claude_from_xhigh.effort, ReasoningEffort::High);

        let agy_from_low = effective_defaults(StudioDefaults {
            engine: EngineKind::Agy,
            model: default_model_for(EngineKind::Agy),
            effort: ReasoningEffort::Low,
            ..StudioDefaults::default()
        });
        assert_eq!(agy_from_low.model, "gemini-4-neon-low");
        assert_eq!(agy_from_low.effort, ReasoningEffort::Low);
    }
}

#[cfg(test)]
mod gpui_tests {
    use super::start_harness_probe;
    use crate::defaults::StudioDefaults;
    use crate::state::StudioApp;
    use gpui_kit::gpui;
    use std::fs;
    use vh_core::{EngineKind, ExecutionMode, ReasoningEffort};

    #[gpui::test]
    fn u4_recheck_in_flight_guard_blocks_overlapping_probes_and_b2_keeps_active_draft(
        cx: &mut gpui::TestAppContext,
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_studio_theme(true, None, cx);
        });
        let vault = vh_vault::StudioVault::new(tmp.path().to_path_buf());
        let bus = std::sync::Arc::new(vh_mcp::StudioEventBus::new());
        let (view, win) = cx.add_window_view(|window, cx| StudioApp::new(vault, bus, window, cx));

        // U4: While probe_in_flight is true, a second start_harness_probe is rejected.
        let (first_started, second_started) = view.update_in(win, |app, _, cx| {
            let first = start_harness_probe(app, cx);
            let second = start_harness_probe(app, cx);
            (first, second)
        });
        assert!(first_started, "first harness probe should start");
        assert!(
            !second_started,
            "overlapping harness probe must be blocked while in flight"
        );
        win.run_until_parked();
        assert!(
            !view.read_with(win, |app, _| app.connect_agent.probe_in_flight),
            "probe_in_flight must settle to false after background task completes"
        );

        // B2: When draft is non-empty, start_new_conversation preserves the one-off override;
        // once cleared, it resets back to Settings defaults.
        view.update_in(win, |app, window, cx| {
            app.set_studio_defaults(StudioDefaults {
                engine: EngineKind::Agy,
                model: "gemini-4-neon-medium".to_owned(),
                effort: ReasoningEffort::Medium,
                mode: ExecutionMode::Auto,
                ..StudioDefaults::default()
            });
            app.new_conv_engine = EngineKind::Claude;
            app.new_conv_mode = ExecutionMode::Edit;
            app.new_conv_input.update(cx, |st, cx| {
                st.set_value("Work-in-progress draft".to_owned(), window, cx);
            });
            app.start_new_conversation(window, cx);
            assert_eq!(app.new_conv_engine, EngineKind::Claude);
            assert_eq!(app.new_conv_mode, ExecutionMode::Edit);

            app.new_conv_input.update(cx, |st, cx| {
                st.set_value(String::new(), window, cx);
            });
            app.start_new_conversation(window, cx);
            assert_eq!(app.new_conv_engine, EngineKind::Agy);
            assert_eq!(app.new_conv_mode, ExecutionMode::Auto);
        });
    }

    #[cfg(unix)]
    #[gpui::test]
    fn u3_malformed_install_json_fails_cleanly_and_clears_in_flight_flag(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::os::unix::fs::PermissionsExt as _;

        let tmp = tempfile::tempdir().expect("tempdir");
        let bad_vh = tmp.path().join("vh-bad-json");
        fs::write(&bad_vh, "#!/bin/sh\necho 'not-valid-json'\nexit 0\n").expect("write script");
        fs::set_permissions(&bad_vh, fs::Permissions::from_mode(0o755)).expect("chmod 755");

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_studio_theme(true, None, cx);
        });
        let vault = vh_vault::StudioVault::new(tmp.path().join("vault"));
        let bus = std::sync::Arc::new(vh_mcp::StudioEventBus::new());
        let (view, win) =
            cx.add_window_view(|window, cx| StudioApp::new(vault.clone(), bus, window, cx));

        view.update_in(win, |app, _, _| {
            app.skill_install_in_flight = true;
            app.jobs.spawn_install_studio_skill(vault.clone(), bad_vh);
        });

        let start = std::time::Instant::now();
        let mut settled = false;
        while start.elapsed() < std::time::Duration::from_secs(5) {
            let (in_flight, notice) = view.update_in(win, |app, _, _| {
                app.tick_background();
                (app.skill_install_in_flight, app.status_notice.clone())
            });
            if !in_flight {
                assert!(
                    notice.as_deref().is_some_and(|n| n.contains("failed")),
                    "malformed JSON must report a clean failure notice, got: {notice:?}"
                );
                settled = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            settled,
            "skill_install_in_flight must clear after malformed JSON failure"
        );
    }
}
