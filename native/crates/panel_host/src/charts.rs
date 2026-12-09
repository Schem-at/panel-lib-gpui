//! Chart primitives painted directly with gpui paths and quads: line/area charts, sparklines, bar
//! charts (vertical and horizontal), gauges, donuts and heatmaps. Labels are ordinary text elements laid
//! over the canvas, so they use the regular text system.
use crate::{
    protocol::{Bar, Marker, Series},
    style::*,
};
use gpui::{
    AnyElement, Bounds, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point, Styled, Window,
    canvas, div, fill, point, prelude::FluentBuilder as _, px, relative, size,
};
use std::{cell::RefCell, f32::consts::PI};

thread_local! {
    static SCRATCH_PTS: RefCell<Vec<Point<Pixels>>> = const { RefCell::new(Vec::new()) };
}

fn stroke_polyline(window: &mut Window, pts: &[Point<Pixels>], width: f32, color: Hsla) {
    if pts.len() < 2 {
        return;
    }
    let t0 = std::time::Instant::now();
    let mut pb = PathBuilder::stroke(px(width));
    pb.move_to(pts[0]);
    for p in &pts[1..] {
        pb.line_to(*p);
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
    crate::overlay::record_chart_path(t0.elapsed());
}

fn fill_polygon(window: &mut Window, pts: &[Point<Pixels>], color: Hsla) {
    if pts.len() < 3 {
        return;
    }
    let t0 = std::time::Instant::now();
    let mut pb = PathBuilder::fill();
    pb.move_to(pts[0]);
    for p in &pts[1..] {
        pb.line_to(*p);
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
    crate::overlay::record_chart_path(t0.elapsed());
}

fn fill_arc_points(out: &mut Vec<Point<Pixels>>, center: Point<Pixels>, r: f32, from: f32, to: f32) {
    out.clear();
    let steps = (((to - from).abs() / (2. * PI)) * 64.).ceil().max(2.) as usize;
    out.reserve(steps + 1);
    for i in 0..=steps {
        let a = from + (to - from) * i as f32 / steps as f32;
        out.push(point(center.x + px(r * a.cos()), center.y + px(r * a.sin())));
    }
}

fn hline(window: &mut Window, b: Bounds<Pixels>, y: Pixels, color: Hsla, dotted: bool) {
    if dotted {
        let mut x = 0.;
        while x < f32::from(b.size.width) {
            window.paint_quad(fill(Bounds::new(point(b.origin.x + px(x), y), size(px(1.), px(1.))), color));
            x += 4.;
        }
    } else {
        window.paint_quad(fill(Bounds::new(point(b.origin.x, y), size(b.size.width, px(1.))), color));
    }
}

/// A dot-grid backdrop (1px dots every [pitch] px) filling its parent; it only paints, so it never takes input.
pub fn dot_grid(color: Hsla, pitch: f32) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let mut y = pitch / 2.;
            while y < h {
                let mut x = pitch / 2.;
                while x < w {
                    window.paint_quad(fill(Bounds::new(point(b.origin.x + px(x), b.origin.y + px(y)), size(px(1.), px(1.))), color));
                    x += pitch;
                }
                y += pitch;
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// A round dot of side [s] centred on [p].
fn dot(window: &mut Window, p: Point<Pixels>, s: f32, color: Hsla) {
    window.paint_quad(fill(Bounds::new(point(p.x - px(s / 2.), p.y - px(s / 2.)), size(px(s), px(s))), color).corner_radii(px(s / 2.)));
}

/// Fills [b] with a dot matrix (dots of side [s] every [pitch] px), aligned to its bottom-left corner.
pub fn dot_fill(window: &mut Window, b: Bounds<Pixels>, color: Hsla, pitch: f32, s: f32) {
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    let bottom = b.origin.y + b.size.height;
    let mut y = pitch / 2.;
    while y < h {
        let mut x = pitch / 2.;
        while x < w {
            dot(window, point(b.origin.x + px(x), bottom - px(y)), s, color);
            x += pitch;
        }
        y += pitch;
    }
}

/// Dot matrix under the polyline [pts] down to the bottom of [b] (instead of a solid area fill).
fn dot_area(window: &mut Window, b: Bounds<Pixels>, pts: &[Point<Pixels>], color: Hsla) {
    let pitch = 4.;
    let bottom = f32::from(b.origin.y + b.size.height);
    let (x0, x1) = (f32::from(pts[0].x), f32::from(pts[pts.len() - 1].x));
    let mut x = x0 + pitch / 2.;
    let mut seg = 0;
    while x < x1 {
        while seg + 2 < pts.len() && f32::from(pts[seg + 1].x) < x {
            seg += 1;
        }
        let (a, c) = (pts[seg], pts[seg + 1]);
        let t = ((x - f32::from(a.x)) / (f32::from(c.x) - f32::from(a.x)).max(1e-3)).clamp(0., 1.);
        let top = f32::from(a.y) + (f32::from(c.y) - f32::from(a.y)) * t;
        let mut y = bottom - pitch / 2.;
        while y > top + 1. {
            dot(window, point(px(x), px(y)), 1.5, color);
            y -= pitch;
        }
        x += pitch;
    }
}

/// The polyline [pts] drawn as dots every [gap] px.
fn dotted_polyline(window: &mut Window, pts: &[Point<Pixels>], s: f32, gap: f32, color: Hsla) {
    let mut carry = 0.;
    for w in pts.windows(2) {
        let (a, c) = (w[0], w[1]);
        let (dx, dy) = (f32::from(c.x - a.x), f32::from(c.y - a.y));
        let len = (dx * dx + dy * dy).sqrt();
        let mut d = carry;
        while d <= len {
            let t = d / len.max(1e-3);
            dot(window, point(a.x + px(dx * t), a.y + px(dy * t)), s, color);
            d += gap;
        }
        carry = d - len;
    }
}

fn auto_range(values: impl Iterator<Item = f32>, min: Option<f32>, max: Option<f32>) -> (f32, f32) {
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for v in values.filter(|v| v.is_finite()) {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if !lo.is_finite() {
        (lo, hi) = (0., 1.);
    }
    let pad = ((hi - lo) * 0.08).max(1e-3);
    let lo = min.unwrap_or(lo - pad);
    let hi = max.unwrap_or(hi + pad);
    if hi - lo < 1e-6 { (lo - 1., hi + 1.) } else { (lo, hi) }
}

/// Map values onto a bounds; x spreads evenly over the width.
fn project_into(out: &mut Vec<Point<Pixels>>, vals: &[f32], b: Bounds<Pixels>, lo: f32, hi: f32) {
    out.clear();
    out.reserve(vals.len());
    let n = vals.len().max(2) - 1;
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    for (i, v) in vals.iter().enumerate() {
        let t = ((v - lo) / (hi - lo)).clamp(0., 1.);
        out.push(point(b.origin.x + px(w * i as f32 / n as f32), b.origin.y + px(h * (1. - t))));
    }
}

/// How a series is drawn: solid (default), or with a dot-matrix area and optionally a dotted line (dot themes).
#[derive(Clone, Copy)]
struct Look {
    dots: bool,
    dotted_line: bool,
}

fn paint_series(window: &mut Window, b: Bounds<Pixels>, vals: &[f32], lo: f32, hi: f32, color: Hsla, area: bool, width: f32, look: Look) {
    if vals.len() < 2 {
        return;
    }
    SCRATCH_PTS.with(|cell| {
        let mut pts = cell.borrow_mut();
        project_into(&mut pts, vals, b, lo, hi);
        if look.dots {
            if area {
                dot_area(window, b, &pts, color.opacity(0.5));
            }
            if look.dotted_line {
                dotted_polyline(window, &pts, width + 0.4, 3., color);
            } else {
                stroke_polyline(window, &pts, width, color);
            }
            return;
        }
        if area {
            let t0 = std::time::Instant::now();
            let bottom = b.origin.y + b.size.height;
            let mut pb = PathBuilder::fill();
            pb.move_to(point(pts[0].x, bottom));
            for p in pts.iter() {
                pb.line_to(*p);
            }
            pb.line_to(point(pts[pts.len() - 1].x, bottom));
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, color.opacity(0.16));
            }
            crate::overlay::record_chart_path(t0.elapsed());
        }
        stroke_polyline(window, &pts, width, color);
    });
}

fn label(s: String) -> gpui::Div {
    // Over dot-matrix fills the label gets a page-coloured backing.
    let p = current();
    div()
        .text_size(px(10.))
        .text_color(text_faint())
        .when(p.dots, |d| d.px(px(2.)).rounded(px(2.)).bg(Hsla { a: 1., ..p.surface }))
        .child(s)
}

pub fn line_chart(series: &[Series], h: f32, min: Option<f32>, max: Option<f32>, unit: &Option<String>, legend: bool, accent: Hsla) -> AnyElement {
    let data: Vec<(Vec<f32>, Hsla, bool)> = series
        .iter()
        .enumerate()
        .map(|(i, s)| (s.values.clone(), color_or(&s.color, palette(i, accent)), s.fill))
        .collect();
    let (lo, hi) = auto_range(data.iter().flat_map(|d| d.0.iter().copied()), min, max);
    let u = unit.as_deref().unwrap_or("");
    let legend_row = legend.then(|| {
        div().flex().flex_row().flex_wrap().gap(px(10.)).children(series.iter().zip(&data).map(|(s, (vals, col, _))| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .text_size(px(11.))
                .child(div().size(px(8.)).rounded(px(2.)).bg(*col))
                .child(div().text_color(text_dim()).child(s.name.clone()))
                .child(div().font_weight(FontWeight::MEDIUM).child(vals.last().map_or("-".into(), |v| format!("{}{}", fmt_num(*v), u))))
        }))
    });
    // Colours are read now: paint runs outside the panel's palette scope.
    let dots = current().dots;
    let grid = if dots { border_strong() } else { border().opacity(0.7) };
    let look = Look { dots, dotted_line: false };
    let hi_label = format!("{}{u}", fmt_num(hi));
    let lo_label = format!("{}{u}", fmt_num(lo));
    let chart = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            for k in 0..=4 {
                hline(window, b, b.origin.y + b.size.height * (k as f32 / 4.), grid, dots);
            }
            for (vals, color, area) in &data {
                paint_series(window, b, vals, lo, hi, *color, *area, 1.6, look);
            }
        },
    )
    .absolute()
    .size_full();
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(h))
                .child(chart)
                .child(label(hi_label).absolute().top(px(1.)).left(px(2.)))
                .child(label(lo_label).absolute().bottom(px(2.)).left(px(2.))),
        )
        .children(legend_row)
        .into_any_element()
}

pub fn sparkline(values: &[f32], color: Hsla, h: f32, area: bool) -> AnyElement {
    let vals = values.to_vec();
    let (lo, hi) = auto_range(vals.iter().copied(), None, None);
    let dots = current().dots;
    let look = Look { dots, dotted_line: dots };
    div()
        .w_full()
        .h(px(h))
        .child(canvas(|_, _, _| {}, move |b, _, window, _| paint_series(window, b, &vals, lo, hi, color, area, 1.3, look)).size_full())
        .into_any_element()
}

pub fn bar_chart(bars: &[Bar], h: f32, unit: &Option<String>, horizontal: bool, accent: Hsla) -> AnyElement {
    let max = bars.iter().map(|b| b.value).fold(0f32, f32::max).max(1e-6);
    let u = unit.clone().unwrap_or_default();
    // Dot themes: one colour per chart, bars as dot matrices.
    let dots = current().dots;
    let bar_col = |i: usize, b: &Bar| color_or(&b.color, if dots { palette(0, accent) } else { palette(i, accent) });
    let bar_fill = move |col: Hsla| -> AnyElement {
        if dots {
            canvas(|_, _, _| {}, move |b, _, window, _| dot_fill(window, b, col, 3., 2.)).size_full().into_any_element()
        } else {
            div().size_full().bg(col).into_any_element()
        }
    };
    if horizontal {
        return div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .w_full()
            .children(bars.iter().enumerate().map(|(i, b)| {
                let col = bar_col(i, b);
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(11.))
                    .child(div().w(px(96.)).overflow_hidden().text_color(text_dim()).child(b.label.clone()))
                    .child(
                        div()
                            .flex_1()
                            .h(px(10.))
                            .rounded(px(3.))
                            .bg(surface2())
                            .child(div().h_full().w(relative((b.value / max).clamp(0., 1.))).rounded(px(3.)).overflow_hidden().child(bar_fill(col))),
                    )
                    .child(div().w(px(44.)).flex().justify_end().child(format!("{}{u}", fmt_num(b.value))))
            }))
            .into_any_element();
    }
    let plot_h = (h - 30.).max(10.);
    div()
        .flex()
        .flex_row()
        .items_end()
        .gap(px(4.))
        .w_full()
        .h(px(h))
        .children(bars.iter().enumerate().map(|(i, b)| {
            let col = bar_col(i, b);
            let bh = (b.value / max).clamp(0., 1.) * plot_h;
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .child(div().text_size(px(10.)).child(fmt_num(b.value)))
                .child(div().w_full().h(px(bh.max(1.))).when(!dots, |d| d.rounded_t(px(3.))).overflow_hidden().child(bar_fill(col)))
                .child(div().h(px(14.)).w_full().overflow_hidden().flex().justify_center().text_size(px(10.)).text_color(text_faint()).child(b.label.clone()))
        }))
        .into_any_element()
}

pub fn gauge(value: f32, min: f32, max: f32, label_text: &Option<String>, text: &Option<String>, color: Hsla, sz: f32) -> AnyElement {
    let t = ((value - min) / (max - min).max(1e-6)).clamp(0., 1.);
    let (start, sweep) = (0.75 * PI, 1.5 * PI);
    let thickness = (sz * 0.09).max(5.);
    let center_text = text.clone().unwrap_or_else(|| fmt_num(value));
    let track = surface3();
    div()
        .relative()
        .size(px(sz))
        .flex_none()
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let c = b.center();
                    let r = f32::from(b.size.width.min(b.size.height)) / 2. - thickness;
                    SCRATCH_PTS.with(|cell| {
                        let mut pts = cell.borrow_mut();
                        fill_arc_points(&mut pts, c, r, start, start + sweep);
                        stroke_polyline(window, &pts, thickness, track);
                        if t > 0.001 {
                            fill_arc_points(&mut pts, c, r, start, start + sweep * t);
                            stroke_polyline(window, &pts, thickness, color);
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(div().text_size(px((sz * 0.17).clamp(12., 26.))).font_weight(FontWeight::SEMIBOLD).child(center_text))
                .when_some(label_text.clone(), |d, l| d.child(div().text_size(px(10.)).text_color(text_dim()).child(l))),
        )
        .into_any_element()
}

pub fn donut(slices: &[Bar], sz: f32, center: &Option<String>, legend: bool, accent: Hsla) -> AnyElement {
    let total: f32 = slices.iter().map(|s| s.value.max(0.)).sum();
    let segs: Vec<(f32, Hsla)> = slices.iter().enumerate().map(|(i, s)| (s.value.max(0.), color_or(&s.color, palette(i, accent)))).collect();
    let thickness = (sz * 0.14).max(6.);
    let track = surface3();
    let legend_col = legend.then(|| {
        div().flex().flex_col().gap(px(3.)).flex_1().min_w_0().children(slices.iter().zip(&segs).map(|(s, (v, col))| {
            let pct = if total > 0. { v / total * 100. } else { 0. };
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.))
                .child(div().size(px(8.)).rounded(px(2.)).bg(*col))
                .child(div().flex_1().text_color(text_dim()).overflow_hidden().child(s.label.clone()))
                .child(div().child(fmt_num(s.value)))
                .child(div().w(px(34.)).flex().justify_end().text_color(text_dim()).child(format!("{pct:.0}%")))
        }))
    });
    let ring = div()
        .relative()
        .size(px(sz))
        .flex_none()
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let c = b.center();
                    let r = f32::from(b.size.width.min(b.size.height)) / 2. - thickness / 2. - 1.;
                    SCRATCH_PTS.with(|cell| {
                        let mut pts = cell.borrow_mut();
                        if total <= 0. {
                            fill_arc_points(&mut pts, c, r, 0., 2. * PI);
                            stroke_polyline(window, &pts, thickness, track);
                            return;
                        }
                        let gap = if segs.iter().filter(|s| s.0 > 0.).count() > 1 { 0.025 } else { 0. };
                        let mut a = -PI / 2.;
                        for (v, col) in &segs {
                            let sweep = 2. * PI * v / total;
                            if sweep > gap * 2. {
                                fill_arc_points(&mut pts, c, r, a + gap, a + sweep - gap);
                                stroke_polyline(window, &pts, thickness, *col);
                            }
                            a += sweep;
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .when_some(center.clone(), |d, s| {
            d.child(div().absolute().size_full().flex().items_center().justify_center().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(s))
        });
    div().flex().flex_row().items_center().gap(px(12.)).w_full().child(ring).children(legend_col).into_any_element()
}

pub fn heatmap(cols: usize, rows: usize, cells: &[u32], cell: f32, markers: &[Marker], accent: Hsla) -> AnyElement {
    let cells = cells.to_vec();
    let markers: Vec<(f32, f32, Hsla, Option<f32>)> = markers.iter().map(|m| (m.x, m.y, color_or(&m.color, accent), m.angle)).collect();
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .w(px(cols as f32 * cell))
                .h(px(rows as f32 * cell))
                .rounded(px(4.))
                .overflow_hidden()
                .border_1()
                .border_color(border())
                .child(
                    canvas(
                        |_, _, _| {},
                        move |b, _, window, _| {
                            let (o, cs) = (b.origin, px(cell));
                            for r in 0..rows {
                                for c in 0..cols {
                                    let Some(v) = cells.get(r * cols + c) else { continue };
                                    let cb = Bounds::new(point(o.x + cs * c as f32, o.y + cs * r as f32), size(cs, cs));
                                    window.paint_quad(fill(cb, crate::style::c(*v)));
                                }
                            }
                            for (x, y, col, angle) in &markers {
                                let p = point(o.x + cs * *x, o.y + cs * *y);
                                match angle {
                                    Some(deg) => {
                                        // Arrow pointing along the heading (0 = up, clockwise).
                                        let a = deg.to_radians() - PI / 2.;
                                        let l = (cell * 2.2).max(7.);
                                        let tip = point(p.x + px(l * a.cos()), p.y + px(l * a.sin()));
                                        let left = point(p.x + px(l * 0.6 * (a + 2.5).cos()), p.y + px(l * 0.6 * (a + 2.5).sin()));
                                        let right = point(p.x + px(l * 0.6 * (a - 2.5).cos()), p.y + px(l * 0.6 * (a - 2.5).sin()));
                                        fill_polygon(window, &[tip, left, p, right], *col);
                                        stroke_polyline(window, &[tip, left, p, right, tip], 1., gpui::black().opacity(0.6));
                                    }
                                    None => {
                                        let r = (cell * 0.9).max(2.5);
                                        SCRATCH_PTS.with(|cell| {
                                            let mut pts = cell.borrow_mut();
                                            fill_arc_points(&mut pts, p, r, 0., 2. * PI);
                                            fill_polygon(window, &pts, *col);
                                        });
                                    }
                                }
                            }
                        },
                    )
                    .size_full(),
                ),
        )
        .into_any_element()
}
