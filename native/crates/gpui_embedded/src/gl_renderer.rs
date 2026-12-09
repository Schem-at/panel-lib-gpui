//! OpenGL (3.2 core / GLSL 1.50) renderer for gpui scenes, drawing into the host's currently bound framebuffer.
//! A port of the blade/Metal renderers' batching and shaders. Every GL state it touches is saved and restored,
//! so it can run inside another application's frame (Minecraft, Sodium, Iris...).

use super::gl_atlas::GlAtlas;
use gpui::{AnyWindowHandle, AtlasTextureId, Background, DevicePixels, PathCurve, PathPaint, PathTile, PrimitiveBatch, Scene, Size};
use glow::HasContext as _;
use std::{sync::Arc, time::{Duration, Instant}};

/// CPU/GL sub-stage timings from the most recent [GlRenderer::draw] call.
#[derive(Default, Clone, Copy, Debug)]
pub struct RenderTimings {
    pub save: Duration,
    pub pack: Duration,
    pub upload: Duration,
    pub exec: Duration,
    pub restore: Duration,
    pub data_bytes: usize,
    pub quads: usize,
    pub sprites: usize,
    pub paths: usize,
    pub path_tiles: usize,
    pub drew: bool,
}

impl RenderTimings {
    pub fn total(self) -> Duration {
        self.save + self.pack + self.upload + self.exec + self.restore
    }
}

const SHADER_SRC: &str = include_str!("shaders.glsl");
const DATA_WIDTH: i32 = 2048;
/// Rotating data-texture ring: prevents glTexSubImage2D from overwriting a texture still in flight on the GPU.
const DATA_TEX_SLOTS: usize = 3;
/// Texels per path paint (bounds, content mask, 5 background texels) and per path curve, in the data texture.
const PATH_PAINT_STRIDE: i32 = 7;
const PATH_CURVE_STRIDE: i32 = 3;

/// [Background] with its private fields readable: gpui lays it out with repr(C) for GPU upload, and every
/// renderer reads it as raw memory. Pinned to gpui-pre =0.3.14; the size check catches layout changes.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawStop {
    color: [f32; 4],
    percentage: f32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct RawBackground {
    tag: u32,
    color_space: u32,
    solid: [f32; 4],
    angle: f32,
    colors: [RawStop; 2],
    pad: u32,
}
const _: () = assert!(std::mem::size_of::<RawBackground>() == std::mem::size_of::<Background>());
impl RawBackground {
    fn of(bg: &Background) -> Self {
        // SAFETY: same size (checked above) and layout (repr(C) on both sides); every bit pattern is valid here.
        unsafe { std::mem::transmute_copy(bg) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Quad,
    Shadow,
    Underline,
    Mono,
    Poly,
    PathTile,
}

impl Kind {
    fn define(self) -> &'static str {
        match self {
            Kind::Quad => "QUAD",
            Kind::Shadow => "SHADOW",
            Kind::Underline => "UNDERLINE",
            Kind::Mono => "MONO",
            Kind::Poly => "POLY",
            Kind::PathTile => "PATH_TILE",
        }
    }
    const ALL: [Kind; 6] = [Kind::Quad, Kind::Shadow, Kind::Underline, Kind::Mono, Kind::Poly, Kind::PathTile];
}

struct Program {
    program: glow::Program,
    u_viewport: Option<glow::UniformLocation>,
    u_data: Option<glow::UniformLocation>,
    u_base: Option<glow::UniformLocation>,
    u_stride: Option<glow::UniformLocation>,
    u_data_width: Option<glow::UniformLocation>,
    u_atlas: Option<glow::UniformLocation>,
    u_atlas_size: Option<glow::UniformLocation>,
}

enum Cmd {
    Instances {
        kind: Kind,
        base: i32,
        stride: i32,
        count: i32,
        texture: Option<AtlasTextureId>,
    },
}

struct Gpu {
    programs: Vec<(Kind, Program)>,
    vao: glow::VertexArray,
    data_tex: [glow::Texture; DATA_TEX_SLOTS],
    data_rows: [i32; DATA_TEX_SLOTS],
    data_slot: usize,
}

/// Saved host GL state.
struct SavedState {
    program: Option<glow::Program>,
    vao: Option<glow::VertexArray>,
    array_buffer: Option<glow::Buffer>,
    unpack_buffer: Option<glow::Buffer>,
    active_texture: i32,
    tex0: Option<glow::Texture>,
    tex1: Option<glow::Texture>,
    sampler0: Option<glow::Sampler>,
    sampler1: Option<glow::Sampler>,
    draw_fbo: Option<glow::Framebuffer>,
    read_fbo: Option<glow::Framebuffer>,
    renderbuffer: Option<glow::Renderbuffer>,
    viewport: [i32; 4],
    scissor_box: [i32; 4],
    blend: bool,
    cull: bool,
    depth: bool,
    stencil: bool,
    scissor: bool,
    framebuffer_srgb: bool,
    blend_src_rgb: i32,
    blend_dst_rgb: i32,
    blend_src_a: i32,
    blend_dst_a: i32,
    blend_eq_rgb: i32,
    blend_eq_a: i32,
    color_mask: [bool; 4],
    depth_mask: bool,
    unpack_alignment: i32,
    unpack_row_length: i32,
    unpack_skip_rows: i32,
    unpack_skip_pixels: i32,
    polygon_mode: [i32; 2],
}

/// Renders gpui scenes with OpenGL.
pub struct GlRenderer {
    gl: glow::Context,
    atlas: Arc<GlAtlas>,
    gpu: Option<Gpu>,
    data: Vec<f32>,
    // Scratch for path batches (PaintedPath::append_to).
    path_paints: Vec<PathPaint>,
    path_curves: Vec<PathCurve>,
    path_tiles: Vec<PathTile>,
    cmds: Vec<Cmd>,
    failed: bool,
    /// glGetTexLevelParameteriv (glow 0.16 has no wrapper): host texture sizes for cover-fit sprites.
    get_tex_level_iv: Option<unsafe extern "system" fn(u32, i32, u32, *mut i32)>,
    /// Window + scene generation currently packed in `cmds` and `gpu.data_tex[gpu.data_slot]`.
    last_packed: Option<(AnyWindowHandle, u64)>,
    /// True when the last packed scene queried a host texture size (cover-fit), so re-presents must re-pack.
    has_cover_host_texture: bool,
    last_timings: RenderTimings,
}

impl GlRenderer {
    /// # Safety
    /// The loader must resolve GL entry points for the context that will be current whenever this renderer is used.
    pub(crate) unsafe fn new(
        loader: &mut dyn FnMut(&str) -> *const std::ffi::c_void,
        atlas: Arc<GlAtlas>,
    ) -> Self {
        let gl = unsafe { glow::Context::from_loader_function(|s| loader(s)) };
        let p = loader("glGetTexLevelParameteriv");
        let get_tex_level_iv = (!p.is_null())
            .then(|| unsafe { std::mem::transmute::<*const std::ffi::c_void, unsafe extern "system" fn(u32, i32, u32, *mut i32)>(p) });
        Self {
            get_tex_level_iv,
            gl,
            atlas,
            gpu: None,
            data: Vec::new(),
            path_paints: Vec::new(),
            path_curves: Vec::new(),
            path_tiles: Vec::new(),
            cmds: Vec::new(),
            failed: false,
            last_packed: None,
            has_cover_host_texture: false,
            last_timings: RenderTimings::default(),
        }
    }

    pub(crate) fn reset_timings(&mut self) {
        self.last_timings = RenderTimings::default();
    }

    pub(crate) fn last_timings(&self) -> RenderTimings {
        self.last_timings
    }

    pub(crate) fn gl(&self) -> &glow::Context {
        &self.gl
    }

    /// Draw [scene] into the currently bound draw framebuffer, which is [viewport] device pixels large.
    /// `scene_key` identifies the window and scene generation; when unchanged from the previous draw (and no
    /// host cover-fit texture needs re-querying), the packed commands and data texture are reused as-is.
    pub(crate) fn draw(&mut self, scene: &Scene, viewport: Size<DevicePixels>, scene_key: (AnyWindowHandle, u64)) {
        if self.failed || viewport.width.0 <= 0 || viewport.height.0 <= 0 {
            return;
        }
        unsafe {
            let t0 = Instant::now();
            let saved = self.save_state();
            let t_save = t0.elapsed();
            if self.gpu.is_none() {
                match self.init_gpu() {
                    Ok(gpu) => self.gpu = Some(gpu),
                    Err(err) => {
                        log::error!("embedded GL renderer init failed: {err:#}");
                        self.failed = true;
                        self.restore_state(&saved);
                        return;
                    }
                }
            }
            let reuse = self.last_packed == Some(scene_key);
            let t_pack = if reuse {
                Duration::ZERO
            } else {
                let t1 = Instant::now();
                self.pack(scene);
                t1.elapsed()
            };
            log::trace!(target: "panel_gpui_gl", "draw {}x{}: {} cmds, {} texels (reuse={reuse})", viewport.width.0, viewport.height.0, self.cmds.len(), self.data.len() / 4);
            let (upload, exec, data_bytes) = self.execute(viewport, saved.draw_fbo, !reuse);
            if !reuse {
                self.last_packed = if self.has_cover_host_texture { None } else { Some(scene_key) };
            }
            let t3 = Instant::now();
            self.restore_state(&saved);
            let t4 = Instant::now();
            self.last_timings = RenderTimings {
                save: t_save,
                pack: t_pack,
                upload,
                exec,
                restore: t4 - t3,
                data_bytes,
                quads: scene.quads.len(),
                sprites: scene.monochrome_sprites.len() + scene.polychrome_sprites.len(),
                paths: scene.paths.len(),
                path_tiles: scene.paths.iter().map(|p| p.tile_count()).sum(),
                drew: true,
            };
        }
    }

    // ---------------------------------------------------------------- packing

    /// Width and height of a host texture (binds it on the active unit; draw() restores the host's bindings).
    unsafe fn host_texture_size(
        gl: &glow::Context,
        get: Option<unsafe extern "system" fn(u32, i32, u32, *mut i32)>,
        tex: u32,
    ) -> Option<(f32, f32)> {
        let get = get?;
        let tex = std::num::NonZeroU32::new(tex)?;
        let (mut w, mut h) = (0, 0);
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(glow::NativeTexture(tex)));
            get(glow::TEXTURE_2D, 0, glow::TEXTURE_WIDTH, &mut w);
            get(glow::TEXTURE_2D, 0, glow::TEXTURE_HEIGHT, &mut h);
        }
        (w > 0 && h > 0).then_some((w as f32, h as f32))
    }

    /// Shrink a 0..1 UV rect (x, y, w, h; h may be negative for flipped textures) to the centred part of the texture
    /// that has the box's aspect ratio.
    fn cover_uv(uv: &mut [f32; 4], tex_aspect: f32, box_aspect: f32) {
        if !(tex_aspect > 0. && box_aspect > 0.) {
            return;
        }
        if tex_aspect > box_aspect {
            let f = box_aspect / tex_aspect;
            uv[0] += uv[2] * (1. - f) / 2.;
            uv[2] *= f;
        } else {
            let f = tex_aspect / box_aspect;
            uv[1] += uv[3] * (1. - f) / 2.;
            uv[3] *= f;
        }
    }

    fn push4(data: &mut Vec<f32>, a: f32, b: f32, c: f32, d: f32) {
        data.extend_from_slice(&[a, b, c, d]);
    }

    /// Five texels: (tag, color space, angle, extra), solid, stop 0 color, stop 1 color, (stop 0 %, stop 1 %).
    fn push_bg(data: &mut Vec<f32>, bg: &Background, extra: f32) {
        let bg = RawBackground::of(bg);
        Self::push4(data, bg.tag as f32, bg.color_space as f32, bg.angle, extra);
        data.extend_from_slice(&bg.solid);
        data.extend_from_slice(&bg.colors[0].color);
        data.extend_from_slice(&bg.colors[1].color);
        Self::push4(data, bg.colors[0].percentage, bg.colors[1].percentage, 0.0, 0.0);
    }

    fn texel(data: &Vec<f32>) -> i32 {
        (data.len() / 4) as i32
    }

    fn pack(&mut self, scene: &Scene) {
        self.data.clear();
        self.cmds.clear();
        self.has_cover_host_texture = false;
        let data = &mut self.data;
        for batch in scene.batches() {
            match batch {
                PrimitiveBatch::Quads(range) => {
                    let quads = &scene.quads[range];
                    let base = Self::texel(data);
                    for q in quads {
                        let b = &q.bounds;
                        let m = &q.content_mask.bounds;
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        Self::push_bg(data, &q.background, q.border_style as u32 as f32);
                        let bc = &q.border_color;
                        Self::push4(data, bc.h, bc.s, bc.l, bc.a);
                        let r = &q.corner_radii;
                        Self::push4(data, r.top_left.0, r.top_right.0, r.bottom_right.0, r.bottom_left.0);
                        let w = &q.border_widths;
                        Self::push4(data, w.top.0, w.right.0, w.bottom.0, w.left.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Quad, base, stride: 10, count: quads.len() as i32, texture: None });
                }
                PrimitiveBatch::Shadows(range) => {
                    let shadows = &scene.shadows[range];
                    let base = Self::texel(data);
                    for s in shadows {
                        let b = &s.bounds;
                        let m = &s.content_mask.bounds;
                        let r = &s.corner_radii;
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, r.top_left.0, r.top_right.0, r.bottom_right.0, r.bottom_left.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        Self::push4(data, s.color.h, s.color.s, s.color.l, s.color.a);
                        Self::push4(data, s.blur_radius.0, if s.inset.as_bool() { 1.0 } else { 0.0 }, 0.0, 0.0);
                        let (sb, sr) = (&s.shape_bounds, &s.shape_corner_radii);
                        Self::push4(data, sb.origin.x.0, sb.origin.y.0, sb.size.width.0, sb.size.height.0);
                        Self::push4(data, sr.top_left.0, sr.top_right.0, sr.bottom_right.0, sr.bottom_left.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Shadow, base, stride: 7, count: shadows.len() as i32, texture: None });
                }
                PrimitiveBatch::Underlines(range) => {
                    let underlines = &scene.underlines[range];
                    let base = Self::texel(data);
                    for u in underlines {
                        let b = &u.bounds;
                        let m = &u.content_mask.bounds;
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        Self::push4(data, u.color.h, u.color.s, u.color.l, u.color.a);
                        Self::push4(data, u.thickness.0, u.wavy.as_bool() as u32 as f32, 0.0, 0.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Underline, base, stride: 4, count: underlines.len() as i32, texture: None });
                }
                PrimitiveBatch::MonochromeSprites { texture_id, range } => {
                    let sprites = &scene.monochrome_sprites[range];
                    let base = Self::texel(data);
                    for s in sprites {
                        let b = &s.bounds;
                        let m = &s.content_mask.bounds;
                        let t = &s.tile.bounds;
                        let rs = &s.transformation.rotation_scale;
                        let tr = &s.transformation.translation;
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        Self::push4(data, s.color.h, s.color.s, s.color.l, s.color.a);
                        Self::push4(data, t.origin.x.0 as f32, t.origin.y.0 as f32, t.size.width.0 as f32, t.size.height.0 as f32);
                        Self::push4(data, rs[0][0], rs[0][1], rs[1][0], rs[1][1]);
                        Self::push4(data, tr[0], tr[1], 0.0, 0.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Mono, base, stride: 6, count: sprites.len() as i32, texture: Some(texture_id) });
                }
                PrimitiveBatch::PolychromeSprites { texture_id, range } => {
                    let sprites = &scene.polychrome_sprites[range];
                    let base = Self::texel(data);
                    // Host GL texture size, read once per batch (one texture per batch) if a sprite asks for cover-fit.
                    let mut host_size: Option<Option<(f32, f32)>> = None;
                    for s in sprites {
                        let b = &s.bounds;
                        let m = &s.content_mask.bounds;
                        let r = &s.corner_radii;
                        let t = &s.tile.bounds;
                        let mut uv = [t.origin.x.0 as f32, t.origin.y.0 as f32, t.size.width.0 as f32, t.size.height.0 as f32];
                        let host = texture_id.index & 0x8000_0000 != 0;
                        let flags = if host { s.tile.tile_id.0 } else { 0 };
                        if host {
                            // Host texture tiles are in units of HOST_TILE_EXTENT: make them 0..1 UVs.
                            let e = crate::host_texture::HOST_TILE_EXTENT as f32;
                            uv = [uv[0] / e, uv[1] / e, uv[2] / e, uv[3] / e];
                        }
                        if flags & crate::host_texture::FLAG_COVER != 0 {
                            self.has_cover_host_texture = true;
                            let size = *host_size.get_or_insert_with(|| unsafe {
                                Self::host_texture_size(&self.gl, self.get_tex_level_iv, texture_id.index & 0x7fff_ffff)
                            });
                            if let Some((tw, th)) = size {
                                Self::cover_uv(&mut uv, tw / th, b.size.width.0 / b.size.height.0.max(1.));
                            }
                        }
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        Self::push4(data, r.top_left.0, r.top_right.0, r.bottom_right.0, r.bottom_left.0);
                        if flags & crate::host_texture::FLAG_FLIP_Y != 0 {
                            uv = [uv[0], 1.0 - uv[1], uv[2], -uv[3]];
                        }
                        let opaque = flags & crate::host_texture::FLAG_OPAQUE != 0;
                        Self::push4(data, uv[0], uv[1], uv[2], uv[3]);
                        Self::push4(data, if s.grayscale.as_bool() { 1.0 } else { 0.0 }, s.opacity, opaque as u32 as f32, 0.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Poly, base, stride: 5, count: sprites.len() as i32, texture: Some(texture_id) });
                }
                PrimitiveBatch::Paths(range) => {
                    // gpui bins each path into tiles of monotone quadratic curves; one instance per tile computes
                    // analytic coverage (the wgpu renderer's path_tile shader, ported).
                    let (paints, curves, tiles) = (&mut self.path_paints, &mut self.path_curves, &mut self.path_tiles);
                    paints.clear();
                    curves.clear();
                    tiles.clear();
                    for path in &scene.paths[range] {
                        path.append_to(paints, curves, tiles);
                    }
                    if tiles.is_empty() {
                        continue;
                    }
                    let paint_base = Self::texel(data);
                    for p in paints.iter() {
                        let b = &p.bounds;
                        let m = &p.content_mask.bounds;
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        Self::push_bg(data, &p.color, p.even_odd.as_bool() as u32 as f32);
                    }
                    let curve_base = Self::texel(data);
                    for c in curves.iter() {
                        Self::push4(data, c.p0.x, c.p0.y, c.p1.x, c.p1.y);
                        Self::push4(data, c.a.x, c.a.y, c.b.x, c.b.y);
                        Self::push4(data, c.sign, 0.0, 0.0, 0.0);
                    }
                    let base = Self::texel(data);
                    for t in tiles.iter() {
                        Self::push4(
                            data,
                            (paint_base + t.paint as i32 * PATH_PAINT_STRIDE) as f32,
                            (curve_base + t.curve_start as i32 * PATH_CURVE_STRIDE) as f32,
                            t.curve_count as f32,
                            t.backdrop as f32,
                        );
                        Self::push4(data, t.top_left.x, t.top_left.y, t.bottom_right.x, t.bottom_right.y);
                        Self::push4(data, t.reference.x, t.reference.y, 0.0, 0.0);
                        Self::push4(data, t.curves_top_left.x, t.curves_top_left.y, t.curves_bottom_right.x, t.curves_bottom_right.y);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::PathTile, base, stride: 4, count: tiles.len() as i32, texture: None });
                }
                PrimitiveBatch::SubpixelSprites { .. } | PrimitiveBatch::NativeViews(_) => {
                    // The embedded window reports no subpixel rendering and attaches no native views.
                }
                PrimitiveBatch::Surfaces(_) => {
                    // Video surfaces (CVPixelBuffer) are not supported by the embedded renderer.
                }
            }
        }
    }

    // ---------------------------------------------------------------- execution

    unsafe fn execute(&mut self, viewport: Size<DevicePixels>, target: Option<glow::Framebuffer>, upload_scene: bool) -> (Duration, Duration, usize) {
        let (w, h) = (viewport.width.0, viewport.height.0);
        let t_upload0 = Instant::now();
        unsafe {
            let gl = &self.gl;
            gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
            gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, 0);
            gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, 0);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_sampler(1, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_sampler(0, None);
            self.atlas.flush(gl);
        }
        if self.cmds.is_empty() {
            return (t_upload0.elapsed(), Duration::ZERO, 0);
        }
        unsafe {
            let data_bytes = if upload_scene { self.upload_data() } else { 0 };
            let t_exec0 = Instant::now();
            let gl = &self.gl;
            let gpu = self.gpu.as_ref().unwrap();
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, target);
            gl.viewport(0, 0, w, h);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            gl.color_mask(true, true, true, true);
            gl.depth_mask(false);
            gl.enable(glow::BLEND);
            gl.blend_equation_separate(glow::FUNC_ADD, glow::FUNC_ADD);
            gl.blend_func_separate(glow::ONE, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(gpu.data_tex[gpu.data_slot]));

            for cmd in &self.cmds {
                match *cmd {
                    Cmd::Instances { kind, base, stride, count, texture } => {
                        if count == 0 {
                            continue;
                        }
                        let program = Self::program(gpu, kind);
                        gl.use_program(Some(program.program));
                        Self::set_common(gl, program, w, h, base, stride);
                        if let Some(id) = texture {
                            // Host GL textures (host_texture_image): top bit set, UVs already 0..1.
                            let info = if id.index & 0x8000_0000 != 0 {
                                std::num::NonZeroU32::new(id.index & 0x7fff_ffff)
                                    .map(|n| (glow::NativeTexture(n), Size { width: DevicePixels(1), height: DevicePixels(1) }))
                            } else {
                                self.atlas.texture_info(id)
                            };
                            let Some((tex, size)) = info else { continue };
                            gl.active_texture(glow::TEXTURE1);
                            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                            gl.active_texture(glow::TEXTURE0);
                            gl.uniform_1_i32(program.u_atlas.as_ref(), 1);
                            gl.uniform_2_f32(program.u_atlas_size.as_ref(), size.width.0 as f32, size.height.0 as f32);
                        }
                        gl.bind_vertex_array(Some(gpu.vao));
                        gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, count);
                    }
                }
            }
            (t_exec0 - t_upload0, t_exec0.elapsed(), data_bytes)
        }
    }

    fn program(gpu: &Gpu, kind: Kind) -> &Program {
        &gpu.programs.iter().find(|(k, _)| *k == kind).unwrap().1
    }

    unsafe fn set_common(gl: &glow::Context, p: &Program, w: i32, h: i32, base: i32, stride: i32) {
        unsafe {
            gl.uniform_2_f32(p.u_viewport.as_ref(), w as f32, h as f32);
            gl.uniform_1_i32(p.u_data.as_ref(), 0);
            gl.uniform_1_i32(p.u_base.as_ref(), base);
            gl.uniform_1_i32(p.u_stride.as_ref(), stride);
            gl.uniform_1_i32(p.u_data_width.as_ref(), DATA_WIDTH);
        }
    }

    unsafe fn upload_data(&mut self) -> usize {
        let texels = (self.data.len() / 4) as i32;
        let rows = ((texels + DATA_WIDTH - 1) / DATA_WIDTH).max(1);
        self.data.resize((rows * DATA_WIDTH * 4) as usize, 0.0);
        let gpu = self.gpu.as_mut().unwrap();
        gpu.data_slot = (gpu.data_slot + 1) % DATA_TEX_SLOTS;
        let slot = gpu.data_slot;
        let gl = &self.gl;
        let bytes: &[u8] = bytemuck_cast(&self.data);
        let len = bytes.len();
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(gpu.data_tex[slot]));
            if rows > gpu.data_rows[slot] {
                let alloc_rows = (rows as u32).next_power_of_two() as i32;
                gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA32F as i32, DATA_WIDTH, alloc_rows, 0, glow::RGBA, glow::FLOAT, glow::PixelUnpackData::Slice(None));
                gpu.data_rows[slot] = alloc_rows;
            }
            gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, DATA_WIDTH, rows, glow::RGBA, glow::FLOAT, glow::PixelUnpackData::Slice(Some(bytes)));
        }
        len
    }

    // ---------------------------------------------------------------- setup

    unsafe fn init_gpu(&mut self) -> anyhow::Result<Gpu> {
        let gl = &self.gl;
        unsafe {
            let mut programs = Vec::new();
            for kind in Kind::ALL {
                programs.push((kind, Self::build_program(gl, kind)?));
            }
            let vao = gl.create_vertex_array().map_err(anyhow::Error::msg)?;
            let mut data_tex_vec = Vec::with_capacity(DATA_TEX_SLOTS);
            for _ in 0..DATA_TEX_SLOTS {
                let tex = gl.create_texture().map_err(anyhow::Error::msg)?;
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
                data_tex_vec.push(tex);
            }
            let data_tex: [glow::Texture; DATA_TEX_SLOTS] = data_tex_vec.try_into().unwrap();
            log::info!(
                "embedded GL renderer ready: {} / {}",
                gl.get_parameter_string(glow::RENDERER),
                gl.get_parameter_string(glow::VERSION)
            );
            Ok(Gpu { programs, vao, data_tex, data_rows: [0; DATA_TEX_SLOTS], data_slot: DATA_TEX_SLOTS - 1 })
        }
    }

    unsafe fn build_program(gl: &glow::Context, kind: Kind) -> anyhow::Result<Program> {
        unsafe {
            let program = gl.create_program().map_err(anyhow::Error::msg)?;
            let mut shaders = Vec::new();
            for (stage, ty) in [("VERTEX", glow::VERTEX_SHADER), ("FRAGMENT", glow::FRAGMENT_SHADER)] {
                let src = format!("#version 150\n#define {stage}\n#define {}\n{SHADER_SRC}", kind.define());
                let shader = gl.create_shader(ty).map_err(anyhow::Error::msg)?;
                gl.shader_source(shader, &src);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    anyhow::bail!("{:?} {stage} shader: {}", kind, gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
                shaders.push(shader);
            }
            gl.bind_frag_data_location(program, 0, "frag_color");
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                anyhow::bail!("{:?} link: {}", kind, gl.get_program_info_log(program));
            }
            for shader in shaders {
                gl.detach_shader(program, shader);
                gl.delete_shader(shader);
            }
            let loc = |name: &str| gl.get_uniform_location(program, name);
            Ok(Program {
                program,
                u_viewport: loc("u_viewport"),
                u_data: loc("u_data"),
                u_base: loc("u_base"),
                u_stride: loc("u_stride"),
                u_data_width: loc("u_data_width"),
                u_atlas: loc("u_atlas"),
                u_atlas_size: loc("u_atlas_size"),
            })
        }
    }

    /// Free every GL object. Call with the context current.
    pub(crate) fn destroy(&mut self) {
        unsafe {
            let gl = &self.gl;
            if let Some(gpu) = self.gpu.take() {
                for (_, p) in gpu.programs {
                    gl.delete_program(p.program);
                }
                gl.delete_vertex_array(gpu.vao);
                for tex in gpu.data_tex {
                    gl.delete_texture(tex);
                }
            }
            self.last_packed = None;
            self.atlas.destroy(gl);
        }
    }

    // ---------------------------------------------------------------- state

    unsafe fn save_state(&self) -> SavedState {
        let gl = &self.gl;
        unsafe {
            let active_texture = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            gl.active_texture(glow::TEXTURE0);
            let tex0 = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            let sampler0 = gl.get_parameter_sampler(glow::SAMPLER_BINDING);
            gl.active_texture(glow::TEXTURE1);
            let tex1 = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            let sampler1 = gl.get_parameter_sampler(glow::SAMPLER_BINDING);
            gl.active_texture(active_texture as u32);
            let mut viewport = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            let mut scissor_box = [0; 4];
            gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut scissor_box);
            let mut polygon_mode = [glow::FILL as i32; 2];
            gl.get_parameter_i32_slice(glow::POLYGON_MODE, &mut polygon_mode);
            SavedState {
                program: gl.get_parameter_program(glow::CURRENT_PROGRAM),
                vao: gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING),
                array_buffer: gl.get_parameter_buffer(glow::ARRAY_BUFFER_BINDING),
                unpack_buffer: gl.get_parameter_buffer(glow::PIXEL_UNPACK_BUFFER_BINDING),
                active_texture,
                tex0,
                tex1,
                sampler0,
                sampler1,
                draw_fbo: gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING),
                read_fbo: gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING),
                renderbuffer: gl.get_parameter_renderbuffer(glow::RENDERBUFFER_BINDING),
                viewport,
                scissor_box,
                blend: gl.is_enabled(glow::BLEND),
                cull: gl.is_enabled(glow::CULL_FACE),
                depth: gl.is_enabled(glow::DEPTH_TEST),
                stencil: gl.is_enabled(glow::STENCIL_TEST),
                scissor: gl.is_enabled(glow::SCISSOR_TEST),
                framebuffer_srgb: gl.is_enabled(glow::FRAMEBUFFER_SRGB),
                blend_src_rgb: gl.get_parameter_i32(glow::BLEND_SRC_RGB),
                blend_dst_rgb: gl.get_parameter_i32(glow::BLEND_DST_RGB),
                blend_src_a: gl.get_parameter_i32(glow::BLEND_SRC_ALPHA),
                blend_dst_a: gl.get_parameter_i32(glow::BLEND_DST_ALPHA),
                blend_eq_rgb: gl.get_parameter_i32(glow::BLEND_EQUATION_RGB),
                blend_eq_a: gl.get_parameter_i32(glow::BLEND_EQUATION_ALPHA),
                color_mask: gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK),
                depth_mask: gl.get_parameter_bool(glow::DEPTH_WRITEMASK),
                unpack_alignment: gl.get_parameter_i32(glow::UNPACK_ALIGNMENT),
                unpack_row_length: gl.get_parameter_i32(glow::UNPACK_ROW_LENGTH),
                unpack_skip_rows: gl.get_parameter_i32(glow::UNPACK_SKIP_ROWS),
                unpack_skip_pixels: gl.get_parameter_i32(glow::UNPACK_SKIP_PIXELS),
                polygon_mode,
            }
        }
    }

    unsafe fn restore_state(&self, s: &SavedState) {
        let gl = &self.gl;
        let set = |cap: u32, on: bool| unsafe { if on { gl.enable(cap) } else { gl.disable(cap) } };
        unsafe {
            gl.use_program(s.program);
            gl.bind_vertex_array(s.vao);
            gl.bind_buffer(glow::ARRAY_BUFFER, s.array_buffer);
            gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, s.unpack_buffer);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, s.tex1);
            gl.bind_sampler(1, s.sampler1);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, s.tex0);
            gl.bind_sampler(0, s.sampler0);
            gl.active_texture(s.active_texture as u32);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, s.draw_fbo);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, s.read_fbo);
            gl.bind_renderbuffer(glow::RENDERBUFFER, s.renderbuffer);
            gl.viewport(s.viewport[0], s.viewport[1], s.viewport[2], s.viewport[3]);
            gl.scissor(s.scissor_box[0], s.scissor_box[1], s.scissor_box[2], s.scissor_box[3]);
            set(glow::BLEND, s.blend);
            set(glow::CULL_FACE, s.cull);
            set(glow::DEPTH_TEST, s.depth);
            set(glow::STENCIL_TEST, s.stencil);
            set(glow::SCISSOR_TEST, s.scissor);
            set(glow::FRAMEBUFFER_SRGB, s.framebuffer_srgb);
            gl.blend_func_separate(s.blend_src_rgb as u32, s.blend_dst_rgb as u32, s.blend_src_a as u32, s.blend_dst_a as u32);
            gl.blend_equation_separate(s.blend_eq_rgb as u32, s.blend_eq_a as u32);
            gl.color_mask(s.color_mask[0], s.color_mask[1], s.color_mask[2], s.color_mask[3]);
            gl.depth_mask(s.depth_mask);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, s.unpack_alignment);
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, s.unpack_row_length);
            gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, s.unpack_skip_rows);
            gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, s.unpack_skip_pixels);
            gl.polygon_mode(glow::FRONT_AND_BACK, s.polygon_mode[0] as u32);
        }
    }
}

fn bytemuck_cast(data: &[f32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) }
}
