#![allow(clippy::wildcard_imports, clippy::large_types_passed_by_value)]
#[cfg(test)]
mod social_preview;

#[cfg(test)]
mod settings_attack;
mod assets;
mod chat_routing;
mod studio_route;
mod clipboard;
mod defaults;
mod doctor;
mod final_check;
mod jobs;
mod places;
mod production;
mod playback;
mod prompt_context;
mod startup_sweep;
mod state;
mod theme;
mod views;

use crate::assets::AppAssets;
use crate::state::{FilmTab, NavSection, StudioApp};
use crate::theme::apply_studio_theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::Arc;
use vh_mcp::StudioEventBus;
use vh_vault::StudioVault;

impl Render for StudioApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use views::metrics::*;
        use gpui_kit::prelude::FluentBuilder as _;
        // A removed card can lose focus before InputEvent::Blur is dispatched.
        if self.sidebar.edit.as_ref().is_some_and(|e| !e.2.read(cx).focus_handle(cx).is_focused(window)) {
            self.finish_rename(cx);
        }
        self.flush_pending_pkg_inputs_reset(window, cx);
        self.sync_studio_draft(window, cx);
        self.studio_narrow = f32::from(window.viewport_size().width) <= NARROW_MAX_W;
        if !self.shell.sidebar_custom {
            self.sidebar_width = if self.studio_narrow {
                SIDEBAR_W_NARROW
            } else {
                SIDEBAR_W
            };
        }
        if !self.panel_resized {
            self.inspector_width = if self.studio_narrow {
                PANEL_W_NARROW
            } else {
                PANEL_W
            };
        }
        if self.active_section == NavSection::Studio && self.inspector_open && !self.fullscreen_preview {
            let available = f32::from(window.viewport_size().width) - 500.;
            if !self.sidebar_collapsed {
                self.sidebar_width = self.sidebar_width.min((available - PANEL_W_NARROW).max(SIDEBAR_W_NARROW));
            }
            self.inspector_width = self.inspector_width.min((available - self.visible_sidebar_width()).max(PANEL_W_NARROW));
        }
        let p = self.palette();

        let main_view: AnyElement = match self.active_section {
            _ if self.final_check_open => {
                views::final_check_sheet::render_final_check_sheet(self, p, cx)
            }
            NavSection::NewConversation => {
                views::new_conversation::render_new_conversation(self, p, cx).into_any_element()
            }
            NavSection::Conversation => {
                if self.split_studio_open && self.film_tab == FilmTab::Review {
                    views::review::prepare_clip_poster(self, cx);
                }
                views::conversation::render_conversation(self, window, p, cx).into_any_element()
            }
            NavSection::Studio => match self.film_tab {
                FilmTab::Review => {
                    views::review::prepare_clip_poster(self, cx);
                    views::review::render_review_tab(self, window, p, cx).into_any_element()
                }
                FilmTab::Media => {
                    views::media_bin::render_media_bin_tab(self, p, cx).into_any_element()
                }
                FilmTab::Packaging => {
                    views::packaging::render_packaging_tab(self, p, cx).into_any_element()
                }
            },
            NavSection::Projects => {
                views::films::render_projects_page(self, p, cx).into_any_element()
            }
            NavSection::AiTeam => {
                views::library::render_ai_team_view(self, p, cx).into_any_element()
            }
            NavSection::Library => {
                views::library::render_library_view(self, p, cx).into_any_element()
            }
            NavSection::Workflows => {
                views::library::render_workflows_view(self, p, cx).into_any_element()
            }
            NavSection::Components21st => {
                views::library::render_components_21st_view(self, p, cx).into_any_element()
            }
            NavSection::DesignCraft => {
                views::design_craft::render_design_craft_view(self, p, cx).into_any_element()
            }
            NavSection::Settings => {
                views::settings::render_settings_view(self, p, cx).into_any_element()
            }
        };

        let title = self
            .selected_slug
            .as_ref()
            .and_then(|s| self.projects.iter().find(|v| &v.slug == s))
            .filter(|_| self.active_section == NavSection::Studio)
            .map_or_else(
                || "Clipnic".to_owned(),
                |v| format!("{} | Clipnic", v.title),
            );
        if self.sidebar.window_title != title {
            window.set_window_title(&title);
            self.sidebar.window_title = title;
        }
        let overlays = views::shell::overlays::render_overlays(self, p, cx);

        let root = div()
            .id("clipnic-root")
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .v_flex()
            .bg(p.frame)
            .text_color(p.text)
            // GPUI checks input modality before translating file drops into mouse moves.
            // Submit can arrive before deferred callbacks. Set pointer modality now
            // so GPUI tests the actual drop hitbox on mouse up. While dispatching,
            // GPUI has taken the mouse listeners, so this cannot reenter them.
            .on_drag_move::<ExternalPaths>(|drag, window, cx| {
                if window.last_input_was_keyboard() {
                    window.dispatch_event(PlatformInput::MouseMove(drag.event.clone()), cx);
                }
            })
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| {
                let key = ev.keystroke.key.as_str();
                if this.sidebar_key(key, w, cx) {
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                } else if this.sidebar.menu.is_some() {
                    match key {
                        "down" | "tab" => this.sidebar.index = (this.sidebar.index + 1) % 4,
                        "up" => this.sidebar.index = (this.sidebar.index + 3) % 4,
                        "enter" | "space" => {
                            views::project_actions::activate(this, this.sidebar.index, w, cx);
                        }
                        _ => {}
                    }
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_global_key(ev, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _w, cx| {
                    if this.close_all_popovers() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if this.sidebar_resizing {
                    this.update_sidebar_width(f32::from(ev.position.x));
                    cx.notify();
                } else if this.inspector_resizing {
                    let win_w = f32::from(window.viewport_size().width);
                    this.panel_resized = true;
                    this.inspector_width =
                        (win_w - f32::from(ev.position.x)).clamp(PANEL_W_NARROW, 560.0);
                    cx.notify();
                } else if this.timeline_resizing {
                    let win_h = f32::from(window.viewport_size().height);
                    this.timeline_dock_height =
                        (win_h - f32::from(ev.position.y) - 22.0).clamp(190.0, 380.0);
                    cx.notify();
                } else if this.active_trim.is_some() {
                    this.update_clip_trim(f32::from(ev.position.x), ev.modifiers.shift);
                    cx.notify();
                } else if this.active_slip.is_some() {
                    this.update_clip_slip(f32::from(ev.position.x));
                    cx.notify();
                } else if this.timeline_scrub_start.is_some() {
                    this.scrub_timeline_from_x(f32::from(ev.position.x));
                    cx.notify();
                } else if this
                    .chat_video_player
                    .as_ref()
                    .is_some_and(|p| p.scrubbing)
                {
                    this.chat_video_scrub_from_x(ev.position.x);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _w, cx| {
                    if let Some((x, shift)) = this.timeline_scrub_start
                        && (ev.position.x - x).abs() < px(1.)
                    {
                        this.tag_playhead(shift);
                    }
                    let had_trim = this.active_trim.is_some();
                    let had_slip = this.active_slip.is_some();
                    if had_trim {
                        let click = this.active_trim.as_ref().is_some_and(|drag| {
                            (drag.start_x - f32::from(ev.position.x)).abs() < 1.
                                && drag.preview_in_ms == drag.orig_in_ms
                                && drag.preview_out_ms == drag.orig_out_ms
                        });
                        this.commit_clip_trim();
                        if click {
                            this.scrub_timeline_from_x(f32::from(ev.position.x));
                            this.tag_playhead(ev.modifiers.shift);
                        }
                    }
                    if had_slip {
                        this.commit_clip_slip();
                    }
                    if this.chat_video_player.as_ref().is_some_and(|p| p.scrubbing) {
                        this.chat_video_finish_scrub();
                        cx.notify();
                    }
                    if this.sidebar_resizing
                        || this.inspector_resizing
                        || this.timeline_resizing
                        || this.timeline_scrub_start.is_some()
                        || had_trim
                        || had_slip
                    {
                        this.sidebar_resizing = false;
                        this.inspector_resizing = false;
                        this.timeline_resizing = false;
                        this.timeline_scrub_start = None;
                        this.active_snap_ms = None;
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(views::shell::sidebar::render_sidebar(self, p, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .v_flex()
                            .bg(p.canvas)
                            .when(views::status_bar::on_stage(self).is_none(), |el| {
                                el.children(views::shell::topbar::render_topbar(self, p, cx))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .overflow_hidden()
                                    .v_flex()
                                    .child(main_view),
                            ),
                    ),
            )
            .child(views::status_bar::render(self, p, cx))
            .children(overlays)
            .children(views::project_actions::overlay(self, p, window, cx));
        self.release_unused_images(window);
        root
    }
}

// Keep the open file in main for the lifetime of the application. Never unlink
// the lock file: contenders must all lock the same inode across restarts.
struct VaultLock(std::fs::File);

impl Drop for VaultLock {
    fn drop(&mut self) {
        // Explicit unlock releases the open file description even if a child forked before exec.
        let _ = self.0.unlock();
    }
}

fn claim_vault(
    vault: &StudioVault,
    socket: &std::path::Path,
) -> std::io::Result<Option<VaultLock>> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt as _;
    #[cfg(unix)]
    use std::time::Duration;

    let system = vault.root().join("_system");
    std::fs::create_dir_all(&system)?;
    let mut options = std::fs::File::options();
    #[cfg(unix)]
    options.mode(0o600);
    #[cfg(windows)]
    let lock = vh_core::fs::open_windows_lock(&system.join("app.lock"), &mut options)?;
    #[cfg(unix)]
    let lock = options
        .write(true)
        .create(true)
        .truncate(false)
        .open(system.join("app.lock"))?;
    match lock.try_lock() {
        Ok(()) => return Ok(Some(VaultLock(lock))),
        Err(std::fs::TryLockError::Error(err)) => return Err(err),
        Err(std::fs::TryLockError::WouldBlock) => {}
    }

    #[cfg(not(unix))]
    {
        let _ = socket;
        eprintln!("Clipnic is already open for this vault. Focus forwarding is unavailable.");
    }
    #[cfg(unix)]
    {
        // The owner may still be binding. Bound the wait even if a hung GUI
        // accepts the request but never replies.
        let vault = vault.clone();
        let socket = socket.to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for _ in 0..20 {
                let reply = vh_mcp::call_or_fallback(&socket, &vault, vh_core::IpcRequest::Focus);
                if reply.payload["notified_gui"] == true {
                    let _ = tx.send(());
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        if rx.recv_timeout(Duration::from_secs(2)).is_ok() {
            eprintln!("Clipnic is already open for this vault. Requested focus.");
        } else {
            eprintln!("Clipnic is already open for this vault. Focus unconfirmed.");
        }
    }
    Ok(None)
}

#[cfg(unix)]
fn spawn_ipc_listener(
    listener: std::os::unix::net::UnixListener,
    vault: StudioVault,
    event_bus: Arc<StudioEventBus>,
) {
    std::thread::spawn(move || {
        let workers = Arc::new(());
        for stream in listener.incoming().flatten() {
            dispatch_ipc(stream, &vault, &event_bus, &workers);
        }
    });
}

#[cfg(unix)]
const MAX_IPC_CONNECTIONS: usize = 10;

#[cfg(unix)]
fn dispatch_ipc(
    stream: std::os::unix::net::UnixStream,
    vault: &StudioVault,
    event_bus: &Arc<StudioEventBus>,
    workers: &Arc<()>,
) {
    // Only the listener acquires slots. It owns one permanent reference.
    if Arc::strong_count(workers) > MAX_IPC_CONNECTIONS {
        return;
    }
    // The MCP reader enforces the deadline for the entire incoming request.
    if stream.set_write_timeout(Some(std::time::Duration::from_secs(5))).is_err() {
        return;
    }
    let slot = Arc::clone(workers);
    let v = vault.clone();
    let b = Arc::clone(event_bus);
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = vh_mcp::serve_one_connection_with_bus(stream, &v, Some(&b));
        drop(slot);
    });
}

/// Pure-Rust zero-dependency event-driven wakeup primitive bridging a dedicated blocking OS
/// thread into a GPUI foreground `async` task without pinning a background executor slot.
struct AsyncWakeState {
    notified: bool,
    closed: bool,
    waker: Option<std::task::Waker>,
}

struct AsyncWakeSignal {
    state: std::sync::Mutex<AsyncWakeState>,
}

impl AsyncWakeSignal {
    fn new() -> Self {
        Self {
            state: std::sync::Mutex::new(AsyncWakeState {
                notified: false,
                closed: false,
                waker: None,
            }),
        }
    }

    fn notify(&self) {
        let waker = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.notified = true;
            guard.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn close(&self) {
        let waker = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.closed = true;
            guard.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn wait(&self) -> AsyncWakeFuture<'_> {
        AsyncWakeFuture { signal: self }
    }
}

struct AsyncWakeFuture<'a> {
    signal: &'a AsyncWakeSignal,
}

impl std::future::Future for AsyncWakeFuture<'_> {
    type Output = bool;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let mut guard = self
            .signal
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.notified {
            guard.notified = false;
            std::task::Poll::Ready(true)
        } else if guard.closed {
            std::task::Poll::Ready(false)
        } else {
            guard.waker = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    }
}

fn apply_launch_flags(app: &mut StudioApp, args: &[String], cx: &mut Context<StudioApp>) {
    let start_studio = args.iter().any(|a| a == "--open-studio");
    let start_review = args.iter().any(|a| a == "--open-review");
    let start_projects = args.iter().any(|a| a == "--open-projects");
    let start_media = args.iter().any(|a| a == "--open-media");
    let start_sounds = args.iter().any(|a| a == "--open-sounds");
    let start_export = args.iter().any(|a| a == "--open-export");
    let start_director = args.iter().any(|a| a == "--open-director");
    let start_clip_props = args.iter().any(|a| a == "--open-clip-props");
    let start_scorecard = args.iter().any(|a| a == "--open-scorecard");
    let start_team = args.iter().any(|a| a == "--open-team");
    let start_library = args.iter().any(|a| a == "--open-library");
    let start_skills = args.iter().any(|a| a == "--open-skills");
    let start_workflows = args.iter().any(|a| a == "--open-workflows");
    let start_21st = args.iter().any(|a| a == "--open-21st");
    let start_design = args.iter().any(|a| a == "--open-design");
    let start_design_boards = args.iter().any(|a| a == "--open-design-boards");
    let start_design_docs = args.iter().any(|a| a == "--open-design-docs");
    let start_packaging = args.iter().any(|a| a == "--open-packaging");
    let start_settings = args.iter().any(|a| a == "--open-settings");
    let start_team_popover = args.iter().any(|a| a == "--open-team-popover");
    let start_light = args.iter().any(|a| a == "--open-light");
    let mut start_conv = false;
    let mut start_conv_id: Option<String> = None;
    for arg in args {
        if arg == "--open-conv" {
            start_conv = true;
        } else if let Some(id) = arg.strip_prefix("--open-conv=") {
            start_conv = true;
            if !id.is_empty() {
                start_conv_id = Some(id.to_owned());
            }
        }
    }

    if start_light {
        app.is_dark = false;
    }
    if start_scorecard && app.selected_slug.is_some() {
        app.active_section = NavSection::Studio;
        app.film_tab = FilmTab::Review;
        app.show_inspector(crate::state::InspectorTab::Quality);
    } else if start_packaging && app.selected_slug.is_some() {
        app.active_section = NavSection::Studio;
        app.film_tab = FilmTab::Packaging;
    } else if start_sounds && app.selected_slug.is_some() {
        app.active_section = NavSection::Studio;
        app.film_tab = FilmTab::Media;
        app.media_bin_category = 5;
    } else if start_media && app.selected_slug.is_some() {
        app.active_section = NavSection::Studio;
        app.film_tab = FilmTab::Media;
    } else if start_export && app.selected_slug.is_some() {
        app.active_section = NavSection::Studio;
        app.film_tab = FilmTab::Review;
        app.open_export_modal();
    } else if start_director && app.selected_slug.is_some() {
        app.open_hybrid_director_panel();
    } else if start_clip_props && app.selected_slug.is_some() {
        app.active_section = NavSection::Studio;
        app.film_tab = FilmTab::Review;
        app.inspector_open = true;
        app.selected_timeline_clip_id = app.timeline_history.current.timeline.video_clips
            .first().map(|clip| clip.clip_id.clone());
        app.inspector_tab = crate::state::InspectorTab::Clip;
    } else if (start_review || start_studio) && app.selected_slug.is_some() {
        app.active_section = NavSection::Studio;
        app.film_tab = FilmTab::Review;
    } else if start_projects {
        app.active_section = NavSection::Projects;
    } else if start_team {
        app.active_section = NavSection::AiTeam;
    } else if start_skills {
        app.active_section = NavSection::Library;
        app.selected_library_tab = 1;
    } else if start_library {
        app.active_section = NavSection::Library;
        app.selected_library_tab = 0;
    } else if start_workflows {
        app.active_section = NavSection::Workflows;
    } else if start_21st {
        app.active_section = NavSection::Components21st;
    } else if start_design_boards {
        app.active_section = NavSection::DesignCraft;
        app.design_craft_tab = 1;
    } else if start_design_docs {
        app.active_section = NavSection::DesignCraft;
        app.design_craft_tab = 2;
    } else if start_design {
        app.active_section = NavSection::DesignCraft;
        app.design_craft_tab = 0;
    } else if start_settings {
        app.active_section = NavSection::Settings;
    } else if start_team_popover {
        app.active_section = NavSection::NewConversation;
        app.team_menu_open = true;
    } else if start_conv {
        let target_id = if let Some(ref query) = start_conv_id {
            app.conversations
                .iter()
                .find(|c| c.id.as_str() == query.as_str())
                .or_else(|| {
                    app.conversations
                        .iter()
                        .find(|c| c.id.as_str().starts_with(query.as_str()))
                })
                .map(|c| c.id.clone())
        } else {
            let with_messages = vh_ledger::Ledger::open(&app.vault.ledger_path())
                .ok()
                .and_then(|ledger| {
                    app.conversations.iter().find_map(|c| {
                        ledger
                            .list_messages(&c.id)
                            .ok()
                            .filter(|msgs| !msgs.is_empty())
                            .map(|_| c.id.clone())
                    })
                });
            with_messages.or_else(|| app.conversations.first().map(|c| c.id.clone()))
        };
        if let Some(conv_id) = target_id {
            app.open_conversation(&conv_id, cx);
        }
    }
}

fn resolve_vault_root_from_args(
    args: &[String],
    env_vault: Option<std::ffi::OsString>,
    cwd: &std::path::Path,
    exe_path: Option<&std::path::Path>,
) -> PathBuf {
    let mut cli_vault: Option<PathBuf> = None;
    let mut idx = 1usize;
    while idx < args.len() {
        if let Some(val) = args[idx].strip_prefix("--vault=") {
            if !val.trim().is_empty() {
                cli_vault = Some(PathBuf::from(val));
            }
        } else if args[idx] == "--vault"
            && let Some(next) = args.get(idx + 1)
            && !next.trim().is_empty()
            && !next.starts_with("--")
        {
            cli_vault = Some(PathBuf::from(next));
            idx += 1;
        }
        idx += 1;
    }

    let raw = cli_vault
        .or_else(|| {
            env_vault
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from("studio-vault"));

    let resolved = if raw.is_absolute() {
        raw
    } else {
        let cwd_candidate = cwd.join(&raw);
        if cwd_candidate.is_dir() {
            cwd_candidate
        } else if raw == std::path::Path::new("studio-vault") {
            let exe_fallback = exe_path.and_then(|exe| {
                let exe_dir = exe.parent()?;
                [
                    exe_dir.join("../../studio-vault"),
                    exe_dir.join("../studio-vault"),
                    exe_dir.join("../../../studio-vault"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            });
            exe_fallback.unwrap_or(cwd_candidate)
        } else {
            cwd_candidate
        }
    };

    std::fs::canonicalize(&resolved).unwrap_or(resolved)
}

fn main() {
    vh_core::fs::ignore_file_size_signal();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let args: Vec<String> = std::env::args().collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let exe_path = std::env::current_exe().ok();
    let vault_root = resolve_vault_root_from_args(
        &args,
        vh_core::compat::var_os("CLIPNIC_VAULT"),
        &cwd,
        exe_path.as_deref(),
    );
    let vault = StudioVault::new(vault_root);
    let socket = vh_mcp::socket_path_for_vault(vault.root());
    let _lock = match claim_vault(&vault, &socket) {
        Ok(Some(lock)) => lock,
        Ok(None) => return,
        Err(err) => {
            vh_core::failure::record(vault.root(), "app", "lock", None);
            eprintln!("Cannot lock vault {}: {err}", vault.root().display());
            std::process::exit(1);
        }
    };
    vh_core::failure::log_atomic_saves_to(vault.root(), "app");
    startup_sweep::run(vault.root());
    #[cfg(unix)]
    let listener = vh_mcp::bind_secure_socket(&socket).unwrap_or_else(|err| {
        vh_core::failure::record(vault.root(), "app", "listen", None);
        eprintln!(
            "Cannot open {}: {err}. Set CLIPNIC_SOCK to a free path.",
            socket.display()
        );
        std::process::exit(1);
    });
    let event_bus = Arc::new(StudioEventBus::new());

    let start_light = args.iter().any(|a| a == "--open-light");

    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            apply_studio_theme(!start_light, None, cx);

            let bounds = Bounds::centered(None, size(px(1480.0), px(920.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1000.0), px(700.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Clipnic".into()),
                    ..Default::default()
                }),
                app_id: Some("clipnic".into()),
                ..Default::default()
            };

            let vault_win = vault.clone();
            let bus_win = Arc::clone(&event_bus);
            let launch_args = args.clone();
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                let entity = cx.new(|cx| {
                    let mut app = StudioApp::new(vault_win, bus_win, window, cx);
                    apply_launch_flags(&mut app, &launch_args, cx);
                    if let Some(notice) = defaults::take_recovery_notice() {
                        app.status_notice = Some(notice);
                    }
                    app
                });

                // Accept queued requests only after StudioApp has subscribed.
                #[cfg(unix)]
                spawn_ipc_listener(listener, vault, event_bus);

                // Event-driven 0 Hz IPC bus listener: a single dedicated OS thread parks on
                // `Receiver::recv()` (never pinning a GPUI background executor slot) and wakes
                // the GPUI foreground async task via a pure-Rust `AsyncWakeSignal` Future.
                let weak_ipc = entity.downgrade();
                let ipc_window = window.window_handle();
                let initial_bus_rx = entity.update(cx, |this, _| this.take_bus_rx());
                if let Some(ipc_rx) = initial_bus_rx {
                    let wake_signal = Arc::new(AsyncWakeSignal::new());
                    let pending_queue: Arc<std::sync::Mutex<std::collections::VecDeque<vh_core::StudioEvent>>> =
                        Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
                    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    entity.update(cx, |this, _| {
                        this.attach_ipc_shutdown(Arc::clone(&stop_flag));
                    });

                    let thread_signal = Arc::clone(&wake_signal);
                    let thread_queue = Arc::clone(&pending_queue);
                    let thread_stop = Arc::clone(&stop_flag);
                    let _ = std::thread::Builder::new()
                        .name("vhp-ipc-wake".to_owned())
                        .spawn(move || {
                            while !thread_stop.load(std::sync::atomic::Ordering::Acquire) {
                                let Ok(first_ev) = ipc_rx.recv() else {
                                    break;
                                };
                                if thread_stop.load(std::sync::atomic::Ordering::Acquire) {
                                    break;
                                }
                                if let Ok(mut q) = thread_queue.lock() {
                                    q.push_back(first_ev);
                                    while let Ok(next_ev) = ipc_rx.try_recv() {
                                        q.push_back(next_ev);
                                    }
                                }
                                thread_signal.notify();
                            }
                            thread_signal.close();
                        });

                    cx.spawn(async move |cx| {
                        loop {
                            if !wake_signal.wait().await {
                                break;
                            }
                            let batch: Vec<vh_core::StudioEvent> = pending_queue
                                .lock()
                                .map_or_else(|_| Vec::new(), |mut q| q.drain(..).collect());
                            if batch.is_empty() {
                                continue;
                            }
                            let ok = weak_ipc.update(cx, |this, cx| {
                                let mut focus_requested = false;
                                for ev in batch {
                                    if matches!(ev, vh_core::StudioEvent::FocusRequested) {
                                        focus_requested = true;
                                    }
                                    this.apply_studio_event(ev);
                                }
                                if focus_requested {
                                    let _ = ipc_window.update(cx, |_, window, _| {
                                        window.activate_window();
                                    });
                                }
                                cx.notify();
                            });
                            if ok.is_err() {
                                stop_flag.store(true, std::sync::atomic::Ordering::Release);
                                break;
                            }
                        }
                    })
                    .detach();
                }

                // Adaptive background loop: 40ms (25fps) while playback, streaming chat, or jobs
                // are active, and 250ms zero-disk-I/O check when idle.
                let weak = entity.downgrade();
                let bg_wake = entity.read(cx).background_wake();
                cx.spawn(async move |cx| {
                    let mut fast_mode = true;
                    loop {
                        let interval_ms = if fast_mode { 40 } else { 250 };
                        crate::state::wait_background_or_wake(
                            &bg_wake,
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(interval_ms)),
                        )
                        .await;
                        let ok = weak.update(cx, |this, cx| {
                            crate::views::status_bar::poll(this, cx);
                            let dirty = this.tick_background();
                            fast_mode = dirty || this.has_active_background_work();
                            if dirty {
                                cx.notify();
                            }
                        });
                        if ok.is_err() {
                            break;
                        }
                    }
                })
                .detach();

                entity
            });
            if let Err(err) = opened {
                eprintln!("Clipnic failed to open window: {err}");
                cx.quit();
            }
        });
}

#[cfg(test)]
mod tests {
    use crate::state::{AspectRatioGuide, FilmTab, NavSection, StudioApp};
    use crate::theme::apply_studio_theme;
    use crate::views::primitives::{extract_local_image_paths, strip_yaml_frontmatter};
    use gpui_kit::gpui;
    use std::path::PathBuf;
    use std::sync::Arc;
    use vh_mcp::StudioEventBus;
    use vh_vault::StudioVault;

    #[cfg(windows)]
    #[test]
    fn second_launch_leaves_windows_vault_lock_with_owner() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let socket = tmp.path().join("unused");
        let owner = super::claim_vault(&vault, &socket).unwrap().unwrap();
        assert!(super::claim_vault(&vault, &socket).unwrap().is_none());
        drop(owner);
        assert!(super::claim_vault(&vault, &socket).unwrap().is_some());
    }

    #[test]
    #[cfg(unix)]
    fn w3_ipc_refuses_overflow_and_reuses_slots() {
        use super::{MAX_IPC_CONNECTIONS, dispatch_ipc};
        use std::io::Read;
        use std::os::unix::net::UnixStream;
        use std::time::{Duration, Instant};
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let bus = Arc::new(StudioEventBus::new());
        let workers = Arc::new(());
        let connect = || {
            let (client, server) = UnixStream::pair().unwrap();
            dispatch_ipc(server, &vault, &bus, &workers);
            client
        };
        let clients: Vec<_> = (0..MAX_IPC_CONNECTIONS).map(|_| connect()).collect();
        let mut extra = connect();
        extra
            .set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        assert_eq!(extra.read(&mut [0]).unwrap(), 0);
        drop(clients);
        let start = Instant::now();
        while Arc::strong_count(&workers) > 1 {
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(5));
        }
        let _client = connect();
        assert_eq!(Arc::strong_count(&workers), 2);
    }

    #[test]
    #[cfg(unix)]
    fn attack_ipc_trickling_slow_client_holds_slot_past_timeout() {
        use super::dispatch_ipc;
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        use std::time::{Duration, Instant};

        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let bus = Arc::new(StudioEventBus::new());
        let workers = Arc::new(());

        let (mut trickle, trickle_srv) = UnixStream::pair().unwrap();
        dispatch_ipc(trickle_srv, &vault, &bus, &workers);
        assert_eq!(Arc::strong_count(&workers), 2);
        let start = Instant::now();
        for _ in 0..13 {
            if trickle.write_all(b"{").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        let held_past_timeout =
            Arc::strong_count(&workers) > 1 && start.elapsed() >= Duration::from_secs(6);
        drop(trickle);
        let cleanup_deadline = Instant::now() + Duration::from_secs(7);
        while Arc::strong_count(&workers) > 1 && Instant::now() < cleanup_deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !held_past_timeout && start.elapsed() >= Duration::from_secs(4),
            "trickling slow client held IPC slot for {:?} (>5s timeout)",
            start.elapsed()
        );
    }

    #[test]
    #[cfg(unix)]
    fn h8_second_launch_focuses_first_and_releases_lock_on_exit() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let socket = tmp.path().join("ipc");
        let first = super::claim_vault(&vault, &socket).unwrap().unwrap();
        let listener = vh_mcp::bind_secure_socket(&socket).unwrap();
        let bus = Arc::new(StudioEventBus::new());
        let events = bus.subscribe();
        let second = std::thread::spawn({
            let vault = vault.clone();
            let socket = socket.clone();
            move || super::claim_vault(&vault, &socket).unwrap()
        });
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if let Ok((stream, _)) = listener.accept() {
                vh_mcp::serve_one_connection_with_bus(stream, &vault, Some(&bus)).unwrap();
                break;
            }
            if second.is_finished() || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(second.join().unwrap().is_none());
        assert!(matches!(
            events.try_recv(),
            Ok(vh_core::StudioEvent::FocusRequested)
        ));
        drop(first);
        assert!(super::claim_vault(&vault, &socket).unwrap().is_some());
    }

    #[gpui::test]
    fn cold_launch_lands_on_new_conversation_and_supports_v7_views(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = std::env::temp_dir().join(format!(
            "vh-app-ui-test-{}",
            ulid::Ulid::new().to_string().to_ascii_lowercase()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let vault = StudioVault::new(tmp.clone());
        let bus = Arc::new(StudioEventBus::new());

        let (view, cx_win) =
            cx.add_window_view(|window, cx| StudioApp::new(vault, bus, window, cx));

        view.read_with(cx_win, |app, _cx| {
            assert_eq!(app.active_section, NavSection::Projects);
            assert!(app.is_dark);
            assert!(!app.split_studio_open);
            assert_eq!(app.new_conv_agent.as_str(), "orchestrator");
            assert_eq!(app.design_boards.len(), 9);
            assert_eq!(app.aspect_guide, AspectRatioGuide::Off);
            assert_eq!(app.studio_doctor.pillars.len(), 16);
            assert!(app.huashu_doctor.probe_in_flight);
            assert_eq!(app.inspector_tab, crate::state::InspectorTab::Chat);
            assert!(!app.export_modal_open);
            assert!(app.export_burn_captions);
            assert_eq!(app.draw_color, 0xe0_a458);
            assert!((app.timeline_dock_height - 226.0).abs() < 0.5);
            assert_eq!(app.timeline_history.current.revision, 1);
        });

        view.update_in(cx_win, |app, window, cx| {
            app.toggle_theme(window, cx);
            app.split_studio_open = true;
            app.team_menu_open = true;
            app.active_section = NavSection::DesignCraft;
            app.film_tab = FilmTab::Media;
            app.export_modal_open = true;
            app.aspect_guide = app.aspect_guide.next();
            assert!(!app.is_dark);
            assert!(app.split_studio_open);
            assert!(app.team_menu_open);
            assert_eq!(app.active_section, NavSection::DesignCraft);
            assert_eq!(app.film_tab, FilmTab::Media);
            assert!(app.export_modal_open);
            assert_eq!(app.aspect_guide, AspectRatioGuide::Ratio16x9);
            assert!(app.close_all_popovers());
            assert!(!app.team_menu_open);
        });

        assert_eq!(
            strip_yaml_frontmatter("---\nname: Dash\n---\n\n# Heading"),
            "# Heading"
        );
        assert_eq!(extract_local_image_paths("no paths here").len(), 0);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn chat_media_and_lightbox_defaults_and_safe_noops(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = std::env::temp_dir().join(format!(
            "vh-app-media-test-{}",
            ulid::Ulid::new().to_string().to_ascii_lowercase()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let vault = StudioVault::new(tmp.clone());
        let bus = Arc::new(StudioEventBus::new());

        let (view, cx_win) =
            cx.add_window_view(|window, cx| StudioApp::new(vault, bus, window, cx));

        view.read_with(cx_win, |app, _cx| {
            assert!(app.chat_video_player.is_none());
            assert!(app.chat_audio_preview.is_none());
            assert!(app.chat_media_thumbs.is_empty());
            assert_eq!(app.lightbox_gallery, Vec::<PathBuf>::new());
        });

        view.update_in(cx_win, |app, _window, _cx| {
            assert!(!app.handle_chat_media_link("https://example.com"));
            app.lightbox_step(1);
            app.chat_video_stop();
            app.chat_audio_stop();
            app.close_image_lightbox();
            assert!(app.chat_video_player.is_none());
            assert!(app.chat_audio_preview.is_none());
            assert!(app.lightbox_image.is_none());
            assert_eq!(app.lightbox_gallery, Vec::<PathBuf>::new());
        });

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn wave2_ipc_sync_events_and_new_project_defaults(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = std::env::temp_dir().join(format!(
            "vh-app-wave2-test-{}",
            ulid::Ulid::new().to_string().to_ascii_lowercase()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let vault = StudioVault::new(tmp.clone());
        let bus = Arc::new(StudioEventBus::new());

        let (view, cx_win) =
            cx.add_window_view(|window, cx| StudioApp::new(vault.clone(), bus.clone(), window, cx));

        view.update_in(cx_win, |app, _window, _cx| {
            // Default chat routing settings
            assert!(app.chat_routing_settings.attach_studio_mcp_per_run);
            assert!(app.chat_routing_settings.enable_capability_prerouting);
            app.chat_routing_settings.attach_studio_mcp_per_run = false;
            assert!(!app.chat_routing_settings.attach_studio_mcp_per_run);

            // Creating a new project must open Studio Edit (`FilmTab::Review`), not purged Plan
            app.create_new_project();
            assert_eq!(app.active_section, NavSection::Studio);
            assert_eq!(app.film_tab, FilmTab::Review);
            let slug = app.selected_slug.clone().expect("created project slug");

            // Stage a suggestion batch on disk and deliver SuggestionBatchPosted via bus
            let proj_dir = vault.project_dir(&slug);
            let sugg_dir = proj_dir.join("work/suggestions");
            std::fs::create_dir_all(&sugg_dir).expect("mkdir suggestions");
            let batch = vh_timeline::TimelineSuggestionBatch {
                id: "batch-w2".to_owned(),
                author: "Vega".to_owned(),
                summary: "Add marker".to_owned(),
                ops: vec![vh_timeline::TimelineOp::SetMarker {
                    marker: vh_timeline::TimelineMarker {
                        marker_id: "mk-w2".to_owned(),
                        timeline_ms: 1_200,
                        label: "Hook".to_owned(),
                    },
                }],
                created_ms: 1_700_000_000_000,
            };
            std::fs::write(
                sugg_dir.join("batch-w2.json"),
                serde_json::to_string(&batch).expect("json"),
            )
            .expect("write batch");

            bus.publish(vh_core::StudioEvent::SeekTimelineRequested {
                slug: slug.clone(),
                position_ms: 2_500,
            });
            bus.publish(vh_core::StudioEvent::SuggestionBatchPosted {
                slug: slug.clone(),
                batch_id: "batch-w2".to_owned(),
            });
            bus.publish(vh_core::StudioEvent::PackagingUpdated { slug: slug.clone() });
            bus.publish(vh_core::StudioEvent::TaskEvent {
                task_id: "task-w2".to_owned(),
                status: "working".to_owned(),
                step: "encoding".to_owned(),
                degraded: false,
            });
            bus.publish(vh_core::StudioEvent::OpenProjectRequested { slug: slug.clone() });

            assert!(app.tick_background());
            assert_eq!(app.playhead_ms, 2_500);
            assert_eq!(app.active_section, NavSection::Studio);
            assert_eq!(app.film_tab, FilmTab::Review);
            assert!(app.jobs.active_job.as_deref().is_some_and(|s| s.contains("task-w2")));
            let staged = crate::views::timeline_view::read_ui_state()
                .pending_suggestion
                .expect("staged suggestion batch pushed to timeline_view");
            assert_eq!(staged.batch_id, "batch-w2");
            crate::views::timeline_view::clear_pending_suggestion_batch();

            // Verify capability routes were synced at startup
            let ledger = vh_ledger::Ledger::open(&vault.ledger_path()).expect("open ledger");
            let routes = ledger
                .list_capability_routes()
                .expect("list capability routes");
            assert!(!routes.is_empty(), "capability routes must be synced at startup");
        });

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn launch_flags_route_projects_and_subtabs_cleanly(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = std::env::temp_dir().join(format!(
            "vh-app-flags-test-{}",
            ulid::Ulid::new().to_string().to_ascii_lowercase()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let vault = StudioVault::new(tmp.clone());
        let bus = Arc::new(StudioEventBus::new());

        let (view, cx_win) =
            cx.add_window_view(|window, cx| StudioApp::new(vault, bus, window, cx));

        view.update_in(cx_win, |app, _window, cx| {
            let args = |flag: &str| vec!["clipnic-app".to_owned(), flag.to_owned()];

            super::apply_launch_flags(app, &args("--open-projects"), cx);
            assert_eq!(app.active_section, NavSection::Projects);

            super::apply_launch_flags(app, &args("--open-library"), cx);
            assert_eq!(app.active_section, NavSection::Library);
            assert_eq!(app.selected_library_tab, 0);

            super::apply_launch_flags(app, &args("--open-skills"), cx);
            assert_eq!(app.active_section, NavSection::Library);
            assert_eq!(app.selected_library_tab, 1);

            super::apply_launch_flags(app, &args("--open-workflows"), cx);
            assert_eq!(app.active_section, NavSection::Workflows);

            super::apply_launch_flags(app, &args("--open-design-boards"), cx);
            assert_eq!(app.active_section, NavSection::DesignCraft);
            assert_eq!(app.design_craft_tab, 1);

            super::apply_launch_flags(app, &args("--open-design-docs"), cx);
            assert_eq!(app.active_section, NavSection::DesignCraft);
            assert_eq!(app.design_craft_tab, 2);

            super::apply_launch_flags(app, &args("--open-design"), cx);
            assert_eq!(app.active_section, NavSection::DesignCraft);
            assert_eq!(app.design_craft_tab, 0);

            app.create_new_project();
            super::apply_launch_flags(app, &args("--open-scorecard"), cx);
            assert_eq!(app.active_section, NavSection::Studio);
            assert_eq!(app.film_tab, FilmTab::Review);
            assert!(app.inspector_open);
            assert!(app.final_check_open, "the score now lives in the Final Check sheet");

            super::apply_launch_flags(app, &args("--open-clip-props"), cx);
            assert_eq!(app.active_section, NavSection::Studio);
            assert_eq!(app.film_tab, FilmTab::Review);
            assert!(app.inspector_open);
            assert_eq!(app.inspector_tab, crate::state::InspectorTab::Clip);

            super::apply_launch_flags(app, &args("--open-director"), cx);
            assert_eq!(app.active_section, NavSection::Studio);
            assert_eq!(app.film_tab, FilmTab::Review);
            assert!(app.inspector_open);
            assert_eq!(app.inspector_tab, crate::state::InspectorTab::Director);
        });

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[gpui::test]
    fn hybrid_director_offthread_persistence_project_isolation_and_no_ghost_dirs(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path().to_path_buf());
        let bus = Arc::new(StudioEventBus::new());

        let (view, cx_win) =
            cx.add_window_view(|window, cx| StudioApp::new(vault.clone(), bus.clone(), window, cx));

        view.update_in(cx_win, |app, _window, _cx| {
            app.create_new_project();
            let slug_a = app.selected_slug.clone().expect("slug A");
            app.open_hybrid_director_panel();
            assert_eq!(app.active_section, NavSection::Studio);
            assert_eq!(app.film_tab, FilmTab::Review);
            assert!(app.inspector_open);
            assert_eq!(app.inspector_tab, crate::state::InspectorTab::Director);
            assert!(app.hybrid_storyboard.is_none());

            // Create 4-beat starter storyboard and mutate optics + add/delete shot off-thread.
            app.create_starter_hybrid_storyboard();
            assert_eq!(app.hybrid_storyboard.as_ref().map(|s| s.shots.len()), Some(4));
            app.mutate_selected_storyboard_shot(|shot| {
                shot.optics.camera_motion = vh_core::CameraMotionPreset::CrashZoom;
            });
            app.add_hybrid_storyboard_shot();
            assert_eq!(app.hybrid_storyboard.as_ref().map(|s| s.shots.len()), Some(5));
            assert_eq!(app.director_selected_shot_idx, 4);
            app.delete_hybrid_storyboard_shot(4);
            assert_eq!(app.hybrid_storyboard.as_ref().map(|s| s.shots.len()), Some(4));
            assert_eq!(app.director_selected_shot_idx, 3);
            // Deleting an earlier beat must keep selection pinned to the same active beat.
            app.add_hybrid_storyboard_shot();
            assert_eq!(app.director_selected_shot_idx, 4);
            let selected_id_before = app
                .hybrid_storyboard
                .as_ref()
                .expect("sb")
                .shots[4]
                .shot_id
                .clone();
            app.delete_hybrid_storyboard_shot(3);
            assert_eq!(app.director_selected_shot_idx, 3);
            assert_eq!(
                app.hybrid_storyboard.as_ref().expect("sb").shots[3].shot_id,
                selected_id_before
            );

            // Wait for off-thread atomic save to complete.
            let sb_file_a = vh_codefilm::storyboard_file_path(&vault.project_dir(&slug_a));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            // Several saves can be queued; wait for the last one, not just the first file.
            while std::time::Instant::now() < deadline {
                app.tick_background();
                let saved = vh_codefilm::load_storyboard(&vault.project_dir(&slug_a))
                    .is_ok_and(|sb| {
                        sb.shots.first().map(|s| s.optics.camera_motion)
                            == Some(vh_core::CameraMotionPreset::CrashZoom)
                    });
                if saved {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            assert!(sb_file_a.is_file(), "work/storyboard.json must be saved off-thread");
            let loaded_a =
                vh_codefilm::load_storyboard(&vault.project_dir(&slug_a)).expect("load A");
            assert_eq!(
                loaded_a.shots[0].optics.camera_motion,
                vh_core::CameraMotionPreset::CrashZoom
            );

            // Switch to Project B: state must clear immediately without leaking Project A's storyboard.
            app.create_new_project();
            let slug_b = app.selected_slug.clone().expect("slug B");
            assert_ne!(slug_a, slug_b);
            assert!(app.hybrid_storyboard.is_none());
            assert_eq!(app.director_selected_shot_idx, 0);
            assert!(app.director_validation.is_none());
            assert!(!app.director_assembling);

            // Switch back to Project A: off-thread load must restore persisted storyboard cleanly.
            app.select_project(&slug_a);
            assert!(app.hybrid_storyboard.is_none());
            let reload_deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while std::time::Instant::now() < reload_deadline {
                app.tick_background();
                if app.hybrid_storyboard.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            let restored = app
                .hybrid_storyboard
                .as_ref()
                .expect("project A storyboard must reload off-thread");
            assert_eq!(
                restored.shots[0].optics.camera_motion,
                vh_core::CameraMotionPreset::CrashZoom
            );

            // Delete Project A's directory and verify save NEVER resurrects a ghost directory!
            let proj_dir_a = vault.project_dir(&slug_a);
            std::fs::remove_dir_all(&proj_dir_a).expect("remove deleted project dir");
            app.mutate_selected_storyboard_shot(|shot| {
                shot.optics.lens_mm = vh_core::LensMm::Mm85;
            });
            let ghost_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while std::time::Instant::now() < ghost_deadline {
                app.tick_background();
                if app
                    .status_notice
                    .as_deref()
                    .is_some_and(|m| m.contains("Storyboard save warning"))
                {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            assert!(
                !proj_dir_a.exists(),
                "saving storyboard for a deleted project must never recreate ghost directories"
            );
        });
    }

    #[test]
    fn resolve_vault_root_parses_cli_flag_and_exe_fallback() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let custom_vault = tmp.path().join("custom-vault");
        std::fs::create_dir_all(&custom_vault).expect("mkdir custom");

        let args_split = vec![
            "clipnic-app".to_owned(),
            "--vault".to_owned(),
            custom_vault.to_string_lossy().into_owned(),
        ];
        let got_split =
            super::resolve_vault_root_from_args(&args_split, None, tmp.path(), None);
        assert_eq!(got_split, std::fs::canonicalize(&custom_vault).expect("canon"));

        let args_eq = vec![
            "clipnic-app".to_owned(),
            format!("--vault={}", custom_vault.display()),
        ];
        let got_eq = super::resolve_vault_root_from_args(&args_eq, None, tmp.path(), None);
        assert_eq!(got_eq, std::fs::canonicalize(&custom_vault).expect("canon"));

        // Exe-relative ../../studio-vault fallback when CWD has no studio-vault.
        let repo_sim = tmp.path().join("repo-sim");
        let exe_dir = repo_sim.join("target/release");
        let fallback_vault = repo_sim.join("studio-vault");
        let other_cwd = tmp.path().join("unrelated-cwd");
        std::fs::create_dir_all(&exe_dir).expect("mkdir exe_dir");
        std::fs::create_dir_all(&fallback_vault).expect("mkdir fallback_vault");
        std::fs::create_dir_all(&other_cwd).expect("mkdir cwd");
        let fake_exe = exe_dir.join("clipnic-app");
        let got_fallback = super::resolve_vault_root_from_args(
            &["clipnic-app".to_owned()],
            None,
            &other_cwd,
            Some(&fake_exe),
        );
        assert_eq!(
            got_fallback,
            std::fs::canonicalize(&fallback_vault).expect("canon fallback")
        );
    }

    #[gpui::test]
    fn track1_ghost_non_resurrection_cinema_stop_packaging_and_slash_routing(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault_root = tmp.path().to_path_buf();
        let vault = StudioVault::new(vault_root.clone());
        let bus = Arc::new(StudioEventBus::new());

        // Seed two projects in ledger: one real dir (`real-film`) and one deleted ghost (`ghost-film`).
        let real_slug = vh_core::ProjectSlug::parse("real-film").expect("real slug");
        let ghost_slug = vh_core::ProjectSlug::parse("ghost-film").expect("ghost slug");
        std::fs::create_dir_all(vault.project_dir(&real_slug).join("deliverables"))
            .expect("mkdir real");
        let video_file = vault.project_dir(&real_slug).join("deliverables/demo.mp4");
        std::fs::write(&video_file, b"not-a-real-mp4-header-placeholder").expect("write video");
        {
            let mut ledger = vh_ledger::Ledger::open(&vault.ledger_path()).expect("ledger");
            let _ = ledger.create_project(
                &real_slug,
                "Real Launch Film",
                vh_core::ProjectKind::Hybrid,
                "Projects/Active/real-film",
                &vh_core::ClientRequestId::generate(),
            );
            let _ = ledger.create_project(
                &ghost_slug,
                "Deleted Ghost Film",
                vh_core::ProjectKind::Hybrid,
                "Projects/Active/ghost-film",
                &vh_core::ClientRequestId::generate(),
            );
        }

        let (view, cx_win) =
            cx.add_window_view(|window, cx| StudioApp::new(vault.clone(), bus, window, cx));

        view.update_in(cx_win, |app, window, cx| {
            // 1. Full Packaging Pack save writes complete markdown (not stub).
            app.select_project(&real_slug);
            app.flush_pending_pkg_inputs_reset(window, cx);
            app.pkg_title_a_input.update(cx, |st, cx| {
                st.set_value("How I Automated 10s Motion Films".to_owned(), window, cx);
            });
            app.pkg_title_alt_input.update(cx, |st, cx| {
                st.set_value("Why This Local Motion Stack Wins".to_owned(), window, cx);
            });
            app.export_youtube_packaging_pack(cx);
            let pkg_path = vault.project_dir(&real_slug).join("deliverables/PACKAGING.md");
            let pkg_md = std::fs::read_to_string(&pkg_path).expect("read PACKAGING.md");
            assert!(pkg_md.contains("## Thumbnail Brief"));
            assert!(pkg_md.contains("Portrait Plate"));
            assert!(pkg_md.contains("Expression"));
            assert!(pkg_md.contains("[FAV]"));
            assert!(pkg_md.contains("## Description"));
            assert!(pkg_md.contains("## Chapters"));
            assert!(pkg_md.contains("## Tags"));
            assert!(pkg_md.contains("## Pinned Comment"));
            assert!(!pkg_md.contains('\u{2013}') && !pkg_md.contains('\u{2014}'));

            // 2. Cinema Lightbox stops cleanly on close when no inline video card is mounted.
            app.active_section = NavSection::Studio;
            app.film_tab = FilmTab::Media;
            assert!(app.handle_chat_media_link(&video_file.to_string_lossy()));
            assert!(
                app.chat_video_player
                    .as_ref()
                    .is_some_and(|p| p.expanded_lightbox),
                "unmounted video link must launch directly into Cinema Lightbox"
            );
            app.dismiss_cinema_video_lightbox();
            assert!(
                app.chat_video_player.is_none(),
                "closing Cinema Lightbox without a mounted inline card must stop playback completely"
            );

            // 3. Selecting a deleted ghost project must NOT resurrect directory on disk AND must clear state.
            app.agent_touched_clips.insert("clip-stale".to_owned());
            app.select_project(&ghost_slug);
            assert!(
                !vault.project_dir(&ghost_slug).exists(),
                "selecting a deleted ghost project must NEVER resurrect work/timeline.json on disk"
            );
            assert!(app.agent_touched_clips.is_empty());
            assert!(app.live_agent_stills.is_empty());
            assert!(app.overlays.is_empty());
            assert!(app.pending_pkg_inputs_reset);

            // 4. Clearing draft clears pending_library_action.
            app.pending_library_action = Some(crate::chat_routing::LibraryChatAction::RunSkill {
                slug: "huashu-motion".to_owned(),
            });
            app.start_new_conversation(window, cx);
            assert!(app.pending_library_action.is_none());

            // 5. Slash autocomplete expands up to 24 items, prioritizes Huashu skills, and includes workflows.
            app.skills = (0..18)
                .map(|i| vh_vault::StudioSkill {
                    name: format!("alpha-skill-{i:02}"),
                    category: "General".to_owned(),
                    description: "Skill".to_owned(),
                    path: PathBuf::from(format!("skill-{i}.md")),
                    engine_scope: "any".to_owned(),
                    markdown: String::new(),
                })
                .chain([vh_vault::StudioSkill {
                    name: "huashu-motion".to_owned(),
                    category: "Huashu Best One".to_owned(),
                    description: "GSAP motion".to_owned(),
                    path: PathBuf::from("huashu-motion.md"),
                    engine_scope: "huashu-motion".to_owned(),
                    markdown: String::new(),
                }])
                .collect();
            app.workflows = vec![vh_vault::StudioWorkflow {
                id: "launch-film".to_owned(),
                title: "Launch Film Pipeline".to_owned(),
                description: "End to end".to_owned(),
                path: PathBuf::from("launch.md"),
                markdown: String::new(),
            }];
            app.slash_menu_open = true;
            app.mention_menu_open = false;
            app.autocomplete_query.clear();
            let items = app.autocomplete_items();
            assert!(items.len() > 10 && items.len() <= 24);
            assert_eq!(items[0].insert, "/huashu-motion");
            assert!(items.iter().any(|i| i.subtitle == "Workflow"));
        });
    }

    /// Timing probe for UI-thread work, run by hand against a copy of a real vault:
    /// `CLIPNIC_MEASURE_VAULT=<copy> CLIPNIC_MEASURE_SLUG=<slug> cargo test -p vh-app --release
    /// measure_ui_thread_costs -- --ignored --nocapture`. Never point it at the live vault: the
    /// app writes into the vault it opens.
    #[gpui::test]
    #[ignore = "manual timing probe; needs CLIPNIC_MEASURE_VAULT"]
    fn measure_ui_thread_costs(cx: &mut gpui::TestAppContext) {
        use std::time::Instant;
        const RUNS: usize = 9;
        fn median(mut v: Vec<f64>) -> f64 {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        }
        // On-CPU and run-queue wait time of this thread (ms), to tell our work from load.
        fn schedstat() -> (f64, f64) {
            let s = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
            let mut it = s.split_whitespace().map(|v| v.parse::<f64>().unwrap_or(0.0));
            (it.next().unwrap_or(0.0) / 1e6, it.next().unwrap_or(0.0) / 1e6)
        }
        let Some(root) = vh_core::compat::var_os("CLIPNIC_MEASURE_VAULT").map(PathBuf::from) else {
            eprintln!("CLIPNIC_MEASURE_VAULT not set; skipping");
            return;
        };
        let slug = vh_core::ProjectSlug::parse(
            &vh_core::compat::var("CLIPNIC_MEASURE_SLUG")
                .unwrap_or_else(|_| "brainstein-showcase".into()),
        )
        .expect("slug");
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let vault = StudioVault::new(root);
        let bus = Arc::new(StudioEventBus::new());
        let (view, cx_win) =
            cx.add_window_view(|window, cx| StudioApp::new(vault.clone(), bus, window, cx));


        view.update_in(cx_win, |app, _w, _cx| {
            app.open_studio_for_project(&slug, FilmTab::Review);
            let mut full = Vec::new();
            let mut latency = Vec::new();
            let mut apply = Vec::new();
            let mut on_cpu = Vec::new();
            let mut waiting = Vec::new();
            for _ in 0..RUNS {
                let (c0, w0) = schedstat();
                let start = Instant::now();
                app.refresh_from_ledger();
                let dispatch = start.elapsed();
                let (c1, w1) = schedstat();
                // Only this ignored benchmark waits. The app polls once per tick.
                loop {
                    let (c2, w2) = schedstat();
                    let t = Instant::now();
                    let ready = app.poll_refresh();
                    let elapsed = t.elapsed();
                    if ready {
                        let (c3, w3) = schedstat();
                        on_cpu.push(c1 - c0 + c3 - c2);
                        waiting.push(w1 - w0 + w3 - w2);
                        apply.push(elapsed.as_secs_f64() * 1000.);
                        full.push((dispatch + elapsed).as_secs_f64() * 1000.);
                        latency.push(start.elapsed().as_secs_f64() * 1000.);
                        break;
                    }
                    assert!(start.elapsed().as_secs() < 15, "ledger refresh timed out");
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
            eprintln!(
                "MEASURE result application median {:.2} ms, dispatch to completion including worker median {:.2} ms",
                median(apply), median(latency),
            );
            let mut tl_ms = Vec::new();
            let title = app
                .projects
                .iter()
                .find(|p| p.slug == slug)
                .map_or_else(|| slug.to_string(), |p| p.title.clone());
            for _ in 0..RUNS {
                let t = Instant::now();
                let _ = vh_timeline::TimelineHistory::load_or_init(
                    &vault.project_dir(&slug),
                    &title,
                    &[],
                );
                tl_ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            let mut ledger_ms = Vec::new();
            let mut files_ms = Vec::new();
            let mut bin_ms = Vec::new();
            let mut score_ms = Vec::new();
            for _ in 0..RUNS {
                let t = Instant::now();
                let ledger = vh_ledger::Ledger::open(&vault.ledger_path()).expect("ledger");
                let _ = ledger.list_projects();
                let _ = ledger.list_conversations();
                let _ = ledger.list_scene_cards(&slug);
                let _ = ledger.list_annotations(&slug);
                let _ = ledger.list_artifacts(&slug);
                let _ = ledger.list_approvals(&slug);
                let _ = ledger.list_reviews(&slug);
                let _ = ledger.list_questions(&slug);
                ledger_ms.push(t.elapsed().as_secs_f64() * 1000.0);
                let t = Instant::now();
                let files = vault.scan_project_files(&slug).unwrap_or_default();
                files_ms.push(t.elapsed().as_secs_f64() * 1000.0);
                let t = Instant::now();
                let bin = vault.scan_project_media_bin(&slug).unwrap_or_default();
                bin_ms.push(t.elapsed().as_secs_f64() * 1000.0);
                assert!(files.len() + bin.len() < usize::MAX);
                let t = Instant::now();
                let _ = vh_score::evaluate_project(&vault, &ledger, &slug);
                score_ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            eprintln!(
                "MEASURE refresh_from_ledger median {:.2} ms (min {:.2}, max {:.2}); ledger open+queries {:.2} ms; scan_project_files {:.2} ms ({} entries); scan_project_media_bin {:.2} ms ({} cards); evaluate_project {:.2} ms",
                median(full.clone()),
                full.iter().copied().fold(f64::MAX, f64::min),
                full.iter().copied().fold(0.0, f64::max),
                median(ledger_ms),
                median(files_ms),
                vault.scan_project_files(&slug).map_or(0, |v| v.len()),
                median(bin_ms),
                app.media_bin_assets.len(),
                median(score_ms),
            );
            eprintln!(
                "MEASURE refresh_from_ledger split: TimelineHistory::load_or_init {:.2} ms; on CPU {:.2} ms, waiting for a CPU {:.2} ms (medians); load {}",
                median(tl_ms),
                median(on_cpu),
                median(waiting),
                std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim(),
            );
        });

        // Conversation render cost: the root view re-renders on every 40 ms tick while a run
        // streams, so one full draw of the largest conversation is the per-tick price.
        let conv_id = view.read_with(cx_win, |app, _| {
            app.conversations.iter().map(|c| c.id.clone()).collect::<Vec<_>>()
        });
        let mut best: Option<(vh_core::ConversationId, usize)> = None;
        for cid in conv_id {
            let n = view.update_in(cx_win, |app, _w, cx| {
                app.open_conversation(&cid, cx);
                app.messages.len()
            });
            if best.as_ref().is_none_or(|(_, b)| n > *b) {
                best = Some((cid, n));
            }
        }
        let (cid, n) = best.expect("a conversation");
        view.update_in(cx_win, |app, _w, cx| {
            app.open_conversation(&cid, cx);
            app.active_section = crate::state::NavSection::Conversation;
        });
        for (label, mult) in [("real", 1usize), ("x8", 8usize)] {
            view.update_in(cx_win, |app, _w, _cx| {
                let base: Vec<_> = app
                    .messages
                    .iter()
                    .filter(|m| !m.id.as_str().contains("-dup"))
                    .cloned()
                    .collect();
                let mut all = base.clone();
                for k in 1..mult {
                    for m in &base {
                        let mut d = m.clone();
                        d.id = vh_core::MessageId::parse(&format!("{}-dup{k}", m.id.as_str()))
                            .expect("id");
                        all.push(d);
                    }
                }
                app.messages = all;
            });
            let count = view.read_with(cx_win, |app, _| app.messages.len());
            // Warm up keyed text state, then time steady-state redraws.
            for _ in 0..3 {
                cx_win.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
            let mut draws = Vec::new();
            for _ in 0..RUNS {
                let t = Instant::now();
                cx_win.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
                draws.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            eprintln!(
                "MEASURE conversation draw ({label}, {count} messages, largest real conv has {n}): median {:.2} ms, max {:.2} ms",
                median(draws.clone()),
                draws.iter().copied().fold(0.0, f64::max),
            );
        }
    }

    /// Renders the three places (and Final check, Inspect) to PNG through GPUI's headless
    /// renderer, light and dark. Run with
    /// `CLIPNIC_RENDER_DIR=<dir> cargo test -p vh-app render_places_to_png -- --ignored`.
    #[test]
    #[ignore = "writes PNG renders into CLIPNIC_RENDER_DIR"]
    #[allow(clippy::too_many_lines)]
    fn render_places_to_png() {
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, HeadlessAppContext};
        use std::time::{Duration, Instant};
        let Ok(dir) = vh_core::compat::var("CLIPNIC_RENDER_DIR") else {
            eprintln!("CLIPNIC_RENDER_DIR not set; skipping");
            return;
        };
        let dir = PathBuf::from(dir);
        // CLIPNIC_RENDER_VAULT: a COPY of a vault with a real cut (never the live vault), opened on
        // CLIPNIC_RENDER_SLUG. Without it a small scratch vault is seeded.
        let real_vault = vh_core::compat::var_os("CLIPNIC_RENDER_VAULT").map(PathBuf::from);
        let vault_dir = real_vault.clone().unwrap_or_else(|| dir.join("vault"));
        if real_vault.is_none() {
            let _ = std::fs::remove_dir_all(&vault_dir);
            std::fs::create_dir_all(&vault_dir).expect("vault dir");
        }

        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(crate::assets::AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let vault = StudioVault::new(vault_dir);
        let bus = Arc::new(StudioEventBus::new());
        let v = vault.clone();
        let (handle, view) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    gpui_kit::WindowOptions {
                        window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                            origin: gpui_kit::Point::default(),
                            size: if vh_core::compat::var_os("CLIPNIC_RENDER_SMALL").is_some() {
                                gpui_kit::size(gpui_kit::px(1000.), gpui_kit::px(700.))
                            } else if vh_core::compat::var_os("CLIPNIC_RENDER_NARROW").is_some() {
                                gpui_kit::size(gpui_kit::px(1280.0), gpui_kit::px(800.0))
                            } else {
                                gpui_kit::size(gpui_kit::px(1600.0), gpui_kit::px(1000.0))
                            },
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| cx.new(|cx| StudioApp::new(v, bus, window, cx)),
                )
            })
            .expect("headless window");

        let _owner = if let Some(_root) = real_vault {
            let slug = vh_core::ProjectSlug::parse(
                &vh_core::compat::var("CLIPNIC_RENDER_SLUG")
                    .unwrap_or_else(|_| "showcase-v4".into()),
            )
            .expect("slug");
            cx.update(|cx| {
                view.update(cx, |app, _cx| app.open_studio_for_project(&slug, FilmTab::Review));
            });
            // Let posters, thumbnails, the stage frame and the production file arrive.
            let warmup = vh_core::compat::var("CLIPNIC_RENDER_WARMUP_SECS")
                .ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(60).min(60);
            let deadline = Instant::now() + Duration::from_secs(warmup);
            while Instant::now() < deadline {
                cx.update_window(handle, |_, window, cx| {
                    view.update(cx, |app, cx| {
                        crate::views::status_bar::poll(app, cx);
                        app.tick_background()
                    });
                    window.refresh();
                    window.render_frame(cx);
                })
                .expect("frame");
                for section in [NavSection::Projects, NavSection::Studio] {
                    cx.update(|cx| view.update(cx, |app, _| app.active_section = section));
                    cx.update_window(handle, |_, window, cx| {
                        window.refresh();
                        window.render_frame(cx);
                    })
                    .expect("frame");
                }
                // Run the posters and other GPUI tasks the frames queued.
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(200));
            }
            None
        } else {
            Some(seed_render_vault(&mut cx, &view, &vault))
        };
        let saved_run = cx.update(|cx| view.read(cx).production_view.clone());
        let saved_checks = cx.update(|cx| view.read(cx).check_verdicts.clone());
        let saved_history = cx.update(|cx| view.read(cx).timeline_history.clone());
        let export_ui = vh_core::compat::var_os("CLIPNIC_RENDER_EXPORT_UI").is_some();
        let mut shoot = |name: &str, dark: bool, setup: &dyn Fn(&mut StudioApp)| {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                apply_studio_theme(dark, Some(window), cx);
                view.update(cx, |app, _| {
                    app.is_dark = dark;
                    app.status_notice = None;
                    setup(app);
                });
                window.refresh();
                window.render_frame(cx);
                window.refresh();
                window.render_frame(cx);
            })
            .expect("frame");
            if export_ui && !name.starts_with("export-") && !name.starts_with("transcript-") {
                return;
            }
            if name == "7-clip" {
                cx.run_until_parked();
                cx.update_window(handle, |_, window, cx| {
                    window.refresh();
                    window.render_frame(cx);
                })
                .expect("clip poster frame");
            }
            let img = cx.capture_screenshot(handle).expect("screenshot");
            let path = dir.join(format!(
                "{name}-{}.png",
                if dark { "dark" } else { "light" }
            ));
            let (width, height) = if vh_core::compat::var_os("CLIPNIC_RENDER_SMALL").is_some() {
                (1000, 700)
            } else if vh_core::compat::var_os("CLIPNIC_RENDER_NARROW").is_some() {
                (1280, 800)
            } else {
                (1600, 1000)
            };
            image::imageops::thumbnail(&img, width, height)
                .save(&path)
                .expect("save png");
            eprintln!("RENDER {}", path.display());
        };
        if std::env::var_os("NOTICE_CAPTURE").is_some() {
            shoot("notice", true, &|app| {
                app.active_section = NavSection::Studio;
                app.film_tab = FilmTab::Review;
                app.inspector_open = true;
                app.inspector_tab = crate::state::InspectorTab::Chat;
                app.show_notice("Agent updated Rooftop rain short");
            });
            return;
        }
        for dark in [true, false] {
            shoot("1-projects", dark, &|app| {
                app.production_view.clone_from(&saved_run);
                app.production_strip_fold = None;
                app.selected_timeline_clip_id = None;
                app.check_verdicts.clone_from(&saved_checks);
                app.final_check_open = false;
                app.active_section = NavSection::Projects;
            });
            shoot("2-studio-direct", dark, &|app| {
                app.active_section = NavSection::Studio;
                app.film_tab = FilmTab::Review;
                app.inspector_open = true;
                app.inspector_tab = crate::state::InspectorTab::Chat;
            });
            if export_ui || vh_core::compat::var_os("CLIPNIC_RENDER_FIXES").is_some() {
                use crate::views::timeline_view::update_ui_state;
                shoot("9-recording", dark, &|app| {
                    let slug = app.selected_slug.clone().expect("project");
                    app.production_view = None;
                    if let Some(file) = vh_core::compat::var_os("CLIPNIC_RENDER_STILL") {
                        app.frame_image = crate::jobs::decode_png_to_render_image(
                            &std::fs::read(file).expect("still"),
                        );
                    }
                    app.recording_offers
                        .insert(slug, "inputs/test-recording.mp4".into());
                    app.status_notice = Some("Opened a very long video title ".repeat(6));
                });
                shoot("10-missing", dark, &|app| {
                    app.recording_offers.clear();
                    let tl = &mut app.timeline_history.current.timeline;
                    *tl = vh_timeline::ProjectTimeline::default();
                    tl.video_clips = vec![vh_timeline::VideoTrackClip::new(
                        "inputs/deleted-camera-roll.mp4".into(),
                        "Recording".into(),
                        4000,
                    )];
                    app.missing_media
                        .insert(tl.video_clips[0].asset_path.clone());
                    app.playhead_ms = 0;
                    app.duration_ms = 4000;
                });
                shoot("11-words", dark, &|app| {
                    app.missing_media.clear();
                    let tl = &mut app.timeline_history.current.timeline;
                    tl.video_clips[0].asset_path = "inputs/recording.mp4".into();
                    *tl = tl
                        .plan_source_cuts(
                            &tl.video_clips[0].asset_path,
                            &[(1500, 2500)],
                            &vh_timeline::SourceCutOptions::default(),
                        )
                        .expect("cut")
                        .0;
                    app.duration_ms = tl.total_duration_ms();
                    app.transcript_words = [
                        ("Hello", 0.2),
                        ("world", 0.8),
                        ("removed", 1.8),
                        ("again", 2.6),
                    ]
                    .into_iter()
                    .map(|(word, start_sec)| vh_transcript::WordStamp {
                        word: word.into(),
                        start_sec,
                        end_sec: start_sec + 0.25,
                        flagged_mishear: None,
                        confidence: None,
                    })
                    .collect();
                    app.playhead_ms = (app.edited_words().last().expect("again").start_sec * 1000.)
                        .round() as u64;
                    update_ui_state(|ui| {
                        ui.transcript_panel = true;
                        ui.transcript_expanded = true;
                    });
                });
                if export_ui {
                    shoot("transcript-empty", dark, &|app| {
                        app.transcript_words.clear();
                        app.transcript_source = None;
                        update_ui_state(|ui| ui.transcript_selection = None);
                    });
                    shoot("transcript-words", dark, &|app| {
                        app.transcript_words = "Welcome to the studio. Today we will turn a recording into a short video."
                            .split_whitespace()
                            .enumerate()
                            .map(|(i, word)| {
                                let start_sec = i as f64 * 0.2 + if i >= 7 { 1.1 } else { 0. };
                                vh_transcript::WordStamp {
                                    word: word.into(),
                                    start_sec,
                                    end_sec: start_sec + 0.18,
                                    flagged_mishear: None,
                                    confidence: None,
                                }
                            })
                            .collect();
                        app.playhead_ms = 600;
                    });
                    shoot("transcript-selected", dark, &|_| {
                        update_ui_state(|ui| ui.transcript_selection = Some((3, 600)));
                    });
                    shoot("export-ready", dark, &|app| {
                        update_ui_state(|ui| ui.transcript_panel = false);
                        app.open_export_modal();
                    });
                    shoot("export-more", dark, &|app| app.export_more = true);
                    shoot("export-progress", dark, &|app| {
                        app.export_owner.clone_from(&app.selected_slug);
                        app.export_in_progress = true;
                        app.export_progress = 0.46;
                    });
                    shoot("export-finished", dark, &|app| {
                        app.export_in_progress = false;
                        app.export_owner = None;
                        app.export_result = true;
                        app.last_exports.insert(
                            app.selected_slug.clone().expect("project"),
                            "deliverables/Brainstein Showcase.mp4".into(),
                        );
                    });
                    shoot("reset", dark, &|app| {
                        app.export_modal_open = false;
                        app.last_exports.clear();
                        app.timeline_history.clone_from(&saved_history);
                    });
                    continue;
                }
                shoot("12-export", dark, &|app| {
                    app.export_result = true;
                    update_ui_state(|ui| ui.transcript_panel = false);
                    let slug = app.selected_slug.clone().expect("project");
                    app.last_exports
                        .insert(slug, "deliverables/export-demo.mp4".into());
                    app.export_modal_open = true;
                });
                shoot("13-region", dark, &|app| {
                    app.export_modal_open = false;
                    app.overlays = vec![crate::state::DrawnOverlay {
                        tool: crate::state::DrawTool::Rect,
                        frame_ms: app.playhead_ms,
                        start_x: 0.2,
                        start_y: 0.25,
                        end_x: 0.65,
                        end_y: 0.7,
                        color: 0xe0_a458,
                    }];
                });
                shoot("14-reset", dark, &|app| {
                    app.overlays.clear();
                    app.transcript_words.clear();
                    app.timeline_history = saved_history.clone();
                    app.duration_ms = app.timeline_history.current.timeline.total_duration_ms();
                    app.playhead_ms = 0;
                });
                continue;
            }
            shoot("3-settings", dark, &|app| {
                app.active_section = NavSection::Settings;
            });
            shoot("4-studio-inspect", dark, &|app| {
                app.active_section = NavSection::Studio;
                app.inspector_tab = crate::state::InspectorTab::Director;
            });
            shoot("7-clip", dark, &|app| {
                app.selected_timeline_clip_id = app.timeline_history.current.timeline.video_clips
                    .first().map(|clip| clip.clip_id.clone());
                app.inspector_tab = crate::state::InspectorTab::Clip;
            });
            shoot("5-final-check", dark, &|app| {
                app.inspector_tab = crate::state::InspectorTab::Chat;
                app.final_check_open = true;
            });
            shoot("6-findings", dark, &|app| {
                app.production_view = None;
                if let Some(slug) = app.selected_slug.clone() {
                    app.check_verdicts.insert(
                        slug,
                        crate::final_check::CheckVerdict {
                            outcome: crate::final_check::CheckOutcome::Revise,
                            summary: String::new(),
                            fixes: vec![
                                (
                                    "shot-01".into(),
                                    "Move the closing title up so it stays visible.".into(),
                                ),
                                (
                                    "shot-02".into(),
                                    "Lower the music so the voice is easier to hear.".into(),
                                ),
                            ],
                        },
                    );
                }
            });
            shoot("8-making", dark, &|app| {
                app.check_verdicts.clone_from(&saved_checks);
                app.final_check_open = false;
                app.selected_timeline_clip_id = None;
                app.production_strip_fold = Some(true);
                if let Some(slug) = app.selected_slug.clone() {
                    app.production_view = Some((slug.clone(), sample_production(&slug, 0, None)));
                }
            });
        }
    }

    fn sample_production(
        slug: &vh_core::ProjectSlug,
        pid: u32,
        ticks: Option<u64>,
    ) -> vh_produce::Production {
        let mut units = Vec::new();
        for (id, state, step) in [
            ("shot-01", vh_produce::UnitState::Ok, "checked the clip"),
            ("shot-02", vh_produce::UnitState::Running, "rendering frames"),
            ("shot-03", vh_produce::UnitState::Failed, "the clip is 2 s too short"),
            ("shot-04", vh_produce::UnitState::Queued, ""),
        ] {
            let mut u = vh_produce::UnitStatus::new(id, vh_produce::UnitKind::Shot);
            u.state = state;
            u.elapsed_ms = 74_000;
            u.last_step = (!step.is_empty()).then(|| step.to_owned());
            units.push(u);
        }
        let mut sound =
            vh_produce::UnitStatus::new(vh_produce::SOUND_UNIT_ID, vh_produce::UnitKind::Sound);
        sound.state = vh_produce::UnitState::Checking;
        sound.last_step = Some("measuring loudness".to_owned());
        units.push(sound);
        vh_produce::Production {
            schema_version: 1,
            production_id: "render".to_owned(),
            slug: slug.as_str().to_owned(),
            state: vh_produce::ProductionState::Producing,
            pid,
            pid_start_ticks: ticks,
            started_at: String::new(),
            finished_at: None,
            elapsed_ms: 312_000,
            engine: "agy".to_owned(),
            model: None,
            jobs: 4,
            round: 1,
            output: None,
            output_sha256: None,
            verdict: None,
            check_summary: None,
            anti_slideshow: None,
            error: None,
            notes: Vec::new(),
            phases: Vec::new(),
            units,
        }
    }

    /// Seeds the scratch render vault: three videos, one with a chat, a production in progress
    /// and a checker verdict.
    fn seed_render_vault(
        cx: &mut gpui_kit::HeadlessAppContext,
        view: &gpui_kit::Entity<StudioApp>,
        vault: &StudioVault,
    ) -> crate::production::TestOwner {
        use std::time::{Duration, Instant};
        let slug = cx.update(|cx| {
            view.update(cx, |app, _cx| {
                app.create_project_titled("Rooftop rain short");
                app.create_project_titled("Product tour: export screen");
                let (slug, _) = app
                    .seed_idea_project_for_render(
                        "A 45 second launch film for the new export screen: calm, bright, three shots and a voice over.",
                    )
                    .expect("seed");
                slug
            })
        });
        let pdir = vault.project_dir(&slug);
        std::fs::create_dir_all(pdir.join("work")).expect("work");
        // A real owner, so the production reads as running in the pictures.
        let owner = crate::production::TestOwner::hold(&pdir);
        let production = sample_production(&slug, owner.pid, owner.start_ticks);
        std::fs::write(
            pdir.join(vh_produce::PRODUCTION_REL),
            serde_json::to_vec(&production).expect("json"),
        )
        .expect("production");
        std::fs::write(
            pdir.join("work/check.json"),
            r#"{"verdict":"revise","summary":"Shot 3 ends before the line does.","shots":[{"shot_id":"shot-03","fix":"Hold the last frame 2 s longer"}]}"#,
        )
        .expect("check");

        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let ready = cx.update(|cx| {
                view.update(cx, |app, _cx| {
                    app.tick_background();
                    app.production_view.is_some()
                        && app.selected_slug.as_ref().is_some_and(|s| app.check_verdicts.contains_key(s))
                })
            });
            if ready {
                break;
            }
            if Instant::now() > deadline {
                eprintln!("render: background data not ready, rendering anyway");
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        owner
    }

    fn copy_dir_recursive_clean(src: &std::path::Path, dst: &std::path::Path) {
        let Ok(entries) = std::fs::read_dir(src) else {
            return;
        };
        std::fs::create_dir_all(dst).expect("mkdir dst");
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let from = entry.path();
            let to = dst.join(entry.file_name());
            if ft.is_dir() {
                copy_dir_recursive_clean(&from, &to);
            } else if ft.is_file() {
                let _ = std::fs::copy(&from, &to);
            }
        }
    }

    /// Renders clean v2 README screenshots and tour keyframes into `CLIPNIC_V2_DIR`
    /// (and optionally `CLIPNIC_V2_TOUR_DIR`) using a fresh scratch vault copied from
    /// the bundled `studio-vault` templates, skills, workflows, and AI team.
    #[test]
    #[ignore = "writes clean v2 README visuals into CLIPNIC_V2_DIR"]
    #[allow(clippy::too_many_lines)]
    fn render_v2_visuals() {
        use crate::views::timeline_view::update_ui_state;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, HeadlessAppContext};
        use std::time::{Duration, Instant};
        use vh_core::{
            AgentId, EngineKind, ExecutionMode, MessageRole, ReasoningEffort, StudioArtifactCard,
            StudioArtifactKind, ToolStepRecord,
        };
        use vh_ledger::{Ledger, MessageStatus, NewConversationParams, NewMessageParams};

        let Ok(out_dir) = vh_core::compat::var("CLIPNIC_V2_DIR") else {
            eprintln!("CLIPNIC_V2_DIR not set; skipping");
            return;
        };
        let out_dir = PathBuf::from(out_dir);
        std::fs::create_dir_all(&out_dir).expect("create CLIPNIC_V2_DIR");
        // Rebuild only the two composite assets from existing screenshots.
        if std::env::var_os("CLIPNIC_V2_PREVIEW_ONLY").is_some() {
            crate::social_preview::render(&out_dir);
            return;
        }

        let tour_dir = vh_core::compat::var_os("CLIPNIC_V2_TOUR_DIR").map(PathBuf::from);
        if let Some(ref td) = tour_dir {
            std::fs::create_dir_all(td).expect("create CLIPNIC_V2_TOUR_DIR");
        }

        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("repo root")
            .to_path_buf();
        let demo_clip = vh_core::compat::var_os("CLIPNIC_V2_DEMO_CLIP").map_or_else(
            || repo_root.join("target/tmp/v2-demo-media/product-demo.mp4"),
            PathBuf::from,
        );
        let demo_media_dir = demo_clip
            .parent()
            .expect("demo clip parent")
            .to_path_buf();
        assert!(
            demo_clip.is_file(),
            "demo clip missing at {}",
            demo_clip.display()
        );

        let vault_dir = repo_root.join("target/tmp/v2-render-vault");
        let _ = std::fs::remove_dir_all(&vault_dir);
        std::fs::create_dir_all(&vault_dir).expect("vault dir");
        let bundled = repo_root.join("studio-vault");
        for sub in [
            "AI Team",
            "Skills",
            "Workflows",
            "Templates",
            "wiki",
            "Design Craft",
            "Stations",
            "Audio Library",
        ] {
            let src = bundled.join(sub);
            if src.is_dir() {
                copy_dir_recursive_clean(&src, &vault_dir.join(sub));
            }
        }
        std::fs::create_dir_all(vault_dir.join("Projects/Active")).expect("projects dir");

        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(crate::assets::AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });

        let vault = StudioVault::new(vault_dir);
        let bus = Arc::new(StudioEventBus::new());
        let v = vault.clone();
        let (handle, view) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    gpui_kit::WindowOptions {
                        window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                            origin: gpui_kit::Point::default(),
                            size: gpui_kit::size(gpui_kit::px(1600.0), gpui_kit::px(1000.0)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| cx.new(|cx| StudioApp::new(v, bus, window, cx)),
                )
            })
            .expect("headless window");

        // Seed 3 clean, neutral projects (oldest first so Product demo is at the top).
        let (onboarding_slug, release_slug, demo_slug) = cx.update(|cx| {
            view.update(cx, |app, _cx| {
                app.is_dark = true;
                app.reduce_motion = true;
                let s1 = app.create_project_titled("Quick start").expect("quick start");
                let s2 = app.create_project_titled("Release notes").expect("release");
                let s3 = app.create_project_titled("Product demo").expect("demo");
                (s1, s2, s3)
            })
        });

        // Copy clean generated posters into thumbnails/art/ for sidebar & Final Check thumbnails.
        for (slug, poster_name) in [
            (&onboarding_slug, "poster-onboarding.png"),
            (&release_slug, "poster-release.png"),
            (&demo_slug, "scene1.png"),
        ] {
            let src = demo_media_dir.join(poster_name);
            if src.is_file() {
                let thumb_dir = vault.project_dir(slug).join("thumbnails/art");
                std::fs::create_dir_all(&thumb_dir).expect("thumb dir");
                let _ = std::fs::copy(&src, thumb_dir.join("poster.png"));
            }
        }

        // Put the neutral 24s demo clip into Product launch demo's inputs/ and timeline.
        let demo_proj_dir = vault.project_dir(&demo_slug);
        let inputs_dir = demo_proj_dir.join("inputs");
        std::fs::create_dir_all(&inputs_dir).expect("inputs dir");
        std::fs::copy(&demo_clip, inputs_dir.join("product-demo.mp4")).expect("copy demo mp4");

        let demo_timeline = vh_timeline::ProjectTimeline {
            video_clips: vec![vh_timeline::VideoTrackClip::new(
                PathBuf::from("inputs/product-demo.mp4"),
                "Product demo".to_owned(),
                24_000,
            )],
            captions: vec![
                vh_timeline::CaptionClip {
                    cue_id: "cap-01".to_owned(),
                    start_ms: 400,
                    end_ms: 7_200,
                    text: "Describe the video you want and the AI team plans each shot.".to_owned(),
                },
                vh_timeline::CaptionClip {
                    cue_id: "cap-02".to_owned(),
                    start_ms: 7_800,
                    end_ms: 15_400,
                    text: "Trim long pauses by clicking words right in the transcript.".to_owned(),
                },
                vh_timeline::CaptionClip {
                    cue_id: "cap-03".to_owned(),
                    start_ms: 16_000,
                    end_ms: 23_400,
                    text: "Run Final Check, then export a 1080p master at -14 LUFS.".to_owned(),
                },
            ],
            ..Default::default()
        };

        let demo_words: Vec<vh_transcript::WordStamp> = {
            let segs: &[(&str, f64, f64)] = &[
                (
                    "Welcome to the product demo. Describe the video you want and the AI team plans each shot.",
                    0.4,
                    6.4,
                ),
                (
                    "Review the cut on the timeline, trim long pauses by clicking the transcript, and keep your voice clear.",
                    8.0,
                    7.0,
                ),
                (
                    "Run final check for visual polish, then export a crisp 1080p master with balanced loudness and captions.",
                    16.0,
                    7.2,
                ),
            ];
            let mut out = Vec::new();
            for &(text, start, dur) in segs {
                let words: Vec<&str> = text.split_whitespace().collect();
                let step = dur / (words.len().max(1) as f64);
                for (i, word) in words.into_iter().enumerate() {
                    let s = start + (i as f64) * step;
                    out.push(vh_transcript::WordStamp {
                        word: word.to_owned(),
                        start_sec: s,
                        end_sec: s + (step * 0.85),
                        flagged_mishear: None,
                        confidence: Some(0.98),
                    });
                }
            }
            out
        };

        // Open Product demo in Studio, flush timeline to disk, and re-select so FFmpeg
        // spawns both filmstrip thumbnail extraction and audio waveform extraction.
        cx.update(|cx| {
            view.update(cx, |app, _cx| {
                app.open_studio_for_project(&demo_slug, FilmTab::Review);
                app.timeline_history.current.timeline = demo_timeline.clone();
                app.duration_ms = 24_000;
                app.save_timeline(&demo_slug);
                app.flush_timeline_saves();
                app.selected_slug = None;
                app.select_project(&demo_slug);
                app.active_section = NavSection::Studio;
                app.film_tab = FilmTab::Review;
                app.seek_to(10_200);
                app.transcript_words = demo_words.clone();
            });
        });

        // Warm up: let FFmpeg extract filmstrip, waveform, frame image, and sidebar posters.
        let warmup_deadline = Instant::now() + Duration::from_secs(45);
        loop {
            cx.update_window(handle, |_, window, cx| {
                view.update(cx, |app, cx| {
                    crate::views::status_bar::poll(app, cx);
                    app.tick_background();
                });
                window.refresh();
                window.render_frame(cx);
            })
            .expect("warmup frame");
            cx.run_until_parked();
            let ready = cx.update(|cx| {
                let app = view.read(cx);
                let has_strip = !app.clip_filmstrips.is_empty();
                let has_wave = app.waveform_peaks.iter().any(|&v| v > 0.02);
                let has_frame = app.frame_image.is_some();
                has_strip && has_wave && has_frame
            });
            if ready || Instant::now() > warmup_deadline {
                eprintln!(
                    "v2-visuals warmup done: strip={} wave={} frame={}",
                    cx.update(|cx| !view.read(cx).clip_filmstrips.is_empty()),
                    cx.update(|cx| view.read(cx).waveform_peaks.len()),
                    cx.update(|cx| view.read(cx).frame_image.is_some()),
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(120));
        }

        // Also render Projects once so sidebar posters finish async decoding.
        cx.update(|cx| {
            view.update(cx, |app, _| app.active_section = NavSection::Projects);
        });
        for _ in 0..8 {
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.render_frame(cx);
            })
            .expect("poster warmup");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(80));
        }

        // Seed a realistic multi-agent conversation in the ledger for Product launch demo.
        let (conv_id, msg_nova_id, msg_vega_id, msg_echo_id) = {
            let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
            let conv = ledger
                .create_conversation(NewConversationParams {
                    title: "Product demo".to_owned(),
                    project_slug: Some(demo_slug.clone()),
                    lead_agent_id: AgentId::new("secretary"),
                    participants: vec![
                        AgentId::new("secretary"),
                        AgentId::new("motion"),
                        AgentId::new("story-editor"),
                        AgentId::new("audio"),
                        AgentId::new("lens"),
                    ],
                    engine: EngineKind::Agy,
                    model: Some("gemini-3.1-pro".to_owned()),
                    reasoning_effort: ReasoningEffort::High,
                    execution_mode: ExecutionMode::Auto,
                    parent_conversation_id: None,
                })
                .expect("conv");

            let _user_msg = ledger
                .append_message(NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::User,
                    agent_id: None,
                    body: "Make a 60 second product demo from my screen recording. Cut the pauses, add clean captions, and master the audio to -14 LUFS.".to_owned(),
                    thinking: Vec::new(),
                    tool_steps: Vec::new(),
                    changed_files: Vec::new(),
                    artifact_cards: Vec::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    duration_ms: 0,
                    session_id: None,
                    status: MessageStatus::Completed,
                    attachments: Vec::new(),
                })
                .expect("user msg");

            let nova_msg = ledger
                .append_message(NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::Assistant,
                    agent_id: Some(AgentId::new("secretary")),
                    body: "Here is the production plan for **Product demo** (1920x1080, 30 fps, 24.0s):\n\n| Shot | Window | Owner | Focus |\n|---|---|---|---|\n| Shot 01 | 0:00 - 0:08 | Dash (Motion) | Opening title card and timeline overview |\n| Shot 02 | 0:08 - 0:16 | Vega (Story Editor) | Trim pauses and tighten transcript pacing |\n| Shot 03 | 0:16 - 0:24 | Echo (Audio) | -14.0 LUFS master and synced captions |\n\nHanding off to **Vega**, **Echo**, and **Lens**.".to_owned(),
                    thinking: Vec::new(),
                    tool_steps: vec![
                        ToolStepRecord {
                            name: "studio_media_tool".to_owned(),
                            summary: "Probed screen recording (1080p, 30 fps, stereo 48 kHz)".to_owned(),
                            ok: true,
                            duration_ms: Some(140),
                        },
                        ToolStepRecord {
                            name: "studio_timeline".to_owned(),
                            summary: "Loaded V1 clip and initialized 3 chapter markers".to_owned(),
                            ok: true,
                            duration_ms: Some(85),
                        },
                        ToolStepRecord {
                            name: "studio_route_capability".to_owned(),
                            summary: "Assigned Vega (story-editor), Echo (audio), and Lens (visual QA)".to_owned(),
                            ok: true,
                            duration_ms: Some(60),
                        },
                    ],
                    changed_files: vec!["work/timeline.json".to_owned(), "work/plan.md".to_owned()],
                    artifact_cards: vec![StudioArtifactCard {
                        id: "art-plan-01".to_owned(),
                        kind: StudioArtifactKind::Plan,
                        title: "Shot Plan v1".to_owned(),
                        subtitle: "3 chapters · 1080p 30 fps · Vega + Echo + Lens".to_owned(),
                        project_slug: Some(demo_slug.clone()),
                        artifact_sha256: None,
                        preview_path: None,
                        score_summary: None,
                        approval_id: None,
                    }],
                    input_tokens: 1_840,
                    output_tokens: 420,
                    duration_ms: 2_600,
                    session_id: None,
                    status: MessageStatus::Completed,
                    attachments: Vec::new(),
                })
                .expect("nova msg");

            let vega_msg = ledger
                .append_message(NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::Assistant,
                    agent_id: Some(AgentId::new("story-editor")),
                    body: "Rough cut ready on the timeline. Kept natural breath padding (35 ms lead, 50 ms tail) around every edit seam and aligned chapter beats to the narration.".to_owned(),
                    thinking: Vec::new(),
                    tool_steps: vec![
                        ToolStepRecord {
                            name: "studio_timeline".to_owned(),
                            summary: "Tightened 2 pauses (1.2s and 1.0s) with non-destructive cuts".to_owned(),
                            ok: true,
                            duration_ms: Some(310),
                        },
                    ],
                    changed_files: vec!["work/timeline.json".to_owned()],
                    artifact_cards: vec![StudioArtifactCard {
                        id: "art-cut-01".to_owned(),
                        kind: StudioArtifactKind::RenderedClip,
                        title: "Rough Cut Preview".to_owned(),
                        subtitle: "V1 + A1 synced · non-destructive transcript edits".to_owned(),
                        project_slug: Some(demo_slug.clone()),
                        artifact_sha256: None,
                        preview_path: None,
                        score_summary: None,
                        approval_id: None,
                    }],
                    input_tokens: 1_120,
                    output_tokens: 210,
                    duration_ms: 1_900,
                    session_id: None,
                    status: MessageStatus::Completed,
                    attachments: Vec::new(),
                })
                .expect("vega msg");

            let echo_msg = ledger
                .append_message(NewMessageParams {
                    conversation_id: conv.id.clone(),
                    role: MessageRole::Assistant,
                    agent_id: Some(AgentId::new("audio")),
                    body: "Audio mastered to **-14.0 LUFS** (true peak -1.5 dBTP) and synced 3 caption cues on track `T1`. Ready for **Final Check** and 1080p export.".to_owned(),
                    thinking: Vec::new(),
                    tool_steps: vec![
                        ToolStepRecord {
                            name: "studio_media_tool".to_owned(),
                            summary: "Measured loudness: -14.0 LUFS integrated, -1.5 dBTP".to_owned(),
                            ok: true,
                            duration_ms: Some(490),
                        },
                        ToolStepRecord {
                            name: "studio_timeline".to_owned(),
                            summary: "Added 3 timed caption cues to track T1".to_owned(),
                            ok: true,
                            duration_ms: Some(95),
                        },
                    ],
                    changed_files: vec!["work/timeline.json".to_owned()],
                    artifact_cards: Vec::new(),
                    input_tokens: 940,
                    output_tokens: 180,
                    duration_ms: 1_500,
                    session_id: None,
                    status: MessageStatus::Completed,
                    attachments: Vec::new(),
                })
                .expect("echo msg");

            (conv.id, nova_msg.id, vega_msg.id, echo_msg.id)
        };

        cx.update(|cx| {
            view.update(cx, |app, cx| {
                app.refresh_from_ledger();
                app.open_conversation(&conv_id, cx);
            });
        });
        let ledger_deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < ledger_deadline {
            cx.update_window(handle, |_, window, cx| {
                view.update(cx, |app, _| app.tick_background());
                window.refresh();
                window.render_frame(cx);
            })
            .expect("ledger warmup");
            cx.run_until_parked();
            let loaded = cx.update(|cx| {
                let app = view.read(cx);
                app.conversations.iter().any(|c| c.id == conv_id) && !app.messages.is_empty()
            });
            if loaded {
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        assert!(
            cx.update(|cx| !view.read(cx).messages.is_empty()),
            "conversation messages failed to load before capture"
        );

        let capture = |cx: &mut HeadlessAppContext,
                       path: &std::path::Path,
                       width: u32,
                       height: u32,
                       setup: &dyn Fn(
            &mut StudioApp,
            &mut gpui_kit::Window,
            &mut gpui_kit::Context<StudioApp>,
        )| {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                apply_studio_theme(true, Some(window), cx);
                view.update(cx, |app, cx| {
                    app.is_dark = true;
                    app.reduce_motion = true;
                    app.status_notice = None;
                    setup(app, window, cx);
                });
                window.refresh();
                window.render_frame(cx);
                window.refresh();
                window.render_frame(cx);
            })
            .expect("render frame");
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.render_frame(cx);
            })
            .expect("second frame");
            let img = cx.capture_screenshot(handle).expect("screenshot");
            let out_img = if img.width() == width && img.height() == height {
                img
            } else {
                image::imageops::resize(&img, width, height, image::imageops::FilterType::Lanczos3)
            };
            out_img.save(path).expect("save png");
            eprintln!("V2_RENDER {}", path.display());
        };

        let demo_prompt = "Make a 60 second product demo from my screen recording. Cut the pauses, add clean captions, and master the audio to -14 LUFS.";

        // 1. hero.png: + New video agent dashboard with realistic request typed.
        capture(&mut cx, &out_dir.join("hero.png"), 1600, 1000, &|app, window, cx| {
            app.final_check_open = false;
            app.export_modal_open = false;
            app.command_palette_open = false;
            app.close_all_popovers();
            app.active_section = NavSection::NewConversation;
            app.hero_suggestions_open = true;
            app.new_conv_project = Some(demo_slug.clone());
            app.new_conv_agent = AgentId::new("secretary");
            app.new_conv_team = vec![
                AgentId::new("motion"),
                AgentId::new("story-editor"),
                AgentId::new("audio"),
            ];
            app.new_conv_engine = EngineKind::Agy;
            app.new_conv_effort = ReasoningEffort::Medium;
            app.new_conv_mode = ExecutionMode::Auto;
            app.new_conv_input
                .update(cx, |st, cx| st.set_value(demo_prompt.to_owned(), window, cx));
        });

        // 2. agent-conversation.png: AI team collaborating on the request with roles & steps visible.
        capture(
            &mut cx,
            &out_dir.join("agent-conversation.png"),
            1600,
            1000,
            &|app, _window, cx| {
                app.final_check_open = false;
                app.export_modal_open = false;
                app.command_palette_open = false;
                app.split_studio_open = false;
                app.open_conversation(&conv_id, cx);
                app.expanded_steps.clear();
                app.expanded_steps.insert(msg_vega_id.as_str().to_owned());
                app.scroll_active_chat_to_bottom();
            },
        );

        // 3. ai-team.png: 23-specialist AI Team roster with Nova selected.
        // Warm up Brain & Team link graph first.
        cx.update(|cx| {
            view.update(cx, |app, _| {
                app.active_section = NavSection::AiTeam;
                if let Some(idx) = app.ai_roles.iter().position(|r| r.id == "secretary") {
                    app.selected_role_idx = idx;
                }
            });
        });
        for _ in 0..10 {
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.render_frame(cx);
            })
            .expect("ai-team warmup");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(60));
        }
        capture(&mut cx, &out_dir.join("ai-team.png"), 1600, 1000, &|app, _, _| {
            app.active_section = NavSection::AiTeam;
            if let Some(idx) = app.ai_roles.iter().position(|r| r.id == "secretary") {
                app.selected_role_idx = idx;
            }
        });

        // 4. workflows.png: Studio Workflows browser with WF-022 Product Demo selected.
        capture(&mut cx, &out_dir.join("workflows.png"), 1600, 1000, &|app, _, _| {
            app.active_section = NavSection::Workflows;
            if let Some(idx) = app.workflows.iter().position(|w| {
                let id = w.id.to_ascii_lowercase();
                id.contains("wf-022") || id.contains("remotion")
            }) {
                app.selected_workflow_idx = idx;
            }
        });

        // 5. studio.png: Studio with neutral demo clip, filmstrip, waveform, captions, transcript.
        let seek_and_wait = |cx: &mut HeadlessAppContext, target_ms: u64| {
            cx.update(|cx| {
                view.update(cx, |app, _| {
                    app.active_section = NavSection::Studio;
                    app.film_tab = FilmTab::Review;
                    app.final_check_open = false;
                    app.export_modal_open = false;
                    app.frame_image = None;
                    app.seek_to(target_ms);
                });
            });
            let dl = Instant::now() + Duration::from_secs(10);
            while Instant::now() < dl {
                cx.update_window(handle, |_, window, cx| {
                    view.update(cx, |app, _| app.tick_background());
                    window.refresh();
                    window.render_frame(cx);
                })
                .expect("seek frame");
                cx.run_until_parked();
                if cx.update(|cx| view.read(cx).frame_image.is_some()) {
                    std::thread::sleep(Duration::from_millis(120));
                    cx.update_window(handle, |_, window, cx| {
                        view.update(cx, |app, _| app.tick_background());
                        window.refresh();
                        window.render_frame(cx);
                    })
                    .expect("seek settle");
                    break;
                }
                std::thread::sleep(Duration::from_millis(60));
            }
        };

        seek_and_wait(&mut cx, 10_200);
        capture(&mut cx, &out_dir.join("studio.png"), 1600, 1000, &|app, _, _| {
            app.active_section = NavSection::Studio;
            app.film_tab = FilmTab::Review;
            app.final_check_open = false;
            app.export_modal_open = false;
            app.inspector_open = true;
            app.inspector_tab = crate::state::InspectorTab::Chat;
            app.recording_offers.clear();
            app.transcript_words = demo_words.clone();
            update_ui_state(|ui| {
                ui.transcript_panel = true;
                ui.transcript_expanded = true;
                ui.transcript_selection = Some((22, 10_200));
            });
        });

        // 6. final-check.png: Final Check with 2 clean, generic shot findings.
        capture(&mut cx, &out_dir.join("final-check.png"), 1600, 1000, &|app, _, _| {
            update_ui_state(|ui| {
                ui.transcript_panel = false;
                ui.transcript_selection = None;
            });
            app.active_section = NavSection::Studio;
            app.export_modal_open = false;
            app.production_view = None;
            app.final_check_open = true;
            app.check_verdicts.insert(
                demo_slug.clone(),
                crate::final_check::CheckVerdict {
                    outcome: crate::final_check::CheckOutcome::Revise,
                    summary: String::new(),
                    fixes: vec![
                        (
                            "shot-02".to_owned(),
                            "Trim the 1.2s pause before the second chapter card so the narration flows.".to_owned(),
                        ),
                        (
                            "shot-03".to_owned(),
                            "Raise the closing caption 24 px so it stays clear of the progress bar.".to_owned(),
                        ),
                    ],
                },
            );
        });

        // 7. export.png: Export modal over Studio with clean 1080p presets and options visible.
        capture(&mut cx, &out_dir.join("export.png"), 1600, 1000, &|app, _, _| {
            app.check_verdicts.clear();
            app.final_check_open = false;
            app.active_section = NavSection::Studio;
            app.film_tab = FilmTab::Review;
            app.inspector_open = true;
            app.inspector_tab = crate::state::InspectorTab::Chat;
            update_ui_state(|ui| {
                ui.transcript_panel = false;
                ui.transcript_selection = None;
            });
            app.open_export_modal();
            app.export_in_progress = false;
            app.export_result = false;
            app.export_more = false;
        });

        // 8. command-palette.png: Ctrl+K Command Palette over + New video.
        capture(
            &mut cx,
            &out_dir.join("command-palette.png"),
            1600,
            1000,
            &|app, window, cx| {
                app.check_verdicts.clear();
                app.export_modal_open = false;
                app.final_check_open = false;
                app.active_section = NavSection::NewConversation;
                app.hero_suggestions_open = true;
                app.open_search(window, cx);
            },
        );

        // Optional: capture crisp 1200x750 keyframes for tour.mp4 and tour.gif.
        if let Some(ref td) = tour_dir {
            cx.update(|cx| {
                view.update(cx, |app, _| {
                    app.check_verdicts.clear();
                    app.last_exports.clear();
                });
            });
            let tour_prompt = "Make a 60 second product demo from my screen recording. Cut the pauses and add captions.";
            let words: Vec<&str> = tour_prompt.split_whitespace().collect();
            let typing_steps = [0usize, 2, 4, 6, 8, 10, 12, 14, words.len()];
            for (step_idx, &count) in typing_steps.iter().enumerate() {
                let partial = words[..count].join(" ");
                let fname = format!("tour_{step_idx:02}_type.png");
                capture(&mut cx, &td.join(fname), 1200, 750, &|app, window, cx| {
                    app.command_palette_open = false;
                    app.export_modal_open = false;
                    app.final_check_open = false;
                    app.close_all_popovers();
                    app.active_section = NavSection::NewConversation;
                    app.hero_suggestions_open = true;
                    app.new_conv_project = Some(demo_slug.clone());
                    app.new_conv_agent = AgentId::new("secretary");
                    app.new_conv_team = vec![
                        AgentId::new("motion"),
                        AgentId::new("story-editor"),
                        AgentId::new("audio"),
                    ];
                    app.new_conv_input
                        .update(cx, |st, cx| st.set_value(partial.clone(), window, cx));
                });
            }

            // Conversation progression: 1) Nova plan, 2) Vega rough cut, 3) Echo audio + captions.
            let all_msgs = Ledger::open(&vault.ledger_path())
                .expect("ledger")
                .list_messages(&conv_id)
                .expect("messages");
            assert_eq!(all_msgs.len(), 4, "expected 4 seeded messages");
            for (idx, (take_n, expand_id)) in [
                (2usize, Some(msg_nova_id.as_str())),
                (3usize, Some(msg_vega_id.as_str())),
                (4usize, Some(msg_echo_id.as_str())),
            ]
            .into_iter()
            .enumerate()
            {
                let slice: Vec<_> = all_msgs.iter().take(take_n).cloned().collect();
                let fname = format!("tour_1{idx}_conv.png");
                capture(&mut cx, &td.join(fname), 1200, 750, &|app, _, _| {
                    app.active_section = NavSection::Conversation;
                    app.active_conversation_id = Some(conv_id.clone());
                    app.messages = slice.clone();
                    app.expanded_steps.clear();
                    if let Some(id) = expand_id {
                        app.expanded_steps.insert(id.to_owned());
                    }
                    app.scroll_active_chat_to_bottom();
                });
            }

            // Studio progression across all 3 chapters.
            for (idx, (ms, sel_word)) in [
                (3_200u64, Some(4usize)),
                (10_200u64, Some(22usize)),
                (18_400u64, Some(40usize)),
            ]
            .into_iter()
            .enumerate()
            {
                seek_and_wait(&mut cx, ms);
                let fname = format!("tour_2{idx}_studio.png");
                capture(&mut cx, &td.join(fname), 1200, 750, &|app, _, _| {
                    app.active_section = NavSection::Studio;
                    app.film_tab = FilmTab::Review;
                    app.final_check_open = false;
                    app.export_modal_open = false;
                    app.inspector_open = true;
                    app.inspector_tab = crate::state::InspectorTab::Chat;
                    app.recording_offers.clear();
                    app.transcript_words = demo_words.clone();
                    update_ui_state(|ui| {
                        ui.transcript_panel = true;
                        ui.transcript_expanded = true;
                        ui.transcript_selection = sel_word.map(|w| (w, ms));
                    });
                });
            }

            // Final Check.
            capture(
                &mut cx,
                &td.join("tour_30_final_check.png"),
                1200,
                750,
                &|app, _, _| {
                    update_ui_state(|ui| {
                        ui.transcript_panel = false;
                        ui.transcript_selection = None;
                    });
                    app.active_section = NavSection::Studio;
                    app.export_modal_open = false;
                    app.final_check_open = true;
                    app.check_verdicts.insert(
                        demo_slug.clone(),
                        crate::final_check::CheckVerdict {
                            outcome: crate::final_check::CheckOutcome::Revise,
                            summary: String::new(),
                            fixes: vec![
                                (
                                    "shot-02".to_owned(),
                                    "Trim the 1.2s pause before the second chapter card so the narration flows.".to_owned(),
                                ),
                                (
                                    "shot-03".to_owned(),
                                    "Raise the closing caption 24 px so it stays clear of the progress bar.".to_owned(),
                                ),
                            ],
                        },
                    );
                },
            );

            // Export ready -> progress -> done.
            capture(
                &mut cx,
                &td.join("tour_31_export_ready.png"),
                1200,
                750,
                &|app, _, _| {
                    app.final_check_open = false;
                    app.active_section = NavSection::Studio;
                    app.open_export_modal();
                    app.export_in_progress = false;
                    app.export_result = false;
                },
            );
            capture(
                &mut cx,
                &td.join("tour_32_export_progress.png"),
                1200,
                750,
                &|app, _, _| {
                    app.export_owner = Some(demo_slug.clone());
                    app.export_in_progress = true;
                    app.export_progress = 0.56;
                    app.export_result = false;
                },
            );
            capture(
                &mut cx,
                &td.join("tour_33_export_done.png"),
                1200,
                750,
                &|app, _, _| {
                    app.export_in_progress = false;
                    app.export_owner = None;
                    app.export_result = true;
                    app.last_exports.insert(
                        demo_slug.clone(),
                        PathBuf::from("deliverables/product-demo-1080p.mp4"),
                    );
                },
            );
        }
    }
}
