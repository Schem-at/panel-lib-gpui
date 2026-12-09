//! Example extended host: registers "example.swatches", then binds panel-lib's JNI methods to this library.
use gpui::{
    prelude::FluentBuilder as _, App, AppContext as _, Context, InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement,
    Styled, Window, div, px, rgb,
};
use jni::{JavaVM, sys::jint};
use panel_host::native_view::{Emitter, NativeView, ViewCtx, register_view};
use serde_json::{Value, json};

#[unsafe(no_mangle)]
pub extern "system" fn JNI_OnLoad(vm: JavaVM, _reserved: *mut std::ffi::c_void) -> jint {
    register_view("example.swatches", swatches);
    panel_host::jni_api::on_load(vm)
}

/// A row of colour swatches; a click emits "pick" with the colour. Props: {"colors": ["#rrggbb", ...]}.
struct Swatches {
    colors: Vec<u32>,
    picked: Option<usize>,
    emitter: Emitter,
}

fn parse(props: &Value) -> Vec<u32> {
    let list = props.get("colors").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out: Vec<u32> =
        list.iter().filter_map(|c| c.as_str()).filter_map(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok()).collect();
    if out.is_empty() {
        out = vec![0xe84e24, 0x5b8def, 0x3fb950];
    }
    out
}

fn swatches(ctx: &ViewCtx, props: &Value, _: &mut Window, cx: &mut App) -> NativeView {
    let view = cx.new(|_| Swatches { colors: parse(props), picked: None, emitter: ctx.emitter() });
    let v = view.clone();
    NativeView::new(view).on_props(move |props, _, cx| {
        v.update(cx, |s, cx| {
            s.colors = parse(props);
            cx.notify();
        })
    })
}

impl Render for Swatches {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().gap(px(8.)).p(px(8.)).children(self.colors.iter().enumerate().map(|(i, c)| {
            let c = *c;
            div()
                .id(i)
                .size(px(40.))
                .rounded(px(4.))
                .bg(rgb(c))
                .when(self.picked == Some(i), |d| d.border_2().border_color(rgb(0xffffff)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.picked = Some(i);
                    s.emitter.emit("pick", json!(format!("#{c:06x}")));
                    cx.notify();
                }))
        }))
    }
}
