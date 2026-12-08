//! Shared UI model: the latest tree from Kotlin, the outgoing event queue, and the widget state that has
//! to survive re-renders (text inputs, sliders, tab / collapse / sort / tree / select / scroll state).
//! Floating panels, docked panels and the toolbar all render from this one entity.
use crate::protocol::{UiEvent, UiTree};
use gpui::{AppContext as _, Context, Entity, ScrollHandle, Subscription, Window};
use gpui_component::{
    input::{InputEvent, InputState},
    slider::{SliderEvent, SliderState},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::Instant,
};

pub type Events = Rc<RefCell<Vec<UiEvent>>>;

struct InputSlot {
    state: Entity<InputState>,
    last_tree_value: String,
    _sub: Subscription,
}

struct SliderSlot {
    state: Entity<SliderState>,
    range: (f32, f32, f32),
    last_tree_value: f32,
    _sub: Subscription,
}

pub struct UiModel {
    pub tree: UiTree,
    pub events: Events,
    inputs: HashMap<String, InputSlot>,
    sliders: HashMap<String, SliderSlot>,
    /// Collapsible sections and tree nodes: key -> open.
    pub open: HashMap<String, bool>,
    pub tabs: HashMap<String, usize>,
    /// Table sort: id -> (column, ascending).
    pub sort: HashMap<String, (usize, bool)>,
    pub open_select: Option<String>,
    pub select_closed_at: Option<Instant>,
    scrolls: HashMap<String, (ScrollHandle, usize)>,
    /// Scrolls that report reaching the end: id -> (armed, max offset when last seen).
    bottom: HashMap<String, (bool, f32)>,
    /// Image drag in progress: (widget key, button, last position).
    pub drag: DragState,
}

pub type DragState = Rc<RefCell<Option<(String, gpui::MouseButton, gpui::Point<gpui::Pixels>)>>>;

/// Creation-time options of a text input (changing them later has no effect).
#[derive(Clone, Copy, Default)]
pub struct InputOpts {
    pub multiline: bool,
    pub rows: usize,
    pub masked: bool,
}

impl UiModel {
    pub fn new(events: Events) -> Self {
        Self {
            tree: UiTree::default(),
            events,
            inputs: HashMap::new(),
            sliders: HashMap::new(),
            open: HashMap::new(),
            tabs: HashMap::new(),
            sort: HashMap::new(),
            open_select: None,
            select_closed_at: None,
            scrolls: HashMap::new(),
            bottom: HashMap::new(),
            drag: Rc::default(),
        }
    }

    pub fn emit(&self, e: UiEvent) {
        self.events.borrow_mut().push(e);
    }

    pub fn input(&mut self, full: &str, value: &str, placeholder: &str, opts: InputOpts, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(slot) = self.inputs.get_mut(full) {
            if slot.last_tree_value != value {
                slot.last_tree_value = value.to_string();
                if slot.state.read(cx).value().as_ref() != value {
                    let v = value.to_string();
                    slot.state.update(cx, |s, cx| s.set_value(v, window, cx));
                }
            }
            return slot.state.clone();
        }
        let (ph, v) = (placeholder.to_string(), value.to_string());
        let state = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder(ph).masked(opts.masked);
            let s = if opts.multiline { s.multi_line(true).rows(opts.rows.max(2)) } else { s };
            s.default_value(v)
        });
        let id = full.to_string();
        let sub = cx.subscribe_in(&state, window, move |this: &mut UiModel, state: &Entity<InputState>, e: &InputEvent, _, cx| match e {
            InputEvent::Change => {
                let v = state.read(cx).value().to_string();
                this.emit(UiEvent::new("change", id.clone()).with(v));
            }
            InputEvent::PressEnter { .. } => {
                let v = state.read(cx).value().to_string();
                this.emit(UiEvent::new("submit", id.clone()).with(v));
            }
            _ => {}
        });
        self.inputs.insert(full.to_string(), InputSlot { state: state.clone(), last_tree_value: value.to_string(), _sub: sub });
        state
    }

    pub fn slider(&mut self, full: &str, value: f32, min: f32, max: f32, step: f32, window: &mut Window, cx: &mut Context<Self>) -> Entity<SliderState> {
        let step = if step > 0. { step } else { ((max - min) / 100.).max(f32::EPSILON) };
        let range = (min, max, step);
        if let Some(slot) = self.sliders.get_mut(full) {
            if slot.range == range {
                if slot.last_tree_value != value {
                    slot.last_tree_value = value;
                    if slot.state.read(cx).value().start() != value {
                        slot.state.update(cx, |s, cx| s.set_value(value, window, cx));
                    }
                }
                return slot.state.clone();
            }
        }
        let state = cx.new(|_| SliderState::new().min(min).max(max).step(step).default_value(value));
        let id = full.to_string();
        let sub = cx.subscribe_in(&state, window, move |this: &mut UiModel, _, e: &SliderEvent, _, _| match e {
            SliderEvent::Change(v) => this.emit(UiEvent::new("change", id.clone()).with(v.start() as f64)),
        });
        self.sliders.insert(full.to_string(), SliderSlot { state: state.clone(), range, last_tree_value: value, _sub: sub });
        // The thumb is placed from the bounds of the previous paint: draw once more so a new slider's thumb is right
        // even when nothing else changes.
        window.on_next_frame(|window, _| window.refresh());
        state
    }

    /// Scroll handle for a log view; scrolls to the bottom whenever the line count changes.
    pub fn log_scroll(&mut self, full: &str, lines: usize) -> ScrollHandle {
        let entry = self.scrolls.entry(full.to_string()).or_insert_with(|| (ScrollHandle::new(), usize::MAX));
        if entry.1 != lines {
            entry.1 = lines;
            entry.0.scroll_to_bottom();
        }
        entry.0.clone()
    }

    /// Scroll handle of a scroll container. With [bottom], emits "bottom" when the end is in view (from the last
    /// layout): once, then again after the user scrolls away or the content's height changes.
    pub fn scroll_handle(&mut self, full: &str, bottom: bool) -> ScrollHandle {
        let handle = self.scrolls.entry(full.to_string()).or_insert_with(|| (ScrollHandle::new(), usize::MAX)).0.clone();
        if bottom && handle.bounds().size.height > gpui::px(0.) {
            let max = f32::from(handle.max_offset().height);
            let pos = -f32::from(handle.offset().y);
            let st = self.bottom.entry(full.to_string()).or_insert((true, max));
            if (max - st.1).abs() > 0.5 {
                *st = (true, max);
            }
            let at_end = pos >= max - 32.;
            if !at_end {
                st.0 = true;
            } else if st.0 {
                st.0 = false;
                self.events.borrow_mut().push(UiEvent::new("bottom", full.to_string()));
            }
        }
        handle
    }

    /// Focus the text input [full]; false when it has not been rendered yet.
    pub fn focus_input(&self, full: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(slot) = self.inputs.get(full) else { return false };
        slot.state.update(cx, |s, cx| s.focus(window, cx));
        true
    }

    /// Drop widget state for panels that are no longer open.
    pub fn gc(&mut self) {
        let live: Vec<String> = self.tree.panels.iter().map(|p| format!("{}/", p.id)).collect();
        let keep = |k: &String| live.iter().any(|p| k.starts_with(p.as_str()));
        self.inputs.retain(|k, _| keep(k));
        self.sliders.retain(|k, _| keep(k));
        self.scrolls.retain(|k, _| keep(k));
        self.bottom.retain(|k, _| keep(k));
    }
}
