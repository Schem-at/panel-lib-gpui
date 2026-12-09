//! A static demo view exercising every primitive the renderer supports.
use gpui::{
    Context, IntoElement, ParentElement, Render, Styled, Window, div, linear_color_stop, linear_gradient, px,
    rgb, rgba, BoxShadow, point, hsla,
};

pub struct DemoView;

impl Render for DemoView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_row()
            .child(div().flex_1()) // game area stays transparent
            .child(
                div()
                    .w(px(320.))
                    .h_full()
                    .bg(rgb(0x17181c))
                    .border_l_1()
                    .border_color(rgb(0x2a2c33))
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .text_color(rgb(0xe6e7ea))
                    .text_size(px(14.))
                    .child(div().text_size(px(20.)).child("panel-lib · GPUI"))
                    .child(div().text_color(rgb(0x8b8f98)).child("Embedded gpui overlay, OpenGL renderer"))
                    .child(
                        div()
                            .h(px(36.))
                            .rounded(px(6.))
                            .bg(linear_gradient(90., linear_color_stop(rgb(0x5b8def), 0.), linear_color_stop(rgb(0xff5da2), 1.)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("Gradient button"),
                    )
                    .child(
                        div()
                            .h(px(64.))
                            .rounded(px(8.))
                            .border_2()
                            .border_dashed()
                            .border_color(rgb(0x5b8def))
                            .bg(rgba(0x5b8def22))
                            .p(px(8.))
                            .child("Dashed border card"),
                    )
                    .child(
                        div()
                            .h(px(48.))
                            .rounded(px(10.))
                            .bg(rgb(0x23252b))
                            .shadow(vec![BoxShadow {
                                color: hsla(0., 0., 0., 0.6),
                                offset: point(px(0.), px(6.)),
                                inset: false,
                                blur_radius: px(14.),
                                spread_radius: px(0.),
                            }])
                            .p(px(10.))
                            .child("Shadowed surface"),
                    )
                    .child(div().underline().child("Underlined text")),
            )
    }
}
