//! Host-owned OpenGL textures drawn by gpui's own image path.
//!
//! [host_texture_image] returns a [RenderImage] that stands for a texture of the host's GL context. Paint it with
//! `Window::paint_image` (or an `img`); when gpui asks the atlas for that image, the embedded atlas answers with a
//! tile that points at the host texture instead of uploading pixels, and the GL renderer samples it in place.
//! Rounded corners, opacity, grayscale and content masks all work as for any image.

use gpui::{ImageId, RenderImage};
use parking_lot::Mutex;
use std::{collections::HashMap, sync::{Arc, LazyLock}};

/// Flags carried in the atlas tile id of a host texture tile.
pub(crate) const FLAG_FLIP_Y: u32 = 1;
pub(crate) const FLAG_OPAQUE: u32 = 2;
pub(crate) const FLAG_COVER: u32 = 4;
/// Host texture tiles span this many atlas "pixels" per side, so gpui's integer sub-tile maths stays exact enough.
pub(crate) const HOST_TILE_EXTENT: i32 = 1 << 16;

#[derive(Default)]
struct Registry {
    by_texture: HashMap<(u32, u32), Arc<RenderImage>>,
    by_image: HashMap<ImageId, (u32, u32)>,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);

/// An image that draws host GL texture `gl_texture` (same GL context as the embedded renderer).
/// `flip_y` is for bottom-up images such as framebuffer colour attachments; `opaque` ignores the texture's alpha;
/// `cover` fills the painted bounds keeping the texture's aspect ratio, cropping the overflow evenly.
/// The same arguments return the same image, so calling this every frame is cheap.
pub fn host_texture_image(gl_texture: u32, flip_y: bool, opaque: bool, cover: bool) -> Arc<RenderImage> {
    let flags = (flip_y as u32 * FLAG_FLIP_Y) | (opaque as u32 * FLAG_OPAQUE) | (cover as u32 * FLAG_COVER);
    let mut reg = REGISTRY.lock();
    if let Some(image) = reg.by_texture.get(&(gl_texture, flags)) {
        return image.clone();
    }
    let pixel = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0]));
    let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(pixel)]));
    reg.by_texture.insert((gl_texture, flags), image.clone());
    reg.by_image.insert(image.id, (gl_texture, flags));
    image
}

/// The host texture and flags an image stands for, if it is one of ours.
pub(crate) fn lookup(id: ImageId) -> Option<(u32, u32)> {
    REGISTRY.lock().by_image.get(&id).copied()
}
