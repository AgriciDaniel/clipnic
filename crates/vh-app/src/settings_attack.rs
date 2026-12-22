//! Settings tab adversarial review suite (`st-review`).
//!
//! Failing tests (`attack_*`) are kept intentionally as executable evidence of
//! defects in Settings, Doctor, Defaults, and MCP setup without modifying
//! product code in this lane. Passing tests (`held_*`) verify invariants that
//! held under testing.

use crate::defaults::{StudioDefaults, default_model_for, effort_words, mode_words};
use crate::doctor::{HuashuSuiteDoctorSnapshot, collect_studio_doctor};
use crate::state::{NavSection, RenderSpeedPreset, StudioApp};
use crate::theme::{Palette, apply_studio_theme};
use crate::views::settings::{effective_defaults, posix_single_quote, start_label};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{ScrollDelta, gpui, point, px, size};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vh_codefilm::{
    DarwinAdapter, EngineDoctorReport, FFramesAdapter, FlowDoctorReport, HuashuAdapter,
    NuwaAdapter, RenderAdapter as _, flow_doctor,
};
use vh_core::{EngineKind, ExecutionMode, ReasoningEffort, VideoEngineKind};
use vh_herdr::HerdrDetection;
use vh_mcp::StudioEventBus;
use vh_media::{GuardConfig, MediaDoctorReport, guard_telemetry};
use vh_vault::StudioVault;

/// Serializes tests that temporarily adjust process environment variables (`HOME`, `PATH`, etc.).
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Set in a process that runs a single test.
const ALONE: &str = "CLIPNIC_TEST_ALONE";

/// Runs the named test of this file in a process of its own. Returns false in that process, where
/// the test goes on, and true in the first one, where it is done.
fn ran_alone(test: &str) -> bool {
    if std::env::var_os(ALONE).is_some() {
        return false;
    }
    let out = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", &format!("settings_attack::{test}")])
        .env(ALONE, "1")
        .output()
        .expect("run the test in its own process");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{test}:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    true
}

struct EnvGuard {
    saved: Vec<(String, Option<OsString>)>,
}

impl EnvGuard {
    /// The environment belongs to the whole process, and so to every test running in it: a media
    /// test that starts `ffmpeg` while `PATH` holds a fake one fails or waits for a minute.
    fn new() -> Self {
        assert!(
            std::env::var_os(ALONE).is_some(),
            "call `ran_alone` first: only a process with one test may change its environment"
        );
        Self { saved: Vec::new() }
    }

    fn set(&mut self, key: &str, value: impl AsRef<std::ffi::OsStr>) {
        self.record(key);
        // SAFETY: protected by `ENV_LOCK` for all env-mutating tests in this module.
        unsafe { std::env::set_var(key, value) };
    }

    fn remove(&mut self, key: &str) {
        self.record(key);
        // SAFETY: protected by `ENV_LOCK` for all env-mutating tests in this module.
        unsafe { std::env::remove_var(key) };
    }

    fn record(&mut self, key: &str) {
        if !self.saved.iter().any(|(k, _)| k == key) {
            self.saved.push((key.to_owned(), std::env::var_os(key)));
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, prev) in self.saved.drain(..).rev() {
            // SAFETY: protected by `ENV_LOCK` for all env-mutating tests in this module.
            unsafe {
                match prev {
                    Some(v) => std::env::set_var(&key, v),
                    None => std::env::remove_var(&key),
                }
            }
        }
    }
}

fn temp_dir(prefix: &str) -> tempfile::TempDir {
    let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let _ = std::fs::create_dir_all(&base);
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&base)
        .expect("tempdir in TMPDIR")
}

fn draw(win: &mut gpui::VisualTestContext) {
    win.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn open_app_at(
    cx: &mut gpui::TestAppContext,
    vault_root: PathBuf,
    init_dark: bool,
) -> (
    gpui::Entity<StudioApp>,
    &mut gpui::VisualTestContext,
    StudioVault,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        apply_studio_theme(init_dark, None, cx);
    });
    let vault = StudioVault::new(vault_root);
    let bus = Arc::new(StudioEventBus::new());
    let v = vault.clone();
    let (view, win) = cx.add_window_view(|window, cx| StudioApp::new(v, bus, window, cx));
    win.simulate_resize(size(px(1600.0), px(1000.0)));
    draw(win);
    (view, win, vault)
}

fn wait_doctor_settled(
    view: &gpui::Entity<StudioApp>,
    win: &mut gpui::VisualTestContext,
    max_wait: Duration,
) -> bool {
    let start = Instant::now();
    while start.elapsed() < max_wait {
        let done = view.update_in(win, |app, _, _| {
            app.tick_background();
            !app.huashu_doctor.probe_in_flight
        });
        if done {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn sample_media() -> MediaDoctorReport {
    MediaDoctorReport {
        ffmpeg_ok: true,
        ffprobe_ok: true,
        ffmpeg_version: "ffmpeg 7.1".to_owned(),
        telemetry: guard_telemetry(&GuardConfig::default()),
    }
}

fn sample_engine(engine: VideoEngineKind) -> EngineDoctorReport {
    EngineDoctorReport {
        engine,
        ready: true,
        backend_label: engine.label().to_owned(),
        licence_notice: "MIT".to_owned(),
        notes: Vec::new(),
    }
}

fn sample_herdr() -> HerdrDetection {
    HerdrDetection {
        available: true,
        version: Some("herdr 0.9.5".to_owned()),
        workspace: "clipnic".to_owned(),
        binary_path: None,
        socket_path: None,
    }
}

fn sample_flow() -> FlowDoctorReport {
    FlowDoctorReport {
        offline_scripts_ready: true,
        gemini_api_key_present: false,
        browser_automation_disabled: true,
        notes: Vec::new(),
    }
}

#[cfg(unix)]
fn write_executable(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("mkdir parent");
    }
    std::fs::write(path, body).expect("write script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod 755");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn built_vh_binary() -> PathBuf {
    repo_root().join("target/debug/clipnic")
}

/// Clicks through the Advanced Settings viewport by scrolling `dy` pixels first if needed.
fn click_at(win: &mut gpui::VisualTestContext, x: f32, y: f32) {
    win.simulate_click(point(px(x), px(y)), gpui::Modifiers::default());
    draw(win);
}

fn scroll_settings(win: &mut gpui::VisualTestContext, dy: f32) {
    win.simulate_event(gpui::ScrollEvent {
        position: point(px(900.0), px(500.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
        ..Default::default()
    });
    draw(win);
}

fn read_clipboard_text(win: &mut gpui::VisualTestContext) -> Option<String> {
    win.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()))
}

// ============================================================================
// BROKEN: controls fail, clobber state, or contradict user actions
// ============================================================================

#[cfg(unix)]
#[gpui::test]
fn attack_copy_dry_run_command_fails_outside_repo_because_vault_flag_missing(
    cx: &mut gpui::TestAppContext,
) {
    if ran_alone("attack_copy_dry_run_command_fails_outside_repo_because_vault_flag_missing") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-dryrun-");
    let fake_home = tmp.path().join("home");
    let fake_cwd = tmp.path().join("elsewhere");
    let vault_dir = repo_root().join("studio-vault");
    std::fs::create_dir_all(&fake_home).expect("fake home");
    std::fs::create_dir_all(&fake_cwd).expect("fake cwd");

    let vh_bin = built_vh_binary();
    assert!(
        vh_bin.is_file(),
        "expected built clipnic binary at {} (run cargo build -p vh-cli)",
        vh_bin.display()
    );

    let mut env = EnvGuard::new();
    env.set("HOME", &fake_home);
    env.set("CLIPNIC_INSTALL_HOME", &fake_home);
    let path_prefix = vh_bin.parent().expect("clipnic dir");
    let cur_path = std::env::var_os("PATH").unwrap_or_default();
    let new_path = std::env::join_paths(
        std::iter::once(path_prefix.to_path_buf()).chain(std::env::split_paths(&cur_path)),
    )
    .expect("join PATH");
    env.set("PATH", new_path);

    let (view, win, _) = open_app_at(cx, vault_dir.clone(), true);
    view.update_in(win, |app, _, cx| {
        app.active_section = NavSection::Settings;
        app.shell.advanced = true;
        cx.notify();
    });
    draw(win);
    win.run_until_parked();
    draw(win);

    // Scroll past the `Advanced` disclosure header (y~618) so clicks cannot collapse Advanced.
    scroll_settings(win, -720.0);
    let mut copied = None;
    'scan: for x in [1110.0_f32, 1140.0_f32, 1075.0_f32] {
        for y in (120..880).step_by(18) {
            click_at(win, x, y as f32);
            let hit = view.read_with(win, |app, _| {
                app.copied_feedback_key
                    .as_ref()
                    .is_some_and(|(k, _)| k.as_ref() == "set-mcp-install-dryrun")
            });
            if hit {
                copied = read_clipboard_text(win);
                break 'scan;
            }
        }
    }
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    let cmd = copied.expect("Copy Dry-Run button should copy a command to clipboard");
    assert!(
        cmd.contains("--dry-run"),
        "copied command should be dry-run, got: {cmd}"
    );
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(&cmd)
        .current_dir(&fake_cwd)
        .env("HOME", &fake_home)
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .output()
        .expect("run copied dry-run command");
    assert!(
        cmd.contains("--vault") && out.status.success(),
        "Copy Dry-Run command `{cmd}` omits --vault and fails from {} with exit={:?}: stdout={} stderr={}",
        fake_cwd.display(),
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).trim(),
        String::from_utf8_lossy(&out.stderr).trim()
    );
}

#[gpui::test]
fn attack_defaults_pills_capture_stale_state_and_clobber_other_settings(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-stale-base-");
    let (view, win, vault) = open_app_at(cx, tmp.path().to_path_buf(), true);
    view.update_in(win, |app, _, cx| {
        app.active_section = NavSection::Settings;
        cx.notify();
    });
    draw(win);

    // First discover the exact rendered coordinates of the "Claude" pill in the Engine row.
    let mut claude_pos = None;
    'locate: for x in (680..830).step_by(12) {
        for y in (180..240).step_by(10) {
            click_at(win, x as f32, y as f32);
            if view.read_with(win, |app, _| {
                app.studio_defaults.engine == EngineKind::Claude
            }) {
                claude_pos = Some((x as f32, y as f32));
                break 'locate;
            }
        }
    }
    let (pill_x, pill_y) = claude_pos.expect("locate rendered Claude pill");

    // Reset back to Antigravity + default reduce_motion=false + volume=100, and render once
    // so the pill's click closure captures `base = { reduce_motion: false, volume: 100 }`.
    view.update_in(win, |app, _, cx| {
        app.set_studio_defaults(StudioDefaults::default());
        app.reduce_motion = false;
        cx.notify();
    });
    draw(win);

    // Press mouse down on the Claude pill, then mutate other preferences before MouseUp
    // (same as a concurrent volume/theme/toggle update arriving before the click completes).
    let pos = point(px(pill_x), px(pill_y));
    win.simulate_event(gpui::MouseDownEvent {
        position: pos,
        button: gpui::MouseButton::Left,
        click_count: 1,
        ..Default::default()
    });
    view.update_in(win, |app, _, _| {
        app.toggle_reduce_motion();
        app.studio_defaults.volume.set(35);
        assert!(app.studio_defaults.reduce_motion);
        assert_eq!(app.studio_defaults.volume.effective(), 35);
    });
    win.simulate_event(gpui::MouseUpEvent {
        position: pos,
        button: gpui::MouseButton::Left,
        click_count: 1,
        ..Default::default()
    });
    draw(win);
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));
    assert_eq!(
        view.read_with(win, |app, _| app.studio_defaults.engine),
        EngineKind::Claude,
        "direct click must hit the Claude pill"
    );

    let saved = StudioDefaults::load(vault.root());
    assert!(
        saved.reduce_motion,
        "clicking an Engine pill clobbered studio_defaults.reduce_motion back to false via stale render-time `base`"
    );
    assert_eq!(
        saved.volume.effective(),
        35,
        "clicking an Engine pill clobbered studio_defaults.volume back to 100 via stale render-time `base`"
    );
}

#[gpui::test]
fn attack_start_new_conversation_ignores_studio_defaults_after_one_off_override(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-new-conv-defaults-");
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), true);

    view.update_in(win, |app, window, cx| {
        app.set_studio_defaults(StudioDefaults {
            engine: EngineKind::Agy,
            model: "gemini-4-neon-medium".to_owned(),
            effort: ReasoningEffort::Medium,
            mode: ExecutionMode::Auto,
            ..StudioDefaults::default()
        });
        // User makes a one-off override in the New Video composer.
        app.new_conv_engine = EngineKind::Claude;
        app.new_conv_model = default_model_for(EngineKind::Claude);
        app.new_conv_effort = ReasoningEffort::High;
        app.new_conv_mode = ExecutionMode::Edit;

        // Later, user starts another new video from "+ New video".
        app.start_new_conversation(window, cx);
    });
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    view.read_with(win, |app, _| {
        assert_eq!(
            app.new_conv_engine, app.studio_defaults.engine,
            "start_new_conversation must apply Settings default engine instead of keeping stale one-off override"
        );
        assert_eq!(
            app.new_conv_mode, app.studio_defaults.mode,
            "start_new_conversation must apply Settings default freedom mode"
        );
    });
}

#[test]
fn attack_switching_codex_low_to_agy_produces_contradictory_model_and_effort() {
    let tmp = temp_dir("st-codex-low-agy-");
    let codex_low = StudioDefaults {
        engine: EngineKind::Codex,
        model: default_model_for(EngineKind::Codex),
        effort: ReasoningEffort::Low,
        ..StudioDefaults::default()
    };
    // Exact payload the `def-engine-agy` pill constructs in settings.rs:621-625.
    let switched = effective_defaults(StudioDefaults {
        engine: EngineKind::Agy,
        model: default_model_for(EngineKind::Agy),
        ..codex_low
    });
    switched.save(tmp.path()).expect("save");
    let reloaded = StudioDefaults::load(tmp.path());

    assert!(
        !(reloaded.model.ends_with("-high") && reloaded.effort == ReasoningEffort::Low),
        "switching Codex (Low) to Antigravity persisted contradictory model `{}` with effort `{:?}`",
        reloaded.model,
        reloaded.effort
    );
}

#[gpui::test]
fn attack_keyboard_enter_and_space_cannot_operate_focusable_advanced_disclosure(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-kbd-advanced-");
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), true);
    view.update_in(win, |app, window, cx| {
        app.active_section = NavSection::Settings;
        window.focus(&app.focus_handle, cx);
        cx.notify();
    });
    draw(win);

    // Tab through focusable Settings controls and verify both Space and Enter activate toggles/disclosures.
    let mut advanced_opened = false;
    let mut motion_toggled = false;
    for _ in 0..30 {
        win.simulate_keystrokes("tab");
        draw(win);
        let (adv_before, mot_before) =
            view.read_with(win, |app, _| (app.shell.advanced, app.reduce_motion));
        win.simulate_keystrokes("space");
        draw(win);
        let (adv_after_space, mot_after_space) =
            view.read_with(win, |app, _| (app.shell.advanced, app.reduce_motion));
        if adv_after_space != adv_before {
            advanced_opened = true;
            win.simulate_keystrokes("enter");
            draw(win);
            assert_eq!(
                view.read_with(win, |app, _| app.shell.advanced),
                adv_before,
                "Enter must also activate the focused Advanced disclosure"
            );
        }
        if mot_after_space != mot_before {
            motion_toggled = true;
            win.simulate_keystrokes("enter");
            draw(win);
            assert_eq!(
                view.read_with(win, |app, _| app.reduce_motion),
                mot_before,
                "Enter must also activate the focused Reduce motion toggle"
            );
        }
        if advanced_opened && motion_toggled {
            break;
        }
    }
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    assert!(
        advanced_opened && motion_toggled,
        "focusable Settings controls (Advanced and Reduce motion) cannot be activated via keyboard Space/Enter: advanced_opened={advanced_opened}, motion_toggled={motion_toggled}"
    );
}

#[gpui::test]
fn attack_dark_theme_default_fails_to_sync_gpui_kit_theme_when_reopening_from_light(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-dark-sync-");
    let dark_defaults = StudioDefaults {
        is_dark: true,
        ..StudioDefaults::default()
    };
    dark_defaults.save(tmp.path()).expect("save dark defaults");

    // Global gpui_kit Theme starts in Light mode (e.g. after switching theme before reopening).
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), false);
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    let (app_is_dark, kit_mode) =
        win.update(|_, cx| (view.read(cx).is_dark, Theme::global(cx).mode));
    assert!(app_is_dark);
    assert_eq!(
        kit_mode,
        ThemeMode::Dark,
        "StudioApp::new only calls apply_studio_theme when !is_dark, leaving gpui_kit widgets in Light mode on dark vaults"
    );
}

#[gpui::test]
fn attack_cache_prune_never_reclaims_orphans_and_ignores_project_caches(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-cache-prune-");
    let (view, win, vault) = open_app_at(cx, tmp.path().to_path_buf(), true);

    // 1. Seed a real project cache where Clipnic actually writes poster frames.
    let slug = view.update_in(win, |app, _, _| {
        app.create_project_titled("Cache Test").expect("project")
    });
    let proj_cache = vault.project_dir(&slug).join(".cache/poster-frames");
    std::fs::create_dir_all(&proj_cache).expect("mkdir proj cache");
    std::fs::write(proj_cache.join("poster.jpg"), vec![7u8; 64 * 1024]).expect("write proj cache");

    // 2. Seed an unreferenced orphan file in <vault>/.cache/proxies/.
    let vault_orphan_dir = vault.root().join(".cache/proxies");
    std::fs::create_dir_all(&vault_orphan_dir).expect("mkdir vault cache");
    std::fs::write(vault_orphan_dir.join("orphan.mp4"), vec![9u8; 128 * 1024])
        .expect("write orphan");

    view.update_in(win, |app, _, _| {
        app.trigger_cache_prune();
    });
    let start = Instant::now();
    let mut report = None;
    while start.elapsed() < Duration::from_secs(10) {
        report = view.update_in(win, |app, _, _| {
            app.tick_background();
            app.cache_report.clone()
        });
        if report.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    let rep = report.expect("cache prune report");
    let missed_project_cache = rep.total_bytes < 192 * 1024;
    let missed_orphan_prune = rep.reclaimed_bytes == 0 || rep.quarantined.is_empty();
    assert!(
        !missed_project_cache && !missed_orphan_prune,
        "cache lifecycle defects: project .cache missed={} (total_bytes={}, expected >= 196608); vault orphan unpruned={} (reclaimed_bytes={}, quarantined={:?})",
        missed_project_cache,
        rep.total_bytes,
        missed_orphan_prune,
        rep.reclaimed_bytes,
        rep.quarantined
    );
}

// ============================================================================
// UNSTABLE: unbounded hangs, missing timeouts, process pile-ups
// ============================================================================

#[cfg(unix)]
fn run_hanging_ffmpeg_probe_check<F>(label: &str, probe: F)
where
    F: FnOnce() + Send + 'static,
{
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-hang-ffmpeg-");
    let bin_dir = tmp.path().join("bin");
    let pid_file = tmp.path().join("ffmpeg.pid");

    write_executable(
        &bin_dir.join("ffmpeg"),
        &format!(
            "#!/bin/sh\necho $$ > '{}'\nexec /usr/bin/sleep 60\n",
            pid_file.display()
        ),
    );
    write_executable(
        &bin_dir.join("ffprobe"),
        "#!/bin/sh\necho ffprobe 7.1\nexit 0\n",
    );

    let mut env = EnvGuard::new();
    let cur_path = std::env::var_os("PATH").unwrap_or_default();
    let new_path = std::env::join_paths(
        std::iter::once(bin_dir.clone()).chain(std::env::split_paths(&cur_path)),
    )
    .expect("join PATH");
    env.set("PATH", new_path);

    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        probe();
        let _ = tx.send(());
    });

    let finished_in_time = rx.recv_timeout(Duration::from_secs(2)).is_ok();
    if finished_in_time {
        let _ = worker.join();
    } else {
        // Deterministically kill the hanging child process so zero stray processes remain.
        if let Ok(pid_txt) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = pid_txt.trim().parse::<i32>()
        {
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
        }
        let _ = worker.join();
    }

    assert!(
        finished_in_time,
        "{label} hung on a stalled `ffmpeg` binary without a bounded timeout"
    );
}

#[cfg(unix)]
#[test]
fn attack_hanging_ffmpeg_blocks_media_doctor_without_timeout() {
    if ran_alone("attack_hanging_ffmpeg_blocks_media_doctor_without_timeout") {
        return;
    }
    run_hanging_ffmpeg_probe_check("vh_media::doctor", || {
        let _ = vh_media::doctor(&GuardConfig::default());
    });
}

#[cfg(unix)]
#[test]
fn attack_hanging_ffmpeg_blocks_nvenc_probe_without_timeout() {
    if ran_alone("attack_hanging_ffmpeg_blocks_nvenc_probe_without_timeout") {
        return;
    }
    run_hanging_ffmpeg_probe_check("vh_edl::nvenc_available", || {
        let _ = vh_edl::nvenc_available();
    });
}

#[cfg(unix)]
#[gpui::test]
fn attack_install_studio_skill_concurrent_clicks_spawn_racing_processes(
    cx: &mut gpui::TestAppContext,
) {
    if ran_alone("attack_install_studio_skill_concurrent_clicks_spawn_racing_processes") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-install-race-");
    let bin_dir = tmp.path().join("bin");
    let active_dir = tmp.path().join("active");
    let max_file = tmp.path().join("max.txt");
    let vault_dir = tmp.path().join("vault");
    std::fs::create_dir_all(&active_dir).expect("active dir");
    std::fs::create_dir_all(&vault_dir).expect("vault dir");

    // Fake `clipnic` records how many instances overlap concurrently, then exits cleanly with JSON.
    let script = format!(
        "#!/bin/sh\n\
         f='{}/p-'$$\n\
         : > \"$f\"\n\
         c=$(ls -1 '{}' | wc -l)\n\
         echo \"$c\" >> '{}'\n\
         sleep 0.35\n\
         rm -f \"$f\"\n\
         echo '{{\"ok\":true,\"results\":[{{\"target\":\"claude\"}},{{\"target\":\"codex\"}},{{\"target\":\"agy\"}}]}}'\n",
        active_dir.display(),
        active_dir.display(),
        max_file.display()
    );
    write_executable(&bin_dir.join("clipnic"), &script);

    let mut env = EnvGuard::new();
    let cur_path = std::env::var_os("PATH").unwrap_or_default();
    let new_path = std::env::join_paths(
        std::iter::once(bin_dir.clone()).chain(std::env::split_paths(&cur_path)),
    )
    .expect("join PATH");
    env.set("PATH", new_path);

    let (view, win, _) = open_app_at(cx, vault_dir, true);
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    // Simulate 3 rapid clicks on "Install Studio Skill".
    view.update_in(win, |app, _, _| {
        app.trigger_install_studio_skill();
        app.trigger_install_studio_skill();
        app.trigger_install_studio_skill();
    });

    // Wait for all spawned processes to exit cleanly.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        view.update_in(win, |app, _, _| {
            app.tick_background();
        });
        let lines = std::fs::read_to_string(&max_file).map_or(0, |s| s.lines().count());
        let active = std::fs::read_dir(&active_dir).map_or(0, std::iter::Iterator::count);
        if lines >= 1 && active == 0 && start.elapsed() > Duration::from_millis(500) {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }

    let counts: Vec<usize> = std::fs::read_to_string(&max_file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse::<usize>().ok())
        .collect();
    let peak = counts.iter().copied().max().unwrap_or(0);
    assert!(
        !counts.is_empty(),
        "fake clipnic binary was never invoked (resolve_sibling_vh_bin may have found a real sibling clipnic)"
    );
    assert_eq!(
        peak, 1,
        "rapid Install Studio Skill clicks spawned {peak} concurrent `clipnic install` processes (observed counts: {counts:?})"
    );
}

// ============================================================================
// WRONG: status mismatches reality, stale Re-check, broken detectors/feedback
// ============================================================================

#[gpui::test]
fn attack_startup_doctor_falsely_reports_ffmpeg_ready_while_probing(cx: &mut gpui::TestAppContext) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-startup-ffmpeg-");
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), true);

    let (ok, checking, detail) = view.read_with(win, |app, _| {
        let ff = app
            .studio_doctor
            .pillars
            .iter()
            .find(|p| p.name.contains("FFmpeg"))
            .expect("FFmpeg pillar");
        (ff.ok, ff.checking, ff.detail.clone())
    });
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    if detail.contains("probing in background") {
        assert!(
            checking && !ok,
            "while still probing in background, FFmpeg pillar falsely reported ok={ok}, checking={checking}, detail=`{detail}`"
        );
    } else {
        panic!(
            "expected startup snapshot before tick_background to still be probing, got: {detail}"
        );
    }
}

#[gpui::test]
fn attack_doctor_recheck_returns_stale_vault_health_after_vault_repaired(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-recheck-vault-");
    let vault_dir = tmp.path().join("vault");
    std::fs::create_dir_all(&vault_dir).expect("empty vault");

    let (view, win, _) = open_app_at(cx, vault_dir.clone(), true);
    assert!(
        wait_doctor_settled(&view, win, Duration::from_secs(20)),
        "initial doctor timed out"
    );

    let before_ok = view.read_with(win, |app, _| {
        app.studio_doctor
            .pillars
            .iter()
            .find(|p| p.name.contains("Brainstein Studio Vault"))
            .expect("vault pillar")
            .ok
    });
    assert!(!before_ok, "empty vault must initially report not ready");

    // Repair vault structure on disk so brain_health() now passes.
    std::fs::write(vault_dir.join("CODEX.md"), "# Studio\n").expect("CODEX.md");
    std::fs::create_dir_all(vault_dir.join("wiki")).expect("wiki");
    std::fs::write(vault_dir.join("wiki/hot.md"), "# Hot\n").expect("hot.md");
    std::fs::create_dir_all(vault_dir.join("AI Team/Agents")).expect("agents");
    std::fs::create_dir_all(vault_dir.join("Skills")).expect("skills");
    let fresh_health = StudioVault::new(vault_dir.clone())
        .brain_health()
        .expect("fresh health");
    assert!(
        fresh_health.broken_paths.is_empty()
            && fresh_health.has_codex
            && fresh_health.has_hot_cache,
        "repaired vault should be healthy on disk"
    );

    // Click Re-check (`refresh_full_doctor`).
    view.update_in(win, |app, _, _| {
        app.refresh_full_doctor();
    });
    assert!(
        wait_doctor_settled(&view, win, Duration::from_secs(20)),
        "re-check doctor timed out"
    );

    let after_ok = view.read_with(win, |app, _| {
        app.studio_doctor
            .pillars
            .iter()
            .find(|p| p.name.contains("Brainstein Studio Vault"))
            .expect("vault pillar")
            .ok
    });
    assert!(
        after_ok,
        "Re-check reused cached startup vault_health and kept Brainstein Studio Vault stuck as not ready after repair"
    );
}

#[cfg(unix)]
#[test]
fn attack_doctor_mcp_servers_ignores_path_and_falsely_reports_missing() {
    if ran_alone("attack_doctor_mcp_servers_ignores_path_and_falsely_reports_missing") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-mcp-path-");
    let bin_dir = tmp.path().join("bin");
    let vault_dir = tmp.path().join("vault");
    write_executable(&bin_dir.join("clipnic"), "#!/bin/sh\nexit 0\n");
    std::fs::create_dir_all(vault_dir.join("scripts")).expect("scripts");
    std::fs::write(vault_dir.join("scripts/brain_mcp_server.py"), "# mcp\n").expect("brain mcp");

    let mut env = EnvGuard::new();
    env.set("PATH", &bin_dir);

    let snap = collect_studio_doctor(
        &StudioVault::new(vault_dir),
        &sample_media(),
        &sample_engine(VideoEngineKind::FFrames),
        &sample_engine(VideoEngineKind::Remotion21st),
        None,
        0,
        &sample_herdr(),
        &sample_flow(),
        &HuashuSuiteDoctorSnapshot::default(),
    );
    let mcp = snap
        .pillars
        .iter()
        .find(|p| p.name.contains("MCP 2.0"))
        .expect("MCP pillar");
    assert!(
        mcp.ok,
        "MCP 2.0 Servers pillar ignored `clipnic` on PATH and reported missing: {}",
        mcp.detail
    );
}

#[cfg(unix)]
#[test]
fn attack_doctor_nvidia_polish_reports_ready_without_gpu() {
    if ran_alone("attack_doctor_nvidia_polish_reports_ready_without_gpu") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-gpu-missing-");
    let fake_home = tmp.path().join("home");
    let fake_bin = tmp.path().join("bin");

    let polish = fake_home.join(".claude/skills/video-polish/scripts/polish.sh");
    std::fs::create_dir_all(polish.parent().expect("parent")).expect("mkdir");
    std::fs::write(&polish, "#!/bin/sh\n").expect("write polish");
    write_executable(&fake_bin.join("podman"), "#!/bin/sh\nexit 0\n");
    // Deliberately NO `nvidia-smi` in PATH.

    let mut env = EnvGuard::new();
    env.set("HOME", &fake_home);
    env.set("PATH", &fake_bin);

    let snap = collect_studio_doctor(
        &StudioVault::new(tmp.path().join("vault")),
        &sample_media(),
        &sample_engine(VideoEngineKind::FFrames),
        &sample_engine(VideoEngineKind::Remotion21st),
        None,
        0,
        &sample_herdr(),
        &sample_flow(),
        &HuashuSuiteDoctorSnapshot::default(),
    );
    let nvidia = snap
        .pillars
        .iter()
        .find(|p| p.name.contains("NVIDIA Maxine"))
        .expect("NVIDIA pillar");
    assert!(
        nvidia.detail.contains("GPU: missing"),
        "detail: {}",
        nvidia.detail
    );
    assert!(
        !nvidia.ok,
        "NVIDIA Maxine Polish & GPU pillar reported ok=true (Ready) while GPU is missing: {}",
        nvidia.detail
    );
}

#[cfg(unix)]
#[test]
fn attack_doctor_captions_detail_contradicts_missing_badge() {
    if ran_alone("attack_doctor_captions_detail_contradicts_missing_badge") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-captions-");
    let fake_home = tmp.path().join("home");
    let empty_bin = tmp.path().join("empty-bin");
    std::fs::create_dir_all(&fake_home).expect("home");
    std::fs::create_dir_all(&empty_bin).expect("bin");

    let mut env = EnvGuard::new();
    env.set("HOME", &fake_home);
    env.set("PATH", &empty_bin);

    let snap = collect_studio_doctor(
        &StudioVault::new(tmp.path().join("vault")),
        &sample_media(),
        &sample_engine(VideoEngineKind::FFrames),
        &sample_engine(VideoEngineKind::Remotion21st),
        None,
        0,
        &sample_herdr(),
        &sample_flow(),
        &HuashuSuiteDoctorSnapshot::default(),
    );
    let cap = snap
        .pillars
        .iter()
        .find(|p| p.name.contains("Captions"))
        .expect("Captions pillar");
    assert!(!cap.ok, "neither parakeet nor whisper is present");
    assert!(
        !cap.detail.to_ascii_lowercase().contains("ready"),
        "Captions pillar has ok=false (amber Check) yet detail falsely says ready: `{}`",
        cap.detail
    );
}

#[cfg(unix)]
#[test]
fn attack_doctor_huashu_nuwa_darwin_report_ready_on_broken_nonexec_venv() {
    use std::os::unix::fs::PermissionsExt as _;

    let tmp = temp_dir("st-broken-venv-");
    let venv_dir = tmp.path().join("venv");
    let py = venv_dir.join("bin/python");
    std::fs::create_dir_all(py.parent().expect("bin")).expect("mkdir");
    // 0-byte non-executable corrupt file where python should be.
    std::fs::write(&py, b"").expect("write broken py");
    std::fs::set_permissions(&py, std::fs::Permissions::from_mode(0o644)).expect("chmod 644");

    let empty_chromium = tmp.path().join("ms-playwright");
    let empty_node_mods = tmp.path().join("node_modules");
    std::fs::create_dir_all(&empty_chromium).expect("chromium dir");
    std::fs::create_dir_all(&empty_node_mods).expect("node_modules dir");

    let fake_node = tmp.path().join("node");
    std::fs::write(&fake_node, b"").expect("write broken node");
    std::fs::set_permissions(&fake_node, std::fs::Permissions::from_mode(0o644))
        .expect("chmod 644");

    // Huashu Art Motion tree
    let art_root = tmp.path().join("huashu-art");
    std::fs::create_dir_all(art_root.join("scripts/engine")).expect("art scripts");
    std::fs::write(art_root.join("scripts/engine/render.py"), "").expect("render.py");
    let art =
        HuashuAdapter::with_paths(art_root, venv_dir.clone(), empty_chromium.clone()).doctor();

    // Nuwa tree
    let nuwa_root = tmp.path().join("nuwa");
    std::fs::create_dir_all(nuwa_root.join("scripts")).expect("nuwa scripts");
    for s in [
        "merge_research.py",
        "quality_check.py",
        "srt_to_transcript.py",
    ] {
        std::fs::write(nuwa_root.join("scripts").join(s), "").expect(s);
    }
    let nuwa = NuwaAdapter::with_paths(nuwa_root, venv_dir.clone()).doctor();

    // Darwin tree
    let darwin_root = tmp.path().join("darwin");
    std::fs::create_dir_all(darwin_root.join("scripts")).expect("darwin scripts");
    std::fs::write(darwin_root.join("scripts/darwin.py"), "").expect("darwin.py");
    std::fs::write(darwin_root.join("scripts/screenshot.mjs"), "").expect("screenshot.mjs");
    let darwin = DarwinAdapter::with_paths(
        darwin_root,
        venv_dir,
        empty_node_mods,
        empty_chromium,
        Some(fake_node),
    )
    .doctor();

    assert!(
        !art.ready && !nuwa.ready && !darwin.ready,
        "broken 0-byte non-executable venv + empty browser/node dirs falsely reported ready: art={}, nuwa={}, darwin={}",
        art.ready,
        nuwa.ready,
        darwin.ready
    );
}

#[cfg(unix)]
#[test]
fn attack_doctor_fframes_reports_ready_without_cargo_fframes() {
    if ran_alone("attack_doctor_fframes_reports_ready_without_cargo_fframes") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-fframes-cli-");
    let bin_dir = tmp.path().join("bin");
    write_executable(&bin_dir.join("cargo"), "#!/bin/sh\nexit 0\n");
    write_executable(&bin_dir.join("ffmpeg"), "#!/bin/sh\nexit 0\n");
    // Deliberately NO `cargo-fframes`.

    let mut env = EnvGuard::new();
    env.set("PATH", &bin_dir);

    let report = FFramesAdapter::default().preflight().expect("preflight");
    assert!(
        !report.ready,
        "FFramesAdapter::preflight reported ready=true even though cargo-fframes is not installed (notes={:?})",
        report.notes
    );
}

#[cfg(unix)]
#[test]
fn attack_engine_installed_reports_ready_for_non_executable_file() {
    use std::os::unix::fs::PermissionsExt as _;

    if ran_alone("attack_engine_installed_reports_ready_for_non_executable_file") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-nonexec-engine-");
    let fake_claude = tmp.path().join("claude-readme.txt");
    std::fs::write(&fake_claude, "not a binary").expect("write");
    std::fs::set_permissions(&fake_claude, std::fs::Permissions::from_mode(0o644))
        .expect("chmod 644");

    let mut env = EnvGuard::new();
    env.set("CLIPNIC_CLAUDE_BIN", &fake_claude);

    assert!(
        !vh_runtime::engine_installed(EngineKind::Claude),
        "engine_installed returned true for a non-executable 0644 file at {}",
        fake_claude.display()
    );
}

#[gpui::test]
fn attack_render_power_switch_leaves_ram_telemetry_badge_stale(cx: &mut gpui::TestAppContext) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-render-power-");
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), true);

    view.update_in(win, |app, _, _| {
        app.set_render_power(RenderSpeedPreset::Quiet);
    });
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    let (cfg_pause, badge_pause) = view.read_with(win, |app, _| {
        (
            app.jobs.guard_config.pause_mb,
            app.media_doctor.telemetry.pause_mb,
        )
    });
    assert_eq!(cfg_pause, 3072);
    assert_eq!(
        badge_pause, cfg_pause,
        "set_render_power updated jobs.guard_config.pause_mb to {cfg_pause} MB but left Render power telemetry badge stale at {badge_pause} MB"
    );
}

#[gpui::test]
fn attack_copy_feedback_key_bleeds_across_mcp_harness_tabs(cx: &mut gpui::TestAppContext) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-copy-bleed-");
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), true);
    view.update_in(win, |app, _, cx| {
        app.active_section = NavSection::Settings;
        app.shell.advanced = true;
        cx.notify();
    });
    draw(win);
    win.run_until_parked();
    draw(win);

    // Scroll past the `Advanced` header so the MCP tab bar is visible; select tab 0 (Claude Code)
    // on the left third (x=640) first so global connect_state().active_tab starts on Claude.
    scroll_settings(win, -720.0);
    for y in (300..820).step_by(18) {
        click_at(win, 640.0, y as f32);
    }

    // Scroll slightly more so Copy JSON is in view, then scan bottom-up at x=1270.
    scroll_settings(win, -320.0);
    let mut copied_claude = false;
    for y in (160..940).step_by(18).rev() {
        click_at(win, 1270.0, y as f32);
        let hit = view.read_with(win, |app, _| {
            app.copied_feedback_key
                .as_ref()
                .is_some_and(|(k, _)| k.as_ref() == "set-mcp-copy-snippet")
        });
        if hit {
            copied_claude = true;
            break;
        }
    }
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));
    assert!(copied_claude, "expected to click Claude Copy JSON button");

    let clip = read_clipboard_text(win).expect("clipboard text");
    assert!(
        clip.contains("\"CLIPNIC_CALLER_PROVIDER\": \"claude\""),
        "expected Claude JSON in clipboard, got: {clip}"
    );

    // Scroll back up to bring tab bar into view, then click Codex tab (center third, x = 920).
    scroll_settings(win, 320.0);
    for y in (300..820).step_by(18) {
        click_at(win, 920.0, y as f32);
    }

    // Because Claude/Codex/Antigravity all share feedback key "set-mcp-copy-snippet",
    // switching tabs leaves the Codex "Copy TOML" button showing "Copied" while clipboard has Claude JSON.
    let key_still_shared = view.read_with(win, |app, _| {
        app.copied_feedback_key
            .as_ref()
            .is_some_and(|(k, _)| k.as_ref() == "set-mcp-copy-snippet")
    });
    assert!(
        !key_still_shared,
        "Copy JSON feedback key `set-mcp-copy-snippet` is shared across all 3 MCP tabs so Codex Copy TOML falsely displays `Copied` while clipboard still holds Claude JSON"
    );
}

#[gpui::test]
fn attack_connect_state_global_static_bleeds_tab_across_fresh_app_instances(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp1 = temp_dir("st-global-tab-1-");
    let (view1, win1, _) = open_app_at(cx, tmp1.path().to_path_buf(), true);
    view1.update_in(win1, |app, _, cx| {
        app.active_section = NavSection::Settings;
        app.shell.advanced = true;
        cx.notify();
    });
    draw(win1);
    win1.run_until_parked();
    draw(win1);

    // Select Codex tab (x=920) in app instance 1.
    scroll_settings(win1, -720.0);
    for y in (300..820).step_by(18) {
        click_at(win1, 920.0, y as f32);
    }
    let _ = wait_doctor_settled(&view1, win1, Duration::from_secs(15));

    // Open a completely fresh StudioApp instance on a second vault.
    let tmp2 = temp_dir("st-global-tab-2-");
    let (view2, win2, _) = open_app_at(cx, tmp2.path().to_path_buf(), true);
    view2.update_in(win2, |app, _, cx| {
        app.active_section = NavSection::Settings;
        app.shell.advanced = true;
        cx.notify();
    });
    draw(win2);
    win2.run_until_parked();
    draw(win2);

    // Copy the snippet on the default initial tab of app instance 2 (should be Claude Code, tab 0).
    scroll_settings(win2, -1040.0);
    let mut copied = None;
    for y in (160..940).step_by(18).rev() {
        click_at(win2, 1270.0, y as f32);
        let hit = view2.read_with(win2, |app, _| {
            app.copied_feedback_key
                .as_ref()
                .is_some_and(|(k, _)| k.as_ref() == "set-mcp-copy-snippet")
        });
        if hit {
            copied = read_clipboard_text(win2);
            break;
        }
    }
    let _ = wait_doctor_settled(&view2, win2, Duration::from_secs(15));
    let clip = copied.expect("copy snippet from fresh StudioApp");
    assert!(
        clip.contains("\"CLIPNIC_CALLER_PROVIDER\": \"claude\""),
        "fresh StudioApp inherited stale Codex tab from global static connect_state(): copied `{clip}`"
    );
}

// ============================================================================
// UNPOLISHED / PROPER: naming consistency, wording, clipping, layout
// ============================================================================

#[test]
fn attack_composer_and_settings_use_inconsistent_effort_freedom_and_duplicate_default_effort() {
    // 1. Settings vs Composer effort naming mismatch.
    let settings_efforts: Vec<&str> = ReasoningEffort::ALL
        .iter()
        .map(|&e| effort_words(e))
        .collect();
    let composer_efforts: Vec<&str> = ReasoningEffort::ALL
        .iter()
        .map(|&e| e.short_label())
        .collect();
    let efforts_match = settings_efforts
        .iter()
        .zip(composer_efforts.iter())
        .all(|(a, b)| a.eq_ignore_ascii_case(b));

    // 2. Settings vs Composer freedom/mode naming mismatch.
    let settings_modes: Vec<&str> = ExecutionMode::ALL.iter().map(|&m| mode_words(m)).collect();
    let composer_modes: Vec<&str> = ExecutionMode::ALL.iter().map(|&m| m.label()).collect();
    let modes_match = settings_modes
        .iter()
        .zip(composer_modes.iter())
        .all(|(a, b)| a.eq_ignore_ascii_case(b));

    // 3. Default composer model trigger duplicates effort ("Gemini 4 Neon (Medium) · Med").
    let d = effective_defaults(StudioDefaults::default());
    let active_model_label = d.model_label();
    let effort_short = d.effort.short_label();
    let model_trigger_label = if active_model_label
        .to_ascii_lowercase()
        .contains(&format!("({})", effort_short.to_ascii_lowercase()))
    {
        active_model_label.clone()
    } else {
        format!("{active_model_label} \u{00b7} {effort_short}")
    };

    assert!(
        efforts_match && modes_match && !model_trigger_label.contains("(Medium) \u{00b7} Med"),
        "Settings vs Composer naming drift: settings_efforts={settings_efforts:?} vs composer_efforts={composer_efforts:?}; settings_modes={settings_modes:?} vs composer_modes={composer_modes:?}; default trigger=`{model_trigger_label}`"
    );
}

#[test]
fn attack_doctor_copy_contains_raw_backticks_and_overlong_mcp_detail_that_truncates() {
    let snap = collect_studio_doctor(
        &StudioVault::new(PathBuf::from("studio-vault")),
        &sample_media(),
        &sample_engine(VideoEngineKind::FFrames),
        &sample_engine(VideoEngineKind::Remotion21st),
        None,
        307,
        &sample_herdr(),
        &sample_flow(),
        &HuashuSuiteDoctorSnapshot::default(),
    );

    let with_backticks: Vec<(&str, &str)> = snap
        .pillars
        .iter()
        .filter(|p| p.detail.contains('`') || p.name.contains('`'))
        .map(|p| (p.name.as_str(), p.detail.as_str()))
        .collect();
    let overlong: Vec<(&str, usize, &str)> = snap
        .pillars
        .iter()
        .filter(|p| p.detail.chars().count() > 85)
        .map(|p| (p.name.as_str(), p.detail.chars().count(), p.detail.as_str()))
        .collect();

    assert!(
        with_backticks.is_empty() && overlong.is_empty(),
        "Doctor UI copy defects: raw markdown backticks={with_backticks:?}; overlong details clipped by .truncate()={overlong:?}"
    );
}

// ============================================================================
// WHAT HELD: positive verification tests
// ============================================================================

#[gpui::test]
fn held_all_settings_controls_persist_and_survive_reload(cx: &mut gpui::TestAppContext) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-held-persist-");
    let (view, win, vault) = open_app_at(cx, tmp.path().to_path_buf(), true);

    view.update_in(win, |app, window, cx| {
        app.set_studio_defaults(StudioDefaults {
            engine: EngineKind::Codex,
            model: default_model_for(EngineKind::Codex),
            effort: ReasoningEffort::XHigh,
            mode: ExecutionMode::ReadOnly,
            typesafe_jev_second_opinion: true,
            ..app.studio_defaults.clone()
        });
        app.toggle_theme(window, cx);
        app.toggle_reduce_motion();
        app.set_render_power(RenderSpeedPreset::FullPower);
        app.toggle_mcp_auto_attach();
    });
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    let (reopened, win2) = cx.add_window_view(|window, cx| {
        StudioApp::new(vault.clone(), Arc::new(StudioEventBus::new()), window, cx)
    });
    let _ = wait_doctor_settled(&reopened, win2, Duration::from_secs(15));

    reopened.read_with(win2, |app, _| {
        assert_eq!(app.studio_defaults.engine, EngineKind::Codex);
        assert_eq!(
            app.studio_defaults.model,
            default_model_for(EngineKind::Codex)
        );
        assert_eq!(app.studio_defaults.effort, ReasoningEffort::XHigh);
        assert_eq!(app.studio_defaults.mode, ExecutionMode::ReadOnly);
        assert!(app.studio_defaults.typesafe_jev_second_opinion);
        assert!(!app.is_dark);
        assert!(app.reduce_motion);
        assert_eq!(app.speed_preset, RenderSpeedPreset::FullPower);
        assert_eq!(app.jobs.guard_config.niceness, 0);
        assert!(!app.chat_routing_settings.attach_studio_mcp_per_run);
        assert_eq!(app.new_conv_engine, EngineKind::Codex);
        assert_eq!(app.new_conv_effort, ReasoningEffort::XHigh);
        assert_eq!(app.new_conv_mode, ExecutionMode::ReadOnly);
    });
}

#[gpui::test]
fn held_defaults_flow_into_new_idea_video_and_start_label(cx: &mut gpui::TestAppContext) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-held-flow-");
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), true);

    view.update_in(win, |app, _, _| {
        app.set_studio_defaults(StudioDefaults {
            engine: EngineKind::Claude,
            model: "claude-opus-5-5".to_owned(),
            effort: ReasoningEffort::High,
            mode: ExecutionMode::Edit,
            ..app.studio_defaults.clone()
        });
        assert_eq!(start_label(&app.studio_defaults), "Claude Opus 5.5 · High");
        let (_, conv) = app
            .seed_idea_project_for_render("Launch teaser")
            .expect("seed idea");
        assert_eq!(conv.engine, EngineKind::Claude);
        assert_eq!(conv.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(conv.reasoning_effort, ReasoningEffort::High);
        assert_eq!(conv.execution_mode, ExecutionMode::Edit);
    });
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));
}

#[gpui::test]
fn held_settings_renders_cleanly_at_1600x1000_and_1000x700_in_both_themes(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-held-render-");
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), true);

    for (w, h) in [(1600.0_f32, 1000.0_f32), (1000.0_f32, 700.0_f32)] {
        win.simulate_resize(size(px(w), px(h)));
        for dark in [true, false] {
            for advanced in [false, true] {
                view.update_in(win, |app, window, cx| {
                    app.active_section = NavSection::Settings;
                    app.shell.advanced = advanced;
                    if app.is_dark != dark {
                        app.toggle_theme(window, cx);
                    }
                    cx.notify();
                });
                draw(win);
            }
        }
    }
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    // Verify palette contrast tokens for both themes are distinct and readable.
    let dark_p = Palette::for_mode(true);
    let light_p = Palette::for_mode(false);
    assert!(dark_p.canvas.l < 0.2);
    assert!(light_p.canvas.l > 0.9);
}

#[cfg(unix)]
#[gpui::test]
fn held_mcp_copy_buttons_produce_valid_json_toml_and_working_stdio_verify(
    cx: &mut gpui::TestAppContext,
) {
    if ran_alone("held_mcp_copy_buttons_produce_valid_json_toml_and_working_stdio_verify") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-held-snippets-");
    let fake_home = tmp.path().join("home");
    std::fs::create_dir_all(&fake_home).expect("home");
    let vault_dir = repo_root().join("studio-vault");

    let vh_bin = built_vh_binary();
    assert!(
        vh_bin.is_file(),
        "expected built clipnic binary at {}",
        vh_bin.display()
    );

    let mut env = EnvGuard::new();
    env.set("HOME", &fake_home);
    let path_prefix = vh_bin.parent().expect("clipnic dir");
    let cur_path = std::env::var_os("PATH").unwrap_or_default();
    let new_path = std::env::join_paths(
        std::iter::once(path_prefix.to_path_buf()).chain(std::env::split_paths(&cur_path)),
    )
    .expect("join PATH");
    env.set("PATH", new_path);

    let (view, win, _) = open_app_at(cx, vault_dir.clone(), true);
    view.update_in(win, |app, _, cx| {
        app.active_section = NavSection::Settings;
        app.shell.advanced = true;
        cx.notify();
    });
    draw(win);
    win.run_until_parked();
    draw(win);

    // Scroll past the `Advanced` header so the MCP tab bar and snippet copy buttons are visible.
    scroll_settings(win, -720.0);
    let select_tab = |win: &mut gpui::VisualTestContext, tab_x: f32| {
        for y in (300..820).step_by(18) {
            click_at(win, tab_x, y as f32);
        }
    };
    select_tab(win, 640.0);

    // Scroll slightly more so CLI + JSON + Verify are comfortably inside the viewport.
    scroll_settings(win, -320.0);

    // Scan bottom-up at x=1270 so we hit Copy Verify / Copy JSON / Copy CLI without touching tabs.
    let find_and_copy = |win: &mut gpui::VisualTestContext, expected_key: &str| -> String {
        for y in (160..940).step_by(18).rev() {
            click_at(win, 1270.0, y as f32);
            let hit = view.read_with(win, |app, _| {
                app.copied_feedback_key
                    .as_ref()
                    .is_some_and(|(k, _)| k.as_ref() == expected_key)
            });
            if hit {
                return read_clipboard_text(win).expect("clipboard text");
            }
        }
        panic!("could not click button for feedback key `{expected_key}`");
    };

    let claude_json = find_and_copy(win, "set-mcp-copy-snippet");
    let cli_cmd = find_and_copy(win, "set-mcp-copy-cli");
    assert!(cli_cmd.contains("claude mcp add clipnic"));
    assert!(cli_cmd.contains("CLIPNIC_CALLER_PROVIDER=claude"));
    assert!(cli_cmd.contains(&vault_dir.to_string_lossy().into_owned()));

    let parsed: serde_json::Value =
        serde_json::from_str(&claude_json).expect("Claude snippet must be valid JSON");
    assert_eq!(
        parsed["mcpServers"]["clipnic"]["env"]["CLIPNIC_CALLER_PROVIDER"],
        "claude"
    );
    assert!(
        parsed["mcpServers"]["clipnic"]["args"]
            .as_array()
            .expect("args")
            .iter()
            .any(|v| v.as_str() == Some(vault_dir.to_string_lossy().as_ref()))
    );

    // Scroll back up to bring the tab bar into view, select Codex (x=920), then copy Codex CLI + TOML.
    scroll_settings(win, 320.0);
    select_tab(win, 920.0);
    scroll_settings(win, -320.0);
    let codex_toml = find_and_copy(win, "set-mcp-copy-snippet");
    let codex_cli = find_and_copy(win, "set-mcp-copy-cli");
    assert!(codex_cli.contains("codex mcp add clipnic"));
    assert!(codex_cli.contains("CLIPNIC_CALLER_PROVIDER=codex"));
    assert!(codex_toml.contains("[mcp_servers.\"clipnic\"]"));
    assert!(codex_toml.contains("CLIPNIC_CALLER_PROVIDER = \"codex\""));
    assert!(codex_toml.contains(&vault_dir.to_string_lossy().into_owned()));

    // Scroll up, select Antigravity tab (x=1220), then copy Antigravity JSON.
    scroll_settings(win, 320.0);
    select_tab(win, 1220.0);
    scroll_settings(win, -320.0);
    let agy_json = find_and_copy(win, "set-mcp-copy-snippet");
    let parsed_agy: serde_json::Value =
        serde_json::from_str(&agy_json).expect("Antigravity snippet must be valid JSON");
    assert_eq!(
        parsed_agy["mcpServers"]["clipnic"]["env"]["CLIPNIC_CALLER_PROVIDER"],
        "agy"
    );

    // Scroll down to bring VERIFY OVER STDIO into view and copy it.
    scroll_settings(win, -360.0);
    let verify_cmd = find_and_copy(win, "set-mcp-copy-verify");
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    // Execute the real copied STDIO verify command against the built `clipnic` binary.
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(&verify_cmd)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .output()
        .expect("run copied verify command");
    assert!(
        out.status.success(),
        "copied Verify command failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let discover: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("valid JSON-RPC 2.0 response");
    assert_eq!(discover["jsonrpc"], "2.0");
    assert_eq!(discover["id"], 1);
    assert_eq!(
        discover["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["title"],
        "Clipnic"
    );

    // Also verify POSIX quoting protects shell metacharacters.
    assert_eq!(
        posix_single_quote("/tmp/a'b$(id)`whoami`;rm"),
        "'/tmp/a'\\''b$(id)`whoami`;rm'"
    );
}

#[cfg(unix)]
#[test]
fn held_real_vh_install_writes_skills_to_fake_home_and_never_mutates_mcp_configs() {
    use std::os::unix::fs::PermissionsExt as _;

    let tmp = temp_dir("st-held-install-");
    let fake_home = tmp.path().join("home");
    std::fs::create_dir_all(fake_home.join(".codex")).expect("codex dir");
    std::fs::create_dir_all(fake_home.join(".gemini/config")).expect("gemini dir");

    let claude_cfg = fake_home.join(".claude.json");
    let codex_cfg = fake_home.join(".codex/config.toml");
    let agy_cfg = fake_home.join(".gemini/config/mcp_config.json");
    std::fs::write(&claude_cfg, r#"{"sentinel":"claude"}"#).expect("write claude");
    std::fs::write(&codex_cfg, "sentinel = \"codex\"\n").expect("write codex");
    std::fs::write(&agy_cfg, r#"{"sentinel":"agy"}"#).expect("write agy");

    let vh_bin = built_vh_binary();
    let vault_dir = repo_root().join("studio-vault");
    let out = Command::new(&vh_bin)
        .arg("--vault")
        .arg(&vault_dir)
        .args(["install", "--target", "all", "--json"])
        .env("HOME", &fake_home)
        .env("CLIPNIC_INSTALL_HOME", &fake_home)
        .output()
        .expect("run clipnic install");
    assert!(
        out.status.success(),
        "clipnic install failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("valid install json");
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["client_configs_mutated"], false);
    assert_eq!(payload["results"].as_array().map(Vec::len), Some(3));

    for rel in [
        ".claude/skills/clipnic",
        ".agents/skills/clipnic",
        ".gemini/config/skills/clipnic",
    ] {
        let dir = fake_home.join(rel);
        assert!(dir.join("SKILL.md").is_file(), "missing SKILL.md in {rel}");
        let mode = std::fs::metadata(&dir).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "skill dir {rel} must have 0700 permissions");
    }

    // All three client MCP config files must remain byte-for-byte untouched.
    assert_eq!(
        std::fs::read_to_string(&claude_cfg).expect("read claude"),
        r#"{"sentinel":"claude"}"#
    );
    assert_eq!(
        std::fs::read_to_string(&codex_cfg).expect("read codex"),
        "sentinel = \"codex\"\n"
    );
    assert_eq!(
        std::fs::read_to_string(&agy_cfg).expect("read agy"),
        r#"{"sentinel":"agy"}"#
    );
}

#[cfg(unix)]
#[gpui::test]
fn held_install_studio_skill_fails_cleanly_when_vh_missing_or_nonzero(
    cx: &mut gpui::TestAppContext,
) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-held-install-fail-");
    let fail_vh = tmp.path().join("vh-fail");
    write_executable(&fail_vh, "#!/bin/sh\necho 'boom' >&2\nexit 1\n");

    let (view, win, vault) = open_app_at(cx, tmp.path().join("vault"), true);
    let _ = wait_doctor_settled(&view, win, Duration::from_secs(15));

    // Missing binary fails cleanly without panic.
    view.update_in(win, |app, _, _| {
        app.jobs
            .spawn_install_studio_skill(vault.clone(), tmp.path().join("does-not-exist-vh"));
    });
    let start = Instant::now();
    let mut saw_missing_notice = false;
    while start.elapsed() < Duration::from_secs(5) {
        let notice = view.update_in(win, |app, _, _| {
            app.tick_background();
            app.status_notice.clone()
        });
        if notice
            .as_deref()
            .is_some_and(|n| n.contains("Could not launch") || n.contains("failed"))
        {
            saw_missing_notice = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        saw_missing_notice,
        "missing clipnic binary must surface a clean failure notice"
    );

    // Non-zero exit fails cleanly with stderr detail.
    view.update_in(win, |app, _, _| {
        app.status_notice = None;
        app.jobs.spawn_install_studio_skill(vault.clone(), fail_vh);
    });
    let start = Instant::now();
    let mut saw_boom = false;
    while start.elapsed() < Duration::from_secs(5) {
        let notice = view.update_in(win, |app, _, _| {
            app.tick_background();
            app.status_notice.clone()
        });
        if notice.as_deref().is_some_and(|n| n.contains("boom")) {
            saw_boom = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        saw_boom,
        "non-zero clipnic install must surface stderr failure cleanly"
    );
}

#[cfg(unix)]
#[test]
fn held_doctor_and_defaults_never_leak_secret_values() {
    if ran_alone("held_doctor_and_defaults_never_leak_secret_values") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-held-secrets-");
    let bin_dir = tmp.path().join("bin");
    let vault_dir = tmp.path().join("vault");
    std::fs::create_dir_all(vault_dir.join("scripts")).expect("scripts");
    std::fs::write(vault_dir.join("scripts/flow_studio.py"), "# ok\n").expect("flow");
    write_executable(
        &bin_dir.join("with-key"),
        "#!/bin/sh\necho GEMINI_API_KEY\n",
    );

    let secret = "sk-live-do-not-leak-99887766";
    let mut env = EnvGuard::new();
    env.set("PATH", &bin_dir);
    env.set("GEMINI_API_KEY", secret);

    let flow = flow_doctor(&vault_dir);
    assert!(flow.gemini_api_key_present);
    let snap = collect_studio_doctor(
        &StudioVault::new(vault_dir),
        &sample_media(),
        &sample_engine(VideoEngineKind::FFrames),
        &sample_engine(VideoEngineKind::Remotion21st),
        None,
        0,
        &sample_herdr(),
        &flow,
        &HuashuSuiteDoctorSnapshot::default(),
    );
    for pillar in &snap.pillars {
        assert!(!pillar.name.contains(secret));
        assert!(!pillar.detail.contains(secret));
    }
    assert!(!StudioDefaults::default().to_json().contains(secret));
}

#[gpui::test]
fn held_doctor_recheck_blocks_overlapping_full_doctor_runs(cx: &mut gpui::TestAppContext) {
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-held-recheck-guard-");
    let (view, win, _) = open_app_at(cx, tmp.path().to_path_buf(), true);

    // While initial probe is in flight, a second Re-check is rejected cleanly.
    let notice = view.update_in(win, |app, _, _| {
        assert!(app.huashu_doctor.probe_in_flight);
        app.refresh_full_doctor();
        app.status_notice.clone()
    });
    assert_eq!(
        notice.as_deref(),
        Some("Studio Doctor refresh already in progress...")
    );
    assert!(
        wait_doctor_settled(&view, win, Duration::from_secs(20)),
        "doctor should finish cleanly off-thread"
    );

    // Once finished, Re-check starts a fresh probe cleanly.
    let (in_flight_after, refresh_notice) = view.update_in(win, |app, _, _| {
        assert!(!app.huashu_doctor.probe_in_flight);
        app.refresh_full_doctor();
        (app.huashu_doctor.probe_in_flight, app.status_notice.clone())
    });
    assert!(in_flight_after);
    assert!(
        refresh_notice
            .as_deref()
            .is_some_and(|n| n == "Checking the editing tools...")
    );
    assert!(
        wait_doctor_settled(&view, win, Duration::from_secs(20)),
        "second Re-check should finish cleanly"
    );
}

#[cfg(unix)]
#[test]
fn held_unset_home_does_not_crash_doctor() {
    if ran_alone("held_unset_home_does_not_crash_doctor") {
        return;
    }
    let _guard_lock = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = temp_dir("st-held-no-home-");
    let mut env = EnvGuard::new();
    env.remove("HOME");

    let snap = collect_studio_doctor(
        &StudioVault::new(tmp.path().join("vault")),
        &sample_media(),
        &sample_engine(VideoEngineKind::FFrames),
        &sample_engine(VideoEngineKind::Remotion21st),
        None,
        0,
        &sample_herdr(),
        &sample_flow(),
        &HuashuSuiteDoctorSnapshot::default(),
    );
    assert_eq!(snap.pillars.len(), 16);
}
