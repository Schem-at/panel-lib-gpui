//! Renders protocol nodes into gpui elements. Shared by floating panels and docked panels; per-widget
//! state lives in [UiModel], events go to its queue as "panelId/widgetId".
use crate::{
    charts,
    model::{Events, UiModel},
    protocol::{ColumnSpec, Node, TreeNode},
    style::*,
};
use gpui::{
    AnyElement, App, ElementId, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, prelude::FluentBuilder as _, px, relative,
    Corners, MouseDownEvent, MouseMoveEvent, ScrollDelta, ScrollWheelEvent, canvas, rems,
};
use gpui_component::{Disableable as _, Selectable as _, tooltip::Tooltip};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::Input,
    radio::{Radio, RadioGroup},
    slider::Slider,
    switch::Switch,
    tab::{Tab, TabBar},
};
use std::time::{Duration, Instant};

pub struct Ctx {
    pub model: Entity<UiModel>,
    pub events: Events,
    pub panel: String,
    pub accent: Hsla,
}

impl Ctx {
    fn full(&self, id: &str) -> String {
        format!("{}/{}", self.panel, id)
    }
}

/// A section label: small capitals; in themes with caps labels, tracked and led by an accent dot.
pub fn section_label(s: &str, accent: Hsla) -> AnyElement {
    if !current().caps_labels {
        return div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(text_dim()).child(rich(&s.to_uppercase())).into_any_element();
    }
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.))
        .child(div().size(px(5.)).flex_none().rounded_full().bg(accent))
        .child(tracked(&s.to_uppercase(), 1.4).text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(text_dim()))
        .into_any_element()
}

/// Text with extra letter spacing (gpui has none): one box per character, [t] px apart.
pub fn tracked(s: &str, t: f32) -> gpui::Div {
    const ASCII: &str = "!\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";
    div().flex().flex_row().children(s.chars().map(|c| {
        let ch: SharedString = if c == ' ' {
            SharedString::new_static("\u{a0}")
        } else if (0x21..=0x7e).contains(&(c as u32)) {
            let i = (c as usize) - 0x21;
            SharedString::new_static(&ASCII[i..i + 1])
        } else {
            SharedString::from(c.to_string())
        };
        div().mr(px(t)).child(ch)
    }))
}

/// Small capitals for column headers and stat labels (tracked in caps-label themes).
fn small_caps(s: &str, size: f32) -> AnyElement {
    if current().caps_labels {
        tracked(&s.to_uppercase(), 1.1).text_size(px(size)).into_any_element()
    } else {
        div().text_size(px(size)).child(s.to_uppercase()).into_any_element()
    }
}
/// Font Awesome 6 Free Solid, loaded by the host; icon glyphs live in the private-use area.
/// DirectWrite groups fonts by their weight/width/slope family, which for this font ("Solid" is no weight name) is its
/// full family name.
#[cfg(not(target_os = "windows"))]
pub const ICON_FONT: &str = "Font Awesome 6 Free";
#[cfg(target_os = "windows")]
pub const ICON_FONT: &str = "Font Awesome 6 Free Solid";

fn is_icon(c: char) -> bool {
    ('\u{e000}'..='\u{f8ff}').contains(&c)
}

pub fn has_icon(s: &str) -> bool {
    s.chars().any(is_icon)
}

/// Text with inline Font Awesome glyphs: plain text stays one wrapping run; text with icons is split into
/// runs so the icons use the icon font.
pub fn rich(s: &str) -> AnyElement {
    if !has_icon(s) {
        return SharedString::from(std::sync::Arc::<str>::from(s)).into_any_element();
    }
    let mut parts: Vec<(bool, String)> = Vec::new();
    for c in s.chars() {
        let icon = is_icon(c);
        match parts.last_mut() {
            Some((i, buf)) if *i == icon => buf.push(c),
            _ => parts.push((icon, c.to_string())),
        }
    }
    // Icons keep their size; text runs shrink (and wrap) when the row is constrained. Leading/trailing spaces of a
    // run become no-break spaces so the gap between an icon and its label survives layout.
    // Same font size (so the same line height) for icons and text, top-aligned: the icon sits on the first line
    // when the label wraps. Spaces around a text run become padding so wrapped lines stay aligned.
    div()
        .flex()
        .flex_row()
        .items_start()
        .children(parts.into_iter().map(|(icon, text)| {
            if icon {
                div().flex_none().font_family(ICON_FONT).font_weight(FontWeight::BLACK).child(text).into_any_element()
            } else {
                let lead = text.chars().take_while(|c| c.is_whitespace()).count() as f32;
                let trail = text.chars().rev().take_while(|c| c.is_whitespace()).count() as f32;
                let body = text.trim().to_string();
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .when(lead > 0., |d| d.pl(rems(0.25 * lead)))
                    .when(trail > 0. && !body.is_empty(), |d| d.pr(rems(0.25 * trail)))
                    .child(body)
                    .into_any_element()
            }
        }))
        .into_any_element()
}

pub fn render_nodes(nodes: &[Node], ctx: &Ctx, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    nodes.iter().enumerate().map(|(i, n)| render_node(n, i, ctx, window, cx)).collect()
}

/// True when [nodes] hold a scroll without a height (directly or through columns, boxes and tabs): their container
/// then takes the remaining height instead of its content's.
pub fn fills(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Scroll { h: None, .. } | Node::Native { h: None, .. } => true,
        Node::Column { children, .. } => fills(children),
        Node::Boxed { children, row: false, h: None, .. } => fills(children),
        Node::Tabs { tabs, active, .. } => tabs.get(active.unwrap_or(0)).is_some_and(|t| fills(&t.children)),
        _ => false,
    })
}

fn stack(gap: Option<f32>) -> gpui::Div {
    div().flex().flex_col().gap(px(gap.unwrap_or(8.)))
}

pub fn render_node(node: &Node, ix: usize, ctx: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
    let accent = ctx.accent;
    match node {
        Node::Text { s, dim, bold, center, truncate, mono, size, color } => div()
            .when(*dim, |d| d.text_color(text_dim()))
            .when(*bold, |d| d.font_weight(strong()))
            .when(*center, |d| d.w_full().text_center().when(has_icon(s), |d| d.flex().justify_center()))
            .when(*truncate, |d| d.w_full().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis())
            .when_some(color.as_deref().and_then(parse_hex), |d, c| d.text_color(c))
            .when(*mono, |d| d.font_family(mono_font()).text_size(px(12.)))
            .when_some(*size, |d, s| d.text_size(px(s)))
            .child(rich(s))
            .into_any_element(),
        Node::Heading { s, level } => match level.unwrap_or(2) {
            1 => div().text_size(px(20.)).font_weight(strong()).child(rich(s)).into_any_element(),
            3 => section_label(s, accent),
            _ => div().text_size(px(15.)).font_weight(strong()).child(rich(s)).into_any_element(),
        },
        Node::Tag { s, kind } => {
            let col = match kind.as_deref() {
                Some("success") => green(),
                Some("danger") => red(),
                Some("warning") => amber(),
                // Flat themes keep the accent for emphasis: plain tags and badges are neutral.
                _ if current().flat => text_dim(),
                _ => accent,
            };
            pill(s, col)
        }
        Node::Badge { s, color } => pill(s, color_or(color, if current().flat { text_dim() } else { accent })),
        Node::KeyValue { k, v, color } => div()
            .flex()
            .flex_row()
            .gap(px(8.))
            .child(div().flex_1().text_color(text_dim()).child(k.clone()))
            .child(div().when_some(color.as_deref().and_then(parse_hex), |d, c| d.text_color(c)).child(v.clone()))
            .into_any_element(),
        Node::Progress { value, color, label } => {
            let col = color_or(color, accent);
            stack(Some(3.))
                .when_some(label.clone(), |d, l| {
                    d.child(
                        div()
                            .flex()
                            .flex_row()
                            .text_size(px(11.))
                            .child(div().flex_1().text_color(text_dim()).child(l))
                            .child(format!("{:.0}%", value.clamp(0., 1.) * 100.)),
                    )
                })
                .child(
                    div()
                        .h(px(6.))
                        .w_full()
                        .map(|d| if current().flat { d.rounded(px(2.)).bg(surface3()) } else { d.rounded_full().bg(surface2()) })
                        .child(div().h_full().w(relative(value.clamp(0., 1.))).map(|d| if current().flat { d.rounded(px(2.)) } else { d.rounded_full() }).bg(col)),
                )
                .into_any_element()
        }
        Node::Stat { label, value, delta, good, trend, color, compact } => {
            let col = color_or(color, accent);
            // Flat themes keep values in ink; the accent stays for explicit colours and sparklines.
            let value_col = match color {
                Some(_) => col,
                None if current().flat => text(),
                None if current().accent == accent => current().accent_text,
                None => col,
            };
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .p(px(if *compact { 6. } else { 8. }))
                .rounded(px(6.))
                .bg(surface2())
                .border_1()
                .border_color(border())
                .min_w_0()
                .child(div().text_color(text_dim()).child(small_caps(label, 10.)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_end()
                        .gap(px(6.))
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(if *compact { 14. } else { 19. }))
                                .font_weight(strong())
                                .text_color(value_col)
                                .child(value.clone()),
                        )
                        .when_some(delta.clone(), |d, dl| {
                            let dc = match good {
                                Some(true) => green(),
                                Some(false) => red(),
                                None => text_dim(),
                            };
                            d.child(div().text_size(px(11.)).pb(px(3.)).text_color(dc).child(dl))
                        }),
                )
                .when(trend.len() > 1, |d| d.child(charts::sparkline(trend, col, 24., true)))
                .into_any_element()
        }
        Node::Separator => {
            if current().flat {
                div().h(px(1.)).w_full().border_t_1().border_dashed().border_color(border()).into_any_element()
            } else {
                div().h(px(1.)).w_full().bg(border()).into_any_element()
            }
        }
        Node::Space { h } => div().h(px(*h)).into_any_element(),
        Node::Spacer => div().flex_1().into_any_element(),
        Node::Row { children, gap, justify } => {
            let kids = render_nodes(children, ctx, window, cx);
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(gap.unwrap_or(8.)))
                .map(|d| match justify.as_deref() {
                    Some("between") => d.justify_between(),
                    Some("end") => d.justify_end(),
                    Some("center") => d.justify_center(),
                    _ => d,
                })
                .children(kids)
                .into_any_element()
        }
        Node::Column { children, gap } => stack(*gap)
            .when(fills(children), |d| d.flex_1().min_h_0())
            .children(render_nodes(children, ctx, window, cx))
            .into_any_element(),
        Node::Columns { children, gap } => {
            let kids = render_nodes(children, ctx, window, cx);
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(gap.unwrap_or(8.)))
                .children(kids.into_iter().map(|k| div().flex_1().min_w_0().child(k)))
                .into_any_element()
        }
        Node::Grid { cols, children, gap } => {
            let cols = (*cols).max(1);
            let g = gap.unwrap_or(8.);
            let mut kids = render_nodes(children, ctx, window, cx).into_iter();
            let mut rows = Vec::new();
            loop {
                let row: Vec<AnyElement> = kids.by_ref().take(cols).collect();
                if row.is_empty() {
                    break;
                }
                let pad = cols - row.len();
                rows.push(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(g))
                        .children(row.into_iter().map(|k| div().flex_1().min_w_0().child(k)))
                        .children((0..pad).map(|_| div().flex_1())),
                );
            }
            stack(Some(g)).children(rows).into_any_element()
        }
        Node::Card { title, children } => div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(8.))
            .bg(if current().flat { surface2() } else { surface2().opacity(0.6) })
            .border_1()
            .border_color(border())
            .when_some(title.clone(), |d, t| d.child(section_label(&t, accent)))
            .children(render_nodes(children, ctx, window, cx))
            .into_any_element(),
        Node::Collapsible { id, title, open, children } => {
            let key = ctx.full(id);
            let is_open = ctx.model.read(cx).open.get(&key).copied().unwrap_or(*open);
            let model = ctx.model.clone();
            let k2 = key.clone();
            stack(Some(6.))
                .child(
                    div()
                        .id(ElementId::Name(format!("{key}#hdr").into()))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .py(px(2.))
                        .cursor_pointer()
                        .font_weight(FontWeight::MEDIUM)
                        .hover(|s| s.text_color(accent))
                        .on_click(move |_, _, cx| {
                            model.update(cx, |m, cx| {
                                m.open.insert(k2.clone(), !is_open);
                                cx.notify();
                            })
                        })
                        .child(div().w(px(10.)).text_color(text_dim()).child(if is_open { "▾" } else { "▸" }))
                        .child(title.clone()),
                )
                .when(is_open, |d| d.child(stack(None).pl(px(16.)).children(render_nodes(children, ctx, window, cx))))
                .into_any_element()
        }
        Node::Tabs { id, tabs, active } => {
            let key = ctx.full(id);
            let local = ctx.model.read(cx).tabs.get(&key).copied();
            let sel = active.or(local).unwrap_or(0).min(tabs.len().saturating_sub(1));
            let model = ctx.model.clone();
            let (k2, ev_id, events) = (key.clone(), key.clone(), ctx.events.clone());
            let bar = TabBar::new(SharedString::from(format!("{key}#bar")))
                .underline()
                .small()
                .selected_index(sel)
                .children(tabs.iter().map(|t| Tab::new().label(t.label.clone())))
                .on_click(move |ix: &usize, _, cx| {
                    events.borrow_mut().push(crate::protocol::UiEvent::new("select", ev_id.clone()).with(*ix));
                    model.update(cx, |m, cx| {
                        m.tabs.insert(k2.clone(), *ix);
                        cx.notify();
                    })
                });
            let body = tabs.get(sel).map(|t| render_nodes(&t.children, ctx, window, cx)).unwrap_or_default();
            let fill = tabs.get(sel).is_some_and(|t| fills(&t.children));
            stack(Some(8.)).when(fill, |d| d.flex_1().min_h_0()).child(bar).children(body).into_any_element()
        }
        Node::Scroll { id, h, bottom, children } => {
            let sid = if id.is_empty() { format!("scroll{ix}") } else { id.clone() };
            let full = ctx.full(&sid);
            let handle = ctx.model.update(cx, |m, _| m.scroll_handle(&full, *bottom));
            div()
                .id(ElementId::Name(full.into()))
                .track_scroll(&handle)
                .map(|d| match h {
                    Some(h) => d.max_h(px(*h)),
                    None => d.flex_1().min_h_0(),
                })
                .overflow_y_scroll()
                .child(stack(None).pr(px(6.)).children(render_nodes(children, ctx, window, cx)))
                .into_any_element()
        }
        Node::Native { id, kind, props, h } => {
            let full = ctx.full(id);
            let slot = ctx.model.update(cx, |m, cx| m.native(&full, kind, props, window, cx));
            let base = div().flex().flex_col().min_h_0().occlude().map(|d| match h {
                Some(h) => d.h(px(*h)),
                None => d.flex_1(),
            });
            match slot {
                Some((view, focus)) => base.track_focus(&focus).child(view).into_any_element(),
                None => base
                    .child(div().text_color(gpui_component::ActiveTheme::theme(cx).muted_foreground).child(format!("No native view \"{kind}\" in this panel-lib host")))
                    .into_any_element(),
            }
        }
        Node::Button { id, label, variant, disabled, selected, tooltip, w } => {
            let full = ctx.full(id);
            let events = ctx.events.clone();
            let b = Button::new(SharedString::from(full.clone())).small().disabled(*disabled).selected(*selected);
            let b = if has_icon(label) { b.child(rich(label)) } else { b.label(label.clone()) };
            let b = match tooltip { Some(t) => b.tooltip(t.clone()), None => b };
            let b = match w { Some(w) => b.w(px(*w)), None => b };
            let b = match variant.as_deref() {
                Some("primary") => b.primary(),
                // Flat themes: destructive buttons are outlined, so the filled accent stays the one strong mark.
                Some("danger") if current().flat => b.danger().outline(),
                Some("danger") => b.danger(),
                Some("success") => b.success(),
                Some("warning") => b.warning(),
                Some("ghost") => b.ghost(),
                Some("outline") => b.outline(),
                _ => b,
            };
            b.on_click(move |_, _, _| events.borrow_mut().push(crate::protocol::UiEvent::new("click", full.clone())))
                .into_any_element()
        }
        Node::Checkbox { id, label, checked, disabled } => {
            let full = ctx.full(id);
            let events = ctx.events.clone();
            Checkbox::new(SharedString::from(full.clone()))
                .label(label.clone())
                .checked(*checked)
                .disabled(*disabled)
                .text_size(px(13.))
                .on_click(move |v: &bool, _, _| events.borrow_mut().push(crate::protocol::UiEvent::new("toggle", full.clone()).with(*v)))
                .into_any_element()
        }
        Node::Switch { id, label, on, disabled } => {
            let full = ctx.full(id);
            let events = ctx.events.clone();
            Switch::new(SharedString::from(full.clone()))
                .checked(*on)
                .disabled(*disabled)
                .label(label.clone())
                .small()
                .text_size(px(13.))
                .on_click(move |v: &bool, _, _| events.borrow_mut().push(crate::protocol::UiEvent::new("toggle", full.clone()).with(*v)))
                .into_any_element()
        }
        Node::Input { id, value, placeholder, multiline, rows, masked, disabled, w, grow } => {
            let full = ctx.full(id);
            let opts = crate::model::InputOpts { multiline: *multiline, rows: rows.unwrap_or(4), masked: *masked };
            let state = ctx.model.update(cx, |m, cx| m.input(&full, value, placeholder, opts, window, cx));
            let i = match &state {
                crate::model::TextEntity::Line(s) => Input::new(s).small().disabled(*disabled).into_any_element(),
                crate::model::TextEntity::Area(s) => gpui_component::input::Textarea::new(s)
                    .small()
                    .disabled(*disabled)
                    .h(px(rows.unwrap_or(4) as f32 * 18. + 12.))
                    .into_any_element(),
            };
            let _ = multiline;
            match (w, grow) {
                (Some(w), _) => div().w(px(*w)).child(i).into_any_element(),
                (None, true) => div().flex_1().min_w_0().child(i).into_any_element(),
                (None, false) => i.into_any_element(),
            }
        }
        Node::Image { id, tex, w, h, aspect, flip, radius, interactive, opaque, placeholder, fit } => {
            let (tex, flip, r, opaque) = (*tex, *flip, *radius, *opaque);
            let cover = fit.as_deref() == Some("cover");
            let aspect = aspect.unwrap_or(16. / 9.).max(0.01);
            let d = div().relative().flex_none().overflow_hidden().rounded(px(r)).bg(surface2());
            let mut d = match (*w, *h) {
                (Some(w), Some(h)) => d.w(px(w)).h(px(h)),
                (Some(w), None) => d.w(px(w)).h(px(w / aspect)),
                (None, Some(h)) => d.w(px(h * aspect)).h(px(h)),
                (None, None) => d.w_full(),
            };
            if w.is_none() && h.is_none() {
                d.style().aspect_ratio = Some(aspect);
            }
            let d = d
                .child(
                    canvas(|_, _, _| (), move |bounds, _, window, _| {
                        let image = gpui_embedded::host_texture_image(tex, flip, opaque, cover);
                        let _ = window.paint_image(bounds, bounds, Corners::all(px(r)), image, 0, false);
                    })
                        .absolute()
                        .size_full(),
                )
                .when(tex == 0, |d| {
                    d.flex().items_center().justify_center().text_color(text_dim()).text_size(px(12.)).child(rich(placeholder.as_deref().unwrap_or("")))
                });
            if !*interactive {
                return d.into_any_element();
            }
            let key = ctx.full(if id.is_empty() { "image" } else { id });
            let events = ctx.events.clone();
            let drag = ctx.model.read(cx).drag.clone();
            let press = |button: MouseButton, key: String, drag: crate::model::DragState| {
                move |e: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                    *drag.borrow_mut() = Some((key.clone(), button, e.position));
                    cx.stop_propagation();
                }
            };
            let (k_move, d_move, ev_move) = (key.clone(), drag.clone(), events.clone());
            let (d_up, d_up2) = (drag.clone(), drag.clone());
            let (k_wheel, ev_wheel) = (key.clone(), events.clone());
            d.id(ElementId::Name(key.clone().into()))
                .cursor_grab()
                .on_mouse_down(MouseButton::Left, press(MouseButton::Left, key.clone(), drag.clone()))
                .on_mouse_down(MouseButton::Right, press(MouseButton::Right, key.clone(), drag.clone()))
                .on_mouse_move(move |e: &MouseMoveEvent, _, _| {
                    let mut st = d_move.borrow_mut();
                    let Some((k, b, last)) = st.as_mut() else { return };
                    if *k != k_move { return }
                    if e.pressed_button != Some(*b) { *st = None; return }
                    let (dx, dy) = (f32::from(e.position.x - last.x), f32::from(e.position.y - last.y));
                    if dx == 0. && dy == 0. { return }
                    let btn = if *b == MouseButton::Right { 1 } else { 0 };
                    *last = e.position;
                    ev_move.borrow_mut().push(crate::protocol::UiEvent::new("drag", k_move.clone()).with(format!("{dx},{dy},{btn}")));
                })
                .on_mouse_up(MouseButton::Left, move |_, _, _| *d_up.borrow_mut() = None)
                .on_mouse_up_out(MouseButton::Left, move |_, _, _| *d_up2.borrow_mut() = None)
                .on_scroll_wheel(move |e: &ScrollWheelEvent, _, cx| {
                    let dy = match e.delta { ScrollDelta::Lines(p) => p.y, ScrollDelta::Pixels(p) => f32::from(p.y) / 20. };
                    if dy != 0. {
                        ev_wheel.borrow_mut().push(crate::protocol::UiEvent::new("wheel", k_wheel.clone()).with(dy as f64));
                    }
                    cx.stop_propagation();
                })
                .into_any_element()
        }
        Node::Clickable { id, children, w, selected, tooltip, pad, row } => {
            let full = ctx.full(id);
            let events = ctx.events.clone();
            let kids = render_nodes(children, ctx, window, cx);
            let flat = current().flat;
            div()
                .id(ElementId::Name(full.clone().into()))
                .relative()
                .flex()
                .map(|d| if *row { d.flex_row().items_center().gap(px(8.)) } else { d.flex_col().gap(px(4.)) })
                .p(px(pad.unwrap_or(6.)))
                .rounded(px(6.))
                .border_1()
                // Flat themes mark the selection quietly: a raised surface, the strong hairline and an accent bar.
                .border_color(match (*selected, flat) {
                    (true, true) => border_strong(),
                    (true, false) => accent,
                    (false, _) => border(),
                })
                .bg(match (*selected, flat) {
                    (true, true) => surface3(),
                    (true, false) => accent.opacity(0.12),
                    (false, true) => surface2(),
                    (false, false) => surface2().opacity(0.6),
                })
                .when(*selected && flat, |d| {
                    d.child(div().absolute().left(px(-1.)).top(px(6.)).bottom(px(6.)).w(px(2.5)).rounded_r(px(2.)).bg(accent))
                })
                .map(|d| if current().flat { let hc = text(); d.hover(move |s| s.border_color(hc)) } else { d.hover(move |s| s.border_color(accent).bg(surface2())) })
                .cursor_pointer()
                .when_some(*w, |d, w| d.w(px(w)).flex_none())
                .when_some(tooltip.clone(), |d, t| d.tooltip(move |window, cx| Tooltip::new(t.clone()).build(window, cx)))
                .on_click(move |_, _, _| events.borrow_mut().push(crate::protocol::UiEvent::new("click", full.clone())))
                .children(kids)
                .into_any_element()
        }
        Node::Boxed { children, w, h, grow, row, gap, pad, center, bg, border: bordered, radius } => {
            let kids = render_nodes(children, ctx, window, cx);
            div()
                .flex()
                .map(|d| if *row { d.flex_row().items_center() } else { d.flex_col() })
                .when(!*row && h.is_none() && fills(children), |d| d.flex_1().min_h_0())
                .gap(px(gap.unwrap_or(6.)))
                .when_some(*pad, |d, p| d.p(px(p)))
                .when_some(*w, |d, w| d.w(px(w)).flex_none())
                .when_some(*h, |d, h| d.h(px(h)))
                .when(*grow, |d| d.flex_1().min_w_0())
                .when(*center, |d| d.items_center().justify_center())
                .when_some(bg.as_deref().and_then(parse_hex), |d, c| d.bg(c))
                .when(*bordered, |d| d.border_1().border_color(border()))
                .when_some(*radius, |d, r| d.rounded(px(r)))
                .children(kids)
                .into_any_element()
        }
        Node::Tooltip { s, children } => {
            let tip = s.clone();
            div()
                .id(ElementId::Name(format!("{}#tip{ix}:{s}", ctx.panel).into()))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .children(render_nodes(children, ctx, window, cx))
                .into_any_element()
        }
        Node::Slider { id, label, value, min, max, step, decimals, suffix, disabled } => {
            let full = ctx.full(id);
            let state = ctx.model.update(cx, |m, cx| m.slider(&full, *value, *min, *max, *step, window, cx));
            let shown = match decimals {
                Some(d) => format!("{:.*}", *d, value),
                None => fmt_num(*value),
            };
            stack(Some(4.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .text_size(px(12.))
                        .child(div().flex_1().text_color(text_dim()).child(label.clone().unwrap_or_default()))
                        .child(format!("{shown}{}", suffix.clone().unwrap_or_default())),
                )
                .child(Slider::new(&state).disabled(*disabled))
                .into_any_element()
        }
        Node::Radio { id, options, selected, horizontal } => {
            let full = ctx.full(id);
            let events = ctx.events.clone();
            let group = if *horizontal { RadioGroup::horizontal(SharedString::from(full.clone())) } else { RadioGroup::vertical(SharedString::from(full.clone())) };
            group
                .children(options.iter().enumerate().map(|(i, o)| Radio::new(SharedString::from(format!("{full}#{i}"))).label(o.clone()).text_size(px(13.))))
                .selected_index(*selected)
                .on_click(move |ix: &usize, _, _| events.borrow_mut().push(crate::protocol::UiEvent::new("select", full.clone()).with(*ix)))
                .into_any_element()
        }
        Node::Select { id, options, selected, placeholder, disabled } => {
            let el = select(ctx, id, options, *selected, placeholder, cx);
            if *disabled {
                // Dimmed, and an occluding layer swallows the clicks.
                div().relative().opacity(0.5).child(el).child(div().absolute().inset_0().occlude()).into_any_element()
            } else {
                el
            }
        }
        Node::Swatches { id, colors, selected } => {
            let full = ctx.full(id);
            let events = ctx.events.clone();
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.))
                .children(colors.iter().enumerate().map(|(i, hex)| {
                    let col = parse_hex(hex).unwrap_or(text_dim());
                    let (ev, f) = (events.clone(), full.clone());
                    div()
                        .id(ElementId::Name(format!("{full}#{i}").into()))
                        .size(px(20.))
                        .rounded(px(5.))
                        .bg(col)
                        .border_2()
                        .border_color(if *selected == Some(i) { text() } else { gpui::transparent_black() })
                        .cursor_pointer()
                        .hover(|s| s.border_color(text_dim()))
                        .on_click(move |_, _, _| ev.borrow_mut().push(crate::protocol::UiEvent::new("select", f.clone()).with(i)))
                }))
                .into_any_element()
        }
        Node::Table { id, columns, rows, selected, h, sortable } => table(ctx, id, columns, rows, *selected, *h, *sortable, cx),
        Node::Tree { id, nodes, selected } => {
            let mut out = Vec::new();
            for n in nodes {
                tree_rows(ctx, id, n, 0, selected.as_deref(), &mut out, cx);
            }
            stack(Some(1.)).children(out).into_any_element()
        }
        Node::Log { id, lines, h } => {
            let lid = if id.is_empty() { format!("log{ix}") } else { id.clone() };
            let full = ctx.full(&lid);
            let handle = ctx.model.update(cx, |m, _| m.log_scroll(&full, lines.len()));
            div()
                .id(ElementId::Name(full.into()))
                .h(px(*h))
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&handle)
                .rounded(px(6.))
                .bg(if current().is_dark() { gpui::black().opacity(0.35) } else { surface2() })
                .border_1()
                .border_color(border())
                .p(px(6.))
                .font_family(mono_font())
                .text_size(px(11.5))
                .children(lines.iter().map(|l| {
                    let col = match l.kind.as_deref() {
                        Some("error") => red(),
                        Some("warn") => amber(),
                        Some("ok") => green(),
                        Some("dim") => text_dim(),
                        Some("accent") => accent,
                        Some(hex) if hex.starts_with('#') => parse_hex(hex).unwrap_or(text()),
                        _ => text(),
                    };
                    div().text_color(col).child(l.s.clone())
                }))
                .into_any_element()
        }
        Node::LineChart { series, h, min, max, unit, legend } => charts::line_chart(series, *h, *min, *max, unit, *legend, accent),
        Node::BarChart { bars, h, unit, horizontal } => charts::bar_chart(bars, *h, unit, *horizontal, accent),
        Node::Sparkline { values, color, h, fill } => charts::sparkline(values, color_or(color, accent), *h, *fill),
        Node::Gauge { value, min, max, label, text, color, size } => charts::gauge(*value, *min, *max, label, text, color_or(color, accent), *size),
        Node::Donut { slices, size, center, legend } => charts::donut(slices, *size, center, *legend, accent),
        Node::Heatmap { cols, rows, cells, cell, markers } => charts::heatmap(*cols, *rows, cells, *cell, markers, accent),
    }
}

fn pill(s: &str, col: Hsla) -> AnyElement {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .text_size(px(11.))
        .map(|d| if current().flat { d.border_1().border_color(col.opacity(0.4)).bg(col.opacity(0.06)) } else { d.bg(col.opacity(0.18)) })
        .text_color(col)
        .child(s.to_string())
        .into_any_element()
}

fn select(ctx: &Ctx, id: &str, options: &[String], selected: Option<usize>, placeholder: &str, cx: &mut App) -> AnyElement {
    let full = ctx.full(id);
    let open = ctx.model.read(cx).open_select.as_deref() == Some(full.as_str());
    let current = selected.and_then(|i| options.get(i).cloned()).unwrap_or_else(|| placeholder.to_string());
    let model = ctx.model.clone();
    let f2 = full.clone();
    let trigger = div()
        .id(ElementId::Name(format!("{full}#trigger").into()))
        .h(px(26.))
        .px(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .rounded(px(5.))
        .bg(surface2())
        .border_1()
        .border_color(if open { ctx.accent } else { border() })
        .cursor_pointer()
        .hover(|s| s.bg(surface3()))
        .on_click(move |_, _, cx| {
            model.update(cx, |m, cx| {
                // The outside-click handler of the open list fires first; don't reopen what it just closed.
                let just_closed = m.select_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
                if m.open_select.as_deref() == Some(f2.as_str()) {
                    m.open_select = None;
                } else if !just_closed {
                    m.open_select = Some(f2.clone());
                }
                cx.notify();
            })
        })
        .child(div().flex_1().when(selected.is_none(), |d| d.text_color(text_dim())).child(current))
        .child(div().text_color(text_dim()).child("▾"));
    let list = open.then(|| {
        let model = ctx.model.clone();
        let events = ctx.events.clone();
        let accent = ctx.accent;
        let items = options.iter().enumerate().map(|(i, o)| {
            let (model, events, f) = (model.clone(), events.clone(), full.clone());
            div()
                .id(ElementId::Name(format!("{full}#opt{i}").into()))
                .px(px(10.))
                .py(px(4.))
                .flex()
                .flex_row()
                .gap(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(surface3()))
                .child(div().w(px(10.)).text_color(accent).child(if selected == Some(i) { "✓" } else { "" }))
                .child(o.clone())
                .on_click(move |_, _, cx| {
                    events.borrow_mut().push(crate::protocol::UiEvent::new("select", f.clone()).with(i));
                    model.update(cx, |m, cx| {
                        m.open_select = None;
                        cx.notify();
                    })
                })
        });
        let model = ctx.model.clone();
        deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                div()
                    .id(ElementId::Name(format!("{full}#list").into()))
                    .occlude()
                    .mt(px(2.))
                    .min_w(px(180.))
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .py(px(4.))
                    .bg(surface())
                    .border_1()
                    .border_color(border())
                    .rounded(px(6.))
                    .shadow_lg()
                    .on_mouse_down_out(move |_, _, cx| {
                        model.update(cx, |m, cx| {
                            m.open_select = None;
                            m.select_closed_at = Some(Instant::now());
                            cx.notify();
                        })
                    })
                    .children(items),
            ),
        )
        .with_priority(3)
    });
    div().flex().flex_col().w_full().child(trigger).children(list).into_any_element()
}

fn sort_key(s: &str) -> Option<f64> {
    s.trim().trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.').parse::<f64>().ok()
}

#[allow(clippy::too_many_arguments)]
fn table(ctx: &Ctx, id: &str, columns: &[ColumnSpec], rows: &[Vec<String>], selected: Option<usize>, h: Option<f32>, sortable: bool, cx: &mut App) -> AnyElement {
    let full = ctx.full(id);
    let sort = ctx.model.read(cx).sort.get(&full).copied();
    let mut order: Vec<usize> = (0..rows.len()).collect();
    if let Some((col, asc)) = sort {
        order.sort_by(|&a, &b| {
            let (x, y) = (rows[a].get(col).map_or("", |s| s.as_str()), rows[b].get(col).map_or("", |s| s.as_str()));
            let o = match (sort_key(x), sort_key(y)) {
                (Some(p), Some(q)) => p.partial_cmp(&q).unwrap_or(std::cmp::Ordering::Equal),
                _ => x.to_lowercase().cmp(&y.to_lowercase()),
            };
            if asc { o } else { o.reverse() }
        });
    }
    let cell = |c: &ColumnSpec, s: String| {
        div()
            .map(|mut d| {
                d.style().flex_grow = Some(c.w.max(0.1));
                d
            })
            .flex_basis(relative(0.))
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .map(|d| {
                let d = d.flex().flex_row();
                match c.align.as_deref() {
                    Some("right") => d.justify_end(),
                    Some("center") => d.justify_center(),
                    _ => d,
                }
            })
            .child(s)
    };
    let header = div()
        .flex()
        .flex_row()
        .gap(px(8.))
        .px(px(6.))
        .py(px(4.))
        .border_b_1()
        .border_color(border())
        .text_size(px(11.))
        .text_color(text_dim())
        .font_weight(FontWeight::MEDIUM)
        .children(columns.iter().enumerate().map(|(ci, c)| {
            let arrow = match sort {
                Some((sc, asc)) if sc == ci => if asc { " ▲" } else { " ▼" },
                _ => "",
            };
            let model = ctx.model.clone();
            let f = full.clone();
            div()
                .id(ElementId::Name(format!("{full}#h{ci}").into()))
                .map(|mut d| {
                    d.style().flex_grow = Some(c.w.max(0.1));
                    d
                })
                .flex_basis(relative(0.))
                .min_w_0()
                .map(|d| d.flex().flex_row())
                .map(|d| match c.align.as_deref() {
                    Some("right") => d.justify_end(),
                    Some("center") => d.justify_center(),
                    _ => d,
                })
                .when(sortable, |d| {
                    d.cursor_pointer().hover(|s| s.text_color(text())).on_click(move |_, _, cx| {
                        model.update(cx, |m, cx| {
                            let next = match m.sort.get(&f) {
                                Some((sc, true)) if *sc == ci => (ci, false),
                                _ => (ci, true),
                            };
                            m.sort.insert(f.clone(), next);
                            cx.notify();
                        })
                    })
                })
                .child(small_caps(&format!("{}{arrow}", c.label), 10.5))
        }))
;
    let events = ctx.events.clone();
    let accent = ctx.accent;
    let body_rows = order.iter().enumerate().map(|(n, &ri)| {
        let row = &rows[ri];
        let (ev, f) = (events.clone(), full.clone());
        div()
            .id(ElementId::Name(format!("{full}#r{ri}").into()))
            .flex()
            .flex_row()
            .gap(px(8.))
            .px(px(6.))
            .py(px(3.))
            .rounded(px(3.))
            .text_size(px(12.))
            .when(n % 2 == 1 && !current().flat, |d| d.bg(surface2().opacity(0.5)))
            .when(selected == Some(ri), |d| d.bg(accent.opacity(if current().flat { 0.08 } else { 0.22 })))
            .hover(|s| s.bg(surface3()))
            .cursor_pointer()
            .on_click(move |_, _, _| ev.borrow_mut().push(crate::protocol::UiEvent::new("select", f.clone()).with(ri)))
            .children(columns.iter().enumerate().map(|(ci, c)| cell(c, row.get(ci).cloned().unwrap_or_default())))
    });
    let body = div()
        .id(ElementId::Name(format!("{full}#body").into()))
        .when_some(h, |d, h| d.max_h(px(h)))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .children(body_rows);
    div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(border())
        .overflow_hidden()
        .child(header)
        .child(body)
        .on_mouse_down(MouseButton::Left, |_, _, _| {})
        .into_any_element()
}

fn tree_rows(ctx: &Ctx, tree_id: &str, n: &TreeNode, depth: usize, selected: Option<&str>, out: &mut Vec<AnyElement>, cx: &mut App) {
    let key = format!("{}#{}", ctx.full(tree_id), n.id);
    let has_kids = !n.children.is_empty();
    let open = ctx.model.read(cx).open.get(&key).copied().unwrap_or(depth == 0);
    let model = ctx.model.clone();
    let events = ctx.events.clone();
    let (k2, full, node_id) = (key.clone(), ctx.full(tree_id), n.id.clone());
    let is_sel = selected == Some(n.id.as_str());
    out.push(
        div()
            .id(ElementId::Name(key.clone().into()))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .pl(px(4. + depth as f32 * 14.))
            .pr(px(4.))
            .py(px(2.))
            .rounded(px(4.))
            .text_size(px(12.))
            .cursor_pointer()
            .when(is_sel, |d| d.bg(ctx.accent.opacity(0.22)))
            .hover(|s| s.bg(surface3()))
            .on_click(move |_, _, cx| {
                events.borrow_mut().push(crate::protocol::UiEvent::new("select", full.clone()).with(node_id.clone()));
                if has_kids {
                    model.update(cx, |m, cx| {
                        m.open.insert(k2.clone(), !open);
                        cx.notify();
                    })
                }
            })
            .child(div().w(px(10.)).text_color(text_dim()).child(if !has_kids { "" } else if open { "▾" } else { "▸" }))
            .child(div().flex_1().child(n.label.clone()))
            .when_some(n.badge.clone(), |d, b| d.child(div().text_size(px(10.)).text_color(text_dim()).child(b)))
            .into_any_element(),
    );
    if has_kids && open {
        for c in &n.children {
            tree_rows(ctx, tree_id, c, depth + 1, selected, out, cx);
        }
    }
}
