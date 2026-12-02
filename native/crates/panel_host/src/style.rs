//! Palette for the overlay chrome and widgets. Each mod can theme its own panels: the palette in effect is
//! thread-local and swapped while a panel's elements are built (see [scoped]); gpui-component widgets, which read
//! their colours later, get the same palette through [crate::theme_scope::ThemeScope].
use crate::protocol::ThemeSpec;
use gpui::{FontWeight, Hsla, rgb};
use std::cell::Cell;

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Bundled font families (see host.rs).
pub const INTER: &str = "Inter";
pub const OPEN_MONO: &str = "OpenMono";

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub surface: Hsla,
    pub surface2: Hsla,
    pub surface3: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text_dim: Hsla,
    pub text_faint: Hsla,
    pub accent: Hsla,
    pub accent_fill: Hsla,
    pub accent_fill_hover: Hsla,
    pub accent_text: Hsla,
    pub positive: Hsla,
    pub negative: Hsla,
    series: [Hsla; 8],
    series_n: usize,
    /// Corner radius of panels (cards and controls scale from it).
    pub radius: f32,
    pub font: &'static str,
    pub mono: &'static str,
    pub title_weight: f32,
    pub flat: bool,
    pub dots: bool,
    pub caps_labels: bool,
}

impl Default for Palette {
    fn default() -> Self {
        let mut surface = c(0x16171b);
        surface.a = 0.96;
        let accent = c(0x5b8def);
        Self {
            surface,
            surface2: c(0x1f2026),
            surface3: c(0x272932),
            border: c(0x2d2f37),
            border_strong: c(0x3d404b),
            text: c(0xe6e7ea),
            text_dim: c(0x8b8f98),
            text_faint: c(0x8b8f98),
            accent,
            accent_fill: accent,
            accent_fill_hover: shift(accent, 0.06),
            accent_text: accent,
            positive: c(0x3fb950),
            negative: c(0xf85149),
            series: [accent; 8],
            series_n: 0,
            radius: 8.,
            font: INTER,
            mono: MONO_DEFAULT,
            title_weight: 600.,
            flat: false,
            dots: false,
            caps_labels: false,
        }
    }
}

const MONO_DEFAULT: &str = "Menlo";

/// Lightness shifted by [dl], clamped.
pub fn shift(mut h: Hsla, dl: f32) -> Hsla {
    h.l = (h.l + dl).clamp(0., 1.);
    h
}

/// Black or white, whichever reads better on [bg].
pub fn on(bg: Hsla) -> Hsla {
    if bg.l > 0.62 { c(0x15161a) } else { c(0xffffff) }
}

impl Palette {
    /// A mod's theme over the defaults. Unset surfaces are derived from [ThemeSpec::surface]: lighter steps on a
    /// dark surface, darker ones on a light surface.
    pub fn from_spec(spec: &ThemeSpec, accent: Hsla) -> Self {
        let d = Self::default();
        let col = |s: &Option<String>| s.as_deref().and_then(parse_hex);
        let mut surface = col(&spec.surface).unwrap_or(d.surface);
        if spec.surface.is_some() {
            surface.a = spec.opacity.unwrap_or(0.96);
        } else if let Some(o) = spec.opacity {
            surface.a = o;
        }
        let dark = surface.l < 0.5;
        let step = |n: f32| shift(Hsla { a: 1., ..surface }, if dark { 0.035 * n } else { -0.04 * n });
        let custom = spec.surface.is_some();
        let text = col(&spec.text).unwrap_or(if dark { d.text } else { c(0x1d1f24) });
        let accent = col(&spec.accent).unwrap_or(accent);
        let border = col(&spec.border).unwrap_or(if custom { step(3.2) } else { d.border });
        let text_dim = col(&spec.text_dim).unwrap_or(if dark { d.text_dim } else { Hsla { a: 0.62, ..text } });
        let accent_fill = col(&spec.accent_fill).unwrap_or(accent);
        let mut series = [accent; 8];
        let mut series_n = 0;
        for s in spec.series.iter().filter_map(|s| parse_hex(s)).take(8) {
            series[series_n] = s;
            series_n += 1;
        }
        let font = match spec.font.as_deref() {
            Some(f) if f.eq_ignore_ascii_case(OPEN_MONO) || f.eq_ignore_ascii_case("Open Mono") => OPEN_MONO,
            _ => INTER,
        };
        Self {
            surface,
            surface2: col(&spec.surface_alt).unwrap_or(if custom { step(1.) } else { d.surface2 }),
            surface3: col(&spec.surface_raised).unwrap_or(if custom { step(2.) } else { d.surface3 }),
            border,
            border_strong: col(&spec.border_strong).unwrap_or(shift(border, if dark { 0.08 } else { -0.1 })),
            text,
            text_dim,
            text_faint: col(&spec.text_faint).unwrap_or(text_dim),
            accent,
            accent_fill,
            accent_fill_hover: col(&spec.accent_fill_hover).unwrap_or(shift(accent_fill, if dark { 0.06 } else { -0.06 })),
            accent_text: col(&spec.accent_text).unwrap_or(accent),
            positive: col(&spec.positive).unwrap_or(d.positive),
            negative: col(&spec.negative).unwrap_or(d.negative),
            series,
            series_n,
            radius: spec.radius.unwrap_or(d.radius),
            font,
            mono: if font == OPEN_MONO { OPEN_MONO } else { MONO_DEFAULT },
            title_weight: spec.title_weight.unwrap_or(600.).clamp(100., 900.),
            flat: spec.flat,
            dots: spec.dots,
            caps_labels: spec.caps_labels,
        }
    }

    pub fn is_dark(&self) -> bool {
        self.surface.l < 0.5
    }

    /// Series / slice colour [i]: the theme's list, or the accent then a fixed set.
    pub fn series(&self, i: usize, accent: Hsla) -> Hsla {
        const P: [u32; 7] = [0xf5a524, 0x3fb950, 0xa371f7, 0xf85149, 0x39c5cf, 0xff7eb6, 0x8b8f98];
        if self.series_n > 0 {
            self.series[i % self.series_n]
        } else if i == 0 {
            accent
        } else {
            c(P[(i - 1) % P.len()])
        }
    }
}

thread_local! {
    static CURRENT: Cell<Palette> = Cell::new(Palette::default());
}

pub fn current() -> Palette {
    CURRENT.with(|c| c.get())
}

/// Runs [f] with [p] as the palette (restored afterwards).
pub fn scoped<R>(p: Palette, f: impl FnOnce() -> R) -> R {
    let prev = CURRENT.with(|c| c.replace(p));
    let r = f();
    CURRENT.with(|c| c.set(prev));
    r
}

pub fn surface() -> Hsla {
    current().surface
}
pub fn surface2() -> Hsla {
    current().surface2
}
pub fn surface3() -> Hsla {
    current().surface3
}
pub fn border() -> Hsla {
    current().border
}
pub fn border_strong() -> Hsla {
    current().border_strong
}
pub fn text() -> Hsla {
    current().text
}
pub fn text_dim() -> Hsla {
    current().text_dim
}
pub fn text_faint() -> Hsla {
    current().text_faint
}
pub fn radius() -> f32 {
    current().radius
}
pub fn green() -> Hsla {
    current().positive
}
pub fn red() -> Hsla {
    current().negative
}
pub fn amber() -> Hsla {
    c(0xd29922)
}
/// Weight of titles, headings and bold text.
pub fn strong() -> FontWeight {
    FontWeight(current().title_weight)
}
pub fn mono_font() -> &'static str {
    current().mono
}

/// Default series / slice colours after the accent.
pub fn palette(i: usize, accent: Hsla) -> Hsla {
    current().series(i, accent)
}

pub fn parse_hex(s: &str) -> Option<Hsla> {
    let s = s.trim_start_matches('#');
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(match s.len() {
        6 => c(v),
        8 => gpui::rgba(v).into(),
        _ => return None,
    })
}

pub fn color_or(s: &Option<String>, fallback: Hsla) -> Hsla {
    s.as_deref().and_then(parse_hex).unwrap_or(fallback)
}

/// Compact number formatting for chart labels.
pub fn fmt_num(v: f32) -> String {
    let a = v.abs();
    if a >= 10_000. {
        format!("{:.1}k", v / 1000.)
    } else if a >= 100. {
        format!("{v:.0}")
    } else if a >= 10. {
        format!("{v:.1}")
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}
