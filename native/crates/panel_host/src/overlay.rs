//! The overlay root view: toolbar with per-mod menus, a DockArea whose center is the (transparent,
//! pass-through) game, floating panels on top, dock guides while dragging a floating panel, and the
//! confirm modal. Placement of each panel (float / left / right / bottom) is owned here; Kotlin only
//! says which panels are open and where they start.
use crate::{
    dock::{DockPanel, FloatQueue, GamePanel, PanelIds},
    model::UiModel,
    protocol::{Command, MenuSpec, ModalSpec, PanelSpec, UiEvent, UiTree},
    style::*,
    widgets::{Ctx, render_nodes},
};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, DispatchPhase, Element, ElementId, Entity, FocusHandle,
    FontWeight, GlobalElementId, Hsla, InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, WeakFocusHandle, Window, canvas, deferred, div, hsla, point,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    dock::{DockArea, DockEvent, DockLayout, DockPlacement, DockSkin, PaneRef, PanelId, panel_handle},
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

/// Render-thread phase timings collected during one gpui `Window::draw` pass.
#[derive(Default, Clone, Copy, Debug)]
pub struct DrawStats {
    pub overlay_render: Duration,
    pub req_layout: Duration,
    pub taffy: Duration,
    pub prepaint: Duration,
    pub paint: Duration,
    pub chart_paths: Duration,
}

thread_local! {
    static DRAW_STATS: Cell<DrawStats> = Cell::new(DrawStats::default());
    static REQ_LAYOUT_END: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub fn reset_draw_stats() {
    DRAW_STATS.with(|s| s.set(DrawStats::default()));
    REQ_LAYOUT_END.with(|t| t.set(None));
}

pub fn take_draw_stats() -> DrawStats {
    DRAW_STATS.with(|s| s.take())
}

pub fn record_chart_path(dur: Duration) {
    DRAW_STATS.with(|s| {
        let mut cur = s.get();
        cur.chart_paths += dur;
        s.set(cur);
    });
}

/// Transparent wrapper around the overlay's root element that times gpui's layout/prepaint/paint phases.
struct MeasureElement {
    child: AnyElement,
}

impl Element for MeasureElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let t0 = Instant::now();
        let layout_id = self.child.request_layout(window, cx);
        let now = Instant::now();
        DRAW_STATS.with(|s| {
            let mut cur = s.get();
            cur.req_layout += now - t0;
            s.set(cur);
        });
        REQ_LAYOUT_END.with(|t| t.set(Some(now)));
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let t0 = Instant::now();
        if let Some(end) = REQ_LAYOUT_END.with(|t| t.take()) {
            DRAW_STATS.with(|s| {
                let mut cur = s.get();
                cur.taffy += t0.saturating_duration_since(end);
                s.set(cur);
            });
        }
        self.child.prepaint(window, cx);
        DRAW_STATS.with(|s| {
            let mut cur = s.get();
            cur.prepaint += t0.elapsed();
            s.set(cur);
        });
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let t0 = Instant::now();
        self.child.paint(window, cx);
        DRAW_STATS.with(|s| {
            let mut cur = s.get();
            cur.paint += t0.elapsed();
            s.set(cur);
        });
    }
}

pub const TOOLBAR_H: f32 = 30.;
const GUIDE_EDGE: f32 = 56.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Float,
    Left,
    Right,
    Bottom,
}

impl Place {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "float" => Self::Float,
            "left" => Self::Left,
            "right" => Self::Right,
            "bottom" => Self::Bottom,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Float => "float",
            Self::Left => "left",
            Self::Right => "right",
            Self::Bottom => "bottom",
        }
    }
    fn dock(self) -> Option<DockPlacement> {
        match self {
            Self::Float => None,
            Self::Left => Some(DockPlacement::Left),
            Self::Right => Some(DockPlacement::Right),
            Self::Bottom => Some(DockPlacement::Bottom),
        }
    }
    fn from_dock(p: DockPlacement) -> Self {
        match p {
            DockPlacement::Left => Self::Left,
            DockPlacement::Right => Self::Right,
            DockPlacement::Bottom => Self::Bottom,
            DockPlacement::Center => Self::Float,
        }
    }
}

const SIDES: [DockPlacement; 3] = [DockPlacement::Left, DockPlacement::Right, DockPlacement::Bottom];

pub struct Overlay {
    pub model: Entity<UiModel>,
    pub dock_area: Entity<DockArea>,
    pub game_bounds: Rc<Cell<Bounds<Pixels>>>,
    accent_cell: Rc<Cell<Hsla>>,
    float_req: FloatQueue,
    panel_ids: PanelIds,
    panels: HashMap<String, Entity<DockPanel>>,
    pub placement: HashMap<String, Place>,
    /// Where a panel was last, so re-opening it restores that.
    last_place: HashMap<String, Place>,
    pending_import: HashMap<String, Place>,
    pub positions: HashMap<String, Point<Pixels>>,
    /// Floating z-order, topmost last.
    pub order: Vec<String>,
    pub drag: Option<(String, Point<Pixels>)>,
    pub guide: Option<Place>,
    pub open_menu: Option<String>,
    /// Recent commands with their outcome, for debug_json.
    pub cmd_log: Vec<String>,
    spawned: usize,
    /// A full-window hitbox inserted before anything else each frame. Where an occluding hitbox (a UI surface)
    /// covers a point, this one is not hovered there: that is how the host knows the game must not get the mouse.
    pub probe: Rc<std::cell::RefCell<Option<gpui::Hitbox>>>,
    /// Focus handle held by the library modal while open; the previous focus is saved and restored on close.
    modal_focus: FocusHandle,
    modal_saved_focus: Option<WeakFocusHandle>,
    _subs: Vec<Subscription>,
}

impl Overlay {
    pub fn new(model: Entity<UiModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let game_bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let float_req: FloatQueue = Rc::default();
        let accent_cell = Rc::new(Cell::new(c(0x5b8def)));
        let panel_ids: PanelIds = Rc::default();
        let (dock_area, skin) = DockSkin::dock_area("panellib-dock", Some(1), window, cx);
        skin.set_toggle_button_visible(false, cx);
        // The game shows through the centre; side groups paint their own fill.
        skin.set_split_fill(false, cx);
        let game = cx.new(|cx| GamePanel::new(game_bounds.clone(), float_req.clone(), panel_ids.clone(), accent_cell.clone(), cx));
        dock_area.update(cx, |d, cx| d.set_center(DockLayout::tabs().panel_view(panel_handle(game), cx), window, cx));
        let subs = vec![
            cx.observe(&model, |_, _, cx| cx.notify()),
            cx.subscribe(&dock_area, |_, _, _: &DockEvent, cx| cx.notify()),
        ];
        Self {
            model,
            dock_area,
            game_bounds,
            accent_cell,
            float_req,
            panel_ids,
            panels: HashMap::new(),
            placement: HashMap::new(),
            last_place: HashMap::new(),
            pending_import: HashMap::new(),
            positions: HashMap::new(),
            order: Vec::new(),
            drag: None,
            guide: None,
            open_menu: None,
            cmd_log: Vec::new(),
            spawned: 0,
            probe: Rc::default(),
            modal_focus: cx.focus_handle(),
            modal_saved_focus: None,
            _subs: subs,
        }
    }

    fn tree<'a>(&self, cx: &'a App) -> &'a UiTree {
        &self.model.read(cx).tree
    }

    fn emit(&self, cx: &App, e: UiEvent) {
        self.model.read(cx).emit(e);
    }

    pub fn set_tree(&mut self, tree: UiTree, window: &mut Window, cx: &mut Context<Self>) {
        let old_tree = self.model.read(cx).tree.clone();
        if *old_tree == tree {
            return;
        }
        let was_modal = old_tree.modal.is_some();
        let has_modal = tree.modal.is_some();
        let game_focus = tree.game_focus;
        if !was_modal && has_modal {
            self.modal_saved_focus = window
                .focused(cx)
                .filter(|fh| fh != &self.modal_focus)
                .map(|fh| fh.downgrade());
        }
        let membership_changed = old_tree.panels.len() != tree.panels.len()
            || old_tree.panels.iter().zip(&tree.panels).any(|(a, b)| a.id != b.id);
        let chrome_or_global_changed = membership_changed
            || old_tree.accent != tree.accent
            || old_tree.brand != tree.brand
            || old_tree.status != tree.status
            || old_tree.menus != tree.menus
            || old_tree.modal != tree.modal
            || old_tree.cursor != tree.cursor
            || old_tree.game_focus != tree.game_focus;
        let new_tree = Rc::new(tree);
        self.model.update(cx, |m, _| {
            m.tree = new_tree.clone();
            m.gc();
        });
        if membership_changed {
            self.sync(window, cx);
        }
        let accent = new_tree.accent.as_deref().and_then(parse_hex).unwrap_or(c(0x5b8def));
        let mut any_dock_chrome_changed = false;
        let panel_entries: Vec<(String, Entity<DockPanel>)> =
            self.panels.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (id, entity) in panel_entries {
            let spec = new_tree.panels.iter().find(|p| p.id == id);
            let (_, chrome_changed) = entity.update(cx, |p, cx| p.sync_spec(spec, accent, cx));
            any_dock_chrome_changed |= chrome_changed;
        }
        let floating_changed = self.order.iter().any(|id| {
            old_tree.panels.iter().find(|p| &p.id == id) != new_tree.panels.iter().find(|p| &p.id == id)
        });
        if any_dock_chrome_changed {
            self.dock_area.update(cx, |_, cx| cx.notify());
        }
        if chrome_or_global_changed || any_dock_chrome_changed || floating_changed {
            cx.notify();
        }
        if has_modal {
            if !was_modal || !self.modal_focus.is_focused(window) {
                window.focus(&self.modal_focus, cx);
            }
        } else if was_modal {
            let prev = self.modal_saved_focus.take();
            if !game_focus {
                if let Some(fh) = prev.and_then(|w| w.upgrade()) {
                    window.focus(&fh, cx);
                } else if self.modal_focus.is_focused(window) {
                    window.blur(cx);
                }
            } else if self.modal_focus.is_focused(window) {
                window.blur(cx);
            }
        }
    }

    pub fn any_docked(&self) -> bool {
        self.placement.values().any(|p| *p != Place::Float)
    }

    /// Topmost floating panel (Escape closes it).
    pub fn top_panel(&self) -> Option<String> {
        self.order.last().cloned()
    }

    fn panel_entity(&mut self, id: &str, cx: &mut Context<Self>) -> Entity<DockPanel> {
        if let Some(p) = self.panels.get(id) {
            return p.clone();
        }
        let (model, q) = (self.model.clone(), self.float_req.clone());
        let (spec, accent) = {
            let tree = &self.model.read(cx).tree;
            let accent = tree.accent.as_deref().and_then(parse_hex).unwrap_or(c(0x5b8def));
            (tree.panels.iter().find(|p| p.id == id).cloned(), accent)
        };
        let id_s = id.to_string();
        let e = cx.new(|cx| DockPanel::new(id_s, model, spec, accent, q, cx));
        self.panel_ids.borrow_mut().insert(PanelId::from(e.entity_id()), id.to_string());
        self.panels.insert(id.to_string(), e.clone());
        e
    }

    fn dock_contains(&self, panel_id: PanelId, cx: &App) -> bool {
        let d = self.dock_area.read(cx);
        SIDES.iter().any(|side| d.layout(*side).is_some_and(|t| t.panels().any(|p| p == panel_id)))
    }

    /// Bring placements in line with the set of open panels from Kotlin.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let specs: Vec<(String, Option<String>)> = self.tree(cx).panels.iter().map(|p| (p.id.clone(), p.dock.clone())).collect();
        let open: HashSet<&str> = specs.iter().map(|s| s.0.as_str()).collect();
        let gone: Vec<String> = self.placement.keys().filter(|id| !open.contains(id.as_str())).cloned().collect();
        for id in gone {
            self.detach(&id, window, cx);
            if let Some(p) = self.placement.remove(&id) {
                self.last_place.insert(id.clone(), p);
            }
            self.order.retain(|x| x != &id);
        }
        for (id, dock) in specs {
            if !self.placement.contains_key(&id) {
                let place = self
                    .pending_import
                    .remove(&id)
                    .or_else(|| self.last_place.get(&id).copied())
                    .or_else(|| dock.as_deref().and_then(Place::parse))
                    .unwrap_or(Place::Float);
                self.place(&id, place, None, window, cx);
            }
        }
        self.cleanup_docks(window, cx);
    }

    /// Take a panel out of whatever dock holds it.
    fn detach(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.panels.get(id).cloned() else { return };
        self.dock_area.update(cx, |d, cx| d.remove_panel(panel, window, cx));
    }

    /// The ids of the user panels in a dock (the tree is the dock's source of truth).
    fn dock_panel_ids(&self, side: DockPlacement, cx: &App) -> Vec<String> {
        let ids = self.panel_ids.borrow();
        self.dock_area.read(cx).layout(side).map_or_else(Vec::new, |t| t.panels().filter_map(|p| ids.get(&p).cloned()).collect())
    }

    fn cleanup_docks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for side in SIDES {
            let empty = self.dock_area.read(cx).has_dock(side) && self.dock_panel_ids(side, cx).is_empty();
            if empty {
                self.dock_area.update(cx, |d, cx| d.remove_dock(side, window, cx));
            }
        }
    }

    fn new_dock(&mut self, side: DockPlacement, groups: Vec<Vec<Entity<DockPanel>>>, size: Option<f32>, window: &mut Window, cx: &mut Context<Self>) {
        let groups: Vec<Vec<Entity<DockPanel>>> = groups.into_iter().filter(|g| !g.is_empty()).collect();
        if groups.is_empty() {
            return;
        }
        let mut layout = if side == DockPlacement::Bottom { DockLayout::h_split() } else { DockLayout::v_split() };
        for g in groups {
            let mut tabs = DockLayout::tabs();
            for p in g {
                tabs = tabs.panel_view(panel_handle(p), cx);
            }
            layout = layout.child(tabs, None);
        }
        let size = px(size.unwrap_or(if side == DockPlacement::Bottom { 230. } else { 320. }));
        self.dock_area.update(cx, |d, cx| {
            d.set_dock(side, layout, window, cx);
            d.set_dock_size(side, size, window, cx);
        });
    }

    /// Move a panel to \`place\`. Docking into an existing side dock joins its first tab group.
    pub fn place(&mut self, id: &str, place: Place, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let was_docked = self.placement.get(id).is_some_and(|p| *p != Place::Float);
        if was_docked {
            self.detach(id, window, cx);
            self.cleanup_docks(window, cx);
        }
        match place.dock() {
            None => {
                if let Some(at) = at {
                    self.positions.insert(id.to_string(), at - point(px(100.), px(14.)));
                } else if let (true, Some(pos)) = (was_docked, self.positions.get(id).copied()) {
                    // Back from a dock: its stored position is where it was dropped to dock (at the screen edge),
                    // so bring the whole panel on screen.
                    let w = self.model.read(cx).tree.panels.iter().find(|p| p.id == id).map_or(320., |p| p.w);
                    let vp = window.viewport_size();
                    let x = f32::from(pos.x).clamp(8., (f32::from(vp.width) - w - 8.).max(8.));
                    let y = f32::from(pos.y).clamp(TOOLBAR_H + 8., (f32::from(vp.height) - 120.).max(TOOLBAR_H + 8.));
                    self.positions.insert(id.to_string(), point(px(x), px(y)));
                } else if !self.positions.contains_key(id) {
                    let n = self.spawned as f32;
                    self.spawned += 1;
                    self.positions.insert(id.to_string(), point(px(64. + 36. * (n % 8.)), px(TOOLBAR_H + 28. + 36. * (n % 8.))));
                }
                self.order.retain(|x| x != id);
                self.order.push(id.to_string());
            }
            Some(side) => {
                let panel = self.panel_entity(id, cx);
                if self.dock_area.read(cx).has_dock(side) {
                    // Joins the dock's first tab group.
                    self.dock_area.update(cx, |d, cx| d.add_panel_view(panel_handle(panel), side, None, window, cx));
                } else {
                    self.new_dock(side, vec![vec![panel]], None, window, cx);
                }
                self.order.retain(|x| x != id);
            }
        }
        self.placement.insert(id.to_string(), place);
        self.last_place.insert(id.to_string(), place);
        cx.notify();
    }

    /// The side each docked panel is really in now (the user may have dragged it between docks).
    fn actual_sides(&self, cx: &App) -> HashMap<String, Place> {
        let mut out = HashMap::new();
        for side in SIDES {
            for id in self.dock_panel_ids(side, cx) {
                out.insert(id, Place::from_dock(side));
            }
        }
        out
    }

    pub fn command(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let summary = format!("{cmd:?}");
        let r = self.run_command(cmd, window, cx);
        let sides = self.actual_sides(cx);
        let mut placed: Vec<String> = sides.iter().map(|(k, v)| format!("{k}={}", v.name())).collect();
        placed.sort();
        self.cmd_log.push(format!("{} -> [{}]", summary.chars().take(160).collect::<String>(), placed.join(" ")));
        if self.cmd_log.len() > 10 {
            self.cmd_log.remove(0);
        }
        r
    }

    fn run_command(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        match cmd {
            Command::Dock { panel, to } => {
                if let Some(p) = Place::parse(&to) {
                    if self.placement.contains_key(&panel) {
                        self.place(&panel, p, None, window, cx);
                    } else {
                        self.last_place.insert(panel, p);
                    }
                }
                None
            }
            Command::Activate { panel } => {
                let actual = self.actual_sides(cx);
                let place = actual.get(&panel).copied().or_else(|| self.placement.get(&panel).copied());
                match place {
                    Some(Place::Float) => {
                        self.raise(&panel);
                        cx.notify();
                    }
                    Some(p) => {
                        if let Some(entity) = self.panels.get(&panel).cloned() {
                            let pid = PanelId::from(entity.entity_id());
                            self.dock_area.update(cx, |d, cx| {
                                if let Some(side) = p.dock()
                                    && d.has_dock(side)
                                    && !d.is_dock_open(side)
                                {
                                    d.toggle_dock(side, window, cx);
                                }
                                d.select_panel(pid, window, cx);
                            });
                            cx.notify();
                        }
                    }
                    None => {}
                }
                None
            }
            Command::Layout { left, right, bottom, float, sizes } => {
                let ids: Vec<String> = self.placement.keys().cloned().collect();
                for id in &ids {
                    self.detach(id, window, cx);
                }
                for side in SIDES {
                    if self.dock_area.read(cx).has_dock(side) {
                        self.dock_area.update(cx, |d, cx| d.remove_dock(side, window, cx));
                    }
                }
                let mut placed: HashSet<String> = HashSet::new();
                for (side, groups, key) in [(DockPlacement::Left, left, "left"), (DockPlacement::Right, right, "right"), (DockPlacement::Bottom, bottom, "bottom")] {
                    let mut views = Vec::new();
                    for g in groups {
                        let mut gv = Vec::new();
                        for id in g {
                            if placed.insert(id.clone()) {
                                gv.push(self.panel_entity(&id, cx));
                                self.placement.insert(id.clone(), Place::from_dock(side));
                                self.last_place.insert(id.clone(), Place::from_dock(side));
                                self.order.retain(|x| x != &id);
                            }
                        }
                        views.push(gv);
                    }
                    self.new_dock(side, views, sizes.get(key).copied(), window, cx);
                }
                // Everything else that is open floats.
                for id in float.into_iter().chain(ids) {
                    if placed.insert(id.clone()) {
                        self.placement.insert(id.clone(), Place::Float);
                        self.last_place.insert(id.clone(), Place::Float);
                        if !self.order.contains(&id) {
                            self.place(&id, Place::Float, None, window, cx);
                        }
                    }
                }
                cx.notify();
                None
            }
            Command::Profile { .. } => None,
            Command::Focus { id } => {
                let ok = self.model.update(cx, |m, cx| m.focus_input(&id, window, cx));
                Some(if ok { "ok" } else { "missing" }.into())
            }
            Command::Blur => {
                window.blur(cx);
                None
            }
            Command::Export => {
                let sides = self.actual_sides(cx);
                let placements: serde_json::Map<String, serde_json::Value> = self
                    .placement
                    .iter()
                    .map(|(id, p)| (id.clone(), sides.get(id).copied().unwrap_or(*p).name().into()))
                    .collect();
                let positions: serde_json::Map<String, serde_json::Value> =
                    self.positions.iter().map(|(id, p)| (id.clone(), serde_json::json!([f32::from(p.x), f32::from(p.y)]))).collect();
                Some(serde_json::json!({"placements": placements, "positions": positions}).to_string())
            }
            Command::Import { placements, positions } => {
                for (id, p) in placements {
                    if let Some(p) = Place::parse(&p) {
                        self.pending_import.insert(id, p);
                    }
                }
                for (id, [x, y]) in positions {
                    self.positions.insert(id, point(px(x), px(y)));
                }
                None
            }
        }
    }

    pub fn debug(&self, cx: &App) -> serde_json::Value {
        let sides = self.actual_sides(cx);
        let placements: serde_json::Map<String, serde_json::Value> =
            self.placement.iter().map(|(id, p)| (id.clone(), sides.get(id).copied().unwrap_or(*p).name().into())).collect();
        let d = self.dock_area.read(cx);
        let panel_ids = self.panel_ids.borrow();
        let docks: serde_json::Map<String, serde_json::Value> = SIDES
            .iter()
            .filter(|s| d.has_dock(**s))
            .map(|s| {
                let ids = self.dock_panel_ids(*s, cx);
                let mut active = Vec::new();
                if let Some(tree) = d.layout(*s) {
                    tree.root().walk(&mut |node| {
                        if let PaneRef::Tabs { panels, active_ix } = node.kind()
                            && let Some(id) = panels.get(active_ix).and_then(|p| panel_ids.get(p))
                        {
                            active.push(id.clone());
                        }
                    });
                }
                (
                    Place::from_dock(*s).name().to_string(),
                    serde_json::json!({"panels": ids, "active": active, "size": d.dock_size(*s).map(f32::from)}),
                )
            })
            .collect();
        let g = self.game_bounds.get();
        serde_json::json!({
            "placements": placements,
            "docks": docks,
            "game": [f32::from(g.origin.x), f32::from(g.origin.y), f32::from(g.size.width), f32::from(g.size.height)],
            "guide": self.guide.map(|p| p.name()),
            "commands": self.cmd_log,
        })
    }

    fn raise(&mut self, id: &str) {
        if let Some(i) = self.order.iter().position(|x| x == id) {
            let v = self.order.remove(i);
            self.order.push(v);
        }
    }

    fn guide_for(&self, pos: Point<Pixels>, vp: gpui::Size<Pixels>) -> Option<Place> {
        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
        let (w, h) = (f32::from(vp.width), f32::from(vp.height));
        if y > h - GUIDE_EDGE {
            Some(Place::Bottom)
        } else if x < GUIDE_EDGE && y > TOOLBAR_H {
            Some(Place::Left)
        } else if x > w - GUIDE_EDGE && y > TOOLBAR_H {
            Some(Place::Right)
        } else {
            None
        }
    }

    /// A floating panel in its mod's theme (palette for our widgets, ThemeScope for gpui-component's).
    fn render_panel(&mut self, p: &PanelSpec, accent: Hsla, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(spec) = p.theme.as_ref() else { return self.render_panel_inner(p, accent, window, cx) };
        let pal = crate::style::Palette::from_spec(spec, accent);
        let el = crate::style::scoped(pal, || self.render_panel_inner(p, pal.accent, window, cx));
        crate::theme_scope::ThemeScope::new(el, &pal, cx).into_any_element()
    }

    fn render_panel_inner(&mut self, p: &PanelSpec, accent: Hsla, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pal = crate::style::current();
        let pos = self.positions.get(&p.id).copied().unwrap_or(point(px(64.), px(64.)));
        let id = p.id.clone();
        let events = self.model.read(cx).events.clone();
        let ctx = Ctx { model: self.model.clone(), events, panel: id.clone(), accent };
        let body = render_nodes(&p.body, &ctx, window, cx);
        let dragging = self.drag.as_ref().is_some_and(|(d, _)| d == &id);
        let dock_to = p.dock.as_deref().and_then(Place::parse).filter(|p| *p != Place::Float).unwrap_or(Place::Right);
        div()
            .id(SharedString::from(format!("panel:{id}")))
            .absolute()
            .left(pos.x)
            .top(pos.y)
            .w(px(p.w))
            .occlude()
            .bg(surface())
            .text_color(text())
            .font_family(pal.font)
            .border_1()
            .border_color(if dragging { accent } else { border() })
            .rounded(px(crate::style::radius()))
            .when(!pal.flat, |d| d.shadow_lg())
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(dragging && self.guide.is_some(), |d| d.opacity(0.55))
            .on_mouse_down(MouseButton::Left, cx.listener({
                let id = id.clone();
                move |this, _: &MouseDownEvent, _, cx| {
                    this.raise(&id);
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id(SharedString::from(format!("panel-title:{id}")))
                    .h(px(30.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.))
                    .bg(surface2())
                    .border_b_1()
                    .border_color(border())
                    .on_mouse_down(MouseButton::Left, cx.listener({
                        let id = id.clone();
                        move |this, ev: &MouseDownEvent, _, cx| {
                            let pos = this.positions.get(&id).copied().unwrap_or_default();
                            this.drag = Some((id.clone(), ev.position - pos));
                            this.raise(&id);
                            cx.notify();
                        }
                    }))
                    .child(if pal.caps_labels {
                        div().size(px(6.)).mr(px(9.)).flex_none().rounded_full().bg(accent)
                    } else {
                        div().w(px(3.)).h(px(14.)).mr(px(8.)).rounded(px(2.)).bg(accent)
                    })
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(crate::widgets::rich(&p.title)))
                    .child(
                        Button::new(SharedString::from(format!("panel-dock:{id}")))
                            .icon(match dock_to {
                                Place::Left => IconName::PanelLeft,
                                Place::Bottom => IconName::PanelBottom,
                                _ => IconName::PanelRight,
                            })
                            .ghost()
                            .xsmall()
                            .tooltip("Dock")
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, window, cx| this.place(&id, dock_to, None, window, cx)
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("panel-close:{id}")))
                            .icon(IconName::Close)
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, _, cx| this.emit(cx, UiEvent::new("close", id.clone()))
                            })),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .when(pal.dots, |d| d.child(crate::charts::dot_grid(text().opacity(0.09), 18.)))
                    .child(
                        div()
                            .id(SharedString::from(format!("panel-body:{id}")))
                            .w_full()
                            .p(px(10.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            // A scroll without a height fills the panel: give the body a definite height for it.
                            .map(|d| if crate::widgets::fills(&p.body) { d.h(px(p.h)) } else { d.max_h(px(p.h)) })
                            .overflow_y_scroll()
                            .children(body),
                    ),
            )
            .into_any_element()
    }

    /// A mod's dropdown, in the mod's theme.
    fn render_menu(&self, m: &MenuSpec, accent: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let Some(spec) = m.theme.as_ref() else { return self.render_menu_inner(m, cx) };
        let pal = crate::style::Palette::from_spec(spec, accent);
        let el = crate::style::scoped(pal, || self.render_menu_inner(m, cx));
        crate::theme_scope::ThemeScope::new(el, &pal, cx).into_any_element()
    }

    fn render_menu_inner(&self, m: &MenuSpec, cx: &mut Context<Self>) -> AnyElement {
        let pal = crate::style::current();
        let items = m.items.iter().enumerate().map(|(i, it)| {
            if it.separator {
                return if pal.flat {
                    div().h(px(1.)).my(px(4.)).border_t_1().border_dashed().border_color(border()).into_any_element()
                } else {
                    div().h(px(1.)).my(px(4.)).bg(border()).into_any_element()
                };
            }
            let id = it.id.clone();
            div()
                .id(SharedString::from(format!("menu-item:{}:{i}", m.id)))
                .px(px(10.))
                .py(px(4.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(div().w(px(12.)).child(if it.checked == Some(true) { "✓" } else { "" }))
                .child(crate::widgets::rich(&it.label))
                .when(!it.enabled, |d| d.text_color(text_faint()))
                .when(it.enabled, |d| {
                    let hover_bg = if pal.flat { surface3() } else { surface2() };
                    d.cursor_pointer().hover(move |s| s.bg(hover_bg)).on_click(cx.listener(move |this, _, _, cx| {
                        this.emit(cx, UiEvent::new("menu", id.clone()));
                        this.open_menu = None;
                        cx.notify();
                    }))
                })
                .into_any_element()
        });
        div()
            .id(SharedString::from(format!("menu:{}", m.id)))
            .absolute()
            .top(px(TOOLBAR_H - 4.))
            .left_0()
            .min_w(px(210.))
            .occlude()
            .bg(if pal.flat { surface2() } else { surface() })
            .text_color(text())
            .font_family(pal.font)
            .border_1()
            .border_color(border())
            .rounded(px(6.))
            .map(|d| if pal.flat { d.shadow_md() } else { d.shadow_lg() })
            .py(px(4.))
            .flex()
            .flex_col()
            .children(items)
            // Close on a click anywhere else; clicks on the toolbar are left to the menu buttons (toggle / switch).
            .on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if e.position.y > px(TOOLBAR_H) && this.open_menu.take().is_some() {
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn render_toolbar(&self, tree: &UiTree, accent: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let menus = tree.menus.iter().map(|m| {
            let open = self.open_menu.as_deref() == Some(m.id.as_str());
            let id = m.id.clone();
            let mod_accent = m.accent.as_deref().and_then(parse_hex).unwrap_or(accent);
            // The mod's toolbar actions sit right after its title: dim when idle, ink with an accent underline when active.
            let actions = m.actions.iter().map(|a| {
                let (aid, active) = (a.id.clone(), a.active);
                div()
                    .id(SharedString::from(format!("action:{}", a.id)))
                    .relative()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_color(if active { text() } else { text_dim() })
                    .hover(|s| s.bg(surface2()).text_color(text()))
                    .when(active, |d| {
                        d.bg(surface2()).child(div().absolute().left(px(8.)).right(px(8.)).bottom(px(-3.)).h(px(2.)).bg(mod_accent))
                    })
                    .when_some(a.tooltip.clone(), |d, t| d.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(t.clone()).build(window, cx)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_menu = None;
                        this.emit(cx, UiEvent::new("menu", aid.clone()));
                    }))
                    .child(crate::widgets::rich(&a.label))
            });
            let actions: Vec<_> = actions.collect();
            let has_actions = !actions.is_empty();
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(2.))
                .when(has_actions, |d| d.mr(px(10.)))
                .child(div()
                .relative()
                .child(
                    div()
                        .id(SharedString::from(format!("menu-button:{}", m.id)))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(surface2()))
                        .when(open, |d| d.bg(surface2()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_menu = if this.open_menu.as_deref() == Some(id.as_str()) { None } else { Some(id.clone()) };
                            cx.notify();
                        }))
                        .when_some(m.accent.as_deref().and_then(parse_hex), |d, a| d.text_color(a))
                        .child(crate::widgets::rich(&m.title)),
                )
                .when(open, |d| d.child(deferred(self.render_menu(m, accent, cx)).with_priority(4))))
                .children(actions)
        });
        div()
            .id("toolbar")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(TOOLBAR_H))
            .occlude()
            .bg(surface())
            .border_b_1()
            .border_color(border())
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.))
            .gap(px(2.))
            .map(|d| match tree.brand.as_deref() {
                Some("") => d.child(div().w(px(2.))),
                b => d.child(
                    div().text_color(accent).font_weight(FontWeight::SEMIBOLD).mr(px(10.)).child(crate::widgets::rich(b.unwrap_or("panel-lib"))),
                ),
            })
            .children(menus)
            .child(div().flex_1())
            .when_some(tree.status.clone(), |d, s| d.child(div().text_color(text_dim()).text_size(px(12.)).child(s)))
            .into_any_element()
    }

    /// The confirm dialog, in the asking mod's theme.
    fn render_modal(&self, m: &ModalSpec, accent: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let Some(spec) = m.theme.as_ref() else { return self.render_modal_inner(m, cx) };
        let pal = crate::style::Palette::from_spec(spec, accent);
        let el = crate::style::scoped(pal, || self.render_modal_inner(m, cx));
        crate::theme_scope::ThemeScope::new(el, &pal, cx).into_any_element()
    }

    fn render_modal_inner(&self, m: &ModalSpec, cx: &mut Context<Self>) -> AnyElement {
        let pal = crate::style::current();
        let (yes_id, no_id, esc_id) = (m.id.clone(), m.id.clone(), m.id.clone());
        let confirm = Button::new("modal-confirm").label(m.confirm.clone()).small();
        let confirm = if m.danger { confirm.danger() } else { confirm.primary() };
        div()
            .id("modal-scrim")
            .track_focus(&self.modal_focus)
            .key_context("PanelLibModal")
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.emit(cx, UiEvent::new("modal", esc_id.clone()).with(false));
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                window.focus(&this.modal_focus, cx);
            }))
            .absolute()
            .size_full()
            .occlude()
            .bg(if pal.flat && !pal.is_dark() { hsla(0., 0., 0.06, 0.32) } else { hsla(0., 0., 0., 0.55) })
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(380.))
                    .bg(if pal.flat { surface2() } else { surface() })
                    .text_color(text())
                    .font_family(pal.font)
                    .border_1()
                    .border_color(border())
                    .rounded(px(if pal.flat { pal.radius } else { 10. }))
                    .map(|d| if pal.flat { d.shadow_md() } else { d.shadow_lg() })
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().text_size(px(15.)).font_weight(strong()).child(m.title.clone()))
                    .child(div().text_color(text_dim()).child(m.message.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.))
                            .child(Button::new("modal-cancel").label(m.cancel.clone()).small().on_click(cx.listener(
                                move |this, _, _, cx| this.emit(cx, UiEvent::new("modal", no_id.clone()).with(false)),
                            )))
                            .child(confirm.on_click(cx.listener(move |this, _, _, cx| {
                                this.emit(cx, UiEvent::new("modal", yes_id.clone()).with(true))
                            }))),
                    ),
            )
            .into_any_element()
    }

    fn render_guide(&self, accent: Hsla, vp: gpui::Size<Pixels>) -> Option<AnyElement> {
        let g = self.guide?;
        let label = match g {
            Place::Left => "Dock left",
            Place::Right => "Dock right",
            Place::Bottom => "Dock bottom",
            Place::Float => return None,
        };
        let body_h = vp.height - px(TOOLBAR_H);
        let d = div()
            .absolute()
            .bg(accent.opacity(0.16))
            .border_2()
            .border_color(accent.opacity(0.8))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(accent)
            .font_weight(FontWeight::SEMIBOLD)
            .child(label);
        let d = match g {
            Place::Left => d.left(px(4.)).top(px(TOOLBAR_H + 4.)).w(px(312.)).h(body_h - px(8.)),
            Place::Right => d.right(px(4.)).top(px(TOOLBAR_H + 4.)).w(px(312.)).h(body_h - px(8.)),
            _ => d.left(px(4.)).bottom(px(4.)).w(vp.width - px(8.)).h(px(222.)),
        };
        Some(d.into_any_element())
    }
}

fn clamp_pos(p: Point<Pixels>, w: f32, vp: gpui::Size<Pixels>) -> Point<Pixels> {
    let max_x = (f32::from(vp.width) - 60.).max(0.);
    let max_y = (f32::from(vp.height) - 30.).max(TOOLBAR_H);
    point(px(f32::from(p.x).clamp(60. - w, max_x)), px(f32::from(p.y).clamp(TOOLBAR_H, max_y)))
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t_render0 = Instant::now();
        let viewport = window.viewport_size();
        // Floats requested from dock toolbars or by dropping a tab on the game area.
        if !self.float_req.borrow().is_empty() {
            let reqs: Vec<_> = self.float_req.borrow_mut().drain(..).collect();
            for (id, at) in reqs {
                if self.placement.contains_key(&id) {
                    self.place(&id, Place::Float, at, window, cx);
                }
            }
        }
        // Docked panels the user closed from their tab (no longer in any dock).
        if self.any_docked() {
            let mut closed = Vec::new();
            for (id, p) in &self.placement {
                if *p != Place::Float
                    && self.panels.get(id).is_none_or(|e| !self.dock_contains(PanelId::from(e.entity_id()), cx))
                {
                    closed.push(id.clone());
                }
            }
            for id in closed {
                self.placement.remove(&id);
                self.emit(cx, UiEvent::new("close", id));
            }
        }
        let panels_in_sync = {
            let panels = &self.model.read(cx).tree.panels;
            self.placement.len() == panels.len() && panels.iter().all(|p| self.placement.contains_key(&p.id))
        };
        if !panels_in_sync {
            self.sync(window, cx);
        }

        let tree = self.model.read(cx).tree.clone();
        let accent = tree.accent.as_deref().and_then(parse_hex).unwrap_or(c(0x5b8def));
        self.accent_cell.set(accent);
        if !self.positions.is_empty() {
            for p in &tree.panels {
                if let Some(pos) = self.positions.get_mut(&p.id) {
                    *pos = clamp_pos(*pos, p.w, viewport);
                }
            }
        }
        if let Some(m) = &self.open_menu {
            // A click on the world gives the game focus without gpui seeing it: treat it as a click outside the menu.
            if tree.game_focus || !tree.menus.iter().any(|x| &x.id == m) {
                self.open_menu = None;
            }
        }
        let mut floating = Vec::new();
        if !self.order.is_empty() {
            let order = self.order.clone();
            floating.reserve(order.len());
            for id in &order {
                if let Some(p) = tree.panels.iter().find(|p| &p.id == id) {
                    floating.push(self.render_panel(p, accent, window, cx));
                }
            }
        }
        let toolbar = self.render_toolbar(&tree, accent, cx);
        let modal = tree.modal.as_ref().map(|m| self.render_modal(m, accent, cx));
        let guide = self.render_guide(accent, viewport);
        let entity = cx.entity();
        let probe = self.probe.clone();
        let root = div()
            .size_full()
            .relative()
            .text_color(text())
            .text_size(px(13.))
            .child(
                canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
                    move |_, hitbox, _, _| *probe.borrow_mut() = Some(hitbox),
                )
                .absolute()
                .size_full(),
            )
            .child(div().absolute().top(px(TOOLBAR_H)).left_0().w_full().h(viewport.height - px(TOOLBAR_H)).child(self.dock_area.clone()))
            .child(toolbar)
            .children(floating)
            .children(guide)
            .children(modal)
            .when(tree.cursor, |d| d.child(render_cursor(window.mouse_position())))
            // Window-level drag tracking for floating panels: no hitbox, so it never blocks pass-through.
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let e = entity.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx: &mut App| {
                            if phase != DispatchPhase::Bubble {
                                return;
                            }
                            e.update(cx, |this, cx| {
                                if let Some((id, off)) = this.drag.clone() {
                                    let w = this.model.read(cx).tree.panels.iter().find(|p| p.id == id).map_or(320., |p| p.w);
                                    this.positions.insert(id, clamp_pos(ev.position - off, w, viewport));
                                    this.guide = this.guide_for(ev.position, viewport);
                                    cx.notify();
                                }
                            });
                        });
                        let e = entity.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx: &mut App| {
                            if phase == DispatchPhase::Bubble {
                                e.update(cx, |this, cx| {
                                    if let Some((id, _)) = this.drag.take() {
                                        if let Some(g) = this.guide.take() {
                                            this.place(&id, g, None, window, cx);
                                        }
                                        cx.notify();
                                    }
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .into_any_element();
        DRAW_STATS.with(|s| {
            let mut cur = s.get();
            cur.overlay_render += t_render0.elapsed();
            s.set(cur);
        });
        MeasureElement { child: root }
    }
}

/// A drawn pointer for recordings (Font Awesome arrow, outlined by a dark copy underneath).
fn render_cursor(at: gpui::Point<Pixels>) -> AnyElement {
    let glyph = |col: Hsla, dx: f32, dy: f32| {
        div()
            .absolute()
            .left(px(dx))
            .top(px(dy))
            .font_family(crate::widgets::ICON_FONT)
            .font_weight(FontWeight::BLACK)
            .text_size(px(20.))
            .text_color(col)
            .child("\u{f245}")
    };
    div()
        .absolute()
        .left(at.x - px(3.))
        .top(at.y - px(2.))
        .child(glyph(hsla(0., 0., 0., 0.85), 1.5, 1.5))
        .child(glyph(hsla(0., 0., 0., 0.85), -1., -1.))
        .child(glyph(hsla(0., 0., 1., 1.), 0., 0.))
        .into_any_element()
}
