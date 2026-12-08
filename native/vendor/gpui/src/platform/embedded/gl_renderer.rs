//! OpenGL (3.2 core / GLSL 1.50) renderer for gpui scenes, drawing into the host's currently bound framebuffer.
//! A port of the blade/Metal renderers' batching and shaders. Every GL state it touches is saved and restored,
//! so it can run inside another application's frame (Minecraft, Sodium, Iris...).

use super::gl_atlas::GlAtlas;
use crate::{AtlasTextureId, Background, DevicePixels, PrimitiveBatch, Scene, Size};
use glow::HasContext as _;
use std::sync::Arc;

const SHADER_SRC: &str = include_str!("shaders.glsl");
const DATA_WIDTH: i32 = 2048;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Quad,
    Shadow,
    Underline,
    Mono,
    Poly,
    PathRaster,
    PathSprite,
}

impl Kind {
    fn define(self) -> &'static str {
        match self {
            Kind::Quad => "QUAD",
            Kind::Shadow => "SHADOW",
            Kind::Underline => "UNDERLINE",
            Kind::Mono => "MONO",
            Kind::Poly => "POLY",
            Kind::PathRaster => "PATH_RASTER",
            Kind::PathSprite => "PATH_SPRITE",
        }
    }
    const ALL: [Kind; 7] = [
        Kind::Quad,
        Kind::Shadow,
        Kind::Underline,
        Kind::Mono,
        Kind::Poly,
        Kind::PathRaster,
        Kind::PathSprite,
    ];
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
    Paths {
        first_vertex: i32,
        vertex_count: i32,
        raster_base: i32,
        sprites_base: i32,
        sprites_count: i32,
        /// Union of the batch's clipped path bounds, device px (x, y, w, h), top-left origin.
        region: [f32; 4],
    },
}

struct PathTarget {
    size: (i32, i32),
    msaa_fbo: glow::Framebuffer,
    msaa_rb: glow::Renderbuffer,
    resolve_fbo: glow::Framebuffer,
    resolve_tex: glow::Texture,
}

struct Gpu {
    programs: Vec<(Kind, Program)>,
    vao: glow::VertexArray,
    path_vao: glow::VertexArray,
    path_vbo: glow::Buffer,
    data_tex: glow::Texture,
    data_rows: i32,
    path_vbo_bytes: usize,
    max_samples: i32,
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
    path_target: Option<PathTarget>,
    data: Vec<f32>,
    path_vertices: Vec<f32>,
    cmds: Vec<Cmd>,
    failed: bool,
    /// glGetTexLevelParameteriv (glow 0.16 has no wrapper): host texture sizes for cover-fit sprites.
    get_tex_level_iv: Option<unsafe extern "system" fn(u32, i32, u32, *mut i32)>,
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
            path_target: None,
            data: Vec::new(),
            path_vertices: Vec::new(),
            cmds: Vec::new(),
            failed: false,
        }
    }

    pub(crate) fn gl(&self) -> &glow::Context {
        &self.gl
    }

    /// Draw [scene] into the currently bound draw framebuffer, which is [viewport] device pixels large.
    pub(crate) fn draw(&mut self, scene: &Scene, viewport: Size<DevicePixels>) {
        if self.failed || viewport.width.0 <= 0 || viewport.height.0 <= 0 {
            return;
        }
        unsafe {
            let saved = self.save_state();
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
            self.pack(scene);
            log::trace!(target: "panel_gpui_gl", "draw {}x{}: {} cmds, {} texels, {} path verts", viewport.width.0, viewport.height.0, self.cmds.len(), self.data.len() / 4, self.path_vertices.len() / 5);
            self.execute(viewport, saved.draw_fbo);
            self.restore_state(&saved);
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

    fn push_bg(data: &mut Vec<f32>, bg: &Background) {
        Self::push4(data, bg.tag as u32 as f32, bg.color_space as u32 as f32, bg.gradient_angle_or_pattern_height, 0.0);
        Self::push4(data, bg.solid.h, bg.solid.s, bg.solid.l, bg.solid.a);
        let c0 = &bg.colors[0];
        let c1 = &bg.colors[1];
        Self::push4(data, c0.color.h, c0.color.s, c0.color.l, c0.color.a);
        Self::push4(data, c1.color.h, c1.color.s, c1.color.l, c1.color.a);
        Self::push4(data, c0.percentage, c1.percentage, 0.0, 0.0);
    }

    fn texel(data: &Vec<f32>) -> i32 {
        (data.len() / 4) as i32
    }

    fn pack(&mut self, scene: &Scene) {
        self.data.clear();
        self.path_vertices.clear();
        self.cmds.clear();
        let data = &mut self.data;
        for batch in scene.batches() {
            match batch {
                PrimitiveBatch::Quads(quads) => {
                    let base = Self::texel(data);
                    for q in quads {
                        let b = &q.bounds;
                        let m = &q.content_mask.bounds;
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        let bg = &q.background;
                        Self::push4(data, bg.tag as u32 as f32, bg.color_space as u32 as f32, bg.gradient_angle_or_pattern_height, q.border_style as u32 as f32);
                        Self::push4(data, bg.solid.h, bg.solid.s, bg.solid.l, bg.solid.a);
                        let c0 = &bg.colors[0];
                        let c1 = &bg.colors[1];
                        Self::push4(data, c0.color.h, c0.color.s, c0.color.l, c0.color.a);
                        Self::push4(data, c1.color.h, c1.color.s, c1.color.l, c1.color.a);
                        Self::push4(data, c0.percentage, c1.percentage, 0.0, 0.0);
                        let bc = &q.border_color;
                        Self::push4(data, bc.h, bc.s, bc.l, bc.a);
                        let r = &q.corner_radii;
                        Self::push4(data, r.top_left.0, r.top_right.0, r.bottom_right.0, r.bottom_left.0);
                        let w = &q.border_widths;
                        Self::push4(data, w.top.0, w.right.0, w.bottom.0, w.left.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Quad, base, stride: 10, count: quads.len() as i32, texture: None });
                }
                PrimitiveBatch::Shadows(shadows) => {
                    let base = Self::texel(data);
                    for s in shadows {
                        let b = &s.bounds;
                        let m = &s.content_mask.bounds;
                        let r = &s.corner_radii;
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, r.top_left.0, r.top_right.0, r.bottom_right.0, r.bottom_left.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        Self::push4(data, s.color.h, s.color.s, s.color.l, s.color.a);
                        Self::push4(data, s.blur_radius.0, 0.0, 0.0, 0.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Shadow, base, stride: 5, count: shadows.len() as i32, texture: None });
                }
                PrimitiveBatch::Underlines(underlines) => {
                    let base = Self::texel(data);
                    for u in underlines {
                        let b = &u.bounds;
                        let m = &u.content_mask.bounds;
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        Self::push4(data, m.origin.x.0, m.origin.y.0, m.size.width.0, m.size.height.0);
                        Self::push4(data, u.color.h, u.color.s, u.color.l, u.color.a);
                        Self::push4(data, u.thickness.0, (u.wavy & 0xFF) as f32, 0.0, 0.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Underline, base, stride: 4, count: underlines.len() as i32, texture: None });
                }
                PrimitiveBatch::MonochromeSprites { texture_id, sprites } => {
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
                PrimitiveBatch::PolychromeSprites { texture_id, sprites } => {
                    let base = Self::texel(data);
                    // Host GL texture size, read once per batch (one texture per batch) if a sprite asks for cover-fit.
                    let mut host_size: Option<Option<(f32, f32)>> = None;
                    for s in sprites {
                        let b = &s.bounds;
                        let m = &s.content_mask.bounds;
                        let r = &s.corner_radii;
                        let t = &s.tile.bounds;
                        let mut uv = [t.origin.x.0 as f32, t.origin.y.0 as f32, t.size.width.0 as f32, t.size.height.0 as f32];
                        if s.pad & 2 != 0 && texture_id.index & 0x8000_0000 != 0 {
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
                        Self::push4(data, uv[0], uv[1], uv[2], uv[3]);
                        Self::push4(data, if s.grayscale { 1.0 } else { 0.0 }, s.opacity, (s.pad & 1) as f32, 0.0);
                    }
                    self.cmds.push(Cmd::Instances { kind: Kind::Poly, base, stride: 5, count: sprites.len() as i32, texture: Some(texture_id) });
                }
                PrimitiveBatch::Paths(paths) => {
                    if paths.is_empty() {
                        continue;
                    }
                    let raster_base = Self::texel(data);
                    let first_vertex = (self.path_vertices.len() / 5) as i32;
                    for (ix, path) in paths.iter().enumerate() {
                        let clip = path.bounds.intersect(&path.content_mask.bounds);
                        Self::push4(data, clip.origin.x.0, clip.origin.y.0, clip.size.width.0, clip.size.height.0);
                        Self::push_bg(data, &path.color);
                        for v in &path.vertices {
                            self.path_vertices.extend_from_slice(&[
                                v.xy_position.x.0,
                                v.xy_position.y.0,
                                v.st_position.x,
                                v.st_position.y,
                                ix as f32,
                            ]);
                        }
                    }
                    let vertex_count = (self.path_vertices.len() / 5) as i32 - first_vertex;
                    // Copy each pixel once: disjoint bounds when all paths share a draw order, else one union rect.
                    let sprites_base = Self::texel(data);
                    let first = &paths[0];
                    let mut sprites_count = 0;
                    if paths.last().unwrap().order == first.order {
                        for path in paths {
                            let b = path.clipped_bounds();
                            Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                            sprites_count += 1;
                        }
                    } else {
                        let mut b = first.clipped_bounds();
                        for path in paths.iter().skip(1) {
                            b = b.union(&path.clipped_bounds());
                        }
                        Self::push4(data, b.origin.x.0, b.origin.y.0, b.size.width.0, b.size.height.0);
                        sprites_count = 1;
                    }
                    // Only this region of the intermediate target is cleared, rasterized and resolved.
                    let mut ub = first.clipped_bounds();
                    for path in paths.iter().skip(1) {
                        ub = ub.union(&path.clipped_bounds());
                    }
                    let region = [ub.origin.x.0, ub.origin.y.0, ub.size.width.0, ub.size.height.0];
                    self.cmds.push(Cmd::Paths { first_vertex, vertex_count, raster_base, sprites_base, sprites_count, region });
                }
                PrimitiveBatch::Surfaces(_) => {
                    // Video surfaces (CVPixelBuffer) are not supported by the embedded renderer.
                }
            }
        }
    }

    // ---------------------------------------------------------------- execution

    unsafe fn execute(&mut self, viewport: Size<DevicePixels>, target: Option<glow::Framebuffer>) {
        let (w, h) = (viewport.width.0, viewport.height.0);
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
            return;
        }
        unsafe {
            self.upload_data();
            self.upload_path_vertices();
            let needs_paths = self.cmds.iter().any(|c| matches!(c, Cmd::Paths { .. }));
            if needs_paths {
                self.ensure_path_target(w, h);
            }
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
            gl.bind_texture(glow::TEXTURE_2D, Some(gpu.data_tex));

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
                            // Host GL textures (Window::paint_gl_texture): top bit set, tile coords are 0..1.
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
                    Cmd::Paths { first_vertex, vertex_count, raster_base, sprites_base, sprites_count, region } => {
                        let Some(pt) = self.path_target.as_ref() else { continue };
                        // Scissor to the batch's bounds (GL window coords, bottom-left origin, 2px pad):
                        // a full-window MSAA clear + resolve per batch costs ~10 ms at 2560x1600.
                        let x0 = ((region[0].floor() as i32) - 2).clamp(0, w);
                        let x1 = ((region[0] + region[2]).ceil() as i32 + 2).clamp(0, w);
                        let y0 = (h - ((region[1] + region[3]).ceil() as i32) - 2).clamp(0, h);
                        let y1 = (h - (region[1].floor() as i32) + 2).clamp(0, h);
                        if x1 <= x0 || y1 <= y0 {
                            continue;
                        }
                        gl.enable(glow::SCISSOR_TEST);
                        gl.scissor(x0, y0, x1 - x0, y1 - y0);
                        // 1. rasterize into the (multisampled) intermediate target
                        let raster_fbo = if gpu.max_samples > 1 { pt.msaa_fbo } else { pt.resolve_fbo };
                        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(raster_fbo));
                        gl.clear_color(0.0, 0.0, 0.0, 0.0);
                        gl.clear(glow::COLOR_BUFFER_BIT);
                        let program = Self::program(gpu, Kind::PathRaster);
                        gl.use_program(Some(program.program));
                        Self::set_common(gl, program, w, h, raster_base, 6);
                        gl.bind_vertex_array(Some(gpu.path_vao));
                        gl.draw_arrays(glow::TRIANGLES, first_vertex, vertex_count);
                        // 2. resolve
                        if gpu.max_samples > 1 {
                            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(pt.msaa_fbo));
                            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(pt.resolve_fbo));
                            gl.blit_framebuffer(x0, y0, x1, y1, x0, y0, x1, y1, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                        }
                        gl.disable(glow::SCISSOR_TEST);
                        // 3. composite onto the target
                        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, target);
                        let program = Self::program(gpu, Kind::PathSprite);
                        gl.use_program(Some(program.program));
                        Self::set_common(gl, program, w, h, sprites_base, 1);
                        gl.active_texture(glow::TEXTURE1);
                        gl.bind_texture(glow::TEXTURE_2D, Some(pt.resolve_tex));
                        gl.active_texture(glow::TEXTURE0);
                        gl.uniform_1_i32(program.u_atlas.as_ref(), 1);
                        gl.bind_vertex_array(Some(gpu.vao));
                        gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, sprites_count);
                    }
                }
            }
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

    unsafe fn upload_data(&mut self) {
        let texels = (self.data.len() / 4) as i32;
        let rows = ((texels + DATA_WIDTH - 1) / DATA_WIDTH).max(1);
        self.data.resize((rows * DATA_WIDTH * 4) as usize, 0.0);
        let gpu = self.gpu.as_mut().unwrap();
        let gl = &self.gl;
        let bytes: &[u8] = bytemuck_cast(&self.data);
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(gpu.data_tex));
            if rows > gpu.data_rows {
                let alloc_rows = (rows as u32).next_power_of_two() as i32;
                gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA32F as i32, DATA_WIDTH, alloc_rows, 0, glow::RGBA, glow::FLOAT, glow::PixelUnpackData::Slice(None));
                gpu.data_rows = alloc_rows;
            }
            gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, DATA_WIDTH, rows, glow::RGBA, glow::FLOAT, glow::PixelUnpackData::Slice(Some(bytes)));
        }
    }

    unsafe fn upload_path_vertices(&mut self) {
        if self.path_vertices.is_empty() {
            return;
        }
        let gpu = self.gpu.as_mut().unwrap();
        let gl = &self.gl;
        let bytes: &[u8] = bytemuck_cast(&self.path_vertices);
        unsafe {
            gl.bind_vertex_array(Some(gpu.path_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(gpu.path_vbo));
            if bytes.len() > gpu.path_vbo_bytes {
                gpu.path_vbo_bytes = bytes.len().next_power_of_two();
                gl.buffer_data_size(glow::ARRAY_BUFFER, gpu.path_vbo_bytes as i32, glow::STREAM_DRAW);
            }
            gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, bytes);
        }
    }

    unsafe fn ensure_path_target(&mut self, w: i32, h: i32) {
        if self.path_target.as_ref().is_some_and(|t| t.size == (w, h)) {
            return;
        }
        unsafe {
            if let Some(old) = self.path_target.take() {
                self.gl.delete_framebuffer(old.msaa_fbo);
                self.gl.delete_renderbuffer(old.msaa_rb);
                self.gl.delete_framebuffer(old.resolve_fbo);
                self.gl.delete_texture(old.resolve_tex);
            }
            let gl = &self.gl;
            let samples = self.gpu.as_ref().unwrap().max_samples.min(4);
            let resolve_tex = gl.create_texture().unwrap();
            gl.bind_texture(glow::TEXTURE_2D, Some(resolve_tex));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
            let resolve_fbo = gl.create_framebuffer().unwrap();
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(resolve_fbo));
            gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(resolve_tex), 0);
            let msaa_rb = gl.create_renderbuffer().unwrap();
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(msaa_rb));
            gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples.max(1), glow::RGBA8, w, h);
            let msaa_fbo = gl.create_framebuffer().unwrap();
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(msaa_fbo));
            gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(msaa_rb));
            self.path_target = Some(PathTarget { size: (w, h), msaa_fbo, msaa_rb, resolve_fbo, resolve_tex });
        }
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
            let path_vao = gl.create_vertex_array().map_err(anyhow::Error::msg)?;
            let path_vbo = gl.create_buffer().map_err(anyhow::Error::msg)?;
            gl.bind_vertex_array(Some(path_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(path_vbo));
            gl.buffer_data_size(glow::ARRAY_BUFFER, 64 * 1024, glow::STREAM_DRAW);
            let stride = 5 * 4;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, 8);
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 1, glow::FLOAT, false, stride, 16);
            let data_tex = gl.create_texture().map_err(anyhow::Error::msg)?;
            gl.bind_texture(glow::TEXTURE_2D, Some(data_tex));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
            let max_samples = gl.get_parameter_i32(glow::MAX_SAMPLES);
            log::info!(
                "embedded GL renderer ready: {} / {} (max samples {max_samples})",
                gl.get_parameter_string(glow::RENDERER),
                gl.get_parameter_string(glow::VERSION)
            );
            Ok(Gpu { programs, vao, path_vao, path_vbo, data_tex, data_rows: 0, path_vbo_bytes: 64 * 1024, max_samples })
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
            gl.bind_attrib_location(program, 0, "a_xy");
            gl.bind_attrib_location(program, 1, "a_st");
            gl.bind_attrib_location(program, 2, "a_path");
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
                gl.delete_vertex_array(gpu.path_vao);
                gl.delete_buffer(gpu.path_vbo);
                gl.delete_texture(gpu.data_tex);
            }
            if let Some(pt) = self.path_target.take() {
                gl.delete_framebuffer(pt.msaa_fbo);
                gl.delete_renderbuffer(pt.msaa_rb);
                gl.delete_framebuffer(pt.resolve_fbo);
                gl.delete_texture(pt.resolve_tex);
            }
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
