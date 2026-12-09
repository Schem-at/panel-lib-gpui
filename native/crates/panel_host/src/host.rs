//! Host: owns the embedded gpui app + overlay window and translates GLFW-style input into gpui events.
//! Everything runs on the thread that owns the GL context (Minecraft's render thread).
use crate::{
    assets::Assets,
    model::{Events, UiModel},
    overlay::{Overlay, TOOLBAR_H},
    protocol::{Command, UiTree},
};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, CursorStyle, DevicePixels, Entity, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta,
    ScrollEvent, ScrollSource, Size, TouchPhase, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    point, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};
use gpui_embedded::{EmbeddedApp, EmbeddedHost};
use std::{cell::RefCell, collections::VecDeque, ffi::c_void, rc::Rc, time::{Duration, Instant}};

struct HostServices;
impl EmbeddedHost for HostServices {}

/// Summary of 3 consecutive 16 MiB random pointer-chasing runs; verdict uses `min_ns` to filter transient noise.
#[derive(Clone, Copy, Default, Debug)]
pub struct ChaseSummary {
    pub min_ns: f32,
    pub median_ns: f32,
}

/// Raw (unsmoothed) measurements from the most recent `Host::frame` call, for benchmarks like `dock_bench`.
#[derive(Clone, Copy, Default, Debug)]
pub struct FrameSample {
    pub frame_ms: f32,
    pub gpui_draw_ms: f32,
    pub gl_ms: f32,
    pub mcycles: f32,
    pub pf: u32,
    pub allocs: u64,
    pub deallocs: u64,
    pub alloc_kb: f32,
    pub quads: usize,
    pub sprites: usize,
    pub paths: usize,
    pub path_tiles: usize,
    pub data_kb: f32,
}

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
    last_sample: FrameSample,
    gl_finish: Option<unsafe extern "C" fn()>,
    logged_dock_diag: bool,
    dock_watch: DockPerfWatch,
    /// Pre-allocated 4 MiB scratch buffer touched sequentially by `mcal_touch` (no malloc).
    cal_buf: Vec<u8>,
    /// Pre-allocated 16 MiB random single-cycle buffer (262,144 cache lines / 4,096 pages) for `mcal_chase`.
    chase_buf: Vec<u32>,
    /// Current node along `chase_buf`'s 262,144-node cycle so consecutive chase runs visit disjoint cache lines.
    chase_cursor: usize,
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
        let mut host = Self {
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
            last_sample: FrameSample::default(),
            gl_finish,
            logged_dock_diag: false,
            dock_watch: DockPerfWatch::default(),
            cal_buf: vec![0xA5u8; 4 * 1024 * 1024],
            chase_buf: make_chase_buf(),
            chase_cursor: 0,
        };
        host.log_diagnostics("startup");
        Ok(host)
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

    /// Monotonic count of GL atlas flushes (pixel uploads or texture drops); combined with `scenes_drawn()`
    /// so offscreen targets (Vulkan) know to read back after in-place native image updates.
    pub fn atlas_flushes(&self) -> u64 {
        self.app.atlas_flushes()
    }

    /// Sync native image registry changes into `GlAtlas`: drops removed/resized images, stages newly created
    /// `RenderImage`s for single-copy first upload, and applies same-size pixel replacements in place.
    /// Must run on the render thread (the thread owning gpui and the GL context).
    pub fn sync_native_images(&mut self) {
        let Some(batch) = crate::native_view::take_image_updates() else {
            return;
        };
        let mut needs_refresh = batch.structural_dirty;
        let w = self.window;
        if !batch.dropped.is_empty() {
            self.app.update(|cx| {
                let _ = w.update(cx, |_, window, _| {
                    for old in batch.dropped {
                        let _ = window.drop_image(old);
                    }
                });
            });
        }
        for img in batch.staged {
            self.app.stage_render_image(img);
        }
        for (id, width, height, pixels) in batch.updates {
            let sz = Size { width: DevicePixels(width as i32), height: DevicePixels(height as i32) };
            let resident = self.app.update_image_pixels(id, sz, pixels);
            if !resident {
                needs_refresh = true;
            }
        }
        if needs_refresh {
            self.app.update(|cx| {
                let _ = w.update(cx, |_, window, _| {
                    window.refresh();
                });
            });
        }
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
        crate::overlay::reset_draw_stats();
        let scenes_before = self.scenes_drawn();
        let cyc0 = thread_cycles();
        let pf0 = process_mem_info().page_faults;
        let alloc0 = crate::alloc_stats::snapshot();
        self.app.frame(self.window, false);
        let alloc1 = crate::alloc_stats::snapshot();
        let pf1 = process_mem_info().page_faults;
        let cyc1 = thread_cycles();
        let frame_dur = t1.elapsed();
        let redrawn = self.scenes_drawn() != scenes_before;
        let draw = crate::overlay::take_draw_stats();
        let gl = self.app.last_render_timings();
        let text = self.app.last_text_timings();
        let gl_total = if gl.drew { gl.total() } else { Duration::ZERO };
        let frame_mcycles = cyc1.saturating_sub(cyc0) as f32 / 1_000_000.;
        let frame_pf = pf1.wrapping_sub(pf0);
        let frame_allocs = alloc1.allocs.saturating_sub(alloc0.allocs);
        let frame_deallocs = alloc1.deallocs.saturating_sub(alloc0.deallocs);
        let frame_alloc_kb = alloc1.bytes.saturating_sub(alloc0.bytes) as f32 / 1024.;
        let gpui_draw_dur = frame_dur.saturating_sub(gl_total);
        self.prof.add(2, t1 - t0);
        self.prof.add(3, frame_dur);
        self.prof.add(5, gpui_draw_dur);
        self.prof.add(11, draw.overlay_render);
        self.prof.add(12, draw.req_layout);
        self.prof.add(13, draw.taffy);
        self.prof.add(14, draw.prepaint);
        self.prof.add(15, draw.paint);
        self.prof.add(16, draw.chart_paths);
        self.prof.add(17, text.layout_time);
        self.prof.add(18, text.raster_time);
        self.prof.add_scalar(0, text.layout_calls as f32);
        self.prof.add_scalar(1, text.raster_calls as f32);
        self.prof.add_scalar(2, text.font_id_calls as f32);
        self.prof.add_scalar(3, frame_mcycles);
        self.prof.add_scalar(4, frame_pf as f32);
        self.prof.add_scalar(5, frame_allocs as f32);
        self.prof.add_scalar(6, frame_deallocs as f32);
        self.prof.add_scalar(7, frame_alloc_kb);
        self.prof.cpu = current_processor();
        if gl.drew {
            self.prof.add(6, gl.save);
            self.prof.add(7, gl.pack);
            self.prof.add(8, gl.upload);
            self.prof.add(9, gl.exec);
            self.prof.add(10, gl.restore);
            self.prof.data_kb = gl.data_bytes as f32 / 1024.;
            self.prof.quads = gl.quads;
            self.prof.sprites = gl.sprites;
            self.prof.paths = gl.paths;
            self.prof.path_tiles = gl.path_tiles;
        }
        self.last_sample = FrameSample {
            frame_ms: frame_dur.as_secs_f32() * 1000.,
            gpui_draw_ms: gpui_draw_dur.as_secs_f32() * 1000.,
            gl_ms: gl_total.as_secs_f32() * 1000.,
            mcycles: frame_mcycles,
            pf: frame_pf,
            allocs: frame_allocs,
            deallocs: frame_deallocs,
            alloc_kb: frame_alloc_kb,
            quads: self.prof.quads,
            sprites: self.prof.sprites,
            paths: self.prof.paths,
            path_tiles: self.prof.path_tiles,
            data_kb: self.prof.data_kb,
        };
        if self.prof.gpu {
            let t2 = std::time::Instant::now();
            unsafe { self.gl_finish() };
            self.prof.add(4, t2.elapsed());
        }
        self.frames += 1;
        let docked = self.any_docked();
        if docked && !self.logged_dock_diag {
            self.logged_dock_diag = true;
            self.log_diagnostics("on_dock");
        }
        // Record only actual gpui redraws (independent of Command::Profile / prof.gpu): unchanged frames just
        // re-present the cached GL scene in ~0.02 ms and would dilute the median to 0.0 ms at high FPS.
        match self.dock_watch.on_frame(Instant::now(), docked, redrawn, frame_dur.as_secs_f32() * 1000.) {
            Some(WatchAction::Initial3s(median_ms)) => {
                self.log_diagnostics_with_verdict("dock_3s", Some((median_ms, "over 3 s")));
            }
            Some(WatchAction::LaterSlow10s(median_ms)) => {
                let (mem_line, chase) = self.run_mem_diag("dock_slow");
                log::info!(target: "panel_host", "{mem_line}");
                log::info!(
                    target: "panel_host",
                    "{}",
                    format_dock_perf_verdict(Some(median_ms), "over 10 s", chase)
                );
            }
            None => {}
        }
    }

    pub fn last_frame_sample(&self) -> FrameSample {
        self.last_sample
    }

    pub fn atlas_stats(&self) -> gpui_embedded::AtlasStats {
        self.app.atlas_stats()
    }

    pub fn last_render_timings(&self) -> gpui_embedded::RenderTimings {
        self.app.last_render_timings()
    }

    /// Run CPU, allocator, sequential memory, and 3x 16 MiB random pointer-chasing calibrations.
    /// Returns `(diag_line, chase_summary)` (shared between in-game logs and `dock_bench`).
    pub fn run_mem_diag(&mut self, tag: &str) -> (String, ChaseSummary) {
        let (cal_ms, cal_mcycles) = cpu_calibration();
        let mcal_small = mem_small_alloc_calibration();
        let mcal_a1 = mem_alloc_calibration(0x33);
        let mcal_a2 = mem_alloc_calibration(0x55);
        let mcal_touch = mem_touch_calibration(&mut self.cal_buf);
        let (mcal_chase, chase) = mem_chase_calibration_3x(&self.chase_buf, &mut self.chase_cursor);
        let mem = process_mem_info();
        let (heap_compat, heap_count) = process_heap_info();
        let (cpu, prio, pclass) = thread_sched_info();
        let line = format!(
            "diag[{tag}:mem] alloc={} frames={} cpu={} prio={} pclass={:#x} heap_compat={} heaps={} cal={:.2}ms/{:.2}Mc mcal_small={:.2}ms/{:.2}Mc/pf={} mcal_a1={:.2}ms/{:.2}Mc/pf={} mcal_a2={:.2}ms/{:.2}Mc/pf={} mcal_touch={:.2}ms/{:.2}Mc/pf={} mcal_chase={:.2}ms/{:.2}Mc/pf={} pf_total={} ws={:.0}MB commit={:.0}MB",
            crate::alloc_stats::allocator_name(),
            self.frames,
            cpu,
            prio,
            pclass,
            heap_compat,
            heap_count,
            cal_ms,
            cal_mcycles,
            mcal_small.ms,
            mcal_small.mcycles,
            mcal_small.pf,
            mcal_a1.ms,
            mcal_a1.mcycles,
            mcal_a1.pf,
            mcal_a2.ms,
            mcal_a2.mcycles,
            mcal_a2.pf,
            mcal_touch.ms,
            mcal_touch.mcycles,
            mcal_touch.pf,
            mcal_chase.ms,
            mcal_chase.mcycles,
            mcal_chase.pf,
            mem.page_faults,
            mem.working_set_mb,
            mem.pagefile_mb,
        );
        (line, chase)
    }

    pub fn format_mem_diag(&mut self, tag: &str) -> String {
        self.run_mem_diag(tag).0
    }

    fn any_docked(&self) -> bool {
        let o = self.overlay.clone();
        self.app.update(|cx| o.read(cx).any_docked())
    }

    /// Log per-launch font resolution, DirectWrite fallback/cache state, glyph atlas counts, and CPU/memory
    /// calibrations at startup, on first dock, and once 3 s into steady-state docking.
    fn log_diagnostics(&mut self, tag: &str) {
        self.log_diagnostics_with_verdict(tag, None);
    }

    fn log_diagnostics_with_verdict(&mut self, tag: &str, verdict_window: Option<(Option<f32>, &str)>) {
        let probes: [(&str, gpui::FontWeight); 9] = [
            ("Inter", gpui::FontWeight::NORMAL),
            ("Inter", gpui::FontWeight::MEDIUM),
            ("Inter", gpui::FontWeight::SEMIBOLD),
            ("OpenMono", gpui::FontWeight::NORMAL),
            ("OpenMono", gpui::FontWeight::MEDIUM),
            ("OpenMono", gpui::FontWeight::SEMIBOLD),
            (crate::style::mono_font(), gpui::FontWeight::NORMAL),
            (crate::widgets::ICON_FONT, gpui::FontWeight::BLACK),
            (".SystemUIFont", gpui::FontWeight::NORMAL),
        ];
        let fonts = self.app.update(|cx| {
            let ts = cx.text_system();
            probes
                .iter()
                .map(|(fam, w)| {
                    let mut f = gpui::font(*fam);
                    f.weight = *w;
                    let id = ts.resolve_font(&f);
                    let upm = ts.units_per_em(id);
                    let asc = f32::from(ts.ascent(id, px(13.)));
                    format!("{fam}@{}=id{}(upm={upm},asc={asc:.1})", w.0 as i32, id.0)
                })
                .collect::<Vec<_>>()
                .join(" ")
        });
        let atlas = self.app.atlas_stats();
        let text_diag = self.app.text_diagnostics();
        let (cal_ms, cal_mcycles) = cpu_calibration();
        let (cpu, prio, pclass) = thread_sched_info();
        log::info!(
            target: "panel_host",
            "diag[{tag}] frames={} vp={}x{}@{} cpu={} prio={} pclass={:#x} cal={:.2}ms/{:.2}Mc | atlas(mono={} poly={} tiles={} allocs={} rem={} created={} dropped={}) | fonts=[{}] | {}",
            self.frames,
            f32::from(self.viewport.0.width),
            f32::from(self.viewport.0.height),
            self.viewport.1,
            cpu,
            prio,
            pclass,
            cal_ms,
            cal_mcycles,
            atlas.mono_textures,
            atlas.poly_textures,
            atlas.tiles,
            atlas.allocs,
            atlas.removes,
            atlas.textures_created,
            atlas.textures_dropped,
            fonts,
            text_diag,
        );
        let (mem_line, chase) = self.run_mem_diag(tag);
        log::info!(target: "panel_host", "{mem_line}");
        if let Some((median_ms, window_desc)) = verdict_window {
            log::info!(
                target: "panel_host",
                "{}",
                format_dock_perf_verdict(median_ms, window_desc, chase)
            );
        }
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
    /// 5 gpui_draw (frame - gl), 6 gl_save, 7 gl_pack, 8 gl_upload, 9 gl_exec, 10 gl_restore,
    /// 11 render, 12 req_layout, 13 taffy, 14 prepaint, 15 paint, 16 charts, 17 text_ms, 18 raster_ms.
    ms: [f32; 19],
    /// Scalar EMAs: 0 text_misses, 1 raster_calls, 2 font_id_calls, 3 frame_mcycles,
    /// 4 page_faults, 5 allocs, 6 deallocs, 7 alloc_kb.
    scalars: [f32; 8],
    pub json_kb: f32,
    pub data_kb: f32,
    pub quads: usize,
    pub sprites: usize,
    pub paths: usize,
    pub path_tiles: usize,
    pub cpu: i32,
    /// Also time a glFinish after each frame (GPU cost of the overlay); toggled by the "profile" command.
    pub gpu: bool,
}

impl Prof {
    fn add(&mut self, i: usize, d: Duration) {
        let v = d.as_secs_f32() * 1000.;
        self.ms[i] = if self.ms[i] == 0. { v } else { self.ms[i] * 0.9 + v * 0.1 };
    }
    fn add_scalar(&mut self, i: usize, v: f32) {
        self.scalars[i] = if self.scalars[i] == 0. { v } else { self.scalars[i] * 0.9 + v * 0.1 };
    }
    fn json(&self) -> serde_json::Value {
        let r = |v: f32| (v * 100.).round() / 100.;
        let r1 = |v: f32| (v * 10.).round() / 10.;
        serde_json::json!({
            "parse": r(self.ms[0]),
            "set_tree": r(self.ms[1]),
            "pump": r(self.ms[2]),
            "frame": r(self.ms[3]),
            "gpui_draw": r(self.ms[5]),
            "render": r(self.ms[11]),
            "req_layout": r(self.ms[12]),
            "taffy": r(self.ms[13]),
            "prepaint": r(self.ms[14]),
            "paint": r(self.ms[15]),
            "charts": r(self.ms[16]),
            "text_ms": r(self.ms[17]),
            "text_misses": r1(self.scalars[0]),
            "raster_ms": r(self.ms[18]),
            "raster_calls": r1(self.scalars[1]),
            "font_id_calls": r1(self.scalars[2]),
            "gl_save": r(self.ms[6]),
            "gl_pack": r(self.ms[7]),
            "gl_upload": r(self.ms[8]),
            "gl_exec": r(self.ms[9]),
            "gl_restore": r(self.ms[10]),
            "gpu_finish": r(self.ms[4]),
            "mcycles": r(self.scalars[3]),
            "pf": r1(self.scalars[4]),
            "allocs": r1(self.scalars[5]),
            "deallocs": r1(self.scalars[6]),
            "alloc_kb": r1(self.scalars[7]),
            "alloc_impl": crate::alloc_stats::allocator_name(),
            "cpu": self.cpu,
            "quads": self.quads,
            "sprites": self.sprites,
            "paths": self.paths,
            "path_tiles": self.path_tiles,
            "tree_kb": r(self.json_kb),
            "data_kb": r(self.data_kb),
            "gpu": self.gpu,
        })
    }
}

#[cfg(target_os = "windows")]
fn thread_cycles() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn QueryThreadCycleTime(thread: *mut c_void, cycle_time: *mut u64) -> i32;
    }
    let mut cycles = 0u64;
    unsafe {
        QueryThreadCycleTime(GetCurrentThread(), &mut cycles);
    }
    cycles
}

#[cfg(not(target_os = "windows"))]
fn thread_cycles() -> u64 {
    0
}

#[cfg(target_os = "windows")]
fn current_processor() -> i32 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessorNumber() -> u32;
    }
    unsafe { GetCurrentProcessorNumber() as i32 }
}

#[cfg(not(target_os = "windows"))]
fn current_processor() -> i32 {
    -1
}

#[cfg(target_os = "windows")]
fn thread_sched_info() -> (i32, i32, u32) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn GetCurrentProcess() -> *mut c_void;
        fn GetCurrentProcessorNumber() -> u32;
        fn GetThreadPriority(thread: *mut c_void) -> i32;
        fn GetPriorityClass(process: *mut c_void) -> u32;
    }
    unsafe {
        (
            GetCurrentProcessorNumber() as i32,
            GetThreadPriority(GetCurrentThread()),
            GetPriorityClass(GetCurrentProcess()),
        )
    }
}

#[cfg(not(target_os = "windows"))]
fn thread_sched_info() -> (i32, i32, u32) {
    (-1, 0, 0)
}

/// Fixed 2M-step dependent integer loop (~0.5ms at 3-4 GHz) to spot per-launch CPU clock / vCPU throttling.
fn cpu_calibration() -> (f32, f32) {
    let t0 = Instant::now();
    let c0 = thread_cycles();
    let mut x = std::hint::black_box(0x9e37_79b9_7f4a_7c15u64);
    for _ in 0..2_000_000u32 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    }
    std::hint::black_box(x);
    let c1 = thread_cycles();
    let ms = t0.elapsed().as_secs_f32() * 1000.;
    let mc = c1.saturating_sub(c0) as f32 / 1_000_000.;
    (ms, mc)
}

#[derive(Clone, Copy, Default)]
struct ProcessMemInfo {
    page_faults: u32,
    working_set_mb: f32,
    pagefile_mb: f32,
}

#[cfg(target_os = "windows")]
fn process_mem_info() -> ProcessMemInfo {
    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut ProcessMemoryCounters, cb: u32) -> i32;
    }
    let mut c = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ..Default::default()
    };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    if ok != 0 {
        ProcessMemInfo {
            page_faults: c.page_fault_count,
            working_set_mb: c.working_set_size as f32 / (1024. * 1024.),
            pagefile_mb: c.pagefile_usage as f32 / (1024. * 1024.),
        }
    } else {
        ProcessMemInfo::default()
    }
}

#[cfg(not(target_os = "windows"))]
fn process_mem_info() -> ProcessMemInfo {
    ProcessMemInfo::default()
}

/// Windows process heap compatibility mode (0 = standard, 1 = LAL, 2 = LFH, -1 = error/non-Windows) and heap count.
#[cfg(target_os = "windows")]
fn process_heap_info() -> (i32, u32) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessHeap() -> *mut c_void;
        fn GetProcessHeaps(number_of_heaps: u32, process_heaps: *mut *mut c_void) -> u32;
        fn HeapQueryInformation(
            heap_handle: *mut c_void,
            heap_information_class: i32,
            heap_information: *mut c_void,
            heap_information_length: usize,
            return_length: *mut usize,
        ) -> i32;
    }
    const HEAP_COMPATIBILITY_INFORMATION: i32 = 0;
    unsafe {
        let heap = GetProcessHeap();
        let heaps = GetProcessHeaps(0, std::ptr::null_mut());
        if heap.is_null() {
            return (-1, heaps);
        }
        let mut compat = 0u32;
        let mut ret_len = 0usize;
        let ok = HeapQueryInformation(
            heap,
            HEAP_COMPATIBILITY_INFORMATION,
            (&mut compat as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>(),
            &mut ret_len,
        );
        (if ok != 0 { compat as i32 } else { -1 }, heaps)
    }
}

#[cfg(not(target_os = "windows"))]
fn process_heap_info() -> (i32, u32) {
    (-1, 0)
}

#[derive(Clone, Copy)]
struct MemCal {
    ms: f32,
    mcycles: f32,
    pf: u32,
}

/// Allocate, touch, and free 4,000 small blocks of mixed sizes (16..=512 B) to measure small-block allocator /
/// Windows LFH behavior on the same scale as a docked frame (~3,800 allocs).
fn mem_small_alloc_calibration() -> MemCal {
    const SIZES: [usize; 12] = [16, 24, 32, 48, 64, 80, 96, 128, 192, 256, 384, 512];
    const COUNT: usize = 4000;
    let t0 = Instant::now();
    let c0 = thread_cycles();
    let pf0 = process_mem_info().page_faults;
    let mut live: Vec<Vec<u8>> = Vec::with_capacity(COUNT);
    let mut acc = 0u64;
    for i in 0..COUNT {
        let sz = SIZES[i % SIZES.len()];
        let mut b = Vec::with_capacity(sz);
        b.resize(sz, (i & 0xff) as u8);
        acc = acc.wrapping_add(b[0] as u64).wrapping_add(b[sz - 1] as u64);
        live.push(std::hint::black_box(b));
    }
    std::hint::black_box(&live);
    drop(live);
    std::hint::black_box(acc);
    let pf1 = process_mem_info().page_faults;
    let c1 = thread_cycles();
    MemCal {
        ms: t0.elapsed().as_secs_f32() * 1000.,
        mcycles: c1.saturating_sub(c0) as f32 / 1_000_000.,
        pf: pf1.wrapping_sub(pf0),
    }
}

/// Allocate, fill, and free 1 MiB in 16 x 64 KiB blocks to measure allocator + commit/page-fault cost.
fn mem_alloc_calibration(seed: u8) -> MemCal {
    let t0 = Instant::now();
    let c0 = thread_cycles();
    let pf0 = process_mem_info().page_faults;
    let mut blocks: Vec<Vec<u8>> = Vec::with_capacity(16);
    let mut acc = 0u64;
    for i in 0..16u8 {
        let mut b = Vec::with_capacity(64 * 1024);
        b.resize(64 * 1024, seed.wrapping_add(i));
        for off in (0..b.len()).step_by(4096) {
            acc = acc.wrapping_add(b[off] as u64);
        }
        blocks.push(std::hint::black_box(b));
    }
    std::hint::black_box(&blocks);
    drop(blocks);
    std::hint::black_box(acc);
    let pf1 = process_mem_info().page_faults;
    let c1 = thread_cycles();
    MemCal {
        ms: t0.elapsed().as_secs_f32() * 1000.,
        mcycles: c1.saturating_sub(c0) as f32 / 1_000_000.,
        pf: pf1.wrapping_sub(pf0),
    }
}

/// Stride-touch a pre-allocated 4 MiB buffer (every 64 B cache line, 2 passes) with no allocations,
/// separating pure DRAM/TLB/EPT latency from allocator/page-fault overhead.
fn mem_touch_calibration(buf: &mut [u8]) -> MemCal {
    let t0 = Instant::now();
    let c0 = thread_cycles();
    let pf0 = process_mem_info().page_faults;
    let mut acc = 0u64;
    for _ in 0..2 {
        for off in (0..buf.len()).step_by(64) {
            let v = buf[off].wrapping_add(1);
            buf[off] = v;
            acc = acc.wrapping_add(v as u64);
        }
    }
    std::hint::black_box(acc);
    let pf1 = process_mem_info().page_faults;
    let c1 = thread_cycles();
    MemCal {
        ms: t0.elapsed().as_secs_f32() * 1000.,
        mcycles: c1.saturating_sub(c0) as f32 / 1_000_000.,
        pf: pf1.wrapping_sub(pf0),
    }
}

/// Build a 16 MiB single-cycle random permutation across 262,144 cache lines (4,096 pages) via Sattolo's algorithm.
fn make_chase_buf() -> Vec<u32> {
    const LINES: usize = 16 * 1024 * 1024 / 64;
    let mut order: Vec<u32> = (0..LINES as u32).collect();
    let mut rng: u64 = 0x243f_6a88_85a3_08d3;
    for i in (1..LINES).rev() {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let j = (rng as usize) % i;
        order.swap(i, j);
    }
    let mut buf = vec![0u32; LINES * 16];
    for (i, &next) in order.iter().enumerate() {
        buf[i * 16] = next;
    }
    buf
}

/// Random pointer-chase hop count across the 16 MiB buffer (used for ns/access calculation).
pub const CHASE_HOPS: u32 = 32_768;

/// Median docked render-thread frame time (ms) above which docked frames are flagged as slow.
pub const SLOW_FRAME_MS_THRESHOLD: f32 = 6.0;

/// Minimum 16 MiB random-access latency (ns) used alongside slow frames to identify slow-memory environments.
/// Normal native/fast VM sits around 80–150 ns; VM slow mode in game can sit as low as 190–220 ns.
pub const SLOW_MEMORY_NS_THRESHOLD: f32 = 170.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PerfVerdict {
    Normal,
    SlowMemory,
    SlowFrames,
}

impl PerfVerdict {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::SlowMemory => "SLOW_MEMORY",
            Self::SlowFrames => "SLOW_FRAMES",
        }
    }
}

pub fn classify_dock_perf(frame_median_ms: f32, chase: ChaseSummary) -> PerfVerdict {
    if frame_median_ms < SLOW_FRAME_MS_THRESHOLD {
        PerfVerdict::Normal
    } else if chase.min_ns >= SLOW_MEMORY_NS_THRESHOLD {
        PerfVerdict::SlowMemory
    } else {
        PerfVerdict::SlowFrames
    }
}

/// Plain, player-readable docked frame-time + memory-latency verdict line.
/// When `frame_median_ms` is `None` (no redrawn docked frames recorded), logs `docked frame n/a` instead of `0.0 ms (normal)`.
pub fn format_dock_perf_verdict(frame_median_ms: Option<f32>, window_desc: &str, chase: ChaseSummary) -> String {
    let Some(frame_median_ms) = frame_median_ms else {
        return format!(
            "[panel-lib] docked frame n/a (no redraws {window_desc}); memory latency {:.0} ns min / {:.0} ns median",
            chase.min_ns, chase.median_ns
        );
    };
    match classify_dock_perf(frame_median_ms, chase) {
        PerfVerdict::Normal => format!(
            "[panel-lib] docked frame {frame_median_ms:.1} ms median {window_desc} (normal); memory latency {:.0} ns min / {:.0} ns median",
            chase.min_ns, chase.median_ns
        ),
        PerfVerdict::SlowMemory => format!(
            "[panel-lib] docked frame {frame_median_ms:.1} ms median {window_desc} (SLOW); memory latency {:.0} ns min / {:.0} ns median (high, normal is about 100-150): SLOW MEMORY MODE - this machine/VM is serving memory slower than normal, which makes docked panels render slowly. This is an environment issue (often a virtual machine), not a panel-lib bug.",
            chase.min_ns, chase.median_ns
        ),
        PerfVerdict::SlowFrames => format!(
            "[panel-lib] docked frame {frame_median_ms:.1} ms median {window_desc} (SLOW); memory latency {:.0} ns min / {:.0} ns median (normal): SLOW FRAMES, memory normal - please report this log to the mod author.",
            chase.min_ns, chase.median_ns
        ),
    }
}

fn median_f32(vals: &mut [f32]) -> Option<f32> {
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let mid = vals.len() / 2;
    Some(if vals.len() % 2 == 1 { vals[mid] } else { (vals[mid - 1] + vals[mid]) * 0.5 })
}

const DOCK_INITIAL_WINDOW: Duration = Duration::from_secs(3);
const DOCK_BUCKET_LEN: Duration = Duration::from_secs(1);
const DOCK_LATER_BUCKETS: usize = 10;
const DOCK_LATER_MIN_SLOW_BUCKETS: usize = 6;
const DOCK_RECENT_MAX_AGE: Duration = Duration::from_secs(30);
const MAX_INITIAL_SAMPLES: usize = 4096;
const MAX_BUCKET_SAMPLES: usize = 1024;

#[derive(Debug, PartialEq)]
enum WatchAction {
    Initial3s(Option<f32>),
    LaterSlow10s(f32),
}

/// Tracks redrawn docked frame durations over the initial 3 s window and subsequent 1 s time-weighted buckets
/// (sliding 10-second window). Time-weighting by 1 s buckets prevents high-FPS fast periods (~200 FPS) from
/// outvoting low-FPS slow periods (~28 FPS) by frame count when slowness sets in mid-session.
/// Emits at most one initial 3 s check and at most one later SLOW alert per session (never downgrades
/// from SLOW back to normal, and runs no extra work or chases during normal sessions).
#[derive(Default)]
struct DockPerfWatch {
    window_start: Option<Instant>,
    initial_logged: bool,
    slow_logged: bool,
    samples: Vec<f32>,
    recent_secs: VecDeque<(Instant, f32)>,
}

impl DockPerfWatch {
    fn on_frame(&mut self, now: Instant, docked: bool, redrawn: bool, frame_ms: f32) -> Option<WatchAction> {
        if self.slow_logged {
            return None;
        }
        if !docked {
            self.window_start = None;
            self.samples.clear();
            self.recent_secs.clear();
            return None;
        }
        let start = *self.window_start.get_or_insert(now);
        let sample_cap = if self.initial_logged { MAX_BUCKET_SAMPLES } else { MAX_INITIAL_SAMPLES };
        if redrawn && self.samples.len() < sample_cap {
            self.samples.push(frame_ms);
        }
        if !self.initial_logged {
            if now.saturating_duration_since(start) >= DOCK_INITIAL_WINDOW {
                self.initial_logged = true;
                let median = median_f32(&mut self.samples);
                self.samples.clear();
                if median.is_some_and(|m| m >= SLOW_FRAME_MS_THRESHOLD) {
                    self.slow_logged = true;
                    self.samples.shrink_to_fit();
                    self.recent_secs.clear();
                    self.recent_secs.shrink_to_fit();
                    self.window_start = None;
                } else {
                    self.window_start = Some(now);
                }
                return Some(WatchAction::Initial3s(median));
            }
        } else if now.saturating_duration_since(start) >= DOCK_BUCKET_LEN {
            self.window_start = Some(now);
            if let Some(sec_med) = median_f32(&mut self.samples) {
                self.samples.clear();
                self.recent_secs.push_back((now, sec_med));
                while let Some(&(ts, _)) = self.recent_secs.front() {
                    if now.saturating_duration_since(ts) > DOCK_RECENT_MAX_AGE {
                        self.recent_secs.pop_front();
                    } else {
                        break;
                    }
                }
                while self.recent_secs.len() > DOCK_LATER_BUCKETS {
                    self.recent_secs.pop_front();
                }
                if self.recent_secs.len() == DOCK_LATER_BUCKETS {
                    let slow_count = self
                        .recent_secs
                        .iter()
                        .filter(|&&(_, m)| m >= SLOW_FRAME_MS_THRESHOLD)
                        .count();
                    if slow_count >= DOCK_LATER_MIN_SLOW_BUCKETS {
                        let mut vals: Vec<f32> = self.recent_secs.iter().map(|&(_, m)| m).collect();
                        let med = median_f32(&mut vals).unwrap_or(SLOW_FRAME_MS_THRESHOLD);
                        self.slow_logged = true;
                        self.samples.shrink_to_fit();
                        self.recent_secs.clear();
                        self.recent_secs.shrink_to_fit();
                        self.window_start = None;
                        return Some(WatchAction::LaterSlow10s(med));
                    }
                }
            }
        }
        None
    }
}

/// Run `mem_chase_calibration` 3 times across disjoint segments of the 16 MiB cycle (advancing `cursor`) and
/// return `(min_run, ChaseSummary)` so transient scheduling spikes do not trigger a false SLOW MEMORY MODE alarm
/// while avoiding L2/L3 cache warming between runs.
fn mem_chase_calibration_3x(buf: &[u32], cursor: &mut usize) -> (MemCal, ChaseSummary) {
    let mut runs = [
        mem_chase_calibration(buf, cursor),
        mem_chase_calibration(buf, cursor),
        mem_chase_calibration(buf, cursor),
    ];
    runs.sort_by(|a, b| a.ms.total_cmp(&b.ms));
    let min = runs[0];
    let med = runs[1];
    let summary = ChaseSummary {
        min_ns: min.ms * 1_000_000. / CHASE_HOPS as f32,
        median_ns: med.ms * 1_000_000. / CHASE_HOPS as f32,
    };
    (min, summary)
}

/// Dependent random pointer-chasing over 16 MiB (32,768 hops across 4,096 pages, one load per 64 B cache line).
/// Defeats hardware stride prefetching and exceeds L1/L2 dTLB to expose L3/DRAM/EPT/page-placement latency.
fn mem_chase_calibration(buf: &[u32], cursor: &mut usize) -> MemCal {
    let t0 = Instant::now();
    let c0 = thread_cycles();
    let pf0 = process_mem_info().page_faults;
    let mut idx = std::hint::black_box(*cursor);
    for _ in 0..CHASE_HOPS {
        // SAFETY: make_chase_buf stores values < LINES, so idx * 16 < buf.len().
        idx = unsafe { *buf.get_unchecked(idx * 16) } as usize;
    }
    *cursor = std::hint::black_box(idx);
    let pf1 = process_mem_info().page_faults;
    let c1 = thread_cycles();
    MemCal {
        ms: t0.elapsed().as_secs_f32() * 1000.,
        mcycles: c1.saturating_sub(c0) as f32 / 1_000_000.,
        pf: pf1.wrapping_sub(pf0),
    }
}

impl Host {
    unsafe fn gl_finish(&self) {
        if let Some(f) = self.gl_finish {
            unsafe { f() }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// Serialize headless GL tests that read process-wide `alloc_stats::snapshot()`.
    static HEADLESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Unchanged docked panels must hit gpui's cached view path instead of rebuilding when another panel updates.
    #[test]
    fn unchanged_docked_panels_reuse_cached_render() {
        let _guard = HEADLESS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let gl = crate::headless::Headless::new(1280, 720).unwrap();
        let mut host = unsafe { Host::new(&mut |s| gl.loader.load(s), size(px(1280.), px(720.)), 1.).unwrap() };
        let vals: Vec<f32> = (0..40).map(|i| (i as f32 * 0.25).sin() * 50. + 50.).collect();
        let make = |chart_tick: usize, console_msg: &str| {
            let mut rows = Vec::new();
            for i in 0..16 {
                rows.push(serde_json::json!({"t": "key_value", "k": format!("Param {i}"), "v": format!("v{i}")}));
            }
            serde_json::json!({
                "accent": "#5b8def",
                "status": "ready",
                "menus": [],
                "panels": [
                    {
                        "id": "p:charts",
                        "title": "Charts",
                        "w": 320.0,
                        "h": 420.0,
                        "body": [
                            {"t": "line_chart", "h": 110.0, "legend": true, "series": [{"name": "S", "values": vals, "fill": true}]},
                            {"t": "gauge", "value": (chart_tick % 100) as f32, "min": 0.0, "max": 100.0, "size": 90.0},
                            {"t": "key_value", "k": "Tick", "v": format!("{chart_tick}")}
                        ]
                    },
                    {"id": "p:static", "title": "Static", "w": 300.0, "h": 420.0, "body": rows},
                    {"id": "p:console", "title": "Console", "w": 600.0, "h": 180.0, "body": [{"t": "text", "s": console_msg}]}
                ]
            })
            .to_string()
        };
        host.set_tree_json(&make(1, "a")).unwrap();
        host.frame(1280., 720., 1.);
        host.command_json(r#"{"op":"layout","left":[["p:static"]],"right":[["p:charts"]],"bottom":[["p:console"]]}"#).unwrap();
        host.frame(1280., 720., 1.);
        host.set_tree_json(&make(2, "a")).unwrap();
        host.frame(1280., 720., 1.);

        // Updating only p:console must keep p:charts and p:static cached (far fewer bytes than rebuilding charts).
        host.set_tree_json(&make(2, "b")).unwrap();
        let a0 = crate::alloc_stats::snapshot();
        host.app.frame(host.window, false);
        let a1 = crate::alloc_stats::snapshot();
        let console_only_kb = (a1.bytes - a0.bytes) as f64 / 1024.0;

        // Updating p:charts rebuilds p:charts (including its paths) while p:static and p:console stay cached.
        host.set_tree_json(&make(3, "b")).unwrap();
        let b0 = crate::alloc_stats::snapshot();
        host.app.frame(host.window, false);
        let b1 = crate::alloc_stats::snapshot();
        let chart_dirty_kb = (b1.bytes - b0.bytes) as f64 / 1024.0;

        assert!(
            console_only_kb < chart_dirty_kb * 0.75,
            "expected cached charts to save significant allocs (console_only={console_only_kb:.1}KB vs chart_dirty={chart_dirty_kb:.1}KB)"
        );
        host.shutdown();
    }

    #[test]
    fn dock_perf_verdict_classification_and_text() {
        // Fast frames stay normal regardless of a transient memory reading.
        let fast = ChaseSummary { min_ns: 125.0, median_ns: 132.0 };
        assert_eq!(classify_dock_perf(2.55, fast), PerfVerdict::Normal);
        assert_eq!(classify_dock_perf(5.9, ChaseSummary { min_ns: 210.0, median_ns: 230.0 }), PerfVerdict::Normal);
        let ok = format_dock_perf_verdict(Some(2.55), "over 3 s", fast);
        assert_eq!(
            ok,
            "[panel-lib] docked frame 2.5 ms median over 3 s (normal); memory latency 125 ns min / 132 ns median"
        );

        // No redrawn samples -> explicit n/a (never 0.0 ms / normal).
        let na = format_dock_perf_verdict(None, "over 3 s", fast);
        assert_eq!(
            na,
            "[panel-lib] docked frame n/a (no redraws over 3 s); memory latency 125 ns min / 132 ns median"
        );
        assert!(!na.contains("(normal)"));
        assert!(!na.contains("0.0 ms"));

        // Slow frames + elevated memory (>= 170 ns, incl. 190-220 ns in-game VM slow mode) -> SLOW MEMORY MODE.
        let vm_slow = ChaseSummary { min_ns: 192.0, median_ns: 205.0 };
        assert_eq!(classify_dock_perf(14.79, vm_slow), PerfVerdict::SlowMemory);
        let slow_mem = format_dock_perf_verdict(Some(14.79), "over 3 s", vm_slow);
        assert!(slow_mem.contains("docked frame 14.8 ms median over 3 s (SLOW)"));
        assert!(slow_mem.contains("memory latency 192 ns min / 205 ns median (high, normal is about 100-150): SLOW MEMORY MODE"));

        // Slow frames + normal memory (< 170 ns) -> report to mod author.
        let norm_mem = ChaseSummary { min_ns: 120.0, median_ns: 135.0 };
        assert_eq!(classify_dock_perf(11.4, norm_mem), PerfVerdict::SlowFrames);
        let slow_fr = format_dock_perf_verdict(Some(11.4), "over 3 s", norm_mem);
        assert!(slow_fr.contains("docked frame 11.4 ms median over 3 s (SLOW)"));
        assert!(slow_fr.contains("SLOW FRAMES, memory normal - please report this log to the mod author."));
    }

    /// Docked frame sampling works with dev profiling off and ignores unchanged re-present frames so high-FPS
    /// idle frames cannot dilute the median to 0.0 ms.
    #[test]
    fn dock_3s_verdict_works_with_profiling_off() {
        let _guard = HEADLESS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let gl = crate::headless::Headless::new(1280, 720).unwrap();
        let mut host = unsafe { Host::new(&mut |s| gl.loader.load(s), size(px(1280.), px(720.)), 1.).unwrap() };
        assert!(!host.prof.gpu, "profiling must be off by default");

        let make = |tick: usize| {
            serde_json::json!({
                "accent": "#5b8def",
                "menus": [],
                "panels": [{
                    "id": "p:live",
                    "title": "Live",
                    "w": 300.0,
                    "h": 300.0,
                    "body": [
                        {"t": "heading", "s": "Live"},
                        {"t": "key_value", "k": "Tick", "v": format!("{tick}")},
                        {"t": "progress", "value": ((tick % 10) as f32) / 10.0}
                    ]
                }]
            })
            .to_string()
        };

        host.set_tree_json(&make(0)).unwrap();
        host.frame(1280., 720., 1.);
        host.command_json(r#"{"op":"layout","right":[["p:live"]]}"#).unwrap();
        host.frame(1280., 720., 1.); // on_dock

        // Simulate high-FPS game loop (9 unchanged re-presents per 1 UI update) with profiling off.
        for tick in 1..=10 {
            host.set_tree_json(&make(tick)).unwrap();
            host.frame(1280., 720., 1.); // redrawn
            for _ in 0..9 {
                host.frame(1280., 720., 1.); // unchanged re-present
            }
        }

        // Only the redrawn frames should be in dock_watch.samples (not all ~101 frames), with a real >0 median.
        assert!(
            host.dock_watch.samples.len() >= 10 && host.dock_watch.samples.len() <= 13,
            "expected only redrawn frames to be sampled, got {}",
            host.dock_watch.samples.len()
        );
        let mut samples = host.dock_watch.samples.clone();
        let med = median_f32(&mut samples).expect("expected median sample");
        assert!(med > 0.05, "expected non-zero redraw median, got {med:.4} ms");

        // Trigger the dock_3s verdict and verify it formats cleanly without 0.0 ms.
        let (_, chase) = host.run_mem_diag("test");
        let line = format_dock_perf_verdict(Some(med), "over 3 s", chase);
        assert!(line.starts_with("[panel-lib] docked frame "));
        assert!(!line.contains("0.0 ms"), "unexpected 0.0 ms in verdict: {line}");

        host.shutdown();
    }

    #[test]
    fn dock_perf_watch_later_10s_slow_fps_fair_and_no_downgrade() {
        let t0 = Instant::now();

        // Case 1: Normal at 3 s (2.0 ms), stays fast at high FPS (~200 FPS) for 12 s, then transitions to slow
        // at low FPS (~30 FPS, 13.0 ms). Time-weighted 1 s buckets must fire LaterSlow10s once 6 of the last
        // 10 active seconds are slow (not outvoted by the high-FPS fast frames), and never fire again.
        let mut w = DockPerfWatch::default();
        assert_eq!(w.on_frame(t0, true, true, 2.0), None);
        assert_eq!(w.on_frame(t0 + Duration::from_secs(1), true, false, 0.02), None);
        assert_eq!(w.on_frame(t0 + Duration::from_secs(3), true, true, 2.0), Some(WatchAction::Initial3s(Some(2.0))));

        // 12 fast seconds at 200 redraws/sec -> stays normal, no action.
        for sec in 0..12u64 {
            let base = t0 + Duration::from_secs(3 + sec);
            for f in 1..=200u64 {
                let ts = base + Duration::from_millis(f * 5);
                assert_eq!(w.on_frame(ts, true, true, 1.9), None);
            }
        }

        // Transition to slow mode (30 redraws/sec at 13.0 ms): must trigger within 6 s (at sec 6 of slowness).
        let mut fired = None;
        for sec in 0..10u64 {
            let base = t0 + Duration::from_secs(15 + sec);
            for f in 1..=30u64 {
                let ts = base + Duration::from_millis((f * 1000) / 30);
                if let Some(act) = w.on_frame(ts, true, true, 13.0) {
                    assert!(fired.is_none(), "must fire at most once");
                    fired = Some((sec + 1, act));
                }
            }
        }
        assert_eq!(fired, Some((6, WatchAction::LaterSlow10s(13.0))));
        // Further slow or fast windows never fire again.
        for sec in 25..45u64 {
            assert_eq!(w.on_frame(t0 + Duration::from_secs(sec), true, true, 18.0), None);
            assert_eq!(w.on_frame(t0 + Duration::from_secs(sec + 25), true, true, 1.5), None);
        }
        assert!(w.samples.is_empty());
        assert!(w.recent_secs.is_empty());

        // Case 2: Transient 4 s spike in an otherwise normal session does NOT trigger LaterSlow10s.
        let mut w_spike = DockPerfWatch::default();
        assert_eq!(w_spike.on_frame(t0, true, true, 2.0), None);
        assert_eq!(w_spike.on_frame(t0 + Duration::from_secs(3), true, true, 2.0), Some(WatchAction::Initial3s(Some(2.0))));
        for sec in 4..=25u64 {
            let ms = if (10..14).contains(&sec) { 15.0 } else { 2.0 };
            assert_eq!(w_spike.on_frame(t0 + Duration::from_secs(sec), true, true, ms), None);
        }

        // Case 3: Already slow at 3 s -> never fires a later line and never downgrades to normal.
        let mut w2 = DockPerfWatch::default();
        assert_eq!(w2.on_frame(t0, true, true, 13.9), None);
        assert_eq!(w2.on_frame(t0 + Duration::from_secs(3), true, true, 14.1), Some(WatchAction::Initial3s(Some(14.0))));
        for sec in 4..=30u64 {
            assert_eq!(w2.on_frame(t0 + Duration::from_secs(sec), true, true, 15.0), None);
            assert_eq!(w2.on_frame(t0 + Duration::from_secs(sec + 30), true, true, 1.8), None);
        }

        // Case 4: Idle at 3 s (n/a), then slow over 10 active seconds -> catches it.
        let mut w3 = DockPerfWatch::default();
        assert_eq!(w3.on_frame(t0, true, false, 0.02), None);
        assert_eq!(w3.on_frame(t0 + Duration::from_secs(3), true, false, 0.02), Some(WatchAction::Initial3s(None)));
        let mut fired3 = None;
        for sec in 1..=12u64 {
            if let Some(act) = w3.on_frame(t0 + Duration::from_secs(3 + sec), true, true, 12.0) {
                fired3 = Some((sec, act));
            }
        }
        assert_eq!(fired3, Some((10, WatchAction::LaterSlow10s(12.0))));
    }

    #[test]
    fn native_image_same_size_updates_in_place_without_atlas_churn() {
        let _guard = HEADLESS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let gl = crate::headless::Headless::new(640, 480).unwrap();
        let mut host = unsafe { Host::new(&mut |s| gl.loader.load(s), size(px(640.), px(480.)), 1.).unwrap() };
        let key = "unit:inplace";
        let solid = |b: u8, g: u8, r: u8, n: usize| -> Vec<u8> { [b, g, r, 255].repeat(n) };

        // Double put BEFORE first paint: latest pixels (red) must win when first painted.
        crate::native_view::put_image(key, 16, 16, &solid(0, 230, 0, 16 * 16)).unwrap();
        crate::native_view::put_image(key, 16, 16, &solid(0, 0, 230, 16 * 16)).unwrap();
        let tree = serde_json::json!({
            "accent": "#5b8def",
            "menus": [],
            "panels": [{
                "id": "p:img",
                "title": "Img",
                "w": 300.0,
                "h": 240.0,
                "body": [{"t": "native", "id": "s", "kind": "panel-lib.sample", "h": 140.0, "props": {"label": "t", "image": key}}]
            }]
        })
        .to_string();
        host.set_tree_json(&tree).unwrap();
        gl.clear_game();
        host.frame(640., 480., 1.);

        let a0 = host.atlas_stats();
        let f0 = host.atlas_flushes();
        assert_eq!(a0.poly_textures, 1);

        // Same-size replace: zero atlas allocs/removes/texture drops, +1 in_place_updates, +1 atlas_flushes.
        crate::native_view::put_image(key, 16, 16, &solid(230, 0, 0, 16 * 16)).unwrap();
        gl.clear_game();
        host.frame(640., 480., 1.);
        let a1 = host.atlas_stats();
        let f1 = host.atlas_flushes();
        assert_eq!(a1.in_place_updates, a0.in_place_updates + 1, "expected in-place atlas update");
        assert_eq!(a1.allocs, a0.allocs, "same-size replace must not allocate a new atlas tile");
        assert_eq!(a1.removes, a0.removes, "same-size replace must not remove an atlas tile");
        assert_eq!(a1.textures_created, a0.textures_created, "same-size replace must not create a GL texture");
        assert_eq!(a1.textures_dropped, a0.textures_dropped, "same-size replace must not drop a GL texture");
        assert_eq!(f1, f0 + 1, "in-place upload must bump atlas_flushes for offscreen/Vulkan readback");

        // Different-size replace: drops old tile and allocates a new one cleanly.
        crate::native_view::put_image(key, 32, 32, &solid(0, 230, 0, 32 * 32)).unwrap();
        gl.clear_game();
        host.frame(640., 480., 1.);
        let a2 = host.atlas_stats();
        assert_eq!(a2.removes, a1.removes + 1);
        assert_eq!(a2.allocs, a1.allocs + 1);

        crate::native_view::remove_image(key);
        host.frame(640., 480., 1.);
        host.shutdown();
    }
}
