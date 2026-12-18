use gpui_kit::component::Icon;
use gpui_kit::*;
use std::borrow::Cow;

/// Composite asset source serving bundled monochrome engine SVG icons
/// alongside `gpui_kit::assets::AllAssets` (Lucide icon catalog).
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "icons/brand-claude.svg" => Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/brand-claude.svg"
            )))),
            "icons/brand-codex.svg" => Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/brand-codex.svg"
            )))),
            "icons/brand-antigravity.svg" => Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/brand-antigravity.svg"
            )))),
            "icons/video-brand.svg" => Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/video-brand.svg"
            )))),
            _ => gpui_kit::assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = gpui_kit::assets::AllAssets.list(path)?;
        if path.is_empty() || path.starts_with("icons") {
            for extra in [
                "icons/brand-claude.svg",
                "icons/brand-codex.svg",
                "icons/brand-antigravity.svg",
                "icons/video-brand.svg",
            ] {
                items.push(extra.into());
            }
        }
        Ok(items)
    }
}

pub fn icon_svg(path: &'static str, size_px: f32, color: Hsla) -> Icon {
    Icon::empty()
        .path(path)
        .size(px(size_px))
        .text_color(color)
}

pub fn engine_icon_path(engine: vh_core::EngineKind) -> &'static str {
    match engine {
        vh_core::EngineKind::Claude => "icons/brand-claude.svg",
        vh_core::EngineKind::Codex => "icons/brand-codex.svg",
        vh_core::EngineKind::Agy => "icons/brand-antigravity.svg",
    }
}

#[cfg(test)]
mod tests {
    use super::AppAssets;
    use gpui_kit::AssetSource as _;

    #[test]
    fn all_studio_shell_icons_resolve_non_empty() {
        let assets = AppAssets;
        let required = [
            "icons/brand-claude.svg",
            "icons/brand-codex.svg",
            "icons/brand-antigravity.svg",
            "icons/video-brand.svg",
            "icons/plus.svg",
            "icons/search.svg",
            "icons/panel-left.svg",
            "icons/settings.svg",
            "icons/sun.svg",
            "icons/moon.svg",
            "icons/arrow-up.svg",
            "icons/x.svg",
            "icons/chevron-down.svg",
            "icons/chevron-right.svg",
            "icons/folder.svg",
            "icons/film.svg",
            "icons/message-square.svg",
            "icons/book-open.svg",
            "icons/columns-2.svg",
            "icons/sparkles.svg",
            "icons/copy.svg",
            "icons/pencil.svg",
            "icons/pin.svg",
            "icons/archive.svg",
            "icons/git-branch.svg",
            "icons/check.svg",
            "icons/paperclip.svg",
            "icons/at-sign.svg",
            "icons/slash.svg",
            "icons/download.svg",
            "icons/shield.svg",
            "icons/eye.svg",
            "icons/trash.svg",
            "icons/ellipsis-vertical.svg",
            "icons/sliders-horizontal.svg",
            "icons/code.svg",
            "icons/zap.svg",
            "icons/file-text.svg",
            "icons/play.svg",
            "icons/pause.svg",
            "icons/skip-back.svg",
            "icons/skip-forward.svg",
            "icons/volume-1.svg",
            "icons/volume-2.svg",
            "icons/volume-x.svg",
            "icons/repeat.svg",
            "icons/maximize-2.svg",
            "icons/minimize-2.svg",
            "icons/scissors.svg",
            "icons/undo-2.svg",
            "icons/redo-2.svg",
            "icons/lock.svg",
            "icons/zoom-in.svg",
            "icons/zoom-out.svg",
            "icons/music.svg",
            "icons/audio-lines.svg",
            "icons/globe.svg",
            "icons/chevron-left.svg",
            "icons/chevron-right.svg",
            "icons/move-horizontal.svg",
        ];
        for path in required {
            let loaded = assets
                .load(path)
                .unwrap_or_else(|e| panic!("failed loading {path}: {e}"))
                .unwrap_or_else(|| panic!("missing icon asset: {path}"));
            assert!(!loaded.is_empty(), "empty icon asset: {path}");
        }
    }
}
