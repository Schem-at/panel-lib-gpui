//! Gives gpui-component widgets (buttons, inputs, sliders...) a mod's palette. They read the global [Theme] while
//! laying out and painting, after our element tree is built, so the global is swapped for the duration of each
//! phase of the wrapped subtree (gpui_component::ScopedTheme).
use crate::style::{Palette, on, shift};
use gpui::{AnyElement, App, Hsla, px};
use gpui_component::{Colorize as _, ScopedTheme, Theme, ThemeMode};

pub struct ThemeScope;

impl ThemeScope {
    pub fn new(child: AnyElement, p: &Palette, cx: &App) -> ScopedTheme {
        ScopedTheme::new(child, theme_for(p, cx))
    }
}

/// The global theme with [p] applied.
pub fn theme_for(p: &Palette, cx: &App) -> Theme {
    let mut t = Theme::global(cx).clone();
    // Reconciled: components read `tokens`, which are derived from `colors`.
    t.reconciled(|t| apply(t, p));
    t
}

fn apply(t: &mut Theme, p: &Palette) {
    let dark = p.is_dark();
    let hover = if dark { 0.05 } else { -0.05 };
    let opaque = |h: Hsla| Hsla { a: 1., ..h };
    let k = &mut t.colors;
    k.primary = p.accent_fill;
    k.primary_hover = p.accent_fill_hover;
    k.primary_active = shift(p.accent_fill_hover, -0.04);
    k.primary_foreground = on(p.accent_fill);
    k.danger = p.negative;
    k.danger_hover = shift(p.negative, -0.06);
    k.danger_active = shift(p.negative, -0.1);
    k.danger_foreground = on(p.negative);
    k.success = p.positive;
    k.success_hover = shift(p.positive, -0.06);
    k.success_active = shift(p.positive, -0.1);
    k.success_foreground = on(p.positive);
    k.ring = p.accent;
    k.link = p.accent_text;
    k.selection = p.accent.opacity(0.35);
    k.slider_bar = p.accent;
    k.slider_thumb = on(p.accent);
    k.progress_bar = p.accent;
    k.list_active = p.accent.opacity(0.18);
    k.list_active_border = p.accent;
    k.table_active = p.accent.opacity(0.2);
    k.drag_border = p.accent;
    k.drop_target = p.accent.opacity(0.12);
    k.border = p.border;
    k.input = p.border;
    k.foreground = p.text;
    k.muted = p.surface2;
    k.muted_foreground = p.text_dim;
    k.secondary = p.surface3;
    k.secondary_hover = shift(p.surface3, hover);
    k.secondary_active = shift(p.surface3, hover * 2.);
    k.secondary_foreground = p.text;
    k.accent = p.surface3;
    k.accent_foreground = p.text;
    k.list_hover = p.surface3;
    k.popover = opaque(p.surface2);
    k.popover_foreground = p.text;
    k.tab_bar = p.surface2;
    k.tab_active = p.surface;
    k.tab_active_foreground = p.text;
    k.tab_foreground = p.text_dim;
    k.caret = p.text;
    k.background = opaque(p.surface);
    k.switch = if dark { shift(p.surface3, 0.1) } else { shift(p.surface3, -0.12) };
    k.switch_thumb = gpui::white();
    if p.flat {
        // Outlined controls on the card surface; hover darkens the outline (see ButtonVariant::hovered), not the fill.
        k.secondary = opaque(p.surface2);
        k.secondary_hover = opaque(p.surface2);
        k.secondary_active = p.surface3;
        k.list_hover = p.surface3;
        k.tab_bar = opaque(p.surface);
        k.tab_active = opaque(p.surface2);
        k.switch = p.border_strong;
        t.shadow = false;
        t.flat_controls = true;
    }
    // gpui-component 0.11 decides light/dark details (input and outline fills) from the mode, and buttons read their
    // own colours, which a theme file would derive from the ones above; derive them the same way (theme/schema.rs).
    t.mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    let k = &mut t.colors;
    let clear = gpui::transparent_black();
    k.button = if dark { k.input.mix_oklab(clear, 0.3) } else { k.background };
    k.button_foreground = k.foreground;
    k.button_hover = k.input.mix_oklab(clear, 0.5);
    k.button_active = k.input.mix_oklab(clear, 0.7);
    k.button_primary = k.primary;
    k.button_primary_hover = k.primary_hover;
    k.button_primary_active = k.primary_active;
    k.button_primary_foreground = k.primary_foreground;
    k.button_secondary = k.secondary;
    k.button_secondary_hover = k.secondary_hover;
    k.button_secondary_active = k.secondary_active;
    k.button_secondary_foreground = k.secondary_foreground;
    // Solid, as panel-lib's danger buttons were before 0.11 (0.11 tints them).
    k.button_danger = k.danger;
    k.button_danger_hover = k.danger_hover;
    k.button_danger_active = k.danger_active;
    k.button_danger_foreground = k.danger_foreground;
    k.button_success = k.success.mix_oklab(clear, 0.2);
    k.button_success_hover = k.success.mix_oklab(clear, 0.3);
    k.button_success_active = k.success.mix_oklab(clear, 0.4);
    k.button_success_foreground = k.success;
    t.font_family = p.font.into();
    t.mono_font_family = p.mono.into();
    t.radius = px((p.radius * 0.75).max(0.));
    t.radius_lg = px(p.radius);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ThemeSpec;
    use crate::style::{Palette, parse_hex};

    /// gpui-component 0.11 buttons read button_* colours and the mode; a mod's palette must reach them.
    #[test]
    fn palette_reaches_buttons_and_mode() {
        let spec = ThemeSpec { surface: Some("#ffffff".into()), text: Some("#141414".into()), flat: true, ..Default::default() };
        let accent = parse_hex("#E84E24").unwrap();
        let p = Palette::from_spec(&spec, accent);
        let mut t = Theme::default();
        t.reconciled(|t| apply(t, &p));
        assert!(!t.mode.is_dark());
        assert_eq!(t.tokens.button_primary.color, p.accent_fill);
        assert_eq!(t.button_primary_foreground, on(p.accent_fill));
        assert_eq!(t.button_foreground, p.text);
        assert_eq!(t.button_secondary_foreground, p.text);
        assert_eq!(t.tokens.button.color, t.background);
    }
}
