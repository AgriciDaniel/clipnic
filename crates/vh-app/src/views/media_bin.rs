//! Pure-neutral dark graphite Studio Asset Browser (`Studio -> Media` + collapsible `Media Bin Drawer`):
//! - Sticky header with search filter and clean borderless import actions
//! - Left category rail: `Project Media | Videos | Images | Characters | Scenes | Sounds | Stock | Uploads`
//! - 3-column visual thumbnail grid with corner duration/aspect pills and clean uniform metadata
//! - `Sounds`: Earshot procedural SFX browser & synthesizer + local vault SFX, Huashu music, and personal SFX
//!   with instant audition and `+ A2`
//! - `Stock`: Zero-key Open Archives (Wikimedia Commons, Internet Archive, NASA Media) by default
//!   plus optional Pexels footage (`PEXELS_API_KEY`, attribution preserved).

use crate::assets::icon_svg;
use crate::state::StudioApp;
use crate::theme::{MONO_FONT, Palette};
use crate::views::primitives::{
    borderless_pill, borderless_trigger, card_surface, normalize_us_english, primary_button,
    quiet_dot_badge, quiet_meta_chip, scrollable_pane, subtle_button,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use vh_core::AgentId;
use vh_vault::{SoundLibraryItem, scan_huashu_motion_music_tracks};

const MEDIA_CATEGORIES: [&str; 8] = [
    "Project Media",
    "Videos",
    "Images",
    "Characters",
    "Scenes",
    "Sounds",
    "Stock",
    "Uploads",
];

const SOUND_GROUPS: [&str; 9] = [
    "All", "Camera", "Impact", "Motion", "Story", "Tech", "UI", "Music", "Personal",
];

#[derive(Debug, Clone, Copy)]
struct EarshotPresetGroup {
    id: &'static str,
    label: &'static str,
    prompts: [&'static str; 3],
}

const EARSHOT_PRESETS: [EarshotPresetGroup; 6] = [
    EarshotPresetGroup {
        id: "ui-click",
        label: "UI Click",
        prompts: [
            "crisp tactile mechanical switch click",
            "soft glass button tap with subtle damped tail",
            "minimal neutral toggle snap",
        ],
    },
    EarshotPresetGroup {
        id: "whoosh",
        label: "Whoosh",
        prompts: [
            "clean cinematic air sweep transition whoosh",
            "fast subtle UI drawer slide whoosh",
            "deep low-end pass-by swoosh for scene cut",
        ],
    },
    EarshotPresetGroup {
        id: "riser",
        label: "Riser",
        prompts: [
            "controlled two second tension riser into reveal",
            "subtle shimmer swell building into title card",
            "clean analog synth pitch rise before cut",
        ],
    },
    EarshotPresetGroup {
        id: "impact",
        label: "Impact",
        prompts: [
            "tight sub-bass thud for metric reveal",
            "crisp percussive chapter slam with short decay",
            "muted studio drum hit for graphic lockup",
        ],
    },
    EarshotPresetGroup {
        id: "notification",
        label: "Notification",
        prompts: [
            "warm two-note marimba completion chime",
            "minimal metallic ping for check mark confirmation",
            "calm glass harmonic alert tone",
        ],
    },
    EarshotPresetGroup {
        id: "ambient-bed",
        label: "Ambient Bed",
        prompts: [
            "quiet studio room tone with soft air movement",
            "subtle low-pass analog drone bed for voiceover",
            "gentle distant rain texture for documentary pacing",
        ],
    },
];

#[derive(Debug, Clone, Copy)]
struct OpenArchiveSourceTab {
    cli_value: &'static str,
    label: &'static str,
    license_hint: &'static str,
}

const ARCHIVE_LICENSES: &str = OPEN_ARCHIVE_SOURCES[0].license_hint;
const ARCHIVE_DESCRIPTION: &str = "Search Wikimedia Commons, Internet Archive, and NASA Media for CC0 / Public Domain / CC-BY media. Check each item for credit requirements.";

const OPEN_ARCHIVE_SOURCES: [OpenArchiveSourceTab; 4] = [
    OpenArchiveSourceTab {
        cli_value: "all",
        label: "All Open",
        license_hint: "CC0 / Public Domain / CC-BY",
    },
    OpenArchiveSourceTab {
        cli_value: "wikimedia_commons",
        label: "Wikimedia Commons",
        license_hint: "CC0 / CC-BY / Public Domain",
    },
    OpenArchiveSourceTab {
        cli_value: "internet_archive",
        label: "Internet Archive",
        license_hint: "Public Domain / Prelinger",
    },
    OpenArchiveSourceTab {
        cli_value: "nasa",
        label: "NASA Media",
        license_hint: "Public Domain (US Gov)",
    },
];

const CURATED_ARCHIVE_QUERIES: [(&str, &str); 5] = [
    ("Space Launch", "NASA rocket launch pad telemetry b-roll"),
    (
        "Historical Cinema",
        "Prelinger archival vintage studio footage",
    ),
    (
        "Nature Aerial",
        "Public domain mountain coastline aerial time-lapse",
    ),
    (
        "Tech Hardware",
        "Vintage computer electronics oscilloscope lab close-up",
    ),
    (
        "Public Domain B-Roll",
        "Archival city street transit editorial establishing shot",
    ),
];

const EARSHOT_STATUS_UNKNOWN: u8 = 0;
const EARSHOT_STATUS_READY: u8 = 1;
const EARSHOT_STATUS_OFFLINE: u8 = 2;

const MPEG1_L3_BITRATES: [u32; 16] = [
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
];

static EARSHOT_BIN_STATUS: AtomicU8 = AtomicU8::new(EARSHOT_STATUS_UNKNOWN);
static EARSHOT_PROBE_SPAWNED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static EARSHOT_PROMPT_INPUT: RefCell<Option<(EntityId, Entity<InputState>, Subscription)>> =
        const { RefCell::new(None) };
}

#[derive(Debug, Default)]
struct MediaBinViewCache {
    bg_loaded: bool,
    huashu_tracks: Vec<SoundLibraryItem>,
    sound_durations: HashMap<PathBuf, f64>,
    earshot_preset_idx: usize,
    earshot_prompt_idx: usize,
    earshot_cli_expanded: bool,
    stock_source_tab: usize, // 0 = Open Archives (Zero-Key), 1 = Pexels
    archive_source_idx: usize,
    archive_curated_idx: usize,
}

fn media_cache() -> &'static Mutex<MediaBinViewCache> {
    static CACHE: OnceLock<Mutex<MediaBinViewCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(MediaBinViewCache::default()))
}

fn earshot_bin_path_in(home: &Path) -> PathBuf {
    vh_core::compat::data_root(home).join("venvs/earshot/bin/earshot")
}

fn check_earshot_binary_in(home: &Path) -> bool {
    let path = earshot_bin_path_in(home);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if (meta.permissions().mode() & 0o111) == 0 {
            return false;
        }
    }
    true
}

fn earshot_binary_available() -> bool {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .is_some_and(|home| check_earshot_binary_in(&home))
}

fn ensure_earshot_probe_started(cx: &mut Context<StudioApp>) {
    if EARSHOT_PROBE_SPAWNED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        spawn_earshot_binary_probe(cx);
    }
}

fn spawn_earshot_binary_probe(cx: &mut Context<StudioApp>) {
    cx.spawn(async move |weak, cx| {
        let ready = cx
            .background_executor()
            .spawn(async move { earshot_binary_available() })
            .await;
        EARSHOT_BIN_STATUS.store(
            if ready {
                EARSHOT_STATUS_READY
            } else {
                EARSHOT_STATUS_OFFLINE
            },
            Ordering::Release,
        );
        let _ = weak.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

fn probe_audio_duration_secs(path: &Path) -> Option<f64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let file_len = meta.len();
    if file_len == 0 {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(4096);
    file.take(4096).read_to_end(&mut buf).ok()?;

    if buf.len() >= 44 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WAVE" {
        let mut offset = 12usize;
        let mut byte_rate: Option<u32> = None;
        let mut data_size: Option<u32> = None;
        while buf.len().saturating_sub(offset) >= 8 {
            let chunk_id = &buf[offset..offset + 4];
            let chunk_size = u32::from_le_bytes([
                buf[offset + 4],
                buf[offset + 5],
                buf[offset + 6],
                buf[offset + 7],
            ]);
            let data_start = offset + 8;
            if chunk_id == b"fmt " && data_start + 12 <= buf.len() {
                byte_rate = Some(u32::from_le_bytes([
                    buf[data_start + 8],
                    buf[data_start + 9],
                    buf[data_start + 10],
                    buf[data_start + 11],
                ]));
            } else if chunk_id == b"data" {
                data_size = Some(chunk_size);
            }
            if let (Some(rate), Some(size)) = (byte_rate, data_size)
                && rate > 0
            {
                return Some(f64::from(size) / f64::from(rate));
            }
            let advance = (chunk_size as usize).saturating_add(chunk_size as usize & 1);
            offset = data_start.saturating_add(advance);
        }
        if let Some(rate) = byte_rate
            && rate > 0
        {
            let approx_data = file_len.saturating_sub(44);
            return Some(approx_data as f64 / f64::from(rate));
        }
    }

    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
    {
        let mut start = 0usize;
        if buf.len() >= 10 && &buf[0..3] == b"ID3" {
            let tag_size = (usize::from(buf[6] & 0x7f) << 21)
                | (usize::from(buf[7] & 0x7f) << 14)
                | (usize::from(buf[8] & 0x7f) << 7)
                | usize::from(buf[9] & 0x7f);
            start = 10 + tag_size;
        }
        let mut bitrate_kbps: u32 = 128;
        if start + 4 <= buf.len() {
            for pos in start..buf.len().saturating_sub(3) {
                if buf[pos] == 0xff && (buf[pos + 1] & 0xe0) == 0xe0 {
                    let idx = usize::from((buf[pos + 2] >> 4) & 0x0f);
                    let rate = MPEG1_L3_BITRATES[idx];
                    if rate > 0 {
                        bitrate_kbps = rate;
                        break;
                    }
                }
            }
        }
        let audio_bytes = file_len.saturating_sub(start as u64);
        if audio_bytes > 0 {
            return Some((audio_bytes as f64 * 8.0) / (f64::from(bitrate_kbps) * 1000.0));
        }
    }

    None
}

fn format_sound_duration(secs: Option<f64>) -> String {
    match secs {
        Some(s) if s.is_finite() && s > 0.0 => {
            if s < 60.0 {
                format!("{:.1}s", s.max(0.1))
            } else {
                let total = s.round() as u64;
                format!("{}:{:02}", total / 60, total % 60)
            }
        }
        _ => "--".to_owned(),
    }
}

/// Whether the sound effect prompt box has keyboard focus.
pub(crate) fn earshot_prompt_focused(window: &Window, cx: &App) -> bool {
    EARSHOT_PROMPT_INPUT.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|(_, ent, _)| ent.read(cx).focus_handle(cx).is_focused(window))
    })
}

fn ensure_earshot_prompt_input(
    initial_value: &str,
    window: &mut Window,
    cx: &mut Context<StudioApp>,
) -> Entity<InputState> {
    let app_id = cx.entity_id();
    let existing = EARSHOT_PROMPT_INPUT.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(eid, _, _)| *eid == app_id)
            .map(|(_, ent, _)| ent.clone())
    });
    if let Some(ent) = existing {
        return ent;
    }
    let input_entity = cx.new(|cx| {
        InputState::new(window, cx).placeholder("Describe a sound effect to synthesize...")
    });
    let init = initial_value.to_owned();
    input_entity.update(cx, |st, cx| st.set_value(init, window, cx));
    let sub = cx.subscribe_in(
        &input_entity,
        window,
        |_this, _st, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        },
    );
    EARSHOT_PROMPT_INPUT.with(|slot| {
        *slot.borrow_mut() = Some((app_id, input_entity.clone(), sub));
    });
    input_entity
}

fn ensure_media_background_loaded(app: &StudioApp, cx: &mut Context<StudioApp>) {
    ensure_earshot_probe_started(cx);

    let should_spawn = {
        let Ok(mut guard) = media_cache().lock() else {
            return;
        };
        if guard.bg_loaded {
            false
        } else {
            guard.bg_loaded = true;
            true
        }
    };

    if should_spawn {
        let sound_paths: Vec<PathBuf> = app
            .sound_library
            .iter()
            .map(|s| s.abs_path.clone())
            .collect();
        spawn_media_background_probe(sound_paths, cx);
    }
}

fn spawn_media_background_probe(sound_paths: Vec<PathBuf>, cx: &mut Context<StudioApp>) {
    cx.spawn(async move |weak, cx| {
        let (huashu_tracks, durations) = cx
            .background_executor()
            .spawn(async move {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                let mut tracks = Vec::new();
                if let Some(h) = home {
                    let candidates = [
                        vh_core::compat::data_root(&h).join("engines/huashu-motion"),
                        vh_core::compat::data_root(&h).join("engines/huashu-art-motion"),
                    ];
                    for dir in candidates {
                        let found = scan_huashu_motion_music_tracks(&dir);
                        if !found.is_empty() {
                            tracks.extend(found);
                            break;
                        }
                    }
                }
                let mut dur_map = HashMap::new();
                for p in sound_paths
                    .into_iter()
                    .chain(tracks.iter().map(|t| t.abs_path.clone()))
                {
                    if let Some(secs) = probe_audio_duration_secs(&p) {
                        dur_map.insert(p, secs);
                    }
                }
                (tracks, dur_map)
            })
            .await;
        if let Ok(mut guard) = media_cache().lock() {
            guard.huashu_tracks = huashu_tracks;
            guard.sound_durations = durations;
        }
        let _ = weak.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

fn clean_display_title(raw: &str) -> String {
    raw.replace(['_', '-'], " ")
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sanitize_cli_arg_text(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '"' | '\'' | '`' | '$' | '\\' | '\n' | '\r' => ' ',
            other => other,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_earshot_make_cli(preset_id: &str, prompt: &str) -> String {
    let safe_prompt = sanitize_cli_arg_text(prompt);
    format!("clipnic audio earshot make \"{safe_prompt}\" --out assets/sfx/{preset_id}.wav --json")
}

fn format_earshot_describe_cli(sample_path: &str) -> String {
    let safe_path = sanitize_cli_arg_text(sample_path);
    format!("clipnic audio earshot describe \"{safe_path}\" --json")
}

fn format_open_archive_cli(source_cli: &str, query: &str) -> String {
    let safe_query = sanitize_cli_arg_text(query);
    let effective = if safe_query.is_empty() {
        "Space Launch"
    } else {
        safe_query.as_str()
    };
    format!("clipnic archive search --source {source_cli} --query \"{effective}\" --json")
}

fn format_open_archive_chat_prompt(source_label: &str, source_cli: &str, query: &str) -> String {
    let safe_query = sanitize_cli_arg_text(query);
    let effective = if safe_query.is_empty() {
        "Space Launch"
    } else {
        safe_query.as_str()
    };
    format!(
        "Search zero-key Open Archives ({source_label}) for \"{effective}\" using `clipnic archive search --source {source_cli} --query \"{effective}\" --json`. Prefer CC0 and Public Domain footage, preserve full attribution for ATTRIBUTIONS.md, and recommend the top 3 B-roll candidates."
    )
}

pub fn render_media_bin_tab(
    app: &StudioApp,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    ensure_media_background_loaded(app, cx);

    let (
        huashu_tracks,
        sound_durations,
        earshot_preset_idx,
        earshot_prompt_idx,
        earshot_cli_expanded,
        stock_source_tab,
        archive_source_idx,
        archive_curated_idx,
    ) = {
        let guard = media_cache().lock().ok();
        match guard {
            Some(g) => (
                g.huashu_tracks.clone(),
                g.sound_durations.clone(),
                g.earshot_preset_idx.min(EARSHOT_PRESETS.len() - 1),
                g.earshot_prompt_idx.min(2),
                g.earshot_cli_expanded,
                g.stock_source_tab.min(1),
                g.archive_source_idx.min(OPEN_ARCHIVE_SOURCES.len() - 1),
                g.archive_curated_idx.min(CURATED_ARCHIVE_QUERIES.len() - 1),
            ),
            None => (Vec::new(), HashMap::new(), 0, 0, false, 0, 0, 0),
        }
    };

    let active_cat = MEDIA_CATEGORIES
        .get(app.media_bin_category)
        .copied()
        .unwrap_or("Project Media");
    let raw_query = app.media_search_input.read(cx).value().trim().to_owned();
    let query = raw_query.to_ascii_lowercase();

    let is_sounds = active_cat == "Sounds";
    let is_stock = active_cat == "Stock";

    let mut filtered: Vec<_> = app
        .media_bin_assets
        .iter()
        .filter(|item| {
            let cat_ok =
                active_cat == "Project Media" || item.category.eq_ignore_ascii_case(active_cat);
            let q_ok = query.is_empty()
                || item.title.to_ascii_lowercase().contains(&query)
                || item.category.to_ascii_lowercase().contains(&query);
            cat_ok && q_ok
        })
        .collect();
    filtered.sort_by(|a, b| {
        let rank = |item: &&vh_vault::MediaAssetCard| -> u8 {
            if item.prompt.is_some() {
                0
            } else if item.category.eq_ignore_ascii_case("Characters")
                || item.category.eq_ignore_ascii_case("Images")
            {
                1
            } else if item.category.eq_ignore_ascii_case("Scenes") {
                2
            } else if item.category.eq_ignore_ascii_case("Videos") {
                3
            } else {
                4
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| a.title.cmp(&b.title))
    });

    let active_sound_group = SOUND_GROUPS
        .get(app.sound_group_filter)
        .copied()
        .unwrap_or("All");
    let mut combined_sounds: Vec<&SoundLibraryItem> =
        Vec::with_capacity(app.sound_library.len() + huashu_tracks.len());
    combined_sounds.extend(app.sound_library.iter());
    combined_sounds.extend(huashu_tracks.iter());

    let filtered_sounds: Vec<&SoundLibraryItem> = combined_sounds
        .into_iter()
        .filter(|s| {
            let grp_ok =
                active_sound_group == "All" || s.group.eq_ignore_ascii_case(active_sound_group);
            let q_ok = query.is_empty()
                || s.title.to_ascii_lowercase().contains(&query)
                || s.group.to_ascii_lowercase().contains(&query)
                || s.description.to_ascii_lowercase().contains(&query)
                || s.tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(&query));
            grp_ok && q_ok
        })
        .collect();

    let total_sound_count = app.sound_library.len() + huashu_tracks.len();
    let header_count = if is_sounds {
        filtered_sounds.len()
    } else if is_stock {
        if stock_source_tab == 0 {
            OPEN_ARCHIVE_SOURCES.len()
        } else {
            app.pexels_results.len()
        }
    } else {
        filtered.len()
    };

    let active_archive_source = OPEN_ARCHIVE_SOURCES[archive_source_idx];
    let header_archive_query = if raw_query.is_empty() {
        CURATED_ARCHIVE_QUERIES[archive_curated_idx].0.to_owned()
    } else {
        raw_query.clone()
    };

    div()
        .size_full()
        .min_h_0()
        .h_flex()
        .bg(p.canvas)
        // Left category rail: Project Media separated cleanly from Studio Libraries
        .child({
            let project_cats: [(usize, &str); 6] = [
                (0, "Project Media"),
                (1, "Videos"),
                (2, "Images"),
                (3, "Characters"),
                (4, "Scenes"),
                (7, "Uploads"),
            ];
            let library_cats: [(usize, &str); 2] = [(5, "Sounds"), (6, "Stock")];
            let render_rail_row = |i: usize, cat: &'static str, cx: &mut Context<StudioApp>| {
                let selected = app.media_bin_category == i;
                let trailing_el = if cat == "Stock" {
                    div()
                        .text_size(px(14.0))
                        .line_height(px(14.0))
                        .text_color(p.text_muted)
                        .child("\u{203a}")
                } else {
                    let count_str = match cat {
                        "Project Media" => app.media_bin_assets.len().to_string(),
                        "Sounds" => total_sound_count.to_string(),
                        other => app
                            .media_bin_assets
                            .iter()
                            .filter(|a| a.category.eq_ignore_ascii_case(other))
                            .count()
                            .to_string(),
                    };
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(p.text_muted)
                        .child(count_str)
                };
                div()
                    .id(SharedString::from(format!("mb-cat-{i}")))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if selected {
                        p.surface_active
                    } else {
                        transparent_black()
                    })
                    .text_color(if selected { p.text } else { p.text_secondary })
                    .hover(move |s| s.bg(p.surface_hover).text_color(p.text))
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        this.media_bin_category = i;
                        cx.notify();
                    }))
                    .child(div().text_size(px(12.5)).child(cat))
                    .child(trailing_el)
            };

            div()
                .w(px(196.0))
                .h_full()
                .flex_shrink_0()
                .border_r_1()
                .border_color(p.hairline)
                .p(px(14.0))
                .v_flex()
                .gap(px(3.0))
                .child(
                    div()
                        .px(px(10.0))
                        .pb(px(6.0))
                        .text_size(px(10.5))
                        .font_semibold()
                        .text_color(p.text_muted)
                        .child("PROJECT"),
                )
                .children(
                    project_cats
                        .into_iter()
                        .map(|(i, cat)| render_rail_row(i, cat, cx)),
                )
                .child(div().my(px(8.0)).h(px(1.0)).bg(p.hairline))
                .child(
                    div()
                        .px(px(10.0))
                        .pb(px(6.0))
                        .text_size(px(10.5))
                        .font_semibold()
                        .text_color(p.text_muted)
                        .child("LIBRARIES"),
                )
                .children(
                    library_cats
                        .into_iter()
                        .map(|(i, cat)| render_rail_row(i, cat, cx)),
                )
        })
        // Main column: sticky header + clip-free scrollable 3-column grid / Sounds / Stock
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .min_h_0()
                .v_flex()
                // Sticky header
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(20.0))
                        .py(px(14.0))
                        .border_b_1()
                        .border_color(p.hairline)
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_flex()
                                .items_center()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .text_size(px(16.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .child(format!("{active_cat} ({header_count})")),
                                )
                                .child(
                                    div()
                                        .w(px(272.0))
                                        .h_flex()
                                        .items_center()
                                        .gap(px(7.0))
                                        .px(px(10.0))
                                        .py(px(4.5))
                                        .rounded(px(8.0))
                                        .bg(p.surface)
                                        .child(icon_svg("icons/search.svg", 14.0, p.text_muted))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    Input::new(&app.media_search_input)
                                                        .appearance(false),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .when(is_stock && stock_source_tab == 0, |el| {
                                    let prompt = format_open_archive_chat_prompt(
                                        active_archive_source.label,
                                        active_archive_source.cli_value,
                                        &header_archive_query,
                                    );
                                    el.child(
                                        borderless_trigger("mb-archive-search-go", false, p)
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(10.0))
                                            .py(px(5.5))
                                            .bg(p.surface_elevated)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.start_chat_with_specialist(
                                                    AgentId::new("broll-director"),
                                                    Some(prompt.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .child("Search Open Archives"),
                                            ),
                                    )
                                })
                                .when(is_stock && stock_source_tab == 1, |el| {
                                    el.child(
                                        borderless_trigger("mb-stock-search-go", false, p)
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(10.0))
                                            .py(px(5.5))
                                            .bg(p.surface_elevated)
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                this.trigger_pexels_search(cx);
                                            }))
                                            .child(div().text_size(px(12.0)).child("Search Pexels")),
                                    )
                                })
                                .when(is_sounds, |el| {
                                    el.child(
                                        borderless_trigger("mb-sound-refresh", false, p)
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(10.0))
                                            .py(px(5.5))
                                            .bg(p.surface_elevated)
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                this.sound_library = this.vault.scan_sound_library();
                                                let sound_paths: Vec<PathBuf> = this
                                                    .sound_library
                                                    .iter()
                                                    .map(|s| s.abs_path.clone())
                                                    .collect();
                                                spawn_earshot_binary_probe(cx);
                                                spawn_media_background_probe(sound_paths, cx);
                                                this.show_notice(format!(
                                                    "Refreshed {} sound effect(s) and re-checking Huashu/Earshot",
                                                    this.sound_library.len()
                                                ));
                                                cx.notify();
                                            }))
                                            .child(
                                                div().text_size(px(12.0)).child("Refresh Library"),
                                            ),
                                    )
                                })
                                .when(!is_stock && !is_sounds, |el| {
                                    el.child(
                                        borderless_trigger("mb-import-flow", false, p)
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(10.0))
                                            .py(px(5.5))
                                            .bg(p.surface_elevated)
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                this.trigger_import_flow_clip();
                                                cx.notify();
                                            }))
                                            .child(
                                                div().text_size(px(12.0)).child("Import Flow Clip"),
                                            ),
                                    )
                                }),
                        ),
                )
                // Clip-free scrollable body
                .child(scrollable_pane(
                    SharedString::from(format!(
                        "media-bin-scroll-{}-{stock_source_tab}",
                        app.media_bin_category
                    )),
                    if is_sounds {
                        render_sounds_panel(
                            app,
                            &filtered_sounds,
                            &sound_durations,
                            earshot_preset_idx,
                            earshot_prompt_idx,
                            earshot_cli_expanded,
                            p,
                            cx,
                        )
                        .into_any_element()
                    } else if is_stock {
                        render_stock_panel(
                            app,
                            stock_source_tab,
                            archive_source_idx,
                            archive_curated_idx,
                            &raw_query,
                            p,
                            cx,
                        )
                        .into_any_element()
                    } else {
                        render_media_grid(app, &filtered, p, cx).into_any_element()
                    },
                )),
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaAssetKind {
    Video,
    Audio,
    Image,
    Other,
}

fn classify_media_asset(rel_path: &str, category: &str) -> MediaAssetKind {
    if let Some(ext) = Path::new(rel_path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
    {
        match ext.to_ascii_lowercase().as_str() {
            "mp4" | "mov" | "mkv" | "webm" | "m4v" => return MediaAssetKind::Video,
            "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac" => return MediaAssetKind::Audio,
            "png" | "jpg" | "jpeg" | "webp" | "gif" => return MediaAssetKind::Image,
            _ => {}
        }
    }
    if category.eq_ignore_ascii_case("Videos") {
        MediaAssetKind::Video
    } else if category.eq_ignore_ascii_case("Audio") || category.eq_ignore_ascii_case("Sounds") {
        MediaAssetKind::Audio
    } else if category.eq_ignore_ascii_case("Images") {
        MediaAssetKind::Image
    } else {
        MediaAssetKind::Other
    }
}

fn render_media_grid(
    app: &StudioApp,
    filtered: &[&vh_vault::MediaAssetCard],
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    div()
        .p(px(20.0))
        .v_flex()
        .gap(px(14.0))
        .when(filtered.is_empty(), |el| {
            el.child(
                div()
                    .p(px(24.0))
                    .rounded(px(12.0))
                    .bg(p.surface)
                    .text_size(px(12.5))
                    .text_color(p.text_muted)
                    .child("No assets in this category yet. Import footage or generate a render."),
            )
        })
        .children(filtered.chunks(3).enumerate().map(|(row_idx, row)| {
            let fillers = 3usize.saturating_sub(row.len());
            div()
                .h_flex()
                .items_start()
                .gap(px(14.0))
                .children(row.iter().enumerate().map(|(col_idx, item)| {
                    let idx = row_idx * 3 + col_idx;
                    let abs_add = item.abs_path.clone();
                    let abs_add_audio = item.abs_path.clone();
                    let title_clean = clean_display_title(&item.title);
                    let label_add = title_clean.clone();
                    let label_add_audio = title_clean.clone();
                    let dur_ms = ((item.duration_sec.unwrap_or(5.0)) * 1000.0).round() as u64;
                    let abs_ref = item.abs_path.clone();
                    let rel_trash = item.rel_path.clone();
                    let thumb = app.media_bin_thumbs.get(&item.rel_path).cloned();
                    let kind = classify_media_asset(&item.rel_path, &item.category);
                    let is_video = kind == MediaAssetKind::Video;
                    let is_audio = kind == MediaAssetKind::Audio;

                    let mut meta_parts = vec![item.category.clone()];
                    if let Some(ref ar) = item.aspect_ratio {
                        meta_parts.push(ar.clone());
                    }
                    if let Some(ref m) = item.model {
                        meta_parts.push(m.clone());
                    }

                    let badge_txt = item.duration_sec.map(|d| format!("{d:.1}s")).or_else(|| {
                        if is_audio {
                            let ext_badge = Path::new(&item.rel_path)
                                .extension()
                                .and_then(std::ffi::OsStr::to_str)
                                .map_or_else(|| "AUDIO".to_owned(), str::to_ascii_uppercase);
                            Some(ext_badge)
                        } else {
                            None
                        }
                    });

                    div()
                        .flex_1()
                        .min_w_0()
                        .rounded(px(11.0))
                        .bg(p.surface)
                        .overflow_hidden()
                        .v_flex()
                        // 16:9 visual preview
                        .child(
                            div()
                                .w_full()
                                .h(px(154.0))
                                .bg(p.well)
                                .relative()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(thumb, |box_el, im| {
                                    box_el.child(
                                        app.media_image(im)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                })
                                .when(
                                    !app.media_bin_thumbs.contains_key(&item.rel_path),
                                    |box_el| {
                                        box_el.child(icon_svg(
                                            if is_video {
                                                "icons/film.svg"
                                            } else if is_audio {
                                                "icons/audio-lines.svg"
                                            } else {
                                                "icons/eye.svg"
                                            },
                                            22.0,
                                            p.text_muted,
                                        ))
                                    },
                                )
                                .when_some(badge_txt, |box_el, b| {
                                    box_el.child(
                                        div()
                                            .absolute()
                                            .right(px(8.0))
                                            .bottom(px(8.0))
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .bg(hsla(0.0, 0.0, 0.0, 0.72))
                                            .font_family(MONO_FONT)
                                            .text_size(px(10.0))
                                            .text_color(rgb(0xf4_f4f6))
                                            .child(b),
                                    )
                                }),
                        )
                        // Clean title + uniform 1-line metadata + quiet borderless actions
                        .child(
                            div()
                                .p(px(10.0))
                                .v_flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_medium()
                                                .text_color(p.text)
                                                .truncate()
                                                .child(title_clean),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(p.text_muted)
                                                .truncate()
                                                .child(meta_parts.join(" \u{00b7} ")),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(4.0))
                                        .items_center()
                                        .justify_between()
                                        .pt(px(2.0))
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_wrap()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .when(is_video, |el| {
                                                    el.child(
                                                        borderless_trigger(
                                                            SharedString::from(format!(
                                                                "mb-add-tl-{idx}"
                                                            )),
                                                            false,
                                                            p,
                                                        )
                                                        .px(px(8.0))
                                                        .py(px(3.5))
                                                        .bg(p.surface_elevated)
                                                        .on_click(cx.listener(
                                                            move |this, _, _w, cx| {
                                                                this.timeline_add_clip(
                                                                    abs_add.clone(),
                                                                    label_add.clone(),
                                                                    dur_ms.max(1_000),
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.0))
                                                                .child("+ Timeline"),
                                                        ),
                                                    )
                                                })
                                                .when(is_audio, |el| {
                                                    el.child(
                                                        borderless_trigger(
                                                            SharedString::from(format!(
                                                                "mb-add-a2-{idx}"
                                                            )),
                                                            false,
                                                            p,
                                                        )
                                                        .px(px(8.0))
                                                        .py(px(3.5))
                                                        .bg(p.surface_elevated)
                                                        .on_click(cx.listener(
                                                            move |this, _, _w, cx| {
                                                                this.timeline_add_audio_bed(
                                                                    abs_add_audio.clone(),
                                                                    label_add_audio.clone(),
                                                                    dur_ms.max(1_000),
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(
                                                            div().text_size(px(11.0)).child("+ A2"),
                                                        ),
                                                    )
                                                })
                                                .child(
                                                    borderless_trigger(
                                                        SharedString::from(format!(
                                                            "mb-use-chat-{idx}"
                                                        )),
                                                        false,
                                                        p,
                                                    )
                                                    .px(px(7.0))
                                                    .py(px(3.5))
                                                    .on_click(cx.listener(
                                                        move |this, _, _w, cx| {
                                                            this.attach_media_to_docked_chat(
                                                                abs_ref.clone(),
                                                            );
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(px(11.0))
                                                            .child("Use in Chat"),
                                                    ),
                                                ),
                                        )
                                        .child(
                                            borderless_trigger(
                                                SharedString::from(format!("mb-trash-{idx}")),
                                                false,
                                                p,
                                            )
                                            .px(px(5.0))
                                            .py(px(3.5))
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                this.soft_trash_media_asset(&rel_trash);
                                                cx.notify();
                                            }))
                                            .child(
                                                icon_svg(
                                                    "icons/trash.svg",
                                                    12.0,
                                                    p.text_muted.opacity(0.45),
                                                ),
                                            ),
                                        ),
                                ),
                        )
                }))
                .children((0..fillers).map(|_| div().flex_1().min_w_0()))
        }))
}

fn render_earshot_card(
    app: &StudioApp,
    preset_idx: usize,
    prompt_idx: usize,
    cli_expanded: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let group = EARSHOT_PRESETS[preset_idx];
    let preset_prompt = group.prompts[prompt_idx];
    let app_id = cx.entity_id();
    let earshot_input_opt = EARSHOT_PROMPT_INPUT.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(eid, _, _)| *eid == app_id)
            .map(|(_, ent, _)| ent.clone())
    });
    let active_prompt = earshot_input_opt
        .as_ref()
        .map(|ent| ent.read(cx).value().trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| preset_prompt.to_owned());

    let make_cli = format_earshot_make_cli(group.id, &active_prompt);
    let make_cli_copy = make_cli.clone();
    let describe_cli = format_earshot_describe_cli("assets/sfx/sample.wav");

    let copied_cli = app
        .copied_feedback_key
        .as_ref()
        .is_some_and(|(k, _)| k.as_ref() == "earshot-copy-cli");

    let (status_label, status_dot) = match EARSHOT_BIN_STATUS.load(Ordering::Acquire) {
        EARSHOT_STATUS_READY => ("Earshot Ready (922 SFX)", p.dot_green),
        EARSHOT_STATUS_OFFLINE => ("Offline", p.dot_amber),
        _ => ("Checking...", p.dot_blue),
    };

    let make_brief = format!(
        "/earshot-sound-design Synthesize a procedural `{}` sound effect for our active project: \"{active_prompt}\". Run `{make_cli}` (commercial-safe MIT procedural audio, zero attribution), audition the result, and stage it for track A2.",
        group.label
    );
    let describe_brief = format!(
        "/earshot-sound-design Analyze our active project's audio or latest SFX candidate with `{describe_cli}` (or the selected clip path) and report LUFS, tags, and mix balance recommendations."
    );

    let prompt_bar: AnyElement = if let Some(input_ent) = earshot_input_opt {
        div()
            .w_full()
            .h_flex()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(9.0))
            .bg(p.well)
            .border_1()
            .border_color(p.hairline_strong)
            .child(icon_svg("icons/sparkles.svg", 13.0, p.text_muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&input_ent).appearance(false)),
            )
            .into_any_element()
    } else {
        let initial_for_click = active_prompt.clone();
        div()
            .id("earshot-prompt-bar")
            .w_full()
            .h_flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(7.5))
            .rounded(px(9.0))
            .bg(p.well)
            .border_1()
            .border_color(p.hairline_strong)
            .cursor_text()
            .hover(move |s| s.bg(p.surface_subtle))
            .on_click(cx.listener(move |_this, _, window, cx| {
                let ent = ensure_earshot_prompt_input(&initial_for_click, window, cx);
                let focus = ent.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon_svg("icons/sparkles.svg", 13.0, p.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .text_color(p.text)
                            .truncate()
                            .child(active_prompt.clone()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.0))
                    .text_color(p.text_muted)
                    .child("Edit"),
            )
            .into_any_element()
    };

    card_surface(p)
        .p(px(16.0))
        .v_flex()
        .gap(px(11.0))
        // Header row
        .child(
            div()
                .flex_shrink_0()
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
                                .h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon_svg("icons/audio-lines.svg", 14.0, p.text_secondary))
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .truncate()
                                        .child("Earshot Procedural SFX Synthesizer"),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(
                                    "Offline procedural sound effects and audio description via Echo (MIT, commercial-safe, zero attribution)",
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(quiet_dot_badge(status_label, status_dot, p)),
                ),
        )
        // Preset category pills (borderless at rest)
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .gap(px(4.0))
                .children(EARSHOT_PRESETS.iter().enumerate().map(|(i, preset)| {
                    let active = i == preset_idx;
                    let default_prompt = preset.prompts[0];
                    borderless_pill(SharedString::from(format!("earshot-cat-{i}")), active, p)
                        .px(px(10.0))
                        .py(px(4.5))
                        .text_size(px(11.5))
                        .on_click(cx.listener(move |_this, _, window, cx| {
                            if let Ok(mut guard) = media_cache().lock() {
                                guard.earshot_preset_idx = i;
                                guard.earshot_prompt_idx = 0;
                            }
                            let cur_app_id = cx.entity_id();
                            let existing = EARSHOT_PROMPT_INPUT.with(|slot| {
                                slot.borrow()
                                    .as_ref()
                                    .filter(|(eid, _, _)| *eid == cur_app_id)
                                    .map(|(_, ent, _)| ent.clone())
                            });
                            if let Some(ent) = existing {
                                ent.update(cx, |st, cx| {
                                    st.set_value(default_prompt.to_owned(), window, cx);
                                });
                            }
                            cx.notify();
                        }))
                        .child(preset.label)
                })),
        )
        // Single crisp editable prompt bar + quiet clickable preset chips underneath
        .child(
            div()
                .v_flex()
                .gap(px(7.0))
                .child(prompt_bar)
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.0))
                        .children(group.prompts.iter().enumerate().map(|(pi, &prompt_text)| {
                            let active = active_prompt.eq_ignore_ascii_case(prompt_text);
                            borderless_pill(
                                SharedString::from(format!("earshot-prompt-{pi}")),
                                active,
                                p,
                            )
                            .px(px(9.0))
                            .py(px(3.5))
                            .text_size(px(11.0))
                            .on_click(cx.listener(move |_this, _, window, cx| {
                                if let Ok(mut guard) = media_cache().lock() {
                                    guard.earshot_prompt_idx = pi;
                                }
                                let ent =
                                    ensure_earshot_prompt_input(prompt_text, window, cx);
                                ent.update(cx, |st, cx| {
                                    st.set_value(prompt_text.to_owned(), window, cx);
                                });
                                cx.notify();
                            }))
                            .child(prompt_text)
                        })),
                ),
        )
        // Compact CLI toggle + Copy CLI + Describe / Make SFX actions
        .child(
            div()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            borderless_pill("earshot-toggle-cli", cli_expanded, p)
                                .px(px(8.5))
                                .py(px(4.5))
                                .text_size(px(11.5))
                                .on_click(cx.listener(|_this, _, _w, cx| {
                                    if let Ok(mut guard) = media_cache().lock() {
                                        guard.earshot_cli_expanded = !guard.earshot_cli_expanded;
                                    }
                                    cx.notify();
                                }))
                                .child(icon_svg(
                                    "icons/code.svg",
                                    12.0,
                                    if cli_expanded {
                                        p.text
                                    } else {
                                        p.text_muted
                                    },
                                ))
                                .child("CLI"),
                        )
                        .child(
                            borderless_pill("earshot-copy-cli", false, p)
                                .px(px(8.5))
                                .py(px(4.5))
                                .text_size(px(11.5))
                                .on_click(cx.listener(move |this, _, _w, cx| {
                                    this.copy_text_with_feedback(
                                        "earshot-copy-cli",
                                        make_cli_copy.clone(),
                                        cx,
                                    );
                                }))
                                .child(icon_svg("icons/copy.svg", 11.5, p.text_muted))
                                .child(if copied_cli { "Copied" } else { "Copy CLI" }),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            subtle_button("earshot-describe-btn", p)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_chat_with_specialist(
                                        AgentId::new("audio"),
                                        Some(describe_brief.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child("Describe"),
                        )
                        .child(
                            primary_button("earshot-make-btn", p)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_chat_with_specialist(
                                        AgentId::new("audio"),
                                        Some(make_brief.clone()),
                                        window,
                                        cx,
                                    );
                                }))
                                .child("Make SFX"),
                        ),
                ),
        )
        .when(cli_expanded, |el| {
            el.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(p.well)
                    .border_1()
                    .border_color(p.hairline)
                    .font_family(MONO_FONT)
                    .text_size(px(11.0))
                    .text_color(p.text_muted)
                    .truncate()
                    .child(make_cli),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_sounds_panel(
    app: &StudioApp,
    sounds: &[&SoundLibraryItem],
    sound_durations: &HashMap<PathBuf, f64>,
    earshot_preset_idx: usize,
    earshot_prompt_idx: usize,
    earshot_cli_expanded: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    div()
        .p(px(20.0))
        .v_flex()
        .gap(px(14.0))
        // Earshot Procedural SFX Synthesizer card at top of Sounds
        .child(render_earshot_card(
            app,
            earshot_preset_idx,
            earshot_prompt_idx,
            earshot_cli_expanded,
            p,
            cx,
        ))
        // Clean category filter bar for local vault SFX, Huashu music, & personal SFX
        .child(div().h_flex().flex_wrap().gap(px(4.0)).children(
            SOUND_GROUPS.iter().enumerate().map(|(gi, &grp)| {
                let active = app.sound_group_filter == gi;
                borderless_pill(SharedString::from(format!("sfx-grp-{gi}")), active, p)
                    .px(px(9.0))
                    .py(px(4.0))
                    .text_size(px(11.5))
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        this.sound_group_filter = gi;
                        cx.notify();
                    }))
                    .child(grp)
            }),
        ))
        .when(sounds.is_empty(), |el| {
            el.child(
                div()
                    .p(px(20.0))
                    .rounded(px(10.0))
                    .bg(p.surface)
                    .text_size(px(12.5))
                    .text_color(p.text_muted)
                    .child("No matching sound effects found."),
            )
        })
        .when(!sounds.is_empty(), |el| {
            el.child(
                div()
                    .rounded(px(10.0))
                    .bg(p.surface)
                    .overflow_hidden()
                    .v_flex()
                    .children(sounds.iter().enumerate().map(|(i, item)| {
                        let play_path = item.abs_path.clone();
                        let add_path = item.abs_path.clone();
                        let add_title = normalize_us_english(&item.title);
                        let desc_clean = normalize_us_english(&item.description);
                        let duration_label =
                            format_sound_duration(sound_durations.get(&item.abs_path).copied());
                        div()
                            .px(px(14.0))
                            .py(px(8.5))
                            .when(i > 0, |row| row.border_t_1().border_color(p.hairline))
                            .hover(move |s| s.bg(p.surface_hover))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        borderless_trigger(
                                            SharedString::from(format!("sfx-play-{i}")),
                                            false,
                                            p,
                                        )
                                        .size(px(26.0))
                                        .p_0()
                                        .rounded_full()
                                        .bg(p.surface_elevated)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.audition_sound_file(&play_path);
                                            cx.notify();
                                        }))
                                        .child(icon_svg(
                                            "icons/play.svg",
                                            11.5,
                                            p.text,
                                        )),
                                    )
                                    .child(
                                        div()
                                            .w(px(180.0))
                                            .flex_shrink_0()
                                            .text_size(px(12.5))
                                            .font_medium()
                                            .text_color(p.text)
                                            .truncate()
                                            .child(add_title.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(12.0))
                                            .text_color(p.text_muted)
                                            .truncate()
                                            .child(desc_clean),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .flex_shrink_0()
                                    .child(quiet_meta_chip(item.group.clone(), p))
                                    .child(
                                        div()
                                            .w(px(44.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .justify_end()
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.0))
                                            .text_color(p.text_muted)
                                            .child(duration_label),
                                    )
                                    .child(
                                        borderless_trigger(
                                            SharedString::from(format!("sfx-add-{i}")),
                                            false,
                                            p,
                                        )
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.add_sound_effect_to_timeline(
                                                &add_path, &add_title,
                                            );
                                            cx.notify();
                                        }))
                                        .child(div().text_size(px(11.5)).child("+ A2")),
                                    ),
                            )
                    })),
            )
        })
}

fn render_stock_panel(
    app: &StudioApp,
    stock_source_tab: usize,
    archive_source_idx: usize,
    archive_curated_idx: usize,
    raw_query: &str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let source_switcher = div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .h_flex()
                .gap(px(6.0))
                .child(
                    borderless_pill("stock-src-open-archives", stock_source_tab == 0, p)
                        .on_click(cx.listener(|_this, _, _w, cx| {
                            if let Ok(mut guard) = media_cache().lock() {
                                guard.stock_source_tab = 0;
                            }
                            cx.notify();
                        }))
                        .child("Open Archives (Zero-Key)"),
                )
                .child(
                    borderless_pill("stock-src-pexels", stock_source_tab == 1, p)
                        .on_click(cx.listener(|_this, _, _w, cx| {
                            if let Ok(mut guard) = media_cache().lock() {
                                guard.stock_source_tab = 1;
                            }
                            cx.notify();
                        }))
                        .child("Pexels"),
                ),
        )
        .child(if stock_source_tab == 0 {
            quiet_dot_badge(ARCHIVE_LICENSES, p.dot_green, p)
        } else {
            quiet_dot_badge("API key", p.dot_blue, p)
        });

    div()
        .p(px(20.0))
        .v_flex()
        .gap(px(14.0))
        .child(source_switcher)
        .child(if stock_source_tab == 0 {
            render_open_archives_body(
                app,
                archive_source_idx,
                archive_curated_idx,
                raw_query,
                p,
                cx,
            )
        } else {
            render_pexels_body(app, p, cx)
        })
}

fn render_open_archives_body(
    app: &StudioApp,
    archive_source_idx: usize,
    archive_curated_idx: usize,
    raw_query: &str,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> Div {
    let source = OPEN_ARCHIVE_SOURCES[archive_source_idx];
    let effective_query = if raw_query.is_empty() {
        CURATED_ARCHIVE_QUERIES[archive_curated_idx].0.to_owned()
    } else {
        raw_query.to_owned()
    };
    let cli_preview = format_open_archive_cli(source.cli_value, &effective_query);
    let cli_copy = cli_preview.clone();
    let chat_prompt =
        format_open_archive_chat_prompt(source.label, source.cli_value, &effective_query);
    let copied_cli = app
        .copied_feedback_key
        .as_ref()
        .is_some_and(|(k, _)| k.as_ref() == "archive-copy-cli");

    div()
        .v_flex()
        .gap(px(12.0))
        // Source filter pills
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(OPEN_ARCHIVE_SOURCES.iter().enumerate().map(|(si, src)| {
                            let active = si == archive_source_idx;
                            borderless_pill(
                                SharedString::from(format!("archive-src-{si}")),
                                active,
                                p,
                            )
                            .px(px(10.0))
                            .py(px(4.5))
                            .text_size(px(11.5))
                            .on_click(cx.listener(move |_this, _, _w, cx| {
                                if let Ok(mut guard) = media_cache().lock() {
                                    guard.archive_source_idx = si;
                                }
                                cx.notify();
                            }))
                            .child(src.label)
                        })),
                )
                .child(quiet_dot_badge(source.license_hint, p.dot_green, p)),
        )
        // Curated instant search queries
        .child(
            card_surface(p)
                .p(px(16.0))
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
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_semibold()
                                        .text_color(p.text)
                                        .child("Zero-Key Archival Footage Search"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_muted)
                                        .child(ARCHIVE_DESCRIPTION),
                                ),
                        )
                        .child(quiet_dot_badge("Zero API Key", p.dot_blue, p)),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(CURATED_ARCHIVE_QUERIES.iter().enumerate().map(
                            |(qi, &(label, desc))| {
                                let active = qi == archive_curated_idx && raw_query.is_empty();
                                let query_text = label.to_owned();
                                div()
                                    .id(SharedString::from(format!("archive-curated-{qi}")))
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(9.0))
                                    .cursor_pointer()
                                    .when(active, |el| {
                                        el.bg(p.surface_active)
                                            .border_1()
                                            .border_color(p.hairline_strong)
                                    })
                                    .when(!active, |el| {
                                        el.bg(if app.is_dark {
                                            rgb(0x1a_1a1e).into()
                                        } else {
                                            p.surface_subtle
                                        })
                                        .hover(move |s| s.bg(p.surface_hover))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Ok(mut guard) = media_cache().lock() {
                                            guard.archive_curated_idx = qi;
                                        }
                                        this.media_search_input.update(cx, |st, cx| {
                                            st.set_value(query_text.clone(), window, cx);
                                        });
                                        cx.notify();
                                    }))
                                    .v_flex()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_medium()
                                            .text_color(p.text)
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.text_muted)
                                            .child(desc),
                                    )
                            },
                        )),
                )
                // CLI preview + Copy + Send to Juno (B-roll Director)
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
                                .px(px(10.0))
                                .py(px(6.5))
                                .rounded(px(8.0))
                                .bg(p.well)
                                .border_1()
                                .border_color(p.hairline)
                                .font_family(MONO_FONT)
                                .text_size(px(11.0))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(cli_preview),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    subtle_button("archive-copy-cli", p)
                                        .on_click(cx.listener(move |this, _, _w, cx| {
                                            this.copy_text_with_feedback(
                                                "archive-copy-cli",
                                                cli_copy.clone(),
                                                cx,
                                            );
                                        }))
                                        .child(if copied_cli { "Copied" } else { "Copy CLI" }),
                                )
                                .child(
                                    primary_button("archive-send-juno", p)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_chat_with_specialist(
                                                AgentId::new("broll-director"),
                                                Some(chat_prompt.clone()),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Search with Juno"),
                                ),
                        ),
                ),
        )
}

fn render_pexels_body(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    div()
        .v_flex()
        .gap(px(12.0))
        .when(!vh_media::pexels::key_available(), |body| {
            body.child(
                div()
                    .v_flex()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .text_color(p.text)
                    .child("Add your Pexels key in Settings > Tools")
                    .child(crate::views::primitives::on_activate(
                        subtle_button("pexels-get-key", p).child("Get a Pexels API key"),
                        cx,
                        |_, _, cx| cx.open_url("https://www.pexels.com/api/"),
                    )),
            )
        })
        .child(
            div()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.text_muted)
                                .child(
                                    "Search royalty-free Pexels footage using your API key. Imported clips save attribution automatically.",
                                ),
                        )
                        .child(crate::views::primitives::on_activate(
                            borderless_trigger("pexels-attribution-link", false, p)
                                .px(px(7.0))
                                .py(px(2.5))
                                .text_size(px(11.0))
                                .text_color(p.text)
                                .child("Photos and videos provided by Pexels"),
                            cx,
                            |_, _, cx| cx.open_url("https://www.pexels.com"),
                        )),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .gap(px(4.0))
                        .child(
                            borderless_pill(
                                "stock-type-video",
                                app.pexels_media_type == "video",
                                p,
                            )
                            .px(px(9.0))
                            .py(px(4.0))
                            .text_size(px(11.5))
                            .on_click(cx.listener(|this, _, _w, cx| {
                                "video".clone_into(&mut this.pexels_media_type);
                                cx.notify();
                            }))
                            .child("Videos"),
                        )
                        .child(
                            borderless_pill(
                                "stock-type-photo",
                                app.pexels_media_type == "photo",
                                p,
                            )
                            .px(px(9.0))
                            .py(px(4.0))
                            .text_size(px(11.5))
                            .on_click(cx.listener(|this, _, _w, cx| {
                                "photo".clone_into(&mut this.pexels_media_type);
                                cx.notify();
                            }))
                            .child("Photos"),
                        ),
                ),
        )
        .when(app.pexels_results.is_empty(), |el| {
            el.child(
                div()
                    .p(px(24.0))
                    .rounded(px(10.0))
                    .bg(p.surface)
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .text_color(p.text_muted)
                            .child("Type a topic in the search bar above and click Search Pexels."),
                    )
                    .child(
                        borderless_trigger("stock-quick-studio", false, p)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(10.0))
                            .py(px(5.0))
                            .bg(p.surface_elevated)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.media_search_input.update(cx, |st, cx| {
                                    st.set_value("minimal dark studio desk".to_owned(), window, cx);
                                });
                                this.trigger_pexels_search(cx);
                            }))
                            .child(div().text_size(px(11.5)).child("Try: studio desk")),
                    ),
            )
        })
        .children(app.pexels_results.iter().enumerate().map(|(i, item)| {
            let item_clone = item.clone();
            div()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(9.0))
                .bg(p.surface)
                .h_flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .v_flex()
                        .gap(px(2.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_medium()
                                .text_color(p.text)
                                .truncate()
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(format!(
                                    "{}x{} \u{00b7} {} \u{00b7} {}",
                                    item.width, item.height, item.attribution, item.media_type
                                )),
                        ),
                )
                .child(
                    borderless_trigger(SharedString::from(format!("stock-imp-{i}")), false, p)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(10.0))
                        .py(px(5.0))
                        .bg(p.surface_elevated)
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            this.trigger_import_pexels_item(item_clone.clone());
                            cx.notify();
                        }))
                        .child(div().text_size(px(11.5)).child("Import")),
                )
        }))
}

/// Compact collapsible Media Bin drawer mounted on the left side of `Studio -> Edit`.
pub fn render_media_bin_drawer(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    div()
        .w(px(228.0))
        .h_full()
        .min_h_0()
        .border_r_1()
        .border_color(p.hairline)
        .p(px(10.0))
        .v_flex()
        .gap(px(8.0))
        .child(
            div()
                .flex_shrink_0()
                .h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_semibold()
                        .text_color(p.text)
                        .child(format!("Media ({})", app.media_bin_assets.len())),
                )
                .child(
                    borderless_trigger("mb-drawer-close", false, p)
                        .px(px(5.0))
                        .py(px(2.0))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.media_bin_drawer_open = false;
                            cx.notify();
                        }))
                        .child(icon_svg("icons/x.svg", 12.0, p.text_muted)),
                ),
        )
        .child(scrollable_pane(
            "mb-drawer-scroll",
            div()
                .v_flex()
                .gap(px(6.0))
                .children(app.media_bin_assets.iter().enumerate().map(|(i, item)| {
                    let abs_add = item.abs_path.clone();
                    let abs_chat = item.abs_path.clone();
                    let title = clean_display_title(&item.title);
                    let label = title.clone();
                    let dur_ms = ((item.duration_sec.unwrap_or(5.0)) * 1000.0).round() as u64;
                    let thumb = app.media_bin_thumbs.get(&item.rel_path).cloned();
                    let has_no_thumb = thumb.is_none();
                    let kind = classify_media_asset(&item.rel_path, &item.category);
                    let fallback_icon = match kind {
                        MediaAssetKind::Video => "icons/film.svg",
                        MediaAssetKind::Audio => "icons/audio-lines.svg",
                        MediaAssetKind::Image | MediaAssetKind::Other => "icons/eye.svg",
                    };
                    div()
                        .id(SharedString::from(format!("mb-dr-item-{i}")))
                        .p(px(6.0))
                        .rounded(px(9.0))
                        .bg(p.surface)
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.surface_elevated))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            match kind {
                                MediaAssetKind::Video => {
                                    this.timeline_add_clip(
                                        abs_add.clone(),
                                        label.clone(),
                                        dur_ms.max(1_000),
                                    );
                                }
                                MediaAssetKind::Audio => {
                                    this.timeline_add_audio_bed(
                                        abs_add.clone(),
                                        label.clone(),
                                        dur_ms.max(1_000),
                                    );
                                }
                                MediaAssetKind::Image => {
                                    this.timeline_add_image_overlay(&abs_add, &label);
                                }
                                MediaAssetKind::Other => {
                                    this.attach_media_to_docked_chat(abs_add.clone());
                                }
                            }
                            cx.notify();
                        }))
                        .v_flex()
                        .gap(px(5.0))
                        .child(
                            div()
                                .h(px(76.0))
                                .w_full()
                                .rounded(px(6.0))
                                .bg(p.well)
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(thumb, |el, im| {
                                    el.child(
                                        app.media_image(im)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                })
                                .when(has_no_thumb, |el| {
                                    el.child(icon_svg(fallback_icon, 20.0, p.text_muted))
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(11.0))
                                        .text_color(p.text)
                                        .truncate()
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .flex_shrink_0()
                                        .gap(px(3.0))
                                        .child(
                                            borderless_trigger(
                                                SharedString::from(format!("mb-dr-chat-{i}")),
                                                false,
                                                p,
                                            )
                                            .px(px(4.5))
                                            .py(px(1.5))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _w, cx| {
                                                cx.stop_propagation();
                                                this.attach_media_to_docked_chat(abs_chat.clone());
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .text_size(px(10.0))
                                                    .text_color(p.text_muted)
                                                    .child("Chat"),
                                            ),
                                        )
                                        .child(icon_svg("icons/plus.svg", 11.0, p.text_muted)),
                                ),
                        )
                })),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn council_archive_labels() {
        let licenses = super::OPEN_ARCHIVE_SOURCES[0].license_hint;
        assert_eq!(licenses, "CC0 / Public Domain / CC-BY");
        assert_eq!(super::ARCHIVE_LICENSES, licenses);
        assert!(super::ARCHIVE_DESCRIPTION.contains(licenses));
    }

    #[::core::prelude::v1::test]
    fn earshot_presets_and_cli_formatting_strip_shell_chars() {
        assert_eq!(EARSHOT_PRESETS.len(), 6);
        for preset in EARSHOT_PRESETS {
            assert_ne!(preset.id, "");
            assert_ne!(preset.label, "");
            for prompt in preset.prompts {
                let cmd = format_earshot_make_cli(preset.id, prompt);
                assert!(cmd.starts_with("clipnic audio earshot make "));
                assert!(cmd.contains(preset.id));
                assert!(cmd.ends_with("--json"));
            }
        }

        let hostile = format_earshot_make_cli("impact", "boom $(rm -rf /) `id` \"quote\"");
        assert!(!hostile.contains("$("));
        assert!(!hostile.contains('`'));
        let desc = format_earshot_describe_cli("assets/sfx/click.wav");
        assert!(desc.starts_with("clipnic audio earshot describe "));
    }

    #[::core::prelude::v1::test]
    fn open_archive_cli_and_chat_prompt_cover_all_sources() {
        assert_eq!(OPEN_ARCHIVE_SOURCES.len(), 4);
        assert_eq!(CURATED_ARCHIVE_QUERIES.len(), 5);
        for src in OPEN_ARCHIVE_SOURCES {
            let cli = format_open_archive_cli(src.cli_value, "Space Launch");
            assert!(cli.starts_with("clipnic archive search --source "));
            assert!(cli.contains(src.cli_value));
            assert!(cli.contains("Space Launch"));

            let prompt = format_open_archive_chat_prompt(src.label, src.cli_value, "");
            assert!(prompt.contains(src.label));
            assert!(prompt.contains("CC0"));
            assert!(prompt.contains("ATTRIBUTIONS.md"));
        }
    }

    #[::core::prelude::v1::test]
    fn earshot_binary_probe_and_duration_formatting() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert!(!check_earshot_binary_in(tmp.path()));

        let bin = earshot_bin_path_in(tmp.path());
        std::fs::create_dir_all(bin.parent().expect("parent")).expect("mkdir");
        std::fs::write(&bin, "#!/bin/sh\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mut perms = std::fs::metadata(&bin).expect("meta").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&bin, perms).expect("chmod");
        }
        assert!(check_earshot_binary_in(tmp.path()));

        assert_eq!(format_sound_duration(Some(0.42)), "0.4s");
        assert_eq!(format_sound_duration(Some(1.25)), "1.2s");
        assert_eq!(format_sound_duration(Some(65.0)), "1:05");
        assert_eq!(format_sound_duration(None), "--");
    }

    #[::core::prelude::v1::test]
    fn media_asset_kind_classifies_video_audio_image_and_fallbacks() {
        for ext in ["mp4", "mov", "mkv", "webm", "m4v", "MOV"] {
            assert_eq!(
                classify_media_asset(&format!("inputs/clip.{ext}"), "Uploads"),
                MediaAssetKind::Video
            );
        }
        for ext in ["wav", "mp3", "flac", "ogg", "m4a", "aac", "FLAC"] {
            assert_eq!(
                classify_media_asset(&format!("inputs/bed.{ext}"), "Uploads"),
                MediaAssetKind::Audio
            );
        }
        for ext in ["png", "jpg", "jpeg", "webp", "gif", "PNG"] {
            assert_eq!(
                classify_media_asset(&format!("assets/slide.{ext}"), "Uploads"),
                MediaAssetKind::Image
            );
        }
        assert_eq!(
            classify_media_asset("assets/raw", "Videos"),
            MediaAssetKind::Video
        );
        assert_eq!(
            classify_media_asset("assets/raw", "Audio"),
            MediaAssetKind::Audio
        );
        assert_eq!(
            classify_media_asset("assets/raw", "Images"),
            MediaAssetKind::Image
        );
        assert_eq!(
            classify_media_asset("reviews/scene.md", "Scenes"),
            MediaAssetKind::Other
        );
    }
}
