//! Host: owns the embedded gpui app + overlay window and translates GLFW-style input into gpui events.
//! Everything runs on the thread that owns the GL context (Minecraft's render thread).
use crate::{
    assets::Assets,
    model::{Events, UiModel},
    overlay::{Overlay, TOOLBAR_H},
    protocol::{Command, UiTree},
};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, CursorStyle, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta,
    ScrollEvent, ScrollSource, Size, TouchPhase, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    
    point, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};
use gpui_embedded::{EmbeddedApp, EmbeddedHost};
use std::{cell::RefCell, ffi::c_void, rc::Rc, time::{Duration, Instant}};

struct HostServices;
impl EmbeddedHost for HostServices {}

pub struct Host {
    app: EmbeddedApp,
    window: AnyWindowHandle,
    overlay: Entity<Overlay>,
    events: Events,
    viewport: (Size<Pixels>, f32),
    mouse: Point<Pixels>,
    pressed: Option<MouseButton>,
    /// Bitmask of currently held mouse buttons (bit `1 << b` for GLFW button `b` in 0..=2) whose press started on UI.
    pressed_buttons: u8,
    modifiers: Modifiers,
    last_click: Option<(Instant, Point<Pixels>, MouseButton, usize)>,
    last_tree_json: String,
    /// The tree asks for a drawn pointer: every mouse move repaints.
    cursor: bool,
    pub frames: u64,
    prof: Prof,
    gl_finish: Option<unsafe extern "C" fn()>,
}

fn mods(bits: i32) -> Modifiers {
    Modifiers {
        shift: bits & 1 != 0,
        control: bits & 2 != 0,
        alt: bits & 4 != 0,
        platform: bits & 8 != 0,
        function: false,
    }
}

fn button(b: i32) -> Option<MouseButton> {
    match b {
        0 => Some(MouseButton::Left),
        1 => Some(MouseButton::Right),
        2 => Some(MouseButton::Middle),
        _ => None,
    }
}

/// GLFW key code -> (gpui key name, printable).
fn key_name(k: i32) -> Option<(String, bool)> {
    let named = |s: &str| Some((s.to_string(), false));
    match k {
        32 => Some(("space".into(), true)),
        39 => Some(("'".into(), true)),
        44 => Some((",".into(), true)),
        45 => Some(("-".into(), true)),
        46 => Some((".".into(), true)),
        47 => Some(("/".into(), true)),
        48..=57 => Some((((b'0' + (k - 48) as u8) as char).to_string(), true)),
        59 => Some((";".into(), true)),
        61 => Some(("=".into(), true)),
        65..=90 => Some((((b'a' + (k - 65) as u8) as char).to_string(), true)),
        91 => Some(("[".into(), true)),
        92 => Some(("\\".into(), true)),
        93 => Some(("]".into(), true)),
        96 => Some(("\u{60}".into(), true)),
        256 => named("escape"),
        257 | 335 => named("enter"),
        258 => named("tab"),
        259 => named("backspace"),
        260 => named("insert"),
        261 => named("delete"),
        262 => named("right"),
        263 => named("left"),
        264 => named("down"),
        265 => named("up"),
        266 => named("pageup"),
        267 => named("pagedown"),
        268 => named("home"),
        269 => named("end"),
        290..=301 => Some((format!("f{}", k - 289), false)),
        _ => None,
    }
}

impl Host {
    /// # Safety
    /// A GL 3.2+ core context must be current on this thread, and stay current for every later call.
    pub unsafe fn new(loader: &mut dyn FnMut(&str) -> *const c_void, logical: Size<Pixels>, scale: f32) -> anyhow::Result<Self> {
        crate::native_view::register_builtins();
        let finish = loader("glFinish");
        let gl_finish = (!finish.is_null()).then(|| unsafe { std::mem::transmute::<*const c_void, unsafe extern "C" fn()>(finish) });
        let app = unsafe { EmbeddedApp::new(Rc::new(HostServices), Assets, loader) };
        app.set_default_viewport(logical, scale);
        let events: Events = Rc::new(RefCell::new(Vec::new()));
        let overlay_slot: Rc<RefCell<Option<Entity<Overlay>>>> = Rc::default();
        let window = app.update(|cx| -> anyhow::Result<AnyWindowHandle> {
            gpui_component::init(cx);
            // Inter for the UI (like panel-lib) and Font Awesome for inline icon glyphs (see widgets::rich).
            let fonts: Vec<std::borrow::Cow<'static, [u8]>> = vec![
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/fa-solid-900.ttf")),
                // OpenMono (SIL OFL 1.1), subset to Latin and symbols, for themes that ask for it.
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/OpenMono-Regular.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/OpenMono-Medium.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/OpenMono-SemiBold.ttf")),
            ];
            if let Err(e) = cx.text_system().add_fonts(fonts) {
                log::warn!("bundled fonts failed to load: {e}");
            }
            Theme::change(ThemeMode::Dark, None, cx);
            // Through Theme::update, so the derived tokens (which Root and the dock paint) follow the colors.
            Theme::update(cx, |theme| {
                theme.font_size = px(13.);
                theme.font_family = "Inter".into();
                // Root paints the theme background over the whole window; keep the game visible.
                theme.colors.background = gpui::transparent_black();
            });
            let events = events.clone();
            let slot = overlay_slot.clone();
            let handle = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: logical })),
                    titlebar: None,
                    focus: true,
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                move |window, cx| {
                    let model = cx.new(|_| UiModel::new(events));
                    let overlay = cx.new(|cx| Overlay::new(model, window, cx));
                    *slot.borrow_mut() = Some(overlay.clone());
                    cx.new(|cx| Root::new(overlay, window, cx))
                },
            )?;
            Ok(handle.into())
        })?;
        let overlay = overlay_slot.borrow_mut().take().ok_or_else(|| anyhow::anyhow!("overlay view not created"))?;
        app.set_active(window, true);
        log::info!(target: "panel_host", "gpui overlay ready ({}x{} @{scale})", f32::from(logical.width), f32::from(logical.height));
        Ok(Self {
            app,
            window,
            overlay,
            events,
            viewport: (logical, scale),
            mouse: point(px(-1.), px(-1.)),
            pressed: None,
            pressed_buttons: 0,
            modifiers: Modifiers::default(),
            last_click: None,
            last_tree_json: String::new(),
            cursor: false,
            frames: 0,
            prof: Prof::default(),
            gl_finish,
        })
    }

    pub fn set_tree_json(&mut self, json: &str) -> anyhow::Result<()> {
        if json == self.last_tree_json {
            return Ok(());
        }
        let t0 = std::time::Instant::now();
        let tree: UiTree = serde_json::from_str(json)?;
        self.cursor = tree.cursor;
        let t1 = std::time::Instant::now();
        self.last_tree_json = json.to_string();
        let (overlay, w) = (self.overlay.clone(), self.window);
        self.app.update(|cx| {
            let _ = w.update(cx, |_, window, cx| overlay.update(cx, |o, cx| o.set_tree(tree, window, cx)));
        });
        self.prof.add(0, t1 - t0);
        self.prof.add(1, t1.elapsed());
        self.prof.json_kb = json.len() as f32 / 1024.;
        Ok(())
    }

    /// Layout operations (dock / float / presets / export-import). Returns JSON for queries.
    pub fn command_json(&mut self, json: &str) -> anyhow::Result<Option<String>> {
        let cmd: Command = serde_json::from_str(json)?;
        if let Command::Profile { gpu } = cmd {
            self.prof.gpu = gpu;
            return Ok(None);
        }
        let (overlay, w) = (self.overlay.clone(), self.window);
        Ok(self.app.update(|cx| w.update(cx, |_, window, cx| overlay.update(cx, |o, cx| o.command(cmd, window, cx))).ok().flatten()))
    }

    pub fn drain_events_json(&mut self) -> Option<String> {
        let evs: Vec<_> = self.events.borrow_mut().drain(..).collect();
        if evs.is_empty() { None } else { serde_json::to_string(&evs).ok() }
    }

    /// New scenes painted so far; unchanged after a frame that only re-presented the last one.
    pub fn scenes_drawn(&self) -> u64 {
        self.app.scenes_drawn(self.window)
    }

    /// Free GPU sprite-atlas entries for any replaced/removed native images and refresh the window if images changed.
    /// Must run on the render thread (the thread owning gpui and the GL context).
    pub fn sync_native_images(&mut self) {
        let (dirty, dropped) = crate::native_view::take_image_updates();
        if !dirty && dropped.is_empty() {
            return;
        }
        let w = self.window;
        self.app.update(|cx| {
            let _ = w.update(cx, |_, window, _| {
                for old in dropped {
                    let _ = window.drop_image(old);
                }
                if dirty {
                    window.refresh();
                }
            });
        });
    }

    /// Pump gpui's main-thread queue and draw (or re-present) the overlay into the bound framebuffer.
    pub fn frame(&mut self, w: f32, h: f32, scale: f32) {
        self.sync_native_images();
        let logical = size(px(w), px(h));
        if (logical, scale) != self.viewport {
            self.viewport = (logical, scale);
            self.app.set_viewport(self.window, logical, scale);
        }
        let t0 = std::time::Instant::now();
        self.app.pump(Duration::from_millis(4));
        let t1 = std::time::Instant::now();
        self.app.frame(self.window, false);
        let frame_dur = t1.elapsed();
        let gl = self.app.last_render_timings();
        let gl_total = if gl.drew { gl.total() } else { Duration::ZERO };
        self.prof.add(2, t1 - t0);
        self.prof.add(3, frame_dur);
        self.prof.add(5, frame_dur.saturating_sub(gl_total));
        if gl.drew {
            self.prof.add(6, gl.save);
            self.prof.add(7, gl.pack);
            self.prof.add(8, gl.upload);
            self.prof.add(9, gl.exec);
            self.prof.add(10, gl.restore);
            self.prof.data_kb = gl.data_bytes as f32 / 1024.;
        }
        if self.prof.gpu {
            let t2 = std::time::Instant::now();
            unsafe { self.gl_finish() };
            self.prof.add(4, t2.elapsed());
        }
        self.frames += 1;
    }

    fn dispatch(&mut self, input: PlatformInput) -> bool {
        self.app.dispatch_input(self.window, input)
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = point(px(x), px(y));
        let ev = MouseMoveEvent { position: self.mouse, pressed_button: self.pressed, modifiers: self.modifiers };
        self.dispatch(PlatformInput::MouseMove(ev));
        if self.cursor {
            let w = self.window;
            self.app.update(|cx| {
                let _ = w.update(cx, |_, window, _| window.refresh());
            });
        }
    }

    pub fn mouse_button(&mut self, b: i32, pressed: bool, mod_bits: i32) -> bool {
        let Some(button) = button(b) else { return false };
        self.modifiers = mods(mod_bits);
        if pressed {
            let now = Instant::now();
            let count = match self.last_click {
                Some((t, p, lb, n))
                    if lb == button
                        && now.duration_since(t) < Duration::from_millis(450)
                        && f32::from(p.x - self.mouse.x).abs() < 4.
                        && f32::from(p.y - self.mouse.y).abs() < 4. => n + 1,
                _ => 1,
            };
            self.last_click = Some((now, self.mouse, button, count));
            self.pressed_buttons |= 1 << (b as u8);
            self.pressed = Some(button);
            self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: self.mouse,
                modifiers: self.modifiers,
                click_count: count,
                first_mouse: false,
            }))
        } else {
            let count = self.last_click.map_or(1, |c| c.3);
            self.pressed_buttons &= !(1 << (b as u8));
            self.pressed = if self.pressed_buttons & 1 != 0 {
                Some(MouseButton::Left)
            } else if self.pressed_buttons & 2 != 0 {
                Some(MouseButton::Right)
            } else if self.pressed_buttons & 4 != 0 {
                Some(MouseButton::Middle)
            } else {
                None
            };
            self.dispatch(PlatformInput::MouseUp(MouseUpEvent { button, position: self.mouse, modifiers: self.modifiers, click_count: count }))
        }
    }

    pub fn scroll(&mut self, dx: f32, dy: f32) -> bool {
        self.dispatch(PlatformInput::Scroll(ScrollEvent {
            position: self.mouse,
            delta: ScrollDelta::Lines(point(dx, dy)),
            modifiers: self.modifiers,
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        }))
    }

    /// action: 0 release, 1 press, 2 repeat (GLFW).
    pub fn key(&mut self, key: i32, action: i32, mod_bits: i32) -> bool {
        self.modifiers = mods(mod_bits);
        let Some((name, printable)) = key_name(key) else { return false };
        // Plain printable keys arrive as characters (text input); only send them as keystrokes with a
        // command modifier, so bindings like secondary-a / ctrl-c work without double-typing.
        let m = self.modifiers;
        if printable && !(m.control || m.alt || m.platform) {
            return false;
        }
        let keystroke = Keystroke { modifiers: m, key: name, key_char: None };
        if action == 0 {
            self.dispatch(PlatformInput::KeyUp(KeyUpEvent { keystroke }))
        } else {
            self.dispatch(PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: action == 2, prefer_character_input: false }))
        }
    }

    pub fn text(&mut self, s: &str) -> bool {
        if self.has_modal() {
            return false;
        }
        self.app.insert_text(self.window, s)
    }

    fn has_modal(&self) -> bool {
        let o = self.overlay.clone();
        self.app.update(|cx| o.read(cx).model.read(cx).tree.modal.is_some())
    }

    /// The game panel's rectangle (logical px) while panels are docked, so Minecraft can render into
    /// exactly that area; None when nothing is docked (the game fills the window).
    pub fn game_viewport(&self) -> Option<[f32; 4]> {
        let o = self.overlay.clone();
        self.app.update(|cx| {
            let ov = o.read(cx);
            let b = ov.game_bounds.get();
            (ov.any_docked() && b.size.width > px(16.) && b.size.height > px(16.))
                .then(|| [f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)])
        })
    }

    /// UI surfaces (occluding hitboxes), active drags / held UI buttons, and the dock area outside the game panel.
    pub fn wants_mouse(&self, x: f32, y: f32) -> bool {
        if self.pressed_buttons != 0 {
            return true;
        }
        let p = point(px(x), px(y));
        if self.blocks_mouse_at(p) {
            return true;
        }
        let o = self.overlay.clone();
        self.app.update(|cx| {
            let ov = o.read(cx);
            if ov.drag.is_some() || cx.has_active_drag() {
                return true;
            }
            ov.any_docked() && y >= TOOLBAR_H && !ov.game_bounds.get().contains(&p)
        })
    }

    /// True when a UI surface (an occluding hitbox of the last frame) covers `p`: see [Overlay::probe].
    fn blocks_mouse_at(&self, p: Point<Pixels>) -> bool {
        let o = self.overlay.clone();
        let probe = self.app.update(|cx| o.read(cx).probe.clone());
        let Some(hitbox) = probe.borrow().clone() else { return false };
        let w = self.window;
        self.app.update(|cx| w.update(cx, |_, window, _| !hitbox.is_hovered_at(p, window)).unwrap_or(false))
    }

    /// True while keyboard focus is inside a native view: keys then go to gpui before panel-lib's own (Escape...).
    pub fn native_focused(&self) -> bool {
        let (o, w) = (self.overlay.clone(), self.window);
        self.app.update(|cx| {
            w.update(cx, |_, window, cx| {
                let model = o.read(cx).model.clone();
                model.read(cx).native_focused(window, cx)
            })
            .unwrap_or(false)
        })
    }

    pub fn wants_keyboard(&self) -> bool {
        !self.has_modal() && self.app.wants_text_input(self.window)
    }

    pub fn cursor(&self) -> i32 {
        match self.app.cursor_style() {
            CursorStyle::IBeam | CursorStyle::IBeamCursorForVerticalLayout => 1,
            CursorStyle::PointingHand => 2,
            CursorStyle::ResizeLeftRight | CursorStyle::ResizeColumn | CursorStyle::ResizeLeft | CursorStyle::ResizeRight => 3,
            CursorStyle::ResizeUpDown | CursorStyle::ResizeRow | CursorStyle::ResizeUp | CursorStyle::ResizeDown => 4,
            CursorStyle::Crosshair => 5,
            _ => 0,
        }
    }

    /// Drop keyboard focus (called when the player clicks into the game).
    pub fn blur(&mut self) {
        let w = self.window;
        self.app.update(|cx| {
            let _ = w.update(cx, |_, window, cx| window.blur(cx));
        });
        self.pressed = None;
        self.pressed_buttons = 0;
    }

    /// Whether a UI surface covers (x, y): the probe hitbox's answer, for debugging the pass-through.
    pub fn debug_hitboxes(&self) -> Vec<String> {
        let o = self.overlay.clone();
        let probe = self.app.update(|cx| o.read(cx).probe.clone());
        vec![format!("probe {:?}", probe.borrow().as_ref().map(|h| h.bounds))]
    }

    pub fn top_panel(&self) -> Option<String> {
        let o = self.overlay.clone();
        self.app.update(|cx| o.read(cx).top_panel())
    }

    pub fn debug_json(&self) -> String {
        let o = self.overlay.clone();
        let (positions, order, menu, drag, dock) = self.app.update(|cx| {
            let o = o.read(cx);
            let pos: serde_json::Map<String, serde_json::Value> =
                o.positions.iter().map(|(k, v)| (k.clone(), serde_json::json!([f32::from(v.x), f32::from(v.y)]))).collect();
            (pos, o.order.clone(), o.open_menu.clone(), o.drag.as_ref().map(|d| d.0.clone()), o.debug(cx))
        });
        serde_json::json!({
            "frames": self.frames,
            "viewport": [f32::from(self.viewport.0.width), f32::from(self.viewport.0.height), self.viewport.1],
            "mouse": [f32::from(self.mouse.x), f32::from(self.mouse.y)],
            "wantsMouseAtCursor": self.wants_mouse(f32::from(self.mouse.x), f32::from(self.mouse.y)),
            "wantsKeyboard": self.wants_keyboard(),
            "cursor": self.cursor(),
            "positions": positions,
            "order": order,
            "openMenu": menu,
            "dragging": drag,
            "dock": dock,
            "profile": self.prof.json(),
        })
        .to_string()
    }

    pub fn shutdown(self) {
        self.app.shutdown();
    }
}

/// Per-stage timings (exponential moving averages, ms) for debug_json.
#[derive(Default)]
pub struct Prof {
    /// 0 parse, 1 set_tree, 2 pump, 3 frame, 4 gpu_finish,
    /// 5 gpui_draw (frame - gl), 6 gl_save, 7 gl_pack, 8 gl_upload, 9 gl_exec, 10 gl_restore.
    ms: [f32; 11],
    pub json_kb: f32,
    pub data_kb: f32,
    /// Also time a glFinish after each frame (GPU cost of the overlay); toggled by the "profile" command.
    pub gpu: bool,
}

impl Prof {
    fn add(&mut self, i: usize, d: Duration) {
        let v = d.as_secs_f32() * 1000.;
        self.ms[i] = if self.ms[i] == 0. { v } else { self.ms[i] * 0.9 + v * 0.1 };
    }
    fn json(&self) -> serde_json::Value {
        let r = |v: f32| (v * 100.).round() / 100.;
        serde_json::json!({
            "parse": r(self.ms[0]),
            "set_tree": r(self.ms[1]),
            "pump": r(self.ms[2]),
            "frame": r(self.ms[3]),
            "gpui_draw": r(self.ms[5]),
            "gl_save": r(self.ms[6]),
            "gl_pack": r(self.ms[7]),
            "gl_upload": r(self.ms[8]),
            "gl_exec": r(self.ms[9]),
            "gl_restore": r(self.ms[10]),
            "gpu_finish": r(self.ms[4]),
            "tree_kb": r(self.json_kb),
            "data_kb": r(self.data_kb),
            "gpu": self.gpu,
        })
    }
}

impl Host {
    unsafe fn gl_finish(&self) {
        if let Some(f) = self.gl_finish {
            unsafe { f() }
        }
    }
}
