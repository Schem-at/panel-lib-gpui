//! Native view slot: a gpui view of the mod's own as a panel node (protocol `Node::Native`, Kotlin `ui.nativeView`).
//!
//! A view kind is registered once with [register_view] before the host starts. Code cannot be added to a built
//! library, so views from other crates (a code editor, a node graph) come in through an *extended host*: a cdylib
//! that links panel_host (`default-features = false`), registers its kinds in its own `JNI_OnLoad` and then calls
//! [crate::jni_api::on_load]. A mod ships that library and names it in fabric.mod.json; panel-lib then loads it in
//! place of its own (see Native.java). Docking, floating, tabs, theme and scale stay panel-lib's: the view is only
//! the panel's content, laid out like a scroll without a height (it fills the panel unless given one).
//!
//! Focus and keys: the view lives in the overlay's window and focus tree, so its FocusHandles, key bindings and
//! popups work as in any gpui app. While focus is inside it, every key goes to gpui first, and panel-lib's own keys
//! (Escape, mods' overlay keys) only apply when the view did not handle the key (stop_propagation).
use crate::model::Events;
use crate::protocol::UiEvent;
use gpui::{
    AnyView, App, AppContext as _, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::ActiveTheme as _;
use serde_json::{Value, json};
use std::sync::Mutex;

/// The JNI and tree protocol version this host speaks (checked against `Native.HOST_ABI` in Java).
///
/// Contract: bump this constant (and `HOST_ABI` in `fabric/src/main/java/dev/harrison/panellibgpui/bridge/Native.java`)
/// whenever JNI method signatures, the UI tree / command / event JSON protocol, or native-view semantics change
/// incompatibly. Every candidate native library (extended hosts, stock natives mods, and dev builds) is checked
/// against `Native.HOST_ABI` on load and refused if it differs.
pub const HOST_ABI: i32 = 1;

/// What a view kind gets when one of its nodes first appears.
pub struct ViewCtx {
    /// The node's full id ("modId:panel/widgetId").
    pub id: String,
    pub kind: String,
    events: Events,
}

impl ViewCtx {
    /// A handle that sends events to the node's Kotlin handler (`onEvent(name, data)`); keep it in the view.
    pub fn emitter(&self) -> Emitter {
        Emitter { id: self.id.clone(), events: self.events.clone() }
    }
}

/// Sends events to the mod. Delivered with the next frame's pollEvents, on Minecraft's render thread.
#[derive(Clone)]
pub struct Emitter {
    id: String,
    events: Events,
}

impl Emitter {
    pub fn emit(&self, name: &str, data: Value) {
        self.events.borrow_mut().push(UiEvent::new("native", self.id.clone()).with(json!({ "name": name, "data": data })));
    }
}

/// A live view in a panel.
pub struct NativeView {
    pub view: AnyView,
    /// Called when the mod sends new props for the node (the first props go to the factory).
    pub set_props: Option<Box<dyn FnMut(&Value, &mut Window, &mut App)>>,
    /// Focused when the mod focuses the node (PanelHandle.focus); None focuses the slot itself.
    pub focus: Option<FocusHandle>,
}

impl NativeView {
    pub fn new(view: impl Into<AnyView>) -> Self {
        Self { view: view.into(), set_props: None, focus: None }
    }
    pub fn on_props(mut self, f: impl FnMut(&Value, &mut Window, &mut App) + 'static) -> Self {
        self.set_props = Some(Box::new(f));
        self
    }
    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }
}

/// Builds a view for a new node from its first props.
pub type Factory = fn(&ViewCtx, &Value, &mut Window, &mut App) -> NativeView;

static REGISTRY: Mutex<Vec<(String, Factory)>> = Mutex::new(Vec::new());

/// Registers (or replaces) a view kind. Call before the host's first frame, e.g. from an extended host's JNI_OnLoad.
pub fn register_view(kind: &str, factory: Factory) {
    let mut r = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    r.retain(|(k, _)| k != kind);
    r.push((kind.to_string(), factory));
}

pub fn factory(kind: &str) -> Option<Factory> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| k == kind).map(|(_, f)| *f)
}

/// Registered kinds, for Kotlin's nativeViewKinds().
pub fn kinds() -> Vec<String> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, _)| k.clone()).collect()
}

/// panel-lib's own kinds; an extended host may replace them.
pub fn register_builtins() {
    if factory(SAMPLE).is_none() {
        register_view(SAMPLE, sample);
    }
}

pub(crate) fn new_ctx(id: &str, kind: &str, events: Events) -> ViewCtx {
    ViewCtx { id: id.to_string(), kind: kind.to_string(), events }
}

// ---- "panel-lib.sample": the slot's test view. Click focuses it; Up/Down change the count (emits "count");
// Enter emits "submit"; Escape first clears the selection (handled here), and only then reaches panel-lib.

pub const SAMPLE: &str = "panel-lib.sample";

struct Sample {
    focus: FocusHandle,
    label: String,
    count: i64,
    selected: bool,
    emitter: Emitter,
}

fn sample(ctx: &ViewCtx, props: &Value, _: &mut Window, cx: &mut App) -> NativeView {
    let label = props.get("label").and_then(Value::as_str).unwrap_or("sample").to_string();
    let count = props.get("count").and_then(Value::as_i64).unwrap_or(0);
    let emitter = ctx.emitter();
    let view = cx.new(|cx| Sample { focus: cx.focus_handle(), label, count, selected: false, emitter });
    let focus = view.read(cx).focus.clone();
    let v = view.clone();
    NativeView::new(view)
        .focus(focus)
        .on_props(move |props, _, cx| {
            v.update(cx, |s, cx| {
                if let Some(l) = props.get("label").and_then(Value::as_str) {
                    s.label = l.to_string();
                }
                cx.notify();
            })
        })
}

impl Focusable for Sample {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Sample {
    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "up" | "down" => {
                self.count += if e.keystroke.key == "up" { 1 } else { -1 };
                self.emitter.emit("count", json!(self.count));
            }
            "enter" => self.emitter.emit("submit", json!(self.count)),
            "escape" if self.selected => self.selected = false,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Sample {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let t = cx.theme();
        let (border, dim) = (if self.selected { t.ring } else { t.border }, t.muted_foreground);
        div()
            .id("panel-lib-sample")
            .track_focus(&self.focus)
            .key_context("PanelLibSample")
            .on_key_down(cx.listener(Self::on_key))
            .on_click(cx.listener(|s, _, window, cx| {
                s.selected = true;
                window.focus(&s.focus, cx);
                cx.notify();
            }))
            .size_full()
            .min_h(px(60.))
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap(px(4.))
            .border_1()
            .border_color(border)
            .rounded(t.radius)
            .child(div().child(format!("{} · {}", self.label, self.count)))
            .child(div().text_color(dim).text_xs().child(if focused { "focused: Up/Down, Enter, Escape" } else { "click to focus" }))
    }
}

#[cfg(test)]
mod tests {
    use super::HOST_ABI;
    use std::path::Path;

    #[test]
    fn host_abi_matches_java() {
        let java_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fabric/src/main/java/dev/harrison/panellibgpui/bridge/Native.java");
        let src = std::fs::read_to_string(&java_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", java_path.display()));
        let java_abi: i32 = src
            .lines()
            .find_map(|line| {
                let rest = line.trim().strip_prefix("public static final int HOST_ABI = ")?;
                rest.trim_end_matches(';').trim().parse().ok()
            })
            .expect("Native.java must define `public static final int HOST_ABI = <N>;`");
        assert_eq!(HOST_ABI, java_abi, "Rust native_view::HOST_ABI ({HOST_ABI}) != Java Native.HOST_ABI ({java_abi})");
    }
}
