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

## Shipping it: an extended host

Code cannot be added to a built library, so the view is linked into the same library as panel_host: an *extended
host*. `native/examples/extended_host` is a complete one (it registers `example.swatches`).

1. A cdylib crate that depends on `panel_host` with `default-features = false` (panel_host's own `JNI_OnLoad` is
   then left out) and exports its own:
   ```rust
   #[unsafe(no_mangle)]
   pub extern "system" fn JNI_OnLoad(vm: jni::JavaVM, _: *mut std::ffi::c_void) -> jni::sys::jint {
       register_view("flow.code", code);
       panel_host::jni_api::on_load(vm)
   }
   ```
2. The same `[patch.crates-io]` entries as panel-lib's `native/Cargo.toml` (its gpui-component and
   gpui-pre-windows), so the whole library has one gpui-component. `cargo tree -d` must not show two gpui-pre.
3. The mod ships the library as `natives/<os>-<arch>/<lib file>` (`linux-x86_64/libNAME.so`,
   `windows-x86_64/NAME.dll`, `macos-aarch64/libNAME.dylib`) and names it in fabric.mod.json:
   `"custom": { "panel-lib-gpui:native-host": "NAME" }`.

panel-lib loads that library in place of its own and checks `Native.HOST_ABI`. If the library is missing, fails
to load, or was built against another panel_host, the log says so and panel-lib's own host loads instead, so the
mod's ordinary panels still work. Only one mod per game can ship a host; with two, neither loads.

For development, `-Dpanellib.gpui.nativeHost=<library file>` loads a host directly, through the same check.
