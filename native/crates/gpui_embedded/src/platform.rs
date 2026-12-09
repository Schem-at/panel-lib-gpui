//! The embedded platform and its public facade, [EmbeddedApp].

use super::{dispatcher::EmbeddedDispatcher, gl_atlas::{AtlasStats, GlAtlas}, gl_renderer::{GlRenderer, RenderTimings}, window::EmbeddedWindow};
use gpui::{
    Action, ActivityGuard, AnyWindowHandle, App, Application, ApplicationHandle, AssetSource, BackgroundExecutor, Bounds,
    ClipboardItem, CursorStyle, DevicePixels, DisplayId, DummyKeyboardMapper, Font, FontId, FontMetrics, FontRun,
    ForegroundExecutor, GlyphId, Hsla, ImageId, Keymap, LineLayout, Menu, MenuItem, MissingGlyphSink, OperatingSystem,
    PathPromptOptions, Pixels, Platform, PlatformDisplay, PlatformInfo, PlatformInput, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTarget, PlatformTextSystem, Point, RenderGlyphParams, RenderImage,
    RequestFrameOptions, Size, Task, TextRenderingMode, ThermalState, WindowAppearance, WindowParams, px,
};
use anyhow::Result;
use futures::channel::oneshot;
use parking_lot::Mutex;
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

/// Text-system call counts and wall time during the most recent [EmbeddedApp::frame].
/// `layout_calls` counts [PlatformTextSystem::layout_line] calls (i.e. gpui LineLayoutCache misses).
#[derive(Default, Clone, Copy, Debug)]
pub struct TextTimings {
    pub layout_calls: u32,
    pub layout_time: Duration,
    pub raster_calls: u32,
    pub raster_time: Duration,
    pub font_id_calls: u32,
    pub font_id_time: Duration,
}

struct InstrumentedTextSystem {
    inner: Arc<dyn PlatformTextSystem>,
    diagnostics: Box<dyn Fn() -> String + Send + Sync>,
    timings: Mutex<TextTimings>,
}

impl InstrumentedTextSystem {
    fn new(inner: Arc<dyn PlatformTextSystem>, diagnostics: Box<dyn Fn() -> String + Send + Sync>) -> Arc<Self> {
        Arc::new(Self { inner, diagnostics, timings: Mutex::new(TextTimings::default()) })
    }
    fn reset(&self) {
        *self.timings.lock() = TextTimings::default();
    }
    fn snapshot(&self) -> TextTimings {
        *self.timings.lock()
    }
    fn diagnostics(&self) -> String {
        (self.diagnostics)()
    }
}

impl PlatformTextSystem for InstrumentedTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.inner.add_fonts(fonts)
    }
    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.inner.set_missing_glyph_sink(sink)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.inner.all_font_names()
    }
    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        let t0 = Instant::now();
        let r = self.inner.font_id(descriptor);
        let mut s = self.timings.lock();
        s.font_id_calls += 1;
        s.font_id_time += t0.elapsed();
        r
    }
    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.inner.prewarm_fonts(font_ids)
    }
    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.inner.font_metrics(font_id)
    }
    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        self.inner.typographic_bounds(font_id, glyph_id)
    }
    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        self.inner.advance(font_id, glyph_id)
    }
    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.inner.glyph_for_char(font_id, ch)
    }
    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        let t0 = Instant::now();
        let r = self.inner.glyph_raster_bounds(params);
        let mut s = self.timings.lock();
        s.raster_calls += 1;
        s.raster_time += t0.elapsed();
        r
    }
    fn rasterize_glyph(&self, params: &RenderGlyphParams, raster_bounds: Bounds<DevicePixels>) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        let t0 = Instant::now();
        let r = self.inner.rasterize_glyph(params, raster_bounds);
        let mut s = self.timings.lock();
        s.raster_calls += 1;
        s.raster_time += t0.elapsed();
        r
    }
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let t0 = Instant::now();
        let r = self.inner.layout_line(text, font_size, runs);
        let mut s = self.timings.lock();
        s.layout_calls += 1;
        s.layout_time += t0.elapsed();
        r
    }
    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.inner.recommended_rendering_mode(font_id, font_size)
    }
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.inner.glyph_dilation_for_color(color)
    }
}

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
        DisplayId::new(1)
    }
    fn refresh_interval(&self) -> Option<Duration> {
        None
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
    text_system: Arc<InstrumentedTextSystem>,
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

fn create_text_system() -> (Arc<dyn PlatformTextSystem>, Box<dyn Fn() -> String + Send + Sync>) {
    #[cfg(target_os = "macos")]
    {
        return (Arc::new(gpui_apple::AppleTextSystem::new()), Box::new(|| "apple".into()));
    }
    #[cfg(target_os = "linux")]
    {
        // Fallback family: panel-lib bundles Inter (added at startup).
        return (Arc::new(gpui_wgpu::CosmicTextSystem::new("Inter")), Box::new(|| "cosmic".into()));
    }
    #[cfg(target_os = "windows")]
    {
        // DirectWrite rasterizes glyphs to CPU bitmaps for our GL atlas.
        match gpui_windows::DirectWriteTextSystem::new() {
            Ok(ts) => {
                let ts = Arc::new(ts);
                let diag = ts.clone();
                return (ts, Box::new(move || diag.diagnostic_summary()));
            }
            Err(e) => log::error!("DirectWrite text system unavailable: {e:#}"),
        }
    }
    #[allow(unreachable_code)]
    (Arc::new(gpui::NoopTextSystem::new()), Box::new(|| "noop".into()))
}

impl EmbeddedPlatform {
    fn window(&self, handle: AnyWindowHandle) -> Option<EmbeddedWindow> {
        self.windows.borrow().iter().find(|w| w.handle() == handle).cloned()
    }
}

impl Platform for EmbeddedPlatform {
    fn platform_info(&self) -> PlatformInfo {
        let os = if cfg!(target_os = "macos") {
            OperatingSystem::Mac
        } else if cfg!(target_os = "windows") {
            OperatingSystem::Windows
        } else {
            OperatingSystem::Linux
        };
        PlatformInfo { os, target: PlatformTarget::Native }
    }
    fn on_displays_changed(&self, _callback: Box<dyn FnMut()>) {}
    fn on_system_sleep(&self, _callback: Box<dyn FnMut()>) {}
    fn on_system_wake(&self, _callback: Box<dyn FnMut()>) {}
    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }
    fn on_thermal_state_change(&self, _callback: Box<dyn FnMut()>) {}
    fn prevent_idle_sleep(&self, _reason: &str) -> Task<Result<ActivityGuard>> {
        Task::ready(Ok(ActivityGuard::noop()))
    }
    fn hide_cursor_until_mouse_moves(&self) {}
    fn is_cursor_visible(&self) -> bool {
        true
    }
    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        None
    }
    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, _item: ClipboardItem) {}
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
    fn restart(&self, _binary_path: Option<PathBuf>, _arguments: Vec<OsString>) {}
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
    fn open_window(&self, handle: AnyWindowHandle, options: WindowParams) -> Result<Box<dyn gpui::PlatformWindow>> {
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
    fn on_quit(&self, _callback: Box<dyn FnMut() -> bool>) {}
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
    app: ApplicationHandle,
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
        let (raw_text_system, text_diag) = create_text_system();
        let platform = Rc::new(EmbeddedPlatform {
            background_executor: BackgroundExecutor::new(dispatcher.clone()),
            foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
            dispatcher,
            text_system: InstrumentedTextSystem::new(raw_text_system, text_diag),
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
        let app = Application::with_platform(platform.clone()).with_assets(assets).run_embedded(|_| {});
        Self { app, platform }
    }

    /// Run the closure with the app.
    pub fn update<R>(&self, f: impl FnOnce(&mut App) -> R) -> R {
        self.app.update(f)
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
        self.platform.window(window).map_or(0, |w| w.scenes_drawn())
    }

    /// Lay out (if dirty) and draw the window into the currently bound draw framebuffer.
    pub fn frame(&self, window: AnyWindowHandle, force_render: bool) {
        self.platform.renderer.borrow_mut().reset_timings();
        self.platform.text_system.reset();
        if let Some(w) = self.platform.window(window) {
            w.request_frame(RequestFrameOptions {
                require_presentation: true,
                force_render,
                signal_at: None,
                signal_source: gpui::FrameRequestSource::NativeCallback,
            });
        }
    }

    /// Sub-stage timings of the GL draw performed during the most recent [Self::frame].
    pub fn last_render_timings(&self) -> RenderTimings {
        self.platform.renderer.borrow().last_timings()
    }

    /// Text-system shaping/rasterization counts and wall time during the most recent [Self::frame].
    pub fn last_text_timings(&self) -> TextTimings {
        self.platform.text_system.snapshot()
    }

    /// Snapshot of sprite/glyph atlas counts and texture allocation/drop counters.
    pub fn atlas_stats(&self) -> AtlasStats {
        self.platform.atlas.stats()
    }

    /// Monotonic count of GL atlas flushes that uploaded pixels or freed textures.
    pub fn atlas_flushes(&self) -> u64 {
        self.platform.atlas.flushes()
    }

    /// Stage a `RenderImage` so its first upload reads directly from `image` without an extra pixel copy.
    pub fn stage_render_image(&self, image: Arc<RenderImage>) {
        self.platform.atlas.stage_render_image(image);
    }

    /// Update an image's pixels in place if already resident in the atlas at `size` (returning `true`),
    /// or stage them for its first paint (returning `false`).
    pub fn update_image_pixels(&self, image_id: ImageId, size: Size<DevicePixels>, pixels: Vec<u8>) -> bool {
        self.platform.atlas.update_image_pixels(image_id, size, pixels)
    }

    /// Platform text-system diagnostics (DirectWrite resolved fonts, caches and fallbacks on Windows).
    pub fn text_diagnostics(&self) -> String {
        self.platform.text_system.diagnostics()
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
