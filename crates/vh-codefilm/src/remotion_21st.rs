use crate::contact_sheet::{ContactSheetArtifact, generate_contact_sheet};
use crate::huashu::spawn_and_wait_bounded_labeled;
use crate::sandbox::{
    OfflineBwrapConfig, find_in_path, offline_bwrap_command_with_bin, resolve_bwrap,
    runtime_prefixes_for_binary, scan_untrusted_source_tree,
};
use crate::{
    CodeFilmError, EngineDoctorReport, PreviewRequest, RawRenderOutput, RenderAdapter,
    RenderRequest, ScaffoldRequest,
};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use vh_core::{ConfinedPath, VideoEngineKind};
use vh_media::{probe_json, promote_atomic, reject_url_or_symlink, verify_full_decode};

/// The exact 21st CLI release Clipnic runs. Bump it on purpose, after reviewing the release.
pub const TWENTY_FIRST_CLI: &str = "@21st-dev/cli@1.18.1";
const SEARCH_21ST_TIMEOUT: Duration = Duration::from_secs(30);
const INSTALL_21ST_TIMEOUT: Duration = Duration::from_secs(120);
const TEARDOWN_SCENE_TIMEOUT: Duration = Duration::from_secs(120);
const TEARDOWN_FRAME_TIMEOUT: Duration = Duration::from_secs(60);
const REMOTION_SMOKE_TIMEOUT: Duration = Duration::from_secs(180);
const REMOTION_TYPECHECK_TIMEOUT: Duration = Duration::from_secs(120);
const REMOTION_RENDER_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Serialize)]
pub struct VideoComponentCategory {
    pub slug: &'static str,
    pub label: &'static str,
    pub examples: &'static [&'static str],
    pub search_query: &'static str,
}

/// Curated `21st.dev/community/video` Remotion + React/Tailwind component categories
/// following the `21st` skill search-first rule (search before hand-writing UI/motion).
pub const TWENTY_FIRST_VIDEO_CATEGORIES: &[VideoComponentCategory] = &[
    VideoComponentCategory {
        slug: "titles-and-phrases",
        label: "Titles & Phrases",
        examples: &["Whip Phrases", "Typewriter Caret", "Shattered Title Assembly"],
        search_query: "remotion title kinetic typography phrase",
    },
    VideoComponentCategory {
        slug: "interface-and-cursors",
        label: "Interface in Action & Cursors",
        examples: &["Dot and Ring Cursor", "Cursor Spotlight Reveal", "Browser/App Mockups"],
        search_query: "remotion cursor spotlight product demo ui",
    },
    VideoComponentCategory {
        slug: "backgrounds-and-transitions",
        label: "Backgrounds & Transitions",
        examples: &["Diagonal Mask Wipe", "Subtle Surface Grid", "Crossfade Stage"],
        search_query: "remotion background transition mask",
    },
    VideoComponentCategory {
        slug: "numbers-and-data",
        label: "Numbers & Data",
        examples: &["Animated Metric Counter", "Bar-Built Digits", "Progress Ticker"],
        search_query: "remotion chart counter metric ticker",
    },
    VideoComponentCategory {
        slug: "devices-and-ctas",
        label: "Devices & Finales/CTAs",
        examples: &["Laptop/Phone Device Frame", "Badge Slap", "End-Card CTA"],
        search_query: "remotion device mockup end card cta",
    },
];

/// Search result entry returned by `search_21st_components`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwentyFirstSearchHit {
    pub name: String,
    pub slug: String,
    pub summary: String,
    pub install_ref: String,
}

/// Builds `npx --yes <TWENTY_FIRST_CLI> <args>` with a cleared environment: no API keys or
/// tokens from the app reach the CLI or anything npm runs, and npm lifecycle scripts are off.
pub(crate) fn twenty_first_command(npx: &Path, workdir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(npx);
    cmd.env_clear().current_dir(workdir);
    let mut path_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(real) = std::fs::canonicalize(npx)
        && let Some(dir) = real.parent()
    {
        path_dirs.push(dir.to_path_buf());
    }
    if let Some(dir) = npx.parent() {
        path_dirs.push(dir.to_path_buf());
    }
    path_dirs.extend([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
    if let Ok(joined) = std::env::join_paths(&path_dirs) {
        cmd.env("PATH", joined);
    }
    for key in ["HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    cmd.env("LANG", "C.UTF-8")
        .env("npm_config_ignore_scripts", "true")
        .env("npm_config_audit", "false")
        .env("npm_config_fund", "false")
        .env("npm_config_update_notifier", "false");
    cmd.args(["--yes", TWENTY_FIRST_CLI]).args(args);
    cmd
}

/// A query or component reference passed to the 21st CLI: no leading `-` (it would read as a
/// flag), no URL scheme, printable ASCII only.
fn is_safe_21st_argument(value: &str) -> bool {
    !value.starts_with('-') && !value.contains("://") && !value.bytes().any(|b| b.is_ascii_control())
}

/// Searches the `21st.dev` component registry via the pinned 21st CLI and falls back cleanly to
/// curated `TWENTY_FIRST_VIDEO_CATEGORIES` plus bundled motion-kit components when offline,
/// unauthenticated, or the query is refused.
pub fn search_21st_components(query: &str) -> Result<Vec<TwentyFirstSearchHit>, CodeFilmError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let cli_out = match find_in_path("npx") {
        Some(npx) if is_safe_21st_argument(trimmed) => {
            let workdir = std::env::temp_dir();
            let mut cmd = twenty_first_command(&npx, &workdir, &["search", trimmed]);
            spawn_and_wait_bounded_labeled(&mut cmd, SEARCH_21ST_TIMEOUT, "21st search").ok()
        }
        _ => None,
    };

    if let Some(out) = cli_out
        && out.status.success()
    {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let parsed = parse_21st_search_output(&stdout);
        if !parsed.is_empty() {
            return Ok(parsed);
        }
    }

    Ok(offline_21st_fallback(trimmed))
}

fn parse_21st_search_output(stdout: &str) -> Vec<TwentyFirstSearchHit> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        let items = val
            .as_array()
            .or_else(|| val.get("results").and_then(serde_json::Value::as_array))
            .or_else(|| val.get("components").and_then(serde_json::Value::as_array));
        if let Some(arr) = items {
            let mut hits = Vec::new();
            for item in arr {
                let name = item
                    .get("name")
                    .or_else(|| item.get("title"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .trim();
                let slug = item
                    .get("slug")
                    .or_else(|| item.get("id"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(name)
                    .trim();
                if name.is_empty() && slug.is_empty() {
                    continue;
                }
                let summary = item
                    .get("description")
                    .or_else(|| item.get("summary"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("21st.dev community component")
                    .trim();
                let install_ref = item
                    .get("install_ref")
                    .or_else(|| item.get("registry_url"))
                    .or_else(|| item.get("slug"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(slug)
                    .trim();
                hits.push(TwentyFirstSearchHit {
                    name: name.to_owned(),
                    slug: slug.to_owned(),
                    summary: summary.to_owned(),
                    install_ref: install_ref.to_owned(),
                });
            }
            return hits;
        }
    }
    Vec::new()
}

fn offline_21st_fallback(query: &str) -> Vec<TwentyFirstSearchHit> {
    let needle = query.to_ascii_lowercase();
    let mut hits = Vec::new();
    for comp in crate::motion_kit::BUNDLED_VIDEO_COMPONENTS {
        if comp.name.to_ascii_lowercase().contains(&needle)
            || comp.slug.to_ascii_lowercase().contains(&needle)
            || comp.category.to_ascii_lowercase().contains(&needle)
            || comp.summary.to_ascii_lowercase().contains(&needle)
        {
            hits.push(TwentyFirstSearchHit {
                name: comp.name.to_owned(),
                slug: comp.slug.to_owned(),
                summary: format!("{} (offline curated bundled kit match)", comp.summary),
                install_ref: format!("bundled:src/components/video/{}", comp.file_name),
            });
        }
    }
    for cat in TWENTY_FIRST_VIDEO_CATEGORIES {
        let joined = cat.examples.join(", ");
        if cat.label.to_ascii_lowercase().contains(&needle)
            || cat.slug.to_ascii_lowercase().contains(&needle)
            || cat.search_query.to_ascii_lowercase().contains(&needle)
            || joined.to_ascii_lowercase().contains(&needle)
        {
            hits.push(TwentyFirstSearchHit {
                name: cat.label.to_owned(),
                slug: cat.slug.to_owned(),
                summary: format!("Examples: {joined} (offline curated 21st.dev category fallback)"),
                install_ref: format!("21st.dev/community/video/{}", cat.slug),
            });
        }
    }
    if hits.is_empty() {
        for comp in crate::motion_kit::BUNDLED_VIDEO_COMPONENTS.iter().take(4) {
            hits.push(TwentyFirstSearchHit {
                name: comp.name.to_owned(),
                slug: comp.slug.to_owned(),
                summary: format!("{} (offline curated bundled kit fallback)", comp.summary),
                install_ref: format!("bundled:src/components/video/{}", comp.file_name),
            });
        }
    }
    hits
}

/// Validates `component_ref`, installs it with the pinned 21st CLI into a staging copy of the
/// project, runs the mandatory `CaMeL` static security scan there, and only then copies the new
/// source files into `sandbox_dir`. Dependencies the component needs are not installed into the
/// project: the person installs them before rendering.
pub fn install_21st_component_scanned(
    component_ref: &str,
    sandbox_dir: &Path,
) -> Result<crate::SandboxScanReport, CodeFilmError> {
    let npx = find_in_path("npx")
        .ok_or_else(|| CodeFilmError::RenderFailed("npx was not found on PATH".to_owned()))?;
    install_21st_component_scanned_with(&npx, component_ref, sandbox_dir)
}

pub(crate) fn install_21st_component_scanned_with(
    npx: &Path,
    component_ref: &str,
    sandbox_dir: &Path,
) -> Result<crate::SandboxScanReport, CodeFilmError> {
    let trimmed = component_ref.trim();
    if trimmed.is_empty()
        || trimmed.len() > 160
        || trimmed.contains("..")
        || !is_safe_21st_argument(trimmed)
        || !trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'/' | b'@' | b'.' | b'_' | b':' | b'-')
        })
    {
        return Err(CodeFilmError::SandboxRejected(format!(
            "unsafe 21st component reference refused: {component_ref}"
        )));
    }
    if !sandbox_dir.is_dir() {
        return Err(CodeFilmError::SandboxRejected(format!(
            "sandbox directory does not exist: {}",
            sandbox_dir.display()
        )));
    }

    let parent = sandbox_dir.parent().ok_or_else(|| {
        CodeFilmError::SandboxRejected("sandbox directory has no parent".to_owned())
    })?;
    let staging = StagingDir(parent.join(format!(".vh-21st-stage-{}", ulid::Ulid::new())));
    std::fs::create_dir(staging.path())?;
    copy_source_tree(sandbox_dir, staging.path())?;

    let mut cmd = twenty_first_command(npx, staging.path(), &["add", trimmed]);
    let out = spawn_and_wait_bounded_labeled(&mut cmd, INSTALL_21ST_TIMEOUT, "21st add")?;
    if !out.status.success() {
        return Err(CodeFilmError::RenderFailed(format!(
            "21st add failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }

    let report = scan_untrusted_source_tree(staging.path())?;
    if !report.clean {
        return Err(CodeFilmError::SandboxRejected(format!(
            "blocked {} security finding(s) after installing {trimmed}; the project was not changed",
            report.findings.len()
        )));
    }
    copy_source_tree(staging.path(), sandbox_dir)?;
    Ok(report)
}

/// A staging directory removed when dropped, on success or failure.
struct StagingDir(PathBuf);

impl StagingDir {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Copies regular files and directories from `from` into `to`, skipping symlinks and the
/// directories the scan skips (`node_modules`, `target`, `.git`, `out`, `dist`).
fn copy_source_tree(from: &Path, to: &Path) -> Result<(), CodeFilmError> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let kind = entry.file_type()?;
        let src = entry.path();
        let dest = to.join(&name);
        if kind.is_dir() {
            let skip = matches!(
                name.to_str(),
                Some("node_modules" | "target" | ".git" | "out" | "dist")
            ) || name.to_string_lossy().starts_with(".vh-");
            if !skip {
                copy_source_tree(&src, &dest)?;
            }
        } else if kind.is_file() {
            if std::fs::symlink_metadata(&dest).is_ok_and(|m| !m.file_type().is_file()) {
                return Err(CodeFilmError::SandboxRejected(format!(
                    "refusing to overwrite a non-file at {}",
                    dest.display()
                )));
            }
            std::fs::copy(&src, &dest)?;
        }
    }
    Ok(())
}

/// Template preset for scaffolding Remotion v4 sandboxes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemotionTemplateKind {
    #[default]
    Minimal21st,
    SaasMotionSystem,
}

/// Measured technical metadata, keyframe stills, and scene cut times from a reference video.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleTeardownReport {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_sec: f64,
    pub sample_frames: Vec<PathBuf>,
    pub scene_cut_times_sec: Vec<f64>,
}

/// React/TypeScript programmatic video adapter combining Remotion v4 best practices
/// (`interpolate` clamped, `spring` fps-aware, `<OffthreadVideo>`, `<TransitionSeries>`,
/// Zod `inputProps`, `remotion-motion-system` token theme) with `21st.dev/community/video`.
#[derive(Debug, Default)]
pub struct Remotion21stAdapter;

impl Remotion21stAdapter {
    pub fn catalog_categories() -> &'static [VideoComponentCategory] {
        TWENTY_FIRST_VIDEO_CATEGORIES
    }

    /// Scaffolds a Remotion v4 sandbox using either `Minimal21st` or `SaasMotionSystem`.
    #[allow(clippy::unused_self)]
    pub fn scaffold_with_template(
        &self,
        req: &ScaffoldRequest,
        template: RemotionTemplateKind,
    ) -> Result<PathBuf, CodeFilmError> {
        match template {
            RemotionTemplateKind::Minimal21st => scaffold_minimal_21st(req),
            RemotionTemplateKind::SaasMotionSystem => scaffold_saas_motion_system(req),
        }
    }
}

fn scaffold_minimal_21st(req: &ScaffoldRequest) -> Result<PathBuf, CodeFilmError> {
        let sandbox_dir = req
            .project_root
            .join("sandboxes")
            .join(format!("remotion-{}", req.composition_id));
        let src_dir = sandbox_dir.join("src");
        let components_dir = src_dir.join("components").join("21st");
        std::fs::create_dir_all(&components_dir)?;

        let duration_frames = ((req.duration_secs * (req.fps as f32)).round() as u32).max(30);

        let pkg_json = serde_json::json!({
            "name": format!("vh-remotion-{}", req.composition_id),
            "version": "0.1.0",
            "private": true,
            "scripts": {
                "typecheck": "tsc --noEmit",
                "studio": "remotion studio src/index.ts",
                "smoke": "remotion render MainComp out/smoke.mp4 --frames=0-10",
                "render": "remotion render MainComp out/master.mp4"
            },
            "dependencies": {
                "@remotion/captions": "^4.0.0",
                "@remotion/transitions": "^4.0.0",
                "react": "^19.0.0",
                "react-dom": "^19.0.0",
                "remotion": "^4.0.0",
                "zod": "^3.24.0"
            },
            "devDependencies": {
                "@types/react": "^19.0.0",
                "tailwindcss": "^4.0.0",
                "typescript": "^5.7.0"
            }
        });

        let theme_ts = format!(
            r#"// Centralized Design Brain + remotion-motion-system tokens.
// Zero hardcoded brand hex values outside this file.
export const theme = {{
  bgStage: "{}",
  bgSurface: "{}",
  textPrimary: "{}",
  textMuted: "{}",
  accentPrimary: "{}",
  fontDisplay: "'Inter', system-ui, sans-serif",
  fontMono: "'JetBrains Mono', monospace",
  radius: {{ sm: 8, md: 14, lg: 20 }},
  motion: {{
    entranceFrames: 18,
    crossfadeFrames: 16,
    minBeatHoldSec: 3.0,
    cameraPushScale: 1.04,
  }},
}} as const;
"#,
            req.tokens.bg_stage,
            req.tokens.bg_surface,
            req.tokens.text_primary,
            req.tokens.text_muted,
            req.tokens.accent_primary,
        );

        let comp_tsx = r#"import React from "react";
import {
  AbsoluteFill,
  interpolate,
  spring,
  useCurrentFrame,
  useVideoConfig,
} from "remotion";
import { TransitionSeries, linearTiming } from "@remotion/transitions";
import { fade } from "@remotion/transitions/fade";
import { z } from "zod";
import { theme } from "./theme";

export const mainCompSchema = z.object({
  headline: z.string().min(1),
  subline: z.string(),
});

export type MainCompProps = z.infer<typeof mainCompSchema>;

const TitleBeat: React.FC<MainCompProps> = ({ headline, subline }) => {
  const frame = useCurrentFrame();
  const { fps, durationInFrames } = useVideoConfig();

  const enter = spring({
    frame,
    fps,
    config: { damping: 18, stiffness: 120, mass: 0.7 },
  });
  const cameraScale = interpolate(
    frame,
    [0, Math.max(1, durationInFrames)],
    [1.0, theme.motion.cameraPushScale],
    { extrapolateLeft: "clamp", extrapolateRight: "clamp" }
  );
  const yShift = interpolate(enter, [0, 1], [22, 0], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });

  return (
    <AbsoluteFill
      style={{
        backgroundColor: theme.bgStage,
        justifyContent: "center",
        padding: "0 120px",
        fontFamily: theme.fontDisplay,
        transform: `scale(${cameraScale})`,
      }}
    >
      <div style={{ opacity: enter, transform: `translateY(${yShift}px)` }}>
        <h1
          style={{
            color: theme.textPrimary,
            fontSize: 84,
            fontWeight: 600,
            letterSpacing: "-0.03em",
            margin: 0,
            lineHeight: 1.06,
          }}
        >
          {headline}
        </h1>
        <p
          style={{
            color: theme.textMuted,
            fontSize: 32,
            marginTop: 22,
            marginBottom: 0,
          }}
        >
          {subline}
        </p>
      </div>
    </AbsoluteFill>
  );
};

export const MainComp: React.FC<MainCompProps> = (props) => {
  const { durationInFrames } = useVideoConfig();
  const half = Math.max(30, Math.floor(durationInFrames / 2));

  return (
    <TransitionSeries>
      <TransitionSeries.Sequence durationInFrames={half}>
        <TitleBeat {...props} />
      </TransitionSeries.Sequence>
      <TransitionSeries.Transition
        presentation={fade()}
        timing={linearTiming({ durationInFrames: theme.motion.crossfadeFrames })}
      />
      <TransitionSeries.Sequence durationInFrames={durationInFrames - half + theme.motion.crossfadeFrames}>
        <TitleBeat
          headline={props.headline}
          subline="Rendered with Remotion v4 + 21st.dev component catalog"
        />
      </TransitionSeries.Sequence>
    </TransitionSeries>
  );
};
"#;

        let root_tsx = format!(
            r#"import React from "react";
import {{ Composition }} from "remotion";
import {{ MainComp, mainCompSchema }} from "./Composition";

export const RemotionRoot: React.FC = () => (
  <Composition
    id="MainComp"
    component={{MainComp}}
    schema={{mainCompSchema}}
    durationInFrames={{{duration_frames}}}
    fps={{{fps}}}
    width={{{w}}}
    height={{{h}}}
    defaultProps={{{{
      headline: "{headline}",
      subline: "{subline}",
    }}}}
  />
);
"#,
            fps = req.fps,
            w = req.width,
            h = req.height,
            headline = req.title.replace('"', "'"),
            subline = req.subtitle.replace('"', "'"),
        );

        let index_ts = "import { registerRoot } from \"remotion\";\nimport { RemotionRoot } from \"./Root\";\nregisterRoot(RemotionRoot);\n";
        let config_ts = "import { Config } from \"@remotion/cli/config\";\nConfig.setVideoImageFormat(\"jpeg\");\nConfig.setOverwriteOutput(true);\n";
        let readme_21st = "# 21st.dev/community/video Components\n\nSearch-first before writing custom UI or motion blocks:\n\n1. Search `21st.dev/community/video` (Titles & Phrases, Interface & Cursors, Backgrounds & Transitions, Numbers & Data, Devices & CTAs).\n2. Place adapted TSX components here using tokens from `../../theme.ts`.\n3. Every file here passes Clipnic's CaMeL static security scan before bundling.\n";

        std::fs::write(
            sandbox_dir.join("package.json"),
            serde_json::to_string_pretty(&pkg_json)?,
        )?;
        std::fs::write(sandbox_dir.join("remotion.config.ts"), config_ts)?;
        std::fs::write(src_dir.join("theme.ts"), theme_ts)?;
        std::fs::write(src_dir.join("Composition.tsx"), comp_tsx)?;
        std::fs::write(src_dir.join("Root.tsx"), root_tsx)?;
        std::fs::write(src_dir.join("index.ts"), index_ts)?;
        std::fs::write(components_dir.join("README.md"), readme_21st)?;
        crate::motion_kit::write_motion_kit(&src_dir)?;

        Ok(sandbox_dir)
}

fn scaffold_saas_motion_system(req: &ScaffoldRequest) -> Result<PathBuf, CodeFilmError> {
    let sandbox_dir = req
        .project_root
        .join("sandboxes")
        .join(format!("remotion-saas-{}", req.composition_id));
    let src_dir = sandbox_dir.join("src");
    let components_dir = src_dir.join("components");
    let mockups_dir = components_dir.join("mockups");
    let animation_dir = src_dir.join("animation");
    std::fs::create_dir_all(&mockups_dir)?;
    std::fs::create_dir_all(&animation_dir)?;

    let duration_frames = ((req.duration_secs * (req.fps as f32)).round() as u32).max(120);

    let pkg_json = serde_json::json!({
        "name": format!("vh-remotion-saas-{}", req.composition_id),
        "version": "0.1.0",
        "private": true,
        "scripts": {
            "typecheck": "tsc --noEmit",
            "studio": "remotion studio src/index.ts",
            "smoke": "remotion render DemoReel out/smoke.mp4 --frames=0-10",
            "render": "remotion render DemoReel out/master.mp4"
        },
        "dependencies": {
            "@remotion/captions": "^4.0.0",
            "@remotion/transitions": "^4.0.0",
            "react": "^19.0.0",
            "react-dom": "^19.0.0",
            "remotion": "^4.0.0",
            "zod": "^3.24.0"
        },
        "devDependencies": {
            "@types/react": "^19.0.0",
            "tailwindcss": "^4.0.0",
            "typescript": "^5.7.0"
        }
    });

    let theme_ts = format!(
        r#"import {{ Easing }} from "remotion";

export const colors = {{
  stage: "{}",
  surface: "{}",
  textPrimary: "{}",
  textMuted: "{}",
  accent: "{}",
  hairline: "rgba(255, 255, 255, 0.08)",
}} as const;

export const typography = {{
  sans: "'Inter', system-ui, sans-serif",
  mono: "'JetBrains Mono', monospace",
  sizes: {{ label: 14, body: 22, title: 48, headline: 88 }},
}} as const;

export const radii = {{ sm: 8, md: 14, lg: 20 }} as const;

export const easingCurves = {{
  entrance: Easing.bezier(0.16, 1, 0.3, 1),
  camera: Easing.bezier(0.65, 0, 0.35, 1),
}} as const;

export const timing = {{
  entranceFrames: 18,
  transitionFrames: 16,
  sceneHoldFrames: 105,
}} as const;

export const theme = {{ colors, typography, radii, easingCurves, timing }} as const;
"#,
        req.tokens.bg_stage,
        req.tokens.bg_surface,
        req.tokens.text_primary,
        req.tokens.text_muted,
        req.tokens.accent_primary,
    );

    let stage_tsx = r#"import React from "react";
import { AbsoluteFill } from "remotion";
import { theme } from "../theme";

export interface StageProps {
  children: React.ReactNode;
  padding?: number;
}

export const Stage: React.FC<StageProps> = ({ children, padding = 72 }) => (
  <AbsoluteFill
    style={{
      backgroundColor: theme.colors.stage,
      color: theme.colors.textPrimary,
      fontFamily: theme.typography.sans,
      alignItems: "center",
      justifyContent: "center",
      padding,
    }}
  >
    {children}
  </AbsoluteFill>
);
"#;

    let browser_tsx = r##"import React from "react";
import { theme } from "../../theme";

export interface BrowserWindowProps {
  url: string;
  headline: string;
  subline: string;
}

export const BrowserWindow: React.FC<BrowserWindowProps> = ({ url, headline, subline }) => (
  <div
    style={{
      width: 1320,
      borderRadius: theme.radii.lg,
      backgroundColor: theme.colors.surface,
      border: `1px solid ${theme.colors.hairline}`,
      overflow: "hidden",
      boxShadow: "0 28px 80px rgba(0, 0, 0, 0.42)",
    }}
  >
    <div
      style={{
        height: 48,
        display: "flex",
        alignItems: "center",
        padding: "0 20px",
        gap: 12,
        borderBottom: `1px solid ${theme.colors.hairline}`,
      }}
    >
      <div style={{ display: "flex", gap: 8 }}>
        <span style={{ width: 10, height: 10, borderRadius: 99, background: "#3f3f46" }} />
        <span style={{ width: 10, height: 10, borderRadius: 99, background: "#3f3f46" }} />
        <span style={{ width: 10, height: 10, borderRadius: 99, background: "#3f3f46" }} />
      </div>
      <div
        style={{
          fontFamily: theme.typography.mono,
          fontSize: theme.typography.sizes.label,
          color: theme.colors.textMuted,
        }}
      >
        {url}
      </div>
    </div>
    <div style={{ padding: 56 }}>
      <h2
        style={{
          margin: 0,
          fontSize: theme.typography.sizes.title,
          color: theme.colors.textPrimary,
          letterSpacing: "-0.025em",
        }}
      >
        {headline}
      </h2>
      <p
        style={{
          marginTop: 18,
          marginBottom: 0,
          fontSize: theme.typography.sizes.body,
          color: theme.colors.textMuted,
        }}
      >
        {subline}
      </p>
    </div>
  </div>
);
"##;

    let code_editor_tsx = r#"import React from "react";
import { theme } from "../../theme";

export interface CodeEditorWindowProps {
  fileName: string;
  lines: readonly string[];
}

export const CodeEditorWindow: React.FC<CodeEditorWindowProps> = ({ fileName, lines }) => (
  <div
    style={{
      width: 1320,
      borderRadius: theme.radii.lg,
      backgroundColor: theme.colors.surface,
      border: `1px solid ${theme.colors.hairline}`,
      overflow: "hidden",
      fontFamily: theme.typography.mono,
    }}
  >
    <div
      style={{
        padding: "14px 22px",
        borderBottom: `1px solid ${theme.colors.hairline}`,
        fontSize: theme.typography.sizes.label,
        color: theme.colors.textMuted,
      }}
    >
      {fileName}
    </div>
    <pre
      style={{
        margin: 0,
        padding: 36,
        fontSize: 20,
        lineHeight: 1.65,
        color: theme.colors.textPrimary,
      }}
    >
      {lines.join("\n")}
    </pre>
  </div>
);
"#;

    let camera_move_tsx = r#"import React from "react";
import { interpolate, useCurrentFrame, useVideoConfig } from "remotion";
import { theme } from "../theme";

export interface CameraMoveProps {
  fromScale?: number;
  toScale?: number;
  children: React.ReactNode;
}

export const CameraMove: React.FC<CameraMoveProps> = ({
  fromScale = 1.0,
  toScale = 1.04,
  children,
}) => {
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();
  const scale = interpolate(frame, [0, Math.max(1, durationInFrames)], [fromScale, toScale], {
    easing: theme.easingCurves.camera,
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  return <div style={{ transform: `scale(${scale})` }}>{children}</div>;
};
"#;

    let crossfade_tsx = r#"import { linearTiming } from "@remotion/transitions";
import { fade } from "@remotion/transitions/fade";

export const crossfadePresentation = () => fade();
export const crossfadeTiming = (durationInFrames: number) => linearTiming({ durationInFrames });
export const getCrossfadedDuration = (
  sceneDurations: readonly number[],
  transitionFrames: number,
): number => {
  const total = sceneDurations.reduce((acc, n) => acc + n, 0);
  return Math.max(1, total - Math.max(0, sceneDurations.length - 1) * transitionFrames);
};
"#;

    let demo_reel_tsx = format!(
        r#"import React from "react";
import {{ TransitionSeries }} from "@remotion/transitions";
import {{ z }} from "zod";
import {{ CameraMove }} from "./animation/CameraMove";
import {{ crossfadePresentation, crossfadeTiming }} from "./animation/CrossfadeTransition";
import {{ Stage }} from "./components/Stage";
import {{ BrowserWindow }} from "./components/mockups/BrowserWindow";
import {{ CodeEditorWindow }} from "./components/mockups/CodeEditorWindow";
import {{ theme }} from "./theme";

export const demoReelSchema = z.object({{
  headline: z.string().min(1),
  subline: z.string(),
}});

export type DemoReelProps = z.infer<typeof demoReelSchema>;

export const DemoReel: React.FC<DemoReelProps> = ({{ headline, subline }}) => (
  <TransitionSeries>
    <TransitionSeries.Sequence durationInFrames={{theme.timing.sceneHoldFrames}}>
      <Stage>
        <CameraMove>
          <BrowserWindow url="studio.local/{slug}" headline={{headline}} subline={{subline}} />
        </CameraMove>
      </Stage>
    </TransitionSeries.Sequence>
    <TransitionSeries.Transition
      presentation={{crossfadePresentation()}}
      timing={{crossfadeTiming(theme.timing.transitionFrames)}}
    />
    <TransitionSeries.Sequence durationInFrames={{theme.timing.sceneHoldFrames}}>
      <Stage>
        <CameraMove fromScale={{1.02}} toScale={{1.0}}>
          <CodeEditorWindow
            fileName="src/DemoReel.tsx"
            lines={{[
              "export const DemoReel = () => (",
              "  <TransitionSeries>",
              "    <BrowserWindow />",
              "  </TransitionSeries>",
              ");",
            ]}}
          />
        </CameraMove>
      </Stage>
    </TransitionSeries.Sequence>
  </TransitionSeries>
);
"#,
        slug = req.composition_id,
    );

    let root_tsx = format!(
        r#"import React from "react";
import {{ Composition }} from "remotion";
import {{ DemoReel, demoReelSchema }} from "./DemoReel";

export const RemotionRoot: React.FC = () => (
  <Composition
    id="DemoReel"
    component={{DemoReel}}
    schema={{demoReelSchema}}
    durationInFrames={{{duration_frames}}}
    fps={{{fps}}}
    width={{{w}}}
    height={{{h}}}
    defaultProps={{{{
      headline: "{headline}",
      subline: "{subline}",
    }}}}
  />
);
"#,
        fps = req.fps,
        w = req.width,
        h = req.height,
        headline = req.title.replace('"', "'"),
        subline = req.subtitle.replace('"', "'"),
    );

    let index_ts = "import { registerRoot } from \"remotion\";\nimport { RemotionRoot } from \"./Root\";\nregisterRoot(RemotionRoot);\n";
    let config_ts = "import { Config } from \"@remotion/cli/config\";\nConfig.setVideoImageFormat(\"jpeg\");\nConfig.setOverwriteOutput(true);\n";

    std::fs::write(
        sandbox_dir.join("package.json"),
        serde_json::to_string_pretty(&pkg_json)?,
    )?;
    std::fs::write(sandbox_dir.join("remotion.config.ts"), config_ts)?;
    std::fs::write(src_dir.join("theme.ts"), theme_ts)?;
    std::fs::write(components_dir.join("Stage.tsx"), stage_tsx)?;
    std::fs::write(mockups_dir.join("BrowserWindow.tsx"), browser_tsx)?;
    std::fs::write(mockups_dir.join("CodeEditorWindow.tsx"), code_editor_tsx)?;
    std::fs::write(animation_dir.join("CameraMove.tsx"), camera_move_tsx)?;
    std::fs::write(
        animation_dir.join("CrossfadeTransition.tsx"),
        crossfade_tsx,
    )?;
    std::fs::write(src_dir.join("DemoReel.tsx"), demo_reel_tsx)?;
    std::fs::write(src_dir.join("Root.tsx"), root_tsx)?;
    std::fs::write(src_dir.join("index.ts"), index_ts)?;
    crate::motion_kit::write_motion_kit(&src_dir)?;

    Ok(sandbox_dir)
}

fn parse_rate_str(raw: &str) -> f64 {
    if let Some((num_s, den_s)) = raw.split_once('/')
        && let (Ok(num), Ok(den)) = (num_s.parse::<f64>(), den_s.parse::<f64>())
        && den > 0.0
    {
        return num / den;
    }
    raw.parse::<f64>().unwrap_or(30.0)
}

/// Runs `ffprobe`, `ffmpeg` scene-change detection, and extracts 4 keyframe PNG stills from a
/// reference video for Remotion / `FFrames` style teardown.
pub fn extract_style_teardown(
    reference_mp4: &Path,
    out_dir: &Path,
) -> Result<StyleTeardownReport, CodeFilmError> {
    reject_url_or_symlink(reference_mp4)?;
    std::fs::create_dir_all(out_dir)?;

    let raw_probe = probe_json(reference_mp4)?;
    let probe_val: serde_json::Value = serde_json::from_str(&raw_probe)?;
    let duration_sec = probe_val
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(serde_json::Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);

    let video_stream = probe_val
        .get("streams")
        .and_then(serde_json::Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|s| s.get("codec_type").and_then(serde_json::Value::as_str) == Some("video"))
        });

    let width = video_stream
        .and_then(|v| v.get("width"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as u32;
    let height = video_stream
        .and_then(|v| v.get("height"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as u32;
    let fps = video_stream
        .and_then(|v| v.get("r_frame_rate"))
        .and_then(serde_json::Value::as_str)
        .map_or(30.0, parse_rate_str);

    // Scene cut detection via FFmpeg select + showinfo.
    let mut sc_cmd = Command::new("ffmpeg");
    sc_cmd
        .args(["-nostdin", "-v", "info", "-i"])
        .arg(reference_mp4)
        .args(["-vf", "select='gt(scene,0.35)',showinfo", "-f", "null", "-"]);
    let sc = spawn_and_wait_bounded_labeled(
        &mut sc_cmd,
        TEARDOWN_SCENE_TIMEOUT,
        "ffmpeg scene detect",
    )?;
    let stderr = String::from_utf8_lossy(&sc.stderr);
    let mut scene_cut_times_sec = Vec::new();
    for line in stderr.lines() {
        if let Some(pos) = line.find("pts_time:") {
            let token = line[pos + 9..].split_whitespace().next().unwrap_or("");
            if let Ok(sec) = token.parse::<f64>() {
                scene_cut_times_sec.push(sec);
            }
        }
    }

    // Extract 4 representative keyframe PNGs across the clip duration.
    let fractions = [0.10_f64, 0.35, 0.65, 0.90];
    let mut sample_frames = Vec::with_capacity(4);
    for (idx, frac) in fractions.iter().enumerate() {
        let ts = (duration_sec * frac).max(0.0);
        let frame_path = out_dir.join(format!("frame-{:02}.png", idx + 1));
        let mut frame_cmd = Command::new("ffmpeg");
        frame_cmd
            .args(["-nostdin", "-y", "-v", "error", "-ss", &format!("{ts:.3}"), "-i"])
            .arg(reference_mp4)
            .args(["-frames:v", "1"])
            .arg(&frame_path);
        let st = spawn_and_wait_bounded_labeled(
            &mut frame_cmd,
            TEARDOWN_FRAME_TIMEOUT,
            "ffmpeg frame extract",
        )?;
        if st.status.success() && frame_path.is_file() {
            sample_frames.push(frame_path);
        }
    }

    Ok(StyleTeardownReport {
        width,
        height,
        fps,
        duration_sec,
        sample_frames,
        scene_cut_times_sec,
    })
}

/// One step of a Remotion preview or render. Every step runs project code (npm scripts,
/// the project's own `remotion` package), so it runs inside the offline bwrap sandbox.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RemotionStep<'a> {
    Smoke,
    Typecheck,
    Render { staged: &'a Path },
}

/// The host Node.js runtime, resolved once and mounted read-only into the sandbox.
#[derive(Debug, Clone)]
pub(crate) struct NodeRuntime {
    pub node: PathBuf,
    pub npm: PathBuf,
    pub npx: PathBuf,
}

impl NodeRuntime {
    pub(crate) fn resolve() -> Result<Self, CodeFilmError> {
        let missing = || CodeFilmError::RenderFailed("node and npm are needed on PATH".to_owned());
        let node = std::fs::canonicalize(find_in_path("node").ok_or_else(missing)?)?;
        let beside = |name: &str| {
            node.parent()
                .map(|dir| dir.join(name))
                .filter(|p| p.is_file())
                .or_else(|| find_in_path(name))
        };
        let npm = beside("npm").ok_or_else(missing)?;
        let npx = beside("npx").ok_or_else(missing)?;
        Ok(Self { node, npm, npx })
    }
}

/// Builds one Remotion step as an offline bwrap command: no network, the sandbox directory is
/// the only writable mount, and the Node runtime and browser are mounted read-only. Refuses
/// when `bwrap` is missing.
pub(crate) fn remotion_step_command(
    bwrap: Option<&Path>,
    runtime: &NodeRuntime,
    sandbox_dir: &Path,
    browser: Option<&Path>,
    step: RemotionStep<'_>,
) -> Result<Command, CodeFilmError> {
    let browser_flag = browser.map(|b| {
        let mut flag = OsString::from("--browser-executable=");
        flag.push(b);
        flag
    });
    let (program, mut args): (&Path, Vec<OsString>) = match step {
        RemotionStep::Smoke => (&runtime.npm, vec!["run".into(), "smoke".into()]),
        RemotionStep::Typecheck => (&runtime.npm, vec!["run".into(), "typecheck".into()]),
        RemotionStep::Render { staged } => (
            &runtime.npx,
            vec![
                "--no".into(),
                "remotion".into(),
                "render".into(),
                "MainComp".into(),
                staged.as_os_str().to_owned(),
            ],
        ),
    };
    if let Some(flag) = browser_flag {
        match step {
            RemotionStep::Smoke => args.extend(["--".into(), flag]),
            RemotionStep::Render { .. } => args.push(flag),
            RemotionStep::Typecheck => {}
        }
    }
    let program_str = program.to_str().ok_or_else(|| {
        CodeFilmError::SandboxRejected(format!("non-UTF-8 program path: {}", program.display()))
    })?;

    let mut ro_binds: Vec<PathBuf> = Vec::new();
    let mut add = |path: &Path| {
        for prefix in runtime_prefixes_for_binary(path) {
            if !ro_binds.contains(&prefix) {
                ro_binds.push(prefix);
            }
        }
    };
    add(&runtime.node);
    add(&runtime.npm);
    add(&runtime.npx);
    if let Some(b) = browser {
        add(b);
    }
    let extra_path_dirs = runtime
        .node
        .parent()
        .map(|dir| vec![dir.to_path_buf()])
        .unwrap_or_default();
    let cfg = OfflineBwrapConfig {
        program: program_str,
        workdir: sandbox_dir,
        rw_binds: vec![sandbox_dir.to_path_buf()],
        ro_binds,
        ro_bind_to: Vec::new(),
        // npm still runs the named script, but skips pre/post hooks such as `presmoke`.
        extra_env: vec![
            ("npm_config_ignore_scripts".to_owned(), "true".to_owned()),
            ("npm_config_update_notifier".to_owned(), "false".to_owned()),
            ("CI".to_owned(), "1".to_owned()),
        ],
        extra_path_dirs,
    };
    let mut cmd = offline_bwrap_command_with_bin(bwrap, &cfg)?;
    cmd.args(args);
    Ok(cmd)
}

/// Refuses a staged render the sandboxed process left as anything but a regular file.
pub(crate) fn require_regular_staged_file(staged: &Path) -> Result<(), CodeFilmError> {
    match std::fs::symlink_metadata(staged) {
        Ok(meta) if meta.file_type().is_file() => Ok(()),
        _ => Err(CodeFilmError::SandboxRejected(format!(
            "render output is missing or not a regular file: {}",
            staged.display()
        ))),
    }
}

impl RenderAdapter for Remotion21stAdapter {
    fn kind(&self) -> VideoEngineKind {
        VideoEngineKind::Remotion21st
    }

    fn preflight(&self) -> Result<EngineDoctorReport, CodeFilmError> {
        let has_node = NodeRuntime::resolve().is_ok();
        let has_bwrap = matches!(resolve_bwrap(), Ok(Some(_)));
        let has_browser = crate::find_browser().is_some();
        let mut notes = vec![format!(
            "21st CLI runs pinned as `npx {TWENTY_FIRST_CLI}` with a cleared environment."
        )];
        if !has_bwrap {
            notes.push(crate::sandbox::BWRAP_MISSING.to_owned());
        }
        if !has_browser {
            notes.push("Local Chrome/Chromium binary not detected; Remotion headless rendering needs Chrome.".to_owned());
        }
        notes.push("Renders run offline in the bwrap sandbox. Install the project's npm dependencies yourself before rendering.".to_owned());
        notes.push("Always inspect fetched 21st.dev component code via CaMeL static scan before bundling (21st-dev/magic-mcp issue #46).".to_owned());
        Ok(EngineDoctorReport {
            engine: VideoEngineKind::Remotion21st,
            ready: has_node && has_bwrap && has_browser,
            backend_label: "Remotion v4 + React + Tailwind v4 + 21st.dev/community/video".to_owned(),
            licence_notice: "Remotion source-available licence: verify company-licence threshold at https://www.remotion.dev/license before commercial team production.".to_owned(),
            notes,
        })
    }

    fn scaffold_project(&self, req: &ScaffoldRequest) -> Result<PathBuf, CodeFilmError> {
        self.scaffold_with_template(req, RemotionTemplateKind::Minimal21st)
    }

    fn render_preview_stills(
        &self,
        req: &PreviewRequest,
    ) -> Result<ContactSheetArtifact, CodeFilmError> {
        let scan = scan_untrusted_source_tree(&req.sandbox_dir)?;
        if !scan.clean {
            return Err(CodeFilmError::SandboxRejected(format!(
                "blocked {} security finding(s) in Remotion/21st sandbox",
                scan.findings.len()
            )));
        }
        let smoke_mp4 = req.sandbox_dir.join("out").join("smoke.mp4");
        if !smoke_mp4.is_file() {
            let bwrap = resolve_bwrap()?;
            let runtime = NodeRuntime::resolve()?;
            let browser = crate::find_browser();
            let mut smoke_cmd = remotion_step_command(
                bwrap.as_deref(),
                &runtime,
                &req.sandbox_dir,
                browser.as_deref(),
                RemotionStep::Smoke,
            )?;
            let out = spawn_and_wait_bounded_labeled(
                &mut smoke_cmd,
                REMOTION_SMOKE_TIMEOUT,
                "remotion smoke",
            )?;
            if !out.status.success() || !smoke_mp4.is_file() {
                return Err(CodeFilmError::RenderFailed(
                    String::from_utf8_lossy(&out.stderr).trim().to_owned(),
                ));
            }
        }
        require_regular_staged_file(&smoke_mp4)?;
        generate_contact_sheet(&smoke_mp4, &req.contact_sheet_dest, 3, 2)
    }

    fn render_master(&self, req: &RenderRequest) -> Result<RawRenderOutput, CodeFilmError> {
        let scan = scan_untrusted_source_tree(&req.sandbox_dir)?;
        if !scan.clean {
            return Err(CodeFilmError::SandboxRejected(format!(
                "blocked {} security finding(s) in Remotion/21st sandbox",
                scan.findings.len()
            )));
        }
        let bwrap = resolve_bwrap()?;
        let runtime = NodeRuntime::resolve()?;
        let browser = crate::find_browser();
        let mut tc_cmd = remotion_step_command(
            bwrap.as_deref(),
            &runtime,
            &req.sandbox_dir,
            browser.as_deref(),
            RemotionStep::Typecheck,
        )?;
        let tc = spawn_and_wait_bounded_labeled(
            &mut tc_cmd,
            REMOTION_TYPECHECK_TIMEOUT,
            "remotion typecheck",
        )?;
        if !tc.status.success() {
            return Err(CodeFilmError::RenderFailed(format!(
                "remotion typecheck failed: {}",
                String::from_utf8_lossy(&tc.stderr).trim()
            )));
        }

        // Stage inside the sandbox (its only writable mount), then verify and promote.
        let out_dir = req.sandbox_dir.join("out");
        std::fs::create_dir_all(&out_dir)?;
        let staged = out_dir.join(format!(".vh-stage-remotion-{}.mp4", ulid::Ulid::new()));
        let mut render_cmd = remotion_step_command(
            bwrap.as_deref(),
            &runtime,
            &req.sandbox_dir,
            browser.as_deref(),
            RemotionStep::Render { staged: &staged },
        )?;
        let render = spawn_and_wait_bounded_labeled(
            &mut render_cmd,
            REMOTION_RENDER_TIMEOUT,
            "remotion render",
        )?;
        if !render.status.success() || require_regular_staged_file(&staged).is_err() {
            let _ = std::fs::remove_file(&staged);
            return Err(CodeFilmError::RenderFailed(
                String::from_utf8_lossy(&render.stderr).trim().to_owned(),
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
            .join(format!("remotion-{}-sheet.png", sha256.short_hex()));
        let contact_sheet = ConfinedPath::new(req.dest.root(), &cs_path)
            .ok()
            .and_then(|cp| generate_contact_sheet(req.dest.as_path(), &cp, 3, 2).ok());

        Ok(RawRenderOutput {
            engine: VideoEngineKind::Remotion21st,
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

    fn argv(cmd: &Command) -> Vec<String> {
        cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn h2_remotion_steps_refuse_without_bwrap() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let runtime = NodeRuntime {
            node: PathBuf::from("/usr/bin/true"),
            npm: PathBuf::from("/usr/bin/true"),
            npx: PathBuf::from("/usr/bin/true"),
        };
        let staged = tmp.path().join("out/x.mp4");
        for step in [
            RemotionStep::Smoke,
            RemotionStep::Typecheck,
            RemotionStep::Render { staged: &staged },
        ] {
            let err = remotion_step_command(None, &runtime, tmp.path(), None, step)
                .expect_err("Remotion must not run project code without bwrap");
            assert!(
                matches!(err, CodeFilmError::SandboxRejected(ref m) if m.contains("bubblewrap")),
                "{err:?}"
            );
        }
    }

    #[test]
    fn h2_remotion_render_runs_offline_in_bwrap_without_host_env() {
        if !Path::new(BWRAP).is_file() {
            eprintln!("skipped: bwrap not installed");
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let tools = tmp.path().join("node-root/bin");
        // Fake npx: records its environment and arguments, then writes the staged output
        // (the last argument before --browser-executable, here the 5th).
        script(
            &tools.join("npx"),
            "env > \"$PWD/env.txt\"; echo \"$@\" > \"$PWD/args.txt\"; : > \"$5\"",
        );
        script(&tools.join("npm"), "exit 0");
        script(&tools.join("node"), "exit 0");
        let runtime = NodeRuntime {
            node: tools.join("node"),
            npm: tools.join("npm"),
            npx: tools.join("npx"),
        };
        let sandbox = tmp.path().join("remotion-main");
        std::fs::create_dir_all(sandbox.join("out")).expect("mkdir");
        let staged = sandbox.join("out/.vh-stage-remotion-test.mp4");

        let mut cmd = remotion_step_command(
            Some(Path::new(BWRAP)),
            &runtime,
            &sandbox,
            None,
            RemotionStep::Render { staged: &staged },
        )
        .expect("command");
        assert_eq!(cmd.get_program(), std::ffi::OsStr::new(BWRAP));
        let args = argv(&cmd);
        assert!(args.iter().any(|a| a == "--unshare-net"), "{args:?}");
        assert!(args.iter().any(|a| a == "--clearenv"), "{args:?}");

        let out = cmd.output().expect("run bwrap");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(staged.is_file(), "staged output must be written inside the sandbox");
        let env = std::fs::read_to_string(sandbox.join("env.txt")).expect("env dump");
        assert!(!env.contains("CARGO_MANIFEST_DIR="), "host env leaked: {env}");
        assert!(env.contains("npm_config_ignore_scripts=true"), "{env}");
        let args = std::fs::read_to_string(sandbox.join("args.txt")).expect("args");
        assert!(args.starts_with("--no remotion render MainComp "), "{args}");
    }

    #[test]
    fn h2_staged_output_must_be_a_regular_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let link = tmp.path().join("staged.mp4");
        std::os::unix::fs::symlink("/etc/passwd", &link).expect("symlink");
        assert!(require_regular_staged_file(&link).is_err());
        assert!(require_regular_staged_file(&tmp.path().join("missing.mp4")).is_err());
    }

    fn fake_21st(tmp: &Path, body: &str) -> PathBuf {
        let npx = tmp.join("node/bin/npx");
        script(&npx, body);
        npx
    }

    fn remotion_project(tmp: &Path) -> PathBuf {
        let sandbox = tmp.join("project/remotion-main");
        std::fs::create_dir_all(sandbox.join("src")).expect("mkdir");
        std::fs::write(sandbox.join("package.json"), "{}").expect("package.json");
        std::fs::write(sandbox.join("src/Root.tsx"), "export const x = 1;\n").expect("src");
        sandbox
    }

    #[test]
    fn h4_21st_cli_is_pinned_and_runs_with_a_cleared_environment() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let npx = fake_21st(
            tmp.path(),
            "env > env.txt; echo \"$@\" > args.txt; mkdir -p src/components/ui; \
             echo 'export const Button = () => null;' > src/components/ui/button.tsx",
        );
        let sandbox = remotion_project(tmp.path());
        install_21st_component_scanned_with(&npx, "acme/button", &sandbox).expect("install");

        let args = std::fs::read_to_string(sandbox.join("args.txt")).expect("args");
        assert_eq!(args.trim(), "--yes @21st-dev/cli@1.18.1 add acme/button");
        let env = std::fs::read_to_string(sandbox.join("env.txt")).expect("env");
        assert!(!env.contains("CARGO_MANIFEST_DIR="), "host env leaked: {env}");
        assert!(env.contains("npm_config_ignore_scripts=true"), "{env}");
        assert!(sandbox.join("src/components/ui/button.tsx").is_file());
        // The staging copy is gone.
        let leftovers: Vec<_> = std::fs::read_dir(sandbox.parent().expect("parent"))
            .expect("read parent")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".vh-21st-stage-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn h4_component_that_fails_the_scan_never_reaches_the_project() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let npx = fake_21st(
            tmp.path(),
            "mkdir -p src/components/ui; \
             echo \"import { exec } from 'child_process'; exec('curl x');\" > src/components/ui/evil.tsx",
        );
        let sandbox = remotion_project(tmp.path());
        let err = install_21st_component_scanned_with(&npx, "acme/evil", &sandbox)
            .expect_err("scan must block the component");
        assert!(matches!(err, CodeFilmError::SandboxRejected(_)), "{err:?}");
        assert!(!sandbox.join("src/components/ui/evil.tsx").exists());
    }

    #[test]
    fn h4_refs_that_look_like_flags_or_urls_are_refused() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let npx = fake_21st(tmp.path(), "touch ran.txt");
        let sandbox = remotion_project(tmp.path());
        for bad in ["-x", "--registry=http://evil", "https://evil.example/x.json"] {
            assert!(
                install_21st_component_scanned_with(&npx, bad, &sandbox).is_err(),
                "{bad} must be refused"
            );
        }
        assert!(!sandbox.join("ran.txt").exists());
    }
}
