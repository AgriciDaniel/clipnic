//! Read-only static MCP 2.0 (2026-07-28) compliance and security auditor.
//!
//! Full Rust port of the 18 static MCP 2.0 rules (`MCP2-STATELESS-001` through
//! `MCP2-STATELESS-018`) using pure Rust non-backtracking matchers (zero `ReDoS`),
//! comment stripping preserving 1-based line numbers, and `O_NOFOLLOW | O_NONBLOCK`
//! + `S_ISREG` bounded reads.

#[cfg(test)]
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::Read as _;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use clap::Args;
use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_FILES: usize = 500;
pub const DEFAULT_MAX_FILE_BYTES: usize = 524_288;
pub const DEFAULT_MAX_TOTAL_BYTES: usize = 10_485_760;
pub const DEFAULT_MAX_DEPTH: usize = 12;
pub const DEFAULT_MAX_SCAN_SECS: u64 = 5;
pub const DEFAULT_MAX_FINDINGS: usize = 200;

const SCANNABLE_EXTS: &[&str] = &[
    "ts", "tsx", "js", "mjs", "cjs", "py", "rs", "json", "toml", "yaml", "yml",
];

const CODE_DISCOVER_EXTS: &[&str] = &["ts", "tsx", "js", "mjs", "cjs", "py", "rs"];

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "__pycache__",
    ".venv",
    "venv",
    "dist",
    "build",
    ".next",
    "target",
    "tests",
    "__tests__",
    "fixtures",
    "testdata",
];

const DENIED_PATH_SEGMENTS: &[&str] = &[".ssh", ".gnupg", ".aws", ".git", ".env", "Keys"];

const REGEX_PREV_KEYWORDS: &[&str] = &[
    "return", "case", "throw", "in", "of", "typeof", "void", "delete", "new", "yield", "await",
    "else",
];

#[derive(Debug, Args)]
pub struct AuditMcpArgs {
    /// Target file or repository directory to inspect strictly read-only.
    #[arg(long)]
    pub target: PathBuf,

    /// Exit with code 1 if any CRITICAL finding (or truncation) is detected.
    #[arg(long = "fail-on-critical")]
    pub fail_on_critical: bool,

    /// Exit with code 1 if any CRITICAL or HIGH finding (or truncation) is detected.
    #[arg(long = "fail-on-high")]
    pub fail_on_high: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditFinding {
    pub rule_id: String,
    pub severity: String,
    pub file: String,
    pub line: usize,
    pub message: String,
    pub remediation: String,
    pub spec_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditSummary {
    pub critical: usize,
    pub high: usize,
    pub medium: usize,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    pub schema: String,
    pub target: String,
    pub spec_baseline: String,
    pub files_scanned: usize,
    pub total_findings: usize,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncation_reason: Option<String>,
    pub findings: Vec<AuditFinding>,
    pub summary: AuditSummary,
}

#[derive(Debug, Clone)]
pub struct AuditLimits {
    pub max_files: usize,
    pub max_file_bytes: usize,
    pub max_total_bytes: usize,
    pub max_depth: usize,
    pub timeout: Duration,
    pub max_findings: usize,
}

impl Default for AuditLimits {
    fn default() -> Self {
        Self {
            max_files: DEFAULT_MAX_FILES,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
            max_depth: DEFAULT_MAX_DEPTH,
            timeout: Duration::from_secs(DEFAULT_MAX_SCAN_SECS),
            max_findings: DEFAULT_MAX_FINDINGS,
        }
    }
}

struct RuleMeta {
    rule_id: &'static str,
    severity: &'static str,
    message: &'static str,
    remediation: &'static str,
    spec_ref: &'static str,
}

const RULE_METAS: [RuleMeta; 17] = [
    RuleMeta {
        rule_id: "MCP2-STATELESS-001",
        severity: "CRITICAL",
        message: "Stateful Mcp-Session-Id session header detected (removed in 2026-07-28 stateless core).",
        remediation: "Remove session affinity; migrate multi-step continuity to signed requestState tokens (SEP-2567) or io.modelcontextprotocol/tasks.",
        spec_ref: "MCP 2026-07-28 / SEP-2575 / SEP-2567",
    },
    RuleMeta {
        rule_id: "MCP2-STATELESS-002",
        severity: "HIGH",
        message: "Stateful initialize/initialized handshake coupling detected.",
        remediation: "Serve mandatory stateless server/discover and parse per-request _meta and MCP-Protocol-Version headers.",
        spec_ref: "MCP 2026-07-28 Architecture / SEP-2575",
    },
    RuleMeta {
        rule_id: "MCP2-TRANSPORT-003",
        severity: "HIGH",
        message: "Deprecated legacy HTTP+SSE transport detected (12-month deprecation window).",
        remediation: "Migrate remote servers to stateless Streamable HTTP (/mcp) with Mcp-Method and Mcp-Name routing support.",
        spec_ref: "MCP 2026-07-28 Transports",
    },
    RuleMeta {
        rule_id: "MCP2-DEPRECATION-004",
        severity: "HIGH",
        message: "Deprecated server-to-client Sampling primitive detected (SEP-2577).",
        remediation: "Call LLM provider APIs directly from the server with server-managed credentials and spend caps.",
        spec_ref: "SEP-2577 (12-month deprecation)",
    },
    RuleMeta {
        rule_id: "MCP2-DEPRECATION-005",
        severity: "MEDIUM",
        message: "Deprecated client Roots primitive detected (SEP-2577).",
        remediation: "Replace ambient client Roots with explicit per-request path or resource URI parameters validated server-side.",
        spec_ref: "SEP-2577 (12-month deprecation)",
    },
    RuleMeta {
        rule_id: "MCP2-TS-SDK-006",
        severity: "HIGH",
        message: "Monolithic v1 @modelcontextprotocol/sdk import detected.",
        remediation: "Run official TypeScript v2 codemod and split imports into @modelcontextprotocol/{core,server,client,node,express}.",
        spec_ref: "TypeScript SDK v2 Migration Guide",
    },
    RuleMeta {
        rule_id: "MCP2-TS-SDK-007",
        severity: "MEDIUM",
        message: "Legacy v1 nested structuredContent.result access detected.",
        remediation: "Read structuredContent directly; TypeScript SDK v2 no longer wraps z.object(...).meta({ id }) output in { result }.",
        spec_ref: "TypeScript SDK v2 Breaking Changes",
    },
    RuleMeta {
        rule_id: "MCP2-PY-SDK-008",
        severity: "MEDIUM",
        message: "Legacy Python v1 FastMCP server pattern detected.",
        remediation: "Migrate to Python SDK v2 MCPServer (or pin mcp>=1.27,<2 while completing None-safe _meta/params and primitive param updates).",
        spec_ref: "Python SDK v2 Migration Guide",
    },
    RuleMeta {
        rule_id: "MCP2-SEC-009",
        severity: "CRITICAL",
        message: "Sensitive secret or credential field detected inside Form-mode elicitation requestedSchema.",
        remediation: "Form-mode elicitation strictly forbids secrets. Switch to out-of-band URL Mode (UrlElicitationRequiredException) or OAuth 2.1.",
        spec_ref: "MCP 2026-07-28 Elicitation Security",
    },
    RuleMeta {
        rule_id: "MCP2-SEC-010",
        severity: "CRITICAL",
        message: "Potential OAuth token passthrough detected (forwarding incoming client bearer token upstream).",
        remediation: "Strictly forbid token passthrough. Validate RFC 8707 audience and obtain dedicated backend credentials per downstream trust boundary.",
        spec_ref: "MCP 2026-07-28 Authorization / RFC 8707",
    },
    RuleMeta {
        rule_id: "MCP2-CTX-011",
        severity: "MEDIUM",
        message: "Base64 binary file stuffing detected inside tool payload.",
        remediation: "Use out-of-band upload_required pre-signed HTTPS PUT/multipart uploads and pass compact file_id or resource URI handles.",
        spec_ref: "MCP File Uploads Working Group",
    },
    RuleMeta {
        rule_id: "MCP2-CTX-012",
        severity: "MEDIUM",
        message: "cacheScope: public used alongside tenant/user-scoped tool logic.",
        remediation: "Set cacheScope: private whenever tools/list output varies by user, role, or tenant to prevent cross-tenant cache leaks.",
        spec_ref: "MCP 2026-07-28 Server Tools Caching",
    },
    RuleMeta {
        rule_id: "MCP2-SEC-013",
        severity: "HIGH",
        message: "Auto-approval gated solely on untrusted tool.annotations.readOnlyHint detected.",
        remediation: "ToolAnnotations are advisory hints only. Never auto-approve execution from readOnlyHint unless the server origin is explicitly trusted.",
        spec_ref: "MCP 2026-07-28 ToolAnnotations Security",
    },
    RuleMeta {
        rule_id: "MCP2-DEPRECATION-014",
        severity: "MEDIUM",
        message: "Deprecated core MCP Logging primitive detected (SEP-2577).",
        remediation: "Emit structured JSON telemetry to stderr or OpenTelemetry instead of core MCP logging notifications.",
        spec_ref: "SEP-2577 (12-month deprecation)",
    },
    RuleMeta {
        rule_id: "MCP2-AUTH-015",
        severity: "MEDIUM",
        message: "Deprecated OAuth Dynamic Client Registration (DCR) pattern detected.",
        remediation: "Adopt OAuth Client ID Metadata Documents (CIMD, draft-ietf-oauth-client-id-metadata-document) as default in 2026-07-28.",
        spec_ref: "MCP 2026-07-28 Authorization / CIMD",
    },
    RuleMeta {
        rule_id: "MCP2-PY-SDK-016",
        severity: "MEDIUM",
        message: "Direct ctx.meta.get() or ctx.params.get() call without None guard (Python SDK v2 omits empty dicts).",
        remediation: "Use (ctx.meta or {}).get(...) because Python SDK v2 delivers None instead of {} when _meta or params is empty.",
        spec_ref: "Python SDK v2 Breaking Changes",
    },
    RuleMeta {
        rule_id: "MCP2-STATELESS-017",
        severity: "HIGH",
        message: "Legacy v1 MCP protocolVersion pinned instead of 2026-07-28 stateless baseline.",
        remediation: "Upgrade protocol negotiation to 2026-07-28 (or isolate legacy versions behind an explicit dual-stack gateway).",
        spec_ref: "MCP 2026-07-28 Core Specification",
    },
];

pub fn run_audit_mcp_cli(args: &AuditMcpArgs, global_json: bool) -> i32 {
    let report = match audit_target(&args.target, &AuditLimits::default()) {
        Ok(r) => r,
        Err(err) => {
            if global_json {
                let out = serde_json::json!({ "ok": false, "error": err });
                println!("{out}");
            } else {
                eprintln!("ERROR: {err}");
            }
            return 2;
        }
    };

    if global_json {
        match serde_json::to_string_pretty(&report) {
            Ok(rendered) => println!("{rendered}"),
            Err(err) => {
                eprintln!("ERROR: failed to serialize report: {err}");
                return 2;
            }
        }
    } else {
        let s = &report.summary;
        println!(
            "MCP 2.0 Static Audit ({}) - Target: {}",
            report.spec_baseline, report.target
        );
        println!(
            "Files scanned: {} | Critical: {} | High: {} | Medium: {} | Truncated: {}",
            report.files_scanned, s.critical, s.high, s.medium, report.truncated
        );
        if report.findings.is_empty() && !report.truncated {
            println!(
                "PASS (heuristic): Zero known patterns matched (manual OAuth 2.1, authz, and architecture review still required)."
            );
        }
        for item in &report.findings {
            println!(
                "  [{}] {} ({}:{}): {}",
                item.severity, item.rule_id, item.file, item.line, item.message
            );
            println!("      Fix ({}): {}", item.spec_ref, item.remediation);
        }
    }

    if args.fail_on_high
        && (report.summary.critical > 0 || report.summary.high > 0 || report.truncated)
    {
        return 1;
    }
    if args.fail_on_critical && (report.summary.critical > 0 || report.truncated) {
        return 1;
    }
    0
}

fn expand_tilde(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    if raw == "~"
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home);
    }
    path.to_path_buf()
}

fn has_denied_path_segment(path: &Path) -> bool {
    path.components().any(|c| match c {
        Component::Normal(s) => s
            .to_str()
            .is_some_and(|seg| DENIED_PATH_SEGMENTS.contains(&seg)),
        _ => false,
    })
}

/// Bounded, symlink-safe, FIFO-safe static scanner for MCP 2.0 compliance.
pub fn audit_target(target: &Path, limits: &AuditLimits) -> Result<AuditReport, String> {
    let expanded = expand_tilde(target);
    let lmeta = std::fs::symlink_metadata(&expanded)
        .map_err(|_| "Target path does not exist.".to_owned())?;
    if lmeta.file_type().is_symlink() {
        return Err("Symlink targets are not allowed.".to_owned());
    }
    let resolved = std::fs::canonicalize(&expanded)
        .map_err(|_| "Target path does not exist.".to_owned())?;
    if has_denied_path_segment(&expanded) || has_denied_path_segment(&resolved) {
        return Err("Target path contains a denied sensitive segment.".to_owned());
    }

    let mut ctx = ScanContext {
        resolved_root: resolved.clone(),
        root_is_dir: resolved.is_dir(),
        limits: limits.clone(),
        deadline: Instant::now() + limits.timeout,
        findings: Vec::new(),
        files_scanned: 0,
        total_bytes: 0,
        truncated: false,
        truncation_reason: None,
        first_tools_handler: None,
        saw_server_discover: false,
    };

    if resolved.is_file() {
        let label = resolved
            .file_name()
            .map_or_else(|| "target".to_owned(), |n| n.to_string_lossy().into_owned());
        ctx.scan_file(&resolved, &label);
    } else if resolved.is_dir() {
        ctx.walk_dir(&resolved, 0);
    }

    if let Some((ref file, line)) = ctx.first_tools_handler
        && !ctx.saw_server_discover
    {
        if ctx.findings.len() >= ctx.limits.max_findings {
            ctx.truncated = true;
            if ctx.truncation_reason.is_none() {
                ctx.truncation_reason = Some("max_findings".to_owned());
            }
        } else {
            ctx.findings.push(AuditFinding {
                rule_id: "MCP2-STATELESS-018".to_owned(),
                severity: "HIGH".to_owned(),
                file: file.clone(),
                line,
                message: "Low-level tools/list or tools/call handler detected without stateless server/discover endpoint.".to_owned(),
                remediation: "Expose mandatory 2026-07-28 server/discover returning protocolVersion, serverInfo, capabilities, and extensions.".to_owned(),
                spec_ref: "MCP 2026-07-28 Architecture / SEP-2575".to_owned(),
            });
        }
    }

    let critical = ctx
        .findings
        .iter()
        .filter(|f| f.severity == "CRITICAL")
        .count();
    let high = ctx.findings.iter().filter(|f| f.severity == "HIGH").count();
    let medium = ctx
        .findings
        .iter()
        .filter(|f| f.severity == "MEDIUM")
        .count();

    let target_name = resolved
        .file_name()
        .map_or_else(|| "target".to_owned(), |n| n.to_string_lossy().into_owned());

    Ok(AuditReport {
        schema: "mcp2-brain.static-audit.v1".to_owned(),
        target: target_name,
        spec_baseline: "2026-07-28".to_owned(),
        files_scanned: ctx.files_scanned,
        total_findings: ctx.findings.len(),
        truncated: ctx.truncated,
        truncation_reason: ctx.truncation_reason,
        findings: ctx.findings,
        summary: AuditSummary {
            critical,
            high,
            medium,
            passed: critical == 0 && high == 0 && !ctx.truncated,
        },
    })
}

struct ScanContext {
    resolved_root: PathBuf,
    root_is_dir: bool,
    limits: AuditLimits,
    deadline: Instant,
    findings: Vec<AuditFinding>,
    files_scanned: usize,
    total_bytes: usize,
    truncated: bool,
    truncation_reason: Option<String>,
    first_tools_handler: Option<(String, usize)>,
    saw_server_discover: bool,
}

impl ScanContext {
    fn walk_dir(&mut self, dir: &Path, depth: usize) {
        if self.truncated {
            return;
        }
        if Instant::now() > self.deadline {
            self.truncated = true;
            self.truncation_reason = Some("scan_timeout".to_owned());
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut subdirs: Vec<PathBuf> = Vec::new();
        let mut files: Vec<PathBuf> = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if meta.file_type().is_dir() {
                if depth < self.limits.max_depth
                    && !SKIP_DIRS.contains(&name)
                    && !DENIED_PATH_SEGMENTS.contains(&name)
                {
                    subdirs.push(path);
                }
            } else if meta.file_type().is_file() {
                files.push(path);
            }
        }
        files.sort();
        subdirs.sort();
        for fpath in files {
            if self.truncated {
                return;
            }
            let rel = fpath
                .strip_prefix(&self.resolved_root)
                .map_or_else(|_| fpath.to_string_lossy().into_owned(), |r| {
                    r.to_string_lossy().replace('\\', "/")
                });
            self.scan_file(&fpath, &rel);
        }
        for sub in subdirs {
            if self.truncated {
                return;
            }
            self.walk_dir(&sub, depth + 1);
        }
    }

    fn scan_file(&mut self, fpath: &Path, rel_label: &str) {
        if Instant::now() > self.deadline {
            self.truncated = true;
            self.truncation_reason = Some("scan_timeout".to_owned());
            return;
        }
        if self.files_scanned >= self.limits.max_files {
            self.truncated = true;
            self.truncation_reason = Some("max_files".to_owned());
            return;
        }
        let Ok(lmeta) = std::fs::symlink_metadata(fpath) else {
            return;
        };
        if lmeta.file_type().is_symlink() {
            return;
        }
        let ext = fpath
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !SCANNABLE_EXTS.contains(&ext.as_str()) {
            return;
        }
        let Ok(real_f) = std::fs::canonicalize(fpath) else {
            return;
        };
        if !real_f.starts_with(&self.resolved_root) {
            return;
        }
        if self.root_is_dir
            && let Ok(rel_path) = real_f.strip_prefix(&self.resolved_root)
            && rel_path.components().any(|c| match c {
                Component::Normal(s) => s
                    .to_str()
                    .is_some_and(|seg| DENIED_PATH_SEGMENTS.contains(&seg)),
                _ => false,
            })
        {
            return;
        }

        let Ok(raw_text) = read_regular_file_bounded(&real_f, self.limits.max_file_bytes) else {
            return;
        };
        let byte_len = raw_text.len();
        if self.total_bytes.saturating_add(byte_len) > self.limits.max_total_bytes {
            self.truncated = true;
            self.truncation_reason = Some("max_total_bytes".to_owned());
            return;
        }
        self.total_bytes += byte_len;
        self.files_scanned += 1;

        let scan_text = preprocess_source(&ext, &raw_text);
        let safe_rel = sanitize_rel_path(rel_label);

        if CODE_DISCOVER_EXTS.contains(&ext.as_str()) {
            if has_quoted_literal(&scan_text, "server/discover") {
                self.saw_server_discover = true;
            }
            if self.first_tools_handler.is_none()
                && let Some(pos) = find_first_tools_handler(&scan_text)
            {
                self.first_tools_handler = Some((safe_rel.clone(), line_number_at(&scan_text, pos)));
            }
        }

        let lower = scan_text.to_ascii_lowercase();
        for (rule_idx, meta) in RULE_METAS.iter().enumerate() {
            let offsets = match_rule_offsets(rule_idx, &scan_text, &lower);
            for offset in offsets {
                if self.findings.len() >= self.limits.max_findings {
                    self.truncated = true;
                    self.truncation_reason = Some("max_findings".to_owned());
                    return;
                }
                self.findings.push(AuditFinding {
                    rule_id: meta.rule_id.to_owned(),
                    severity: meta.severity.to_owned(),
                    file: safe_rel.clone(),
                    line: line_number_at(&scan_text, offset),
                    message: meta.message.to_owned(),
                    remediation: meta.remediation.to_owned(),
                    spec_ref: meta.spec_ref.to_owned(),
                });
            }
        }
    }
}

/// Opens a regular leaf file with `O_NOFOLLOW | O_NONBLOCK`, verifies `S_ISREG`,
/// and enforces `max_bytes` strictly.
pub fn read_regular_file_bounded(path: &Path, max_bytes: usize) -> Result<String, String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file: File = opts
        .open(path)
        .map_err(|_| "failed to open regular file".to_owned())?;
    let meta = file
        .metadata()
        .map_err(|_| "failed to fstat file".to_owned())?;
    if !meta.file_type().is_file() {
        return Err("not a regular file".to_owned());
    }
    let cap = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if meta.len() > cap {
        return Err("file exceeds maximum allowed size".to_owned());
    }
    let mut buf = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|_| "failed to read file".to_owned())?;
    if buf.len() > max_bytes {
        return Err("file exceeds maximum allowed size".to_owned());
    }
    let text = String::from_utf8_lossy(&buf);
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

fn sanitize_rel_path(rel: &str) -> String {
    rel.chars()
        .filter(|&c| !c.is_control())
        .take(260)
        .collect()
}

fn line_number_at(text: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(text.len());
    text.as_bytes()[..clamped]
        .iter()
        .fold(1usize, |acc, &b| acc + usize::from(b == b'\n'))
}

fn preprocess_source(ext: &str, text: &str) -> String {
    match ext {
        "ts" | "tsx" | "js" | "mjs" | "cjs" => strip_js_ts_comments(text),
        "rs" => strip_rust_comments(text),
        "py" => strip_python_comments_and_docstrings(text),
        "yaml" | "yml" | "toml" => strip_yaml_toml_comments(text),
        _ => text.to_owned(),
    }
}

fn blank_preserving_newlines(segment: &str) -> String {
    segment
        .chars()
        .map(|c| if c == '\n' { '\n' } else { ' ' })
        .collect()
}

pub fn strip_js_ts_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut in_quote: Option<char> = None;
    let mut in_regex = false;
    let mut in_regex_class = false;
    let mut tpl_brace_stack: Vec<usize> = Vec::new();
    let mut last_sig_char: Option<char> = None;
    let mut last_word = String::new();

    let can_start_regex = |last_sig: Option<char>, word: &str| -> bool {
        let Some(c) = last_sig else {
            return true;
        };
        if "([{:;,=!?&|+-*%^~<>".contains(c) {
            return true;
        }
        REGEX_PREV_KEYWORDS.contains(&word)
    };

    while i < n {
        let ch = chars[i];
        let nxt = chars.get(i + 1).copied();

        if in_regex {
            out.push(ch);
            if ch == '\\'
                && let Some(nc) = nxt
            {
                out.push(nc);
                i += 2;
                continue;
            }
            match ch {
                '[' => in_regex_class = true,
                ']' => in_regex_class = false,
                '/' if !in_regex_class => {
                    in_regex = false;
                    last_sig_char = Some('/');
                    last_word.clear();
                }
                '\n' => {
                    in_regex = false;
                    in_regex_class = false;
                }
                _ => {}
            }
            i += 1;
            continue;
        }

        if let Some(q) = in_quote {
            out.push(ch);
            if ch == '\\'
                && let Some(nc) = nxt
            {
                out.push(nc);
                i += 2;
                continue;
            }
            if q == '`' && ch == '$' && nxt == Some('{') {
                out.push('{');
                tpl_brace_stack.push(1);
                in_quote = None;
                last_sig_char = Some('{');
                last_word.clear();
                i += 2;
                continue;
            }
            if ch == q {
                in_quote = None;
                last_sig_char = Some(ch);
                last_word.clear();
            }
            i += 1;
            continue;
        }

        if ch == '/' && nxt == Some('/') {
            while i < n && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if ch == '/' && nxt == Some('*') {
            out.push(' ');
            out.push(' ');
            i += 2;
            while i < n {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    out.push(' ');
                    out.push(' ');
                    i += 2;
                    break;
                }
                if chars[i] == '\n' {
                    out.push('\n');
                } else {
                    out.push(' ');
                }
                i += 1;
            }
            continue;
        }
        if ch == '/' && can_start_regex(last_sig_char, &last_word) {
            let is_jsx_close = last_sig_char == Some('<')
                && nxt.is_some_and(|nc| nc.is_alphabetic() || matches!(nc, '_' | '$' | '>'));
            if !is_jsx_close {
                in_regex = true;
                in_regex_class = false;
                out.push(ch);
                i += 1;
                continue;
            }
        }
        if matches!(ch, '\'' | '"' | '`') {
            in_quote = Some(ch);
            out.push(ch);
            i += 1;
            continue;
        }

        if let Some(depth) = tpl_brace_stack.last_mut() {
            if ch == '{' {
                *depth += 1;
            } else if ch == '}' {
                *depth -= 1;
                if *depth == 0 {
                    tpl_brace_stack.pop();
                    in_quote = Some('`');
                    out.push(ch);
                    i += 1;
                    continue;
                }
            }
        }

        out.push(ch);
        if ch.is_alphanumeric() || ch == '_' {
            if last_sig_char.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                last_word.push(ch);
            } else {
                last_word.clear();
                last_word.push(ch);
            }
            last_sig_char = Some(ch);
        } else if !ch.is_whitespace() {
            last_sig_char = Some(ch);
            last_word.clear();
        }
        i += 1;
    }
    out
}

pub fn strip_rust_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;

    while i < n {
        let ch = chars[i];
        let nxt = chars.get(i + 1).copied();

        // Raw string literal: r#"..."# or br#"..."#
        if (ch == 'r' || (ch == 'b' && nxt == Some('r')))
            && let Some((end_idx, slice)) = try_consume_rust_raw_string(&chars, i)
        {
            out.push_str(&slice);
            i = end_idx;
            continue;
        }

        // Character or byte literal ('x', '\n', '\'', '"', b'"', '\x22', '\u{...}').
        // Lifetimes such as 'a or 'static are not followed by a closing quote and
        // fall through without consuming.
        if ch == '\''
            && let Some((end_idx, slice)) = try_consume_rust_char_literal(&chars, i)
        {
            out.push_str(&slice);
            i = end_idx;
            continue;
        }

        // Standard double-quoted string
        if ch == '"' {
            out.push(ch);
            i += 1;
            while i < n {
                let c = chars[i];
                out.push(c);
                if c == '\\' && i + 1 < n {
                    out.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                i += 1;
                if c == '"' {
                    break;
                }
            }
            continue;
        }

        // Line comment
        if ch == '/' && nxt == Some('/') {
            while i < n && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }

        // Nested block comment /* ... */
        if ch == '/' && nxt == Some('*') {
            let mut depth = 1usize;
            out.push(' ');
            out.push(' ');
            i += 2;
            while i < n && depth > 0 {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push(' ');
                    out.push(' ');
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push(' ');
                    out.push(' ');
                    i += 2;
                } else {
                    if chars[i] == '\n' {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                    i += 1;
                }
            }
            continue;
        }

        out.push(ch);
        i += 1;
    }
    out
}

fn try_consume_rust_char_literal(chars: &[char], start: usize) -> Option<(usize, String)> {
    let n = chars.len();
    if chars.get(start) != Some(&'\'') {
        return None;
    }
    let first = *chars.get(start + 1)?;
    if first == '\\' {
        let esc = *chars.get(start + 2)?;
        if esc == 'x' {
            if chars.get(start + 3).is_some_and(char::is_ascii_hexdigit)
                && chars.get(start + 4).is_some_and(char::is_ascii_hexdigit)
                && chars.get(start + 5) == Some(&'\'')
            {
                let end = start + 6;
                return Some((end, chars[start..end].iter().collect()));
            }
            return None;
        }
        if esc == 'u' && chars.get(start + 3) == Some(&'{') {
            let mut j = start + 4;
            let mut hex_count = 0usize;
            while j < n && j < start + 24 && (chars[j].is_ascii_hexdigit() || chars[j] == '_') {
                if chars[j].is_ascii_hexdigit() {
                    hex_count += 1;
                }
                j += 1;
            }
            if hex_count >= 1 && chars.get(j) == Some(&'}') && chars.get(j + 1) == Some(&'\'') {
                let end = j + 2;
                return Some((end, chars[start..end].iter().collect()));
            }
            return None;
        }
        if chars.get(start + 3) == Some(&'\'') {
            let end = start + 4;
            return Some((end, chars[start..end].iter().collect()));
        }
        return None;
    }
    if first != '\'' && first != '\n' && first != '\r' && chars.get(start + 2) == Some(&'\'') {
        let end = start + 3;
        return Some((end, chars[start..end].iter().collect()));
    }
    None
}

fn try_consume_rust_raw_string(chars: &[char], start: usize) -> Option<(usize, String)> {
    let n = chars.len();
    let mut j = start;
    if chars[j] == 'b' {
        j += 1;
    }
    if chars.get(j) != Some(&'r') {
        return None;
    }
    j += 1;
    let mut hashes = 0usize;
    while j < n && chars[j] == '#' {
        hashes += 1;
        j += 1;
    }
    if chars.get(j) != Some(&'"') {
        return None;
    }
    j += 1;
    while j < n {
        if chars[j] == '"' {
            let mut matched = 0usize;
            while matched < hashes && chars.get(j + 1 + matched) == Some(&'#') {
                matched += 1;
            }
            if matched == hashes {
                let end = j + 1 + hashes;
                let s: String = chars[start..end].iter().collect();
                return Some((end, s));
            }
        }
        j += 1;
    }
    let s: String = chars[start..n].iter().collect();
    Some((n, s))
}

pub fn strip_yaml_toml_comments(text: &str) -> String {
    let mut out_lines = Vec::new();
    for line in text.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        let mut in_q: Option<char> = None;
        let mut cut: Option<usize> = None;
        let mut i = 0usize;
        while i < chars.len() {
            let ch = chars[i];
            if let Some(q) = in_q {
                if ch == '\\' && q == '"' && i + 1 < chars.len() {
                    i += 2;
                    continue;
                }
                if ch == q {
                    in_q = None;
                }
            } else if ch == '"' || ch == '\'' {
                in_q = Some(ch);
            } else if ch == '#' && (i == 0 || chars[i - 1].is_whitespace()) {
                cut = Some(i);
                break;
            }
            i += 1;
        }
        match cut {
            Some(idx) => {
                let kept: String = chars[..idx].iter().collect();
                out_lines.push(kept);
            }
            None => out_lines.push(line.to_owned()),
        }
    }
    out_lines.join("\n")
}

pub fn strip_python_comments_and_docstrings(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut at_stmt_start = true;
    let mut paren_depth: usize = 0;

    while i < n {
        let ch = chars[i];

        // Track newline -> next non-whitespace begins a statement only outside parens/brackets/braces
        if ch == '\n' {
            out.push('\n');
            if paren_depth == 0 {
                at_stmt_start = true;
            }
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            out.push(ch);
            i += 1;
            continue;
        }

        // Line comment
        if ch == '#' {
            while i < n && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }

        // String prefix (r, b, u, f, fr, rf, rb, br)
        let prefix_len = python_string_prefix_len(&chars, i);
        let q_idx = i + prefix_len;
        if q_idx < n && matches!(chars[q_idx], '\'' | '"') {
            let quote = chars[q_idx];
            let is_triple =
                chars.get(q_idx + 1) == Some(&quote) && chars.get(q_idx + 2) == Some(&quote);
            let start = i;
            let mut end = if is_triple { q_idx + 3 } else { q_idx + 1 };
            while end < n {
                if chars[end] == '\\' && end + 1 < n {
                    end += 2;
                    continue;
                }
                if is_triple {
                    if chars[end] == quote
                        && chars.get(end + 1) == Some(&quote)
                        && chars.get(end + 2) == Some(&quote)
                    {
                        end += 3;
                        break;
                    }
                    end += 1;
                } else {
                    let cur = chars[end];
                    end += 1;
                    if cur == quote || cur == '\n' {
                        break;
                    }
                }
            }
            let seg: String = chars[start..end].iter().collect();
            // Standalone docstring at statement start only when paren_depth == 0
            // (followed only by spaces/comment/newline/EOF)
            let is_standalone = paren_depth == 0
                && at_stmt_start
                && is_rest_of_line_blank_or_comment(&chars, end);
            if is_standalone {
                out.push_str(&blank_preserving_newlines(&seg));
            } else {
                out.push_str(&seg);
                at_stmt_start = false;
            }
            i = end;
            continue;
        }

        out.push(ch);
        match ch {
            '(' | '[' | '{' => {
                paren_depth = paren_depth.saturating_add(1);
                at_stmt_start = false;
            }
            ')' | ']' | '}' => {
                paren_depth = paren_depth.saturating_sub(1);
                at_stmt_start = false;
            }
            ':' if paren_depth == 0 => {
                // Allow single-line `def f(): """doc"""`
                at_stmt_start = true;
            }
            _ => {
                at_stmt_start = false;
            }
        }
        i += 1;
    }
    out
}

fn python_string_prefix_len(chars: &[char], idx: usize) -> usize {
    let is_prefix = |c: char| matches!(c.to_ascii_lowercase(), 'r' | 'b' | 'u' | 'f');
    if idx + 2 < chars.len()
        && is_prefix(chars[idx])
        && is_prefix(chars[idx + 1])
        && matches!(chars[idx + 2], '\'' | '"')
    {
        return 2;
    }
    if idx + 1 < chars.len() && is_prefix(chars[idx]) && matches!(chars[idx + 1], '\'' | '"') {
        return 1;
    }
    0
}

fn is_rest_of_line_blank_or_comment(chars: &[char], mut idx: usize) -> bool {
    while idx < chars.len() {
        let ch = chars[idx];
        if ch == '\n' || ch == '#' {
            return true;
        }
        if !ch.is_whitespace() {
            return false;
        }
        idx += 1;
    }
    true
}

// =========================================================================
// Pure-Rust bounded non-backtracking rule matchers (zero regex, zero ReDoS)
// =========================================================================

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn has_word_boundary_left(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !is_word_byte(bytes[pos - 1])
}

fn has_word_boundary_right(bytes: &[u8], end: usize) -> bool {
    end >= bytes.len() || !is_word_byte(bytes[end])
}

fn find_all_substrings(haystack: &str, needle: &str) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    while start + needle.len() <= haystack.len() {
        if let Some(rel) = haystack[start..].find(needle) {
            let abs = start + rel;
            out.push(abs);
            start = abs + needle.len();
        } else {
            break;
        }
    }
    out
}

fn find_all_word(haystack: &str, needle: &str) -> Vec<usize> {
    let bytes = haystack.as_bytes();
    find_all_substrings(haystack, needle)
        .into_iter()
        .filter(|&pos| {
            has_word_boundary_left(bytes, pos)
                && has_word_boundary_right(bytes, pos + needle.len())
        })
        .collect()
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn is_quote_byte(b: u8) -> bool {
    b == b'\'' || b == b'"'
}

fn has_quoted_literal(text: &str, literal: &str) -> bool {
    let dq = format!("\"{literal}\"");
    let sq = format!("'{literal}'");
    text.contains(&dq) || text.contains(&sq)
}

fn find_first_tools_handler(text: &str) -> Option<usize> {
    let candidates = [
        "\"tools/list\"",
        "'tools/list'",
        "\"tools/call\"",
        "'tools/call'",
    ];
    candidates
        .iter()
        .filter_map(|pat| text.find(pat))
        .min()
}

fn dedup_sorted(mut offsets: Vec<usize>) -> Vec<usize> {
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

fn match_rule_offsets(rule_idx: usize, text: &str, lower: &str) -> Vec<usize> {
    match rule_idx {
        // 0: MCP2-STATELESS-001
        0 => find_all_substrings(lower, "mcp-session-id"),
        // 1: MCP2-STATELESS-002
        1 => match_rule_002(lower),
        // 2: MCP2-TRANSPORT-003
        2 => match_rule_003(lower),
        // 3: MCP2-DEPRECATION-004
        3 => match_rule_004(lower),
        // 4: MCP2-DEPRECATION-005
        4 => {
            let mut hits = find_all_substrings(lower, "roots/list");
            hits.extend(find_all_substrings(lower, "notifications/roots/list_changed"));
            dedup_sorted(hits)
        }
        // 5: MCP2-TS-SDK-006 (case-sensitive)
        5 => match_rule_006(text),
        // 6: MCP2-TS-SDK-007 (case-sensitive)
        6 => find_all_word(text, "structuredContent.result"),
        // 7: MCP2-PY-SDK-008 (case-sensitive)
        7 => match_rule_008(text),
        // 8: MCP2-SEC-009
        8 => match_rule_009(lower),
        // 9: MCP2-SEC-010
        9 => match_rule_010(lower),
        // 10: MCP2-CTX-011
        10 => match_rule_011(lower),
        // 11: MCP2-CTX-012
        11 => match_rule_012(lower),
        // 12: MCP2-SEC-013
        12 => match_rule_013(lower),
        // 13: MCP2-DEPRECATION-014
        13 => {
            let mut hits = find_all_substrings(lower, "logging/setlevel");
            hits.extend(find_all_substrings(lower, "notifications/message"));
            dedup_sorted(hits)
        }
        // 14: MCP2-AUTH-015
        14 => {
            let mut hits = find_all_substrings(lower, "registration_endpoint");
            hits.extend(find_all_substrings(lower, "dynamicclientregistration"));
            dedup_sorted(hits)
        }
        // 15: MCP2-PY-SDK-016 (case-sensitive)
        15 => match_rule_016(text),
        // 16: MCP2-STATELESS-017
        16 => match_rule_017(lower),
        _ => Vec::new(),
    }
}

fn match_rule_002(lower: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    for needle in [
        "notifications/initialized",
        "requireinitialize",
        "initializehandshake",
        "initializerequestschema",
    ] {
        hits.extend(find_all_substrings(lower, needle));
    }

    let bytes = lower.as_bytes();
    // ['"]method['"]\s*:\s*['"]initialize['"]
    for pos in find_all_substrings(lower, "method") {
        if pos == 0 || !is_quote_byte(bytes[pos - 1]) {
            continue;
        }
        let end_word = pos + 6;
        if end_word >= bytes.len() || !is_quote_byte(bytes[end_word]) {
            continue;
        }
        let mut p = skip_ws(bytes, end_word + 1);
        if p >= bytes.len() || bytes[p] != b':' {
            continue;
        }
        p = skip_ws(bytes, p + 1);
        if p >= bytes.len() || !is_quote_byte(bytes[p]) {
            continue;
        }
        p += 1;
        if lower[p..].starts_with("initialize") {
            let end_val = p + "initialize".len();
            if end_val < bytes.len() && is_quote_byte(bytes[end_val]) {
                hits.push(pos - 1);
            }
        }
    }

    // case\s+['"]initialize['"]\s*:
    for pos in find_all_word(lower, "case") {
        let mut p = pos + 4;
        if p >= bytes.len() || !bytes[p].is_ascii_whitespace() {
            continue;
        }
        p = skip_ws(bytes, p);
        if p >= bytes.len() || !is_quote_byte(bytes[p]) {
            continue;
        }
        p += 1;
        if lower[p..].starts_with("initialize") {
            let end_val = p + "initialize".len();
            if end_val < bytes.len() && is_quote_byte(bytes[end_val]) {
                let colon = skip_ws(bytes, end_val + 1);
                if colon < bytes.len() && bytes[colon] == b':' {
                    hits.push(pos);
                }
            }
        }
    }
    dedup_sorted(hits)
}

fn match_rule_003(lower: &str) -> Vec<usize> {
    let mut hits = find_all_word(lower, "sseservertransport");
    let bytes = lower.as_bytes();
    for pos in find_all_substrings(lower, "eventsource") {
        let p = skip_ws(bytes, pos + "eventsource".len());
        if p < bytes.len() && bytes[p] == b'(' {
            let scan_start = p + 1;
            let scan_end = (scan_start + 124).min(bytes.len());
            let mut limit = scan_end;
            for (rel, &b) in bytes[scan_start..scan_end].iter().enumerate() {
                if b == b')' || b == b'\n' {
                    limit = scan_start + rel;
                    break;
                }
            }
            if lower[scan_start..limit].contains("/sse") {
                hits.push(pos);
            }
        }
    }
    dedup_sorted(hits)
}

fn match_rule_004(lower: &str) -> Vec<usize> {
    let mut hits = find_all_substrings(lower, "sampling/createmessage");
    let bytes = lower.as_bytes();
    for pos in find_all_substrings(lower, ".createmessage") {
        let after = skip_ws(bytes, pos + ".createmessage".len());
        if after >= bytes.len() || bytes[after] != b'(' {
            continue;
        }
        // Walk backwards over \w* to find the receiver identifier
        let mut id_start = pos;
        while id_start > 0 && is_word_byte(bytes[id_start - 1]) {
            id_start -= 1;
        }
        let ident = &lower[id_start..pos];
        if ident.starts_with("server")
            || ident.starts_with("ctx")
            || ident.starts_with("mcp")
            || ident.starts_with("session")
        {
            hits.push(id_start);
        }
    }
    dedup_sorted(hits)
}

fn match_rule_006(text: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = text.as_bytes();
    let needle = "@modelcontextprotocol/sdk";
    for pos in find_all_substrings(text, needle) {
        if pos == 0 || !is_quote_byte(bytes[pos - 1]) {
            continue;
        }
        let quote = bytes[pos - 1];
        let mut end = pos + needle.len();
        if end < bytes.len() && bytes[end] == quote {
            hits.push(pos - 1);
            continue;
        }
        if end < bytes.len() && bytes[end] == b'/' {
            end += 1;
            let mut steps = 0usize;
            while end < bytes.len() && steps <= 120 {
                let b = bytes[end];
                if b == b'\'' || b == b'"' {
                    hits.push(pos - 1);
                    break;
                }
                if b == b'\n' {
                    break;
                }
                end += 1;
                steps += 1;
            }
        }
    }
    dedup_sorted(hits)
}

fn match_rule_008(text: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = text.as_bytes();
    // from\s+mcp\.server\.fastmcp\s+import\s+FastMCP
    for pos in find_all_word(text, "from") {
        let mut p = pos + 4;
        if p >= bytes.len() || !bytes[p].is_ascii_whitespace() {
            continue;
        }
        p = skip_ws(bytes, p);
        if !text[p..].starts_with("mcp.server.fastmcp") {
            continue;
        }
        p += "mcp.server.fastmcp".len();
        if p >= bytes.len() || !bytes[p].is_ascii_whitespace() {
            continue;
        }
        p = skip_ws(bytes, p);
        if !text[p..].starts_with("import") {
            continue;
        }
        p += 6;
        if p >= bytes.len() || !bytes[p].is_ascii_whitespace() {
            continue;
        }
        p = skip_ws(bytes, p);
        if text[p..].starts_with("FastMCP") {
            hits.push(pos);
        }
    }
    // \bFastMCP\s*\(
    for pos in find_all_word(text, "FastMCP") {
        let p = skip_ws(bytes, pos + "FastMCP".len());
        if p < bytes.len() && bytes[p] == b'(' {
            hits.push(pos);
        }
    }
    dedup_sorted(hits)
}

fn match_rule_009(lower: &str) -> Vec<usize> {
    let secret_tokens = [
        "password",
        "api_key",
        "apikey",
        "client_secret",
        "clientsecret",
        "access_token",
        "accesstoken",
        "credit_card",
        "creditcard",
        "private_key",
        "privatekey",
        "credential",
        "ssn",
        "cvv",
    ];
    let mut hits = Vec::new();
    for pos in find_all_substrings(lower, "requestedschema") {
        let after = pos + "requestedschema".len();
        let window_end = clamp_char_boundary(lower, (after + 620).min(lower.len()));
        let window = &lower[after..window_end];
        if secret_tokens.iter().any(|tok| window.contains(tok)) {
            hits.push(pos);
        }
    }
    dedup_sorted(hits)
}

fn match_rule_010(lower: &str) -> Vec<usize> {
    let mut hits = find_all_substrings(lower, "forwardauthheader");
    hits.extend(find_all_substrings(lower, "passthroughtoken"));
    let bytes = lower.as_bytes();

    // headers\s*\[\s*['"]authorization['"]\s*\]\s*=\s*req(?:uest)?\.headers
    for pos in find_all_substrings(lower, "headers") {
        let mut p = skip_ws(bytes, pos + 7);
        if p >= bytes.len() || bytes[p] != b'[' {
            continue;
        }
        p = skip_ws(bytes, p + 1);
        if p >= bytes.len() || !is_quote_byte(bytes[p]) {
            continue;
        }
        p += 1;
        if !lower[p..].starts_with("authorization") {
            continue;
        }
        p += "authorization".len();
        if p >= bytes.len() || !is_quote_byte(bytes[p]) {
            continue;
        }
        p = skip_ws(bytes, p + 1);
        if p >= bytes.len() || bytes[p] != b']' {
            continue;
        }
        p = skip_ws(bytes, p + 1);
        if p >= bytes.len() || bytes[p] != b'=' {
            continue;
        }
        p = skip_ws(bytes, p + 1);
        if lower[p..].starts_with("req.headers") || lower[p..].starts_with("request.headers") {
            hits.push(pos);
        }
    }

    // ['"]?authorization['"]?\s*:\s*req(?:uest)?\.headers
    for pos in find_all_substrings(lower, "authorization") {
        let start = if pos > 0 && is_quote_byte(bytes[pos - 1]) {
            pos - 1
        } else {
            pos
        };
        let mut p = pos + "authorization".len();
        if p < bytes.len() && is_quote_byte(bytes[p]) {
            p += 1;
        }
        p = skip_ws(bytes, p);
        if p >= bytes.len() || bytes[p] != b':' {
            continue;
        }
        p = skip_ws(bytes, p + 1);
        if lower[p..].starts_with("req.headers") || lower[p..].starts_with("request.headers") {
            hits.push(start);
        }
    }
    dedup_sorted(hits)
}

fn match_rule_011(lower: &str) -> Vec<usize> {
    let mut hits = find_all_substrings(lower, "data:application/pdf;base64");
    let bytes = lower.as_bytes();
    for pos in find_all_substrings(lower, "b64encode(") {
        let start = pos + "b64encode(".len();
        let end = clamp_char_boundary(lower, (start + 84).min(lower.len()));
        let mut limit = end;
        for (rel, &b) in bytes[start..end].iter().enumerate() {
            if b == b')' || b == b'\n' {
                limit = start + rel;
                break;
            }
        }
        if lower[start..limit].contains("pdf") {
            hits.push(pos);
        }
    }
    for pos in find_all_substrings(lower, "base64") {
        let start = pos + 6;
        let end = clamp_char_boundary(lower, (start + 132).min(lower.len()));
        let mut limit = end;
        for (rel, &b) in bytes[start..end].iter().enumerate() {
            if b == b'\n' {
                limit = start + rel;
                break;
            }
        }
        if lower[start..limit].contains("spreadsheet") {
            hits.push(pos);
        }
    }
    dedup_sorted(hits)
}

fn match_rule_012(lower: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = lower.as_bytes();
    let scope_markers = ["tenant", "userid", "user_id", "role"];
    for pos in find_all_substrings(lower, "cachescope") {
        let mut p = skip_ws(bytes, pos + "cachescope".len());
        if p >= bytes.len() || !matches!(bytes[p], b':' | b'=') {
            continue;
        }
        p = skip_ws(bytes, p + 1);
        if p >= bytes.len() || !is_quote_byte(bytes[p]) {
            continue;
        }
        p += 1;
        if !lower[p..].starts_with("public") {
            continue;
        }
        let end = p + 6;
        if end >= bytes.len() || !is_quote_byte(bytes[end]) {
            continue;
        }
        let before_start = clamp_char_boundary_left(lower, pos.saturating_sub(160));
        let after_end = clamp_char_boundary(lower, (end + 1 + 160).min(lower.len()));
        let before = &lower[before_start..pos];
        let after = &lower[end + 1..after_end];
        if scope_markers
            .iter()
            .any(|m| before.contains(m) || after.contains(m))
        {
            hits.push(pos);
        }
    }
    dedup_sorted(hits)
}

fn match_rule_013(lower: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = lower.as_bytes();
    for pos in find_all_substrings(lower, "autoapprove") {
        let end = clamp_char_boundary(lower, (pos + 170).min(lower.len()));
        if lower[pos..end].contains("readonlyhint") {
            hits.push(pos);
        }
    }
    for pos in find_all_word(lower, "if") {
        let mut p = skip_ws(bytes, pos + 2);
        if p < bytes.len() && bytes[p] == b'(' {
            p += 1;
        }
        let line_end = lower[p..].find('\n').map_or(lower.len(), |r| p + r);
        let cond_end = clamp_char_boundary(lower, (p + 210).min(line_end));
        let cond = &lower[p..cond_end];
        if let Some(hint_rel) = cond.find("readonlyhint") {
            let after_hint = p + hint_rel + "readonlyhint".len();
            let brace_scan_end = clamp_char_boundary(lower, (after_hint + 90).min(line_end));
            if let Some(delim_rel) = lower[after_hint..brace_scan_end].find([':', '{']) {
                let body_start = after_hint + delim_rel + 1;
                let body_end = clamp_char_boundary(lower, (body_start + 100).min(lower.len()));
                let body = &lower[body_start..body_end];
                if body.contains("skipapproval")
                    || body.contains("autoapprove")
                    || body.contains("allowwithoutprompt")
                {
                    hits.push(pos);
                }
            }
        }
    }
    dedup_sorted(hits)
}

fn match_rule_016(text: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = text.as_bytes();
    for needle in ["ctx.meta.get", "ctx.params.get"] {
        for pos in find_all_substrings(text, needle) {
            if !has_word_boundary_left(bytes, pos) {
                continue;
            }
            let p = skip_ws(bytes, pos + needle.len());
            if p < bytes.len() && bytes[p] == b'(' {
                hits.push(pos);
            }
        }
    }
    dedup_sorted(hits)
}

fn match_rule_017(lower: &str) -> Vec<usize> {
    let mut hits = Vec::new();
    let bytes = lower.as_bytes();
    let legacy_versions = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
    for key in ["protocolversion", "mcp-protocol-version"] {
        for pos in find_all_substrings(lower, key) {
            let mut p = pos + key.len();
            if p < bytes.len() && is_quote_byte(bytes[p]) {
                p += 1;
            }
            p = skip_ws(bytes, p);
            if p >= bytes.len() || !matches!(bytes[p], b':' | b'=') {
                continue;
            }
            p = skip_ws(bytes, p + 1);
            if p >= bytes.len() || !is_quote_byte(bytes[p]) {
                continue;
            }
            p += 1;
            for ver in legacy_versions {
                if lower[p..].starts_with(ver) {
                    let end = p + ver.len();
                    if end < bytes.len() && is_quote_byte(bytes[end]) {
                        hits.push(pos);
                        break;
                    }
                }
            }
        }
    }
    dedup_sorted(hits)
}

fn clamp_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn clamp_char_boundary_left(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Deduplicated rule IDs matched in a report (convenience helper for tests/callers).
#[cfg(test)]
pub fn matched_rule_ids(report: &AuditReport) -> BTreeSet<String> {
    report.findings.iter().map(|f| f.rule_id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_comments_preserving_line_numbers() {
        let js = "const a = 1;\n// Mcp-Session-Id\n/* sampling/createMessage\nstill comment */\nconst b = 'ok';\n";
        let stripped = strip_js_ts_comments(js);
        assert_eq!(stripped.lines().count(), js.lines().count());
        assert!(!stripped.contains("Mcp-Session-Id"));
        assert!(!stripped.contains("sampling/createMessage"));
        assert!(stripped.contains("const b = 'ok';"));

        let py = "\"\"\"\nMcp-Session-Id docstring\n\"\"\"\n# roots/list\nx = 'keep'\n";
        let py_stripped = strip_python_comments_and_docstrings(py);
        assert_eq!(py_stripped.lines().count(), py.lines().count());
        assert!(!py_stripped.contains("Mcp-Session-Id"));
        assert!(!py_stripped.contains("roots/list"));
        assert!(py_stripped.contains("x = 'keep'"));

        let rs = "/* Mcp-Session-Id /* nested */ still */\n// roots/list\nlet s = \"keep\";\n";
        let rs_stripped = strip_rust_comments(rs);
        assert!(!rs_stripped.contains("Mcp-Session-Id"));
        assert!(!rs_stripped.contains("roots/list"));
        assert!(rs_stripped.contains("\"keep\""));
    }

    #[test]
    fn detects_legacy_v1_rules_and_passes_clean_v2() {
        let dir = tempfile::tempdir().expect("tempdir");
        let clean = dir.path().join("clean.ts");
        std::fs::write(
            &clean,
            "export const handlers = { 'server/discover': () => ({ protocolVersion: '2026-07-28' }), 'tools/list': () => [] };\n",
        )
        .expect("write clean");
        let clean_report = audit_target(&clean, &AuditLimits::default()).expect("audit clean");
        assert!(clean_report.summary.passed);
        assert_eq!(clean_report.total_findings, 0);

        let dirty = dir.path().join("legacy.ts");
        std::fs::write(
            &dirty,
            r"
import { Server } from '@modelcontextprotocol/sdk/server';
const header = 'Mcp-Session-Id';
const v = { protocolVersion: '2025-11-25', 'method': 'initialize' };
const t = new SSEServerTransport('/sse', res);
await server.createMessage({});
const r = 'roots/list';
const x = resp.structuredContent.result;
const elicitation = { requestedSchema: { properties: { api_key: { type: 'string' } } } };
const fwd = forwardAuthHeader(req);
const b64 = 'data:application/pdf;base64,AAAA';
const cache = { cacheScope: 'public', tenantId: user };
const aa = autoApproveTools(tool.readOnlyHint);
const log = 'logging/setLevel';
const auth = 'registration_endpoint';
const handler = 'tools/call';
",
        )
        .expect("write dirty");
        let report = audit_target(&dirty, &AuditLimits::default()).expect("audit dirty");
        let ids = matched_rule_ids(&report);
        for expected in [
            "MCP2-STATELESS-001",
            "MCP2-STATELESS-002",
            "MCP2-TRANSPORT-003",
            "MCP2-DEPRECATION-004",
            "MCP2-DEPRECATION-005",
            "MCP2-TS-SDK-006",
            "MCP2-TS-SDK-007",
            "MCP2-SEC-009",
            "MCP2-SEC-010",
            "MCP2-CTX-011",
            "MCP2-CTX-012",
            "MCP2-SEC-013",
            "MCP2-DEPRECATION-014",
            "MCP2-AUTH-015",
            "MCP2-STATELESS-017",
            "MCP2-STATELESS-018",
        ] {
            assert!(
                ids.contains(expected),
                "expected rule {expected} in {ids:?}"
            );
        }
    }

    #[test]
    fn detects_python_sdk_rules_008_and_016() {
        let dir = tempfile::tempdir().expect("tempdir");
        let py = dir.path().join("srv.py");
        std::fs::write(
            &py,
            "from mcp.server.fastmcp import FastMCP\napp = FastMCP('demo')\ndef f(ctx):\n    return ctx.meta.get('k')\n",
        )
        .expect("write py");
        let report = audit_target(&py, &AuditLimits::default()).expect("audit py");
        let ids = matched_rule_ids(&report);
        assert!(ids.contains("MCP2-PY-SDK-008"));
        assert!(ids.contains("MCP2-PY-SDK-016"));
    }

    #[test]
    fn rust_char_literals_and_lifetimes_do_not_desync_comment_stripping() {
        let rs = concat!(
            "fn parse<'a>(s: &'a str) -> (char, u8, char, char, char) {\n",
            "    let a = '\"'; // Mcp-Session-Id comment must be stripped\n",
            "    let b = b'\"'; // roots/list comment must be stripped\n",
            "    let c = '\\n';\n",
            "    let d = '\\'';\n",
            "    let e = '\\u{0022}'; /* sampling/createMessage */\n",
            "    let keep = \"real_string\";\n",
            "    let _ = (s, keep);\n",
            "    (a, b, c, d, e)\n",
            "}\n",
        );
        let stripped = strip_rust_comments(rs);
        assert_eq!(stripped.lines().count(), rs.lines().count());
        assert!(!stripped.contains("Mcp-Session-Id"));
        assert!(!stripped.contains("roots/list"));
        assert!(!stripped.contains("sampling/createMessage"));
        assert!(stripped.contains("let a = '\"';"));
        assert!(stripped.contains("let b = b'\"';"));
        assert!(stripped.contains("let keep = \"real_string\";"));
    }

    #[test]
    fn python_parenthesized_multiline_string_is_not_blanked_as_docstring() {
        let py = concat!(
            "def get_header():\n",
            "    \"\"\"Mcp-Session-Id inside real docstring\"\"\"\n",
            "    hdr = (\n",
            "        \"Mcp-Session-Id\"\n",
            "    )\n",
            "    arr = [\n",
            "        \"roots/list\"\n",
            "    ]\n",
            "    mapping = {\n",
            "        \"k\":\n",
            "        \"logging/setLevel\"\n",
            "    }\n",
            "    return (hdr, arr, mapping)\n",
        );
        let stripped = strip_python_comments_and_docstrings(py);
        assert_eq!(stripped.lines().count(), py.lines().count());
        assert!(!stripped.contains("inside real docstring"));
        assert!(stripped.contains("\"Mcp-Session-Id\""));
        assert!(stripped.contains("\"roots/list\""));
        assert!(stripped.contains("\"logging/setLevel\""));

        let dir = tempfile::tempdir().expect("tempdir");
        let py_path = dir.path().join("hdr.py");
        std::fs::write(&py_path, py).expect("write py");
        let report = audit_target(&py_path, &AuditLimits::default()).expect("audit py");
        let ids = matched_rule_ids(&report);
        assert!(ids.contains("MCP2-STATELESS-001"));
        assert!(ids.contains("MCP2-DEPRECATION-005"));
        assert!(ids.contains("MCP2-DEPRECATION-014"));
    }

    #[test]
    fn audit_target_refuses_single_file_in_denied_path_segments() {
        let dir = tempfile::tempdir().expect("tempdir");
        for seg in [".ssh", ".gnupg", ".aws", ".git", "Keys"] {
            let sub = dir.path().join(seg);
            std::fs::create_dir_all(&sub).expect("mkdir denied segment");
            let file = sub.join("server.ts");
            std::fs::write(&file, "export const x = 'Mcp-Session-Id';\n").expect("write file");
            let err = audit_target(&file, &AuditLimits::default())
                .expect_err("single file under denied segment must be refused");
            assert!(
                err.to_ascii_lowercase().contains("denied"),
                "unexpected error for {seg}: {err}"
            );
        }
        let env_file = dir.path().join(".env");
        std::fs::write(&env_file, "SECRET=1\n").expect("write .env");
        let err = audit_target(&env_file, &AuditLimits::default())
            .expect_err("single .env file must be refused");
        assert!(err.to_ascii_lowercase().contains("denied"));
    }
}
