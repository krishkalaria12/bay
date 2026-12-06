//! Glass for what floats over the window (components/ui/glass.tsx): Liquid Glass where macOS has it and the window is
//! glass, tinted toward its space's colour; a solid window's panels stay solid, in the theme's panel colour.

use bay_theme::{Theme, parse_color};
use gpui::{AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px};

#[cfg(target_os = "macos")]
use gpui::liquid_glass;

use crate::color;

/// How much of a space's colour a glass fill takes.
const PROFILE_SHARE: f32 = 0.15;

/// A fill as glass's tint: moved toward the space's colour, a light fill made more see-through (more so when it isn't
/// raised), as `glassTint` does. "#RRGGBBAA".
pub fn glass_tint(theme: &Theme, fill: &str, raised: bool, dark: bool) -> String {
    let f = parse_color(fill).unwrap_or(bay_theme::Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    });
    let p = parse_color(&theme.backdrop.tint_color).unwrap_or(f);
    let (r, g, b) = (f.r * 255.0, f.g * 255.0, f.b * 255.0);
    let lightening = r + g + b > 3.0 * 127.0;
    let alpha = f.a
        * match (lightening, dark, raised) {
            (false, ..) => 1.0,
            (true, true, true) => 0.9,
            (true, true, false) => 0.6,
            (true, false, true) => 0.8,
            (true, false, false) => 0.55,
        };
    let mix = |c: f32, toward: f32| c + (toward * 255.0 - c) * PROFILE_SHARE;
    let byte = |v: f32| (v.round().clamp(0.0, 255.0)) as u8;
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        byte(mix(r, p.r)),
        byte(mix(g, p.g)),
        byte(mix(b, p.b)),
        byte(alpha * 255.0)
    )
}

/// A floating panel's surface (the command bar, menus, popovers): glass or solid, rounded, with its children over it.
#[derive(IntoElement)]
pub struct GlassPanel {
    theme: Theme,
    radius: f32,
    children: Vec<AnyElement>,
}

impl GlassPanel {
    pub fn new(theme: &Theme) -> Self {
        Self {
            theme: theme.clone(),
            radius: 12.0,
            children: Vec::new(),
        }
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }
}

impl ParentElement for GlassPanel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for GlassPanel {
    fn render(self, _window: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        #[cfg(target_os = "macos")]
        if t.glass && _window.liquid_glass_available() {
            let tint = color(&glass_tint(t, &t.panel, true, t.dark));
            return liquid_glass()
                .tint(tint)
                .corner_radius(px(self.radius))
                .rounded(px(self.radius))
                .children(self.children)
                .into_any_element();
        }
        div()
            .rounded(px(self.radius))
            .bg(color(&t.panel))
            .border_1()
            .border_color(color(&t.panel_border))
            .shadow_lg()
            .children(self.children)
            .into_any_element()
    }
}
