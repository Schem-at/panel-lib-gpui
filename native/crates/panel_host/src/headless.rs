//! Headless GL harness for tests (macOS CGL): a core-profile context plus an offscreen FBO that stands
//! in for Minecraft's default framebuffer.
use crate::gl_loader::GlLoader;
use std::ffi::c_void;

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(attribs: *const i32, pix: *mut *mut c_void, npix: *mut i32) -> i32;
    fn CGLCreateContext(pix: *mut c_void, share: *mut c_void, ctx: *mut *mut c_void) -> i32;
    fn CGLSetCurrentContext(ctx: *mut c_void) -> i32;
}

pub struct Headless {
    pub loader: GlLoader,
    pub fbo: u32,
    pub fw: i32,
    pub fh: i32,
}

impl Headless {
    pub fn new(fw: i32, fh: i32) -> anyhow::Result<Self> {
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
        let mut fbo = 0;
        unsafe {
            let gen_fb: unsafe extern "C" fn(i32, *mut u32) = std::mem::transmute(loader.load("glGenFramebuffers"));
            let bind_fb: unsafe extern "C" fn(u32, u32) = std::mem::transmute(loader.load("glBindFramebuffer"));
            let gen_rb: unsafe extern "C" fn(i32, *mut u32) = std::mem::transmute(loader.load("glGenRenderbuffers"));
            let bind_rb: unsafe extern "C" fn(u32, u32) = std::mem::transmute(loader.load("glBindRenderbuffer"));
            let storage: unsafe extern "C" fn(u32, u32, i32, i32) = std::mem::transmute(loader.load("glRenderbufferStorage"));
            let attach: unsafe extern "C" fn(u32, u32, u32, u32) = std::mem::transmute(loader.load("glFramebufferRenderbuffer"));
            let mut rb = 0;
            gen_fb(1, &mut fbo);
            gen_rb(1, &mut rb);
            bind_rb(0x8D41, rb);
            storage(0x8D41, 0x8058, fw, fh);
            bind_fb(0x8D40, fbo);
            attach(0x8D40, 0x8CE0, 0x8D41, rb);
        }
        let h = Self { loader, fbo, fw, fh };
        h.clear_game();
        Ok(h)
    }

    /// Paint a stand-in "game frame" (sky gradient-ish blue) so overlay transparency is visible.
    pub fn clear_game(&self) {
        unsafe {
            let bind_fb: unsafe extern "C" fn(u32, u32) = std::mem::transmute(self.loader.load("glBindFramebuffer"));
            let clear_color: unsafe extern "C" fn(f32, f32, f32, f32) = std::mem::transmute(self.loader.load("glClearColor"));
            let clear: unsafe extern "C" fn(u32) = std::mem::transmute(self.loader.load("glClear"));
            bind_fb(0x8D40, self.fbo);
            clear_color(0.45, 0.65, 0.95, 1.0);
            clear(0x4000);
        }
    }

    pub fn gl_error(&self) -> u32 {
        unsafe {
            let get_error: unsafe extern "C" fn() -> u32 = std::mem::transmute(self.loader.load("glGetError"));
            get_error()
        }
    }

    /// RGBA of the framebuffer pixel at (x, y) from the top-left, in framebuffer pixels.
    pub fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let mut px = [0u8; 4];
        unsafe {
            let bind_fb: unsafe extern "C" fn(u32, u32) = std::mem::transmute(self.loader.load("glBindFramebuffer"));
            bind_fb(0x8CA8, self.fbo);
            let read: unsafe extern "C" fn(i32, i32, i32, i32, u32, u32, *mut c_void) = std::mem::transmute(self.loader.load("glReadPixels"));
            read(x, self.fh - 1 - y, 1, 1, 0x1908, 0x1401, px.as_mut_ptr() as *mut c_void);
        }
        px
    }

    pub fn write_png(&self, path: &str) -> anyhow::Result<()> {
        let (fw, fh) = (self.fw, self.fh);
        let mut pixels = vec![0u8; (fw * fh * 4) as usize];
        unsafe {
            let bind_fb: unsafe extern "C" fn(u32, u32) = std::mem::transmute(self.loader.load("glBindFramebuffer"));
            bind_fb(0x8CA8, self.fbo);
            let read: unsafe extern "C" fn(i32, i32, i32, i32, u32, u32, *mut c_void) = std::mem::transmute(self.loader.load("glReadPixels"));
            read(0, 0, fw, fh, 0x1908, 0x1401, pixels.as_mut_ptr() as *mut c_void);
        }
        let row = (fw * 4) as usize;
        let mut flipped = vec![0u8; pixels.len()];
        for y in 0..fh as usize {
            flipped[y * row..(y + 1) * row].copy_from_slice(&pixels[(fh as usize - 1 - y) * row..(fh as usize - y) * row]);
        }
        let file = std::fs::File::create(path)?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), fw as u32, fh as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&flipped)?;
        Ok(())
    }
}
