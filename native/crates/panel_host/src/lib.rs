//! panel-lib-gpui native host: a gpui overlay embedded in Minecraft's GL context, driven over JNI.
pub mod alloc_stats;
pub mod assets;
pub mod charts;
pub mod demo;
pub mod dock;
pub mod gl_loader;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod headless;
pub mod host;
pub mod jni_api;
pub mod logger;
pub mod model;
pub mod native_view;
pub mod offscreen;
pub mod overlay;
pub mod protocol;
pub mod style;
pub mod theme_scope;
pub mod widgets;
