//! Embedded asset source: serves the full gpui-component / gpui-kit-assets SVG icon catalog
//! (`icons/<name>.svg`, Lucide ISC License + Feather MIT License; see `assets/LICENSE-Lucide.txt`).
use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        // AllAssets returns Err on miss; convert misses to Ok(None) so callers (including gpui-component's
        // debug missing-icon check) see a clean absence rather than an I/O failure.
        match gpui_kit_assets::AllAssets.load(path) {
            Ok(data) => Ok(data),
            Err(_) => Ok(None),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit_assets::AllAssets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::Assets;
    use gpui::AssetSource;
    use gpui_component::{IconName, IconNamed as _};

    fn assert_svg(path: &str) {
        let bytes = Assets
            .load(path)
            .unwrap_or_else(|e| panic!("load({path}) errored: {e}"))
            .unwrap_or_else(|| panic!("asset missing: {path}"));
        let text = std::str::from_utf8(&bytes).expect("SVG must be UTF-8");
        assert!(text.contains("<svg"), "{path} did not contain <svg");
    }

    #[test]
    fn serves_panel_lib_and_gpui_component_icons() {
        // Panel-lib's own dock/widget icons.
        for path in [
            "icons/check.svg",
            "icons/close.svg",
            "icons/circle-x.svg",
            "icons/chevron-down.svg",
            "icons/chevron-up.svg",
            "icons/chevron-right.svg",
            "icons/chevron-left.svg",
            "icons/minus.svg",
            "icons/plus.svg",
            "icons/ellipsis.svg",
            "icons/external-link.svg",
            "icons/maximize.svg",
            "icons/minimize.svg",
            "icons/panel-left.svg",
            "icons/panel-right.svg",
            "icons/panel-bottom.svg",
            "icons/panel-left-open.svg",
            "icons/panel-right-open.svg",
            "icons/panel-bottom-open.svg",
            "icons/resize-corner.svg",
            "icons/search.svg",
        ] {
            assert_svg(path);
        }

        // gpui_component::IconName icons used by native views (e.g. Docs, Format, Replace).
        for icon in [
            IconName::BookOpen,
            IconName::FileText,
            IconName::Settings2,
            IconName::Copy,
            IconName::Replace,
            IconName::SquareTerminal,
            IconName::Undo2,
            IconName::Redo2,
        ] {
            assert_svg(&icon.path());
        }

        // Extended Lucide catalog via gpui_kit_assets::IconName (e.g. Wrap, Format).
        for icon in [
            gpui_kit_assets::IconName::TextWrap,
            gpui_kit_assets::IconName::WandSparkles,
            gpui_kit_assets::IconName::Code,
        ] {
            assert_svg(&icon.path());
        }

        assert!(Assets.load("").unwrap().is_none());
        assert!(Assets.load("icons/does-not-exist-xyz.svg").unwrap().is_none());
        assert!(Assets.list("icons/").unwrap().len() >= 100);
    }
}
