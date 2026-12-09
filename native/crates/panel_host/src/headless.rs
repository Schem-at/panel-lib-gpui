//! Headless GL harness for tests and benchmarks (macOS CGL / Windows WGL): a core-profile context
//! plus an offscreen FBO that stands in for Minecraft's default framebuffer.
use crate::gl_loader::GlLoader;
use std::ffi::{CStr, c_char, c_void};

#[cfg(target_os = "macos")]
#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(attribs: *const i32, pix: *mut *mut c_void, npix: *mut i32) -> i32;
    fn CGLCreateContext(pix: *mut c_void, share: *mut c_void, ctx: *mut *mut c_void) -> i32;
    fn CGLSetCurrentContext(ctx: *mut c_void) -> i32;
}

#[cfg(target_os = "windows")]
mod win_wgl {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    pub struct WndClassA {
        pub style: u32,
        pub lpfn_wnd_proc: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize,
        pub cb_cls_extra: i32,
        pub cb_wnd_extra: i32,
        pub h_instance: *mut c_void,
        pub h_icon: *mut c_void,
        pub h_cursor: *mut c_void,
        pub hbr_background: *mut c_void,
        pub lpsz_menu_name: *const c_char,
        pub lpsz_class_name: *const c_char,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct PixelFormatDescriptor {
        pub n_size: u16,
        pub n_version: u16,
        pub dw_flags: u32,
        pub i_pixel_type: u8,
        pub c_color_bits: u8,
        pub c_red_bits: u8,
        pub c_red_shift: u8,
        pub c_green_bits: u8,
        pub c_green_shift: u8,
        pub c_blue_bits: u8,
        pub c_blue_shift: u8,
        pub c_alpha_bits: u8,
        pub c_alpha_shift: u8,
        pub c_accum_bits: u8,
        pub c_accum_red_bits: u8,
        pub c_accum_green_bits: u8,
        pub c_accum_blue_bits: u8,
        pub c_accum_alpha_bits: u8,
        pub c_depth_bits: u8,
        pub c_stencil_bits: u8,
        pub c_aux_buffers: u8,
        pub i_layer_type: u8,
        pub b_reserved: u8,
        pub dw_layer_mask: u32,
        pub dw_visible_mask: u32,
        pub dw_damage_mask: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetModuleHandleA(module_name: *const c_char) -> *mut c_void;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn RegisterClassA(wnd_class: *const WndClassA) -> u16;
        pub fn DefWindowProcA(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
        pub fn CreateWindowExA(
            ex_style: u32,
            class_name: *const c_char,
            window_name: *const c_char,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: *mut c_void,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> *mut c_void;
        pub fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        pub fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
        pub fn DestroyWindow(hwnd: *mut c_void) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        pub fn ChoosePixelFormat(hdc: *mut c_void, pfd: *const PixelFormatDescriptor) -> i32;
        pub fn SetPixelFormat(hdc: *mut c_void, format: i32, pfd: *const PixelFormatDescriptor) -> i32;
    }

    #[link(name = "opengl32")]
    unsafe extern "system" {
        pub fn wglCreateContext(hdc: *mut c_void) -> *mut c_void;
        pub fn wglDeleteContext(hglrc: *mut c_void) -> i32;
        pub fn wglMakeCurrent(hdc: *mut c_void, hglrc: *mut c_void) -> i32;
        pub fn wglGetProcAddress(name: *const c_char) -> *const c_void;
    }

    pub struct WglContext {
        hwnd: *mut c_void,
        hdc: *mut c_void,
        hglrc: *mut c_void,
    }

    impl WglContext {
        pub fn new(fw: i32, fh: i32) -> anyhow::Result<Self> {
            const CS_OWNDC: u32 = 0x0020;
            const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
            const PFD_DOUBLEBUFFER: u32 = 0x0000_0001;
            const PFD_DRAW_TO_WINDOW: u32 = 0x0000_0004;
            const PFD_SUPPORT_OPENGL: u32 = 0x0000_0020;
            const PFD_TYPE_RGBA: u8 = 0;
            const WGL_CONTEXT_MAJOR_VERSION_ARB: i32 = 0x2091;
            const WGL_CONTEXT_MINOR_VERSION_ARB: i32 = 0x2092;
            const WGL_CONTEXT_PROFILE_MASK_ARB: i32 = 0x9126;
            const WGL_CONTEXT_CORE_PROFILE_BIT_ARB: i32 = 0x0001;

            let class_name = c"PanelLibHeadlessGL";
            unsafe {
                let hinst = GetModuleHandleA(std::ptr::null());
                let wc = WndClassA {
                    style: CS_OWNDC,
                    lpfn_wnd_proc: DefWindowProcA,
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance: hinst,
                    h_icon: std::ptr::null_mut(),
                    h_cursor: std::ptr::null_mut(),
                    hbr_background: std::ptr::null_mut(),
                    lpsz_menu_name: std::ptr::null(),
                    lpsz_class_name: class_name.as_ptr(),
                };
                // Ignore 0 (ERROR_CLASS_ALREADY_EXISTS if Headless::new is called twice).
                let _ = RegisterClassA(&wc);
                let hwnd = CreateWindowExA(
                    0,
                    class_name.as_ptr(),
                    c"panel-lib-headless".as_ptr(),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    fw.max(16),
                    fh.max(16),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null_mut(),
                );
                anyhow::ensure!(!hwnd.is_null(), "CreateWindowExA failed");
                let hdc = GetDC(hwnd);
                if hdc.is_null() {
                    DestroyWindow(hwnd);
                    anyhow::bail!("GetDC failed");
                }
                let pfd = PixelFormatDescriptor {
                    n_size: std::mem::size_of::<PixelFormatDescriptor>() as u16,
                    n_version: 1,
                    dw_flags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
                    i_pixel_type: PFD_TYPE_RGBA,
                    c_color_bits: 32,
                    c_alpha_bits: 8,
                    c_depth_bits: 24,
                    c_stencil_bits: 8,
                    ..Default::default()
                };
                let pf = ChoosePixelFormat(hdc, &pfd);
                if pf == 0 || SetPixelFormat(hdc, pf, &pfd) == 0 {
                    ReleaseDC(hwnd, hdc);
                    DestroyWindow(hwnd);
                    anyhow::bail!("ChoosePixelFormat/SetPixelFormat failed (pf={pf})");
                }
                let legacy = wglCreateContext(hdc);
                if legacy.is_null() || wglMakeCurrent(hdc, legacy) == 0 {
                    if !legacy.is_null() {
                        wglDeleteContext(legacy);
                    }
                    ReleaseDC(hwnd, hdc);
                    DestroyWindow(hwnd);
                    anyhow::bail!("wglCreateContext/wglMakeCurrent failed");
                }
                let mut hglrc = legacy;
                let create_attribs = wglGetProcAddress(c"wglCreateContextAttribsARB".as_ptr());
                if !create_attribs.is_null() && (create_attribs as usize) > 3 && (create_attribs as isize) != -1 {
                    type CreateAttribsFn =
                        unsafe extern "system" fn(*mut c_void, *mut c_void, *const i32) -> *mut c_void;
                    let f: CreateAttribsFn = std::mem::transmute(create_attribs);
                    let attribs = [
                        WGL_CONTEXT_MAJOR_VERSION_ARB,
                        3,
                        WGL_CONTEXT_MINOR_VERSION_ARB,
                        3,
                        WGL_CONTEXT_PROFILE_MASK_ARB,
                        WGL_CONTEXT_CORE_PROFILE_BIT_ARB,
                        0,
                    ];
                    let core = f(hdc, std::ptr::null_mut(), attribs.as_ptr());
                    if !core.is_null() && wglMakeCurrent(hdc, core) != 0 {
                        wglDeleteContext(legacy);
                        hglrc = core;
                    } else if !core.is_null() {
                        wglDeleteContext(core);
                        wglMakeCurrent(hdc, legacy);
                    }
                }
                Ok(Self { hwnd, hdc, hglrc })
            }
        }
    }

    impl Drop for WglContext {
        fn drop(&mut self) {
            unsafe {
                wglMakeCurrent(std::ptr::null_mut(), std::ptr::null_mut());
                wglDeleteContext(self.hglrc);
                ReleaseDC(self.hwnd, self.hdc);
                DestroyWindow(self.hwnd);
            }
        }
    }
}

pub struct Headless {
    pub loader: GlLoader,
    pub fbo: u32,
    pub fw: i32,
    pub fh: i32,
    #[cfg(target_os = "windows")]
    _ctx: win_wgl::WglContext,
}

impl Headless {
    pub fn new(fw: i32, fh: i32) -> anyhow::Result<Self> {
        #[cfg(target_os = "macos")]
        unsafe {
            let attribs = [99, 0x3200, 73, 8, 24, 11, 8, 0];
            let mut pix = std::ptr::null_mut();
            let mut n = 0;
            anyhow::ensure!(CGLChoosePixelFormat(attribs.as_ptr(), &mut pix, &mut n) == 0, "pixel format");
            let mut ctx = std::ptr::null_mut();
            anyhow::ensure!(CGLCreateContext(pix, std::ptr::null_mut(), &mut ctx) == 0, "context");
            CGLSetCurrentContext(ctx);
        }
        #[cfg(target_os = "windows")]
        let ctx = win_wgl::WglContext::new(fw, fh)?;

        let loader = GlLoader::new()?;
        let p_gen_fb = loader.load("glGenFramebuffers");
        anyhow::ensure!(
            !p_gen_fb.is_null(),
            "glGenFramebuffers unavailable (GL driver: {})",
            Self::gl_info_from(&loader)
        );
        let mut fbo = 0;
        unsafe {
            let gen_fb: unsafe extern "system" fn(i32, *mut u32) = std::mem::transmute(p_gen_fb);
            let bind_fb: unsafe extern "system" fn(u32, u32) = std::mem::transmute(loader.load("glBindFramebuffer"));
            let gen_rb: unsafe extern "system" fn(i32, *mut u32) = std::mem::transmute(loader.load("glGenRenderbuffers"));
            let bind_rb: unsafe extern "system" fn(u32, u32) = std::mem::transmute(loader.load("glBindRenderbuffer"));
            let storage: unsafe extern "system" fn(u32, u32, i32, i32) = std::mem::transmute(loader.load("glRenderbufferStorage"));
            let attach: unsafe extern "system" fn(u32, u32, u32, u32) = std::mem::transmute(loader.load("glFramebufferRenderbuffer"));
            let mut rb = 0;
            gen_fb(1, &mut fbo);
            gen_rb(1, &mut rb);
            bind_rb(0x8D41, rb);
            storage(0x8D41, 0x8058, fw, fh);
            bind_fb(0x8D40, fbo);
            attach(0x8D40, 0x8CE0, 0x8D41, rb);
        }
        let h = Self {
            loader,
            fbo,
            fw,
            fh,
            #[cfg(target_os = "windows")]
            _ctx: ctx,
        };
        h.clear_game();
        Ok(h)
    }

    fn gl_info_from(loader: &GlLoader) -> String {
        let p = loader.load("glGetString");
        if p.is_null() {
            return "unknown".into();
        }
        unsafe {
            let get_str: unsafe extern "system" fn(u32) -> *const c_char = std::mem::transmute(p);
            let s = |e: u32| {
                let ptr = get_str(e);
                if ptr.is_null() { "?" } else { CStr::from_ptr(ptr).to_str().unwrap_or("?") }
            };
            format!("{} | {} | {}", s(0x1F00), s(0x1F01), s(0x1F02))
        }
    }

    pub fn gl_info(&self) -> String {
        Self::gl_info_from(&self.loader)
    }

    /// Paint a stand-in "game frame" (sky gradient-ish blue) so overlay transparency is visible.
    pub fn clear_game(&self) {
        unsafe {
            let bind_fb: unsafe extern "system" fn(u32, u32) = std::mem::transmute(self.loader.load("glBindFramebuffer"));
            let clear_color: unsafe extern "system" fn(f32, f32, f32, f32) = std::mem::transmute(self.loader.load("glClearColor"));
            let clear: unsafe extern "system" fn(u32) = std::mem::transmute(self.loader.load("glClear"));
            bind_fb(0x8D40, self.fbo);
            clear_color(0.45, 0.65, 0.95, 1.0);
            clear(0x4000);
        }
    }

    pub fn gl_error(&self) -> u32 {
        unsafe {
            let get_error: unsafe extern "system" fn() -> u32 = std::mem::transmute(self.loader.load("glGetError"));
            get_error()
        }
    }

    /// RGBA of the framebuffer pixel at (x, y) from the top-left, in framebuffer pixels.
    pub fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let mut px = [0u8; 4];
        unsafe {
            let bind_fb: unsafe extern "system" fn(u32, u32) = std::mem::transmute(self.loader.load("glBindFramebuffer"));
            bind_fb(0x8CA8, self.fbo);
            let read: unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void) = std::mem::transmute(self.loader.load("glReadPixels"));
            read(x, self.fh - 1 - y, 1, 1, 0x1908, 0x1401, px.as_mut_ptr() as *mut c_void);
        }
        px
    }

    pub fn write_png(&self, path: &str) -> anyhow::Result<()> {
        let (fw, fh) = (self.fw, self.fh);
        let mut pixels = vec![0u8; (fw * fh * 4) as usize];
        unsafe {
            let bind_fb: unsafe extern "system" fn(u32, u32) = std::mem::transmute(self.loader.load("glBindFramebuffer"));
            bind_fb(0x8CA8, self.fbo);
            let read: unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void) = std::mem::transmute(self.loader.load("glReadPixels"));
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
