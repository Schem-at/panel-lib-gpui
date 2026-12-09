//! Headless smoke test (macOS): CGL core-profile context, offscreen FBO, render the demo view, write a PNG.
use gpui::{AppContext as _, Bounds, Size, WindowBounds, WindowOptions, point, px};
use gpui_embedded::{EmbeddedApp, EmbeddedHost};
use panel_host::{demo::DemoView, gl_loader::GlLoader};
use std::{ffi::c_void, rc::Rc, time::Duration};

struct Host;
impl EmbeddedHost for Host {}

#[cfg(target_os = "macos")]
#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(attribs: *const i32, pix: *mut *mut c_void, npix: *mut i32) -> i32;
    fn CGLCreateContext(pix: *mut c_void, share: *mut c_void, ctx: *mut *mut c_void) -> i32;
    fn CGLSetCurrentContext(ctx: *mut c_void) -> i32;
}

type GenFn = unsafe extern "C" fn(i32, *mut u32);
type BindFn = unsafe extern "C" fn(u32, u32);

fn main() -> anyhow::Result<()> {
    panel_host::logger::init();
    let out = std::env::args().nth(1).unwrap_or_else(|| "offscreen.png".into());
    let (w, h, scale) = (1280i32, 720i32, 2.0f32);
    unsafe {
        let attribs = [99, 0x3200, 73, 8, 24, 11, 8, 0];
        let mut pix = std::ptr::null_mut();
        let mut n = 0;
        anyhow::ensure!(CGLChoosePixelFormat(attribs.as_ptr(), &mut pix, &mut n) == 0, "pixel format");
        let mut ctx = std::ptr::null_mut();
        anyhow::ensure!(CGLCreateContext(pix, std::ptr::null_mut(), &mut ctx) == 0, "context");
        CGLSetCurrentContext(ctx);
    }
    let loader = GlLoader::new()?;
    let (fw, fh) = ((w as f32 * scale) as i32, (h as f32 * scale) as i32);
    // Offscreen target standing in for Minecraft's default framebuffer.
    let fbo = unsafe {
        let gen_fb: GenFn = std::mem::transmute(loader.load("glGenFramebuffers"));
        let bind_fb: BindFn = std::mem::transmute(loader.load("glBindFramebuffer"));
        let gen_rb: GenFn = std::mem::transmute(loader.load("glGenRenderbuffers"));
        let bind_rb: BindFn = std::mem::transmute(loader.load("glBindRenderbuffer"));
        let storage: unsafe extern "C" fn(u32, u32, i32, i32) = std::mem::transmute(loader.load("glRenderbufferStorage"));
        let attach: unsafe extern "C" fn(u32, u32, u32, u32) = std::mem::transmute(loader.load("glFramebufferRenderbuffer"));
        let clear_color: unsafe extern "C" fn(f32, f32, f32, f32) = std::mem::transmute(loader.load("glClearColor"));
        let clear: unsafe extern "C" fn(u32) = std::mem::transmute(loader.load("glClear"));
        let mut fbo = 0;
        let mut rb = 0;
        gen_fb(1, &mut fbo);
        gen_rb(1, &mut rb);
        bind_rb(0x8D41, rb);
        storage(0x8D41, 0x8058, fw, fh); // RGBA8
        bind_fb(0x8D40, fbo);
        attach(0x8D40, 0x8CE0, 0x8D41, rb);
        // A "game frame": sky blue so transparency is visible.
        clear_color(0.45, 0.65, 0.95, 1.0);
        clear(0x4000);
        fbo
    };

    let app = unsafe { EmbeddedApp::new(Rc::new(Host), (), &mut |s| loader.load(s)) };
    let size = Size { width: px(w as f32), height: px(h as f32) };
    app.set_default_viewport(size, scale);
    let handle = app.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size })),
                titlebar: None,
                focus: true,
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            |_, cx| cx.new(|_| DemoView),
        )
        .map(|h| h.into())
    })?;
    app.set_active(handle, true);
    app.pump(Duration::from_millis(50));
    app.frame(handle, true);
    app.pump(Duration::from_millis(50));
    app.frame(handle, true);

    let mut pixels = vec![0u8; (fw * fh * 4) as usize];
    unsafe {
        let bind_fb: BindFn = std::mem::transmute(loader.load("glBindFramebuffer"));
        bind_fb(0x8CA8, fbo); // READ
        let read: unsafe extern "C" fn(i32, i32, i32, i32, u32, u32, *mut c_void) = std::mem::transmute(loader.load("glReadPixels"));
        read(0, 0, fw, fh, 0x1908, 0x1401, pixels.as_mut_ptr() as *mut c_void);
        let get_error: unsafe extern "C" fn() -> u32 = std::mem::transmute(loader.load("glGetError"));
        println!("glGetError = 0x{:x}", get_error());
    }
    // GL rows are bottom-up.
    let row = (fw * 4) as usize;
    let mut flipped = vec![0u8; pixels.len()];
    for y in 0..fh as usize {
        flipped[y * row..(y + 1) * row].copy_from_slice(&pixels[(fh as usize - 1 - y) * row..(fh as usize - y) * row]);
    }
    let file = std::fs::File::create(&out)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), fw as u32, fh as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&flipped)?;
    println!("wrote {out} ({fw}x{fh})");
    Ok(())
}
