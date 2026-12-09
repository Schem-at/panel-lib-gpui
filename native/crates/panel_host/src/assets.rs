//! Embedded asset source: serves sources added by an extended host via [add_source] first, then falls back
//! to the full gpui-component / gpui-kit-assets SVG icon catalog (`icons/<name>.svg`, Lucide ISC License +
//! Feather MIT License; see `assets/LICENSE-Lucide.txt`).
use gpui::{AssetSource, Result, SharedString};
use std::{borrow::Cow, collections::HashSet, sync::RwLock};

static EXTRA: RwLock<Vec<Box<dyn AssetSource>>> = RwLock::new(Vec::new());

/// Register an additional [AssetSource] (e.g. an extended host's own icons such as
/// `flow_editor_ui::icons::StudioAssets`). Call from the extended host's `JNI_OnLoad` before
/// `panel_host::jni_api::on_load` (safe to call afterwards too). Added sources are queried in
/// registration order before the built-in gpui-component / Lucide catalog.
pub fn add_source(source: impl AssetSource) {
    EXTRA.write().unwrap_or_else(|e| e.into_inner()).push(Box::new(source));
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        {
            let sources = EXTRA.read().unwrap_or_else(|e| e.into_inner());
            for src in sources.iter() {
                if let Ok(Some(data)) = src.load(path) {
                    return Ok(Some(data));
                }
            }
        }
        // AllAssets returns Err on miss; convert misses to Ok(None) so callers (including gpui-component's
        // debug missing-icon check) see a clean absence rather than an I/O failure.
        match gpui_kit_assets::AllAssets.load(path) {
            Ok(data) => Ok(data),
            Err(_) => Ok(None),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        {
            let sources = EXTRA.read().unwrap_or_else(|e| e.into_inner());
            for src in sources.iter() {
                if let Ok(items) = src.list(path) {
                    for item in items {
                        if seen.insert(item.clone()) {
                            out.push(item);
                        }
                    }
                }
            }
        }
        if let Ok(items) = gpui_kit_assets::AllAssets.list(path) {
            for item in items {
                if seen.insert(item.clone()) {
                    out.push(item);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{Assets, add_source};
    use gpui::{AssetSource, Result, SharedString};
    use gpui_component::{IconName, IconNamed as _};
    use std::borrow::Cow;

    fn assert_svg(path: &str) {
        let bytes = Assets
            .load(path)
            .unwrap_or_else(|e| panic!("load({path}) errored: {e}"))
            .unwrap_or_else(|| panic!("asset missing: {path}"));
        let text = std::str::from_utf8(&bytes).expect("SVG must be UTF-8");
        assert!(text.contains("<svg"), "{path} did not contain <svg");
    }

    struct DummyStudioAssets;
    impl AssetSource for DummyStudioAssets {
        fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
            if path == "studio/wand.svg" {
                Ok(Some(Cow::Borrowed(br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#)))
            } else {
                // Simulate rust-embed / gpui-kit-assets sources that return Err on miss.
                Err(anyhow::anyhow!("not found: {path}"))
            }
        }
        fn list(&self, path: &str) -> Result<Vec<SharedString>> {
            let p = "studio/wand.svg";
            Ok(if p.starts_with(path) { vec![SharedString::from(p)] } else { vec![] })
        }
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

    #[test]
    fn added_sources_are_queried_and_merged() {
        add_source(DummyStudioAssets);
        assert_svg("studio/wand.svg");
        assert_svg(&IconName::BookOpen.path());
        assert!(Assets.load("studio/missing.svg").unwrap().is_none());
        let studio = Assets.list("studio/").unwrap();
        assert!(studio.iter().any(|p| p.as_ref() == "studio/wand.svg"));
        let all = Assets.list("").unwrap();
        assert!(all.iter().any(|p| p.as_ref() == "studio/wand.svg"));
        assert!(all.iter().any(|p| p.as_ref() == "icons/book-open.svg"));
    }
}
