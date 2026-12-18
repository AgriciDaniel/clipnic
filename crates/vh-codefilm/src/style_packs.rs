//! Editorial style packs (6 light/dark palettes with typography, caption settings, and
//! spring physics) and the 36-entry typed editorial component catalog across `primitive`,
//! `proof`, `scene`, `motion`, and `caption` categories.

use serde::{Deserialize, Serialize};

/// Palette color tokens for an editorial style pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StylePaletteTokens {
    pub canvas: String,
    pub surface: String,
    pub ink: String,
    pub muted: String,
    pub accent: String,
    pub secondary: String,
}

/// Typography family tokens for display, body, and monospaced technical text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleTypographyTokens {
    pub display: String,
    pub body: String,
    pub mono: String,
}

/// Caption styling defaults bound to an editorial style pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleCaptionTokens {
    pub font_size: u32,
    pub line_height: f32,
    pub max_chars_per_line: usize,
    pub active_color: String,
}

/// Spring physics and cut rhythm cadence tokens for deterministic motion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleSpringPhysics {
    pub damping: f32,
    pub stiffness: f32,
    pub mass: f32,
    pub cut_rhythm_frames: Vec<u32>,
}

/// Huashu Best One creative-rail pairing metadata attached to an editorial `StylePack`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HuashuRailPairing {
    pub motion_template: String,
    pub art_style_id: String,
    pub art_theme: String,
    pub art_finish: String,
    pub design_specimen: String,
}

/// Complete visual and motion style pack for Clipnic code-films and overlays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StylePack {
    pub id: String,
    pub name: String,
    pub appearance: String,
    pub family: String,
    pub palette: StylePaletteTokens,
    pub typography: StyleTypographyTokens,
    pub captions: StyleCaptionTokens,
    pub spring: StyleSpringPhysics,
    #[serde(default)]
    pub huashu_pairing: HuashuRailPairing,
}

fn default_typography() -> StyleTypographyTokens {
    StyleTypographyTokens {
        display: "Inter Tight, Inter, sans-serif".to_owned(),
        body: "Inter, sans-serif".to_owned(),
        mono: "IBM Plex Mono, monospace".to_owned(),
    }
}

fn default_spring() -> StyleSpringPhysics {
    StyleSpringPhysics {
        damping: 22.0,
        stiffness: 115.0,
        mass: 0.9,
        cut_rhythm_frames: vec![24, 36, 54, 72],
    }
}

/// Returns all 6 editorial style packs (`Porcelain Coral`, `Porcelain Sage`, `Porcelain Rose`,
/// `Graphite Coral`, `Graphite Mint`, `Graphite Rose`).
pub fn editorial_style_packs() -> Vec<StylePack> {
    let typography = default_typography();
    let spring = default_spring();
    vec![
        StylePack {
            id: "porcelain-coral".to_owned(),
            name: "Porcelain Coral".to_owned(),
            appearance: "light".to_owned(),
            family: "coral".to_owned(),
            palette: StylePaletteTokens {
                canvas: "#F5F0E6".to_owned(),
                surface: "#FFFCF5".to_owned(),
                ink: "#1D1B18".to_owned(),
                muted: "#786F64".to_owned(),
                accent: "#F06450".to_owned(),
                secondary: "#75806E".to_owned(),
            },
            typography: typography.clone(),
            captions: StyleCaptionTokens {
                font_size: 64,
                line_height: 1.02,
                max_chars_per_line: 22,
                active_color: "#F06450".to_owned(),
            },
            spring: spring.clone(),
            huashu_pairing: HuashuRailPairing {
                motion_template: "keynote-ui".to_owned(),
                art_style_id: "08_impressionism".to_owned(),
                art_theme: "paper".to_owned(),
                art_finish: "editorial-warm".to_owned(),
                design_specimen: "ppt/01-neo-swiss-billboard".to_owned(),
            },
        },
        StylePack {
            id: "porcelain-sage".to_owned(),
            name: "Porcelain Sage".to_owned(),
            appearance: "light".to_owned(),
            family: "mint".to_owned(),
            palette: StylePaletteTokens {
                canvas: "#EFF1EA".to_owned(),
                surface: "#FBFCF7".to_owned(),
                ink: "#19201B".to_owned(),
                muted: "#69736B".to_owned(),
                accent: "#4F8F70".to_owned(),
                secondary: "#B06F58".to_owned(),
            },
            typography: typography.clone(),
            captions: StyleCaptionTokens {
                font_size: 64,
                line_height: 1.02,
                max_chars_per_line: 22,
                active_color: "#4F8F70".to_owned(),
            },
            spring: spring.clone(),
            huashu_pairing: HuashuRailPairing {
                motion_template: "vox-collage".to_owned(),
                art_style_id: "17_ink".to_owned(),
                art_theme: "wood".to_owned(),
                art_finish: "watercolor-grain".to_owned(),
                design_specimen: "east/01-lu-jingren-bookcraft".to_owned(),
            },
        },
        StylePack {
            id: "porcelain-rose".to_owned(),
            name: "Porcelain Rose".to_owned(),
            appearance: "light".to_owned(),
            family: "rose".to_owned(),
            palette: StylePaletteTokens {
                canvas: "#F3EDEF".to_owned(),
                surface: "#FFF9FB".to_owned(),
                ink: "#241D21".to_owned(),
                muted: "#7E6E75".to_owned(),
                accent: "#C85D82".to_owned(),
                secondary: "#75836E".to_owned(),
            },
            typography: typography.clone(),
            captions: StyleCaptionTokens {
                font_size: 64,
                line_height: 1.02,
                max_chars_per_line: 22,
                active_color: "#C85D82".to_owned(),
            },
            spring: spring.clone(),
            huashu_pairing: HuashuRailPairing {
                motion_template: "kinetic-type".to_owned(),
                art_style_id: "30_matisse".to_owned(),
                art_theme: "poster".to_owned(),
                art_finish: "cutout-matte".to_owned(),
                design_specimen: "ppt/06-playful-collins-editorial".to_owned(),
            },
        },
        StylePack {
            id: "graphite-coral".to_owned(),
            name: "Graphite Coral".to_owned(),
            appearance: "dark".to_owned(),
            family: "coral".to_owned(),
            palette: StylePaletteTokens {
                canvas: "#242321".to_owned(),
                surface: "#302E2B".to_owned(),
                ink: "#F7F2E9".to_owned(),
                muted: "#B8B0A5".to_owned(),
                accent: "#FF725E".to_owned(),
                secondary: "#9BAC93".to_owned(),
            },
            typography: typography.clone(),
            captions: StyleCaptionTokens {
                font_size: 64,
                line_height: 1.02,
                max_chars_per_line: 22,
                active_color: "#FF725E".to_owned(),
            },
            spring: spring.clone(),
            huashu_pairing: HuashuRailPairing {
                motion_template: "finance-chart".to_owned(),
                art_style_id: "24_hopper".to_owned(),
                art_theme: "ink".to_owned(),
                art_finish: "chiaroscuro-film".to_owned(),
                design_specimen: "ppt/02-black-big-number-stage".to_owned(),
            },
        },
        StylePack {
            id: "graphite-mint".to_owned(),
            name: "Graphite Mint".to_owned(),
            appearance: "dark".to_owned(),
            family: "mint".to_owned(),
            palette: StylePaletteTokens {
                canvas: "#222522".to_owned(),
                surface: "#2E332F".to_owned(),
                ink: "#F3F5EF".to_owned(),
                muted: "#ACB5AD".to_owned(),
                accent: "#8AD5AA".to_owned(),
                secondary: "#E0B66B".to_owned(),
            },
            typography: typography.clone(),
            captions: StyleCaptionTokens {
                font_size: 64,
                line_height: 1.02,
                max_chars_per_line: 22,
                active_color: "#8AD5AA".to_owned(),
            },
            spring: spring.clone(),
            huashu_pairing: HuashuRailPairing {
                motion_template: "math-3b1b".to_owned(),
                art_style_id: "12_bauhaus".to_owned(),
                art_theme: "chalk".to_owned(),
                art_finish: "swiss-draft".to_owned(),
                design_specimen: "ppt/10-dark-hairline-terminal".to_owned(),
            },
        },
        StylePack {
            id: "graphite-rose".to_owned(),
            name: "Graphite Rose".to_owned(),
            appearance: "dark".to_owned(),
            family: "rose".to_owned(),
            palette: StylePaletteTokens {
                canvas: "#262225".to_owned(),
                surface: "#332D31".to_owned(),
                ink: "#F8F1F5".to_owned(),
                muted: "#BEB1B9".to_owned(),
                accent: "#F27EB0".to_owned(),
                secondary: "#91B99D".to_owned(),
            },
            typography,
            captions: StyleCaptionTokens {
                font_size: 64,
                line_height: 1.02,
                max_chars_per_line: 22,
                active_color: "#F27EB0".to_owned(),
            },
            spring,
            huashu_pairing: HuashuRailPairing {
                motion_template: "kurzgesagt".to_owned(),
                art_style_id: "26_vaporwave".to_owned(),
                art_theme: "navy".to_owned(),
                art_finish: "neon-crt".to_owned(),
                design_specimen: "web/08-cinematic-sound-viz".to_owned(),
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_style_packs_include_huashu_rail_pairings() {
        let packs = editorial_style_packs();
        assert_eq!(packs.len(), 6);
        for pack in packs {
            assert!(
                !pack.huashu_pairing.motion_template.is_empty(),
                "missing motion_template on {}",
                pack.id
            );
            assert!(
                !pack.huashu_pairing.art_style_id.is_empty(),
                "missing art_style_id on {}",
                pack.id
            );
            assert!(
                !pack.huashu_pairing.art_theme.is_empty(),
                "missing art_theme on {}",
                pack.id
            );
            assert!(
                !pack.huashu_pairing.art_finish.is_empty(),
                "missing art_finish on {}",
                pack.id
            );
            assert!(
                !pack.huashu_pairing.design_specimen.is_empty(),
                "missing design_specimen on {}",
                pack.id
            );
        }
    }
}
