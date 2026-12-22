//! Local-first Google Flow / Veo 3.1 shot-packet planning, validation, safe clip import,
//! and approval-gated official Gemini Veo REST API helper.
//!
//! Strictly offline-first: browser automation and reCAPTCHA workarounds are permanently
//! disabled (`browser_automation_disabled = true`). Any paid API call fails closed without
//! a fresh approved `vh-ledger` gate (`PaidApiApprovalProof`).

use crate::CodeFilmError;
use crate::paid_jobs::{self, PaidJob, PaidJobState};
use crate::huashu::{confine_project_path, has_url_scheme, spawn_and_wait_bounded_labeled};
use crate::sandbox::find_in_path;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use vh_core::{ActionClass, ArtifactHash, ConfinedPath, ProjectSlug, SceneCard};
use vh_media::{promote_atomic, reject_url_or_symlink, verify_outside_media};

const WITH_KEY_LIST_TIMEOUT: Duration = Duration::from_secs(10);
const VEO_API_TIMEOUT: Duration = Duration::from_secs(210);
const MAX_VEO_OPERATION_ENVELOPE_BYTES: usize = 256 * 1024;
const MAX_FLOW_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
/// The request is one argument of a program, and Linux allows 128 KiB for one.
const MAX_VEO_REQUEST_BYTES: usize = 120_000;
/// Free space needed before a paid call, the same as for an export.
const MIN_FREE_BYTES_TO_PAY: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FlowShotMode {
    #[default]
    TextToVideo,
    IngredientsToVideo,
    FramesToVideo,
    SceneBuilder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowShotPacket {
    pub shot_id: String,
    pub title: String,
    pub mode: FlowShotMode,
    pub prompt: String,
    pub negative_prompt: String,
    pub aspect_ratio: String,
    pub duration_sec: u8,
    pub reference_assets: Vec<String>,
    pub camera_motion: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowProjectManifest {
    pub schema_version: u32,
    pub project_title: String,
    pub continuity_notes: String,
    pub shots: Vec<FlowShotPacket>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowValidationReport {
    pub ok: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub shot_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowDoctorReport {
    pub offline_scripts_ready: bool,
    pub gemini_api_key_present: bool,
    pub browser_automation_disabled: bool,
    pub notes: Vec<String>,
}

/// Proof of an approved single-use `vh-ledger` gate required before any paid Veo 3.1 API call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaidApiApprovalProof {
    pub approval_id: String,
    pub approved: bool,
}

fn find_with_key_bin() -> Option<PathBuf> {
    find_in_path("with-key").or_else(|| {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|h| h.join(".local/bin/with-key"))
            .filter(|p| vh_core::proc::executable_file(p))
    })
}

fn detect_veo_api_key_name(with_key_bin: &Path) -> Option<&'static str> {
    let mut cmd = Command::new(with_key_bin);
    cmd.arg("--list");
    let out = spawn_and_wait_bounded_labeled(&mut cmd, WITH_KEY_LIST_TIMEOUT, "with-key --list")
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut has_google_ai = false;
    for line in stdout.lines() {
        let key = line.trim();
        if key == "GEMINI_API_KEY" {
            return Some("GEMINI_API_KEY");
        }
        if key == "GOOGLE_AI_API_KEY" {
            has_google_ai = true;
        }
    }
    has_google_ai.then_some("GOOGLE_AI_API_KEY")
}

/// Checks offline helpers and key availability without making a paid request.
pub fn flow_doctor(vault_root: &Path) -> FlowDoctorReport {
    let flow_studio = vault_root.join("scripts").join("flow_studio.py");
    let offline_scripts_ready = flow_studio.is_file();

    let gemini_api_key_present = vh_core::api_keys::Provider::Veo.resolve().is_some()
        || find_with_key_bin()
            .as_deref()
            .and_then(detect_veo_api_key_name)
            .is_some();

    let mut notes = Vec::new();
    if !offline_scripts_ready {
        notes.push(format!(
            "Offline script missing at {}; port google-flow-brain offline helpers first.",
            flow_studio.display()
        ));
    }
    if let Some(why) = vh_core::paid_video::why_off() {
        notes.push(format!(
            "{why} Planning shots offline for Google Flow and importing a clip made elsewhere work without a key."
        ));
    } else if gemini_api_key_present {
        notes.push(
            "Google API key detected (paid Veo 3.1 REST calls still require an approved vh-ledger gate)."
                .to_owned(),
        );
    } else {
        notes.push(
            "Add a Google key in Settings > Tools or set GEMINI_API_KEY or GOOGLE_AI_API_KEY; offline shot packets and manual Flow clip import remain fully usable."
                .to_owned(),
        );
    }
    notes.push(
        "Browser automation and reCAPTCHA bypass are permanently disabled by studio policy."
            .to_owned(),
    );

    FlowDoctorReport {
        offline_scripts_ready,
        gemini_api_key_present,
        browser_automation_disabled: true,
        notes,
    }
}

/// Scaffolds `flow/shots.json` and `flow/continuity.md` inside `project_dir` from `SceneCard`s.
pub fn init_flow_manifest(
    project_dir: &Path,
    title: &str,
    scenes: &[SceneCard],
) -> Result<PathBuf, CodeFilmError> {
    let flow_dir = project_dir.join("flow");
    std::fs::create_dir_all(&flow_dir)?;

    let shots: Vec<FlowShotPacket> = if scenes.is_empty() {
        vec![FlowShotPacket {
            shot_id: "shot-01".to_owned(),
            title: format!("{title} Opening Shot"),
            mode: FlowShotMode::TextToVideo,
            prompt: format!(
                "Clean 16:9 establishing shot for {title}, natural soft key light, neutral dark graphite studio background, calm camera push."
            ),
            negative_prompt: "text artifacts, watermark, jitter, over-saturated neon glow"
                .to_owned(),
            aspect_ratio: "16:9".to_owned(),
            duration_sec: 6,
            reference_assets: Vec::new(),
            camera_motion: "slow push in".to_owned(),
        }]
    } else {
        scenes
            .iter()
            .enumerate()
            .map(|(idx, sc)| {
                let dur_s = ((sc.duration_ms as f64) / 1000.0).round() as u64;
                let clamped_dur = if dur_s <= 4 {
                    4
                } else if dur_s <= 6 {
                    6
                } else {
                    8
                };
                FlowShotPacket {
                    shot_id: format!("shot-{:02}", idx + 1),
                    title: sanitize_no_dashes(&sc.title),
                    mode: FlowShotMode::TextToVideo,
                    prompt: sanitize_no_dashes(&format!(
                        "{}: {}. Clean framing, natural studio lighting, steady camera movement.",
                        sc.title, sc.summary
                    )),
                    negative_prompt: "text artifacts, watermark, flickering edges, neon slop"
                        .to_owned(),
                    aspect_ratio: "16:9".to_owned(),
                    duration_sec: clamped_dur,
                    reference_assets: Vec::new(),
                    camera_motion: "gentle tripod pan".to_owned(),
                }
            })
            .collect()
    };

    let manifest = FlowProjectManifest {
        schema_version: 1,
        project_title: sanitize_no_dashes(title),
        continuity_notes: "Maintain consistent neutral studio key lighting, 5600K color balance, wardrobe invariants, and 16:9 safe margins across all shots.".to_owned(),
        shots,
    };

    let shots_path = flow_dir.join("shots.json");
    std::fs::write(&shots_path, serde_json::to_string_pretty(&manifest)?)?;

    let mut md = format!(
        "# Google Flow Continuity Sheet: {}\n\n\
         - **Workflow:** Offline shot planning and supplied-clip review (zero browser automation).\n\
         - **Continuity invariants:** {}\n\n\
         ## Shot List\n\n",
        manifest.project_title, manifest.continuity_notes
    );
    for shot in &manifest.shots {
        let _ = writeln!(
            md,
            "### {} ({}, {}s, {})\n- **Title:** {}\n- **Camera:** {}\n- **Prompt:** {}\n- **Negative:** {}\n",
            shot.shot_id,
            shot.aspect_ratio,
            shot.duration_sec,
            shot_mode_label(shot.mode),
            shot.title,
            shot.camera_motion,
            shot.prompt,
            shot.negative_prompt,
        );
    }
    std::fs::write(flow_dir.join("continuity.md"), md)?;

    Ok(shots_path)
}

/// Validates a `FlowProjectManifest` for aspect ratio, duration bounds, non-empty prompts,
/// zero em/en dashes, and reference asset paths inside `project_dir`.
pub fn validate_flow_manifest(
    manifest: &FlowProjectManifest,
    project_dir: &Path,
) -> FlowValidationReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    if manifest.project_title.trim().is_empty() {
        errors.push("project_title must not be empty".to_owned());
    }
    if contains_unicode_dash(&manifest.continuity_notes)
        || contains_unicode_dash(&manifest.project_title)
    {
        errors.push("manifest metadata contains forbidden em or en dash".to_owned());
    }
    if manifest.shots.is_empty() {
        errors.push("manifest must contain at least one shot".to_owned());
    }

    for shot in &manifest.shots {
        let label = if shot.shot_id.trim().is_empty() {
            "unnamed-shot"
        } else {
            shot.shot_id.as_str()
        };
        if !matches!(shot.aspect_ratio.as_str(), "16:9" | "9:16" | "1:1") {
            errors.push(format!(
                "{label}: unsupported aspect_ratio '{}' (expected 16:9, 9:16, or 1:1)",
                shot.aspect_ratio
            ));
        }
        if !matches!(shot.duration_sec, 4 | 6 | 8) {
            errors.push(format!(
                "{label}: unsupported duration_sec {} (expected 4, 6, or 8)",
                shot.duration_sec
            ));
        }
        if shot.prompt.trim().is_empty() {
            errors.push(format!("{label}: prompt must not be empty"));
        }
        if contains_unicode_dash(&shot.prompt)
            || contains_unicode_dash(&shot.title)
            || contains_unicode_dash(&shot.negative_prompt)
        {
            errors.push(format!("{label}: contains forbidden em or en dash"));
        }
        for asset in &shot.reference_assets {
            let trimmed = asset.trim();
            if trimmed.is_empty() {
                errors.push(format!("{label}: reference asset path must not be empty"));
                continue;
            }
            if has_url_scheme(&trimmed.to_ascii_lowercase()) {
                errors.push(format!("{label}: remote URL rejected as reference asset: {asset}"));
                continue;
            }
            let asset_path = Path::new(trimmed);
            if asset_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                errors.push(format!("{label}: reference asset escapes project: {asset}"));
                continue;
            }
            let resolved = if project_dir.is_dir() {
                match confine_project_path(project_dir, asset_path) {
                    Ok(confined) => confined,
                    Err(err) => {
                        errors.push(format!(
                            "{label}: reference asset fails project confinement ({err}): {asset}"
                        ));
                        continue;
                    }
                }
            } else if asset_path.is_absolute() {
                if !asset_path.starts_with(project_dir) {
                    errors.push(format!("{label}: reference asset escapes project: {asset}"));
                    continue;
                }
                asset_path.to_path_buf()
            } else {
                project_dir.join(asset_path)
            };
            if !resolved.is_file() {
                warnings.push(format!(
                    "{label}: reference asset not found on disk yet: {asset}"
                ));
            }
        }
    }

    FlowValidationReport {
        ok: errors.is_empty(),
        errors,
        warnings,
        shot_count: manifest.shots.len(),
    }
}

/// Imports a locally supplied Flow MP4 via full `ffmpeg` decode verification and crash-safe
/// atomic hard-link promotion to `dest`.
pub fn import_flow_clip(
    src_mp4: &Path,
    dest: &ConfinedPath,
) -> Result<(ArtifactHash, String), CodeFilmError> {
    reject_url_or_symlink(src_mp4)?;
    let parent = dest.as_path().parent().ok_or_else(|| {
        CodeFilmError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    let staged = parent.join(format!(".vh-stage-flow-{}.mp4", ulid::Ulid::new()));
    std::fs::copy(src_mp4, &staged)?;

    let decoded = match verify_outside_media(&staged, &|| false) {
        Ok(d) => d,
        Err(e) => {
            let _ = std::fs::remove_file(&staged);
            return Err(CodeFilmError::Media(e));
        }
    };
    let probe = decoded.ffprobe_json().to_owned();
    let hash = promote_atomic(decoded, dest)?;
    Ok((hash, probe))
}

pub(crate) const VEO_API_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/";

/// Official Gemini Veo 3.1 long-running generation REST endpoint.
pub(crate) const VEO_OFFICIAL_API_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/models/veo-3.1-generate-preview:predictLongRunning";

/// Why a spend request for `target` is refused: it would pay for a Flow shot, and the model of the
/// paid call is shut down. `None` for every other request.
pub fn flow_spend_is_off(
    project_dir: &Path,
    class: ActionClass,
    slug: &ProjectSlug,
    target: &str,
) -> Option<String> {
    let for_a_shot = class == ActionClass::Spend
        && (target.starts_with("flow:") || flow_shot_for_target(project_dir, slug, target).is_some());
    if !for_a_shot || check_model_in_service().is_ok() {
        return None;
    }
    vh_core::paid_video::why_off().map(|why| format!("{why} There is nothing to approve."))
}

/// Refuses the paid call while its model is shut down.
pub fn check_model_in_service() -> Result<(), CodeFilmError> {
    // The tests of the paid call have a fake Google that still runs the model. Not in a release.
    if cfg!(debug_assertions) && std::env::var_os("CLIPNIC_TEST_VEO_IN_SERVICE").is_some() {
        return Ok(());
    }
    let Some(date) = vh_core::paid_video::VEO_SHUT_DOWN else {
        return Ok(());
    };
    let model = VEO_OFFICIAL_API_URL.rsplit(['/', ':']).nth(1).unwrap_or_default();
    Err(CodeFilmError::RenderFailed(format!(
        "Google shut down {model}, the video model that this paid call uses, on {date}. Clipnic \
         cannot make this video. Nothing was sent to Google"
    )))
}

/// Fixed POSIX `sh` wrapper executed under `with-key -k <KEY> -- sh -c`.
///
/// Validates `GEMINI_API_KEY` or `GOOGLE_AI_API_KEY` inside the shell under `LC_ALL=C` without
/// echoing it, rejects empty values and any control byte, whitespace, double quote, backslash, or
/// non-ASCII byte (preventing `curl --config` syntax and HTTP header injection), unsets both key
/// variables before execing `curl` (`-q` disables `~/.curlrc`, `--proto =https` /
/// `--proto-redir =https` lock transport to HTTPS, bounded connect/max timeouts prevent hangs),
/// and streams the `x-goog-api-key` header over stdin to `curl --config -` so the secret never
/// appears in `curl`'s `/proc/<pid>/cmdline` or `/proc/<pid>/environ`. All untrusted payload
/// fields arrive strictly as positional argv (`$1` body, `$2` URL, `$3` staged path) after `--`.
/// Without a body (`$1` URL, `$2` staged path) it reads instead: a GET that follows no redirect
/// and prints the status and where a redirect points.
pub(crate) const VEO_CURL_SH_SCRIPT: &str = r#"set -e
LC_ALL=C
if [ "$#" -ne 3 ] && [ "$#" -ne 2 ]; then
  printf '%s\n' 'veo api wrapper requires 2 or 3 positional arguments' >&2
  exit 2
fi
if [ -n "${GEMINI_API_KEY:-}" ]; then
  API_KEY_VAL="$GEMINI_API_KEY"
elif [ -n "${GOOGLE_AI_API_KEY:-}" ]; then
  API_KEY_VAL="$GOOGLE_AI_API_KEY"
else
  printf '%s\n' 'GEMINI_API_KEY or GOOGLE_AI_API_KEY is empty or unset' >&2
  exit 1
fi
case "$API_KEY_VAL" in
  *[![:graph:]]*|*\"*|*\\*)
    printf '%s\n' 'GEMINI_API_KEY / GOOGLE_AI_API_KEY contains forbidden control, whitespace, quote, or non-ASCII characters' >&2
    exit 1
    ;;
esac
if [ "$#" -eq 3 ]; then
  set -- --max-time 180 -X POST -H "Content-Type: application/json" -w '%{http_code}' --data-raw "$1" -o "$3" -- "$2"
else
  set -- --globoff --max-time 900 --max-filesize 4294967296 -w '%{http_code} %{redirect_url}' -o "$2" -- "$1"
fi
printf 'header = "x-goog-api-key: %s"\n' "$API_KEY_VAL" | (unset GEMINI_API_KEY GOOGLE_AI_API_KEY API_KEY_VAL; exec curl -q --config - -sS --fail-with-body --proto =https --proto-redir =https --connect-timeout 30 "$@")"#;

/// Constructs the exact argv passed to `with-key` for a Veo 3.1 REST call using the specified key
/// name (`GEMINI_API_KEY` or `GOOGLE_AI_API_KEY`). `args` are those of [`VEO_CURL_SH_SCRIPT`].
fn build_veo_with_key_args_for_key(key_name: &str, args: &[OsString]) -> Vec<OsString> {
    ["-k", key_name, "--", "sh", "-c", VEO_CURL_SH_SCRIPT, "--"]
        .into_iter()
        .map(OsString::from)
        .chain(args.iter().cloned())
        .collect()
}

/// `curl` with the Google key, by way of [`VEO_CURL_SH_SCRIPT`].
fn keyed_veo_curl(args: &[OsString]) -> Result<Command, CodeFilmError> {
    let provider = vh_core::api_keys::Provider::Veo;
    let mut cmd = if let Some(key) = provider.resolve() {
        let mut cmd = Command::new("sh");
        cmd.env_remove("GOOGLE_AI_API_KEY")
            .args(["-c", VEO_CURL_SH_SCRIPT, "--"])
            .args(args);
        key.inject(&mut cmd, provider);
        cmd
    } else {
        let (helper, name) = resolve_with_key_helper().ok_or_else(missing_veo_key)?;
        let mut cmd = Command::new(helper);
        cmd.args(build_veo_with_key_args_for_key(name, args))
            .env_remove("GEMINI_API_KEY")
            .env_remove("GOOGLE_AI_API_KEY");
        cmd
    };
    cmd.env_remove("PEXELS_API_KEY");
    Ok(cmd)
}

/// Reads `url` into `staged` and returns the HTTP status and, for a redirect, its target. The
/// redirect is not followed. `None` means that no complete answer arrived.
pub(crate) fn veo_get(
    url: &str,
    staged: &Path,
    with_key: bool,
    timeout: Duration,
) -> Result<Option<(u16, String)>, CodeFilmError> {
    let mut cmd = if with_key {
        keyed_veo_curl(&[url.into(), staged.into()])?
    } else {
        let mut cmd = Command::new("curl");
        cmd.args(["-q", "-sS", "--fail-with-body", "--proto", "=https", "--connect-timeout", "30"])
            .args(["--globoff", "--max-time", "900", "--max-filesize", "4294967296"])
            .args(["-w", "%{http_code} %{redirect_url}", "-o"])
            .arg(staged)
            .args(["--", url])
            .env_remove("GEMINI_API_KEY")
            .env_remove("GOOGLE_AI_API_KEY")
            .env_remove("PEXELS_API_KEY");
        cmd
    };
    let Ok(out) = spawn_and_wait_bounded_labeled(&mut cmd, timeout, "veo api read") else {
        return Ok(None);
    };
    let said = String::from_utf8_lossy(&out.stdout);
    let (code, next) = said.trim().split_once(' ').unwrap_or((said.trim(), ""));
    let code = code.parse().unwrap_or(0);
    // Exit 22 is a refusal with a status, 400 and up. Anything else but success is a broken line.
    if !out.status.success() && (out.status.code() != Some(22) || code < 400) {
        return Ok(None);
    }
    Ok(Some((code, next.to_owned())))
}

/// Constructs the exact argv passed to `with-key` for an approval-gated Veo 3.1 REST call
/// defaulting to `GEMINI_API_KEY`.
#[cfg(test)]
pub(crate) fn build_veo_with_key_args(body: &str, url: &str, staged: &Path) -> Vec<OsString> {
    build_veo_with_key_args_for_key(
        "GEMINI_API_KEY",
        &[body.into(), url.into(), staged.into()],
    )
}

/// Parses a bounded Veo `:predictLongRunning` JSON envelope (Operation or Error).
fn parse_veo_json_envelope(raw: &str) -> Result<(String, serde_json::Value), CodeFilmError> {
    let val: serde_json::Value = serde_json::from_str(raw).map_err(|err| {
        CodeFilmError::RenderFailed(format!(
            "Veo 3.1 returned malformed JSON response: {err}"
        ))
    })?;

    let op_name = val
        .get("name")
        .and_then(serde_json::Value::as_str)
        .or_else(|| val.get("operation").and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(operation_name) = op_name {
        return Ok((operation_name.to_owned(), val));
    }

    if let Some(err_obj) = val.get("error") {
        let code = err_obj
            .get("code")
            .and_then(serde_json::Value::as_i64)
            .map(|c| format!(" (code={c})"))
            .unwrap_or_default();
        return Err(CodeFilmError::RenderFailed(format!(
            "Veo 3.1 API returned error envelope{code}"
        )));
    }

    Err(CodeFilmError::RenderFailed(
        "Veo 3.1 API returned JSON envelope without operation name".to_owned(),
    ))
}

/// The operation name and whole answer in `path`, or `None` when it is not JSON.
pub(crate) fn read_operation(
    path: &Path,
) -> Result<Option<(String, serde_json::Value)>, CodeFilmError> {
    let mut sniff_file = std::fs::File::open(path)?;
    let mut head = [0u8; 64];
    let n = sniff_file.read(&mut head)?;
    let first_non_ws = head[..n].iter().copied().find(|b| !b.is_ascii_whitespace());
    if first_non_ws != Some(b'{') {
        return Ok(None);
    }

    let file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take((MAX_VEO_OPERATION_ENVELOPE_BYTES + 1) as u64)
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_VEO_OPERATION_ENVELOPE_BYTES {
        return Err(CodeFilmError::RenderFailed(format!(
            "Veo 3.1 JSON response exceeded {MAX_VEO_OPERATION_ENVELOPE_BYTES} byte cap"
        )));
    }
    let text = String::from_utf8(buf).map_err(|_| {
        CodeFilmError::RenderFailed("Veo 3.1 JSON response contained invalid UTF-8".to_owned())
    })?;
    parse_veo_json_envelope(&text).map(Some)
}

/// The exact JSON body sent to Veo for `shot`. Approval hashes cover these bytes, so what a
/// person approved and what is paid for cannot drift apart.
fn veo_request_body(shot: &FlowShotPacket) -> Result<String, CodeFilmError> {
    Ok(serde_json::to_string(&serde_json::json!({
        "instances": [{
            "prompt": shot.prompt,
        }],
        "parameters": {
            "aspectRatio": shot.aspect_ratio,
            "durationSeconds": shot.duration_sec,
            "negativePrompt": shot.negative_prompt,
        }
    }))?)
}

/// Approval hash for paying to generate `shot`.
///
/// Contract: two hashes are equal only if project, target and the exact request sent to Veo are
/// equal. Fields that are not sent, such as the title, do not change it.
pub fn flow_shot_action_hash(
    slug: &ProjectSlug,
    target: &str,
    shot: &FlowShotPacket,
) -> Result<ArtifactHash, CodeFilmError> {
    let base = vh_core::action_hash_for(ActionClass::Spend, slug, target).to_hex();
    let body = veo_request_body(shot)?;
    Ok(ArtifactHash::of_slice(
        format!("{base}\n{VEO_OFFICIAL_API_URL}\n{body}").as_bytes(),
    ))
}

/// The shot in `flow/shots.json` that a spend request for `target` names, as it is now.
pub fn flow_shot_for_target(
    project_dir: &Path,
    slug: &ProjectSlug,
    target: &str,
) -> Option<FlowShotPacket> {
    let shot_id = target
        .strip_prefix(&format!("flow:{slug}:"))
        .unwrap_or(target);
    let manifest_path = project_dir.join("flow/shots.json");
    if !manifest_path.metadata().ok()?.is_file() {
        return None;
    }
    let mut raw = String::new();
    std::fs::File::open(manifest_path)
        .ok()?
        .take(MAX_FLOW_MANIFEST_BYTES)
        .read_to_string(&mut raw)
        .ok()?;
    let manifest: FlowProjectManifest = serde_json::from_str(&raw).ok()?;
    manifest.shots.into_iter().find(|s| s.shot_id == shot_id)
}

/// Approval hash to record when an action is requested for the project in `project_dir`.
///
/// Contract: a spend request that names a shot in `flow/shots.json` is bound to that shot as it
/// is now. Everything else gets the plain `(class, project, target)` hash, which never
/// authorizes a Flow shot.
pub fn approval_action_hash(
    project_dir: &Path,
    class: ActionClass,
    slug: &ProjectSlug,
    target: &str,
) -> ArtifactHash {
    (class == ActionClass::Spend)
        .then(|| flow_shot_for_target(project_dir, slug, target))
        .flatten()
        .and_then(|shot| flow_shot_action_hash(slug, target, &shot).ok())
        .unwrap_or_else(|| vh_core::action_hash_for(class, slug, target))
}

fn resolve_with_key_helper() -> Option<(PathBuf, &'static str)> {
    find_with_key_bin().and_then(|bin| detect_veo_api_key_name(&bin).map(|name| (bin, name)))
}

fn missing_veo_key() -> CodeFilmError {
    CodeFilmError::RenderFailed(
        "Add a Google key in Settings > Tools or set GEMINI_API_KEY or GOOGLE_AI_API_KEY".to_owned(),
    )
}

/// Whether `shot` has a prompt and a length and format that a paid call accepts.
pub fn can_be_paid_for(shot: &FlowShotPacket) -> bool {
    !shot.prompt.trim().is_empty()
        && matches!(shot.aspect_ratio.as_str(), "16:9" | "9:16" | "1:1")
        && matches!(shot.duration_sec, 4 | 6 | 8)
}

/// Checks what can be known before paying for `shot`. Call it before the approval is used.
///
/// Contract: when this passes, the model is in service, the shot is one Veo accepts, a key is available, `dest` is free, no
/// earlier paid video for it is still to be fetched, and a moment ago a file could be written
/// beside it and beside the payment records, and the drive had 1 GiB left. Free space that cannot
/// be read is a refusal.
pub fn check_before_paying(
    shot: &FlowShotPacket,
    project_dir: &Path,
    dest: &ConfinedPath,
) -> Result<(), CodeFilmError> {
    check_model_in_service()?;
    if !can_be_paid_for(shot) {
        return Err(CodeFilmError::RenderFailed(
            "shot packet failed validation before Veo 3.1 API dispatch".to_owned(),
        ));
    }
    if dest.as_path().symlink_metadata().is_ok() {
        return Err(CodeFilmError::Media(vh_media::MediaError::TargetExists(
            dest.as_path().to_path_buf(),
        )));
    }
    paid_jobs::check_not_already_paid(project_dir, &below_deliverables(dest.as_path()))?;
    let records = paid_jobs::folder(project_dir)?;
    for probe in [beside(dest, "check"), records.join(format!("{}.check", ulid::Ulid::new()))] {
        std::fs::File::create_new(&probe)?;
        std::fs::remove_file(&probe)?;
    }
    if veo_request_body(shot)?.len() > MAX_VEO_REQUEST_BYTES {
        return Err(CodeFilmError::RenderFailed("the prompt is too long to send".to_owned()));
    }
    check_free_space(dest.as_path().parent().unwrap_or(Path::new(".")))?;
    if vh_core::api_keys::Provider::Veo.resolve().is_none() && resolve_with_key_helper().is_none() {
        return Err(missing_veo_key());
    }
    Ok(())
}

pub(crate) fn check_free_space(folder: &Path) -> Result<(), CodeFilmError> {
    vh_media::qc::check_free_disk_space(folder, MIN_FREE_BYTES_TO_PAY)?;
    Ok(())
}

/// How a payment record names a file in the project's `deliverables` folder.
pub(crate) fn below_deliverables(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    format!("deliverables/{}", name.to_string_lossy())
}

/// A fresh name beside `dest`: `<name>.<id>.<suffix>`.
pub(crate) fn beside(dest: &ConfinedPath, suffix: &str) -> PathBuf {
    let mut name = dest.as_path().as_os_str().to_owned();
    name.push(format!(".{}.{suffix}", ulid::Ulid::new()));
    PathBuf::from(name)
}

/// Moves what the paid call wrote to `kept` and names the file in the error.
fn keep_received(staged: &Path, kept: &Path, err: &dyn std::fmt::Display) -> CodeFilmError {
    if !std::fs::metadata(staged).is_ok_and(|m| m.len() > 0) {
        let _ = std::fs::remove_file(staged);
        return CodeFilmError::RenderFailed(err.to_string());
    }
    let at = if std::fs::rename(staged, kept).is_ok() { kept } else { staged };
    CodeFilmError::RenderFailed(format!(
        "{err}. This call may have been paid for, so what arrived was kept at {}",
        at.display()
    ))
}

/// Calls the official Gemini Veo 3.1 REST endpoint ONLY after verifying a fresh approved
/// `vh-ledger` gate (`PaidApiApprovalProof`). Fails closed when unapproved and never uses
/// browser automation or prints secret keys.
///
/// `dest` is the file for the video in the `deliverables` folder of the project in `project_dir`.
///
/// Contract: nothing is sent unless [`check_before_paying`] passes and a [`PaidJob`] is on disk.
/// The record goes away only when Google refused the request (HTTP 4xx) or was never reached. The
/// job returned is saved with [`paid_jobs::fetch_paid_video`]. After an error, whatever arrived is
/// kept beside `dest` as `<name>.<id>.kept` and named. Only the body of an error is deleted.
pub fn generate_veo_official_api(
    proof: &PaidApiApprovalProof,
    shot: &FlowShotPacket,
    project_dir: &Path,
    request_hash: ArtifactHash,
    dest: &ConfinedPath,
) -> Result<PaidJob, CodeFilmError> {
    if !proof.approved || proof.approval_id.trim().is_empty() {
        return Err(CodeFilmError::SandboxRejected(
            "paid Veo 3.1 API call requires a fresh approved vh-ledger gate".to_owned(),
        ));
    }
    check_before_paying(shot, project_dir, dest)?;
    let body = veo_request_body(shot)?;
    let parent = dest.as_path().parent().ok_or_else(|| {
        CodeFilmError::Core(vh_core::CoreError::PathConfined(
            dest.as_path().to_path_buf(),
        ))
    })?;
    let staged = parent.join(format!(".vh-stage-veo-{}.mp4", ulid::Ulid::new()));

    let mut job = PaidJob {
        id: ulid::Ulid::new().to_string(),
        state: PaidJobState::Sent,
        operation_name: None,
        shot_id: shot.shot_id.clone(),
        approval_id: proof.approval_id.clone(),
        request_hash: request_hash.to_hex(),
        output: below_deliverables(dest.as_path()),
        answer_file: below_deliverables(&staged),
        sent_at: jiff::Timestamp::now(),
        answer: None,
        video_sha256: None,
    };
    let mut cmd =
        keyed_veo_curl(&[body.into(), VEO_OFFICIAL_API_URL.into(), staged.clone().into()])?;
    let _lock = job.begin(project_dir)?;
    let kept = beside(dest, "kept");
    let mut keep = |err: &dyn std::fmt::Display| {
        let err = keep_received(&staged, &kept, err);
        for path in [&kept, &staged] {
            if path.is_file() {
                job.answer_is_at(project_dir, path);
                break;
            }
        }
        err
    };
    let out = match spawn_and_wait_bounded_labeled(&mut cmd, VEO_API_TIMEOUT, "veo api request") {
        Ok(out) => out,
        // The program did not start. A child that was lost while waiting is another matter.
        Err(CodeFilmError::Io(err)) if err.raw_os_error() != Some(libc::ECHILD) => {
            job.forget(project_dir);
            return Err(CodeFilmError::RenderFailed(format!("{err}. Nothing was sent")));
        }
        Err(err) => return Err(keep(&err)),
    };
    let status: u16 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
    match out.status.code() {
        // No usable key, no `curl`, or no connection.
        Some(1..=3 | 5..=7 | 35 | 126 | 127) => {
            let _ = std::fs::remove_file(&staged);
            job.forget(project_dir);
            return Err(CodeFilmError::RenderFailed(
                "Google could not be reached, or no usable key was found. Nothing was sent".to_owned(),
            ));
        }
        // With `--fail-with-body`, curl exits with 22 when the server answered 400 or more. Only
        // 4xx says that the request was not accepted.
        Some(22) => {
            let reason = google_reason(&staged);
            let _ = std::fs::remove_file(&staged);
            let end = if (400..500).contains(&status) {
                job.forget(project_dir);
                "Google refused the request, so nothing should be charged".to_owned()
            } else {
                let record = job.record_path(project_dir);
                format!("It may have been paid for. The record is {}", record.display())
            };
            return Err(CodeFilmError::RenderFailed(format!("Google answered {status}{reason}. {end}")));
        }
        _ => {}
    }
    // A name that arrived counts, even when the connection broke right after it.
    if staged.is_file() {
        match read_operation(&staged) {
            Ok(Some(_)) => {
                job.take_operation(project_dir)?;
                return Ok(job);
            }
            Ok(None) => {}
            Err(err) => return Err(keep(&err)),
        }
    }
    if !out.status.success() || !staged.is_file() {
        let err = format!("Veo 3.1 API request failed (approval {})", proof.approval_id);
        return Err(keep(&err));
    }
    // A video came directly. `fetch_paid_video` checks and publishes it like any other.
    std::fs::rename(&staged, &kept).map_err(|err| keep(&err))?;
    job.answer_is_at(project_dir, &kept);
    Ok(job)
}

/// Google's own words for an error, as `: <text>`, or nothing. Words that look like a key or a
/// path are left out.
pub(crate) fn google_reason(path: &Path) -> String {
    let mut raw = String::new();
    let _ = std::fs::File::open(path)
        .map(|file| file.take(MAX_VEO_OPERATION_ENVELOPE_BYTES as u64).read_to_string(&mut raw));
    let answer: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
    let Some(message) = answer.pointer("/error/message").and_then(serde_json::Value::as_str) else {
        return String::new();
    };
    let words: Vec<&str> = message
        .split_whitespace()
        .filter(|w| !w.contains("AIza") && !w.starts_with('/'))
        .collect();
    let text: String = words
        .join(" ")
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(300)
        .collect();
    format!(": {}", text.trim_end_matches('.'))
}

/// Checks a paid video and moves it to `dest`, which must be free. If that fails, the file is
/// kept as `kept` and named in the error.
pub(crate) fn publish_video(
    staged: &Path,
    dest: &ConfinedPath,
    kept: &Path,
) -> Result<(ArtifactHash, String), CodeFilmError> {
    let decoded = verify_outside_media(staged, &|| false)
        .map_err(|err| keep_received(staged, kept, &err))?;
    let probe = decoded.ffprobe_json().to_owned();
    // `promote_atomic` deletes its staged file on every error, so hold a second one until it
    // succeeds: another name for the file, or a copy where the drive has no hard links.
    let second = std::fs::hard_link(staged, kept)
        .or_else(|_| std::fs::copy(staged, kept).map(|_| ()));
    if let Err(err) = second {
        let _ = std::fs::remove_file(kept);
        return Err(keep_received(staged, kept, &err));
    }
    let hash = promote_atomic(decoded, dest).map_err(|err| {
        CodeFilmError::RenderFailed(format!("{err}. The paid video was kept at {}", kept.display()))
    })?;
    let _ = std::fs::remove_file(kept);
    Ok((hash, probe))
}

fn contains_unicode_dash(text: &str) -> bool {
    text.contains('\u{2013}') || text.contains('\u{2014}')
}

fn sanitize_no_dashes(text: &str) -> String {
    text.replace(" \u{2014} ", ": ")
        .replace('\u{2014}', " - ")
        .replace('\u{2013}', "-")
}

fn shot_mode_label(mode: FlowShotMode) -> &'static str {
    match mode {
        FlowShotMode::TextToVideo => "text-to-video",
        FlowShotMode::IngredientsToVideo => "ingredients-to-video",
        FlowShotMode::FramesToVideo => "frames-to-video",
        FlowShotMode::SceneBuilder => "scene-builder",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;

    #[cfg(unix)]
    fn write_executable_script(path: &Path, body: &str) {
        std::fs::write(path, body).expect("write fake curl script");
        let mut perms = std::fs::metadata(path).expect("stat fake curl").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms).expect("chmod fake curl");
    }

    #[test]
    fn veo_with_key_args_avoid_literal_env_placeholder_and_shell_interpolation() {
        let staged = Path::new("/tmp/veo-stage.mp4");
        let clean_body = r#"{"instances":[{"prompt":"clean studio framing"}]}"#;
        let clean_args = build_veo_with_key_args(clean_body, VEO_OFFICIAL_API_URL, staged);
        let clean_lossy: Vec<String> = clean_args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        // Literal ${GEMINI_API_KEY} must never appear anywhere in constructed argv or headers.
        for arg in &clean_lossy {
            assert!(
                !arg.contains("${GEMINI_API_KEY}"),
                "literal env placeholder leaked into argv: {arg}"
            );
            assert!(
                !arg.contains("x-goog-api-key: ${"),
                "unexpanded curl header found in argv: {arg}"
            );
        }

        // Untrusted body, URL, and staged path with shell metacharacters stay strictly positional.
        let hostile_body =
            r#"{"prompt":"$(id) `whoami` \"; echo pwned; $GEMINI_API_KEY @/etc/passwd"}"#;
        let hostile_url = "https://example.invalid/v1beta/veo?x=$(id)&k=$GEMINI_API_KEY";
        let hostile_staged = Path::new("/tmp/stage-$(id)-`whoami`-\";echo.mp4");

        let args = build_veo_with_key_args(hostile_body, hostile_url, hostile_staged);
        assert_eq!(args.len(), 10);
        assert_eq!(args[0], OsString::from("-k"));
        assert_eq!(args[1], OsString::from("GEMINI_API_KEY"));
        assert_eq!(args[2], OsString::from("--"));
        assert_eq!(args[3], OsString::from("sh"));
        assert_eq!(args[4], OsString::from("-c"));
        assert_eq!(args[5], OsString::from(VEO_CURL_SH_SCRIPT));
        assert_eq!(args[6], OsString::from("--"));
        assert_eq!(args[7], OsString::from(hostile_body));
        assert_eq!(args[8], OsString::from(hostile_url));
        assert_eq!(args[9], hostile_staged.as_os_str().to_os_string());

        // Confirm the shell script itself is a constant with zero dynamic interpolation and proper
        // curl flag ordering (-o "$3" before -- "$2").
        let script = args[5].to_string_lossy();
        assert!(!script.contains("$(id)"));
        assert!(!script.contains("whoami"));
        assert!(!script.contains("pwned"));
        assert!(!script.contains("example.invalid"));
        assert!(script.contains("curl -q --config -"));
        assert!(script.contains("--proto =https"));
        assert!(script.contains("--proto-redir =https"));
        assert!(script.contains("--connect-timeout 30"));
        assert!(script.contains("--max-time 180"));
        assert!(script.contains("unset GEMINI_API_KEY"));
        assert!(script.contains("--data-raw \"$1\" -o \"$3\" -- \"$2\""));
    }

    #[test]
    #[cfg(unix)]
    fn veo_sh_wrapper_streams_header_via_stdin_and_preserves_untrusted_metacharacters() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).expect("create fake bin dir");

        let fake_curl = bin_dir.join("curl");
        write_executable_script(
            &fake_curl,
            "#!/bin/sh\nset -eu\nif [ -n \"${GEMINI_API_KEY:-}\" ]; then\n  printf 'key_in_env' >&2\n  exit 99\nfi\ncat > \"$FAKE_CURL_DIR/stdin.txt\"\nprintf '%s\\000' \"$@\" > \"$FAKE_CURL_DIR/argv.bin\"\n",
        );

        let pwn_marker = tmp.path().join("pwned-marker");
        let hostile_body = format!(
            "{{\"prompt\":\"$(touch {}) `whoami` \\\"; echo pwned $GEMINI_API_KEY @/etc/passwd\"}}",
            pwn_marker.display()
        );
        let target_url = "https://example.invalid/veo:predictLongRunning";
        let staged = tmp.path().join("staged-output.mp4");
        let staged_str = staged.to_string_lossy().into_owned();

        let with_key_args = build_veo_with_key_args(&hostile_body, target_url, &staged);
        let sh_program = &with_key_args[3];
        let sh_args = &with_key_args[4..];

        let api_key_placeholder = "test-veo-placeholder-value";
        let path_env = format!("{}:/usr/bin:/bin", bin_dir.display());
        let out = Command::new(sh_program)
            .args(sh_args)
            .env("PATH", &path_env)
            .env("FAKE_CURL_DIR", tmp.path())
            .env("GEMINI_API_KEY", api_key_placeholder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("execute veo sh wrapper");

        assert!(
            out.status.success(),
            "veo sh wrapper failed unexpectedly: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !pwn_marker.exists(),
            "shell metacharacter command substitution executed unexpectedly"
        );

        let stdin_received =
            std::fs::read_to_string(tmp.path().join("stdin.txt")).expect("read curl stdin");
        assert_eq!(
            stdin_received,
            format!("header = \"x-goog-api-key: {api_key_placeholder}\"\n")
        );

        let raw_argv = std::fs::read(tmp.path().join("argv.bin")).expect("read curl argv");
        let curl_argv: Vec<String> = raw_argv
            .split(|&b| b == 0)
            .filter(|slice| !slice.is_empty())
            .map(|slice| String::from_utf8_lossy(slice).into_owned())
            .collect();

        assert_eq!(
            curl_argv,
            vec![
                "-q".to_owned(),
                "--config".to_owned(),
                "-".to_owned(),
                "-sS".to_owned(),
                "--fail-with-body".to_owned(),
                "--proto".to_owned(),
                "=https".to_owned(),
                "--proto-redir".to_owned(),
                "=https".to_owned(),
                "--connect-timeout".to_owned(),
                "30".to_owned(),
                "--max-time".to_owned(),
                "180".to_owned(),
                "-X".to_owned(),
                "POST".to_owned(),
                "-H".to_owned(),
                "Content-Type: application/json".to_owned(),
                "-w".to_owned(),
                "%{http_code}".to_owned(),
                "--data-raw".to_owned(),
                hostile_body,
                "-o".to_owned(),
                staged_str,
                "--".to_owned(),
                target_url.to_owned(),
            ]
        );
        for arg in &curl_argv {
            assert!(
                !arg.contains(api_key_placeholder),
                "api key leaked into curl argv: {arg}"
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn veo_sh_wrapper_fails_closed_on_empty_or_malformed_api_keys_without_invoking_curl() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).expect("create fake bin dir");

        let invoked_flag = tmp.path().join("curl-invoked.flag");
        let fake_curl = bin_dir.join("curl");
        write_executable_script(
            &fake_curl,
            "#!/bin/sh\nset -eu\nprintf 'invoked' > \"$FAKE_CURL_INVOKED\"\n",
        );

        let staged = tmp.path().join("staged.mp4");
        let with_key_args = build_veo_with_key_args("{}", VEO_OFFICIAL_API_URL, &staged);
        let sh_program = &with_key_args[3];
        let sh_args = &with_key_args[4..];
        let path_env = format!("{}:/usr/bin:/bin", bin_dir.display());

        let invalid_cases: Vec<(&str, Option<&str>, &str)> = vec![
            ("unset", None, "unused-sentinel"),
            ("empty", Some(""), "unused-sentinel"),
            ("newline", Some("placeholder-nl\nheader = evil"), "placeholder-nl"),
            ("carriage-return", Some("placeholder-cr\rX-Evil: 1"), "placeholder-cr"),
            ("tab", Some("placeholder-tab\tvalue"), "placeholder-tab"),
            ("soh-c0", Some("placeholder-c0\x01value"), "placeholder-c0"),
            ("esc-c0", Some("placeholder-esc\x1b[31m"), "placeholder-esc"),
            ("del", Some("placeholder-del\x7fvalue"), "placeholder-del"),
            ("double-quote", Some("placeholder-dq\" -o /tmp/x"), "placeholder-dq"),
            ("backslash", Some("placeholder-bs\\value"), "placeholder-bs"),
            ("whitespace-only", Some("   "), "unused-sentinel"),
            ("embedded-space", Some("placeholder-sp extra"), "placeholder-sp"),
            ("non-ascii", Some("placeholder-utf8\u{00e9}"), "placeholder-utf8"),
        ];

        for (label, maybe_key, leak_probe) in invalid_cases {
            let mut cmd = Command::new(sh_program);
            cmd.args(sh_args)
                .env("PATH", &path_env)
                .env("FAKE_CURL_INVOKED", &invoked_flag)
                .env_remove("GOOGLE_AI_API_KEY")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            match maybe_key {
                Some(key) => {
                    cmd.env("GEMINI_API_KEY", key);
                }
                None => {
                    cmd.env_remove("GEMINI_API_KEY");
                }
            }
            let out = cmd.output().expect("run sh wrapper for invalid key case");
            assert!(
                !out.status.success(),
                "invalid key case '{label}' must exit non-zero"
            );
            assert!(
                !invoked_flag.exists(),
                "invalid key case '{label}' must not invoke curl"
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stdout.is_empty(),
                "invalid key case '{label}' must not print stdout: {stdout}"
            );
            assert!(
                stderr.contains("GEMINI_API_KEY"),
                "invalid key case '{label}' must fail via GEMINI_API_KEY validation, not shell syntax: {stderr}"
            );
            assert!(
                !stderr.contains(leak_probe),
                "invalid key case '{label}' leaked key material into stderr: {stderr}"
            );
        }
    }

    #[test]
    fn veo_errors_omit_untrusted_messages_and_previews() {
        for raw in [
            r#"{"error":{"message":"probe-value","status":"probe-value"}}"#,
            r#"{"unexpected":"probe-value"}"#,
        ] {
            assert!(
                !parse_veo_json_envelope(raw)
                    .unwrap_err()
                    .to_string()
                    .contains("probe-value")
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn veo_sh_wrapper_supports_google_ai_api_key_and_unsets_both_keys() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).expect("create fake bin dir");

        let fake_curl = bin_dir.join("curl");
        write_executable_script(
            &fake_curl,
            "#!/bin/sh\nset -eu\nif [ -n \"${GEMINI_API_KEY:-}\" ] || [ -n \"${GOOGLE_AI_API_KEY:-}\" ]; then\n  printf 'key_in_env' >&2\n  exit 99\nfi\ncat > \"$FAKE_CURL_DIR/stdin.txt\"\n",
        );

        let staged = tmp.path().join("staged.mp4");
        let with_key_args = build_veo_with_key_args_for_key(
            "GOOGLE_AI_API_KEY",
            &["{}".into(), VEO_OFFICIAL_API_URL.into(), staged.into()],
        );
        assert_eq!(with_key_args[1], OsString::from("GOOGLE_AI_API_KEY"));
        let sh_program = &with_key_args[3];
        let sh_args = &with_key_args[4..];
        let path_env = format!("{}:/usr/bin:/bin", bin_dir.display());
        let out = Command::new(sh_program)
            .args(sh_args)
            .env("PATH", &path_env)
            .env("FAKE_CURL_DIR", tmp.path())
            .env_remove("GEMINI_API_KEY")
            .env("GOOGLE_AI_API_KEY", "test-google-placeholder")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("run sh wrapper with GOOGLE_AI_API_KEY");
        assert!(
            out.status.success(),
            "GOOGLE_AI_API_KEY wrapper failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdin_received =
            std::fs::read_to_string(tmp.path().join("stdin.txt")).expect("read curl stdin");
        assert_eq!(
            stdin_received,
            "header = \"x-goog-api-key: test-google-placeholder\"\n"
        );
    }

    #[test]
    fn parse_veo_predict_long_running_operation_and_error_envelopes() {
        let op_json = r#"{
            "name": "models/veo-3.1-generate-preview/operations/op-12345",
            "done": false,
            "metadata": {
                "@type": "type.googleapis.com/google.ai.generativelanguage.v1beta.GenerateVideosMetadata",
                "progressPercent": 15
            }
        }"#;
        let (name, answer) = parse_veo_json_envelope(op_json).expect("valid operation envelope");
        assert_eq!(name, "models/veo-3.1-generate-preview/operations/op-12345");
        assert_eq!(answer["metadata"]["progressPercent"], 15);

        // Also supports `operation` field name.
        let op_alt = r#"{"operation": "operations/alt-99", "done": true}"#;
        let (name, answer) = parse_veo_json_envelope(op_alt).expect("alt operation envelope");
        assert_eq!((name.as_str(), &answer["done"]), ("operations/alt-99", &true.into()));

        // JSON error object without operation name returns redacted RenderFailed.
        let token_like = format!("{}{}", concat!("AI", "za"), "FakeErrorSecret");
        let err_json = format!(
            r#"{{"error": {{"code": 403, "status": "PERMISSION_DENIED", "message": "denied at /var/home/alice/x {token_like}"}}}}"#
        );
        let err = parse_veo_json_envelope(&err_json).expect_err("error envelope must return Err");
        let err_msg = err.to_string();
        assert!(matches!(err, CodeFilmError::RenderFailed(_)));
        assert!(err_msg.contains("403"));
        assert!(!err_msg.contains(&token_like));
        assert!(!err_msg.contains("/var/home/alice"));
    }

    #[test]
    #[cfg(unix)]
    fn validate_flow_manifest_confines_reference_assets_and_supports_home_alias() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_root = tmp.path().join("var_home_real");
        let proj = real_root.join("proj");
        std::fs::create_dir_all(proj.join("characters")).expect("characters dir");
        std::fs::write(proj.join("characters/host.png"), b"png").expect("host.png");

        let home_alias = tmp.path().join("home_alias");
        std::os::unix::fs::symlink(&real_root, &home_alias).expect("home alias");

        let outside = tmp.path().join("outside.png");
        std::fs::write(&outside, b"png").expect("outside");
        std::os::unix::fs::symlink(&outside, proj.join("characters/escape_link.png"))
            .expect("escape symlink");

        let mk_manifest = |assets: Vec<String>| FlowProjectManifest {
            schema_version: 1,
            project_title: "Flow Test".to_owned(),
            continuity_notes: "Clean framing".to_owned(),
            shots: vec![FlowShotPacket {
                shot_id: "shot-01".to_owned(),
                title: "Shot 1".to_owned(),
                mode: FlowShotMode::IngredientsToVideo,
                prompt: "Calm studio framing".to_owned(),
                negative_prompt: "watermark".to_owned(),
                aspect_ratio: "16:9".to_owned(),
                duration_sec: 6,
                reference_assets: assets,
                camera_motion: "tripod".to_owned(),
            }],
        };

        // Valid relative and home-alias absolute paths inside project_dir pass with zero errors.
        let good = mk_manifest(vec![
            "characters/host.png".to_owned(),
            home_alias
                .join("proj/characters/host.png")
                .to_string_lossy()
                .into_owned(),
        ]);
        let good_report = validate_flow_manifest(&good, &proj);
        assert!(good_report.ok, "expected ok report, got {:?}", good_report.errors);
        assert_eq!(good_report.warnings.len(), 0);

        // Outside absolute path, traversal, and escaping symlink all fail validation!
        for bad_asset in [
            "/etc/passwd".to_owned(),
            "../outside.png".to_owned(),
            "characters/escape_link.png".to_owned(),
            outside.to_string_lossy().into_owned(),
        ] {
            let bad_report = validate_flow_manifest(&mk_manifest(vec![bad_asset.clone()]), &proj);
            assert!(
                !bad_report.ok,
                "expected validation error for escaping asset {bad_asset}"
            );
        }
    }
}
