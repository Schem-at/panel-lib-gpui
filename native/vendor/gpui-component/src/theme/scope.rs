//! An element that renders its child under a different [Theme]: the global theme is swapped in for each phase of
//! the child (layout, prepaint, paint), because components read it then, not when the element tree is built.
//! panel-lib-gpui addition. gpui-base components read their own projection of the theme (gpui_base::Theme), so
//! that global is swapped too.
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels,
    Window,
};

use super::Theme;

pub struct ScopedTheme {
    child: AnyElement,
    theme: Theme,
    base: gpui_base::Theme,
}

impl ScopedTheme {
    pub fn new(child: impl IntoElement, theme: Theme) -> Self {
        let base = theme.base_theme();
        Self { child: child.into_any_element(), theme, base }
    }

    /// Build the child under `theme` too (components also read the theme while the element tree is built).
    pub fn build(theme: Theme, window: &mut Window, cx: &mut App, f: impl FnOnce(&mut Window, &mut App) -> AnyElement) -> Self {
        let base = theme.base_theme();
        let mut s = Self { child: gpui::Empty.into_any_element(), theme, base };
        s.child = s.with(cx, |_, cx| f(window, cx));
        s
    }

    fn with<R>(&mut self, cx: &mut App, f: impl FnOnce(&mut AnyElement, &mut App) -> R) -> R {
        std::mem::swap(Theme::global_mut(cx), &mut self.theme);
        std::mem::swap(gpui_base::Theme::global_mut(cx), &mut self.base);
        let r = f(&mut self.child, cx);
        std::mem::swap(gpui_base::Theme::global_mut(cx), &mut self.base);
        std::mem::swap(Theme::global_mut(cx), &mut self.theme);
        r
    }
}

impl Element for ScopedTheme {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.with(cx, |c, cx| c.request_layout(window, cx)), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.with(cx, |c, cx| {
            c.prepaint(window, cx);
        });
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.with(cx, |c, cx| c.paint(window, cx));
    }
}
