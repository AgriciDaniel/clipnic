//! Pure-neutral dark graphite palette and WCAG 2.2 AA light palette matching
//! Home v1.0 (`DESIGN.md`), synced into `gpui_kit::component::Theme`.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use vh_core::{AgentId, CriticStatus, LifecycleStage};

pub const UI_FONT: &str = "Inter";
pub const DISPLAY_FONT: &str = "Inter Display";
pub const MONO_FONT: &str = "JetBrains Mono";

pub const SIDEBAR_DEFAULT_WIDTH: f32 = crate::views::metrics::SIDEBAR_W;
pub const SIDEBAR_COLLAPSED_WIDTH: f32 = 58.0;
pub const SIDEBAR_MIN_WIDTH: f32 = crate::views::metrics::SIDEBAR_W_NARROW;
pub const SIDEBAR_MAX_WIDTH: f32 = 360.0;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub frame: Hsla,
    pub canvas: Hsla,
    pub sidebar: Hsla,
    pub surface: Hsla,
    pub surface_elevated: Hsla,
    pub surface_subtle: Hsla,
    pub surface_hover: Hsla,
    pub surface_active: Hsla,
    pub well: Hsla,
    pub hairline: Hsla,
    pub hairline_strong: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub primary: Hsla,
    pub primary_fg: Hsla,
    pub dot_amber: Hsla,
    pub warning_text: Hsla,
    pub dot_blue: Hsla,
    pub dot_green: Hsla,
    pub dot_rose: Hsla,
    pub link: Hsla,
}

impl Palette {
    pub fn for_mode(is_dark: bool) -> Self {
        if is_dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    /// Exact pure-neutral dark graphite palette (zero blue-slate cast, zero acid-lime).
    pub fn dark() -> Self {
        Self {
            frame: rgb(0x14_1416).into(),
            canvas: rgb(0x0c_0c0e).into(),
            sidebar: rgb(0x14_1416).into(),
            surface: rgb(0x12_1214).into(),
            surface_elevated: rgb(0x18_181b).into(),
            surface_subtle: rgb(0x15_1518).into(),
            surface_hover: rgb(0x1f_1f23).into(),
            surface_active: rgb(0x23_2328).into(),
            well: rgb(0x09_090b).into(),
            hairline: rgba(0xff_ffff0b).into(),
            hairline_strong: rgba(0xff_ffff14).into(),
            text: rgb(0xf0_f1f3).into(),
            text_secondary: rgb(0xc6_c9d1).into(),
            text_muted: rgb(0x90_939c).into(),
            primary: rgb(0xf4_f4f6).into(),
            primary_fg: rgb(0x0c_0c0e).into(),
            dot_amber: rgb(0xf5_b82e).into(),
            warning_text: rgb(0xf5_b82e).into(),
            dot_blue: rgb(0x60_9aff).into(),
            dot_green: rgb(0x34_d399).into(),
            dot_rose: rgb(0xf8_7171).into(),
            link: rgb(0x6e_a8e6).into(),
        }
    }

    /// Clean WCAG 2.2 AA high-contrast light palette.
    pub fn light() -> Self {
        Self {
            frame: rgb(0xf1_f3f6).into(),
            canvas: rgb(0xff_ffff).into(),
            sidebar: rgb(0xf1_f3f6).into(),
            surface: rgb(0xf5_f6f9).into(),
            surface_elevated: rgb(0xff_ffff).into(),
            surface_subtle: rgb(0xf4_f5f8).into(),
            surface_hover: rgb(0xe8_ebf1).into(),
            surface_active: rgb(0xdf_e4ec).into(),
            well: rgb(0xee_f0f4).into(),
            hairline: rgb(0xe2_e6ed).into(),
            hairline_strong: rgb(0xc6_ccd8).into(),
            text: rgb(0x11_1317).into(),
            text_secondary: rgb(0x40_4652).into(),
            text_muted: rgb(0x59_616f).into(),
            primary: rgb(0x14_171c).into(),
            primary_fg: rgb(0xff_ffff).into(),
            dot_amber: rgb(0x92_400e).into(),
            warning_text: rgb(0x92_400e).into(),
            dot_blue: rgb(0x1d_4ed8).into(),
            dot_green: rgb(0x04_694e).into(),
            dot_rose: rgb(0xa6_1919).into(),
            link: rgb(0x1d_4ed8).into(),
        }
    }
}

pub fn apply_studio_theme(is_dark: bool, window: Option<&mut Window>, cx: &mut App) {
    let mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, window, cx);

    let p = Palette::for_mode(is_dark);
    Theme::update(cx, |theme| {
        theme.font_family = UI_FONT.into();
        theme.font_size = px(13.5);
        theme.mono_font_family = MONO_FONT.into();
        theme.mono_font_size = px(12.5);

        theme.colors.background = p.canvas;
        theme.colors.foreground = p.text;
        theme.colors.muted = p.surface_subtle;
        theme.colors.muted_foreground = p.text_muted;
        theme.colors.border = p.hairline;
        theme.colors.input = p.hairline_strong;
        theme.colors.ring = p.hairline_strong;
        theme.colors.primary = p.primary;
        theme.colors.primary_foreground = p.primary_fg;
        theme.colors.secondary = p.surface_subtle;
        theme.colors.secondary_foreground = p.text;
        theme.colors.accent = p.surface_hover;
        theme.colors.accent_foreground = p.text;
        theme.colors.sidebar = p.sidebar;
        theme.colors.sidebar_foreground = p.text;
        theme.colors.sidebar_border = p.hairline;
        theme.colors.sidebar_accent = p.surface_active;
        theme.colors.sidebar_accent_foreground = p.text;
        theme.colors.popover = p.surface_elevated;
        theme.colors.popover_foreground = p.text;
        theme.colors.title_bar = p.frame;
        theme.colors.title_bar_border = p.hairline;
        theme.colors.danger = p.dot_rose;
        theme.colors.warning = p.warning_text;
        theme.colors.success = p.dot_green;
        theme.colors.info = p.dot_blue;
        theme.colors.link = p.link;
        theme.colors.link_hover = p.link.opacity(0.85);
        theme.colors.link_active = p.link;
    });
}

pub fn stage_dot_color(stage: LifecycleStage, p: Palette) -> Hsla {
    match stage {
        LifecycleStage::TechnicalCheck => p.dot_blue,
        LifecycleStage::EditorialReview => p.dot_amber,
        LifecycleStage::HumanAccepted | LifecycleStage::Live => p.dot_green,
        LifecycleStage::Submitted => p.link,
        _ => p.text_muted,
    }
}

pub fn critic_dot_color(status: CriticStatus, p: Palette) -> Hsla {
    match status {
        CriticStatus::Ship => p.dot_green,
        CriticStatus::Revise => p.dot_amber,
        CriticStatus::Reject => p.dot_rose,
    }
}

pub fn score_dot_color(score: u8, p: Palette) -> Hsla {
    match score {
        88..=100 => p.dot_green,
        75..=87 => p.dot_blue,
        60..=74 => p.dot_amber,
        _ => p.dot_rose,
    }
}

/// Curated editorial specialist accent colors (>= 4.5:1 on light and muted-vibrant on `#0C0C0E`).
pub fn specialist_accent_color(agent_id: &AgentId, is_dark: bool) -> Hsla {
    const PAIRS: [(u32, u32); 12] = [
        (0x8a_b4f8, 0x1d_4ed8),
        (0x7b_d3a8, 0x04_694e),
        (0xf6_c177, 0x97_4507),
        (0x6f_d6d0, 0x0f_6863),
        (0xb7_94f4, 0x6d_28d9),
        (0xf2_8b82, 0xa6_1919),
        (0x93_c5fd, 0x1d_4ed8),
        (0x86_efac, 0x14_6b32),
        (0xf0_9a_c2, 0xbe_185d),
        (0x67_e8f9, 0x0c_657b),
        (0xfd_ba74, 0xab_3509),
        (0xa5_b4fc, 0x4f_46e5),
    ];
    let hash = agent_id
        .as_str()
        .bytes()
        .fold(0u64, |acc, b| acc.wrapping_mul(31).wrapping_add(u64::from(b)));
    let (dark_hex, light_hex) = PAIRS[(hash as usize) % PAIRS.len()];
    rgb(if is_dark { dark_hex } else { light_hex }).into()
}

pub fn format_ms(ms: u64) -> String {
    let total_sec = ms / 1000;
    let mins = total_sec / 60;
    let secs = total_sec % 60;
    let hundredths = (ms % 1000) / 10;
    format!("{mins}:{secs:02}.{hundredths:02}")
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", (bytes as f64) / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::Palette;
    use gpui_kit::Hsla;

    fn linearize(channel: f32) -> f64 {
        let c = f64::from(channel.clamp(0.0, 1.0));
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn relative_luminance(color: Hsla) -> f64 {
        let rgba = color.to_rgb();
        0.2126 * linearize(rgba.r) + 0.7152 * linearize(rgba.g) + 0.0722 * linearize(rgba.b)
    }

    fn contrast_ratio(fg: Hsla, bg: Hsla) -> f64 {
        let l1 = relative_luminance(fg);
        let l2 = relative_luminance(bg);
        let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn dark_and_light_palettes_meet_wcag_aa_contrast() {
        let dark = Palette::dark();
        let light = Palette::light();
        for p in [light, dark] {
            for fg in [p.text_muted, p.dot_amber, p.dot_rose, p.dot_blue, p.dot_green, p.link] {
                assert!(contrast_ratio(fg, p.surface_active) >= 4.5, "{fg:?}");
            }
        }

        assert!(contrast_ratio(dark.text, dark.canvas) >= 12.0);
        assert!(contrast_ratio(dark.text_secondary, dark.canvas) >= 9.0);
        assert!(contrast_ratio(dark.text_muted, dark.surface) >= 4.5);
        assert!(contrast_ratio(dark.warning_text, dark.surface_subtle) >= 4.5);

        assert!(contrast_ratio(light.text, light.surface) >= 12.0);
        assert!(contrast_ratio(light.text_secondary, light.surface) >= 7.0);
        assert!(contrast_ratio(light.text_muted, light.surface) >= 4.5);
        assert!(contrast_ratio(light.warning_text, light.surface_subtle) >= 4.5);
    }
}
