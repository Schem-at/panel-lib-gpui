//! Docking: user panels as gpui-component dock panels (tab groups, splits, resizable side docks), plus
//! the transparent "game" panel that fills the dock's center so Minecraft shows through. Dropping a
//! dragged tab on the game area floats it; a docked panel's toolbar has a float button too.
use crate::{
    model::{Events, UiModel},
    protocol::PanelSpec,
    style::*,
    widgets::{Ctx, render_nodes},
};
use gpui::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Pixels,
    Point, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, canvas, div, px,
    prelude::FluentBuilder as _,
};
use gpui_component::{
    IconName,
    button::Button,
    dock::{BasePanel, DragPanel, Panel, PanelControl, PanelEvent, PanelId},
};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc};

/// (panel id, drop position) requests to float a docked panel; consumed by the overlay.
pub type FloatQueue = Rc<RefCell<Vec<(String, Option<Point<Pixels>>)>>>;
/// Dock panel ids (the panel entity's id) of the user panels, so a dropped tab can be named.
pub type PanelIds = Rc<RefCell<HashMap<PanelId, String>>>;

pub struct DockPanel {
    pub id: String,
    model: Entity<UiModel>,
    events: Events,
    spec: Option<PanelSpec>,
    accent: gpui::Hsla,
    clean_title: SharedString,
    cached_theme: Option<gpui_component::Theme>,
    focus: FocusHandle,
    float_req: FloatQueue,
    _obs: Subscription,
}

fn clean_panel_title(id: &str, spec: Option<&PanelSpec>) -> SharedString {
    match spec {
        Some(p) => p
            .title
            .chars()
            .filter(|c| !('\u{e000}'..='\u{f8ff}').contains(c))
            .collect::<String>()
            .trim()
            .to_string()
            .into(),
        None => id.to_string().into(),
    }
}

impl DockPanel {
    pub fn new(
        id: String,
        model: Entity<UiModel>,
        spec: Option<PanelSpec>,
        accent: gpui::Hsla,
        float_req: FloatQueue,
        cx: &mut Context<Self>,
    ) -> Self {
        let _obs = cx.observe(&model, |_, _, cx| cx.notify());
        let events = model.read(cx).events.clone();
        let clean_title = clean_panel_title(&id, spec.as_ref());
        let cached_theme = spec
            .as_ref()
            .and_then(|s| s.theme.as_ref())
            .map(|t| crate::theme_scope::theme_for(&crate::style::Palette::from_spec(t, accent), cx));
        Self { id, model, events, spec, accent, clean_title, cached_theme, focus: cx.focus_handle(), float_req, _obs }
    }

    /// Update this panel's snapshot from the latest tree; only notifies GPUI if this panel actually changed.
    /// Returns `(changed, chrome_changed)` where `chrome_changed` means the tab title or group theme changed.
    pub fn sync_spec(&mut self, spec: Option<&PanelSpec>, accent: gpui::Hsla, cx: &mut Context<Self>) -> (bool, bool) {
        if self.spec.as_ref() == spec && self.accent == accent {
            return (false, false);
        }
        let title_changed = self.spec.as_ref().map(|s| s.title.as_str()) != spec.map(|s| s.title.as_str());
        let old_theme = self.spec.as_ref().and_then(|s| s.theme.as_ref());
        let new_theme = spec.and_then(|s| s.theme.as_ref());
        let theme_changed = old_theme != new_theme || (new_theme.is_some() && self.accent != accent);
        if title_changed {
            self.clean_title = clean_panel_title(&self.id, spec);
        }
        if theme_changed {
            self.cached_theme =
                new_theme.map(|t| crate::theme_scope::theme_for(&crate::style::Palette::from_spec(t, accent), cx));
        }
        self.spec = spec.cloned();
        self.accent = accent;
        cx.notify();
        (true, title_changed || theme_changed)
    }

    fn title_text(&self) -> SharedString {
        self.clean_title.clone()
    }
}

impl EventEmitter<PanelEvent> for DockPanel {}
impl Focusable for DockPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for DockPanel {
    fn panel_name(&self) -> &'static str {
        "panellib.panel"
    }
}

impl Panel for DockPanel {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(self.title_text())
    }
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title_text()
    }
    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        Some(PanelControl::Menu)
    }
    fn inner_padding(&self, _: &App) -> bool {
        false
    }
    fn toolbar_buttons(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<Vec<Button>> {
        let (q, id) = (self.float_req.clone(), self.id.clone());
        Some(vec![
            Button::new(SharedString::from(format!("float:{}", self.id)))
                .icon(IconName::ExternalLink)
                .tooltip("Float")
                .on_click(move |_, window, _| {
                    q.borrow_mut().push((id.clone(), None));
                    window.refresh();
                }),
        ])
    }
    /// The owning mod's theme also styles the tab group while this panel is the active tab.
    fn theme(&self, _: &App) -> Option<gpui_component::Theme> {
        self.cached_theme.clone()
    }
}

impl Render for DockPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = self.accent;
        let pal = self.spec.as_ref().and_then(|p| p.theme.as_ref()).map(|t| crate::style::Palette::from_spec(t, accent));
        // A scroll without a height (widgets::fills) needs a definite body height to take the rest of the dock.
        let fill = self.spec.as_ref().is_some_and(|p| crate::widgets::fills(&p.body));
        let build = |window: &mut Window, cx: &mut Context<Self>| {
            let accent = pal.map_or(accent, |p| p.accent);
            let body = self
                .spec
                .as_ref()
                .map(|p| {
                    let ctx = Ctx { model: self.model.clone(), events: self.events.clone(), panel: p.id.clone(), accent };
                    render_nodes(&p.body, &ctx, window, cx)
                })
                .unwrap_or_default();
            let pal = current();
            div()
                .size_full()
                .relative()
                .occlude()
                .bg(surface())
                .text_color(text())
                .font_family(pal.font)
                .text_size(px(13.))
                .when(pal.dots, |d| d.child(crate::charts::dot_grid(text().opacity(0.09), 18.)))
                .child(
                    div()
                        .id(SharedString::from(format!("dock-body:{}", self.id)))
                        .size_full()
                        .overflow_y_scroll()
                        .child(div().p(px(10.)).flex().flex_col().gap(px(8.)).when(fill, |d| d.h_full()).children(body)),
                )
                .into_any_element()
        };
        // TabGroupSkin::render_active_panel already wraps DockPanel in ScopedTheme using Panel::theme(),
        // so only our thread-local palette scope is needed here.
        match pal {
            Some(p) => crate::style::scoped(p, || build(window, cx)),
            None => build(window, cx),
        }
    }
}

/// Center of the dock: paints nothing, records its bounds (the pass-through region), accepts tab drops.
pub struct GamePanel {
    focus: FocusHandle,
    pub bounds: Rc<Cell<Bounds<Pixels>>>,
    float_req: FloatQueue,
    ids: PanelIds,
    accent: Rc<Cell<gpui::Hsla>>,
}

impl GamePanel {
    pub fn new(bounds: Rc<Cell<Bounds<Pixels>>>, float_req: FloatQueue, ids: PanelIds, accent: Rc<Cell<gpui::Hsla>>, cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle(), bounds, float_req, ids, accent }
    }
}

impl EventEmitter<PanelEvent> for GamePanel {}
impl Focusable for GamePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for GamePanel {
    fn panel_name(&self) -> &'static str {
        "panellib.game"
    }
    fn closable(&self, _: &App) -> bool {
        false
    }
    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for GamePanel {
    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }
    /// The game shows through.
    fn transparent(&self, _: &App) -> bool {
        true
    }
    fn title_bar(&self, _: &App) -> bool {
        false
    }
    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl Render for GamePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let b = self.bounds.clone();
        let q = self.float_req.clone();
        let ids = self.ids.clone();
        let accent = self.accent.get();
        div()
            .id("game-area")
            .size_full()
            .relative()
            .drag_over::<DragPanel>(move |s, _, _, _| s.bg(accent.opacity(0.10)).border_2().border_color(accent.opacity(0.7)))
            .on_drop(move |drag: &DragPanel, window, _| {
                if let Some(id) = ids.borrow().get(&drag.panel()).cloned() {
                    q.borrow_mut().push((id, Some(window.mouse_position())));
                    window.refresh();
                }
            })
            .child(canvas(move |bounds, _, _| b.set(bounds), |_, _, _, _| {}).absolute().size_full())
    }
}
