//! The embedded platform and its public facade, [EmbeddedApp].

use super::{dispatcher::EmbeddedDispatcher, gl_atlas::GlAtlas, gl_renderer::GlRenderer, window::EmbeddedWindow};
use crate::{
    Action, AnyWindowHandle, App, AppCell, AppContext as _, AssetSource, BackgroundExecutor, Bounds,
    ClipboardItem, CursorStyle, DisplayId, DummyKeyboardMapper, ForegroundExecutor, HitboxId, Keymap,
    Menu, MenuItem, PathPromptOptions, Pixels, Platform, PlatformDisplay, PlatformInput,
    PlatformKeyboardLayout, PlatformKeyboardMapper, PlatformTextSystem, Point, RequestFrameOptions,
    Size, Task, WindowAppearance, WindowParams, px,
};
use anyhow::Result;
use futures::channel::oneshot;
use parking_lot::Mutex;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// Services the host application provides to the embedded platform. Called on the main (render) thread.
pub trait EmbeddedHost: 'static {
    /// Current clipboard text.
    fn read_clipboard(&self) -> Option<String> {
        None
    }
    /// Replace the clipboard text.
    fn write_clipboard(&self, _text: String) {}
    /// Open a URL in the user's browser.
    fn open_url(&self, _url: &str) {}
}

#[derive(Debug)]
struct EmbeddedDisplay {
    bounds: Mutex<Bounds<Pixels>>,
    uuid: uuid::Uuid,
}

impl PlatformDisplay for EmbeddedDisplay {
    fn id(&self) -> DisplayId {
        DisplayId(1)
    }
    fn uuid(&self) -> Result<uuid::Uuid> {
        Ok(self.uuid)
    }
    fn bounds(&self) -> Bounds<Pixels> {
        *self.bounds.lock()
    }
}

struct EmbeddedKeyboardLayout;
impl PlatformKeyboardLayout for EmbeddedKeyboardLayout {
    fn id(&self) -> &str {
        "embedded"
    }
    fn name(&self) -> &str {
        "embedded"
    }
}

pub(crate) struct EmbeddedPlatform {
    dispatcher: Arc<EmbeddedDispatcher>,
    background_executor: BackgroundExecutor,
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    display: Rc<EmbeddedDisplay>,
    atlas: Arc<GlAtlas>,
    renderer: Rc<RefCell<GlRenderer>>,
    windows: RefCell<Vec<EmbeddedWindow>>,
    cursor: Cell<CursorStyle>,
    clipboard: RefCell<Option<ClipboardItem>>,
    host: Rc<dyn EmbeddedHost>,
    default_viewport: Cell<(Size<Pixels>, f32)>,
    quit_requested: Cell<bool>,
}

fn create_text_system() -> Arc<dyn PlatformTextSystem> {
    #[cfg(all(target_os = "macos", feature = "font-kit"))]
    {
        return Arc::new(crate::MacTextSystem::new());
    }
    #[cfg(all(any(target_os = "linux", target_os = "freebsd"), any(feature = "x11", feature = "wayland")))]
    {
        return Arc::new(crate::CosmicTextSystem::new());
    }
    #[cfg(target_os = "windows")]
    {
        // DirectWrite needs a D3D11 device for glyph rasterization; the glyphs come back as CPU bitmaps for our
        // GL atlas. The devices are kept for the life of the process.
        match crate::platform::DirectXDevices::new().and_then(|devices| {
            let ts = crate::platform::DirectWriteTextSystem::new(&devices)?;
            std::mem::forget(devices);
            Ok(ts)
        }) {
            Ok(ts) => return Arc::new(ts),
            Err(e) => log::error!("DirectWrite text system unavailable: {e:#}"),
        }
    }
    #[allow(unreachable_code)]
    Arc::new(crate::platform::NoopTextSystem)
}

impl EmbeddedPlatform {
    fn window(&self, handle: AnyWindowHandle) -> Option<EmbeddedWindow> {
        self.windows.borrow().iter().find(|w| w.handle() == handle).cloned()
    }
}

impl Platform for EmbeddedPlatform {
    fn background_executor(&self) -> BackgroundExecutor {
        self.background_executor.clone()
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground_executor.clone()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.text_system.clone()
    }
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        on_finish_launching();
    }
    fn quit(&self) {
        self.quit_requested.set(true);
    }
    fn restart(&self, _binary_path: Option<PathBuf>) {}
    fn activate(&self, _ignoring_other_apps: bool) {}
    fn hide(&self) {}
    fn hide_other_apps(&self) {}
    fn unhide_other_apps(&self) {}
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        vec![self.display.clone()]
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(self.display.clone())
    }
    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.windows.borrow().iter().find(|w| w.0.borrow().active).map(|w| w.handle())
    }
    fn open_window(&self, handle: AnyWindowHandle, options: WindowParams) -> Result<Box<dyn crate::PlatformWindow>> {
        let (default_size, scale) = self.default_viewport.get();
        let mut bounds = options.bounds;
        if default_size.width > px(0.) {
            bounds = Bounds { origin: Point::default(), size: default_size };
        }
        let window = EmbeddedWindow::new(
            handle,
            bounds,
            scale,
            self.display.clone(),
            self.atlas.clone(),
            self.renderer.clone(),
        );
        self.windows.borrow_mut().push(window.clone());
        Ok(Box::new(window))
    }
    fn window_appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }
    fn open_url(&self, url: &str) {
        self.host.open_url(url);
    }
    fn on_open_urls(&self, _callback: Box<dyn FnMut(Vec<String>)>) {}
    fn register_url_scheme(&self, _url: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }
    fn prompt_for_paths(&self, _options: PathPromptOptions) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Ok(None));
        rx
    }
    fn prompt_for_new_path(&self, _directory: &Path, _suggested_name: Option<&str>) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Ok(None));
        rx
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        false
    }
    fn reveal_path(&self, _path: &Path) {}
    fn open_with_system(&self, _path: &Path) {}
    fn on_quit(&self, _callback: Box<dyn FnMut()>) {}
    fn on_reopen(&self, _callback: Box<dyn FnMut()>) {}
    fn set_menus(&self, _menus: Vec<Menu>, _keymap: &Keymap) {}
    fn set_dock_menu(&self, _menu: Vec<MenuItem>, _keymap: &Keymap) {}
    fn on_app_menu_action(&self, _callback: Box<dyn FnMut(&dyn Action)>) {}
    fn on_will_open_app_menu(&self, _callback: Box<dyn FnMut()>) {}
    fn on_validate_app_menu_command(&self, _callback: Box<dyn FnMut(&dyn Action) -> bool>) {}
    fn app_path(&self) -> Result<PathBuf> {
        Ok(std::env::current_exe()?)
    }
    fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf> {
        anyhow::bail!("no auxiliary executable {name} in embedded mode")
    }
    fn set_cursor_style(&self, style: CursorStyle) {
        self.cursor.set(style);
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        false
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, _item: ClipboardItem) {}
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        None
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        if let Some(text) = item.text() {
            self.host.write_clipboard(text);
        }
        *self.clipboard.borrow_mut() = Some(item);
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        if let Some(text) = self.host.read_clipboard() {
            return Some(ClipboardItem::new_string(text));
        }
        self.clipboard.borrow().clone()
    }
    fn write_credentials(&self, _url: &str, _username: &str, _password: &[u8]) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }
    fn read_credentials(&self, _url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }
    fn delete_credentials(&self, _url: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(EmbeddedKeyboardLayout)
    }
    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }
    fn on_keyboard_layout_change(&self, _callback: Box<dyn FnMut()>) {}
}

/// A gpui application hosted inside another program's frame loop and OpenGL context.
///
/// Everything here must be called on the thread that created it (the host's render thread), with the
/// host's GL context current for [EmbeddedApp::new], [EmbeddedApp::frame] and [EmbeddedApp::shutdown].
pub struct EmbeddedApp {
    app: Rc<AppCell>,
    platform: Rc<EmbeddedPlatform>,
}

impl EmbeddedApp {
    /// Create the app. The loader resolves OpenGL entry points of the host context.
    ///
    /// # Safety
    /// The loader must return valid function pointers for the GL context that is current whenever
    /// [EmbeddedApp::frame] runs.
    pub unsafe fn new(
        host: Rc<dyn EmbeddedHost>,
        assets: impl AssetSource,
        gl_loader: &mut dyn FnMut(&str) -> *const std::ffi::c_void,
    ) -> Self {
        let dispatcher = EmbeddedDispatcher::new();
        let atlas = Arc::new(GlAtlas::new());
        let renderer = Rc::new(RefCell::new(unsafe { GlRenderer::new(gl_loader, atlas.clone()) }));
        let platform = Rc::new(EmbeddedPlatform {
            background_executor: BackgroundExecutor::new(dispatcher.clone()),
            foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
            dispatcher,
            text_system: create_text_system(),
            display: Rc::new(EmbeddedDisplay {
                bounds: Mutex::new(Bounds { origin: Point::default(), size: Size { width: px(1920.), height: px(1080.) } }),
                uuid: uuid::Uuid::new_v4(),
            }),
            atlas,
            renderer,
            windows: RefCell::new(Vec::new()),
            cursor: Cell::new(CursorStyle::Arrow),
            clipboard: RefCell::new(None),
            host,
            default_viewport: Cell::new((Size::default(), 1.0)),
            quit_requested: Cell::new(false),
        });
        let app = App::new_app(platform.clone(), Arc::new(assets), Arc::new(crate::app::NullHttpClient));
        Self { app, platform }
    }

    /// Run the closure with the app.
    pub fn update<R>(&self, f: impl FnOnce(&mut App) -> R) -> R {
        let mut cx = self.app.borrow_mut();
        f(&mut cx)
    }

    /// Size used for windows opened from now on (logical pixels + scale factor).
    pub fn set_default_viewport(&self, size: Size<Pixels>, scale_factor: f32) {
        self.platform.default_viewport.set((size, scale_factor));
        *self.platform.display.bounds.lock() = Bounds { origin: Point::default(), size };
    }

    /// Run queued main-thread tasks for at most the given budget. Returns how many ran.
    pub fn pump(&self, budget: Duration) -> usize {
        self.platform.dispatcher.run_main(budget)
    }

    /// Whether main-thread work is queued.
    pub fn has_pending_work(&self) -> bool {
        self.platform.dispatcher.has_pending_main()
    }

    /// Install a thread-safe callback fired whenever main-thread work is queued (e.g. to request a host frame).
    pub fn set_waker(&self, waker: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.platform.dispatcher.set_waker(waker);
    }

    /// Resize a window (logical pixels) and set its scale factor.
    pub fn set_viewport(&self, window: AnyWindowHandle, size: Size<Pixels>, scale_factor: f32) {
        *self.platform.display.bounds.lock() = Bounds { origin: Point::default(), size };
        if let Some(w) = self.platform.window(window) {
            w.set_viewport(size, scale_factor);
        }
    }

    /// How many new scenes the window has painted (a frame that only re-presents the last scene adds none).
    pub fn scenes_drawn(&self, window: AnyWindowHandle) -> u64 {
        self.update(|cx| window.update(cx, |_, w, _| w.scenes_drawn).unwrap_or(0))
    }

    /// Lay out (if dirty) and draw the window into the currently bound draw framebuffer.
    pub fn frame(&self, window: AnyWindowHandle, force_render: bool) {
        if let Some(w) = self.platform.window(window) {
            w.request_frame(RequestFrameOptions { require_presentation: true, force_render });
        }
    }

    /// Deliver an input event. Returns gpui's dispatch result.
    /// Dispatch an input event. Returns true when gpui handled it (stopped propagation or prevented default).
    pub fn dispatch_input(&self, window: AnyWindowHandle, input: PlatformInput) -> bool {
        match self.platform.window(window) {
            Some(w) => {
                let r = w.dispatch_input(input);
                !r.propagate || r.default_prevented
            }
            None => false,
        }
    }

    /// Commit typed text to the focused text input. Returns false when no text input has focus.
    pub fn insert_text(&self, window: AnyWindowHandle, text: &str) -> bool {
        self.platform.window(window).is_some_and(|w| w.insert_text(text))
    }

    /// True while an element that accepts text input is focused (gpui registered an input handler this frame).
    pub fn wants_text_input(&self, window: AnyWindowHandle) -> bool {
        self.platform.window(window).is_some_and(|w| w.has_input_handler())
    }

    /// Mark the window active/inactive (focus styling, blinking cursors...).
    pub fn set_active(&self, window: AnyWindowHandle, active: bool) {
        if let Some(w) = self.platform.window(window) {
            w.set_active(active);
        }
    }

    /// Tell gpui whether the pointer is over the window.
    pub fn set_hovered(&self, window: AnyWindowHandle, hovered: bool) {
        if let Some(w) = self.platform.window(window) {
            w.set_hovered(hovered);
        }
    }

    /// Hitboxes under the position in the last rendered frame, topmost first.
    pub fn hitboxes_at(&self, window: AnyWindowHandle, position: Point<Pixels>) -> Vec<HitboxId> {
        self.update(|cx| {
            cx.update_window(window, |_, window, _| window.rendered_frame.hit_test(position).ids.to_vec())
                .unwrap_or_default()
        })
    }

    /// True when an occluding hitbox (`.occlude()` / `block_mouse_except_scroll()`) of the last rendered
    /// frame contains `position`. UI surfaces occlude; anything else (the game area) passes through.
    pub fn blocks_mouse_at(&self, window: AnyWindowHandle, position: Point<Pixels>) -> bool {
        self.update(|cx| {
            cx.update_window(window, |_, window, _| {
                window.rendered_frame.hitboxes.iter().any(|h| {
                    h.behavior != crate::HitboxBehavior::Normal
                        && h.bounds.contains(&position)
                        && h.content_mask.bounds.contains(&position)
                })
            })
            .unwrap_or(false)
        })
    }

    /// Every hitbox of the last rendered frame (paint order) with its bounds: a debugging aid.
    pub fn debug_hitboxes(&self, window: AnyWindowHandle) -> Vec<(HitboxId, Bounds<Pixels>)> {
        self.update(|cx| {
            cx.update_window(window, |_, window, _| {
                window.rendered_frame.hitboxes.iter().map(|h| (h.id, h.bounds)).collect()
            })
            .unwrap_or_default()
        })
    }

    /// Cursor style gpui asked for in the last frame.
    pub fn cursor_style(&self) -> CursorStyle {
        self.platform.cursor.get()
    }

    /// IME candidate-window anchor of the window, logical pixels.
    pub fn ime_bounds(&self, window: AnyWindowHandle) -> Option<Bounds<Pixels>> {
        self.platform.window(window).and_then(|w| w.0.borrow().ime_bounds)
    }

    /// True after gpui code asked the app to quit.
    pub fn quit_requested(&self) -> bool {
        self.platform.quit_requested.get()
    }

    /// Close all windows and free GL resources. Call with the GL context current.
    pub fn shutdown(&self) {
        let windows: Vec<EmbeddedWindow> = self.platform.windows.borrow_mut().drain(..).collect();
        for w in windows {
            w.close();
        }
        self.platform.renderer.borrow_mut().destroy();
    }
}
