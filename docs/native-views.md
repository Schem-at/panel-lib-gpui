# Native views

A panel's content can be a gpui view of your own: a code editor, a node graph, anything written against the same
gpui (gpui-pre =0.3.14) and gpui-component (=0.11.0) that panel-lib uses. panel-lib keeps docking, floating, tabs,
close, theme and scale; the view is only what is inside the panel.

## In Kotlin

```kotlin
mod.panel("editor", "Script") {
    nativeView("code", "flow.code", props = mapOf("source" to source)) { name, data ->
        if (name == "change") source = data as String
    }
}
```

- `kind` names a view the loaded host registered; `api.nativeViewKinds()` lists them, so a mod can fall back to
  ordinary widgets when its host is not there. An unknown kind renders a one-line notice, nothing worse.
- `props` reach the view whenever they change; the view keeps its own state between frames (one view per node id).
- `onEvent` gets `(name, data)` from the view; data is maps, lists, Double, Boolean, String or null.
- `height = null` (default) fills the rest of the panel, like a scroll without a height.
- `PanelHandle.focusInput(id)` focuses the view.
- Keys: while the view has focus it sees every key first. panel-lib's Escape (close the panel, leave the overlay) and
  the mods' overlay keys only get keys the view did not handle (`cx.stop_propagation()`), so Escape closes the
  view's popup before the panel. Typed characters reach it when it has a text input focused, as for text fields.
  Library modals (`api.confirm`) always win over a focused view: opening a modal moves focus to the modal and closing
  it restores focus to the view.

## In Rust: registering a view

```rust
use panel_host::native_view::{NativeView, ViewCtx, register_view};

fn code(ctx: &ViewCtx, props: &serde_json::Value, window: &mut Window, cx: &mut App) -> NativeView {
    let emitter = ctx.emitter();              // emitter.emit("change", json!(text)) -> Kotlin onEvent
    let view = cx.new(|cx| CodeView::new(props, emitter, window, cx));
    let v = view.clone();
    NativeView::new(view)
        .focus(view.read(cx).focus_handle(cx))          // what focusInput focuses
        .on_props(move |props, window, cx| v.update(cx, |e, cx| e.set_props(props, window, cx)))
}
```

The view takes its size from the panel, must not open windows or replace `Root`, and should read colours from
`cx.theme()`: panel-lib sets the mod's theme (OpenSchematic Dark/Light...) around the panel, so gpui-component
widgets inside the view follow it.

## Images from Minecraft

Mods can upload small game-rendered pictures (e.g. 32x32 block/item icons or graph node thumbnails) into a keyed
registry that native views paint without per-frame copies:

```kotlin
// Pixels are straight (non-premultiplied) BGRA8, row-major top-down, width * height * 4 bytes.
val buf = ByteBuffer.allocateDirect(32 * 32 * 4)
// ... fill buf with B, G, R, A bytes (e.g. from a Minecraft render target) ...
buf.flip()
api.putNativeImage("block:stone", 32, 32, buf)
// Later, when no longer needed:
api.removeNativeImage("block:stone")
```

- A direct `ByteBuffer` at position 0 crosses JNI with a single pixel copy (no second copy inside the GL sprite atlas);
  heap buffers or non-zero-position slices are copied into a temporary direct buffer first. Dimensions must be in `1..4096`.
- Safe to call during `init` (before the first frame) or during gameplay. Replacing an existing key with the **same
  dimensions** reuses its `RenderImage` (`ImageId`) and updates its existing GPU sprite-atlas tile in place via
  `glTexSubImage2D` (zero atlas churn and no layout/paint rebuild); resizing or removing a key frees its old GPU
  sprite-atlas tile and refreshes the overlay window on Minecraft's render thread.
- In Rust, views look up images with `panel_host::native_view::image("block:stone") -> Option<Arc<RenderImage>>` and
  paint them directly via `gpui::img(arc)` or `window.paint_image(...)`. `native_view::image_generation(key)` (and
  global `images_generation()`) lets views skip work when an image has not changed.

## Shipping it: an extended host

Code cannot be added to a built library, so the view is linked into the same library as panel_host: an *extended
host*. `native/examples/extended_host` is a complete one (it registers `example.swatches`).

1. A cdylib crate that depends on `panel_host` with `default-features = false` (panel_host's own `JNI_OnLoad` is
   then left out) and exports its own:
   ```rust
   #[unsafe(no_mangle)]
   pub extern "system" fn JNI_OnLoad(vm: jni::JavaVM, _: *mut std::ffi::c_void) -> jni::sys::jint {
       panel_host::assets::add_source(flow_editor_ui::icons::StudioAssets); // if your views bring their own SVGs
       register_view("flow.code", code);
       panel_host::jni_api::on_load(vm)
   }
   ```
   `panel_host::assets::add_source` registers any `gpui::AssetSource` so the host queries your custom asset paths
   before falling back to the built-in gpui-component / Lucide icon catalog.
2. The same `[patch.crates-io]` entries as panel-lib's `native/Cargo.toml` (its gpui-component and
   gpui-pre-windows), so the whole library has one gpui-component. `cargo tree -d` must not show two gpui-pre.
3. The mod ships the library as `natives/<os>-<arch>/<lib file>` (`linux-x86_64/libNAME.so`,
   `windows-x86_64/NAME.dll`, `macos-aarch64/libNAME.dylib`) and names it in fabric.mod.json:
   `"custom": { "panel-lib-gpui:native-host": "NAME" }`.

panel-lib loads the native host in this order:
1. `-Dpanellib.gpui.nativeHost=<library file>` (development override, through the same ABI check),
2. a mod's extended host for this platform (`panel-lib-gpui:native-host`),
3. the stock natives mod for this platform (`panellib_gpui_natives_<os>_<arch>`, artifact
   `dev.harrison:panel-lib-gpui-natives-<os>-<arch>`),
4. `-Dpanellib.gpui.devNative=<cargo output>` (panel-lib's own dev runs).

panel-lib checks `Native.HOST_ABI` on the loaded host. If an extended host is missing for the current platform, fails
to load, or was built against another `panel_host`, the log says so and panel-lib falls back to the stock natives mod,
so the mod's ordinary panels still work. Only one mod per game can ship an extended host; with two, neither loads.

### Gradle dependencies (avoiding duplicate natives)

Because `panel-lib-gpui-mc<mc>` carries no native libraries, a mod with its own extended host pays only for its host
and includes stock natives only for the platforms it does not build itself:

```kotlin
val modImpl = if (is26x) "implementation" else "modImplementation"
val modRun = if (is26x) "runtimeOnly" else "modRuntimeOnly"
add(modImpl, "dev.harrison:panel-lib-gpui-mc$mcVersion:$panelLibVersion")
include("dev.harrison:panel-lib-gpui-mc$mcVersion:$panelLibVersion")

// Example: extended host covers linux-x86_64 and windows-x86_64; pull stock natives for macOS only.
for (p in listOf("macos-aarch64", "macos-x86_64")) {
    val dep = "dev.harrison:panel-lib-gpui-natives-$p:$panelLibVersion"
    add(modRun, dep)
    include(dep)
}
```

A mod without its own host includes all four platforms (`linux-x86_64`, `macos-aarch64`, `macos-x86_64`,
`windows-x86_64`). Each natives artifact is a tiny Minecraft-independent Fabric mod (`fabric.mod.json` + one shared
library), so Fabric never deduplicates away another mod's natives.

### Several mods, several versions

When two mods in the same pack bundle different versions of `panel-lib-gpui`, Fabric keeps the highest version of the
core mod (`panellib_gpui`) and independently keeps the highest version of each platform's natives mod
(`panellib_gpui_natives_<platform>`). Those winning copies may come from different mods.

- Every candidate native library — extended hosts, stock natives mods, and dev builds alike — goes through the same
  `HOST_ABI` handshake (`Native.HOST_ABI` in Java must equal `native_view::HOST_ABI` in Rust). `HOST_ABI` is bumped
  whenever JNI functions, the tree/command/event JSON protocol, or native-view semantics change incompatibly.
- If a mod's extended host was built against another `HOST_ABI`, panel-lib refuses it, logs once which mod needs an
  update, and falls back to the stock natives mod. Other mods' panels keep working, and the refused host's custom
  views show the ordinary "No native view …" placeholder.
- If a stock natives mod itself was built against another `HOST_ABI`, it is refused the same way rather than crashing
  over a broken JNI/protocol contract.
- If no usable native library is available at all (missing for the player's OS/architecture, or refused with no
  fallback), the game keeps running normally and shows a single plain-language message in chat naming the platform and
  the mod(s) that bundle panel-lib when the player first tries to open the overlay.
