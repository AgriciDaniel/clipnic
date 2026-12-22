//! Unified 16-pillar local Studio Doctor snapshot (including all 5 Huashu Best One engines)
//! shared across Motion & Engines, Settings, and background startup checks.

use std::path::PathBuf;
use vh_codefilm::sculta::{ScultaAdapter, ScultaDoctorReport};
use vh_codefilm::{
    DarwinAdapter, DarwinDoctorReport, EngineDoctorReport, FlowDoctorReport, HuashuAdapter,
    HuashuDesignAdapter, HuashuDesignDoctorReport, HuashuDoctorReport, HuashuMotionAdapter,
    HuashuMotionDoctorReport, NuwaAdapter, NuwaDoctorReport,
};
use vh_core::EngineKind;
use vh_core::paid_video::VEO_SHUT_DOWN;
use vh_herdr::HerdrDetection;
use vh_media::MediaDoctorReport;
use vh_runtime::engine_installed;
use vh_vault::{StudioVault, VaultHealthReport};

/// Cached off-thread readiness reports for all 5 Huashu Best One engines.
/// Stored on `StudioApp` so `Motion & Engines` and `Settings` render instantaneously at 0 Hz
/// without ever spawning subprocesses on the GPUI UI thread.
#[derive(Debug, Clone, Default)]
pub struct HuashuSuiteDoctorSnapshot {
    pub motion: Option<HuashuMotionDoctorReport>,
    pub art_motion: Option<HuashuDoctorReport>,
    pub design: Option<HuashuDesignDoctorReport>,
    pub nuwa: Option<NuwaDoctorReport>,
    pub darwin: Option<DarwinDoctorReport>,
    /// Collected alongside the suite, excluded from the five Huashu counts.
    pub sculta: Option<ScultaDoctorReport>,
    pub probe_in_flight: bool,
}

impl HuashuSuiteDoctorSnapshot {
    /// Initial non-blocking state used on the UI thread while background doctor probes run.
    pub fn pending() -> Self {
        Self {
            probe_in_flight: true,
            ..Self::default()
        }
    }

    /// Number of Huashu Best One engines currently reporting `ready == true`.
    pub fn ready_count(&self) -> usize {
        [
            self.motion.as_ref().is_some_and(|r| {
                r.ready && r.om_doctor_output.as_ref().is_some_and(|o| o.ok)
            }),
            self.art_motion.as_ref().is_some_and(|r| r.ready),
            self.design.as_ref().is_some_and(|r| r.ready),
            self.nuwa.as_ref().is_some_and(|r| r.ready),
            self.darwin.as_ref().is_some_and(|r| r.ready),
        ]
        .into_iter()
        .filter(|&ok| ok)
        .count()
    }

    /// Returns `true` once all 5 Huashu Best One doctor probes have returned a snapshot.
    pub fn all_checked(&self) -> bool {
        self.motion.is_some()
            && self.art_motion.is_some()
            && self.design.is_some()
            && self.nuwa.is_some()
            && self.darwin.is_some()
    }
}

/// Runs all 5 Huashu Best One engine doctor probes concurrently on scoped background threads.
/// Call ONLY from a background worker thread, never on the GPUI UI thread.
pub fn probe_huashu_suite_doctor() -> HuashuSuiteDoctorSnapshot {
    std::thread::scope(|scope| {
        let t_sculta = scope.spawn(|| ScultaAdapter::default().doctor());
        let t_motion = scope.spawn(|| HuashuMotionAdapter::default().doctor());
        let t_art = scope.spawn(|| HuashuAdapter::default().doctor());
        let t_design = scope.spawn(|| HuashuDesignAdapter::default().doctor());
        let t_nuwa = scope.spawn(|| NuwaAdapter::default().doctor());
        let t_darwin = scope.spawn(|| DarwinAdapter::default().doctor());

        HuashuSuiteDoctorSnapshot {
            sculta: t_sculta.join().ok(),
            motion: t_motion.join().ok(),
            art_motion: t_art.join().ok(),
            design: t_design.join().ok(),
            nuwa: t_nuwa.join().ok(),
            darwin: t_darwin.join().ok(),
            probe_in_flight: false,
        }
    })
}

#[derive(Debug, Clone, Copy)]
pub struct SourceLink {
    pub label: &'static str,
    pub url: &'static str,
}

const MOTION_LINKS: &[SourceLink] = &[
    SourceLink {
        label: "Huashu Motion",
        url: "https://github.com/alchaincyf/huashu-motion",
    },
    SourceLink {
        label: "GSAP",
        url: "https://github.com/greensock/GSAP",
    },
    SourceLink {
        label: "Three.js",
        url: "https://github.com/mrdoob/three.js",
    },
];
const ART_LINKS: &[SourceLink] = &[SourceLink {
    label: "Huashu Art Motion",
    url: "https://github.com/alchaincyf/huashu-art-motion",
}];
const DESIGN_LINKS: &[SourceLink] = &[SourceLink {
    label: "Huashu Design",
    url: "https://github.com/alchaincyf/huashu-design",
}];
const NUWA_LINKS: &[SourceLink] = &[SourceLink {
    label: "Nuwa",
    url: "https://github.com/alchaincyf/nuwa-skill",
}];
const DARWIN_LINKS: &[SourceLink] = &[SourceLink {
    label: "Darwin",
    url: "https://github.com/alchaincyf/darwin-skill",
}];
const FFMPEG_LINKS: &[SourceLink] = &[SourceLink {
    label: "FFmpeg",
    url: "https://github.com/FFmpeg/FFmpeg",
}];
const ENGINES_LINKS: &[SourceLink] = &[
    SourceLink {
        label: "Antigravity CLI",
        url: "https://antigravity.google/product/antigravity-cli/",
    },
    SourceLink {
        label: "Claude Code",
        url: "https://github.com/anthropics/claude-code",
    },
    SourceLink {
        label: "Codex",
        url: "https://github.com/openai/codex",
    },
];
const HERDR_LINKS: &[SourceLink] = &[SourceLink {
    label: "Herdr",
    url: "https://github.com/herdrdev/herdr",
}];
const REMOTION_LINKS: &[SourceLink] = &[
    SourceLink {
        label: "Remotion",
        url: "https://github.com/remotion-dev/remotion",
    },
    SourceLink {
        label: "21st.dev",
        url: "https://21st.dev/community/video",
    },
];
const FFRAMES_LINKS: &[SourceLink] = &[SourceLink {
    label: "FFrames",
    url: "https://github.com/dmtrKovalenko/fframes",
}];
const MAXINE_LINKS: &[SourceLink] = &[SourceLink {
    label: "Maxine NIM clients",
    url: "https://github.com/NVIDIA-Maxine/nim-clients",
}];
const CAPTIONS_LINKS: &[SourceLink] = &[SourceLink {
    label: "Parakeet",
    url: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2",
}];
const SCULTA_LINKS: &[SourceLink] = &[SourceLink {
    label: "Sculta",
    url: "https://github.com/wrong-nebula/sculta",
}];
const FLOW_LINKS: &[SourceLink] = &[
    SourceLink {
        label: "Flow",
        url: "https://flow.google.com/",
    },
    SourceLink {
        label: "Veo API",
        url: "https://aistudio.google.com/docs/video",
    },
];

#[derive(Debug, Clone)]
pub struct PillarCheck {
    pub name: String,
    pub links: &'static [SourceLink],
    pub ok: bool,
    pub checking: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct StudioDoctorSnapshot {
    pub pillars: Vec<PillarCheck>,
    pub ready_count: usize,
}

// Keep raw CLI diagnostics and installation paths out of both views.
pub(crate) fn sculta_status(report: Option<&ScultaDoctorReport>) -> String {
    match report {
        Some(rep) if rep.ready => rep
            .version
            .as_deref()
            .map(|v| v.strip_prefix('v').unwrap_or(v))
            .filter(|v| {
                v.split('.')
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            .map_or_else(|| "Ready".to_owned(), |v| format!("Ready v{v}")),
        Some(_) => "Optional Install".to_owned(),
        None => "Checking...".to_owned(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn collect_studio_doctor(
    vault: &StudioVault,
    media: &MediaDoctorReport,
    fframes: &EngineDoctorReport,
    remotion: &EngineDoctorReport,
    vault_health: Option<&VaultHealthReport>,
    design_repo_count: usize,
    herdr: &HerdrDetection,
    flow: &FlowDoctorReport,
    huashu: &HuashuSuiteDoctorSnapshot,
) -> StudioDoctorSnapshot {
    let agy_ok = engine_installed(EngineKind::Agy);
    let claude_ok = engine_installed(EngineKind::Claude);
    let codex_ok = engine_installed(EngineKind::Codex);
    let engines_detail = format!(
        "agy: {} \u{00b7} claude: {} \u{00b7} codex: {}",
        yes_no(agy_ok),
        yes_no(claude_ok),
        yes_no(codex_ok)
    );

    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let polish_script = home.join(".claude/skills/video-polish/scripts/polish.sh");
    let podman_ok = bin_in_path("podman");
    let gpu_ok = !huashu.probe_in_flight && vh_media::nvidia_gpu_available();
    let polish_ok = polish_script.is_file() && podman_ok && gpu_ok;

    let (parakeet_ok, captions_detail) = vh_transcript::engine::doctor();

    let server_found = ["clipnic", "clipnic-mcp"].into_iter().any(|name| {
        bin_in_path(name)
            || std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
                .is_some_and(|path| vh_core::proc::executable_file(&path))
    });
    let brain_mcp = vault
        .root()
        .join("scripts")
        .join("brain_mcp_server.py")
        .is_file();

    let (vault_ok, vault_detail) = if let Some(h) = vault_health {
        (
            h.broken_paths.is_empty() && h.has_codex && h.has_hot_cache,
            format!(
                "{} specialists \u{00b7} {} skills \u{00b7} {} wiki notes \u{00b7} {} repos",
                h.agent_count, h.skill_count, h.wiki_note_count, design_repo_count
            ),
        )
    } else {
        (false, "Vault health check unavailable".to_owned())
    };

    let cli_21st = if bin_in_path("21st") {
        "21st CLI installed"
    } else {
        "21st on demand"
    };

    let huashu_motion_pillar = match huashu.motion.as_ref() {
        Some(rep) => {
            let om_ok = rep.om_doctor_output.as_ref().is_some_and(|o| o.ok);
            PillarCheck {
                name: "Huashu Motion (GSAP + Three.js)".to_owned(),
                links: MOTION_LINKS,
                ok: rep.ready && om_ok,
                checking: false,
                detail: format!(
                    "11 MIT templates \u{00b7} om.js doctor: {} \u{00b7} Node: {} \u{00b7} Chromium: {}",
                    yes_no(rep.engine_present && rep.node_available && om_ok),
                    yes_no(rep.node_available),
                    yes_no(rep.chromium_cache_present),
                ),
            }
        }
        None => PillarCheck {
            name: "Huashu Motion (GSAP + Three.js)".to_owned(),
            links: MOTION_LINKS,
            ok: false,
            checking: huashu.probe_in_flight,
            detail: "Check failed. Click Re-check to retry.".to_owned(),
        },
    };

    let huashu_art_pillar = match huashu.art_motion.as_ref() {
        Some(rep) => PillarCheck {
            name: "Huashu Art Motion (53 Styles \u{00b7} 8 Grammars)".to_owned(),
            links: ART_LINKS,
            ok: rep.ready,
            checking: false,
            detail: format!(
                "render.py: {} \u{00b7} Python: {} \u{00b7} Chromium: {} \u{00b7} sandbox: {}",
                yes_no(rep.engine_present),
                yes_no(rep.venv_present),
                yes_no(rep.chromium_cache_present),
                yes_no(rep.sandbox_runtime_available),
            ),
        },
        None => PillarCheck {
            name: "Huashu Art Motion (53 Styles \u{00b7} 8 Grammars)".to_owned(),
            links: ART_LINKS,
            ok: false,
            checking: huashu.probe_in_flight,
            detail: "Check failed. Click Re-check to retry.".to_owned(),
        },
    };

    let huashu_design_pillar = match huashu.design.as_ref() {
        Some(rep) => {
            let specimen_label = if rep.specimen_count > 0 {
                format!("{} MIT-safe specimens", rep.specimen_count)
            } else {
                "0 specimens detected".to_owned()
            };
            PillarCheck {
                name: "Huashu Design (Prototypes \u{00b7} Decks \u{00b7} Infographics)".to_owned(),
                links: DESIGN_LINKS,
                ok: rep.ready,
                checking: false,
                detail: format!(
                    "{specimen_label} \u{00b7} Probe: {} \u{00b7} Modules: {} \u{00b7} venv: {}",
                    yes_no(rep.engine_present && rep.capabilities_json.is_some()),
                    yes_no(rep.node_modules_present),
                    yes_no(rep.python_present),
                ),
            }
        }
        None => PillarCheck {
            name: "Huashu Design (Prototypes \u{00b7} Decks \u{00b7} Infographics)".to_owned(),
            links: DESIGN_LINKS,
            ok: false,
            checking: huashu.probe_in_flight,
            detail: "Check failed. Click Re-check to retry.".to_owned(),
        },
    };

    let nuwa_pillar = match huashu.nuwa.as_ref() {
        Some(rep) => PillarCheck {
            name: "Nuwa Persona Distiller (nuwa-skill)".to_owned(),
            links: NUWA_LINKS,
            ok: rep.ready,
            checking: false,
            detail: format!(
                "quality_check.py and helpers: {} \u{00b7} Python: {}",
                yes_no(rep.scripts_present),
                yes_no(rep.python_present),
            ),
        },
        None => PillarCheck {
            name: "Nuwa Persona Distiller (nuwa-skill)".to_owned(),
            links: NUWA_LINKS,
            ok: false,
            checking: huashu.probe_in_flight,
            detail: "Check failed. Click Re-check to retry.".to_owned(),
        },
    };

    let darwin_pillar = match huashu.darwin.as_ref() {
        Some(rep) => PillarCheck {
            name: "Darwin Skill Lab (darwin-skill)".to_owned(),
            links: DARWIN_LINKS,
            ok: rep.ready,
            checking: false,
            detail: format!(
                "darwin.py: {} \u{00b7} Capture: {} \u{00b7} venv: {} \u{00b7} Modules: {}",
                yes_no(rep.darwin_py_present),
                yes_no(rep.screenshot_mjs_present),
                yes_no(rep.python_present),
                yes_no(rep.node_modules_present),
            ),
        },
        None => PillarCheck {
            name: "Darwin Skill Lab (darwin-skill)".to_owned(),
            links: DARWIN_LINKS,
            ok: false,
            checking: huashu.probe_in_flight,
            detail: "Check failed. Click Re-check to retry.".to_owned(),
        },
    };

    let mut pillars = vec![
        huashu_motion_pillar,
        huashu_art_pillar,
        huashu_design_pillar,
        nuwa_pillar,
        darwin_pillar,
        PillarCheck {
            name: "FFmpeg / FFprobe + RAM Guard".to_owned(),
            links: FFMPEG_LINKS,
            ok: media.ffmpeg_ok && media.ffprobe_ok,
            checking: false,
            detail: format!(
                "FFmpeg: {} · FFprobe: {} · {:.1}/{:.1} GB free",
                yes_no(media.ffmpeg_ok),
                yes_no(media.ffprobe_ok),
                media.telemetry.available_ram_mb as f64 / 1024.0,
                media.telemetry.total_ram_mb as f64 / 1024.0
            ),
        },
        PillarCheck {
            name: "AI Engines (Streaming)".to_owned(),
            links: ENGINES_LINKS,
            ok: agy_ok || claude_ok || codex_ok,
            checking: false,
            detail: engines_detail,
        },
        PillarCheck {
            name: "Herdr Background Workers".to_owned(),
            links: HERDR_LINKS,
            ok: herdr.available,
            checking: false,
            detail: format!(
                "{} \u{00b7} workspace {}",
                herdr.version.as_deref().unwrap_or("not detected"),
                herdr.workspace
            ),
        },
        PillarCheck {
            name: "Remotion v4 + 21st.dev".to_owned(),
            links: REMOTION_LINKS,
            ok: remotion.ready,
            checking: false,
            detail: format!("Remotion: {} · {cli_21st}", yes_no(remotion.ready)),
        },
        PillarCheck {
            name: "FFrames (Native Rust)".to_owned(),
            links: FFRAMES_LINKS,
            ok: fframes.ready,
            checking: false,
            detail: if fframes.ready {
                fframes.backend_label.clone()
            } else {
                "Check Cargo, cargo-fframes and FFmpeg.".to_owned()
            },
        },
        PillarCheck {
            name: "NVIDIA Maxine Polish & GPU".to_owned(),
            links: MAXINE_LINKS,
            ok: polish_ok,
            checking: false,
            detail: format!(
                "polish.sh: {} \u{00b7} podman: {} \u{00b7} GPU: {}",
                yes_no(polish_script.is_file()),
                yes_no(podman_ok),
                yes_no(gpu_ok)
            ),
        },
        PillarCheck {
            name: "Captions (transcription)".to_owned(),
            links: CAPTIONS_LINKS,
            ok: parakeet_ok,
            checking: false,
            detail: captions_detail,
        },
        PillarCheck {
            name: if VEO_SHUT_DOWN.is_some() {
                "Google Flow Studio (Offline)"
            } else {
                "Google Flow Studio (Offline + Official Veo API)"
            }
            .to_owned(),
            // Without a model, the link to the paid API leads nowhere useful.
            links: if VEO_SHUT_DOWN.is_some() { &FLOW_LINKS[..1] } else { FLOW_LINKS },
            ok: flow.offline_scripts_ready,
            checking: false,
            detail: format!(
                "Offline scripts: {} \u{00b7} {}",
                yes_no(flow.offline_scripts_ready),
                VEO_SHUT_DOWN.map_or_else(
                    || format!("Veo API key: {}", yes_no(flow.gemini_api_key_present)),
                    |date| format!("Paid Veo: off, shut down by Google on {date}"),
                ),
            ),
        },
        PillarCheck {
            name: "Brainstein Studio Vault".to_owned(),
            links: &[],
            ok: vault_ok,
            checking: false,
            detail: vault_detail,
        },
        PillarCheck {
            name: "MCP 2.0 (2026-07-28) Servers".to_owned(),
            links: &[],
            ok: server_found && brain_mcp,
            checking: false,
            detail: format!(
                "Clipnic server: {} \u{00b7} Brain server: {}",
                yes_no(server_found),
                yes_no(brain_mcp)
            ),
        },
        PillarCheck {
            name: "Sculta (Pure-Rust 3D Engine)".to_owned(),
            links: SCULTA_LINKS,
            ok: huashu.sculta.as_ref().is_some_and(|rep| rep.ready),
            checking: huashu.probe_in_flight,
            detail: if huashu.sculta.is_none() && !huashu.probe_in_flight {
                "Check interrupted. Click Re-check to retry.".to_owned()
            } else {
                sculta_status(huashu.sculta.as_ref())
            },
        },
    ];

    for row in &mut pillars {
        row.detail = row.detail.replace(['`', '\n', '\r'], " ");
        if row.detail.chars().count() > 80 {
            row.detail = row.detail.chars().take(79).chain(['…']).collect();
        }
    }
    let ready_count = pillars.iter().filter(|c| c.ok).count();
    let mut snapshot = StudioDoctorSnapshot {
        pillars,
        ready_count,
    };
    if huashu.probe_in_flight {
        snapshot.set_pending(true);
    }
    snapshot
}

impl StudioDoctorSnapshot {
    pub fn set_pending(&mut self, pending: bool) {
        self.ready_count = 0;
        for row in &mut self.pillars {
            row.ok = false;
            row.checking = pending;
            if pending {
                "Checking tools (probing in background)"
            } else {
                "Check interrupted. Click Re-check to retry."
            }
            .clone_into(&mut row.detail);
        }
    }
}

fn yes_no(b: bool) -> &'static str {
    if b { "ready" } else { "missing" }
}

fn bin_in_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if vh_core::proc::executable_file(&candidate) {
            return true;
        }
    }
    false
}

#[cfg(test)]
pub(crate) fn sample_sculta() -> ScultaDoctorReport {
    ScultaDoctorReport {
        ready: true,
        sculta_bin: None,
        sculta_mcp_bin: None,
        version: Some("0.4.7".into()),
        pinned_version: "v0.4.7".into(),
        licence_notice: String::new(),
        install_dir: "/home/test/private".into(),
        notes: vec!["/home/test/private/sculta".into()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_core::VideoEngineKind;
    use vh_media::{GuardConfig, guard_telemetry};

    #[test]
    fn sculta_status_uses_cached_data_without_exposing_diagnostics() {
        let mut snapshot = HuashuSuiteDoctorSnapshot::pending();
        assert_eq!(sculta_status(snapshot.sculta.as_ref()), "Checking...");
        let report = snapshot.sculta.insert(sample_sculta());
        assert_eq!(sculta_status(Some(report)), "Ready v0.4.7");
        report.version = Some("/Users/test/private".into());
        assert_eq!(sculta_status(Some(report)), "Ready");
        report.ready = false;
        assert_eq!(sculta_status(Some(report)), "Optional Install");
        assert_eq!(snapshot.ready_count(), 0);
    }

    fn sample_media() -> MediaDoctorReport {
        MediaDoctorReport {
            ffmpeg_ok: true,
            ffprobe_ok: true,
            ffmpeg_version: "ffmpeg 7.1".to_owned(),
            telemetry: guard_telemetry(&GuardConfig::default()),
        }
    }

    fn sample_engine_report(engine: VideoEngineKind) -> EngineDoctorReport {
        EngineDoctorReport {
            engine,
            ready: true,
            backend_label: engine.label().to_owned(),
            licence_notice: "MIT".to_owned(),
            notes: Vec::new(),
        }
    }

    fn sample_ready_huashu() -> HuashuSuiteDoctorSnapshot {
        HuashuSuiteDoctorSnapshot {
            sculta: Some(sample_sculta()),
            motion: Some(HuashuMotionDoctorReport {
                ready: true,
                engine_root: PathBuf::from("engines/huashu-motion"),
                engine_present: true,
                node_available: true,
                chromium_cache_present: true,
                om_doctor_output: Some(vh_codefilm::HuashuCommandOutput {
                    command_label: "om doctor".to_owned(),
                    ok: true,
                    exit_code: 0,
                    stdout: "ok".to_owned(),
                    stderr: String::new(),
                    parsed_json: None,
                }),
                notes: Vec::new(),
            }),
            art_motion: Some(HuashuDoctorReport {
                engine_root: PathBuf::from("engines/huashu-art-motion"),
                engine_present: true,
                venv_python: PathBuf::from("venvs/huashu-suite/bin/python"),
                venv_present: true,
                chromium_cache_present: true,
                sandbox_runtime_available: true,
                ready: true,
                notes: Vec::new(),
            }),
            design: Some(HuashuDesignDoctorReport {
                ready: true,
                engine_root: PathBuf::from("engines/huashu-design"),
                engine_present: true,
                python_path: PathBuf::from("venvs/huashu-suite/bin/python"),
                python_present: true,
                node_available: true,
                node_modules_present: true,
                chromium_cache_present: true,
                specimen_count: 95,
                capabilities_json: Some(serde_json::json!({ "tier": "T2" })),
                notes: Vec::new(),
            }),
            nuwa: Some(NuwaDoctorReport {
                ready: true,
                engine_root: PathBuf::from("engines/nuwa-skill"),
                engine_present: true,
                scripts_present: true,
                python_path: PathBuf::from("venvs/huashu-suite/bin/python"),
                python_present: true,
                notes: Vec::new(),
            }),
            darwin: Some(DarwinDoctorReport {
                ready: true,
                engine_root: PathBuf::from("engines/darwin-skill"),
                engine_present: true,
                darwin_py_present: true,
                screenshot_mjs_present: true,
                python_path: PathBuf::from("venvs/huashu-suite/bin/python"),
                python_present: true,
                node_available: true,
                node_modules_present: true,
                chromium_cache_present: true,
                notes: Vec::new(),
            }),
            probe_in_flight: false,
        }
    }

    fn assert_source_links(snapshot: &StudioDoctorSnapshot) {
        let expected: &[(&str, &[&str])] = &[
            (
                "Huashu Motion",
                &[
                    "https://github.com/alchaincyf/huashu-motion",
                    "https://github.com/greensock/GSAP",
                    "https://github.com/mrdoob/three.js",
                ],
            ),
            (
                "Huashu Art",
                &["https://github.com/alchaincyf/huashu-art-motion"],
            ),
            (
                "Huashu Design",
                &["https://github.com/alchaincyf/huashu-design"],
            ),
            ("Nuwa", &["https://github.com/alchaincyf/nuwa-skill"]),
            ("Darwin", &["https://github.com/alchaincyf/darwin-skill"]),
            ("FFmpeg", &["https://github.com/FFmpeg/FFmpeg"]),
            (
                "AI Engines",
                &[
                    "https://antigravity.google/product/antigravity-cli/",
                    "https://github.com/anthropics/claude-code",
                    "https://github.com/openai/codex",
                ],
            ),
            ("Herdr", &["https://github.com/herdrdev/herdr"]),
            (
                "Remotion",
                &[
                    "https://github.com/remotion-dev/remotion",
                    "https://21st.dev/community/video",
                ],
            ),
            ("FFrames", &["https://github.com/dmtrKovalenko/fframes"]),
            ("NVIDIA", &["https://github.com/NVIDIA-Maxine/nim-clients"]),
            (
                "Captions",
                &["https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2"],
            ),
            (
                "Google Flow",
                // Without the paid API while its model is shut down.
                &["https://flow.google.com/"],
            ),
            ("Brainstein", &[]),
            ("MCP", &[]),
            ("Sculta", &["https://github.com/wrong-nebula/sculta"]),
        ];
        assert_eq!(snapshot.pillars.len(), expected.len());
        for (row, (name, urls)) in snapshot.pillars.iter().zip(expected) {
            assert!(row.name.starts_with(name));
            if *name == "Captions" && !row.checking {
                assert_eq!((row.ok, row.detail.clone()), vh_transcript::engine::doctor());
            }
            let actual: Vec<_> = row.links.iter().map(|link| link.url).collect();
            assert!(actual.iter().all(|url| url.starts_with("https://")));
            assert_eq!(actual, *urls, "{name}");
        }
    }

    #[test]
    fn the_doctor_does_not_report_a_paid_veo_api_that_is_shut_down() {
        let Some(date) = VEO_SHUT_DOWN else {
            return;
        };
        // Everything is in place, a key included.
        let flow = FlowDoctorReport {
            offline_scripts_ready: true,
            gemini_api_key_present: true,
            browser_automation_disabled: true,
            notes: Vec::new(),
        };
        let snapshot = collect_studio_doctor(
            &StudioVault::new(PathBuf::from("studio-vault")),
            &sample_media(),
            &sample_engine_report(VideoEngineKind::FFrames),
            &sample_engine_report(VideoEngineKind::Remotion21st),
            None,
            0,
            &HerdrDetection {
                available: false,
                version: None,
                workspace: "clipnic".to_owned(),
                binary_path: None,
                socket_path: None,
            },
            &flow,
            &sample_ready_huashu(),
        );
        let row = snapshot
            .pillars
            .iter()
            .find(|row| row.name.starts_with("Google Flow"))
            .expect("a Google Flow row");
        assert!(row.ok, "offline planning works");
        let shown = format!("{} {}", row.name, row.detail);
        assert!(!shown.contains("Veo API"), "{shown}");
        assert!(row.detail.ends_with(&format!("Paid Veo: off, shut down by Google on {date}")), "{shown}");
        assert!(row.links.iter().all(|link| link.label != "Veo API"));
    }

    #[test]
    fn studio_doctor_surfaces_all_five_huashu_pillars_pending_and_ready() {
        let vault = StudioVault::new(PathBuf::from("studio-vault"));
        let media = sample_media();
        let fframes = sample_engine_report(VideoEngineKind::FFrames);
        let remotion = sample_engine_report(VideoEngineKind::Remotion21st);
        let herdr = HerdrDetection {
            available: true,
            version: Some("herdr 0.3.2".to_owned()),
            workspace: "clipnic".to_owned(),
            binary_path: None,
            socket_path: None,
        };
        let flow = FlowDoctorReport {
            offline_scripts_ready: true,
            gemini_api_key_present: false,
            browser_automation_disabled: true,
            notes: Vec::new(),
        };

        let pending = HuashuSuiteDoctorSnapshot::pending();
        assert!(pending.probe_in_flight);
        assert_eq!(pending.ready_count(), 0);
        assert!(!pending.all_checked());

        let snap_pending = collect_studio_doctor(
            &vault,
            &media,
            &fframes,
            &remotion,
            None,
            0,
            &herdr,
            &flow,
            &pending,
        );
        assert_source_links(&snap_pending);
        assert_eq!(snap_pending.ready_count, 0);
        assert!(snap_pending.pillars.iter().all(|row| row.checking && !row.ok));
        assert_eq!(snap_pending.pillars.len(), 16);
        for p in &snap_pending.pillars[..5] {
            assert!(p.checking, "pillar `{}` must mark checking while pending", p.name);
            assert!(!p.ok);
            assert!(!p.detail.contains('\u{2013}') && !p.detail.contains('\u{2014}'));
        }

        let ready = sample_ready_huashu();
        assert_eq!(ready.ready_count(), 5);
        assert!(ready.all_checked());

        let snap_ready = collect_studio_doctor(
            &vault,
            &media,
            &fframes,
            &remotion,
            None,
            307,
            &herdr,
            &flow,
            &ready,
        );
        assert_source_links(&snap_ready);
        assert!(snap_ready.pillars.iter().all(|row| {
            row.detail.chars().count() <= 85 && !row.detail.contains('`')
        }));
        assert_eq!(snap_ready.pillars.len(), 16);
        assert!(pending.sculta.is_none());
        assert!(snap_pending.pillars[15].checking);
        let sculta = &snap_ready.pillars[15];
        assert!(sculta.ok && !sculta.checking);
        assert_eq!(sculta.detail, "Ready v0.4.7");
        assert_eq!(sculta.links[0].label, "Sculta");
        for p in &snap_ready.pillars[..5] {
            assert!(p.ok, "pillar `{}` should be ready", p.name);
            assert!(!p.checking);
            assert!(!p.detail.contains("/var/home/"));
            assert!(!p.name.contains('\u{2013}') && !p.name.contains('\u{2014}'));
            assert!(!p.detail.contains('\u{2013}') && !p.detail.contains('\u{2014}'));
        }
        assert!(snap_ready.pillars[0].detail.contains("11 MIT templates"));
        assert!(snap_ready.pillars[0].detail.contains("om.js doctor: ready"));
        assert!(snap_ready.pillars[1].detail.contains("render.py: ready"));
        assert!(snap_ready.pillars[2].detail.contains("95 MIT-safe specimens"));
        assert!(snap_ready.pillars[3].detail.contains("quality_check.py"));
        assert!(snap_ready.pillars[4].detail.contains("darwin.py: ready"));
        // Verify vault fallback never leaks raw vault root paths.
        assert!(!snap_ready.pillars[13].detail.contains("studio-vault"));

        // Verify om_doctor_output = None fails closed instead of reporting om.js doctor: ready.
        let mut no_om_output = ready.clone();
        if let Some(ref mut m) = no_om_output.motion {
            m.om_doctor_output = None;
        }
        let snap_no_om = collect_studio_doctor(
            &vault,
            &media,
            &fframes,
            &remotion,
            None,
            0,
            &herdr,
            &flow,
            &no_om_output,
        );
        assert!(!snap_no_om.pillars[0].ok);
        assert!(snap_no_om.pillars[0].detail.contains("om.js doctor: missing"));

        // Verify specimen_count == 0 reports 0 honestly instead of fabricating 95.
        let mut zero_specimens = ready.clone();
        if let Some(ref mut d) = zero_specimens.design {
            d.specimen_count = 0;
        }
        let snap_zero_spec = collect_studio_doctor(
            &vault,
            &media,
            &fframes,
            &remotion,
            None,
            0,
            &herdr,
            &flow,
            &zero_specimens,
        );
        assert!(snap_zero_spec.pillars[2].detail.contains("0 specimens detected"));
        assert!(!snap_zero_spec.pillars[2].detail.contains("95 MIT-safe"));

        // Verify failed probe (None + probe_in_flight=false) does not stay stuck in checking state.
        let failed = HuashuSuiteDoctorSnapshot::default();
        let snap_failed = collect_studio_doctor(
            &vault,
            &media,
            &fframes,
            &remotion,
            None,
            0,
            &herdr,
            &flow,
            &failed,
        );
        for p in &snap_failed.pillars[..5] {
            assert!(!p.checking);
            assert!(!p.ok);
            assert!(p.detail.contains("Re-check"));
        }
    }
}
