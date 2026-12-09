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
    ParentElement, Render, RenderImage, ScrollDelta, ScrollEvent, StatefulInteractiveElement, Styled, Window, div,
    img, prelude::FluentBuilder as _, px,
};
use gpui_component::ActiveTheme as _;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// The JNI and tree protocol version this host speaks (checked against `Native.HOST_ABI` in Java).
///
/// Contract: bump this constant (and `HOST_ABI` in `fabric/src/main/java/dev/harrison/panellibgpui/bridge/Native.java`)
/// whenever JNI method signatures, the UI tree / command / event JSON protocol, or native-view semantics change
/// incompatibly. Every candidate native library (extended hosts, stock natives mods, and dev builds) is checked
/// against `Native.HOST_ABI` on load and refused if it differs.
pub const HOST_ABI: i32 = 2;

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

// ---- Binary image channel (Kotlin -> native views): keyed RenderImages in straight BGRA8, uploaded once on put.

/// Maximum image width or height accepted by [put_image].
pub const MAX_IMAGE_DIM: u32 = 4096;

#[derive(Default)]
struct ImageRegistry {
    entries: HashMap<String, (Arc<RenderImage>, u64)>,
    /// Replaced or removed images whose GPU sprite-atlas entries must be freed on the render thread.
    dropped: Vec<Arc<RenderImage>>,
}

static IMAGES: LazyLock<Mutex<ImageRegistry>> = LazyLock::new(|| Mutex::new(ImageRegistry::default()));
static IMAGES_GEN: AtomicU64 = AtomicU64::new(0);
static IMAGES_DIRTY: AtomicBool = AtomicBool::new(false);

/// Insert or replace an image for native views under `key`.
///
/// `bgra` must contain at least `width * height * 4` bytes of straight (non-premultiplied) BGRA8 pixels,
/// row-major top-down (matching what gpui's `RenderImage` and polychrome sprite shader expect).
/// Copies the pixels once and builds a `RenderImage` immediately; any previous image under `key` is queued
/// so the host frees its GPU sprite-atlas entry on the render thread. Returns the new per-key generation.
pub fn put_image(key: impl Into<String>, width: u32, height: u32, bgra: &[u8]) -> Result<u64, &'static str> {
    if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return Err("image dimensions must be in 1..=4096");
    }
    let needed = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)).ok_or("image size overflow")?;
    if bgra.len() < needed {
        return Err("buffer shorter than width * height * 4 bytes");
    }
    let pixels = bgra[..needed].to_vec();
    let buf = image::RgbaImage::from_raw(width, height, pixels).ok_or("failed to build image buffer")?;
    let render_img = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));

    let key = key.into();
    let mut reg = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
    let next_gen = reg.entries.get(&key).map_or(1, |(_, g)| g.saturating_add(1));
    if let Some((old, _)) = reg.entries.insert(key, (render_img, next_gen)) {
        reg.dropped.push(old);
    }
    IMAGES_GEN.fetch_add(1, Ordering::Release);
    IMAGES_DIRTY.store(true, Ordering::Release);
    Ok(next_gen)
}

/// Remove the image registered under `key` and schedule its GPU sprite-atlas entry to be freed.
/// Returns `true` if an image was removed.
pub fn remove_image(key: &str) -> bool {
    let mut reg = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
    let Some((old, _)) = reg.entries.remove(key) else { return false };
    reg.dropped.push(old);
    IMAGES_GEN.fetch_add(1, Ordering::Release);
    IMAGES_DIRTY.store(true, Ordering::Release);
    true
}

/// Returns the image currently registered under `key`, if any. Cheap `Arc` clone; paint directly with
/// `gpui::img(image)` or `window.paint_image(...)` without per-frame pixel copies.
pub fn image(key: &str) -> Option<Arc<RenderImage>> {
    IMAGES.lock().unwrap_or_else(|e| e.into_inner()).entries.get(key).map(|(img, _)| Arc::clone(img))
}

/// Per-key generation counter (increments on each [put_image] for `key`; `None` if absent).
/// Views can compare this against a cached value to skip work when their images have not changed.
pub fn image_generation(key: &str) -> Option<u64> {
    IMAGES.lock().unwrap_or_else(|e| e.into_inner()).entries.get(key).map(|(_, g)| *g)
}

/// Global generation counter incremented on every [put_image] or [remove_image].
pub fn images_generation() -> u64 {
    IMAGES_GEN.load(Ordering::Acquire)
}

/// Called on the render thread by `Host`: drains any replaced/removed images to drop from the GPU atlas
/// and reports whether any image changed since the last sync (so the host refreshes its window).
pub(crate) fn take_image_updates() -> (bool, Vec<Arc<RenderImage>>) {
    if !IMAGES_DIRTY.swap(false, Ordering::AcqRel) {
        return (false, Vec::new());
    }
    let mut reg = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
    (true, std::mem::take(&mut reg.dropped))
}

// ---- "panel-lib.sample": the slot's test view. Click focuses it; Up/Down change the count (emits "count");
// Enter emits "submit"; Escape first clears the selection (handled here), and only then reaches panel-lib.

pub const SAMPLE: &str = "panel-lib.sample";

struct Sample {
    focus: FocusHandle,
    label: String,
    count: i64,
    selected: bool,
    image_key: Option<String>,
    emitter: Emitter,
}

fn sample(ctx: &ViewCtx, props: &Value, _: &mut Window, cx: &mut App) -> NativeView {
    let label = props.get("label").and_then(Value::as_str).unwrap_or("sample").to_string();
    let count = props.get("count").and_then(Value::as_i64).unwrap_or(0);
    let image_key = props.get("image").and_then(Value::as_str).map(str::to_string);
    let emitter = ctx.emitter();
    let view = cx.new(|cx| Sample { focus: cx.focus_handle(), label, count, selected: false, image_key, emitter });
    let focus = view.read(cx).focus.clone();
    let v = view.clone();
    NativeView::new(view)
        .focus(focus)
        .on_props(move |props, _, cx| {
            v.update(cx, |s, cx| {
                if let Some(l) = props.get("label").and_then(Value::as_str) {
                    s.label = l.to_string();
                }
                s.image_key = props.get("image").and_then(Value::as_str).map(str::to_string);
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
        let swatch = self.image_key.as_deref().or(Some("demo:swatch")).and_then(image);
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
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                let dy = match e.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y),
                };
                s.emitter.emit("scroll", json!(dy));
                cx.stop_propagation();
            }))
            .size_full()
            .min_h(px(84.))
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap(px(4.))
            .border_1()
            .border_color(border)
            .rounded(t.radius)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .when_some(swatch, |d, s| d.child(img(s).size(px(64.)).rounded(px(3.))))
                    .child(div().child(format!("{} · {}", self.label, self.count))),
            )
            .child(div().text_color(dim).text_xs().child(if focused { "focused: Up/Down, Enter, Escape" } else { "click to focus" }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    #[test]
    fn image_registry_put_replace_remove_and_validate() {
        // Validation errors.
        assert!(put_image("bad:zero", 0, 4, &[0; 16]).is_err());
        assert!(put_image("bad:huge", MAX_IMAGE_DIM + 1, 1, &[0; 4]).is_err());
        assert!(put_image("bad:short", 2, 2, &[0; 15]).is_err());

        let k = "unit:swatch";
        remove_image(k);
        let _ = take_image_updates();
        assert!(image(k).is_none());
        assert!(image_generation(k).is_none());

        let g0 = images_generation();
        let bgra_a = vec![0u8, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255];
        let kg1 = put_image(k, 2, 2, &bgra_a).unwrap();
        assert_eq!(kg1, 1);
        assert_eq!(image_generation(k), Some(1));
        assert!(images_generation() > g0);
        let img1 = image(k).expect("image present after put");
        let (dirty, dropped) = take_image_updates();
        assert!(dirty);
        assert!(dropped.is_empty());

        // Replace queues the old RenderImage for GPU atlas eviction and increments per-key gen.
        let bgra_b = vec![0u8, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255];
        let kg2 = put_image(k, 2, 2, &bgra_b).unwrap();
        assert_eq!(kg2, 2);
        let img2 = image(k).expect("image present after replace");
        assert_ne!(img1.id, img2.id);
        let (dirty, dropped) = take_image_updates();
        assert!(dirty);
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].id, img1.id);

        // Remove drops the remaining image and marks dirty.
        assert!(remove_image(k));
        assert!(!remove_image(k));
        assert!(image(k).is_none());
        assert!(image_generation(k).is_none());
        let (dirty, dropped) = take_image_updates();
        assert!(dirty);
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].id, img2.id);
    }
}
