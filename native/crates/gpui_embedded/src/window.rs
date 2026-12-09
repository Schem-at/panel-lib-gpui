//! A virtual gpui window whose surface is a rectangle of the host's GL framebuffer.

use super::gl_renderer::GlRenderer;
use super::gl_atlas::GlAtlas;
use gpui::{
    AnyWindowHandle, Bounds, Capslock, DevicePixels, DispatchEventResult, GpuSpecs, Modifiers, Pixels,
    PlatformAtlas, PlatformDisplay, PlatformInput, PlatformInputHandler, PlatformWindow, Point,
    PromptButton, PromptLevel, RequestFrameOptions, Scene, Size, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowVisibility, size,
};
use futures::channel::oneshot;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
};

pub(crate) struct EmbeddedWindowState {
    pub(crate) handle: AnyWindowHandle,
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) scale_factor: f32,
    pub(crate) mouse_position: Point<Pixels>,
    pub(crate) modifiers: Modifiers,
    pub(crate) capslock: Capslock,
    pub(crate) active: bool,
    pub(crate) hovered: bool,
    pub(crate) title: String,
    pub(crate) ime_bounds: Option<Bounds<Pixels>>,
    display: Rc<dyn PlatformDisplay>,
    atlas: Arc<GlAtlas>,
    renderer: Rc<RefCell<GlRenderer>>,
    input_handler: Option<PlatformInputHandler>,
    request_frame_cb: Option<Box<dyn FnMut(RequestFrameOptions)>>,
    input_cb: Option<Box<dyn FnMut(PlatformInput) -> DispatchEventResult>>,
    active_cb: Option<Box<dyn FnMut(bool)>>,
    hover_cb: Option<Box<dyn FnMut(bool)>>,
    resize_cb: Option<Box<dyn FnMut(Size<Pixels>, f32)>>,
    moved_cb: Option<Box<dyn FnMut()>>,
    should_close_cb: Option<Box<dyn FnMut() -> bool>>,
    close_cb: Option<Box<dyn FnOnce()>>,
    appearance_cb: Option<Box<dyn FnMut()>>,
    hit_test_cb: Option<Box<dyn FnMut() -> Option<WindowControlArea>>>,
    /// Scenes handed to [PlatformWindow::draw]; gpui calls it only for a newly painted scene.
    scenes_drawn: u64,
    /// Set by [PlatformWindow::prepare_frame] (called only by Window::draw, not re-presents).
    scene_redrawn: bool,
    /// Monotonic generation bumped when Window::draw runs or an animated sprite updates in place.
    scene_gen: u64,
}

#[derive(Clone)]
pub(crate) struct EmbeddedWindow(pub(crate) Rc<RefCell<EmbeddedWindowState>>);

impl EmbeddedWindow {
    pub(crate) fn new(
        handle: AnyWindowHandle,
        bounds: Bounds<Pixels>,
        scale_factor: f32,
        display: Rc<dyn PlatformDisplay>,
        atlas: Arc<GlAtlas>,
        renderer: Rc<RefCell<GlRenderer>>,
    ) -> Self {
        Self(Rc::new(RefCell::new(EmbeddedWindowState {
            handle,
            bounds,
            scale_factor,
            mouse_position: Point::default(),
            modifiers: Modifiers::default(),
            capslock: Capslock::default(),
            active: false,
            hovered: false,
            title: String::new(),
            ime_bounds: None,
            display,
            atlas,
            renderer,
            input_handler: None,
            request_frame_cb: None,
            input_cb: None,
            active_cb: None,
            hover_cb: None,
            resize_cb: None,
            moved_cb: None,
            should_close_cb: None,
            close_cb: None,
            appearance_cb: None,
            hit_test_cb: None,
            scenes_drawn: 0,
            scene_redrawn: false,
            scene_gen: 0,
        })))
    }

    pub(crate) fn scenes_drawn(&self) -> u64 {
        self.0.borrow().scenes_drawn
    }

    pub(crate) fn handle(&self) -> AnyWindowHandle {
        self.0.borrow().handle
    }

    pub(crate) fn device_size(&self) -> Size<DevicePixels> {
        let state = self.0.borrow();
        size(
            DevicePixels((f32::from(state.bounds.size.width) * state.scale_factor).round() as i32),
            DevicePixels((f32::from(state.bounds.size.height) * state.scale_factor).round() as i32),
        )
    }

    pub(crate) fn set_viewport(&self, new_size: Size<Pixels>, scale_factor: f32) {
        {
            let mut state = self.0.borrow_mut();
            if state.bounds.size == new_size && state.scale_factor == scale_factor {
                return;
            }
            state.bounds.size = new_size;
            state.scale_factor = scale_factor;
        }
        let cb = self.0.borrow_mut().resize_cb.take();
        if let Some(mut cb) = cb {
            cb(new_size, scale_factor);
            self.0.borrow_mut().resize_cb.get_or_insert(cb);
        }
    }

    pub(crate) fn request_frame(&self, options: RequestFrameOptions) {
        let cb = self.0.borrow_mut().request_frame_cb.take();
        if let Some(mut cb) = cb {
            cb(options);
            self.0.borrow_mut().request_frame_cb.get_or_insert(cb);
        }
    }

    pub(crate) fn dispatch_input(&self, input: PlatformInput) -> DispatchEventResult {
        {
            let mut state = self.0.borrow_mut();
            match &input {
                PlatformInput::MouseMove(e) => {
                    state.mouse_position = e.position;
                    state.modifiers = e.modifiers;
                }
                PlatformInput::MouseDown(e) => {
                    state.mouse_position = e.position;
                    state.modifiers = e.modifiers;
                }
                PlatformInput::MouseUp(e) => {
                    state.mouse_position = e.position;
                    state.modifiers = e.modifiers;
                }
                PlatformInput::Scroll(e) => {
                    state.mouse_position = e.position;
                    state.modifiers = e.modifiers;
                }
                PlatformInput::KeyDown(e) => state.modifiers = e.keystroke.modifiers,
                PlatformInput::KeyUp(e) => state.modifiers = e.keystroke.modifiers,
                PlatformInput::ModifiersChanged(e) => {
                    state.modifiers = e.modifiers;
                    state.capslock = e.capslock;
                }
                _ => {}
            }
        }
        let cb = self.0.borrow_mut().input_cb.take();
        let Some(mut cb) = cb else {
            return DispatchEventResult::default();
        };
        let result = cb(input);
        self.0.borrow_mut().input_cb.get_or_insert(cb);
        result
    }

    pub(crate) fn set_active(&self, active: bool) {
        {
            let mut state = self.0.borrow_mut();
            if state.active == active {
                return;
            }
            state.active = active;
        }
        let cb = self.0.borrow_mut().active_cb.take();
        if let Some(mut cb) = cb {
            cb(active);
            self.0.borrow_mut().active_cb.get_or_insert(cb);
        }
    }

    pub(crate) fn set_hovered(&self, hovered: bool) {
        {
            let mut state = self.0.borrow_mut();
            if state.hovered == hovered {
                return;
            }
            state.hovered = hovered;
        }
        let cb = self.0.borrow_mut().hover_cb.take();
        if let Some(mut cb) = cb {
            cb(hovered);
            self.0.borrow_mut().hover_cb.get_or_insert(cb);
        }
    }

    pub(crate) fn has_input_handler(&self) -> bool {
        self.0.borrow().input_handler.is_some()
    }

    /// Feed committed text (typed characters) to the focused text input, if any. Returns false when none.
    pub(crate) fn insert_text(&self, text: &str) -> bool {
        let handler = self.0.borrow_mut().input_handler.take();
        let Some(mut handler) = handler else { return false };
        handler.replace_text_in_range(None, text);
        let mut state = self.0.borrow_mut();
        if state.input_handler.is_none() {
            state.input_handler = Some(handler);
        }
        true
    }

    pub(crate) fn close(&self) {
        let cb = self.0.borrow_mut().close_cb.take();
        if let Some(cb) = cb {
            cb();
        }
    }
}

impl HasWindowHandle for EmbeddedWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl HasDisplayHandle for EmbeddedWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl PlatformWindow for EmbeddedWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().bounds
    }
    fn is_maximized(&self) -> bool {
        true
    }
    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.bounds())
    }
    fn content_size(&self) -> Size<Pixels> {
        self.0.borrow().bounds.size
    }
    fn resize(&mut self, size: Size<Pixels>) {
        self.0.borrow_mut().bounds.size = size;
    }
    fn scale_factor(&self) -> f32 {
        self.0.borrow().scale_factor
    }
    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(self.0.borrow().display.clone())
    }
    fn mouse_position(&self) -> Point<Pixels> {
        self.0.borrow().mouse_position
    }
    fn modifiers(&self) -> Modifiers {
        self.0.borrow().modifiers
    }
    fn capslock(&self) -> Capslock {
        self.0.borrow().capslock
    }
    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.0.borrow_mut().input_handler = Some(input_handler);
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.borrow_mut().input_handler.take()
    }
    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        // None makes gpui render its own in-window prompt.
        None
    }
    fn activate(&self) {
        // Activation is driven by the host (EmbeddedApp::set_active) so callbacks never run re-entrantly.
    }
    fn is_active(&self) -> bool {
        self.0.borrow().active
    }
    fn is_hovered(&self) -> bool {
        self.0.borrow().hovered
    }
    fn visibility(&self) -> WindowVisibility {
        WindowVisibility::Visible
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Transparent
    }
    fn on_visibility_change(&self, _callback: Box<dyn FnMut(WindowVisibility)>) {}
    fn on_display_changed(&self, _callback: Box<dyn FnMut()>) {}
    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }
    fn set_title(&mut self, title: &str) {
        self.0.borrow_mut().title = title.to_string();
    }
    fn set_background_appearance(&self, _background_appearance: WindowBackgroundAppearance) {}
    fn minimize(&self) {}
    fn zoom(&self) {}
    fn toggle_fullscreen(&self) {}
    fn is_fullscreen(&self) -> bool {
        false
    }
    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.0.borrow_mut().request_frame_cb = Some(callback);
    }
    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.0.borrow_mut().input_cb = Some(callback);
    }
    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.borrow_mut().active_cb = Some(callback);
    }
    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.borrow_mut().hover_cb = Some(callback);
    }
    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0.borrow_mut().resize_cb = Some(callback);
    }
    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.0.borrow_mut().moved_cb = Some(callback);
    }
    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.borrow_mut().should_close_cb = Some(callback);
    }
    fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
        self.0.borrow_mut().hit_test_cb = Some(callback);
    }
    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.0.borrow_mut().close_cb = Some(callback);
    }
    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.borrow_mut().appearance_cb = Some(callback);
    }
    fn prepare_frame(&self) -> bool {
        self.0.borrow_mut().scene_redrawn = true;
        false
    }
    fn draw(&self, scene: &Scene) {
        let device = self.device_size();
        let (handle, renderer, scene_gen) = {
            let mut state = self.0.borrow_mut();
            let redrawn = std::mem::take(&mut state.scene_redrawn);
            let animated = scene.monochrome_sprites.iter().any(|s| s.animation != gpui::SpriteAnimationId::NONE);
            if redrawn || animated || state.scene_gen == 0 {
                state.scene_gen += 1;
            }
            state.scenes_drawn += 1;
            (state.handle, state.renderer.clone(), state.scene_gen)
        };
        renderer.borrow_mut().draw(scene, device, (handle, scene_gen));
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.borrow().atlas.clone()
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }
    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        self.0.borrow_mut().ime_bounds = Some(bounds);
    }
    #[cfg(target_os = "windows")]
    fn get_raw_handle(&self) -> ::windows::Win32::Foundation::HWND {
        // Embedded windows draw into the host's GL context and have no HWND of their own.
        ::windows::Win32::Foundation::HWND::default()
    }
}
