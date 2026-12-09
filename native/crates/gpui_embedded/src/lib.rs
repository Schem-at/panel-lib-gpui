//! Embedded platform: run gpui inside a host application's frame loop (e.g. a game) and draw into the host's
//! OpenGL context. There are no OS windows and no run loop: the host pumps tasks, forwards input and asks for
//! frames. A separate crate since gpui-pre made the platform traits public.

mod dispatcher;
mod gl_atlas;
mod gl_renderer;
mod host_texture;
mod platform;
mod window;

pub use gl_atlas::AtlasStats;
pub use gl_renderer::RenderTimings;
pub use host_texture::host_texture_image;
pub use platform::{EmbeddedApp, EmbeddedHost, TextTimings};
