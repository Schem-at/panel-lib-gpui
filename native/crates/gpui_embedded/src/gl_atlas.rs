//! Sprite atlas for the embedded GL renderer. Tiles are allocated on the CPU (etagere) immediately; pixel
//! uploads are queued and flushed by the renderer right before drawing, on the thread that owns the GL context.

use gpui::{
    AtlasKey, AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, DevicePixels, PlatformAtlas, Point,
    Size, TileId,
};
use anyhow::{Context as _, Result};
use collections::FxHashMap;
use etagere::BucketedAtlasAllocator;
use glow::HasContext as _;
use parking_lot::Mutex;
use std::borrow::Cow;

const DEFAULT_ATLAS_SIZE: i32 = 1024;
const MAX_ATLAS_SIZE: i32 = 8192;

/// Snapshot of sprite/glyph atlas state for per-launch diagnostics.
#[derive(Default, Clone, Copy, Debug)]
pub struct AtlasStats {
    pub mono_textures: usize,
    pub poly_textures: usize,
    pub tiles: usize,
    pub allocs: u64,
    pub removes: u64,
    pub textures_created: u64,
    pub textures_dropped: u64,
}

pub(crate) struct GlAtlas(Mutex<GlAtlasState>);

#[derive(Default)]
struct GlAtlasState {
    monochrome: Vec<Option<GlAtlasTexture>>,
    polychrome: Vec<Option<GlAtlasTexture>>,
    tiles_by_key: FxHashMap<AtlasKey, AtlasTile>,
    /// Textures to delete on the GL thread.
    garbage: Vec<glow::Texture>,
    allocs: u64,
    removes: u64,
    textures_created: u64,
    textures_dropped: u64,
}

struct GlAtlasTexture {
    id: AtlasTextureId,
    allocator: BucketedAtlasAllocator,
    size: Size<DevicePixels>,
    gl_texture: Option<glow::Texture>,
    pending: Vec<(Bounds<DevicePixels>, Vec<u8>)>,
    live_keys: u32,
}

impl GlAtlas {
    pub(crate) fn new() -> Self {
        GlAtlas(Mutex::new(GlAtlasState::default()))
    }

    pub(crate) fn stats(&self) -> AtlasStats {
        let state = self.0.lock();
        AtlasStats {
            mono_textures: state.monochrome.iter().filter(|t| t.is_some()).count(),
            poly_textures: state.polychrome.iter().filter(|t| t.is_some()).count(),
            tiles: state.tiles_by_key.len(),
            allocs: state.allocs,
            removes: state.removes,
            textures_created: state.textures_created,
            textures_dropped: state.textures_dropped,
        }
    }

    /// Create missing GL textures and upload queued tiles. Must run with the GL context current.
    pub(crate) unsafe fn flush(&self, gl: &glow::Context) {
        let mut state = self.0.lock();
        for texture in state.garbage.drain(..) {
            unsafe { gl.delete_texture(texture) };
        }
        let GlAtlasState { monochrome, polychrome, .. } = &mut *state;
        for list in [monochrome, polychrome] {
            for texture in list.iter_mut().flatten() {
                unsafe { texture.flush(gl) };
            }
        }
    }

    pub(crate) fn texture_info(&self, id: AtlasTextureId) -> Option<(glow::Texture, Size<DevicePixels>)> {
        let state = self.0.lock();
        let list = match id.kind {
            AtlasTextureKind::Monochrome => &state.monochrome,
            AtlasTextureKind::Polychrome | AtlasTextureKind::Subpixel => &state.polychrome,
        };
        let texture = list.get(id.index as usize)?.as_ref()?;
        Some((texture.gl_texture?, texture.size))
    }

    /// Drop every texture (e.g. when the GL context is going away). Tiles are forgotten too.
    pub(crate) unsafe fn destroy(&self, gl: &glow::Context) {
        let mut guard = self.0.lock();
        let state = &mut *guard;
        let mut all: Vec<glow::Texture> = state.garbage.drain(..).collect();
        for list in [&mut state.monochrome, &mut state.polychrome] {
            for texture in list.drain(..).flatten() {
                if let Some(t) = texture.gl_texture {
                    all.push(t);
                }
            }
        }
        state.tiles_by_key.clear();
        for t in all {
            unsafe { gl.delete_texture(t) };
        }
    }
}

impl GlAtlasState {
    fn list(&mut self, kind: AtlasTextureKind) -> &mut Vec<Option<GlAtlasTexture>> {
        match kind {
            AtlasTextureKind::Monochrome => &mut self.monochrome,
            AtlasTextureKind::Polychrome | AtlasTextureKind::Subpixel => &mut self.polychrome,
        }
    }

    fn allocate(&mut self, size: Size<DevicePixels>, kind: AtlasTextureKind) -> Option<AtlasTile> {
        if let Some(tile) = self
            .list(kind)
            .iter_mut()
            .rev()
            .flatten()
            .find_map(|texture| texture.allocate(size))
        {
            return Some(tile);
        }
        let list = self.list(kind);
        let slot = list.iter().position(|t| t.is_none());
        let index = slot.unwrap_or(list.len());
        let side_w = size.width.0.max(DEFAULT_ATLAS_SIZE).min(MAX_ATLAS_SIZE);
        let side_h = size.height.0.max(DEFAULT_ATLAS_SIZE).min(MAX_ATLAS_SIZE);
        self.textures_created += 1;
        log::info!(target: "panel_gpui_gl", "atlas alloc {:?}#{index} {side_w}x{side_h} (created={})", kind, self.textures_created);
        let list = self.list(kind);
        let texture = GlAtlasTexture {
            id: AtlasTextureId { index: index as u32, kind },
            allocator: BucketedAtlasAllocator::new(etagere::size2(side_w, side_h)),
            size: Size { width: DevicePixels(side_w), height: DevicePixels(side_h) },
            gl_texture: None,
            pending: Vec::new(),
            live_keys: 0,
        };
        if let Some(ix) = slot {
            list[ix] = Some(texture);
        } else {
            list.push(Some(texture));
        }
        list[index].as_mut().unwrap().allocate(size)
    }
}

impl GlAtlasTexture {
    fn allocate(&mut self, size: Size<DevicePixels>) -> Option<AtlasTile> {
        let allocation = self
            .allocator
            .allocate(etagere::size2(size.width.0.max(1), size.height.0.max(1)))?;
        self.live_keys += 1;
        Some(AtlasTile {
            texture_id: self.id,
            tile_id: TileId::from(allocation.id),
            padding: 0,
            bounds: Bounds {
                origin: Point {
                    x: DevicePixels(allocation.rectangle.min.x),
                    y: DevicePixels(allocation.rectangle.min.y),
                },
                size,
            },
        })
    }

    fn bytes_per_pixel(&self) -> usize {
        match self.id.kind {
            AtlasTextureKind::Monochrome => 1,
            AtlasTextureKind::Polychrome | AtlasTextureKind::Subpixel => 4,
        }
    }

    unsafe fn flush(&mut self, gl: &glow::Context) {
        unsafe {
            let texture = match self.gl_texture {
                Some(t) => {
                    if self.pending.is_empty() {
                        return;
                    }
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    t
                }
                None => {
                    let t = gl.create_texture().expect("atlas texture");
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
                    let (internal, format) = match self.id.kind {
                        AtlasTextureKind::Monochrome => (glow::R8, glow::RED),
                        AtlasTextureKind::Polychrome | AtlasTextureKind::Subpixel => (glow::RGBA8, glow::BGRA),
                    };
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        internal as i32,
                        self.size.width.0,
                        self.size.height.0,
                        0,
                        format,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(None),
                    );
                    self.gl_texture = Some(t);
                    t
                }
            };
            let _ = texture;
            let format = match self.id.kind {
                AtlasTextureKind::Monochrome => glow::RED,
                AtlasTextureKind::Polychrome | AtlasTextureKind::Subpixel => glow::BGRA,
            };
            let bpp = self.bytes_per_pixel();
            for (bounds, bytes) in self.pending.drain(..) {
                let w = bounds.size.width.0;
                let h = bounds.size.height.0;
                if w <= 0 || h <= 0 || bytes.len() < (w * h) as usize * bpp {
                    continue;
                }
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    bounds.origin.x.0,
                    bounds.origin.y.0,
                    w,
                    h,
                    format,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&bytes)),
                );
            }
        }
    }

    fn bytes_per_pixel_static(&self) -> usize {
        self.bytes_per_pixel()
    }
}

impl PlatformAtlas for GlAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> Result<Option<AtlasTile>> {
        if let AtlasKey::Image(params) = &key
            && let Some((texture, flags)) = crate::host_texture::lookup(params.image_id)
        {
            use crate::host_texture::HOST_TILE_EXTENT as E;
            return Ok(Some(AtlasTile {
                texture_id: AtlasTextureId { index: 0x8000_0000 | texture, kind: AtlasTextureKind::Polychrome },
                tile_id: TileId(flags),
                padding: 0,
                bounds: Bounds { origin: Point::default(), size: Size { width: DevicePixels(E), height: DevicePixels(E) } },
            }));
        }
        let mut lock = self.0.lock();
        if let Some(tile) = lock.tiles_by_key.get(&key) {
            return Ok(Some(tile.clone()));
        }
        let Some((size, bytes)) = build()? else {
            return Ok(None);
        };
        let tile = lock
            .allocate(size, key.texture_kind())
            .context("failed to allocate atlas tile")?;
        let list = lock.list(tile.texture_id.kind);
        let texture = list[tile.texture_id.index as usize].as_mut().unwrap();
        texture.pending.push((tile.bounds, bytes.into_owned()));
        lock.tiles_by_key.insert(key.clone(), tile.clone());
        lock.allocs += 1;
        Ok(Some(tile))
    }

    fn remove(&self, key: &AtlasKey) {
        let mut lock = self.0.lock();
        let Some(tile) = lock.tiles_by_key.remove(key) else {
            return;
        };
        lock.removes += 1;
        let id = tile.texture_id;
        let list = lock.list(id.kind);
        let Some(slot) = list.get_mut(id.index as usize) else {
            return;
        };
        let mut drop_texture = None;
        if let Some(texture) = slot.as_mut() {
            texture.allocator.deallocate(etagere::AllocId::from(tile.tile_id));
            texture.live_keys = texture.live_keys.saturating_sub(1);
            if texture.live_keys == 0 {
                drop_texture = slot.take().and_then(|t| t.gl_texture);
            }
        }
        if let Some(t) = drop_texture {
            lock.textures_dropped += 1;
            log::info!(target: "panel_gpui_gl", "atlas drop {:?}#{} (dropped={})", id.kind, id.index, lock.textures_dropped);
            lock.garbage.push(t);
        }
    }
}
