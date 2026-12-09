//! JNI surface for dev.harrison.panellibgpui.bridge.Native (Kotlin object with @JvmStatic external funs).
//! All calls arrive on Minecraft's render thread. Panics are caught at the boundary and disable the host.
use crate::{gl_loader::GlLoader, host::Host, offscreen::Offscreen};
use gpui::{px, size};
use jni::{
    JNIEnv, JavaVM, NativeMethod,
    objects::{JByteBuffer, JClass, JString},
    sys::{JNI_ERR, JNI_FALSE, JNI_TRUE, JNI_VERSION_1_8, jboolean, jfloat, jint, jlong, jstring},
};
use std::{cell::RefCell, ffi::c_void, panic::AssertUnwindSafe};

#[derive(Default)]
struct Pending {
    tree: Option<String>,
    commands: Vec<String>,
}

impl Pending {
    fn set_tree(&mut self, json: String) {
        self.tree = Some(json);
    }

    /// Queue fire-and-forget commands issued before Host::new; skip synchronous queries (export/focus, which
    /// callers retry or expect an immediate answer from).
    fn push_command(&mut self, json: String) {
        if let Ok(cmd) = serde_json::from_str::<crate::protocol::Command>(&json)
            && matches!(cmd, crate::protocol::Command::Export | crate::protocol::Command::Focus { .. })
        {
            return;
        }
        self.commands.push(json);
    }

    fn apply(self, host: &mut Host) {
        if let Some(tree) = self.tree
            && let Err(e) = host.set_tree_json(&tree)
        {
            log::error!(target: "panel_host", "bad queued UI tree: {e}");
        }
        for cmd in self.commands {
            if let Err(e) = host.command_json(&cmd) {
                log::error!(target: "panel_host", "bad queued command: {e}");
            }
        }
    }
}

enum State {
    Uninit(Pending),
    Ready(Box<Host>),
    Failed,
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State::Uninit(Pending { tree: None, commands: Vec::new() })) };
}

fn guard<R>(default: R, f: impl FnOnce() -> R) -> R {
    match std::panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(e) => {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
            log::error!(target: "panel_host", "panic in native overlay, disabling: {}", msg.unwrap_or_default());
            STATE.with(|s| {
                if let Ok(mut s) = s.try_borrow_mut() {
                    *s = State::Failed;
                }
            });
            default
        }
    }
}

fn with_host<R>(default: R, f: impl FnOnce(&mut Host) -> R) -> R {
    guard(None, || {
        STATE.with(|s| match &mut *s.borrow_mut() {
            State::Ready(h) => Some(f(h)),
            _ => None,
        })
    })
    .unwrap_or(default)
}

fn jstr(env: &mut JNIEnv, s: &JString) -> Option<String> {
    env.get_string(s).ok().map(|s| s.into())
}

fn to_jstring(env: &mut JNIEnv, s: Option<String>) -> jstring {
    match s {
        Some(s) => env.new_string(s).map(|j| j.into_raw()).unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

fn jb(b: bool) -> jboolean {
    if b { JNI_TRUE } else { JNI_FALSE }
}

/// Initialise lazily on the first frame (the GL context is current inside the present hook) and draw.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_frame(_env: JNIEnv, _c: JClass, w: jfloat, h: jfloat, scale: jfloat) -> jboolean {
    crate::logger::init();
    jb(guard(false, || frame(w, h, scale)))
}

fn frame(w: f32, h: f32, scale: f32) -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if matches!(*s, State::Uninit(_)) {
            let pending = match std::mem::replace(&mut *s, State::Failed) {
                State::Uninit(p) => p,
                _ => unreachable!(),
            };
            let made = GlLoader::new().and_then(|loader| unsafe { Host::new(&mut |n| loader.load(n), size(px(w), px(h)), scale) });
            *s = match made {
                Ok(mut h) => {
                    pending.apply(&mut h);
                    State::Ready(Box::new(h))
                }
                Err(e) => {
                    log::error!(target: "panel_host", "overlay init failed: {e:#}");
                    State::Failed
                }
            };
        }
        match &mut *s {
            State::Ready(host) => {
                host.frame(w, h, scale);
                true
            }
            _ => false,
        }
    })
}

thread_local! {
    static OFFSCREEN: RefCell<Option<Offscreen>> = const { RefCell::new(None) };
}

fn present_gen() -> Option<(u64, u64)> {
    STATE.with(|s| match &*s.borrow() {
        State::Ready(host) => Some((host.scenes_drawn(), host.atlas_flushes())),
        _ => None,
    })
}

/// Draw into our own framebuffer (pw x ph device pixels) and read it back into [out], a direct buffer of at least
/// pw * ph * 4 bytes: RGBA8, premultiplied alpha, bottom row first. For hosts without a GL default framebuffer.
/// Returns 0 on failure, 1 when [out] holds a new frame, 2 when gpui only re-presented the last scene, so [out] was
/// left as is (unless [force]).
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_frameOffscreen(
    env: JNIEnv,
    _c: JClass,
    w: jfloat,
    h: jfloat,
    scale: jfloat,
    pw: jint,
    ph: jint,
    out: JByteBuffer,
    force: jboolean,
) -> jint {
    crate::logger::init();
    let (Ok(ptr), Ok(cap)) = (env.get_direct_buffer_address(&out), env.get_direct_buffer_capacity(&out)) else {
        return 0;
    };
    if pw <= 0 || ph <= 0 || cap < (pw as usize) * (ph as usize) * 4 {
        return 0;
    }
    guard(0, || {
        OFFSCREEN.with(|o| {
            let mut o = o.borrow_mut();
            if o.is_none() {
                match GlLoader::new().and_then(|loader| Offscreen::new(&mut |n| loader.load(n))) {
                    Ok(made) => *o = Some(made),
                    Err(e) => {
                        log::error!(target: "panel_host", "offscreen target failed: {e:#}");
                        return 0;
                    }
                }
            }
            let target = o.as_mut().unwrap();
            if let Err(e) = target.begin(pw, ph) {
                log::error!(target: "panel_host", "{e:#}");
                return 0;
            }
            let before = present_gen();
            if !frame(w, h, scale) {
                target.unbind();
                return 0;
            }
            if force == JNI_FALSE && before.is_some() && before == present_gen() {
                target.unbind();
                return 2;
            }
            target.read(unsafe { std::slice::from_raw_parts_mut(ptr, cap) });
            1
        })
    })
}

/// The host's GetProcAddress for the GL context it made current (e.g. SDL_GL_GetProcAddress). Call before the
/// first frame.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_setGlProcAddress(_env: JNIEnv, _c: JClass, f: jlong) {
    crate::gl_loader::set_host_get_proc(f as usize);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_setTree(mut env: JNIEnv, _c: JClass, json: JString) {
    let Some(json) = jstr(&mut env, &json) else { return };
    guard((), || {
        STATE.with(|s| match &mut *s.borrow_mut() {
            State::Uninit(p) => p.set_tree(json),
            State::Ready(h) => {
                if let Err(e) = h.set_tree_json(&json) {
                    log::error!(target: "panel_host", "bad UI tree: {e}");
                }
            }
            State::Failed => {}
        })
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_pollEvents(mut env: JNIEnv, _c: JClass) -> jstring {
    let s = with_host(None, |h| h.drain_events_json());
    to_jstring(&mut env, s)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_mouseMove(_env: JNIEnv, _c: JClass, x: jfloat, y: jfloat) {
    with_host((), |h| h.mouse_move(x, y))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_mouseButton(_env: JNIEnv, _c: JClass, button: jint, pressed: jboolean, mods: jint) -> jboolean {
    jb(with_host(false, |h| h.mouse_button(button, pressed != 0, mods)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_scroll(_env: JNIEnv, _c: JClass, dx: jfloat, dy: jfloat) -> jboolean {
    jb(with_host(false, |h| h.scroll(dx, dy)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_key(_env: JNIEnv, _c: JClass, key: jint, action: jint, mods: jint) -> jboolean {
    jb(with_host(false, |h| h.key(key, action, mods)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_text(mut env: JNIEnv, _c: JClass, s: JString) -> jboolean {
    let Some(s) = jstr(&mut env, &s) else { return JNI_FALSE };
    jb(with_host(false, |h| h.text(&s)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_wantsMouse(_env: JNIEnv, _c: JClass, x: jfloat, y: jfloat) -> jboolean {
    jb(with_host(false, |h| h.wants_mouse(x, y)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_wantsKeyboard(_env: JNIEnv, _c: JClass) -> jboolean {
    jb(with_host(false, |h| h.wants_keyboard()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_cursor(_env: JNIEnv, _c: JClass) -> jint {
    with_host(0, |h| h.cursor())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_blur(_env: JNIEnv, _c: JClass) {
    with_host((), |h| h.blur())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_topPanel(mut env: JNIEnv, _c: JClass) -> jstring {
    let s = with_host(None, |h| h.top_panel());
    to_jstring(&mut env, s)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_debug(mut env: JNIEnv, _c: JClass) -> jstring {
    let s = guard(None, || {
        STATE.with(|s| match &*s.borrow() {
            State::Ready(h) => Some(h.debug_json()),
            State::Uninit(_) => Some("{\"state\":\"uninit\"}".into()),
            State::Failed => Some("{\"state\":\"failed\"}".into()),
        })
    });
    to_jstring(&mut env, s)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_shutdown(_env: JNIEnv, _c: JClass) {
    guard((), || {
        STATE.with(|s| {
            if let State::Ready(h) = std::mem::replace(&mut *s.borrow_mut(), State::Failed) {
                h.shutdown();
            }
        })
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_command(mut env: JNIEnv, _c: JClass, json: JString) -> jstring {
    let Some(json) = jstr(&mut env, &json) else { return std::ptr::null_mut() };
    let s = guard(None, || {
        STATE.with(|s| match &mut *s.borrow_mut() {
            State::Uninit(p) => {
                p.push_command(json);
                None
            }
            State::Ready(h) => match h.command_json(&json) {
                Ok(r) => r,
                Err(e) => {
                    log::error!(target: "panel_host", "bad command: {e}");
                    None
                }
            },
            State::Failed => None,
        })
    });
    to_jstring(&mut env, s)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_harrison_panellibgpui_bridge_Native_gameViewport(mut env: JNIEnv, _c: JClass) -> jstring {
    let s = with_host(None, |h| h.game_viewport().map(|[x, y, w, h]| format!("{x},{y},{w},{h}")));
    to_jstring(&mut env, s)
}

/// Hot reload: each freshly loaded copy of this library binds Native's methods to itself. JNI resolves a
/// native method once and keeps that binding, so without RegisterNatives a second System.load of a new
/// copy would keep calling into the old one.
#[cfg(feature = "jni-onload")]
#[unsafe(no_mangle)]
pub extern "system" fn JNI_OnLoad(vm: JavaVM, _reserved: *mut c_void) -> jint {
    on_load(vm)
}

/// Binds Native.java's methods to this library. An extended host (see native_view) depends on panel_host with
/// `default-features = false`, registers its views in its own JNI_OnLoad and returns this.
pub fn on_load(vm: JavaVM) -> jint {
    let Ok(mut env) = vm.get_env() else { return JNI_ERR };
    macro_rules! m {
        ($name:literal, $sig:literal, $f:ident) => {
            NativeMethod { name: $name.into(), sig: $sig.into(), fn_ptr: $f as *mut c_void }
        };
    }
    let methods = [
        m!("frame", "(FFF)Z", Java_dev_harrison_panellibgpui_bridge_Native_frame),
        m!("frameOffscreen", "(FFFIILjava/nio/ByteBuffer;Z)I", Java_dev_harrison_panellibgpui_bridge_Native_frameOffscreen),
        m!("setGlProcAddress", "(J)V", Java_dev_harrison_panellibgpui_bridge_Native_setGlProcAddress),
        m!("setTree", "(Ljava/lang/String;)V", Java_dev_harrison_panellibgpui_bridge_Native_setTree),
        m!("pollEvents", "()Ljava/lang/String;", Java_dev_harrison_panellibgpui_bridge_Native_pollEvents),
        m!("mouseMove", "(FF)V", Java_dev_harrison_panellibgpui_bridge_Native_mouseMove),
        m!("mouseButton", "(IZI)Z", Java_dev_harrison_panellibgpui_bridge_Native_mouseButton),
        m!("scroll", "(FF)Z", Java_dev_harrison_panellibgpui_bridge_Native_scroll),
        m!("key", "(III)Z", Java_dev_harrison_panellibgpui_bridge_Native_key),
        m!("text", "(Ljava/lang/String;)Z", Java_dev_harrison_panellibgpui_bridge_Native_text),
        m!("wantsMouse", "(FF)Z", Java_dev_harrison_panellibgpui_bridge_Native_wantsMouse),
        m!("wantsKeyboard", "()Z", Java_dev_harrison_panellibgpui_bridge_Native_wantsKeyboard),
        m!("cursor", "()I", Java_dev_harrison_panellibgpui_bridge_Native_cursor),
        m!("blur", "()V", Java_dev_harrison_panellibgpui_bridge_Native_blur),
        m!("topPanel", "()Ljava/lang/String;", Java_dev_harrison_panellibgpui_bridge_Native_topPanel),
        m!("debug", "()Ljava/lang/String;", Java_dev_harrison_panellibgpui_bridge_Native_debug),
        m!("shutdown", "()V", Java_dev_harrison_panellibgpui_bridge_Native_shutdown),
        m!("command", "(Ljava/lang/String;)Ljava/lang/String;", Java_dev_harrison_panellibgpui_bridge_Native_command),
        m!("gameViewport", "()Ljava/lang/String;", Java_dev_harrison_panellibgpui_bridge_Native_gameViewport),
        m!("hostAbi", "()I", native_host_abi),
        m!("nativeViewKinds", "()Ljava/lang/String;", native_view_kinds),
        m!("nativeFocused", "()Z", native_focused),
        m!("putNativeImage", "(Ljava/lang/String;IILjava/nio/ByteBuffer;)Z", native_put_image),
        m!("removeNativeImage", "(Ljava/lang/String;)Z", native_remove_image),
    ];
    match env.register_native_methods("dev/harrison/panellibgpui/bridge/Native", &methods) {
        Ok(()) => JNI_VERSION_1_8,
        Err(e) => {
            eprintln!("[panel-gpui] RegisterNatives failed: {e}");
            let _ = env.exception_clear();
            JNI_VERSION_1_8
        }
    }
}

/// The ABI this library was built for (native_view::HOST_ABI); Native.java refuses an extended host that differs.
extern "system" fn native_host_abi(_env: JNIEnv, _c: JClass) -> jint {
    crate::native_view::HOST_ABI
}

/// JSON array of the registered native view kinds.
extern "system" fn native_view_kinds(mut env: JNIEnv, _c: JClass) -> jstring {
    crate::native_view::register_builtins();
    let kinds = serde_json::to_string(&crate::native_view::kinds()).ok();
    to_jstring(&mut env, kinds)
}

extern "system" fn native_focused(_env: JNIEnv, _c: JClass) -> jboolean {
    jb(with_host(false, |h| h.native_focused()))
}

/// Register or replace a binary BGRA8 image for native views. Safe to call before the first frame (and from any
/// thread: gpui atlas eviction + refresh happen on the render thread immediately if ready, else on the next frame).
extern "system" fn native_put_image(mut env: JNIEnv, _c: JClass, key: JString, width: jint, height: jint, bgra: JByteBuffer) -> jboolean {
    let Some(key) = jstr(&mut env, &key) else { return JNI_FALSE };
    if width <= 0 || height <= 0 {
        return JNI_FALSE;
    }
    let (Ok(ptr), Ok(cap)) = (env.get_direct_buffer_address(&bgra), env.get_direct_buffer_capacity(&bgra)) else {
        return JNI_FALSE;
    };
    let Some(needed) = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)) else {
        return JNI_FALSE;
    };
    if ptr.is_null() || cap < needed {
        return JNI_FALSE;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, needed) };
    jb(guard(false, || {
        match crate::native_view::put_image(key, width as u32, height as u32, bytes) {
            Ok(_) => {
                STATE.with(|s| {
                    if let State::Ready(h) = &mut *s.borrow_mut() {
                        h.sync_native_images();
                    }
                });
                true
            }
            Err(e) => {
                log::warn!(target: "panel_host", "putNativeImage rejected: {e}");
                false
            }
        }
    }))
}

extern "system" fn native_remove_image(mut env: JNIEnv, _c: JClass, key: JString) -> jboolean {
    let Some(key) = jstr(&mut env, &key) else { return JNI_FALSE };
    jb(guard(false, || {
        let removed = crate::native_view::remove_image(&key);
        if removed {
            STATE.with(|s| {
                if let State::Ready(h) = &mut *s.borrow_mut() {
                    h.sync_native_images();
                }
            });
        }
        removed
    }))
}

/// Exposed for headless tests: queue a tree / command into the pre-init buffer (as JNI does before the first
/// frame) and replay it into a freshly created `Host`.
pub fn replay_preinit_into(host: &mut Host, tree: Option<String>, commands: Vec<String>) {
    let mut p = Pending::default();
    if let Some(t) = tree {
        p.set_tree(t);
    }
    for c in commands {
        p.push_command(c);
    }
    p.apply(host);
}

#[cfg(test)]
mod tests {
    use super::Pending;

    #[test]
    fn preinit_queue_preserves_order_and_skips_sync_queries() {
        let mut p = Pending::default();
        p.set_tree("{\"first\":1}".into());
        p.set_tree("{\"second\":2}".into());
        p.push_command(r#"{"op":"layout","left":[["a:1"]]}"#.into());
        p.push_command(r#"{"op":"focus","id":"a:1/x"}"#.into());
        p.push_command(r#"{"op":"export"}"#.into());
        p.push_command(r#"{"op":"activate","panel":"a:1"}"#.into());
        assert_eq!(p.tree.as_deref(), Some("{\"second\":2}"));
        assert_eq!(p.commands.len(), 2);
        assert!(p.commands[0].contains("\"layout\""));
        assert!(p.commands[1].contains("\"activate\""));
    }
}
