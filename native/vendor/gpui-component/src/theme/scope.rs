//! An element that renders its child under a different [Theme]: the global theme is swapped in for each phase of
//! the child (layout, prepaint, paint), because components read it then, not when the element tree is built.
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels,
    Window,
};

use super::Theme;

pub struct ScopedTheme {
    child: AnyElement,
    theme: Theme,
}

impl ScopedTheme {
    pub fn new(child: impl IntoElement, theme: Theme) -> Self {
        Self { child: child.into_any_element(), theme }
    }

    fn with<R>(&mut self, cx: &mut App, f: impl FnOnce(&mut AnyElement, &mut App) -> R) -> R {
        std::mem::swap(Theme::global_mut(cx), &mut self.theme);
        let r = f(&mut self.child, cx);
        std::mem::swap(Theme::global_mut(cx), &mut self.theme);
        r
    }
}

impl IntoElement for ScopedTheme {
    type Element = Self;
    fn into_element(self) -> Self {
        self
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
